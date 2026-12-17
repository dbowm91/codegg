//! Phase 4 of the single-daemon multi-project orchestration roadmap:
//! durable jobs, attempts, and schedules.
//!
//! Three boundaries are enforced here:
//!
//! 1. **Identity.** Every persisted record uses an opaque typed newtype
//!    (`JobId`, `AttemptId`, `ScheduleId`, `DependencyId`,
//!    `DaemonGeneration`). Numeric IDs are never parsed.
//! 2. **Lifecycle.** Transitions go through intent-named methods on
//!    [`JobStore`]; generic `set_state` operations are not exposed.
//! 3. **Authority.** This module owns queue state. [`RunStore`] owns
//!    execution artifacts. Attempts carry an optional `run_id` link but
//!    the queue and the run store are not a single atomic transaction.
//!
//! The module is UI-, server-, plugin-, and auth-free: it is the lowest
//! level at which the daemon reasons about queued and scheduled work.
//! Concrete dispatching to executors lives in the root crate, behind
//! the [`JobDispatcher`] compatibility trait.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// Remote resource limits in the remote node's own physical units.
///
/// Re-exported from the config crate so the durable job contract and the
/// operator-facing configuration speak exactly one vocabulary.
pub use codegg_config::schema::{
    RemoteLimitEnforcement, RemoteResourceLimit, RemoteResourceLimits,
};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::Digest;
use thiserror::Error;
use tokio::sync::Mutex as AsyncMutex;

use crate::error::StorageError;
use crate::run_store::RunId;
use crate::workspace::WorkspaceId;

/// Reserved host-owned label used to associate supervised execution evidence
/// with the exact active goal that authorized its submission.
pub const GOAL_PROVENANCE_LABEL_KEY: &str = "goal_id";

pub mod evidence;
pub mod quota;
pub mod schedule;
pub mod schedule_store;
pub mod store;

pub use quota::{KeyedQuotaRequest, ResourceClass, MAX_QUOTA_KEY_BYTES, MAX_QUOTA_SLOTS};

pub use schedule::{
    compute_next_run, missed_run_targets, occurrence_job_id, ClaimedOccurrence, JobTemplate,
    MaterializerError, MissedRunPolicy, OccurrenceMaterializer, OccurrenceStatus, OverlapPolicy,
    ScheduleError, ScheduleKind, ScheduleQuery, ScheduleRecord, ScheduleState, ScheduleStore,
    ScheduleSummary, ScheduleTemplate,
};
pub use schedule_store::{InMemoryScheduleStore, SqliteScheduleStore};

pub use store::{
    attempt_state_to_str, attempt_state_transitions, job_state_to_str, job_state_transitions,
    validate_state_transition, InMemoryJobStore, JobStoreQuery, JobSummary, SqliteJobStore,
};

/// Immutable, auth-free lineage captured when a Tool Program invocation is
/// accepted.  The root application resolves the referenced authority and
/// path policy; the durable job layer only stores bounded, non-secret
/// identifiers and digests.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolProgramExecutionContext {
    #[serde(default = "default_tool_program_context_version")]
    pub schema_version: u16,
    pub workspace_path_policy_id: String,
    pub session_id: Option<String>,
    pub turn_id: Option<String>,
    pub agent_id: Option<String>,
    pub parent_job_id: Option<String>,
    pub parent_attempt_id: Option<String>,
    pub parent_call_id: Option<String>,
    pub principal_ref: Option<String>,
    pub authority_ref: Option<String>,
    pub permission_mode: Option<String>,
    pub policy_revision: Option<String>,
    #[serde(default)]
    pub path_policy_revision: Option<String>,
    #[serde(default)]
    pub decision_outcome: Option<String>,
    #[serde(default)]
    pub caller_class: Option<String>,
    #[serde(default)]
    pub maximum_effect_class: Option<String>,
    #[serde(default)]
    pub decision_issued_at: Option<i64>,
    #[serde(default)]
    pub decision_expires_at: Option<i64>,
    #[serde(default)]
    pub decision_revoked_at: Option<i64>,
    #[serde(default)]
    pub contract_snapshot_json: String,
    pub provider_connection_id: Option<String>,
    pub provider_model: Option<String>,
    pub backend_policy: String,
    pub correlation_id: String,
    /// The accepted filesystem profile ceiling that bounds this
    /// invocation and every job it delegates.
    ///
    /// A delegated child job inherits it as a ceiling. It may narrow it, but
    /// it can never widen it back to an uncontained launch. `None` means the
    /// invocation carried no profile ceiling, which is the historical
    /// older meaning and is preserved for payloads that predate it.
    #[serde(default)]
    pub sandbox_profile: Option<crate::approval::SandboxProfile>,
    /// The authenticated per-principal network intent accepted for
    /// this invocation.
    ///
    /// Network intent is an independent axis: it is never implied by the
    /// filesystem profile. A delegated child job inherits it and may narrow
    /// it, but it can never widen it back to `LegacyUnrestricted`. The default
    /// is the historical `LegacyUnrestricted` meaning, preserved for payloads
    /// that predate it.
    #[serde(default)]
    pub network_intent: crate::approval::NetworkIntent,
}

fn default_tool_program_context_version() -> u16 {
    1
}

/// Typed caller class for authority grant verification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CallerClass {
    Agent,
    Program,
    Subagent,
    Api,
    Internal,
}

/// Scope-verifiable authority grant for Tool Program execution.
///
/// This is the durable, immutable record of the permission/path-policy
/// decision that admitted a Tool Program. It is constructed from the real
/// permission check result in the agent loop and persisted with the job
/// payload. The Tool Broker re-verifies scope against this grant on every
/// nested call.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolAuthorityGrant {
    pub schema_version: u16,
    pub grant_id: String,
    pub principal_ref: String,
    pub workspace_id: String,
    pub workspace_path_policy_id: String,
    pub session_id: Option<String>,
    pub agent_id: Option<String>,
    pub turn_id: Option<String>,
    pub permission_mode: Option<String>,
    pub policy_revision: String,
    pub allowed_caller_class: String,
    pub allowed_effect_class: String,
    /// SHA-256 digest over the manifest of allowed tools bound to this
    /// grant (allowed tool names + the source digest that produced them).
    pub manifest_digest: String,
    /// SHA-256 digest of the source code that produced this grant.
    /// Bound into the grant so a tamper between admission and replay
    /// can be detected.
    #[serde(default)]
    pub source_digest: String,
    /// SHA-256 digest of the compiled IR for this program. Bound into
    /// the grant so a tamper between admission and replay can be
    /// detected.
    #[serde(default)]
    pub ir_digest: String,
    /// SHA-256 digest of the contract catalog/version at admission
    /// time. Used to verify the broker has the same contract revision
    /// bound to the grant on every call.
    #[serde(default)]
    pub contract_digest: String,
    /// Canonical JSON for the complete frozen runtime contract snapshot.
    #[serde(default)]
    pub contract_snapshot_json: String,
    pub issued_at: i64,
    pub expires_at: Option<i64>,
    pub revoked_at: Option<i64>,
    pub decision_digest: String,
}

impl ToolAuthorityGrant {
    /// Test/seed constructor that fills the new fields with
    /// empty defaults. Production code should use
    /// `build_authority_grant` so the digest is computed correctly.
    #[allow(clippy::too_many_arguments)]
    pub fn for_test_default(
        schema_version: u16,
        grant_id: impl Into<String>,
        principal_ref: impl Into<String>,
        workspace_id: impl Into<String>,
        workspace_path_policy_id: impl Into<String>,
        session_id: Option<String>,
        agent_id: Option<String>,
        turn_id: Option<String>,
        permission_mode: Option<String>,
        policy_revision: impl Into<String>,
        allowed_caller_class: impl Into<String>,
        allowed_effect_class: impl Into<String>,
        manifest_digest: impl Into<String>,
        issued_at: i64,
        expires_at: Option<i64>,
        revoked_at: Option<i64>,
        decision_digest: impl Into<String>,
    ) -> Self {
        Self {
            schema_version,
            grant_id: grant_id.into(),
            principal_ref: principal_ref.into(),
            workspace_id: workspace_id.into(),
            workspace_path_policy_id: workspace_path_policy_id.into(),
            session_id,
            agent_id,
            turn_id,
            permission_mode,
            policy_revision: policy_revision.into(),
            allowed_caller_class: allowed_caller_class.into(),
            allowed_effect_class: allowed_effect_class.into(),
            manifest_digest: manifest_digest.into(),
            source_digest: String::new(),
            ir_digest: String::new(),
            contract_digest: String::new(),
            contract_snapshot_json: String::new(),
            issued_at,
            expires_at,
            revoked_at,
            decision_digest: decision_digest.into(),
        }
    }

    /// / C-04: Compute the SHA-256 digest over every
    /// security-relevant field of the grant. Includes session/turn/agent
    /// identity, validity timestamps, and the new source/IR/contract
    /// digests so any tamper fails verification.
    pub fn compute_digest(&self) -> String {
        let fields = format!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            self.schema_version,
            self.grant_id,
            self.principal_ref,
            self.workspace_id,
            self.workspace_path_policy_id,
            self.session_id.as_deref().unwrap_or(""),
            self.agent_id.as_deref().unwrap_or(""),
            self.turn_id.as_deref().unwrap_or(""),
            self.permission_mode.as_deref().unwrap_or(""),
            self.policy_revision,
            self.allowed_caller_class,
            self.allowed_effect_class,
            self.manifest_digest,
            self.source_digest,
            self.ir_digest,
            self.contract_digest,
            self.contract_snapshot_json,
            self.issued_at,
            self.expires_at
                .map(|value| value.to_string())
                .unwrap_or_default(),
            self.revoked_at
                .map(|value| value.to_string())
                .unwrap_or_default(),
        );
        format!("{:x}", sha2::Sha256::digest(fields.as_bytes()))
    }

    /// Validate the grant against the current time.
    pub fn is_valid(&self, now: i64) -> bool {
        if self.schema_version != 1 {
            return false;
        }
        if let Some(expires_at) = self.expires_at {
            if now > expires_at {
                return false;
            }
        }
        if let Some(revoked_at) = self.revoked_at {
            if now >= revoked_at {
                return false;
            }
        }
        true
    }

    /// Recompute the grant digest and compare against
    /// `decision_digest`. Returns false if any field has been tampered
    /// with since the original decision.
    pub fn verify_integrity(&self) -> bool {
        self.compute_digest() == self.decision_digest
    }
}

impl ToolProgramExecutionContext {
    /// Construct a minimal valid context for adapters and deterministic
    /// executor fixtures. Production callers should populate the richer
    /// lineage fields before serializing the context.
    pub fn for_workspace(
        workspace_path_policy_id: impl Into<String>,
        correlation_id: impl Into<String>,
    ) -> Self {
        Self {
            schema_version: 1,
            workspace_path_policy_id: workspace_path_policy_id.into(),
            backend_policy: "native_only".into(),
            correlation_id: correlation_id.into(),
            ..Self::default()
        }
    }

    /// Compute a SHA-256 digest over every field a replay
    /// safety gate depends on. Used to populate the execution context
    /// digest in the replay fingerprint.
    pub fn compute_digest(&self) -> String {
        let fields = format!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            self.schema_version,
            self.workspace_path_policy_id,
            self.session_id.as_deref().unwrap_or(""),
            self.turn_id.as_deref().unwrap_or(""),
            self.agent_id.as_deref().unwrap_or(""),
            self.parent_job_id.as_deref().unwrap_or(""),
            self.correlation_id,
            self.backend_policy,
            self.permission_mode.as_deref().unwrap_or(""),
            self.policy_revision.as_deref().unwrap_or(""),
            self.principal_ref.as_deref().unwrap_or(""),
            self.contract_snapshot_json,
            // The delegated-execution ceiling is part of the
            // replay-safety surface. A context whose policy changed must not
            // share a digest with the one it replaced.
            self.sandbox_profile
                .map(|profile| profile.as_str())
                .unwrap_or(""),
            self.network_intent.as_str(),
        );
        format!("{:x}", sha2::Sha256::digest(fields.as_bytes()))
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version == 0 {
            return Err("tool-program execution context has no schema version".into());
        }
        if self.workspace_path_policy_id.is_empty() {
            return Err("tool-program execution context has no path policy identity".into());
        }
        if self.correlation_id.is_empty() {
            return Err("tool-program execution context has no correlation identity".into());
        }
        if self.backend_policy.is_empty() {
            return Err("tool-program execution context has no backend policy".into());
        }
        if self.session_id.is_none() && self.parent_job_id.is_some() {
            return Err("parented tool-program context has no session identity".into());
        }
        Ok(())
    }
}

/// Opaque, stable identifier for a durable job.
///
/// Created at submit time by the daemon and never re-derived. Equality
/// is structural (string compare) and the type is `Hash` so it can be
/// used as a map key. The string content is a UUID v4 produced by the
/// store at creation time, except for a scheduled job, whose id is
/// derived from its occurrence so the same occurrence can never own two
/// jobs (see [`schedule::occurrence_job_id`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct JobId(String);

impl JobId {
    /// Wrap an already-validated identifier. Prefer
    /// [`JobStore::create_job`] for new jobs.
    pub fn new_unchecked(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for JobId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Opaque, stable identifier for a single execution attempt of a job.
///
/// The attempt id is paired with a monotonic `sequence` integer that
/// resets per job. New attempts for the same job always have strictly
/// greater sequences.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AttemptId(String);

impl AttemptId {
    pub fn new_unchecked(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for AttemptId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Opaque, stable identifier for a durable schedule record.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ScheduleId(String);

impl ScheduleId {
    pub fn new_unchecked(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for ScheduleId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Opaque, stable identifier for a job dependency edge.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DependencyId(String);

impl DependencyId {
    pub fn new_unchecked(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for DependencyId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Opaque, stable identifier for a daemon instance lifecycle. Every
/// daemon process generates a fresh `DaemonGeneration` at startup; a
/// running attempt is valid only while its stored generation matches
/// the active daemon generation.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DaemonGeneration(String);

impl DaemonGeneration {
    pub fn new() -> Self {
        Self(uuid::Uuid::new_v4().to_string())
    }

    pub fn new_unchecked(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for DaemonGeneration {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for DaemonGeneration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Top-level classification of a job. New variants are allowed in
/// persisted form; unknown future kinds deserialize into the
/// `Unsupported` catch-all so older daemons can still surface them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    AgentTurn,
    Subagent,
    Build,
    Test,
    Lint,
    Format,
    Shell,
    ManagedProcess,
    Python,
    GitRead,
    GitMutation,
    Research,
    Maintenance,
    /// A Tool Program submission. The executor registry
    /// reports unsupported; the scheduler transitions to
    /// `Blocked` rather than dispatching elsewhere.
    ToolProgram,
    /// Catch-all for forward compatibility. The daemon refuses to
    /// execute these but persists them so newer daemons can pick them
    /// up.
    #[serde(other)]
    Unsupported,
}

/// Durable, explicit target for a CodeGG job.
///
/// The target is selected at job creation time and persisted on the
/// `JobRecord`. CodeGG owns target selection entirely; remote
/// execution substrates never select an alternate target.
///
/// * `Local` (default) — the job runs through the existing local
///   executor kinds. Historical persisted jobs without an explicit
///   target deserialize to `Local`.
/// * `EggworkNode { node_id }` — the job runs on the named Eggwork
///   node whose TLS material lives in daemon configuration. Only the
///   node id is persisted on the job; credentials and endpoints are
///   resolved against the daemon configuration at execute time. The
///   scheduler permit lifetime includes the remote execution.
///
/// Eggwork `busy`, `draining`, capability mismatch, and transport
/// failures are reported back to CodeGG policy. The executor does not
/// select another node.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
// Internally tagged, so the JSON form is `{"kind":"local"}` /
// `{"kind":"eggwork_node","node_id":"builder"}` — the same shape the
// protocol DTO uses. An adjacently tagged representation would nest the
// variant's own `node_id` field under a second `node_id` key and
// disagree with the wire contract.
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum ExecutionTarget {
    /// Default. Job runs through the existing local executor kinds.
    #[default]
    Local,
    /// Job runs on the named Eggwork node. The executor resolves
    /// TLS material against the daemon's `eggwork` configuration
    /// before any upload or execute side effect.
    EggworkNode { node_id: String },
}

impl ExecutionTarget {
    /// Returns the node id if this target is an Eggwork remote target;
    /// `None` for `Local` (the default for historical persisted jobs).
    pub fn eggwork_node_id(&self) -> Option<&str> {
        match self {
            ExecutionTarget::Local => None,
            ExecutionTarget::EggworkNode { node_id } => Some(node_id.as_str()),
        }
    }

    /// Validate the target's identifier bounds. Empty or oversized
    /// node ids are rejected so a malformed target never reaches an
    /// executor.
    pub fn validate(&self) -> Result<(), &'static str> {
        match self {
            ExecutionTarget::Local => Ok(()),
            ExecutionTarget::EggworkNode { node_id } => {
                if node_id.is_empty() {
                    return Err("eggwork node id must not be empty");
                }
                if node_id.len() > 128 {
                    return Err("eggwork node id exceeds 128-byte limit");
                }
                if !node_id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
                {
                    return Err("eggwork node id contains forbidden characters");
                }
                Ok(())
            }
        }
    }
}

impl JobKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            JobKind::AgentTurn => "agent_turn",
            JobKind::Subagent => "subagent",
            JobKind::Build => "build",
            JobKind::Test => "test",
            JobKind::Lint => "lint",
            JobKind::Format => "format",
            JobKind::Shell => "shell",
            JobKind::ManagedProcess => "managed_process",
            JobKind::Python => "python",
            JobKind::GitRead => "git_read",
            JobKind::GitMutation => "git_mutation",
            JobKind::Research => "research",
            JobKind::Maintenance => "maintenance",
            JobKind::ToolProgram => "tool_program",
            JobKind::Unsupported => "unsupported",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s {
            "agent_turn" => JobKind::AgentTurn,
            "subagent" => JobKind::Subagent,
            "build" => JobKind::Build,
            "test" => JobKind::Test,
            "lint" => JobKind::Lint,
            "format" => JobKind::Format,
            "shell" => JobKind::Shell,
            "managed_process" => JobKind::ManagedProcess,
            "python" => JobKind::Python,
            "git_read" => JobKind::GitRead,
            "git_mutation" => JobKind::GitMutation,
            "research" => JobKind::Research,
            "maintenance" => JobKind::Maintenance,
            "tool_program" => JobKind::ToolProgram,
            _ => JobKind::Unsupported,
        }
    }
}

/// Helper to extract source hash from a Python payload.
impl JobPayload {
    /// Return the source hash if this is a Python payload with one.
    pub fn source_hash(&self) -> Option<&str> {
        match self {
            JobPayload::Python { source_hash, .. } => source_hash.as_deref(),
            _ => None,
        }
    }
}

/// Source attribution for a job. Persisted so audit and replay tools
/// can distinguish scheduled firings from interactive submissions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum JobSource {
    Interactive,
    Scheduled {
        schedule_id: ScheduleId,
        occurrence: DateTime<Utc>,
    },
    AgentDelegated,
    Retry {
        prior_attempt_id: AttemptId,
    },
    Maintenance,
    Api,
}

impl JobSource {
    pub fn tag(&self) -> &'static str {
        match self {
            JobSource::Interactive => "interactive",
            JobSource::Scheduled { .. } => "scheduled",
            JobSource::AgentDelegated => "agent_delegated",
            JobSource::Retry { .. } => "retry",
            JobSource::Maintenance => "maintenance",
            JobSource::Api => "api",
        }
    }
}

/// Persisted priority bucket. Affects Phase 5 admission ordering; in
/// Phase 4 priority is recorded and validated but not yet used by a
/// scheduler.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobPriority {
    Urgent,
    Interactive,
    Normal,
    Background,
    Maintenance,
}

impl JobPriority {
    pub fn as_str(&self) -> &'static str {
        match self {
            JobPriority::Urgent => "urgent",
            JobPriority::Interactive => "interactive",
            JobPriority::Normal => "normal",
            JobPriority::Background => "background",
            JobPriority::Maintenance => "maintenance",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s {
            "urgent" => JobPriority::Urgent,
            "interactive" => JobPriority::Interactive,
            "normal" => JobPriority::Normal,
            "background" => JobPriority::Background,
            "maintenance" => JobPriority::Maintenance,
            _ => JobPriority::Normal,
        }
    }
}

/// Resource request metadata persisted before Phase 5 admission exists.
/// Conservative defaults ensure that later scheduler changes do not
/// silently reinterpret old jobs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceRequest {
    pub cpu_weight: u32,
    pub memory_mb_hint: u64,
    pub process_slots: u16,
    pub io_weight: u32,
    pub network_slots: u16,
    pub exclusivity_keys: Vec<String>,
    /// Typed keyed quota slots.
    ///
    /// A quota is a *counted* bound scoped to a host-computed key
    /// (a canonical `WorkspaceId` or an opt-in `RepositoryId`), where an
    /// exclusivity key is a binary mutex over a name. The field is serde-defaulted so a
    /// request persisted before decodes unchanged and keeps its
    /// historical admission.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keyed_quotas: Vec<KeyedQuotaRequest>,
    /// Optional remote resource limits for a job that runs on a named
    /// Eggwork node.
    ///
    /// The fields above are *abstract scheduler tokens*: a CPU weight, a
    /// memory hint, a slot count. They are not physical quantities and are
    /// never translated into the node's cgroup limits — the units do not
    /// correspond. This field is the only place a physical remote limit
    /// may be expressed, and it uses the node's own units.
    ///
    /// Absent means "no remote limits requested", which is exactly the
    /// older behavior.
    #[serde(default)]
    pub remote: Option<RemoteResourceLimits>,
}

impl Default for ResourceRequest {
    fn default() -> Self {
        Self {
            // Scheduler weights use the same units as the default
            // admission budget (single-digit values).  Older defaults
            // used percentages here, which made every default job
            // impossible to admit.
            cpu_weight: 1,
            memory_mb_hint: 256,
            process_slots: 1,
            io_weight: 1,
            network_slots: 0,
            exclusivity_keys: Vec::new(),
            keyed_quotas: Vec::new(),
            remote: None,
        }
    }
}

impl ResourceRequest {
    /// The kind-derived resource policy.
    ///
    /// The policy is *class*-level: it names the resource classes a kind
    /// belongs to without binding their scope. A quota's scope is the
    /// canonical workspace, which only the submission boundary knows;
    /// the boundary binds it. An unbound class request is still
    /// counted — against one shared global bucket — so a request that
    /// never reached the boundary cannot escape the bound.
    pub fn for_kind(kind: JobKind) -> Self {
        let mut request = match kind {
            JobKind::AgentTurn | JobKind::Subagent | JobKind::Research => Self {
                cpu_weight: 1,
                memory_mb_hint: 512,
                process_slots: 1,
                io_weight: 1,
                network_slots: 1,
                exclusivity_keys: Vec::new(),
                keyed_quotas: Vec::new(),
                remote: None,
            },
            JobKind::Build => Self {
                cpu_weight: 3,
                memory_mb_hint: 2048,
                process_slots: 1,
                io_weight: 3,
                network_slots: 0,
                // The legacy global `exclusive:workspace-mutation`
                // key is replaced by the counted, workspace-scoped build
                // class attached below. The key was never checkout-scoped
                // and serialized unrelated workspaces against each other.
                exclusivity_keys: Vec::new(),
                keyed_quotas: Vec::new(),
                remote: None,
            },
            JobKind::Lint => Self {
                cpu_weight: 1,
                memory_mb_hint: 768,
                process_slots: 1,
                io_weight: 1,
                network_slots: 0,
                exclusivity_keys: Vec::new(),
                keyed_quotas: Vec::new(),
                remote: None,
            },
            JobKind::Format => Self {
                cpu_weight: 1,
                memory_mb_hint: 256,
                process_slots: 1,
                io_weight: 1,
                network_slots: 0,
                // See the `Build` arm.
                exclusivity_keys: Vec::new(),
                keyed_quotas: Vec::new(),
                remote: None,
            },
            JobKind::Test => Self {
                cpu_weight: 2,
                memory_mb_hint: 1024,
                process_slots: 1,
                io_weight: 2,
                network_slots: 0,
                exclusivity_keys: Vec::new(),
                keyed_quotas: Vec::new(),
                remote: None,
            },
            JobKind::Shell | JobKind::ManagedProcess => Self {
                cpu_weight: 1,
                memory_mb_hint: 256,
                process_slots: 1,
                io_weight: 1,
                network_slots: 0,
                exclusivity_keys: Vec::new(),
                keyed_quotas: Vec::new(),
                remote: None,
            },
            JobKind::Python => Self {
                cpu_weight: 1,
                memory_mb_hint: 512,
                process_slots: 1,
                io_weight: 1,
                network_slots: 0,
                exclusivity_keys: Vec::new(),
                keyed_quotas: Vec::new(),
                remote: None,
            },
            JobKind::GitRead => Self {
                cpu_weight: 1,
                memory_mb_hint: 128,
                process_slots: 1,
                io_weight: 1,
                network_slots: 0,
                exclusivity_keys: Vec::new(),
                keyed_quotas: Vec::new(),
                remote: None,
            },
            JobKind::GitMutation => Self {
                cpu_weight: 1,
                memory_mb_hint: 256,
                process_slots: 1,
                io_weight: 1,
                network_slots: 0,
                exclusivity_keys: vec!["exclusive:worktree-mutation".to_string()],
                keyed_quotas: Vec::new(),
                remote: None,
            },
            JobKind::Maintenance => Self {
                cpu_weight: 1,
                memory_mb_hint: 128,
                process_slots: 1,
                io_weight: 1,
                network_slots: 0,
                exclusivity_keys: Vec::new(),
                keyed_quotas: Vec::new(),
                remote: None,
            },
            JobKind::ToolProgram => Self {
                cpu_weight: 1,
                memory_mb_hint: 512,
                process_slots: 1,
                io_weight: 1,
                network_slots: 0,
                exclusivity_keys: Vec::new(),
                keyed_quotas: Vec::new(),
                remote: None,
            },
            JobKind::Unsupported => Self::default(),
        };
        request.attach_resource_class(kind);
        request
    }

    /// Attach the resource class a kind belongs to, if any.
    ///
    /// The class is attached with an *unbound* scope; the submission
    /// boundary binds it to the canonical workspace.
    pub fn attach_resource_class(&mut self, kind: JobKind) {
        if let Some(class) = ResourceClass::for_job_kind(kind) {
            self.keyed_quotas
                .retain(|quota| quota.namespace() != Some(class.namespace()));
            self.keyed_quotas.push(KeyedQuotaRequest::unbound(class));
        }
    }
}

/// Retry policy. Persisted at creation time so restart recovery does not
/// reinterpret old jobs against current code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetryPolicy {
    pub max_attempts: u32,
    pub backoff: BackoffPolicy,
    pub retryable_failures: Vec<FailureClass>,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 1,
            backoff: BackoffPolicy::None,
            retryable_failures: Vec::new(),
        }
    }
}

impl RetryPolicy {
    pub fn no_retry() -> Self {
        Self::default()
    }

    pub fn bounded(
        max_attempts: u32,
        backoff: BackoffPolicy,
        retryable: Vec<FailureClass>,
    ) -> Self {
        Self {
            max_attempts: max_attempts.max(1),
            backoff,
            retryable_failures: retryable,
        }
    }
}

/// Backoff strategy for retry attempts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackoffPolicy {
    None,
    Fixed { seconds: u32 },
    Linear { base_seconds: u32 },
    Exponential { base_seconds: u32, max_seconds: u32 },
}

/// Classification of failures used to drive retry eligibility.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureClass {
    Transient,
    Timeout,
    Cancelled,
    Permission,
    Validation,
    Execution,
    Unknown,
}

/// Persisted idempotency classification. The daemon refuses to
/// auto-retry jobs whose persisted idempotency is `NonIdempotent` or
/// `Destructive` regardless of current code defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdempotencyClass {
    ReadOnly,
    SafeRepeat,
    Conditional,
    NonIdempotent,
    Destructive,
}

impl IdempotencyClass {
    pub fn is_retry_eligible(&self) -> bool {
        matches!(
            self,
            IdempotencyClass::ReadOnly | IdempotencyClass::SafeRepeat
        )
    }
}

/// Logical job state. Terminal states never transition except by
/// creating a new job or attempt; transitions go through the
/// `JobStore` API which validates them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Scheduled,
    Queued,
    Running,
    Completed,
    Failed,
    Cancelled,
    TimedOut,
    Interrupted,
    Blocked,
    Expired,
}

impl JobState {
    pub fn as_str(&self) -> &'static str {
        match self {
            JobState::Scheduled => "scheduled",
            JobState::Queued => "queued",
            JobState::Running => "running",
            JobState::Completed => "completed",
            JobState::Failed => "failed",
            JobState::Cancelled => "cancelled",
            JobState::TimedOut => "timed_out",
            JobState::Interrupted => "interrupted",
            JobState::Blocked => "blocked",
            JobState::Expired => "expired",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s {
            "scheduled" => JobState::Scheduled,
            "queued" => JobState::Queued,
            "running" => JobState::Running,
            "completed" => JobState::Completed,
            "failed" => JobState::Failed,
            "cancelled" => JobState::Cancelled,
            "timed_out" => JobState::TimedOut,
            "interrupted" => JobState::Interrupted,
            "blocked" => JobState::Blocked,
            "expired" => JobState::Expired,
            _ => JobState::Failed,
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            JobState::Completed
                | JobState::Failed
                | JobState::Cancelled
                | JobState::TimedOut
                | JobState::Expired
        )
    }

    /// Every state of the enum, in declaration order.
    ///
    /// The domain's own enumeration of its states. Everything that needs a
    /// *set* of job states derives it from this list and from
    /// [`JobState::is_terminal`], so no projection outside the domain
    /// hand-maintains one.
    ///
    /// `scripts/check_job_state_terminality_agreement.py` checks that this
    /// list stays in step with the enum, so a new variant cannot be added
    /// without the projections being updated.
    pub const ALL: &'static [JobState] = &[
        JobState::Scheduled,
        JobState::Queued,
        JobState::Running,
        JobState::Completed,
        JobState::Failed,
        JobState::Cancelled,
        JobState::TimedOut,
        JobState::Interrupted,
        JobState::Blocked,
        JobState::Expired,
    ];

    /// The states the domain calls terminal.
    ///
    /// Derived from [`JobState::is_terminal`], so the list and the predicate
    /// cannot disagree. A query that wants "the jobs that are finished" asks
    /// for this and not for a hand-written list.
    pub fn terminal_states() -> Vec<JobState> {
        Self::ALL
            .iter()
            .copied()
            .filter(|state| state.is_terminal())
            .collect()
    }

    /// The states the domain does **not** call terminal.
    ///
    /// The exact complement of [`JobState::terminal_states`]. A job in one of
    /// these states is not finished, and — because an interrupted attempt may
    /// still be requeued — may still run: the scheduler's recovery path
    /// requeues an interrupted job through the `Interrupted -> Queued` edge.
    pub fn non_terminal_states() -> Vec<JobState> {
        Self::ALL
            .iter()
            .copied()
            .filter(|state| !state.is_terminal())
            .collect()
    }
}

/// Per-attempt state. Mirrors job state but is namespaced for execution
/// attempts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttemptState {
    Created,
    Admitted,
    Running,
    Completed,
    Failed,
    Cancelled,
    TimedOut,
    Interrupted,
}

impl AttemptState {
    pub fn as_str(&self) -> &'static str {
        match self {
            AttemptState::Created => "created",
            AttemptState::Admitted => "admitted",
            AttemptState::Running => "running",
            AttemptState::Completed => "completed",
            AttemptState::Failed => "failed",
            AttemptState::Cancelled => "cancelled",
            AttemptState::TimedOut => "timed_out",
            AttemptState::Interrupted => "interrupted",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s {
            "created" => AttemptState::Created,
            "admitted" => AttemptState::Admitted,
            "running" => AttemptState::Running,
            "completed" => AttemptState::Completed,
            "failed" => AttemptState::Failed,
            "cancelled" => AttemptState::Cancelled,
            "timed_out" => AttemptState::TimedOut,
            "interrupted" => AttemptState::Interrupted,
            _ => AttemptState::Failed,
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            AttemptState::Completed
                | AttemptState::Failed
                | AttemptState::Cancelled
                | AttemptState::TimedOut
                | AttemptState::Interrupted
        )
    }
}

/// Typed job payload variants. Persisted as JSON for forward
/// compatibility; secret material is never embedded (use credential
/// references).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum JobPayload {
    AgentTurn {
        prompt: String,
        agent: String,
        model: Option<String>,
        /// Deterministic WorkOrder occurrence retry identity.
        /// Additive: legacy payloads decode as `None` and fail closed at
        /// coordinator reconciliation (which also checks the occurrence
        /// linkage before submitting).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        submission_key: Option<String>,
    },
    Subagent {
        prompt: String,
        agent: String,
        #[serde(default)]
        model: Option<String>,
        parent_id: Option<String>,
        denied_tools: Vec<String>,
        allowed_paths: Vec<String>,
        max_tool_calls: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_approval_mode: Option<crate::approval::ApprovalMode>,
    },
    /// Scheduler payload carrying canonical durable agent ownership. The
    /// legacy `Subagent` variant remains readable for standalone callers and
    /// historical jobs; daemon TaskTool submissions use this envelope so the
    /// executor never has to derive identity from a job id.
    SubagentRun {
        prompt: String,
        agent: String,
        #[serde(default)]
        model: Option<String>,
        parent_id: Option<String>,
        denied_tools: Vec<String>,
        allowed_paths: Vec<String>,
        max_tool_calls: Option<u32>,
        task_id: crate::identity::AgentTaskId,
        run_id: crate::identity::AgentRunId,
        delegation_key: String,
        /// Host-validated immutable Git base for a convergence child.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base_commit: Option<String>,
        /// Where the run is placed.
        ///
        /// Additive: a payload written before the placement existed decodes
        /// as `Auto`, which is the isolated-worktree default the run had
        /// anyway. The shared profile is opt-in and is never inferred.
        #[serde(default)]
        placement: crate::run_placement::RunPlacement,
        /// Session-relative default directory captured by the dispatching
        /// turn; a child applies it beneath its own authorized workspace.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        default_working_directory: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_approval_mode: Option<crate::approval::ApprovalMode>,
    },
    Test {
        command: String,
        argv: Vec<String>,
        cwd: Option<String>,
        scope: Option<String>,
        /// Historical parent run for an explicit rerun. Credentials and
        /// other sensitive inputs are never carried in this payload.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_run_id: Option<crate::run_store::RunId>,
        /// Accepted sandbox ceiling captured before scheduler admission.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sandbox_profile: Option<crate::approval::SandboxProfile>,
        /// Authenticated per-principal network intent captured before scheduler admission.
        #[serde(default)]
        network_intent: crate::approval::NetworkIntent,
    },
    ManagedArgv {
        argv: Vec<String>,
        cwd: Option<String>,
        /// Accepted filesystem profile ceiling captured before scheduler
        /// admission. The executor uses it as a ceiling and refuses a
        /// constrained job if its sandbox request is absent. Legacy and
        /// operator jobs omit it and decode as `None`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sandbox_profile: Option<crate::approval::SandboxProfile>,
        /// Authenticated per-principal network intent captured before
        /// scheduler admission. Legacy payloads decode as the unrestricted
        /// intent, which is the historical behavior of this payload.
        #[serde(default)]
        network_intent: crate::approval::NetworkIntent,
    },
    Shell {
        command: String,
        argv: Option<Vec<String>>,
        cwd: Option<String>,
        /// Accepted filesystem profile ceiling captured before scheduler
        /// admission. The executor uses it as a ceiling and refuses a
        /// constrained job if its sandbox request is absent. Legacy and
        /// operator jobs omit it and decode as `None`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sandbox_profile: Option<crate::approval::SandboxProfile>,
        /// Authenticated per-principal network intent captured before
        /// scheduler admission. Legacy payloads decode as the unrestricted
        /// intent, which is the historical behavior of this payload.
        #[serde(default)]
        network_intent: crate::approval::NetworkIntent,
    },
    Python {
        script_path: String,
        args: Vec<String>,
        mode: String,
        /// Inline source body. When present, the executor materializes
        /// from this rather than `script_path`. Small scripts are
        /// inlined directly; larger ones are stored via the content-
        /// addressed source store and referenced by `source_ref`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<String>,
        /// SHA-256 hex digest of the source body. Required when `source`
        /// is `Some`; verified before execution and on restart recovery.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source_hash: Option<String>,
        /// Explicit logical-invocation retry identity. Distinct model tool
        /// calls carry distinct keys even when their source text is equal;
        /// a transport retry of one call reuses its key. Never derived from
        /// source content alone, so identical source can run more than once.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        submission_key: Option<String>,
        /// Workspace-relative CWD for execution.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        /// Effective timeout in seconds.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_secs: Option<u64>,
        /// Accepted filesystem profile captured at the model tool boundary.
        /// The executor uses it as a ceiling and refuses a constrained job
        /// if its sandbox request is absent. Legacy/operator jobs omit it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sandbox_profile: Option<crate::approval::SandboxProfile>,
        /// Authenticated per-principal network intent captured before scheduler admission.
        #[serde(default)]
        network_intent: crate::approval::NetworkIntent,
    },
    Git {
        argv: Vec<String>,
        cwd: Option<String>,
    },
    Research {
        query: String,
        max_depth: Option<u32>,
    },
    /// Tool Program submission payload. Contains immutable references
    /// and hashes rather than unbounded source or tool schemas.
    ToolProgram {
        /// The Tool Program domain ID.
        program_id: String,
        /// Explicit logical-invocation retry identity. This is never derived
        /// from source content, so identical source can be deliberately run
        /// more than once.
        #[serde(default)]
        invocation_key: String,
        /// SHA-256 digest of the frozen source content.
        source_digest: String,
        /// SHA-256 digest of the compiled IR (set after compilation).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ir_digest: Option<String>,
        /// Authority digest at submission time.
        authority_digest: String,
        /// Serialized immutable execution context. Old payloads decode as
        /// `None` and fail closed at executor admission.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        execution_context_json: Option<String>,
        /// Submission key for idempotency.
        submission_key: String,
        /// Whether the parent waits for the terminal result or receives a
        /// durable terminal notification.
        #[serde(default = "default_tool_program_execution_mode")]
        execution_mode: String,
        /// Workspace-local immutable source reference. The executor must
        /// verify this reference against `source_digest` before execution.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source_ref: Option<String>,
        /// Byte length of the referenced source body.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source_length: Option<u64>,
        /// Frozen Tool Broker manifest. An empty list is retained for
        /// compatibility with old persisted jobs and denies all calls.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        allowed_tools: Vec<String>,
        /// C-01/C-03: Pre-computed authority grant serialized as JSON.
        /// Built at submission time from the real permission/path-policy
        /// decision. The executor must deserialize and verify this grant
        /// rather than fabricating a replacement.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        authority_grant_json: Option<String>,
    },
    Maintenance {
        task: String,
    },
}

fn default_tool_program_execution_mode() -> String {
    "foreground".into()
}

/// Payload for a new job submission. Converted into a [`JobRecord`] by
/// [`JobStore::create_job`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewJob {
    pub workspace_id: WorkspaceId,
    pub session_id: Option<String>,
    pub turn_id: Option<String>,
    pub kind: JobKind,
    pub source: JobSource,
    pub priority: JobPriority,
    pub payload: JobPayload,
    pub resource_request: ResourceRequest,
    pub timeout: Option<Duration>,
    pub retry_policy: RetryPolicy,
    pub idempotency: IdempotencyClass,
    pub not_before: Option<DateTime<Utc>>,
    pub deadline: Option<DateTime<Utc>>,
    pub schedule_id: Option<ScheduleId>,
    pub depends_on: Vec<JobId>,
    /// Parent job correlation for descendant lineage.
    pub parent_job_id: Option<JobId>,
    pub parent_attempt_id: Option<AttemptId>,
    pub parent_call_id: Option<String>,
    /// Parent program ID for Tool Program child lineage.
    pub parent_program_id: Option<String>,
    /// Parent instruction sequence for canonical child identity.
    pub parent_instruction_sequence: Option<u32>,
    /// Typed relation kind for child lineage.
    pub relation_kind: Option<String>,
    /// Durable execution target selected before any remote
    /// invocation. Defaults to [`ExecutionTarget::Local`] for
    /// callers that do not specify one.
    pub target: ExecutionTarget,
}

impl NewJob {
    pub fn default_resource_for_kind(kind: JobKind) -> ResourceRequest {
        ResourceRequest::for_kind(kind)
    }
}

/// Optional structured error recorded on an attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobErrorRecord {
    pub class: FailureClass,
    pub message: String,
    pub transient: bool,
}

/// Logical job record persisted by [`JobStore`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobRecord {
    pub job_id: JobId,
    pub workspace_id: WorkspaceId,
    pub session_id: Option<String>,
    pub turn_id: Option<String>,
    pub kind: JobKind,
    pub source: JobSource,
    pub priority: JobPriority,
    pub payload: JobPayload,
    pub resource_request: ResourceRequest,
    pub timeout: Option<Duration>,
    pub retry_policy: RetryPolicy,
    pub idempotency: IdempotencyClass,
    pub state: JobState,
    pub current_attempt_id: Option<AttemptId>,
    pub attempt_count: u32,
    pub not_before: Option<DateTime<Utc>>,
    pub deadline: Option<DateTime<Utc>>,
    pub schedule_id: Option<ScheduleId>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub terminal_at: Option<DateTime<Utc>>,
    pub cancel_requested_at: Option<DateTime<Utc>>,
    pub cancel_reason: Option<String>,
    pub depends_on: Vec<JobId>,
    /// Parent job correlation for descendant lineage.
    pub parent_job_id: Option<JobId>,
    pub parent_attempt_id: Option<AttemptId>,
    pub parent_call_id: Option<String>,
    /// Parent program ID for Tool Program child lineage.
    pub parent_program_id: Option<String>,
    /// Parent instruction sequence for canonical child identity.
    pub parent_instruction_sequence: Option<u32>,
    /// Typed relation kind for child lineage.
    pub relation_kind: Option<String>,
    /// Durable execution target. Persisted with the job and read on
    /// every dispatch. Historical jobs without an explicit target
    /// deserialize to [`ExecutionTarget::Local`].
    #[serde(default)]
    pub target: ExecutionTarget,
    /// Free-form metadata persisted alongside the job (tool name, run
    /// identifier, etc.). Not used by the queue state machine.
    #[serde(default)]
    pub labels: HashMap<String, String>,
}

/// Per-attempt record persisted by [`JobStore`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobAttempt {
    pub attempt_id: AttemptId,
    pub job_id: JobId,
    pub sequence: u32,
    pub state: AttemptState,
    pub daemon_generation: DaemonGeneration,
    pub executor: Option<String>,
    pub run_id: Option<RunId>,
    pub heartbeat_at: Option<DateTime<Utc>>,
    pub started_at: Option<DateTime<Utc>>,
    pub completed_at: Option<DateTime<Utc>>,
    pub error: Option<JobErrorRecord>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// Optional bounded provenance for a remote execution substrate
    /// The serialized form is a JSON document with
    /// `node_id`, `execution_id`, `generation`, and `lease_id`.
    /// Stored before the remote handle is relied on for
    /// reconciliation, restart, or cancel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_handle: Option<RemoteExecutionHandle>,
    /// Immutable, attempt-scoped source identity captured at the execution input boundary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_subject: Option<ExecutionSubjectProvenance>,
}

/// CodeGG-native source identity. This intentionally has no Eggplan dependency.
///
/// Schema history:
///
/// - v1: native `dirty_digest` only. Historical v1 rows remain readable;
///   clean v1 still translates to a bound Eggplan subject, but dirty v1
///   cannot satisfy bound exact-subject evidence because it lacks the
///   Eggplan-native digest.
/// - v2: retains the CodeGG-native `dirty_digest` and may carry
///   `eggplan_dirty_digest`, the exact Eggplan-compatible dirty digest
///   captured at execution time. The two digests use intentionally
///   different encodings and are never compared to each other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutionSubjectRevision {
    pub schema_version: u16,
    pub subject_kind: ExecutionSubjectKind,
    pub repository_identity: String,
    pub revision: String,
    pub state: ExecutionSubjectState,
    pub dirty_digest: Option<String>,
    /// Exact Eggplan-compatible dirty digest (`sha256:<64-lowercase-hex>`)
    /// captured at execution time. Present only on v2 dirty revisions
    /// whose workspace had repository-local Eggplan state; never derived
    /// from [`Self::dirty_digest`], never backfilled from the current
    /// worktree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eggplan_dirty_digest: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionSubjectKind {
    Git,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionSubjectState {
    Clean,
    Dirty,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutionSubjectProvenance {
    pub schema_version: u16,
    pub captured: Option<ExecutionSubjectRevision>,
    pub sealed: Option<ExecutionSubjectRevision>,
    pub disposition: ExecutionSubjectDisposition,
    pub seal_kind: ExecutionSubjectSealKind,
    pub unavailable_reason: Option<ExecutionSubjectUnavailableReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub materialization: Option<ExecutionSubjectMaterialization>,
}

/// Bounded integrity and completeness metadata for a materialized remote input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutionSubjectMaterialization {
    pub manifest_digest: String,
    pub complete: bool,
    pub skipped_non_regular: u32,
    pub skipped_oversize: u32,
}

impl ExecutionSubjectProvenance {
    pub const SCHEMA_VERSION: u16 = 1;
    pub const MAX_SERIALIZED_BYTES: usize = 4096;
    pub fn validate_started(&self) -> bool {
        self.schema_version == Self::SCHEMA_VERSION
            && self.disposition == ExecutionSubjectDisposition::Started
            && self.sealed.is_none()
            && self.materialization.is_none()
            && self
                .captured
                .as_ref()
                .is_none_or(ExecutionSubjectRevision::validate)
            && (self.captured.is_some() || self.unavailable_reason.is_some())
    }
    pub fn validate_sealed(&self) -> bool {
        if self.schema_version != Self::SCHEMA_VERSION
            || self.disposition == ExecutionSubjectDisposition::Started
        {
            return false;
        }
        if self.captured.as_ref().is_some_and(|s| !s.validate())
            || self.sealed.as_ref().is_some_and(|s| !s.validate())
        {
            return false;
        }
        match self.disposition {
            ExecutionSubjectDisposition::Stable => {
                self.captured.is_some()
                    && self.captured == self.sealed
                    && self.unavailable_reason.is_none()
                    && self.materialization.as_ref().is_none_or(|m| {
                        m.manifest_digest.len() == 64
                            && m.manifest_digest
                                .bytes()
                                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                            && m.complete
                            && m.skipped_non_regular == 0
                            && m.skipped_oversize == 0
                    })
            }
            ExecutionSubjectDisposition::Drifted => {
                self.captured.is_some() && self.sealed.is_some() && self.captured != self.sealed
            }
            ExecutionSubjectDisposition::Unavailable => {
                self.unavailable_reason.is_some()
                    && (self.sealed.is_none()
                        || (self.unavailable_reason
                            == Some(ExecutionSubjectUnavailableReason::MaterializationIncomplete)
                            && self.captured.as_ref() == self.sealed.as_ref()))
                    && self.materialization.as_ref().is_none_or(|m| {
                        m.manifest_digest.len() == 64
                            && m.manifest_digest
                                .bytes()
                                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                            && (!m.complete
                                || (m.skipped_non_regular == 0 && m.skipped_oversize == 0))
                    })
            }
            ExecutionSubjectDisposition::Started => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionSubjectDisposition {
    Started,
    Stable,
    Drifted,
    Unavailable,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionSubjectSealKind {
    LiveExecutionEnd,
    SnapshotMaterialized,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionSubjectUnavailableReason {
    NotGit,
    LegacyMissingProvenance,
    CaptureFailed,
    BoundsExceeded,
    UnsafePath,
    MaterializationIncomplete,
}

impl ExecutionSubjectRevision {
    pub const SCHEMA_VERSION: u16 = 2;
    /// Historical schema version: native `dirty_digest` only, no
    /// `eggplan_dirty_digest`. Still accepted by [`Self::validate`]; dirty
    /// v1 rows fail closed for bound exact-subject evidence downstream.
    pub const SCHEMA_VERSION_V1: u16 = 1;
    /// Required form of [`Self::eggplan_dirty_digest`]: Eggplan's
    /// `sha256:<64-lowercase-hex>` dirty-manifest encoding. This is a plain
    /// string-shape check; `codegg-core` takes no Eggplan crate dependency.
    pub fn is_valid_eggplan_dirty_digest(value: &str) -> bool {
        let Some(rest) = value.strip_prefix("sha256:") else {
            return false;
        };
        rest.len() == 64
            && rest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }
    pub fn validate(&self) -> bool {
        if self.schema_version != Self::SCHEMA_VERSION
            && self.schema_version != Self::SCHEMA_VERSION_V1
        {
            return false;
        }
        if !(!self.repository_identity.is_empty()
            && self.repository_identity.len() <= 256
            && (self.repository_identity.starts_with("codegg-workspace:")
                || self.repository_identity.starts_with("repository:"))
            && !self.repository_identity.contains('/')
            && !self.repository_identity.contains('\\')
            && (self.revision.len() == 40 || self.revision.len() == 64)
            && self
                .revision
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
        {
            return false;
        }
        match self.state {
            ExecutionSubjectState::Clean => {
                self.dirty_digest.is_none() && self.eggplan_dirty_digest.is_none()
            }
            ExecutionSubjectState::Dirty => {
                let native_ok = self.dirty_digest.as_ref().is_some_and(|d| {
                    d.len() == 64
                        && d.bytes()
                            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                });
                if !native_ok {
                    return false;
                }
                match self.eggplan_dirty_digest.as_deref() {
                    // v1 never carried the Eggplan field.
                    Some(_) if self.schema_version == Self::SCHEMA_VERSION_V1 => false,
                    Some(digest) => Self::is_valid_eggplan_dirty_digest(digest),
                    None => true,
                }
            }
        }
    }

    /// Lossless projection to Eggplan's five-field `SubjectRevision`
    /// shape for the adapter and golden fixtures. Verified against
    /// Eggplan HEAD `47e6f11` (`SubjectState::{Clean, Dirty}` serialize
    /// as `"clean"`/`"dirty"`). No production dependency on
    /// `eggplan-repo`; constructs the Eggplan value from the
    /// durable CodeGG record.
    pub fn to_eggplan_fields(&self) -> EggplanSubjectFields {
        EggplanSubjectFields {
            subject_kind: "git".to_string(),
            repository_id: self.repository_identity.clone(),
            revision: self.revision.clone(),
            state: match self.state {
                ExecutionSubjectState::Clean => "clean".to_string(),
                ExecutionSubjectState::Dirty => "dirty".to_string(),
            },
            dirty_digest: self.dirty_digest.clone(),
        }
    }
}

/// Reviewed-fixture view of Eggplan's five-field `SubjectRevision`.
/// The adapter constructs the Eggplan value from the durable
/// CodeGG record; this struct pins the wire shape in golden tests.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EggplanSubjectFields {
    pub subject_kind: String,
    pub repository_id: String,
    pub revision: String,
    pub state: String,
    pub dirty_digest: Option<String>,
}

/// Persisted provenance for one remote execution handle. Survives
/// daemon restart so a CodeGG attempt can reconcile against the same
/// remote identity or conservatively mark itself interrupted.
///
/// The shape is intentionally narrow: only the bounded identifiers
/// needed to find, renew, or cancel one accepted remote execution.
/// No endpoint, certificate, or credential material is stored here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteExecutionHandle {
    /// Schema version of this handle envelope. Bumped if a new field
    /// is added; older daemons ignore unknown fields under
    /// `serde(default)`.
    pub schema_version: u16,
    /// Stable node identifier this attempt is bound to (matches
    /// `ExecutionTarget::EggworkNode::node_id`).
    pub node_id: String,
    /// Eggwork execution id. Maps one-to-one to the CodeGG attempt.
    pub execution_id: String,
    /// Eggwork generation. Stable for this CodeGG attempt.
    pub generation: u64,
    /// Eggwork lease id (bearer token for control operations).
    pub lease_id: String,
}

impl RemoteExecutionHandle {
    /// Current schema version. The first public revision is `1`.
    pub const SCHEMA_VERSION: u16 = 1;

    /// Build the durable handle from one canonical identity tuple.
    ///
    /// The caller MUST pass the exact execution id, generation, and lease
    /// id of the live Eggwork `ExecutionHandle` accepted by the node.
    /// Eggwork fences cancel/renew on the accepted lease token, so the
    /// durable record must copy that token verbatim — never mint a second
    /// random lease. This constructor takes the tuple as already-validated
    /// strings so the single-source invariant is structural: there is no
    /// code path here that can generate a divergent token.
    pub fn from_parts(
        node_id: String,
        execution_id: String,
        generation: u64,
        lease_id: String,
    ) -> Self {
        Self {
            schema_version: Self::SCHEMA_VERSION,
            node_id,
            execution_id,
            generation,
            lease_id,
        }
    }
}

/// Reason attached to a cancellation request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CancelReason {
    pub requested_by: String,
    pub reason: String,
}

impl CancelReason {
    pub fn new(requested_by: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            requested_by: requested_by.into(),
            reason: reason.into(),
        }
    }
}

/// Result of [`JobStore::request_cancel`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CancelResult {
    pub job_id: JobId,
    pub state: CancelOutcome,
    pub terminal: bool,
}

/// Outcome of a cancellation request, reflecting the deterministic
/// precedence rules in the plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CancelOutcome {
    /// Cancellation was applied immediately because no attempt had
    /// started yet.
    Cancelled,
    /// Cancellation was marked as requested; the executor will be
    /// notified.
    Requested,
    /// The job was already terminal; cancellation was rejected.
    AlreadyTerminal,
}

/// Policy applied during daemon generation recovery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryPolicy {
    pub requeue_read_only: bool,
    pub requeue_safe_repeat: bool,
    pub requeue_conditional: bool,
    pub requeue_non_idempotent: bool,
    pub requeue_destructive: bool,
}

impl Default for RecoveryPolicy {
    fn default() -> Self {
        Self {
            requeue_read_only: true,
            requeue_safe_repeat: true,
            requeue_conditional: false,
            requeue_non_idempotent: false,
            requeue_destructive: false,
        }
    }
}

/// Report summarizing a recovery pass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryReport {
    pub interrupted_attempts: u32,
    pub requeued_jobs: u32,
    pub terminal_jobs: u32,
    pub schedules_reconciled: u32,
}

/// Parameters for finishing an attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptCompletion {
    pub attempt_id: AttemptId,
    pub state: AttemptState,
    pub error: Option<JobErrorRecord>,
    pub run_id: Option<RunId>,
}

/// Storage trait for the durable job control plane. Implementations are
/// responsible for persisting every lifecycle transition before or
/// atomically with externally visible state changes.
#[async_trait]
// Stable >=1.99 flags the #[must_use] injected by the async-trait expansion
// (the desugared future is already must_use). Suppressed at the macro site;
// no behavior change.
#[allow(clippy::double_must_use)]
pub trait JobStore: Send + Sync {
    /// Persist a new job. Returns the assigned record including its
    /// generated `JobId`.
    async fn create_job(&self, spec: NewJob) -> Result<JobRecord, JobStoreError>;

    /// Persist host-owned labels for a newly created job before it is exposed
    /// to the scheduler. Custom stores must opt in explicitly; silently
    /// dropping provenance would make evidence correlation unsafe.
    async fn set_job_labels(
        &self,
        _id: &JobId,
        _labels: HashMap<String, String>,
    ) -> Result<JobRecord, JobStoreError> {
        Err(JobStoreError::InvalidPayload(
            "job labels are unsupported by this store".to_string(),
        ))
    }

    /// Create a job and attach host-owned labels before the caller can enqueue
    /// it. The built-in stores override the label write with their native
    /// persistence implementation; the default keeps custom stores
    /// source-compatible while failing closed for non-empty labels.
    async fn create_job_with_labels(
        &self,
        spec: NewJob,
        labels: HashMap<String, String>,
    ) -> Result<JobRecord, JobStoreError> {
        if labels.is_empty() {
            return self.create_job(spec).await;
        }
        let job = self.create_job(spec).await?;
        self.set_job_labels(&job.job_id, labels).await
    }

    /// Fetch a job by id.
    async fn get_job(&self, id: &JobId) -> Result<Option<JobRecord>, JobStoreError>;

    /// Fetch multiple jobs in one store operation where supported. The
    /// default keeps custom stores source-compatible.
    async fn get_jobs(&self, ids: &[JobId]) -> Result<Vec<JobRecord>, JobStoreError> {
        let mut records = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(record) = self.get_job(id).await? {
                records.push(record);
            }
        }
        Ok(records)
    }

    /// Filter jobs according to `query`.
    async fn list_jobs(&self, query: JobStoreQuery) -> Result<Vec<JobSummary>, JobStoreError>;

    /// Count jobs grouped by kind for the requested states. The default is
    /// intentionally compatible with custom stores; durable stores can push
    /// this aggregation into their backing database.
    async fn count_jobs_by_kind_state(
        &self,
        states: &[JobState],
    ) -> Result<std::collections::BTreeMap<String, usize>, JobStoreError> {
        let summaries = self
            .list_jobs(crate::jobs::store::JobStoreQuery {
                states: states.to_vec(),
                ..Default::default()
            })
            .await?;
        let mut counts = std::collections::BTreeMap::new();
        for summary in summaries {
            *counts.entry(summary.kind.as_str().to_string()).or_insert(0) += 1;
        }
        Ok(counts)
    }

    /// List full job records according to `query`. Implementations with a
    /// durable backing store should override this to fetch the records in a
    /// single operation; the default preserves compatibility for custom
    /// stores.
    async fn list_job_records(
        &self,
        query: JobStoreQuery,
    ) -> Result<Vec<JobRecord>, JobStoreError> {
        let summaries = self.list_jobs(query).await?;
        let mut records = Vec::with_capacity(summaries.len());
        for summary in summaries {
            if let Some(record) = self.get_job(&summary.job_id).await? {
                records.push(record);
            }
        }
        Ok(records)
    }

    /// List all attempts for a job, ordered by sequence ascending.
    async fn list_attempts(&self, job_id: &JobId) -> Result<Vec<JobAttempt>, JobStoreError>;

    /// Move a job from `Scheduled` or `Blocked` to `Queued`. Validates
    /// the transition.
    async fn enqueue(&self, id: &JobId) -> Result<JobRecord, JobStoreError>;

    /// Transition the job to `Running` and create a fresh attempt
    /// under `generation`. Returns the attempt record. The job must
    /// currently be `Queued` or `Running` (for a retry), and must not
    /// already have a non-terminal attempt.
    async fn begin_attempt(
        &self,
        id: &JobId,
        generation: &DaemonGeneration,
    ) -> Result<JobAttempt, JobStoreError>;

    /// Transition an attempt from `Created`/`Admitted` to `Running`.
    async fn mark_attempt_running(&self, attempt_id: &AttemptId) -> Result<(), JobStoreError>;

    /// Persist the selected executor before process/agent dispatch. The
    /// default implementation keeps custom test stores source-compatible;
    /// the built-in stores persist it for recovery and auditability.
    async fn set_attempt_executor(
        &self,
        _attempt_id: &AttemptId,
        _executor: &str,
    ) -> Result<(), JobStoreError> {
        Ok(())
    }

    /// Persist remote execution provenance for an attempt before it is
    /// relied on for reconciliation, restart, or cancel. The default
    /// implementation keeps custom test stores source-compatible; the
    /// built-in stores serialize the bounded handle so it survives a
    /// daemon restart. `None` clears any previously persisted handle.
    async fn set_attempt_remote_handle(
        &self,
        _attempt_id: &AttemptId,
        _handle: Option<&RemoteExecutionHandle>,
    ) -> Result<(), JobStoreError> {
        Ok(())
    }

    /// Persist execution input provenance before dispatch and seal it once the input boundary ends.
    async fn set_attempt_source_subject_started(
        &self,
        _attempt_id: &AttemptId,
        _provenance: &ExecutionSubjectProvenance,
    ) -> Result<(), JobStoreError> {
        Ok(())
    }
    async fn seal_attempt_source_subject(
        &self,
        _attempt_id: &AttemptId,
        _provenance: &ExecutionSubjectProvenance,
    ) -> Result<(), JobStoreError> {
        Ok(())
    }

    /// Persist attempt heart-beat at `at`.
    async fn record_heartbeat(
        &self,
        attempt_id: &AttemptId,
        at: DateTime<Utc>,
    ) -> Result<(), JobStoreError>;

    /// Persist attempt+job completion atomically. The attempt state is
    /// propagated to the job (e.g. Completed → Completed).
    async fn finish_attempt(
        &self,
        completion: AttemptCompletion,
    ) -> Result<JobRecord, JobStoreError>;

    /// Persist a cancellation request. Honours the deterministic
    /// precedence rules: queued → cancelled; running → request recorded
    /// and reported to caller; terminal → rejected.
    async fn request_cancel(
        &self,
        id: &JobId,
        reason: CancelReason,
    ) -> Result<CancelResult, JobStoreError>;

    /// Persist a retry decision for a non-terminal job. Creates a new
    /// attempt under the supplied generation. Returns the new attempt.
    async fn retry_job(
        &self,
        id: &JobId,
        generation: &DaemonGeneration,
        prior_attempt_id: &AttemptId,
    ) -> Result<JobAttempt, JobStoreError>;

    /// Persist a `Blocked` job whose dependencies are not yet satisfied.
    async fn block_job(&self, id: &JobId) -> Result<JobRecord, JobStoreError>;

    /// Reconcile a daemon-generation restart: any attempt whose stored
    /// `daemon_generation` does not match `stale` and is in a
    /// non-terminal state is marked `Interrupted` and the parent job
    /// either requeues or transitions to `Failed` according to policy.
    async fn recover_generation(
        &self,
        stale: &DaemonGeneration,
        policy: &RecoveryPolicy,
    ) -> Result<RecoveryReport, JobStoreError>;

    /// Find all non-terminal jobs that are direct
    /// descendants of `parent_job_id` (i.e. their `parent_job_id`
    /// field matches). Returns job summaries for active descendants
    /// that can be cancelled.
    async fn find_descendants(
        &self,
        parent_job_id: &JobId,
    ) -> Result<Vec<JobSummary>, JobStoreError> {
        let _ = parent_job_id;
        Ok(vec![])
    }

    /// Cancel all non-terminal descendants of a parent
    /// job. Returns the best-effort number of descendants that were
    /// cancelled or had cancellation requested. The descendant snapshot
    /// and individual cancellation requests can race with other lifecycle
    /// transitions, so this count is not a reservation or guarantee.
    /// Used by the scheduler when a parent reaches a terminal state
    /// (timeout, cancel, daemon-generation abandonment) to ensure
    /// descendants do not outlive the parent.
    async fn cancel_descendants(
        &self,
        parent_job_id: &JobId,
        reason: CancelReason,
    ) -> Result<u32, JobStoreError> {
        let _ = parent_job_id;
        let _ = reason;
        Ok(0)
    }
}

/// Errors emitted by `JobStore` implementations.
#[derive(Debug, Error)]
pub enum JobStoreError {
    #[error("storage failure: {0}")]
    Storage(#[from] StorageError),

    #[error("job '{0}' not found")]
    JobNotFound(String),

    #[error("attempt '{0}' not found")]
    AttemptNotFound(String),

    #[error("invalid transition for job '{job}': {from:?} -> {to:?}")]
    InvalidTransition {
        job: String,
        from: JobState,
        to: JobState,
    },

    #[error("invalid transition for attempt '{attempt}': {from:?} -> {to:?}")]
    InvalidAttemptTransition {
        attempt: String,
        from: AttemptState,
        to: AttemptState,
    },

    #[error("job '{0}' already has an active attempt '{1}'")]
    JobAlreadyRunning(String, String),

    #[error("job '{0}' is already terminal in state {1:?}")]
    AlreadyTerminal(String, JobState),

    #[error("job '{0}' is not yet eligible (not_before in the future)")]
    NotYetEligible(String),

    #[error("job '{0}' past deadline")]
    PastDeadline(String),

    #[error("serialization failure: {0}")]
    Serialization(String),

    #[error("invalid payload: {0}")]
    InvalidPayload(String),

    #[error("concurrent modification of job '{0}'")]
    Conflict(String),
}

/// Recovery entry point. Performs a single recovery pass using the
/// provided job store. Returns the [`RecoveryReport`] summarizing the
/// pass. Intended to be invoked once at daemon startup.
pub async fn recover_at_startup(
    store: &Arc<dyn JobStore>,
    stale_generation: &DaemonGeneration,
    policy: &RecoveryPolicy,
) -> Result<RecoveryReport, JobStoreError> {
    store.recover_generation(stale_generation, policy).await
}

/// Re-export for backward compat with newtypes used elsewhere.
pub type JobError = JobStoreError;

// `Arc<Mutex<()>>` is used as an in-process fairness primitive in the
// in-memory store; reference it here to silence dead-code warnings on
// minimal build configurations where the in-memory variant is unused.
#[allow(dead_code)]
fn _ensure_async_mutex_used(_m: &AsyncMutex<()>) {}
#[allow(dead_code)]
fn _ensure_pathbuf_used(_p: PathBuf) {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn subagent_payloads_carry_parent_approval_mode_without_breaking_legacy_json() {
        use crate::approval::ApprovalMode;
        let run = JobPayload::SubagentRun {
            prompt: "p".into(),
            agent: "worker".into(),
            model: None,
            parent_id: None,
            denied_tools: vec![],
            allowed_paths: vec![],
            max_tool_calls: None,
            task_id: crate::identity::AgentTaskId::new(),
            run_id: crate::identity::AgentRunId::new(),
            delegation_key: "dk".into(),
            base_commit: None,
            placement: Default::default(),
            default_working_directory: None,
            parent_approval_mode: Some(ApprovalMode::Yolo),
        };
        let run_json = serde_json::to_value(&run).expect("serialize delegated run");
        assert_eq!(run_json["parent_approval_mode"], serde_json::json!("yolo"));
        assert_eq!(
            serde_json::from_value::<JobPayload>(run_json.clone()).expect("round trip run"),
            run
        );
        let mut legacy_run = run_json;
        legacy_run
            .as_object_mut()
            .expect("payload object")
            .remove("parent_approval_mode");
        let decoded: JobPayload =
            serde_json::from_value(legacy_run).expect("legacy delegated run decodes");
        assert!(
            matches!(
                decoded,
                JobPayload::SubagentRun {
                    parent_approval_mode: None,
                    ..
                }
            ),
            "legacy delegated runs default to no captured parent mode"
        );

        let legacy = JobPayload::Subagent {
            prompt: "p".into(),
            agent: "a".into(),
            model: None,
            parent_id: None,
            denied_tools: vec![],
            allowed_paths: vec![],
            max_tool_calls: None,
            parent_approval_mode: None,
        };
        let legacy_json = serde_json::to_value(&legacy).expect("serialize legacy subagent");
        assert!(
            legacy_json.get("parent_approval_mode").is_none(),
            "None omits the additive field"
        );
        assert_eq!(
            serde_json::from_value::<JobPayload>(legacy_json).expect("round trip legacy subagent"),
            legacy
        );
        let yolo = JobPayload::Subagent {
            prompt: "p".into(),
            agent: "a".into(),
            model: None,
            parent_id: None,
            denied_tools: vec![],
            allowed_paths: vec![],
            max_tool_calls: None,
            parent_approval_mode: Some(ApprovalMode::Yolo),
        };
        let yolo_json = serde_json::to_value(&yolo).expect("serialize yolo subagent");
        assert_eq!(yolo_json["parent_approval_mode"], serde_json::json!("yolo"));
        assert_eq!(
            serde_json::from_value::<JobPayload>(yolo_json).expect("round trip yolo subagent"),
            yolo
        );
    }

    #[test]
    fn terminal_state_sets_agree_with_is_terminal_for_every_variant() {
        let terminal = JobState::terminal_states();
        let non_terminal = JobState::non_terminal_states();
        for state in JobState::ALL {
            assert_eq!(
                terminal.contains(state),
                state.is_terminal(),
                "{state:?} is in the terminal set but the domain disagrees"
            );
            assert_eq!(
                non_terminal.contains(state),
                !state.is_terminal(),
                "{state:?} is in the non-terminal set but the domain disagrees"
            );
        }
        assert!(
            terminal.iter().all(|state| state.is_terminal()),
            "the terminal set must hold only states the domain calls terminal"
        );
        assert!(
            non_terminal.iter().all(|state| !state.is_terminal()),
            "the non-terminal set must hold only states the domain does not call terminal"
        );
    }

    #[test]
    fn the_two_state_sets_partition_every_variant() {
        let terminal: HashSet<JobState> = JobState::terminal_states().into_iter().collect();
        let non_terminal: HashSet<JobState> = JobState::non_terminal_states().into_iter().collect();
        assert!(
            terminal.is_disjoint(&non_terminal),
            "a state cannot be both terminal and not terminal"
        );
        assert_eq!(
            terminal.len() + non_terminal.len(),
            JobState::ALL.len(),
            "the two sets must cover every variant exactly once"
        );
        assert_eq!(
            terminal.len(),
            JobState::ALL
                .iter()
                .filter(|state| state.is_terminal())
                .count(),
            "the terminal set must be exactly the states the predicate names"
        );
    }

    #[test]
    fn the_domain_enumeration_covers_every_variant() {
        let enumerated: HashSet<JobState> = JobState::ALL.iter().copied().collect();
        let variants: HashSet<JobState> = [
            JobState::Scheduled,
            JobState::Queued,
            JobState::Running,
            JobState::Completed,
            JobState::Failed,
            JobState::Cancelled,
            JobState::TimedOut,
            JobState::Interrupted,
            JobState::Blocked,
            JobState::Expired,
        ]
        .into_iter()
        .collect();
        assert_eq!(
            enumerated, variants,
            "the domain's enumeration must cover exactly the enum's variants"
        );
    }

    #[test]
    fn typed_ids_roundtrip_through_strings() {
        let job = JobId::new_unchecked("job-1");
        let attempt = AttemptId::new_unchecked("att-1");
        let sched = ScheduleId::new_unchecked("sched-1");
        let dep = DependencyId::new_unchecked("dep-1");
        let gen = DaemonGeneration::new();
        assert_eq!(job.as_str(), "job-1");
        assert_eq!(attempt.as_str(), "att-1");
        assert_eq!(sched.as_str(), "sched-1");
        assert_eq!(dep.as_str(), "dep-1");
        assert!(!gen.as_str().is_empty());
    }

    #[test]
    fn job_kind_string_roundtrip() {
        for kind in [
            JobKind::AgentTurn,
            JobKind::Subagent,
            JobKind::Build,
            JobKind::Test,
            JobKind::Lint,
            JobKind::Format,
            JobKind::Shell,
            JobKind::ManagedProcess,
            JobKind::Python,
            JobKind::GitRead,
            JobKind::GitMutation,
            JobKind::Research,
            JobKind::Maintenance,
        ] {
            assert_eq!(JobKind::from_str_lossy(kind.as_str()), kind);
        }
        // Forward-compatible unknown kinds deserialize to Unsupported.
        assert_eq!(JobKind::from_str_lossy("future_kind"), JobKind::Unsupported);
    }

    #[test]
    fn job_state_string_roundtrip() {
        for state in [
            JobState::Scheduled,
            JobState::Queued,
            JobState::Running,
            JobState::Completed,
            JobState::Failed,
            JobState::Cancelled,
            JobState::TimedOut,
            JobState::Interrupted,
            JobState::Blocked,
            JobState::Expired,
        ] {
            assert_eq!(job_state_to_str(state), state.as_str());
            assert_eq!(JobState::from_str_lossy(state.as_str()), state);
        }
    }

    #[test]
    fn attempt_state_string_roundtrip() {
        for state in [
            AttemptState::Created,
            AttemptState::Admitted,
            AttemptState::Running,
            AttemptState::Completed,
            AttemptState::Failed,
            AttemptState::Cancelled,
            AttemptState::TimedOut,
            AttemptState::Interrupted,
        ] {
            assert_eq!(attempt_state_to_str(state), state.as_str());
            assert_eq!(AttemptState::from_str_lossy(state.as_str()), state);
        }
    }

    #[test]
    fn terminal_states_are_terminal() {
        assert!(JobState::Completed.is_terminal());
        assert!(JobState::Failed.is_terminal());
        assert!(JobState::Cancelled.is_terminal());
        assert!(JobState::TimedOut.is_terminal());
        assert!(JobState::Expired.is_terminal());
        assert!(!JobState::Queued.is_terminal());
        assert!(!JobState::Running.is_terminal());
        assert!(!JobState::Scheduled.is_terminal());
        assert!(!JobState::Blocked.is_terminal());
        assert!(!JobState::Interrupted.is_terminal());

        assert!(AttemptState::Completed.is_terminal());
        assert!(AttemptState::Failed.is_terminal());
        assert!(AttemptState::Cancelled.is_terminal());
        assert!(AttemptState::TimedOut.is_terminal());
        assert!(AttemptState::Interrupted.is_terminal());
        assert!(!AttemptState::Running.is_terminal());
        assert!(!AttemptState::Created.is_terminal());
        assert!(!AttemptState::Admitted.is_terminal());
    }

    #[test]
    fn idempotency_retry_eligibility() {
        assert!(IdempotencyClass::ReadOnly.is_retry_eligible());
        assert!(IdempotencyClass::SafeRepeat.is_retry_eligible());
        assert!(!IdempotencyClass::Conditional.is_retry_eligible());
        assert!(!IdempotencyClass::NonIdempotent.is_retry_eligible());
        assert!(!IdempotencyClass::Destructive.is_retry_eligible());
    }

    #[test]
    fn resource_request_defaults_are_safe() {
        let req = ResourceRequest::default();
        assert_eq!(req.cpu_weight, 1);
        assert_eq!(req.memory_mb_hint, 256);
        assert_eq!(req.process_slots, 1);
        assert_eq!(req.network_slots, 0);
    }

    #[test]
    fn resource_request_for_kind_is_conservative() {
        let agent = ResourceRequest::for_kind(JobKind::AgentTurn);
        assert!(agent.network_slots >= 1);
        let format = ResourceRequest::for_kind(JobKind::Format);
        // The build class carries a counted, workspace-scoped quota
        // rather than the legacy *global* exclusivity key, which
        // serialized every build in every workspace.
        assert!(format
            .exclusivity_keys
            .iter()
            .all(|k| k != "exclusive:workspace-mutation"));
        assert_eq!(format.keyed_quotas.len(), 1);
        assert_eq!(format.keyed_quotas[0].namespace(), Some("build"));
        let git = ResourceRequest::for_kind(JobKind::GitMutation);
        assert!(git
            .exclusivity_keys
            .iter()
            .any(|k| k == "exclusive:worktree-mutation"));
    }

    #[test]
    fn retry_policy_no_retry_helper() {
        let p = RetryPolicy::no_retry();
        assert_eq!(p.max_attempts, 1);
        assert!(p.retryable_failures.is_empty());
    }

    #[test]
    fn retry_policy_bounded_helper_clamps_max_attempts() {
        let p = RetryPolicy::bounded(0, BackoffPolicy::None, vec![FailureClass::Transient]);
        assert_eq!(p.max_attempts, 1);
        let p2 = RetryPolicy::bounded(3, BackoffPolicy::None, vec![]);
        assert_eq!(p2.max_attempts, 3);
    }

    #[test]
    fn job_source_tags() {
        assert_eq!(JobSource::Interactive.tag(), "interactive");
        assert_eq!(JobSource::Maintenance.tag(), "maintenance");
        assert_eq!(JobSource::Api.tag(), "api");
        assert_eq!(
            JobSource::Scheduled {
                schedule_id: ScheduleId::new_unchecked("s"),
                occurrence: chrono::Utc::now(),
            }
            .tag(),
            "scheduled"
        );
        assert_eq!(
            JobSource::Retry {
                prior_attempt_id: AttemptId::new_unchecked("a")
            }
            .tag(),
            "retry"
        );
        assert_eq!(JobSource::AgentDelegated.tag(), "agent_delegated");
    }

    #[test]
    fn cancel_reason_helper() {
        let r = CancelReason::new("user", "abort");
        assert_eq!(r.requested_by, "user");
        assert_eq!(r.reason, "abort");
    }

    #[test]
    fn daemon_generation_unique() {
        let a = DaemonGeneration::new();
        let b = DaemonGeneration::new();
        assert_ne!(a, b);
        assert!(!a.as_str().is_empty());
    }

    #[test]
    fn resource_keys_dedupe() {
        let mut keys: HashSet<String> = HashSet::new();
        keys.insert("a".to_string());
        keys.insert("a".to_string());
        keys.insert("b".to_string());
        assert_eq!(keys.len(), 2);
    }

    #[test]
    fn payload_serializes_as_tagged_enum() {
        let payload = JobPayload::AgentTurn {
            prompt: "hi".to_string(),
            agent: "build".to_string(),
            model: None,
            submission_key: None,
        };
        let json = serde_json::to_value(&payload).unwrap();
        assert_eq!(json["kind"], "agent_turn");
        assert_eq!(json["prompt"], "hi");
        assert_eq!(json["agent"], "build");
    }

    #[test]
    fn legacy_test_and_python_payloads_default_to_unrestricted_network() {
        let legacy_test: JobPayload = serde_json::from_value(serde_json::json!({
            "kind": "test",
            "command": "cargo test",
            "argv": ["cargo", "test"],
            "cwd": null,
            "scope": null
        }))
        .expect("legacy test payload remains readable");
        assert!(matches!(
            legacy_test,
            JobPayload::Test {
                network_intent: crate::approval::NetworkIntent::LegacyUnrestricted,
                ..
            }
        ));

        let legacy_python: JobPayload = serde_json::from_value(serde_json::json!({
            "kind": "python",
            "script_path": "script.py",
            "args": [],
            "mode": "verify"
        }))
        .expect("legacy Python payload remains readable");
        assert!(matches!(
            legacy_python,
            JobPayload::Python {
                network_intent: crate::approval::NetworkIntent::LegacyUnrestricted,
                ..
            }
        ));
    }

    #[test]
    fn new_job_default_resource_for_kind() {
        let req = NewJob::default_resource_for_kind(JobKind::Build);
        assert_eq!(req.cpu_weight, 3);
    }

    #[test]
    fn attempt_completion_clone_eq() {
        let comp = AttemptCompletion {
            attempt_id: AttemptId::new_unchecked("a"),
            state: AttemptState::Completed,
            error: None,
            run_id: None,
        };
        assert_eq!(comp.clone(), comp);
    }

    #[test]
    fn execution_subject_schema_rejects_inconsistent_clean_dirty_shapes() {
        let clean = ExecutionSubjectRevision {
            schema_version: 1,
            subject_kind: ExecutionSubjectKind::Git,
            repository_identity: "codegg-workspace:ws-1".into(),
            revision: "a".repeat(40),
            state: ExecutionSubjectState::Clean,
            dirty_digest: None,
            eggplan_dirty_digest: None,
        };
        assert!(clean.validate());
        let mut invalid = clean.clone();
        invalid.dirty_digest = Some("b".repeat(64));
        assert!(!invalid.validate());
        let mut dirty = clean;
        dirty.state = ExecutionSubjectState::Dirty;
        dirty.dirty_digest = Some("b".repeat(64));
        assert!(dirty.validate());
    }

    #[test]
    fn incomplete_materialization_cannot_be_stable_evidence() {
        let subject = ExecutionSubjectRevision {
            schema_version: 1,
            subject_kind: ExecutionSubjectKind::Git,
            repository_identity: "codegg-workspace:ws-test".into(),
            revision: "a".repeat(40),
            state: ExecutionSubjectState::Clean,
            dirty_digest: None,
            eggplan_dirty_digest: None,
        };
        let incomplete = ExecutionSubjectProvenance {
            schema_version: 1,
            captured: Some(subject.clone()),
            sealed: Some(subject),
            disposition: ExecutionSubjectDisposition::Unavailable,
            seal_kind: ExecutionSubjectSealKind::SnapshotMaterialized,
            unavailable_reason: Some(ExecutionSubjectUnavailableReason::MaterializationIncomplete),
            materialization: Some(ExecutionSubjectMaterialization {
                manifest_digest: "b".repeat(64),
                complete: false,
                skipped_non_regular: 1,
                skipped_oversize: 0,
            }),
        };
        assert!(incomplete.validate_sealed());
        let mut false_stable = incomplete;
        false_stable.disposition = ExecutionSubjectDisposition::Stable;
        false_stable.unavailable_reason = None;
        assert!(!false_stable.validate_sealed());
    }

    #[test]
    fn subject_provenance_requires_stable_equality_and_drift_difference() {
        let subject = ExecutionSubjectRevision {
            schema_version: 1,
            subject_kind: ExecutionSubjectKind::Git,
            repository_identity: "codegg-workspace:ws-1".into(),
            revision: "a".repeat(40),
            state: ExecutionSubjectState::Clean,
            dirty_digest: None,
            eggplan_dirty_digest: None,
        };
        let stable = ExecutionSubjectProvenance {
            schema_version: 1,
            captured: Some(subject.clone()),
            sealed: Some(subject.clone()),
            disposition: ExecutionSubjectDisposition::Stable,
            seal_kind: ExecutionSubjectSealKind::LiveExecutionEnd,
            unavailable_reason: None,
            materialization: None,
        };
        assert!(stable.validate_sealed());
        let mut drifted = stable;
        drifted.disposition = ExecutionSubjectDisposition::Drifted;
        assert!(!drifted.validate_sealed());
    }

    // ── Nested provenance schema v2 ───────────────────────────────────

    fn v2_dirty_revision() -> ExecutionSubjectRevision {
        ExecutionSubjectRevision {
            schema_version: ExecutionSubjectRevision::SCHEMA_VERSION,
            subject_kind: ExecutionSubjectKind::Git,
            repository_identity: "codegg-workspace:ws-1".into(),
            revision: "a".repeat(40),
            state: ExecutionSubjectState::Dirty,
            dirty_digest: Some("b".repeat(64)),
            eggplan_dirty_digest: Some(format!("sha256:{}", "c".repeat(64))),
        }
    }

    #[test]
    fn revision_v1_parse_validate_roundtrip() {
        // Historical v1 JSON has no Eggplan field and must stay readable.
        let json = serde_json::json!({
            "schema_version": 1,
            "subject_kind": "git",
            "repository_identity": "codegg-workspace:ws-1",
            "revision": "a".repeat(40),
            "state": "dirty",
            "dirty_digest": "b".repeat(64),
        });
        let revision: ExecutionSubjectRevision = serde_json::from_value(json).unwrap();
        assert_eq!(revision.schema_version, 1);
        assert_eq!(revision.eggplan_dirty_digest, None);
        assert!(revision.validate());
        let roundtrip: ExecutionSubjectRevision =
            serde_json::from_value(serde_json::to_value(&revision).unwrap()).unwrap();
        assert_eq!(roundtrip, revision);
    }

    #[test]
    fn revision_v2_clean_and_dirty_shapes() {
        let mut clean = v2_dirty_revision();
        clean.state = ExecutionSubjectState::Clean;
        clean.dirty_digest = None;
        clean.eggplan_dirty_digest = None;
        assert!(clean.validate());
        // Clean must not carry either digest.
        let mut clean_with_native = clean.clone();
        clean_with_native.dirty_digest = Some("b".repeat(64));
        assert!(!clean_with_native.validate());
        let mut clean_with_eggplan = clean.clone();
        clean_with_eggplan.eggplan_dirty_digest = Some(format!("sha256:{}", "c".repeat(64)));
        assert!(!clean_with_eggplan.validate());

        // Dirty v2 with both digests is the stable shape.
        let dirty = v2_dirty_revision();
        assert!(dirty.validate());
        let roundtrip: ExecutionSubjectRevision =
            serde_json::from_value(serde_json::to_value(&dirty).unwrap()).unwrap();
        assert_eq!(roundtrip, dirty);

        // Dirty v2 without the Eggplan digest is valid but fails closed
        // later at bound translation (legacy-shaped provenance).
        let mut native_only = dirty.clone();
        native_only.eggplan_dirty_digest = None;
        assert!(native_only.validate());
    }

    #[test]
    fn revision_v2_rejects_malformed_eggplan_digest() {
        let mut revision = v2_dirty_revision();
        for bad in [
            "c".repeat(64),
            format!("sha256:{}", "C".repeat(64)),
            format!("sha256:{}", "c".repeat(63)),
            "sha256:xyz".to_string(),
            String::new(),
        ] {
            revision.eggplan_dirty_digest = Some(bad);
            assert!(!revision.validate(), "malformed digest must be rejected");
        }
        // v1 must never carry the Eggplan field.
        let mut v1 = v2_dirty_revision();
        v1.schema_version = ExecutionSubjectRevision::SCHEMA_VERSION_V1;
        assert!(!v1.validate());
        v1.eggplan_dirty_digest = None;
        assert!(v1.validate());
        // Unknown schema versions are rejected.
        for version in [0, 3, 7, u16::MAX] {
            let mut unknown = v2_dirty_revision();
            unknown.schema_version = version;
            assert!(!unknown.validate(), "schema {version} must be rejected");
        }
        // Unknown JSON fields are still rejected.
        let mut json = serde_json::to_value(v2_dirty_revision()).unwrap();
        json["unexpected_field"] = serde_json::Value::Bool(true);
        assert!(serde_json::from_value::<ExecutionSubjectRevision>(json).is_err());
    }

    #[test]
    fn revision_v2_start_seal_equality_and_drift() {
        let start = v2_dirty_revision();
        let sealed_same = start.clone();
        assert_eq!(start, sealed_same);
        // An Eggplan-digest change between start and seal is Drifted: the
        // derived equality carries the v2 field with no extra plumbing.
        let mut sealed_changed = start.clone();
        sealed_changed.eggplan_dirty_digest = Some(format!("sha256:{}", "d".repeat(64)));
        assert!(sealed_changed.validate());
        assert_ne!(start, sealed_changed);
        // A native-digest change is likewise Drifted.
        let mut sealed_native_changed = start.clone();
        sealed_native_changed.dirty_digest = Some("e".repeat(64));
        assert_ne!(start, sealed_native_changed);
    }
}
