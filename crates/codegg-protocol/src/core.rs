use serde::{Deserialize, Serialize};

use crate::document::{self, DocumentSnapshotDto, DocumentTransactionDto};
use crate::dto::{
    CancelResultDto, ConfigDiagnosticDto, ContinuationGrantDto, JobAttemptDto, JobQueryDto,
    JobRecordDto, JobSubmitDto, JobSummaryDto, ManagedWorktreeDto, NodeTelemetryDto,
    ProjectDeleteRequestDto, ProjectDetailsDto, ProjectHealthDto, ProjectRegisterRequestDto,
    ProjectSummaryDto, ProjectUpdateRequestDto, ProjectWorkspaceSummaryDto, RecoveryReportDto,
    RemoteHostAddRequestDto, RemoteHostSummaryDto, RunQueryDto, RunRecordDto, RunSummaryDto,
    ScheduleCreateDto, ScheduleRecordDto, ScheduleSummaryDto, SessionBindingDto,
    WorkspaceRegisterRemoteRequestDto, WorkspaceServiceHealthDto,
};
use crate::provider::{
    ConnectionDetailDto, ConnectionProvisioningStatusDto, ConnectionRefreshStatusDto,
    ConnectionRotateChange, ConnectionRotateStatusDto, CreateEggpoolConnectionRequest,
    CreateEggpoolConnectionResult, CreateProviderConnectionRequest, CreateProviderConnectionResult,
    ProviderConnectionImportReportDto, ProviderConnectionScope, ProviderConnectionSummaryDto,
    ProviderModelDto, ProviderOAuthFlowDto, ProviderSetupEntryDto, PurgeOutcome, SecretInput,
    SecretInputRef, SessionLifecycleProjection, SessionSelectionDto, UpdateSessionSelectionRequest,
};
use crate::workspace_files;

/// Core protocol version.
///
/// Bumped to 2 in Phase 15: `CoreEvent::PluginUiEffect` now carries a
/// typed [`crate::ui::UiEffectEnvelope`] (with explicit source) rather
/// than flat fields, making plugin UI transport frontend-neutral and
/// uniformly validated across the bus, event log, and remote replay
/// path. Old clients that ignore unknown variants remain
/// forward-compatible.
pub const PROTOCOL_VERSION: u32 = 2;
pub const ASSET_REFRESH_CAPABILITY: &str = "runtime_assets.refresh.v1";
pub const PROJECT_CATALOG_CAPABILITY: &str = "project_catalog.v1";
pub const PROJECT_INIT_CAPABILITY: &str = "project_init.publish.v1";
pub const MAX_PROJECT_INIT_DRAFT_BYTES: usize = 128 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MediaPartDto {
    pub media_type: String,
    pub handle: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProjectInitOperationDto {
    Create,
    Update,
    Noop,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectInitEvidenceDto {
    pub source: String,
    pub fact: String,
    pub confidence: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectInitDiagnosticDto {
    pub source: String,
    pub message: String,
}

/// Bounded proposal returned by daemon-side repository analysis. The opaque
/// token is absent for a no-op and never contains filesystem authority.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectInitDraftDto {
    pub project_id: String,
    pub workspace_id: String,
    pub operation: ProjectInitOperationDto,
    #[serde(default)]
    pub draft_token: Option<String>,
    pub target_relative_path: String,
    #[serde(default)]
    pub observed_target_digest: Option<String>,
    pub candidate_markdown: String,
    pub unified_diff: String,
    #[serde(default)]
    pub evidence: Vec<ProjectInitEvidenceDto>,
    #[serde(default)]
    pub diagnostics: Vec<ProjectInitDiagnosticDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RequestEnvelope<T> {
    pub protocol_version: u32,
    /// For `TurnSubmit` and `SessionPromptSubmit`, this is the durable
    /// submission identity. A retry after an uncertain response must reuse it.
    pub request_id: String,
    pub payload: T,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetDto {
    pub id: String,
    pub description: String,
    pub command: String,
    pub tag: Vec<String>,
    pub output: String,
    pub folders: Vec<String>,
    pub favorite: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub device_id: String,
    pub deleted: bool,
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetUpsertDto {
    #[serde(default)]
    pub id: Option<String>,
    pub description: String,
    pub command: String,
    pub tag: Vec<String>,
    pub output: String,
    pub folders: Vec<String>,
    pub favorite: bool,
    #[serde(default)]
    pub expected_revision: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetDeleteDto {
    pub id: String,
    pub expected_revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetImportDto {
    pub path: String,
    pub origin_library: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetExportDto {
    pub path: String,
    pub overwrite: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetImportRefusalDto {
    pub name: String,
    pub field: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetImportReportDto {
    pub path: String,
    pub imported: u32,
    pub skipped: u32,
    pub refused: u32,
    pub refusals: Vec<SnippetImportRefusalDto>,
    pub omitted_refusals: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetExportReportDto {
    pub path: String,
    pub records: u32,
    pub folders: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SnippetErrorDto {
    DescriptionBound {
        max_bytes: usize,
    },
    CommandBound {
        max_bytes: usize,
    },
    TagCountBound {
        max_tags: usize,
    },
    TagBound {
        max_bytes: usize,
    },
    RecordCountBound {
        max_records: usize,
    },
    TotalCommandBytesBound {
        max_bytes: usize,
    },
    RevisionConflict {
        id: String,
        expected: Option<u64>,
        current: Option<u64>,
    },
    CreateWithRevision,
    RevisionOutOfRange,
    RevisionExhausted,
    NotFound {
        id: String,
    },
    AlreadyDeleted {
        id: String,
    },
    AmbiguousDescription {
        description: String,
        ids: Vec<String>,
    },
    Unavailable {
        message: String,
    },
}

/// Bounded project/workspace runtime-asset refresh protocol surface. Asset
/// bodies and absolute paths stay local to the daemon and are never carried
/// in these DTOs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AssetRefreshScopeDto {
    pub project_id: String,
    pub workspace_id: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AssetRefreshReasonDto {
    Startup,
    ProjectActivation,
    SessionLifecycle,
    Manual,
    Reload,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AssetRefreshOutcomeDto {
    Published,
    Retained,
    Cancelled,
    Invalid,
    Coalesced,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AssetRefreshRequestDto {
    pub scope: AssetRefreshScopeDto,
    #[serde(default = "default_manual_refresh_reason")]
    pub reason: AssetRefreshReasonDto,
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AssetRefreshReportDto {
    pub scope: AssetRefreshScopeDto,
    pub reason: AssetRefreshReasonDto,
    pub outcome: AssetRefreshOutcomeDto,
    #[serde(default)]
    pub generation: Option<u64>,
    #[serde(default)]
    pub previous_generation: Option<u64>,
    #[serde(default)]
    pub fingerprint: Option<String>,
    #[serde(default)]
    pub added: Vec<String>,
    #[serde(default)]
    pub removed: Vec<String>,
    #[serde(default)]
    pub changed: Vec<String>,
    #[serde(default)]
    pub shadowed: Vec<String>,
    #[serde(default)]
    pub invalid: Vec<String>,
    #[serde(default)]
    pub retained: Vec<String>,
    #[serde(default)]
    pub diagnostics: Vec<String>,
    #[serde(default)]
    pub coalesced: bool,
    pub completed_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AssetRefreshStatusDto {
    pub scope: AssetRefreshScopeDto,
    #[serde(default)]
    pub generation: Option<u64>,
    #[serde(default)]
    pub fingerprint: Option<String>,
    #[serde(default)]
    pub last_success_at_ms: Option<i64>,
    pub in_flight: bool,
    #[serde(default)]
    pub last_outcome: Option<AssetRefreshOutcomeDto>,
    #[serde(default)]
    pub last_diagnostics: Vec<String>,
}

fn default_manual_refresh_reason() -> AssetRefreshReasonDto {
    AssetRefreshReasonDto::Manual
}

/// Append-only audit foundation: bounded query/page/export DTOs.
///
/// Structural metadata only; content bodies are referenced by digest/handle
/// and expire independently under a separate retention policy. Unknown
/// action/visibility strings degrade safely in readers (they are stored as
/// opaque strings and never fail a page decode).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuditQueryRequestDto {
    pub project_id: String,
    #[serde(default)]
    pub action_filter: Option<String>,
    #[serde(default)]
    pub principal_filter: Option<String>,
    #[serde(default)]
    pub from_seq: Option<u64>,
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuditExportRequestDto {
    pub project_id: String,
    #[serde(default)]
    pub action_filter: Option<String>,
    #[serde(default)]
    pub principal_filter: Option<String>,
    #[serde(default)]
    pub from_seq: Option<u64>,
    #[serde(default)]
    pub limit: Option<u32>,
}

/// Wire shape of one structural audit event. Bodies are never embedded;
/// readers fetch them through the bounded body handle when retention
/// still holds them.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuditEventDto {
    pub seq: u64,
    pub event_id: String,
    pub action: String,
    pub visibility: String,
    pub actor_principal: String,
    pub auth_method: String,
    pub transport_class: String,
    pub policy: String,
    pub decision_id: String,
    pub correlation_id: String,
    #[serde(default)]
    pub causation_parent: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub turn_id: Option<String>,
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(default)]
    pub job_id: Option<String>,
    #[serde(default)]
    pub worktree_id: Option<String>,
    #[serde(default)]
    pub provider_connection_id: Option<String>,
    #[serde(default)]
    pub metadata: std::collections::BTreeMap<String, String>,
    pub metadata_digest: String,
    #[serde(default)]
    pub content_digest: Option<String>,
    #[serde(default)]
    pub body_ref: Option<String>,
    #[serde(default)]
    pub body_expires_at: Option<i64>,
    pub time_created: i64,
}

/// Capability negotiation for the audit surface. Clients MUST clamp
/// query/export limits to these bounds before sending.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuditCapabilitiesDto {
    pub supported: bool,
    pub max_query_limit: u32,
    pub max_export_events: u32,
    pub max_metadata_entries: u32,
    pub max_metadata_total_bytes: u32,
    pub max_body_bytes: u32,
}

/// Project-scoped ephemeral presence leases.
///
/// Presence is a liveness projection only. It never authorizes an
/// operation, never becomes durable history, and never carries secrets,
/// file content, prompts, or reasoning. Principals are always derived
/// server-side from the transport-bound connection; request DTOs carry
/// only locators (`project_id`, `session_id`) plus a semantic activity
/// enum. Snapshots are bounded and privacy-filtered: unauthorized
/// callers receive the same `project_not_found` shape as a genuinely
/// absent project.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum PresenceActivityDto {
    Active,
    Idle,
    Observing,
    AgentRunning,
}

impl PresenceActivityDto {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Idle => "idle",
            Self::Observing => "observing",
            Self::AgentRunning => "agent_running",
        }
    }

    /// Parse a wire activity name, failing closed on unknown input.
    /// Unknown values degrade to `None` at the daemon boundary so a
    /// forward-compatible client cannot inject a privileged state.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "active" => Some(Self::Active),
            "idle" => Some(Self::Idle),
            "observing" => Some(Self::Observing),
            "agent_running" => Some(Self::AgentRunning),
            _ => None,
        }
    }
}

/// Heartbeat/update request for the caller's own presence contribution.
///
/// The principal and client identity are derived server-side from the
/// trusted connection and MUST NOT appear in this DTO. `session_id` is
/// optional: `None` marks project-level presence (connected but not
/// attached), `Some` marks one attached session contribution.
/// `connection_generation` is a per-connection monotonic generation bumped
/// on every reconnect; a late heartbeat carrying an older generation than
/// the stored contribution is rejected.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PresenceHeartbeatRequestDto {
    pub project_id: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default = "default_presence_activity")]
    pub activity: PresenceActivityDto,
    #[serde(default)]
    pub connection_generation: u64,
}

fn default_presence_activity() -> PresenceActivityDto {
    PresenceActivityDto::Active
}

/// One aggregated principal row in a project presence snapshot.
///
/// Aggregation across that principal's clients/sessions is
/// deterministic: activity is the maximum rank
/// (`agent_running > active > observing > idle`), sessions are the
/// sorted union truncated to the advertised bound, and `last_active_ms`
/// is the maximum contribution timestamp.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PresencePrincipalDto {
    pub principal_id: String,
    pub activity: PresenceActivityDto,
    pub client_count: usize,
    #[serde(default)]
    pub session_ids: Vec<String>,
    pub last_active_ms: i64,
}

/// Bounded privacy-filtered snapshot of one project's live presence.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PresenceSnapshotDto {
    pub project_id: String,
    pub as_of_ms: i64,
    #[serde(default)]
    pub principals: Vec<PresencePrincipalDto>,
    #[serde(default)]
    pub truncated: bool,
}

/// Capability negotiation for the presence surface.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PresenceCapabilitiesDto {
    pub supported: bool,
    pub protocol_version: u32,
    pub lease_ttl_secs: u64,
    pub idle_after_secs: u64,
    pub heartbeat_interval_hint_secs: u64,
    pub max_principals_per_project: usize,
    pub max_sessions_per_principal: usize,
    pub max_contributions: usize,
}

/// Project-scoped channel/message protocol.
///
/// Chat is project communication, not general chat. Channels and messages
/// are daemon-owned durable state scoped to one project; every operation
/// requires `project.chat` on the owning project so unauthorized callers
/// cannot enumerate channels, read messages, or infer existence (denials
/// use the same `project_not_found` shape as a genuinely absent project).
/// Message bodies are bounded inert text: free text never executes
/// privileged work. Secrets are redacted at the daemon boundary before
/// durable write; large content uses handles/artifacts owned elsewhere.
pub const CHAT_CAPABILITY: &str = "chat.v1";
pub const CHAT_PROTOCOL_VERSION: u32 = 1;

/// Kind of CodeGG object named by a message reference. References are
/// opaque locators resolved under the recipient's project authorization;
/// display hints carry no authority.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ChatReferenceKindDto {
    Session,
    AgentRun,
    Job,
    Commit,
    Artifact,
    Worktree,
    Run,
}

/// One typed reference to a CodeGG object attached to a message.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatReferenceDto {
    pub kind: ChatReferenceKindDto,
    pub target_id: String,
    #[serde(default)]
    pub display_hint: Option<String>,
}

/// Wire shape of one durable project-chat message.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatMessageDto {
    pub message_id: String,
    pub channel_id: String,
    pub project_id: String,
    pub seq: u64,
    pub author_principal: String,
    #[serde(default)]
    pub author_agent: Option<String>,
    pub body: String,
    #[serde(default)]
    pub reply_to: Option<String>,
    #[serde(default)]
    pub thread_root: Option<String>,
    #[serde(default)]
    pub mentions: Vec<String>,
    #[serde(default)]
    pub references: Vec<ChatReferenceDto>,
    pub revision: u64,
    pub redacted: bool,
    pub created_at_ms: i64,
    #[serde(default)]
    pub edited_at_ms: Option<i64>,
}

/// Wire shape of one durable project channel.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatChannelDto {
    pub channel_id: String,
    pub project_id: String,
    pub name: String,
    pub created_by: String,
    pub created_at_ms: i64,
}

/// Capability negotiation for the chat surface.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatCapabilitiesDto {
    pub supported: bool,
    pub protocol_version: u32,
    pub max_body_bytes: usize,
    pub max_page_limit: u32,
    pub max_mentions: usize,
    pub max_references: usize,
    pub composing_ttl_secs: u64,
    pub retention_max_messages: usize,
    /// True when the daemon supports separately authorized
    /// structured chat actions (`chat_action_*`). Older daemons omit
    /// this field (decodes as false); older clients ignore it.
    #[serde(default)]
    pub actions_supported: bool,
    /// Maximum title bytes accepted for a chat action.
    #[serde(default)]
    pub max_action_title_bytes: usize,
    /// Maximum prompt bytes accepted for agent-task actions.
    #[serde(default)]
    pub max_action_prompt_bytes: usize,
    /// True when the daemon serves `ChatHistoryOlder` (backward paging).
    /// Older daemons omit this field and decode as `false`, so a client
    /// must gate every backward request on it rather than sending the
    /// variant blindly into a daemon that cannot answer it.
    #[serde(default)]
    pub backward_paging: bool,
}

/// One ephemeral composing entry. Carries identity and expiry only, never
/// message content.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatComposingDto {
    pub channel_id: String,
    pub principal_id: String,
    pub client_id: String,
    pub expires_at_ms: i64,
}

// ── Project/Channel Chat Access Policy ──
//
// Role defaults stay the compatibility baseline (Contributor+ allowed,
// Viewer denied). A daemon-owned revisioned overlay adds project principal
// overrides plus per-channel mode (`inherit_project` | `restricted`) and
// channel principal overrides. Active membership is always required first;
// a chat grant never implies execution authority. DTOs carry structural
// ids/revisions only — never message content or secrets — so the same
// shapes serve TUI administration and selected-project chat rendering.

/// One principal override inside a chat policy: explicit allow or deny.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ChatPolicyDecisionDto {
    Allow,
    Deny,
}

impl ChatPolicyDecisionDto {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Deny => "deny",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "allow" => Some(Self::Allow),
            "deny" => Some(Self::Deny),
            _ => None,
        }
    }
}

/// Per-channel default when no principal override matches.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ChatChannelModeDto {
    InheritProject,
    Restricted,
}

impl ChatChannelModeDto {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InheritProject => "inherit_project",
            Self::Restricted => "restricted",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "inherit_project" => Some(Self::InheritProject),
            "restricted" => Some(Self::Restricted),
            _ => None,
        }
    }
}

/// One principal allow/deny row inside a project or channel policy.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatPolicyOverrideDto {
    pub principal_id: String,
    pub decision: ChatPolicyDecisionDto,
}

/// Durable project-scoped chat policy: revision plus principal overrides.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatProjectPolicyDto {
    pub project_id: String,
    pub revision: u64,
    #[serde(default)]
    pub overrides: Vec<ChatPolicyOverrideDto>,
}

/// Durable channel-scoped chat policy: mode plus principal overrides.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatChannelPolicyDto {
    pub channel_id: String,
    pub project_id: String,
    pub mode: ChatChannelModeDto,
    pub revision: u64,
    #[serde(default)]
    pub overrides: Vec<ChatPolicyOverrideDto>,
}

// ── Membership and Device-Token Admin ──
//
// Canonical team administration over the existing `TeamStore` /
// `PersonalTokenStore` primitives. Membership operations are
// `DirectProject + member.manage` (Owner-only in the current role model).
// Principal/token operations carry no project locator (`Opaque +
// project.configure`): ordinary team principals fail closed with
// `authorization_scope_required` and only LocalOwner broad policy passes.
// Token list/metadata responses never carry digests or plaintext; the
// create response carries the plaintext exactly once (`TeamTokenCreated`)
// and every other path sets it to `None`. All DTOs are bounded
// structural locators; principals come from transport authority, never
// from the payload except the explicit target ids of an admin row.

/// Capability negotiation for the team administration surface.
pub const TEAM_CAPABILITY: &str = "team.v1";
/// Version of the team administration protocol.
pub const TEAM_PROTOCOL_VERSION: u32 = 1;
/// Maximum rows returned by a single team listing.
pub const TEAM_MAX_LIST_LIMIT: usize = 200;

/// Capability negotiation for the team administration surface.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TeamCapabilitiesDto {
    pub supported: bool,
    pub protocol_version: u32,
    pub max_list_limit: usize,
}

/// Wire shape of one durable principal (metadata only, never secrets).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TeamPrincipalDto {
    pub principal_id: String,
    pub kind: String,
    pub display_name: String,
    pub status: String,
    pub revision: u64,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

/// Wire shape of one durable project membership.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TeamMembershipDto {
    pub project_id: String,
    pub principal_id: String,
    pub role: String,
    pub state: String,
    pub revision: u64,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

/// Wire shape of one personal-token record (metadata only).
///
/// Carries the non-secret lookup prefix, label, and lifecycle
/// timestamps. Never carries the token digest or plaintext: the
/// plaintext appears exactly once inside `TeamTokenCreated.plaintext`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TeamTokenDto {
    pub token_id: String,
    pub principal_id: String,
    pub token_prefix: String,
    pub label: String,
    pub created_at_ms: i64,
    #[serde(default)]
    pub expires_at_ms: Option<i64>,
    #[serde(default)]
    pub revoked_at_ms: Option<i64>,
}

// ── Shared-Session Controller Lease ──
//
// Turn-scoped controller lease from ADR-0007. An idle session has no
// controller; successful `TurnSubmit` atomically establishes a lease
// attributed to the submitting principal. While the turn is active, the
// controller principal is required in addition to existing capabilities
// for steer/cancel/permission/question responses. Transfer is explicit
// (current controller + eligible recipient, CAS revision); forced
// takeover requires Maintainer/Owner-equivalent policy plus a bounded
// reason and is audited. Requests are inert notification/state only.
// Projection carries only principal/coarse status, never credentials.

/// Capability negotiation for the session-control surface.
pub const SESSION_CONTROL_CAPABILITY: &str = "session_control.v1";
/// Version of the session-control protocol.
pub const SESSION_CONTROL_PROTOCOL_VERSION: u32 = 1;
/// Maximum rows returned by a control-request listing.
pub const SESSION_CONTROL_MAX_LIST_LIMIT: usize = 20;
/// Maximum UTF-8 bytes accepted for a takeover/transfer reason or request message.
pub const SESSION_CONTROL_MAX_REASON_LEN: usize = 280;

/// Wire shape of one active turn controller lease (no secrets).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionControllerDto {
    pub session_id: String,
    pub turn_id: String,
    pub controller_principal: String,
    #[serde(default)]
    pub origin_client: Option<String>,
    pub revision: u64,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub last_action: String,
    #[serde(default)]
    pub last_actor: Option<String>,
    #[serde(default)]
    pub last_reason: Option<String>,
}

/// Wire shape of one inert control request (notification/state only).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionControlRequestDto {
    pub request_id: String,
    pub session_id: String,
    #[serde(default)]
    pub turn_id: Option<String>,
    pub requester_principal: String,
    #[serde(default)]
    pub message: Option<String>,
    pub created_at_ms: i64,
}

// ── Separately Authorized Structured Chat Actions ──
//
// Free text never executes: bodies stay inert bounded text. A
// structured action is a distinct explicit protocol operation naming a
// message/channel plus a typed payload and an idempotency key. The
// daemon resolves the actor from transport authority, checks
// `project.chat` on the owning project plus the ordinary semantic
// capability for the action kind (`agent.delegate` for agent
// tasks/reviews, `job.submit` for job submits, `session.read` for job
// references), then calls the existing canonical Task/AgentRun/Job
// services. Chat stores only the reference/status projection; the
// resulting task/run/job is canonical durable state owned elsewhere.

/// Kind of structured chat action. Each maps to an existing canonical
/// service and capability; no new workflow engine is introduced.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ChatActionKindDto {
    AgentTask,
    ReviewRequest,
    JobSubmit,
    JobReference,
}

impl ChatActionKindDto {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AgentTask => "agent_task",
            Self::ReviewRequest => "review_request",
            Self::JobSubmit => "job_submit",
            Self::JobReference => "job_reference",
        }
    }
}

/// Typed payload for one structured chat action submission. Exactly one
/// variant is present per request; unknown future variants fail closed
/// at the serde layer.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChatActionSubmitDto {
    AgentTask {
        workspace_id: String,
        agent: String,
        prompt: String,
        #[serde(default)]
        session_id: Option<String>,
        #[serde(default)]
        title: Option<String>,
    },
    ReviewRequest {
        workspace_id: String,
        agent: String,
        prompt: String,
        #[serde(default)]
        session_id: Option<String>,
        #[serde(default)]
        title: Option<String>,
    },
    JobSubmit {
        spec: Box<crate::dto::JobSubmitDto>,
        #[serde(default)]
        title: Option<String>,
    },
    JobReference {
        job_id: String,
        #[serde(default)]
        title: Option<String>,
    },
}

impl ChatActionSubmitDto {
    pub fn kind(&self) -> ChatActionKindDto {
        match self {
            Self::AgentTask { .. } => ChatActionKindDto::AgentTask,
            Self::ReviewRequest { .. } => ChatActionKindDto::ReviewRequest,
            Self::JobSubmit { .. } => ChatActionKindDto::JobSubmit,
            Self::JobReference { .. } => ChatActionKindDto::JobReference,
        }
    }
}

/// Wire shape of one durable structured chat action. Chat stores only
/// this reference/status projection; the resulting job is canonical
/// durable state owned by the scheduler/job stores.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatActionDto {
    pub action_id: String,
    pub channel_id: String,
    pub message_id: String,
    pub project_id: String,
    pub actor: String,
    pub kind: ChatActionKindDto,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub job_id: Option<String>,
    pub status: String,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

// ── Approval / Sandbox / Effective Policy ──
//
// Frontend-neutral approval state. Authority stays daemon-owned: the
// principal is derived server-side from transport authority, never from a
// payload field. Older clients ignore these variants/fields.

/// Wire approval mode name. Unknown values fail closed at the daemon
/// boundary (invalid mode, never a silent default).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalModeDto {
    Interactive,
    Automatic,
    Yolo,
}

impl ApprovalModeDto {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Interactive => "interactive",
            Self::Automatic => "automatic",
            Self::Yolo => "yolo",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_lowercase().as_str() {
            "interactive" => Some(Self::Interactive),
            "automatic" | "auto" => Some(Self::Automatic),
            "yolo" => Some(Self::Yolo),
            _ => None,
        }
    }
}

/// Wire sandbox profile name. Orthogonal to approval mode.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum SandboxProfileDto {
    ReadOnly,
    WorkspaceWrite,
    FullHost,
}

impl SandboxProfileDto {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::WorkspaceWrite => "workspace_write",
            Self::FullHost => "full_host",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_lowercase().as_str() {
            "read_only" | "readonly" | "read-only" => Some(Self::ReadOnly),
            "workspace_write" | "workspace-write" => Some(Self::WorkspaceWrite),
            "full_host" | "full-host" | "fullhost" => Some(Self::FullHost),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum NetworkIntentDto {
    #[default]
    LegacyUnrestricted,
    OfflineRequired,
}

impl NetworkIntentDto {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LegacyUnrestricted => "legacy_unrestricted",
            Self::OfflineRequired => "offline_required",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_lowercase().as_str() {
            "legacy_unrestricted" | "unrestricted" => Some(Self::LegacyUnrestricted),
            "offline_required" | "offline" => Some(Self::OfflineRequired),
            _ => None,
        }
    }
}

/// Daemon-owned principal preference projection. Secret-free.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuntimePreferenceDto {
    pub principal_id: String,
    pub approval_mode: ApprovalModeDto,
    pub sandbox_profile: SandboxProfileDto,
    /// Principal opt-in for offline child networking. Missing on older
    /// payloads means the legacy unrestricted behavior.
    #[serde(default)]
    pub network_intent: NetworkIntentDto,
    pub revision: u64,
    pub updated_at_ms: i64,
    /// Last-used provider connection identity from the durable
    /// Preference, shown as daemon state (not a TUI manifest hint).
    /// `None` decodes from older payloads and means "no preference".
    #[serde(default)]
    pub last_provider_connection_id: Option<String>,
    /// Last-used model identity from the durable preference.
    /// `None` decodes from older payloads and means "no preference".
    #[serde(default)]
    pub last_model_id: Option<String>,
    /// Last Task-composer provider connection
    /// identity from the separately-scoped daemon preference. `None`
    /// decodes from older payloads and means "no Task preference".
    /// Convenience default only; WorkOrder creation snapshots it and an
    /// already-created WorkOrder never silently changes model.
    #[serde(default)]
    pub last_task_provider_connection_id: Option<String>,
    /// Last Task-composer model identity from
    /// the separately-scoped daemon preference. `None` decodes from
    /// older payloads and means "no Task preference".
    #[serde(default)]
    pub last_task_model_id: Option<String>,
    /// The daemon-owned, principal-scoped
    /// extended-thinking selection.
    ///
    /// `None` decodes from older payloads and means "no explicit
    /// selection": the turn then inherits the agent / model-profile
    /// default. The label inside an `Effort` selection is an **open,
    /// provider-scoped** string carried verbatim.
    #[serde(default)]
    pub reasoning_selection: Option<ReasoningOverride>,
}

/// One global favorite model choice, keyed by connection, catalog model id
/// and reasoning selection. Secret-free: identity and option only.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelFavoriteDto {
    #[serde(default)]
    pub connection_id: Option<String>,
    pub model_id: String,
    #[serde(default)]
    pub reasoning: Option<ReasoningOverride>,
}

/// Capability negotiation for the provider-reasoning control surface.
///
/// A client consults this before sending a **non-enumerated** reasoning
/// label (one outside [`KNOWN_REASONING_EFFORT_LABELS`]). A daemon that
/// has not advertised [`open_label_vocabulary`](Self::open_label_vocabulary)
/// refuses such a label with a typed error rather than decoding it as one
/// of the known labels — silently folding `xhigh` into `high` would change
/// what the model is asked to do.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReasoningCapabilitiesDto {
    /// True when this daemon accepts an open, provider-scoped reasoning
    /// label — a label outside the known convenience set.
    ///
    /// A client MUST NOT send a non-enumerated label to a daemon that has
    /// not advertised this.
    #[serde(default)]
    pub open_label_vocabulary: bool,
    /// The known convenience labels this daemon recognises, in the
    /// fallback ladder order.
    #[serde(default)]
    pub known_labels: Vec<String>,
    /// Maximum bytes this daemon accepts for one reasoning label.
    #[serde(default)]
    pub max_label_bytes: usize,
}

impl ReasoningCapabilitiesDto {
    /// The capabilities this daemon build advertises.
    pub fn current() -> Self {
        Self {
            open_label_vocabulary: true,
            known_labels: KNOWN_REASONING_EFFORT_LABELS
                .iter()
                .map(|label| (*label).to_string())
                .collect(),
            max_label_bytes: MAX_REASONING_LABEL_BYTES,
        }
    }

    /// Whether this daemon advertises the open, provider-scoped label
    /// vocabulary.
    pub fn accepts_open_label(&self) -> bool {
        self.open_label_vocabulary
    }

    /// Whether `label` is a label this daemon can carry without having
    /// advertised the open vocabulary.
    pub fn is_enumerated_label(&self, label: &str) -> bool {
        self.known_labels.iter().any(|known| known == label)
    }
}

/// The maximum number of bytes one reasoning label may occupy.
///
/// Bounded in Rust at the store and request boundaries so a hostile or
/// mistaken label cannot become an unbounded durable value or an
/// unbounded provider wire field.
pub const MAX_REASONING_LABEL_BYTES: usize = 64;

/// The largest fixed extended-thinking token budget that may be
/// persisted or requested.
///
/// A zero budget is refused too: the provider wire rejects it, so
/// storing one would persist a value that can never be honoured.
pub const MAX_REASONING_BUDGET_TOKENS: usize = 1_000_000;

/// Obtained filesystem enforcement projection.
///
/// Mirrors `codegg-core::approval::FilesystemEnforcement` without taking a
/// core dependency: `FullHost` is explicit no-containment, `Unavailable`
/// is fail-closed (never a silent fallback), and `Enforced` carries the
/// backend/ABI. Frontends render this; they never choose a stronger
/// profile without a daemon-authorized mode update.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FilesystemEnforcementDto {
    Enforced { backend: String, abi: Option<u32> },
    Unavailable { reason: String },
    FullHost,
}

/// Obtained network containment projection.
///
/// CodeGG has no OS network-isolation backend: normal shell execution
/// reports `Unrestricted` even when filesystem containment is enforced.
/// Permission policy may classify network commands, but that is not OS
/// isolation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NetworkEnforcementDto {
    Enforced { backend: String },
    Unrestricted,
    Unavailable { reason: String },
}

/// Requested profile plus obtained enforcement projection.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SandboxEnforcementDto {
    pub requested: SandboxProfileDto,
    pub filesystem: FilesystemEnforcementDto,
    pub network: NetworkEnforcementDto,
    pub summary: String,
}

impl SandboxEnforcementDto {
    fn truncate(value: String, max_len: usize) -> String {
        let mut value = value;
        if value.len() > max_len {
            value.truncate(max_len);
        }
        value.replace('\0', "")
    }

    /// Truthful host enforcement for a requested profile.
    ///
    /// - `FullHost` → no containment, network unrestricted.
    /// - Constrained + `host_supports_landlock` → filesystem enforced
    ///   (`landlock`, ABI unknown until launch), network unrestricted.
    /// - Constrained + unsupported → filesystem unavailable (fail-closed,
    ///   never `FullHost`), network unrestricted.
    pub fn for_profile_on_host(
        requested: SandboxProfileDto,
        host_supports_landlock: bool,
        unavailable_reason: Option<String>,
    ) -> Self {
        let (filesystem, network) = match requested {
            SandboxProfileDto::FullHost => (
                FilesystemEnforcementDto::FullHost,
                NetworkEnforcementDto::Unrestricted,
            ),
            constrained => {
                let filesystem = if host_supports_landlock {
                    FilesystemEnforcementDto::Enforced {
                        backend: "landlock".to_string(),
                        abi: None,
                    }
                } else {
                    FilesystemEnforcementDto::Unavailable {
                        reason: Self::truncate(
                            unavailable_reason
                                .unwrap_or_else(|| "Landlock unavailable on this host".to_string()),
                            512,
                        ),
                    }
                };
                // A policy snapshot cannot report an obtained network
                // boundary: that fact belongs to a launch, not to a profile.
                // The snapshot therefore states the profile's network posture
                // and the daemon reports the obtained boundary per launch.
                let _ = constrained;
                (filesystem, NetworkEnforcementDto::Unrestricted)
            }
        };
        let summary = Self::summary_for(requested, &filesystem, &network);
        Self {
            requested,
            filesystem,
            network,
            summary,
        }
    }

    /// Replace the reported network fact and rebuild the summary from it.
    ///
    /// The summary is derived from the fields it describes, so it cannot
    /// contradict them. A summary that still read "network unrestricted"
    /// beside an `Unavailable` network field would read as a weaker
    /// boundary than the snapshot actually asserts.
    pub fn with_network(&self, network: NetworkEnforcementDto) -> Self {
        Self {
            requested: self.requested,
            filesystem: self.filesystem.clone(),
            summary: Self::summary_for(self.requested, &self.filesystem, &network),
            network,
        }
    }

    /// The summary clause describing the obtained filesystem fact.
    fn filesystem_clause(filesystem: &FilesystemEnforcementDto) -> String {
        match filesystem {
            FilesystemEnforcementDto::Enforced { backend, abi } => match abi {
                Some(abi) => format!("filesystem enforced ({backend} abi {abi})"),
                None => format!("filesystem enforced ({backend})"),
            },
            FilesystemEnforcementDto::Unavailable { reason } => {
                format!("filesystem unavailable ({reason})")
            }
            FilesystemEnforcementDto::FullHost => {
                "no CodeGG filesystem containment (explicit FullHost)".to_string()
            }
        }
    }

    /// The summary clause describing the reported network fact.
    fn network_clause(network: &NetworkEnforcementDto) -> String {
        match network {
            NetworkEnforcementDto::Enforced { backend } => {
                format!("network enforced ({backend})")
            }
            NetworkEnforcementDto::Unrestricted => {
                "network unrestricted (no OS isolation)".to_string()
            }
            NetworkEnforcementDto::Unavailable { reason } => {
                format!("network not established at the policy snapshot ({reason})")
            }
        }
    }

    /// Build the summary from the facts it describes.
    fn summary_for(
        requested: SandboxProfileDto,
        filesystem: &FilesystemEnforcementDto,
        network: &NetworkEnforcementDto,
    ) -> String {
        format!(
            "{} requested; {}; {}",
            requested.as_str(),
            Self::filesystem_clause(filesystem),
            Self::network_clause(network)
        )
    }
}

/// Effective execution-policy snapshot projection. Immutable once captured
/// for a turn/tool batch; mode changes apply on the next boundary.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExecutionPolicySnapshotDto {
    pub approval_mode: ApprovalModeDto,
    pub sandbox_profile: SandboxProfileDto,
    /// Immutable network requirement captured with this policy.
    /// Older payloads remain legacy unrestricted.
    #[serde(default)]
    pub network_intent: NetworkIntentDto,
    #[serde(default)]
    pub principal_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub agent_id: Option<String>,
    #[serde(default)]
    pub policy_revision: Option<String>,
    #[serde(default)]
    pub reviewer_config_id: Option<String>,
    pub captured_at_ms: i64,
    /// Obtained enforcement for the requested profile on the
    /// current host. `None` decodes from older payloads (older
    /// daemons); new daemons always populate it.
    #[serde(default)]
    pub sandbox_enforcement: Option<SandboxEnforcementDto>,
    /// `True` when an `Automatic` escalation can actually reach the
    /// bounded reviewer (a reviewer model is configured). `false` decodes
    /// from older payloads; frontends must render `Automatic` as
    /// degraded/deferring rather than silent Yolo when this is `false`.
    #[serde(default)]
    pub reviewer_available: bool,
    /// Bounded human-readable reason for reviewer unavailability
    /// (empty when available). older payloads decode to empty.
    #[serde(default)]
    pub reviewer_detail: String,
}

// ── The daemon-owned command catalog ────────────────────────────────────

/// Which authority owns a command form's effect.
///
/// There are exactly two kinds (ADR-0052 item 3): the daemon executes a
/// daemon effect under the `command.execute` capability and audits it as a
/// canonical `Run`; a frontend dispatches a frontend effect locally from
/// the declared frontend-action set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandKindDto {
    DaemonEffect,
    FrontendEffect,
}

/// The scope a command catalog or execution is bound to.
///
/// It mirrors [`AssetRefreshScopeDto`]: the daemon resolves the project and
/// workspace from its own durable binding, so a request carries identifiers
/// and never a filesystem path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandCatalogScopeDto {
    pub project_id: String,
    pub workspace_id: String,
    /// The session the command acts on, when it acts on one.
    ///
    /// A session-scoped command needs the session the user is looking at,
    /// and the daemon cannot guess it: the daemon resolves the *project* and
    /// the *workspace* from its own durable binding, but the session is the
    /// caller's selection. The desktop leaves it absent, and a
    /// session-scoped command then refuses with a typed reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

/// One argument form of a command. The form is the classification unit: a
/// command's argument can select a different effect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandFormDto {
    /// The form's selector. Empty is the command's default form.
    pub form: String,
    /// Whether this form's effect lives in the daemon or in the frontend.
    pub kind: CommandKindDto,
    /// A one-line hint describing the form's argument.
    pub argument_hint: String,
    /// Whether the form requires an argument.
    pub argument_required: bool,
    /// Whether the daemon's effect table serves this form.
    ///
    /// This is the daemon's own answer, not the frontend's guess: a
    /// frontend that asks for a form the daemon does not serve gets a
    /// typed refusal, and can show the command as unavailable instead.
    #[serde(default)]
    pub daemon_served: bool,
    /// The frontend action that serves this form, when the form is a
    /// frontend effect.
    ///
    /// The kind says *who* owns the effect; this says *what* the frontend
    /// has to do, and the name is the action's wire name. The field is
    /// additive, so an older client still decodes the catalog.
    #[serde(default)]
    pub action: Option<String>,
}

/// One command's catalog entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandDescriptorDto {
    /// The command's stable identity, shared by every frontend.
    pub command_id: String,
    /// The canonical display name, including its leading slash.
    pub name: String,
    /// Alternate spellings that resolve to the same command.
    pub aliases: Vec<String>,
    /// One-line description.
    pub description: String,
    /// The discovery domain.
    pub domain: String,
    /// The kind of the command's default form.
    pub kind: CommandKindDto,
    /// The capability a daemon-effect form requires, as the capability's
    /// canonical name. `None` for a wholly frontend-effect command.
    pub capability: Option<String>,
    /// The command's forms.
    pub forms: Vec<CommandFormDto>,
}

/// The daemon's command catalog.
///
/// Bounded: at most 256 commands and 512 forms, and at most 256 KiB
/// serialized. An over-bound catalog is **refused**, never truncated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandCatalogDto {
    /// Monotonically increasing version, bumped when the catalog changes.
    pub catalog_version: u64,
    /// Every command the daemon knows about.
    pub commands: Vec<CommandDescriptorDto>,
}

/// One command execution request.
///
/// The `catalog_version` is the version the frontend saw. A version that
/// differs from the daemon's current one is refused with `StaleCatalog`
/// and the current version, so the frontend refetches and re-issues rather
/// than guessing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandExecuteRequestDto {
    /// The scope the execution is bound to.
    pub scope: CommandCatalogScopeDto,
    /// The command's stable identity.
    pub command_id: String,
    /// The form's selector. Empty is the command's default form.
    pub form: String,
    /// The form's argument. At most 8 KiB.
    pub argument: String,
    /// The catalog version the frontend resolved the command against.
    pub catalog_version: u64,
}

/// How a command execution ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandOutcomeStatusDto {
    Completed,
    Refused,
    Failed,
    Cancelled,
}

/// The structured report of one command execution.
///
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandReportDto {
    #[serde(default)]
    pub added: usize,
    #[serde(default)]
    pub removed: usize,
    #[serde(default)]
    pub changed: usize,
    #[serde(default)]
    pub shadowed: usize,
    #[serde(default)]
    pub invalid: usize,
}

/// The result of one command execution.
///
/// Bounded: at most 256 lines and 64 KiB serialized.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandExecuteResultDto {
    /// The canonical `Run` the execution was audited as. Empty when the
    /// execution was refused before a run was opened.
    pub run_id: String,
    /// The command's stable identity.
    pub command_id: String,
    /// How the execution ended.
    pub status: CommandOutcomeStatusDto,
    /// A one-line summary of the outcome.
    pub summary: String,
    /// The structured output lines the frontend renders.
    pub lines: Vec<String>,
    /// The structured report, when the command produces one.
    pub report: Option<CommandReportDto>,
    /// When the execution started.
    pub started_at_ms: i64,
    /// When the execution finished.
    pub completed_at_ms: i64,
    /// The response the command's effect produced, exactly as the daemon's
    /// own request handler serializes it.
    ///
    /// The daemon owns the effect *and* the authoritative data; the
    /// frontend keeps the formatting. Carrying the inner response is what
    /// lets a frontend render the result with the presentation code it
    /// already had: the TUI's existing match on the inner response still
    /// fires, so the text a user sees does not change. A frontend that
    /// does not read it renders `lines` and `summary` instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventEnvelope<T> {
    pub protocol_version: u32,
    pub event_seq: u64,
    pub timestamp_ms: i64,
    pub session_id: Option<String>,
    pub turn_id: Option<String>,
    pub payload: T,
}

/// The language-server publication state of a document snapshot.
///
/// ADR-0065: an interactive `DocumentOpen` returns after document
/// authority, before language-server publication completes. `lsp_degraded`
/// alone could not carry that distinction — `false` used to mean "the sync
/// this response waited for succeeded", which every caller could misread as
/// "the server has the file and is healthy".
///
/// `lsp_degraded` is derived from this state: it is true for
/// [`DocumentLspSync::Degraded`] and [`DocumentLspSync::Unavailable`] only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocumentLspSync {
    /// Legacy payload that omitted the field: the sender awaited the sync and
    /// `lsp_degraded: false` meant that wait completed without error.
    ///
    /// New responses never serialize this. It exists so a missing field is
    /// decoded as the old meaning instead of [`Self::Pending`].
    #[default]
    Legacy,
    /// Publication has not completed. The snapshot is authoritative for the
    /// document text; it does not claim the server has this revision.
    Pending,
    /// The revision in this payload reached a server.
    Synced,
    /// Publication failed. The server may hold older text.
    Degraded,
    /// No language server can serve this document: the service is not
    /// configured, no server claims the language, or the document is
    /// intentionally outside publication (a global-agent config).
    Unavailable,
}

impl DocumentLspSync {
    /// Whether this state is a language-server failure or absence, which is
    /// what `lsp_degraded` reports.
    pub fn is_degraded(self) -> bool {
        matches!(self, Self::Degraded | Self::Unavailable)
    }

    /// Whether the revision in this payload provably reached a server.
    pub fn is_synced(self) -> bool {
        matches!(self, Self::Synced)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerDto {
    pub name: String,
    pub origin: McpServerOriginDto,
    pub status: McpServerStatusDto,
    pub tool_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum McpServerOriginDto {
    Configured,
    Plugin {
        plugin_id: String,
        plugin_version: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", content = "message", rename_all = "snake_case")]
pub enum McpServerStatusDto {
    Disabled,
    Disconnected,
    Connecting,
    Connected,
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct McpServerListDto {
    #[serde(default)]
    pub servers: Vec<McpServerDto>,
    #[serde(default)]
    pub total_count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectAgentTrustState {
    Unanswered,
    Allowed,
    Denied,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
// Snapshot variants carry bounded session/message payloads by design;
// the controller projection adds only two small `Option` fields.
#[allow(clippy::large_enum_variant)]
pub enum CoreResponse {
    Ack,
    /// The daemon's answer to a compaction request. It
    /// names the session, and whether that session had a live turn when the
    /// request was accepted.
    SessionCompact {
        session_id: String,
        turn_active: bool,
    },
    /// The result of a session launch.
    ///
    /// The launch returns the **concrete** identities it produced — the
    /// session, the workspace and the checkout — rather than an `Ack`
    /// that leaves the caller to find the session by listing them.
    SessionLaunch {
        launch_id: String,
        session_id: String,
        workspace_id: String,
        worktree_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        branch: Option<String>,
        checkout_path: String,
        stage: String,
        /// True when the request converged on an already-recorded launch.
        converged: bool,
    },
    DocumentCapabilities {
        capability: String,
        supported: bool,
        max_document_bytes: usize,
        max_edits: usize,
        max_insert_bytes: usize,
    },
    DocumentSnapshot {
        snapshot: DocumentSnapshotDto,
        writer_lease: Option<String>,
        /// `true` only for a language-server failure or absence
        /// (`lsp_sync` is `Degraded` or `Unavailable`).
        lsp_degraded: bool,
        /// ADR-0065: the language-server publication state. A new response
        /// always serializes it; a payload that omits it decodes as
        /// `DocumentLspSync::Legacy` (the sender awaited the sync).
        #[serde(default)]
        lsp_sync: DocumentLspSync,
    },
    EditorInlineGenerated {
        request_id: String,
        document_id: String,
        document_revision: u64,
        outcome: EditorInlineOutcome,
    },
    DocumentWriterLease {
        document_id: String,
        writer_lease: String,
    },
    DocumentChanged {
        revision: u64,
        lsp_degraded: bool,
    },
    DocumentSaved {
        revision: u64,
        disk_base_digest: String,
        lsp_degraded: bool,
    },
    /// A workspace file was removed. `existed` is false when the target was
    /// already absent, which the caller treats as success.
    DocumentDeleted {
        relative_path: String,
        existed: bool,
        /// Echoes the scope the delete was issued under, so the client knows
        /// which registry refresh the removal implies.
        #[serde(default)]
        scope: document::DocumentScope,
    },
    DocumentReloaded {
        revision: u64,
        lsp_degraded: bool,
    },
    DocumentStatus {
        document_id: String,
        revision: u64,
        dirty: bool,
        conflicted: bool,
        writer: bool,
    },
    /// Daemon-owned workspace directory listing.
    /// Advisory metadata only; opening an entry still routes through
    /// `DocumentOpen`, which independently reauthorizes.
    WorkspaceDirectoryList {
        result: document::WorkspaceDirectoryListResultDto,
    },
    /// Result of one daemon-executed workspace file mutation, undo or redo.
    /// Every path is workspace-relative; the daemon never returns an
    /// absolute filesystem path.
    WorkspaceFileMutationResult {
        result: workspace_files::WorkspaceFileMutationResultDto,
    },
    AssetRefresh {
        report: AssetRefreshReportDto,
    },
    AssetRefreshStatus {
        status: AssetRefreshStatusDto,
    },
    AssetRefreshCapabilities {
        supported: bool,
        max_report_entries: usize,
    },
    ProjectInitDraft {
        draft: ProjectInitDraftDto,
    },
    ProjectInitPublished {
        project_id: String,
        workspace_id: String,
        target_digest: String,
    },
    EggpoolConnectionCreated {
        result: CreateEggpoolConnectionResult,
    },
    ProviderConnectionCreated {
        result: CreateProviderConnectionResult,
    },
    /// Secret-free snapshot of a daemon-owned provider OAuth sign-in flow.
    ProviderOAuthFlow {
        flow: ProviderOAuthFlowDto,
    },
    ProviderConnectionImported {
        report: ProviderConnectionImportReportDto,
    },
    ProviderSetupList {
        providers: Vec<ProviderSetupEntryDto>,
    },
    EggpoolConnectionStatus {
        status: ConnectionProvisioningStatusDto,
    },
    EggpoolConnectionCancelled {
        operation_id: String,
    },
    ProviderConnections {
        connections: Vec<ProviderConnectionSummaryDto>,
    },
    ProviderConnectionModels {
        connection_id: String,
        catalog_revision: Option<String>,
        models: Vec<ProviderModelDto>,
    },
    ConnectionDetail {
        detail: ConnectionDetailDto,
    },
    ConnectionDetails {
        details: Vec<ConnectionDetailDto>,
    },
    ConnectionRotateStatus {
        result: ConnectionRotateStatusDto,
    },
    ConnectionRotateSecretStaged {
        request_id: String,
        secret: SecretInputRef,
    },
    ConnectionRefreshStatus {
        result: ConnectionRefreshStatusDto,
    },
    ConnectionRefreshResult {
        result: ConnectionRefreshStatusDto,
    },
    ConnectionPurge {
        outcome: PurgeOutcome,
    },
    SessionLifecycle {
        projection: SessionLifecycleProjection,
    },
    /// Provider Connections Milestone 3: redacted list of selectable
    /// connections plus their model catalogs for the current session.
    SessionSelection {
        session_id: String,
        selection: SessionSelectionDto,
    },
    /// Provider Connections Milestone 3: confirmation of a successful
    /// session selection update.
    SessionSelectionUpdated {
        session_id: String,
        selection: SessionSelectionDto,
        #[serde(default)]
        preference: Option<RuntimePreferenceDto>,
    },
    Json {
        data: serde_json::Value,
    },
    Session {
        session: crate::dto::Session,
    },
    SessionMessages {
        session_id: String,
        messages: Vec<crate::dto::Message>,
    },
    HumanShellPromotionStaged {
        promotion: HumanShellPromotionDto,
        duplicate: bool,
    },
    HumanShellPromotions {
        promotions: Vec<HumanShellPromotionDto>,
    },
    /// M002a: the live queue projection for one session, in daemon-owned
    /// ordinal order. Every field defaults so an absent projection from an
    /// older daemon reads as an empty queue.
    UserPromptQueue {
        session_id: String,
        #[serde(default)]
        entries: Vec<UserPromptQueueEntryDto>,
    },
    /// M002b (ADR-0037): the durable queue-owner binding for one session.
    ///
    /// `revision` is the transfer fence, not a turn counter: it increments only
    /// on an ownership change, so a client can detect a concurrent transfer and
    /// converge rather than overwrite.
    UserPromptQueueOwner {
        session_id: String,
        owner_principal: String,
        revision: u64,
    },
    /// What happened to a send-now request.
    ///
    /// Carries the post-write projection on every outcome, including a refusal,
    /// for the same reason the delete/reorder responses do: the box applies this
    /// projection rather than guessing, and it must not be left showing a row
    /// that left the live set — or one that a concurrent request already
    /// removed.
    UserPromptQueueSendNowOutcome {
        session_id: String,
        entry_id: String,
        outcome: UserPromptQueueSendNowResult,
        entries: Vec<UserPromptQueueEntryDto>,
    },
    TurnAdmissionReceipt {
        receipt: TurnAdmissionReceiptDto,
    },
    SessionMessageCounts {
        counts: std::collections::HashMap<String, usize>,
    },
    SessionList {
        sessions: Vec<crate::dto::Session>,
    },
    /// Phase 2: registered workspaces returned from `WorkspaceList`.
    /// Clients that don't yet advertise the workspace capability simply
    /// ignore this variant (or destructure it for future-proofing).
    WorkspaceList {
        workspaces: Vec<crate::dto::WorkspaceSnapshot>,
    },
    /// Phase 2: snapshot of a single registered workspace.
    WorkspaceSnapshot {
        workspace: crate::dto::WorkspaceSnapshot,
    },
    /// A host-canonicalized remote directory was registered as a workspace
    /// and bound to its logical project.
    WorkspaceRegisteredRemote {
        workspace: crate::dto::WorkspaceSnapshot,
        project: ProjectSummaryDto,
    },
    ProjectAgentTrust {
        state: ProjectAgentTrustState,
    },
    /// Phase 3: workspace service health snapshots for every active
    /// bundle.
    WorkspaceServicesSnapshot {
        services: Vec<WorkspaceServiceHealthDto>,
    },
    /// Phase 3: reload result for a workspace configuration.
    WorkspaceConfigReload {
        workspace_id: String,
        previous_revision: u64,
        new_revision: u64,
        diagnostics: Vec<ConfigDiagnosticDto>,
    },
    ManagedWorktree {
        worktree: ManagedWorktreeDto,
    },
    ManagedWorktrees {
        worktrees: Vec<ManagedWorktreeDto>,
    },
    ManagedWorktreeCleaned {
        worktree: ManagedWorktreeDto,
    },
    ManagedWorktreeArchived {
        worktree: ManagedWorktreeDto,
    },
    /// Bounded repositories-panel projection (ADR-0103).
    ReposPanelSnapshot {
        snapshot: crate::dto::ReposPanelSnapshotDto,
    },
    /// Bounded local directory listing for the repository picker.
    ReposDirectoryList {
        listing: crate::dto::ReposDirectoryListDto,
    },
    /// One directory created by the repository picker.
    ReposDirectoryCreated {
        entry: crate::dto::ReposDirectoryEntryDto,
    },
    /// Daemon-resolved new-session options for one repository.
    ReposNewSessionOptions {
        options: crate::dto::ReposNewSessionOptionsDto,
    },
    /// Bounded list of durable remote hosts with live status.
    RemoteHostList {
        hosts: Vec<RemoteHostSummaryDto>,
    },
    /// One remote host was added or revived.
    RemoteHostAdded {
        host: RemoteHostSummaryDto,
    },
    /// One remote host was tombstoned.
    RemoteHostDeleted {
        host_id: String,
    },
    /// An immediate connect attempt for one remote host was requested.
    RemoteHostConnectRequested {
        host_id: String,
    },
    /// Bounded project catalog list.
    ProjectList {
        projects: Vec<ProjectSummaryDto>,
        truncated: bool,
    },
    /// One project and bounded relation summaries.
    ProjectGet {
        project: ProjectDetailsDto,
    },
    ProjectRegistered {
        project: ProjectSummaryDto,
    },
    ProjectArchived {
        project: ProjectSummaryDto,
    },
    ProjectRestored {
        project: ProjectSummaryDto,
    },
    ProjectDeleted {
        project_id: String,
        deleted_session_count: usize,
    },
    ProjectUpdated {
        project: ProjectSummaryDto,
        workspace: ProjectWorkspaceSummaryDto,
        previous_display_name: String,
        previous_root: String,
    },
    ProjectHealth {
        health: ProjectHealthDto,
    },
    ProjectCatalogCapabilities {
        supported: bool,
        max_list_items: usize,
        max_workspaces_per_project: usize,
    },
    /// Bounded global Workspace dashboard.
    /// One aggregate row per authorized project; the TUI must use this
    /// instead of per-project `WorkOrderList`/`SessionList` fan-out.
    WorkspaceDashboard {
        rows: Vec<crate::work_order::ProjectActivitySummaryDto>,
        #[serde(default)]
        next_cursor: Option<String>,
        truncated: bool,
    },
    /// Phase 3: run summaries returned from `RunList`.
    RunList {
        workspace_id: String,
        runs: Vec<RunSummaryDto>,
    },
    /// Phase 3: full run record returned from `RunGet`.
    RunGet {
        workspace_id: String,
        run: Option<RunRecordDto>,
    },
    /// Phase 3: artifact chunk returned from `RunArtifactRead`.
    RunArtifactChunk {
        workspace_id: String,
        artifact_id: String,
        data_b64: String,
        byte_offset: usize,
        total_bytes: u64,
    },
    /// One bounded page of a delegated run's recorded transcript.
    ///
    /// The page carries redacted bodies only, the authoritative cursor to
    /// pass back, and the store's own record of whether the run's recording
    /// stopped. It never carries a claim of completeness it cannot back:
    /// `has_more` and `recording_stopped` are separate facts.
    AgentRunTranscriptRead {
        page: crate::projection::dto::AgentRunTranscriptPageDto,
    },
    /// A rerun was accepted by the daemon scheduler. The child RunStore
    /// identity is emitted by the normal completion projection after the
    /// executor persists it.
    RunRerunAccepted {
        workspace_id: String,
        parent_run_id: String,
        child_job_id: String,
    },
    Error {
        code: String,
        message: String,
    },
    SnapshotSession {
        event_seq: u64,
        session: crate::dto::Session,
        messages: Vec<crate::dto::Message>,
        status: String,
        selected_model: Option<String>,
        selected_agent: Option<String>,
        pending_permissions: Vec<String>,
        pending_questions: Vec<String>,
        input_tokens: Option<usize>,
        output_tokens: Option<usize>,
        active_subagents: usize,
        /// Active turn controller principal, when a turn holds a lease.
        /// Additive and safe: principal id plus coarse revision only.
        #[serde(default)]
        controller_principal: Option<String>,
        #[serde(default)]
        controller_revision: Option<u64>,
    },
    SnapshotDaemon {
        event_seq: u64,
        daemon_id: String,
        uptime_secs: u64,
        active_sessions: Vec<SessionSnapshot>,
        connected_clients: Vec<ClientSnapshot>,
        /// Bounded scheduler state. Historical jobs remain available through
        /// the job query APIs rather than being embedded in this snapshot.
        #[serde(default)]
        scheduler_snapshot: Option<serde_json::Value>,
    },
    /// Bounded scheduler state for operator-facing clients.
    SchedulerSnapshot {
        snapshot: serde_json::Value,
    },
    /// Sanitized host telemetry for the requested Eggwork nodes
    ///
    /// One snapshot per requested node, in the daemon's node order. A node
    /// that could not be read still appears, with a bounded diagnostic.
    NodeTelemetry {
        nodes: Vec<NodeTelemetryDto>,
    },
    ModelsSnapshot {
        current_model: Option<String>,
        models: Vec<String>,
    },
    Events {
        events: Vec<EventEnvelope<CoreEvent>>,
        current_seq: u64,
    },
    ResyncRequired {
        from_event_seq: u64,
        current_seq: u64,
        session_id: Option<String>,
    },
    // ── Phase 4: Durable Jobs and Schedules ──────────────────────────
    /// Full job record returned from `JobGet`.
    JobGet {
        job: Option<JobRecordDto>,
    },
    /// Job summaries returned from `JobList`.
    JobList {
        jobs: Vec<JobSummaryDto>,
    },
    /// Attempt records returned from `JobAttempts`.
    JobAttempts {
        job_id: String,
        attempts: Vec<JobAttemptDto>,
    },
    /// Outcome of a cancellation request.
    JobCancelResult {
        result: CancelResultDto,
    },
    /// Acknowledgement of a successful job submission.
    JobSubmitted {
        job_id: String,
    },
    /// Bounded completion projection for a daemon-owned job. Large output
    /// remains in the RunStore or executor-specific artifacts.
    JobWaited {
        job_id: String,
        status: String,
        summary: String,
        #[serde(default)]
        run_id: Option<String>,
    },
    /// Acknowledgement that a retry attempt was started.
    JobRetryStarted {
        job_id: String,
        attempt_id: String,
    },
    /// Acknowledgement of a successful schedule creation.
    ScheduleCreated {
        schedule_id: String,
    },
    /// Schedule summaries returned from `ScheduleList`.
    ScheduleList {
        schedules: Vec<ScheduleSummaryDto>,
    },
    /// Full schedule record returned from `ScheduleGet`.
    ScheduleGet {
        schedule: ScheduleRecordDto,
    },
    /// Acknowledgement that a schedule was paused.
    SchedulePaused {
        schedule_id: String,
    },
    /// Acknowledgement that a schedule was resumed.
    ScheduleResumed {
        schedule_id: String,
    },
    /// Acknowledgement that a schedule was deleted.
    ScheduleDeleted {
        schedule_id: String,
    },
    /// Report from a recovery pass triggered by `JobRecoveryReport`.
    JobRecoveryReport {
        report: RecoveryReportDto,
    },
    /// Acknowledgement that an idle-continuation grant was approved.
    ContinuationGrantCreated {
        grant_id: String,
    },
    /// Acknowledgement that an idle-continuation grant was revoked.
    ContinuationGrantRevoked {
        grant_id: String,
    },
    /// One idle-continuation grant bound to the requesting session, or
    /// `None` when unknown or bound to another session.
    ContinuationGrantStatus {
        grant: Option<ContinuationGrantDto>,
    },
    // ── Session Projections M2: Replay Protocol ──────────────────────
    /// Daemon projection replay capabilities and negotiated limits.
    ProjectionCapabilitiesResponse {
        supported: bool,
        projection_version: u32,
        max_events_per_batch: usize,
        max_event_bytes: usize,
        max_subscriptions_per_client: usize,
        max_subscriptions_per_daemon: usize,
        retention_session_max_events: usize,
        retention_project_max_events: usize,
    },
    /// Subscription established with descriptor, snapshot, and cursor.
    ProjectionSubscribed {
        subscription_id: crate::projection::replay::ProjectionSubscriptionId,
        descriptor: crate::projection::replay::ProjectionStreamDescriptor,
        snapshot: crate::projection::replay::ProjectionSnapshotBundle,
        cursor: crate::projection::replay::ProjectionCursor,
        retention_floor_seq: u64,
    },
    /// Ordered replay batch returned on resume or subscribe catch-up.
    ProjectionReplay {
        /// The daemon-issued subscription that owns the replay/live handoff.
        /// This is optional for compatibility with older daemon responses.
        #[serde(default)]
        subscription_id: Option<crate::projection::replay::ProjectionSubscriptionId>,
        batch: crate::projection::replay::ProjectionReplayBatch,
    },
    /// Resync required with reason and optional snapshot bundle.
    ProjectionResyncRequired {
        /// The daemon-issued subscription associated with this outcome, when
        /// resume created a fresh live subscription.
        #[serde(default)]
        subscription_id: Option<crate::projection::replay::ProjectionSubscriptionId>,
        reason: crate::projection::replay::ProjectionResyncReason,
        descriptor: Option<crate::projection::replay::ProjectionStreamDescriptor>,
        requested_cursor: Option<crate::projection::replay::ProjectionCursor>,
        snapshot: Option<crate::projection::replay::ProjectionSnapshotBundle>,
    },
    /// Acknowledgement accepted with current lag.
    ProjectionAckAccepted {
        subscription_id: crate::projection::replay::ProjectionSubscriptionId,
        last_acked_seq: u64,
        lag_count: u64,
    },
    /// Unsubscribe acknowledgement.
    ProjectionUnsubscribed {
        subscription_id: crate::projection::replay::ProjectionSubscriptionId,
    },
    /// Subscription status for diagnostics.
    ProjectionSubscriptionStatusResponse {
        status: crate::projection::replay::ProjectionSubscriptionStatus,
    },
    // ── Session Projections M3: Artifact Read Protocol ────────────────
    /// Artifact read outcome.
    ProjectionArtifactRead {
        outcome: crate::projection::replay::ProjectionArtifactReadOutcome,
    },
    /// Artifact list for a project.
    ProjectionArtifactList {
        handles: Vec<crate::projection::replay::ProjectionArtifactHandleDto>,
    },
    // ── Tool Programs M8: Inspect Protocol ──────────────────────────
    /// List of tool program summaries for a session.
    ToolProgramList {
        programs: Vec<crate::projection::dto::ToolProgramSummary>,
    },
    /// Detail view of a single tool program.
    ToolProgramInspect {
        detail: Option<crate::projection::dto::ToolProgramDetail>,
    },
    /// A page of call history for a tool program.
    ToolProgramCallPage {
        page: Option<crate::projection::dto::ToolProgramCallPage>,
    },
    /// Report from a recovery-only notification reinjection
    /// request. Echoes the per-session reconcile outcome so a
    /// recovery-fixture test can assert delivery convergence.
    ToolProgramNotificationReinjectReport {
        considered: usize,
        injected: usize,
        recovered_via_event: usize,
        already_injected: usize,
        leased: usize,
        skipped: usize,
        errors: Vec<String>,
    },
    /// Durable state inspection for integration tests.
    ToolProgramRecoveryDebugInspectReport {
        event_count: usize,
        event_ids: Vec<String>,
        notification_state: String,
        injected_event_id: Option<String>,
        delivered_at: Option<i64>,
        claim_owner: Option<String>,
        claim_lease_until: Option<i64>,
    },
    // ── Checked Undo/Reapply ────────────────────────────────────────────
    EditCheckpointList {
        checkpoints: Vec<crate::dto::EditCheckpointSummaryDto>,
    },
    EditCheckpointDetail {
        checkpoint: Option<crate::dto::EditCheckpointDetailDto>,
    },
    EditCheckpointUndoResult {
        result: crate::dto::EditRestoreResultDto,
    },
    EditCheckpointReapplyResult {
        result: crate::dto::EditRestoreResultDto,
    },
    LspPreviewApplyResult {
        result: crate::lsp::LspPreviewApplyResultDto,
    },
    /// Result of one bounded LSP read (`via_session`, `file.read`).
    /// `status` is authoritative and must be checked before `payload`; a
    /// `NotReady` result never carries one.
    LspReadResult {
        result: crate::lsp::LspReadResultDto,
    },
    /// Result of one bounded inert LSP completion read (`via_session`,
    /// `file.read`). `status` is authoritative and must be checked before
    /// `candidates`; every non-`Ready` result carries none.
    LspCompletionResult {
        result: crate::lsp::LspCompletionResultDto,
    },
    /// The authoritative current diagnostics of a project
    /// (`direct_project`, `file.read`). This is the resync authority that the
    /// project-scoped push stream is reconciled against.
    LspDiagnosticsGetResult {
        result: crate::lsp::LspDiagnosticsResultDto,
    },
    LspServerStatusGetResult {
        result: crate::lsp::LspServerStatusResultDto,
    },
    LspControlResult {
        result: crate::lsp::LspControlResultDto,
    },
    Debug {
        result: crate::debug::DebugResultDto,
    },
    /// The outcome of one mutating plugin form.
    PluginManageResult {
        result: crate::plugin_catalogue::PluginManageResultDto,
    },
    LspWorkflowResult {
        result: crate::lsp::LspWorkflowResultDto,
    },
    // ── Append-Only Audit Foundation ────────────────────────────────────
    /// Bounded structural audit page ordered by coordinator sequence.
    AuditPage {
        events: Vec<AuditEventDto>,
        #[serde(default)]
        next_cursor: Option<u64>,
        truncated: bool,
    },
    /// Bounded structural audit export with an integrity digest over the
    /// canonical event ordering.
    AuditExport {
        events: Vec<AuditEventDto>,
        digest: String,
        count: usize,
    },
    /// Audit capability negotiation response.
    AuditCapabilities {
        capabilities: AuditCapabilitiesDto,
    },
    // ── Bounded Attach/Resume ────
    /// Attach/resume capability negotiation response.
    InteractiveProcessCapabilitiesResponse {
        supported: bool,
        protocol_version: u32,
        max_chunk_bytes: usize,
        max_input_bytes: usize,
        max_attachments_per_client: usize,
        max_attachments_per_process: usize,
        max_list_items: usize,
    },
    /// A process was created; the caller holds no attachment yet.
    InteractiveProcessCreated {
        handle: String,
        metadata: crate::interactive_process::InteractiveProcessMetadata,
    },
    /// Bounded process list snapshot (metadata only, no output bytes).
    InteractiveProcessList {
        processes: Vec<crate::interactive_process::InteractiveProcessMetadata>,
        truncated: bool,
    },
    /// Attachment established with an initial bounded output chunk. When
    /// the requested cursor predated retention, `resync` carries the
    /// typed reason alongside the oldest retained bytes.
    InteractiveProcessAttached {
        attachment_id: String,
        handle: String,
        chunk: crate::interactive_process::InteractiveOutputChunk,
        #[serde(default)]
        resync: Option<crate::interactive_process::InteractiveResync>,
    },
    /// Attachment released. The process itself is unaffected.
    InteractiveProcessDetached {
        attachment_id: String,
    },
    /// Bounded input was accepted for the attachment's process.
    InteractiveProcessInputAccepted {
        attachment_id: String,
        bytes_accepted: usize,
    },
    /// Terminal resize was applied to the attachment's process.
    InteractiveProcessResized {
        attachment_id: String,
        cols: u16,
        rows: u16,
    },
    /// Bounded output resumed from the requested cursor.
    InteractiveProcessResumed {
        attachment_id: String,
        chunk: crate::interactive_process::InteractiveOutputChunk,
    },
    /// The cursor cannot be resumed incrementally; follow `resync`.
    InteractiveProcessResyncRequired {
        attachment_id: String,
        resync: crate::interactive_process::InteractiveResync,
    },
    /// The attachment's process terminated (bounded escalation).
    InteractiveProcessTerminated {
        attachment_id: String,
        handle: String,
        #[serde(default)]
        exit_code: Option<i32>,
        #[serde(default)]
        exit_signal: Option<i32>,
    },
    /// The attachment's handle was dropped, freeing scrollback.
    InteractiveProcessRemoved {
        attachment_id: String,
        handle: String,
    },
    HumanShellRunCreated {
        run: crate::human_shell::HumanShellRunMetadataDto,
        duplicate: bool,
    },
    HumanShellRunCapabilities {
        capabilities: crate::human_shell::HumanShellRunCapabilitiesDto,
    },
    HumanShellRunOutput {
        run: crate::human_shell::HumanShellRunMetadataDto,
        chunks: Vec<crate::human_shell::HumanShellOutputChunkDto>,
        next_sequence: u64,
        resync_required: bool,
        output_truncated: bool,
    },
    HumanShellRunCancelled {
        run_id: String,
    },
    HumanShellRunList {
        runs: Vec<crate::human_shell::HumanShellRunMetadataDto>,
    },
    /// One reviewable preview candidate, or `None` when the daemon does
    /// not hold it.
    LspPreviewRead {
        candidate: Option<crate::lsp::LspPreviewCandidateDto>,
    },
    /// One security review run, as the daemon holds it.
    SecurityReviewRun {
        run: crate::security_review::SecurityReviewRunDto,
    },
    // ── Project-Scoped Presence Leases ──
    /// Acknowledgement of a heartbeat with the server-computed expiry.
    PresenceHeartbeatAck {
        project_id: String,
        expires_at_ms: i64,
    },
    /// Bounded privacy-filtered presence snapshot for one project.
    PresenceSnapshot {
        snapshot: PresenceSnapshotDto,
    },
    /// Presence capability negotiation response.
    PresenceCapabilities {
        capabilities: PresenceCapabilitiesDto,
    },
    // ── Project Channel/Message Protocol ──
    /// Chat capability negotiation response.
    ChatCapabilities {
        capabilities: ChatCapabilitiesDto,
    },
    /// One durable project channel.
    ChatChannel {
        channel: ChatChannelDto,
    },
    /// Bounded project channel listing.
    ChatChannelList {
        channels: Vec<ChatChannelDto>,
        truncated: bool,
    },
    /// Bounded message history page for one channel.
    ChatHistory {
        channel_id: String,
        messages: Vec<ChatMessageDto>,
        next_cursor: u64,
        truncated: bool,
        retention_floor_seq: u64,
    },
    /// Bounded message history page walking *backwards* from
    /// `older_cursor` — the ascending page of messages strictly older
    /// than the client's current window. `has_older` reports that older
    /// messages remain past this page. `older_cursor` is the anchor for
    /// the next call, and is `None` only when the page is empty.
    ///
    /// Older daemons never send this variant; a client must confirm
    /// [`ChatCapabilitiesDto::backward_paging`] before requesting it.
    ChatHistoryOlder {
        channel_id: String,
        messages: Vec<ChatMessageDto>,
        #[serde(default)]
        older_cursor: Option<u64>,
        #[serde(default)]
        has_older: bool,
        #[serde(default)]
        retention_floor_seq: u64,
    },
    /// One durable message. `duplicate` is true when a retry converged
    /// on an already-stored idempotency key.
    ChatMessage {
        message: ChatMessageDto,
        #[serde(default)]
        duplicate: bool,
    },
    /// The caller's read marker for one channel.
    ChatReadMarker {
        channel_id: String,
        last_read_seq: u64,
        updated_at_ms: i64,
    },
    /// Bounded composing snapshot for one channel (content-free).
    ChatComposing {
        channel_id: String,
        composing: Vec<ChatComposingDto>,
    },
    /// Bounded incremental sync page for one channel.
    ChatSync {
        channel_id: String,
        messages: Vec<ChatMessageDto>,
        next_cursor: u64,
        resync_required: bool,
        retention_floor_seq: u64,
    },
    // ── Separately Authorized Structured Chat Actions ──
    /// One durable structured chat action. `duplicate` is true when a
    /// retry converged on an already-stored idempotency key (no second
    /// job is created).
    ChatAction {
        action: ChatActionDto,
        #[serde(default)]
        duplicate: bool,
    },
    /// Bounded structured-action listing for one channel, optionally
    /// filtered to one message.
    ChatActionList {
        channel_id: String,
        actions: Vec<ChatActionDto>,
    },
    // ── Chat Access Policy Views ──
    /// Project policy plus one channel policy (when requested).
    ChatPolicy {
        project: ChatProjectPolicyDto,
        #[serde(default)]
        channel: Option<ChatChannelPolicyDto>,
    },
    /// Project policy plus every channel policy in the project.
    ChatPolicyList {
        project: ChatProjectPolicyDto,
        channels: Vec<ChatChannelPolicyDto>,
    },
    // ── Membership/Device-Token Views ──
    /// Team administration capability negotiation response.
    TeamCapabilities {
        capabilities: TeamCapabilitiesDto,
    },
    /// One durable principal (metadata only, never secrets).
    TeamPrincipal {
        principal: TeamPrincipalDto,
    },
    /// Bounded principal listing (LocalOwner-only).
    TeamPrincipalList {
        principals: Vec<TeamPrincipalDto>,
        truncated: bool,
    },
    /// One durable project membership.
    TeamMembership {
        membership: TeamMembershipDto,
    },
    /// Bounded project membership listing.
    TeamMembershipList {
        memberships: Vec<TeamMembershipDto>,
        truncated: bool,
    },
    /// One personal-token record (metadata only, never secrets).
    TeamToken {
        token: TeamTokenDto,
    },
    /// Bounded token metadata listing for one principal (never secrets).
    TeamTokenList {
        tokens: Vec<TeamTokenDto>,
        truncated: bool,
    },
    /// Freshly minted device token. `plaintext` is the one-time
    /// `cggt_...` credential: it is returned exactly once here and never
    /// again through list/get, audit, events, or logs. The TUI renders it
    /// in a secret-safe modal whose close destroys the frontend copy.
    TeamTokenCreated {
        token: TeamTokenDto,
        plaintext: String,
    },
    // ── Controller Lease Views ──
    /// Current controller lease plus bounded inert requests (no secrets).
    SessionControl {
        #[serde(default)]
        controller: Option<SessionControllerDto>,
        #[serde(default)]
        requests: Vec<SessionControlRequestDto>,
        #[serde(default)]
        truncated: bool,
    },
    /// Updated controller lease after transfer/takeover/release/acquire.
    SessionControlUpdated {
        #[serde(default)]
        controller: Option<SessionControllerDto>,
    },
    // ── Approval / Sandbox / Effective Policy ──
    /// Daemon-owned principal preference (approval + sandbox + revision).
    /// The principal comes from transport authority.
    ApprovalPreference {
        preference: RuntimePreferenceDto,
    },
    /// The caller's durable,
    /// principal-scoped extended-thinking selection, projected with the
    /// rest of the runtime preference.
    ReasoningPreference {
        preference: RuntimePreferenceDto,
    },
    McpServers {
        #[serde(default)]
        snapshot: McpServerListDto,
    },
    SnippetList {
        snippets: Vec<SnippetDto>,
    },
    SnippetUpsert {
        snippet: SnippetDto,
    },
    SnippetDelete {
        snippet: SnippetDto,
    },
    SnippetFailure {
        error: SnippetErrorDto,
    },
    SnippetImport {
        report: SnippetImportReportDto,
    },
    SnippetExport {
        report: SnippetExportReportDto,
    },
    SnippetLibraryFailure {
        code: String,
        message: String,
    },
    // The result of a model selection that also carried a thinking
    // level. The preference is the authoritative row after the single
    // write, so the client adopts the revision instead of guessing it.
    ModelPreference {
        preference: RuntimePreferenceDto,
    },
    /// The daemon's reasoning capability
    /// advertisement.
    ReasoningCapabilities {
        capabilities: ReasoningCapabilitiesDto,
    },
    /// The caller's global favorite models and their compare-and-set revision.
    ModelFavorites {
        favorites: Vec<ModelFavoriteDto>,
        revision: u64,
    },
    /// Effective execution-policy snapshot for the caller's session
    /// context. Immutable once captured for a turn; mode changes apply
    /// on the next boundary.
    ExecutionPolicy {
        snapshot: ExecutionPolicySnapshotDto,
    },
    // ── Domain, Storage, and Protocol ────────────────────────────────
    /// Work-order capability negotiation response.
    WorkOrderCapabilities {
        capabilities: crate::work_order::WorkOrderCapabilitiesDto,
    },
    /// One durable work order. `duplicate` is true when a retry
    /// converged on an already-stored idempotency key.
    WorkOrder {
        work_order: crate::work_order::WorkOrderDto,
        #[serde(default)]
        duplicate: bool,
    },
    /// Atomically created batch. `duplicate` is true when a retry
    /// converged on an already-stored batch key (no second commit).
    WorkOrderBatch {
        work_orders: Vec<crate::work_order::WorkOrderDto>,
        #[serde(default)]
        duplicate: bool,
    },
    /// Bounded work-order listing for one project.
    WorkOrderList {
        work_orders: Vec<crate::work_order::WorkOrderDto>,
        #[serde(default)]
        next_cursor: Option<String>,
        truncated: bool,
    },
    /// One sequence lane with its deterministic member order.
    WorkOrderLane {
        lane: crate::work_order::SequenceLaneDto,
    },
    /// Bounded lane listing for one project.
    WorkOrderLaneList {
        lanes: Vec<crate::work_order::SequenceLaneDto>,
        truncated: bool,
    },
    /// One work-order occurrence record.
    WorkOrderOccurrence {
        occurrence: crate::work_order::WorkOrderOccurrenceDto,
    },
    /// Bounded occurrence listing for one work order.
    WorkOrderOccurrenceList {
        occurrences: Vec<crate::work_order::WorkOrderOccurrenceDto>,
        truncated: bool,
    },
    /// Bounded per-project summary counts.
    WorkOrderSummary {
        summary: crate::work_order::WorkOrderSummaryDto,
    },
    // ── Trigger management responses ─────────────────────────────────
    /// One task trigger. `secret` carries the one-time bearer only on a
    /// fresh creation; converged retries and all other paths set it to
    /// `None`. `duplicate` marks idempotent convergence.
    WorkOrderTrigger {
        trigger: crate::work_order::TaskTriggerMetadataDto,
        #[serde(default)]
        secret: Option<String>,
        #[serde(default)]
        duplicate: bool,
    },
    /// Bounded trigger metadata listing (never secrets or verifiers).
    WorkOrderTriggerList {
        triggers: Vec<crate::work_order::TaskTriggerMetadataDto>,
        truncated: bool,
    },
    /// The daemon's scratch usage report.
    ///
    /// Carries counts, sizes, ages, and opaque digests only: never an
    /// absolute path, never file content, never a session identity.
    ScratchUsage {
        report: crate::scratch::ScratchUsageReportDto,
    },
    /// The result of one scratch reclaim.
    ///
    /// Carries the digest, counts, and the verdict only: never an absolute
    /// path, never file content, never a session identity.
    ScratchReclaim {
        result: crate::scratch::ScratchReclaimResultDto,
    },
    /// The result of one read-only git read (Phase 3).
    ///
    /// Carries repository facts only: branch and dirtiness, a bounded
    /// count-and-name diff summary, or a bounded branch list. Never patch
    /// text, never a repository path.
    GitRead {
        result: crate::git::GitReadResultDto,
    },
    /// The result of one daemon-executed revert.
    ///
    /// Names the paths the revert restored and the paths it found already
    /// matching `HEAD`. It never carries file contents.
    GitRevert {
        result: crate::git::GitRevertResultDto,
    },
    /// The result of one daemon-executed diff read.
    ///
    /// Carries the diff's own bytes, so the frontend renders the answer the
    /// daemon produced instead of reading the working tree itself.
    GitDiff {
        result: crate::git::GitDiffResultDto,
    },
    /// Result of one human stage/unstage request.
    GitStage {
        result: crate::git::GitStageResultDto,
    },
    /// Result of one human commit request.
    GitCommit {
        result: crate::git::GitCommitResultDto,
    },
    /// Result of one human push request.
    GitPush {
        result: crate::git::GitPushResultDto,
    },
    /// Result of one commit-message generation request.
    GitCommitMessageGenerated {
        outcome: crate::git::GitCommitMessageOutcome,
    },
    /// The skill catalogue discovered for one project (Phase 3).
    ///
    /// Carries skill metadata only: name, description, namespace, digest,
    /// and resource count. Never a skill body, never a filesystem path.
    SkillCatalogueList {
        result: crate::skill::SkillCatalogueDto,
    },
    /// The daemon's answer to a promotion request.
    ///
    /// The daemon owns the durable promotion record, so the frontend reads
    /// the workflow's state from the daemon and never holds its own copy.
    SkillPromotion {
        result: crate::skill::SkillPromotionResultDto,
    },
    /// The daemon's command catalog.
    ///
    /// The daemon owns the catalog (ADR-0052), so the desktop and the TUI
    /// read the same list. The response is bounded, and an over-bound
    /// catalog is refused rather than truncated.
    CommandCatalog {
        catalog: CommandCatalogDto,
    },
    /// The result of one daemon-effect command execution.
    ///
    /// The execution was authorized in the daemon under `command.execute`
    /// and audited as a canonical `Run`; `run_id` names that run.
    CommandExecute {
        result: CommandExecuteResultDto,
    },
}

/// Bounded projection metadata returned by the durable session promotion
/// owner. Raw shell output is never represented by this DTO.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HumanShellPromotionDto {
    pub id: String,
    pub source_id: String,
    pub session_id: String,
    pub projection: String,
    pub projection_bytes: usize,
    pub status: String,
    pub created_at_ms: i64,
    pub expires_at_ms: i64,
    pub consumed_turn_id: Option<String>,
}

/// M002a (ADR-0035): one queued user prompt entry.
///
/// Carries the entry text because the user must eventually see and edit what
/// they wrote; the edit path owns editing. Every field defaults so a projection written
/// by a newer daemon stays readable by an older client and an absent queue
/// reads as empty.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UserPromptQueueEntryDto {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub ordinal: i64,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub text_bytes: usize,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub created_at_ms: i64,
    #[serde(default)]
    pub expires_at_ms: i64,
    /// When this entry becomes eligible, or `None` for an
    /// entry that was always immediate.
    ///
    /// `#[serde(default)]` is what makes the compatibility work in both
    /// directions: an older client that predates timers reads an absent field
    /// as `None`, which is exactly "no due time" rather than a sentinel it
    /// would have to interpret.
    #[serde(default)]
    pub run_at_ms: Option<i64>,
}

/// The outcome of handing a queued prompt to the running turn.
///
/// **Why three outcomes rather than an ack and an error.** The steer happens
/// *before* the settlement, so "the turn refused it" and "the turn took it but
/// the queue could not record that" are different states.
/// [`Self::AcceptedNotSettled`] is the honest third case: the turn holds the
/// text, the row is still `pending`, and it may be handed out again later.
///
/// `Refused` carries only a stable code, never a message and never prompt text,
/// so a frontend owns the wording and an unrecognised code degrades to the
/// code itself rather than to prose the daemon composed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UserPromptQueueSendNowResult {
    /// The running turn accepted the prompt **and** the queue recorded the
    /// settlement. The entry is terminal; it will not be delivered again.
    Accepted { turn_id: String },
    /// The running turn accepted the prompt, but the queue could not settle the
    /// entry, so the row is still `pending` and may run again as its own turn.
    AcceptedNotSettled { turn_id: String, code: String },
    /// The turn did not take the prompt. The entry is untouched and still
    /// waiting, so the user can simply try again or let the turn finish.
    Refused { code: String },
    /// There is no such live entry. The prompt left the queue — expired,
    /// deleted, or already delivered — and nothing was steered.
    EntryNotFound,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TurnAdmissionReceiptDto {
    pub submission_id: String,
    pub session_id: String,
    pub turn_id: String,
    pub status: String,
    pub accepted_at_ms: i64,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub session_id: String,
    pub project_id: String,
    #[serde(default)]
    pub workspace_id: Option<String>,
    /// Canonical project/workspace binding. Absent on legacy sessions.
    #[serde(default)]
    pub binding: Option<SessionBindingDto>,
    #[serde(default)]
    pub directory: String,
    pub status: String,
    pub selected_model: Option<String>,
    pub selected_agent: Option<String>,
    pub has_active_turn: bool,
    pub pending_permissions: Vec<String>,
    pub pending_questions: Vec<String>,
    pub input_tokens: Option<usize>,
    pub output_tokens: Option<usize>,
    pub active_subagents: usize,
    /// Active turn controller principal (safe coarse metadata only).
    #[serde(default)]
    pub controller_principal: Option<String>,
    #[serde(default)]
    pub controller_revision: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientSnapshot {
    pub client_id: String,
    pub client_name: String,
    pub connected_at: String,
    pub attached_sessions: Vec<String>,
}

/// What a session launch is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionLaunchIntentDto {
    /// A fresh session with no parent.
    New,
    /// A new session carrying the parent's conversation history.
    Fork,
}

/// Where a launched session runs.
///
/// Only **managed** checkouts are addressable. An external checkout has
/// no durable identity in the daemon, so there is nothing to bind a
/// session to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum SessionLaunchPlacementDto {
    /// Allocate a fresh managed checkout for the launch.
    NewManagedCheckout {
        /// Optional base branch or tag the checkout is created from.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base_ref: Option<String>,
        /// Optional target branch name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_branch: Option<String>,
    },
    /// Use an already-authorized managed checkout.
    ExistingManagedWorktree { worktree_id: String },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionOrigin {
    #[default]
    Explicit,
    Action,
}

impl SessionOrigin {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Explicit => "explicit",
            Self::Action => "action",
        }
    }

    pub fn from_stored(value: &str) -> Self {
        match value {
            "action" => Self::Action,
            _ => Self::Explicit,
        }
    }
}

// Request variants carry bounded request payloads by design: `JobSubmit`
// embeds the job spec (which carries the explicit remote target), and
// `WorkOrderCreate` embeds its request. The enum's largest variant is
// therefore the one that carries a payload, which is the point of the
// enum — the same reason `CoreResponse` and `CoreEvent` below are allowed.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CoreRequest {
    Initialize,
    DocumentCapabilities,
    DocumentOpen {
        project_id: String,
        workspace_id: String,
        relative_path: String,
        /// Which authority root confines this document. Defaults to
        /// `Workspace`; `GlobalAgent` reaches the user-level agent root under
        /// a stricter filename rule and is skipped by workspace-only paths.
        #[serde(default)]
        scope: document::DocumentScope,
    },
    /// Create one new workspace file and attach it.
    ///
    /// `DocumentOpen` requires the target to already exist, so a "create
    /// this file" flow cannot be expressed through it. This is the additive
    /// counterpart: it **never overwrites** (an existing target is refused),
    /// revalidates the same containment rules `DocumentOpen` applies, and
    /// returns the same `DocumentSnapshot` an open would, so the client
    /// continues through the ordinary replica path.
    DocumentCreate {
        project_id: String,
        workspace_id: String,
        relative_path: String,
        initial_text: String,
        /// See [`CoreRequest::DocumentOpen::scope`].
        #[serde(default)]
        scope: document::DocumentScope,
    },
    /// Delete one workspace file.
    ///
    /// Used to drop a user-authored agent config, including the override
    /// file that suppresses a built-in agent. Applies the same containment
    /// rules as `DocumentCreate`; a missing target is reported as success.
    DocumentDelete {
        project_id: String,
        workspace_id: String,
        relative_path: String,
        /// See [`CoreRequest::DocumentOpen::scope`].
        #[serde(default)]
        scope: document::DocumentScope,
    },
    /// One daemon-owned workspace file mutation (create file/directory,
    /// rename, duplicate, copy, trash, permanent delete, ignore append).
    ///
    /// The daemon resolves the canonical workspace root from its durable
    /// project/workspace binding, enforces containment and executes the
    /// mutation under the checkout writer fence. Paths are relative and the
    /// daemon answers with a typed, path-redacted outcome.
    WorkspaceFileMutation {
        request: workspace_files::WorkspaceFileMutationRequestDto,
    },
    /// Undo the latest journaled workspace file mutation for one workspace.
    WorkspaceFileUndo {
        request: workspace_files::WorkspaceFileUndoRequestDto,
    },
    /// Redo the latest undone workspace file mutation for one workspace.
    WorkspaceFileRedo {
        request: workspace_files::WorkspaceFileRedoRequestDto,
    },
    DocumentSnapshotGet {
        project_id: String,
        document_id: String,
    },
    DocumentStatusGet {
        project_id: String,
        document_id: String,
    },
    DocumentWriterAcquire {
        project_id: String,
        document_id: String,
    },
    DocumentChange {
        project_id: String,
        document_id: String,
        writer_lease: String,
        base_revision: u64,
        change_id: String,
        transaction: DocumentTransactionDto,
    },
    DocumentSave {
        project_id: String,
        document_id: String,
        writer_lease: String,
        expected_revision: u64,
    },
    DocumentReload {
        project_id: String,
        document_id: String,
        writer_lease: String,
        expected_revision: u64,
    },
    DocumentClose {
        project_id: String,
        document_id: String,
    },
    EditorInlineGenerate {
        request_id: String,
        project_id: String,
        workspace_id: String,
        document_id: String,
        document_revision: u64,
        anchor: u64,
        context_before: u32,
        context_after: u32,
        instruction: String,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        reasoning: Option<ReasoningOverride>,
    },
    /// One bounded daemon-owned workspace directory
    /// listing — inert metadata only (`direct_project` + `file.read`).
    ///
    /// The daemon resolves the session's project/workspace and permitted
    /// root, enforces containment, then lists entries on the daemon host.
    /// No file bodies, no absolute daemon paths. Old daemons report
    /// `Unsupported`; clients must never fall back to a local `read_dir`.
    WorkspaceDirectoryList {
        request: document::WorkspaceDirectoryListRequestDto,
    },
    /// Phase 3: one read-only git read — status, diff summary, or branch
    /// list (`direct_project` + `git.read`).
    ///
    /// The daemon resolves the repository root from its own durable project
    /// binding, so this request carries a `project_id` and never a
    /// filesystem path. The read is served by the read-only git fact layer
    /// and mutates nothing: there is no write path here to reach.
    GitRead {
        request: crate::git::GitReadRequestDto,
    },
    /// The daemon-executed `/revert`.
    ///
    /// The daemon owns the write: it resolves the checkout from its own
    /// durable binding, contains every path inside it, takes the checkout's
    /// writer permit, and issues the typed `GitOperation`. A frontend never
    /// spawns `git` for this.
    GitRevert {
        request: crate::git::GitRevertRequestDto,
    },
    /// The daemon-executed diff read.
    ///
    /// The daemon owns the read: it resolves the checkout from its own
    /// durable binding, reads the bytes through the read-only git fact
    /// layer, and answers with the diff's own bytes. A frontend never
    /// spawns `git` for this.
    GitDiff {
        request: crate::git::GitDiffRequestDto,
    },
    /// Stage or unstage validated paths in the daemon-bound checkout.
    GitStage {
        request: crate::git::GitStageRequestDto,
    },
    /// Commit staged changes or a validated path selection.
    GitCommit {
        request: crate::git::GitCommitRequestDto,
    },
    /// Push the current branch to a remote under the human-attested policy.
    GitPush {
        request: crate::git::GitPushRequestDto,
    },
    /// Generate a commit message from the staged diff without creating a turn.
    GitCommitMessageGenerate {
        request: crate::git::GitCommitMessageGenerateRequestDto,
    },
    /// Phase 3: the skill catalogue for one project (`direct_project` +
    /// `project.read`).
    ///
    /// The daemon builds the catalogue with the canonical skill registry, so
    /// discovery is never re-implemented on the request path. The response
    /// is metadata only — no skill body, no filesystem path.
    SkillCatalogueList {
        request: crate::skill::SkillCatalogueRequestDto,
    },
    /// The ask, as **one** request.
    ///
    /// The daemon stages the evidence and admits the turn together. The
    /// frontend names the run and the question; the daemon reads its own
    /// run bytes, redacts the assembled evidence and admits the turn under
    /// its own transaction boundary. There is therefore no state in which
    /// the evidence is staged and the turn was not admitted.
    SessionPromptSubmitWithHumanShellPromotions {
        session_id: String,
        text: String,
        plan_mode: bool,
        human_shell_promotions: Vec<crate::human_shell::HumanShellPromotionStageDto>,
    },
    /// Ask the daemon to compact this session's context.
    ///
    /// The daemon performs the compaction and does not refuse. The request
    /// names the session it compacts and nothing else.
    SessionCompact {
        session_id: String,
    },
    /// One request against the daemon's promotion
    /// workflow.
    ///
    /// The daemon owns the durable promotion record, so every step of the
    /// workflow — staging, listing, previewing, rejecting and publishing —
    /// is a request against the daemon's store. The request is keyed on the
    /// canonical `WorkspaceId`, which is the namespace the record lives in.
    SkillPromotion {
        request: crate::skill::SkillPromotionRequestDto,
    },
    /// Read the daemon's command catalog.
    ///
    /// The catalog is the single definition of what commands exist; no
    /// frontend compiles a second list. The response is bounded, and the
    /// daemon refuses an over-bound catalog rather than truncating it.
    CommandCatalog {
        scope: CommandCatalogScopeDto,
    },
    /// Execute one daemon-effect command form.
    ///
    /// The daemon authorizes the request under `command.execute` — the
    /// capability the catalog entry names — and audits it as a canonical
    /// `Run`. A frontend-effect command id is refused: the daemon does not
    /// execute what the frontend owns.
    CommandExecute {
        request: CommandExecuteRequestDto,
    },
    AssetRefresh {
        request: AssetRefreshRequestDto,
    },
    AssetRefreshStatus {
        scope: AssetRefreshScopeDto,
    },
    AssetRefreshCapabilities,
    /// Analyze the selected workspace and issue an ephemeral, daemon-bound
    /// token for publishing a reviewed root `AGENTS.md` candidate.
    ProjectInitDraftGet {
        project_id: String,
        workspace_id: String,
    },
    /// Publish a daemon-issued draft token. Target and content are not client
    /// supplied; project/workspace IDs exist for direct-project authorization.
    ProjectInitPublish {
        project_id: String,
        workspace_id: String,
        draft_token: String,
    },
    EggpoolConnectionCreate {
        request: CreateEggpoolConnectionRequest,
    },
    /// Provider-neutral secret-bearing create request. New production
    /// callers must use this variant; `EggpoolConnectionCreate` remains only
    /// as a temporary compatibility adapter over the same generic service.
    ProviderConnectionCreate {
        request: CreateProviderConnectionRequest,
    },
    /// Import the provider connections that predate the configuration file
    /// into it, once, with a receipt. The daemon owns the rows and the file,
    /// so the request carries nothing but the dry-run flag.
    ProviderConnectionImport {
        dry_run: bool,
    },
    /// Secret-free daemon-owned provider setup catalog for selection
    /// surfaces. Carries no secrets and is safe for remote transport.
    ProviderSetupList,
    /// Start a daemon-owned OAuth sign-in flow (x.ai device or ChatGPT
    /// loopback) that provisions a durable connection on completion. Carries
    /// no secret; the optional flow_id is an opaque client-chosen handle used
    /// only to correlate status/cancel and must be unique.
    ProviderOAuthBegin {
        provider_id: String,
        #[serde(default)]
        display_name: Option<String>,
        scope: ProviderConnectionScope,
        #[serde(default)]
        flow_id: Option<String>,
    },
    /// Read the current non-secret snapshot of one OAuth flow.
    ProviderOAuthStatus {
        flow_id: String,
    },
    /// Cancel one pending OAuth flow and discard transient sign-in state.
    ProviderOAuthCancel {
        flow_id: String,
    },
    EggpoolConnectionCancel {
        operation_id: String,
    },
    EggpoolConnectionStatus {
        operation_id: String,
    },
    ProviderConnectionList,
    ProviderConnectionModels {
        connection_id: String,
    },
    /// Secret-bearing rotation request. The secret is an opaque local input
    /// handle and is rejected by the remote WebSocket transport.
    ConnectionRotateBegin {
        request_id: String,
        connection_id: String,
        expected_revision: u64,
        change: ConnectionRotateChange,
        secret: SecretInputRef,
    },
    /// Local-only staging request. The plaintext is accepted only across the
    /// daemon's local authenticated boundary and is immediately moved into a
    /// bounded daemon-owned secret buffer.
    ConnectionRotateSecretStage {
        request_id: String,
        secret: SecretInput,
    },
    ConnectionRotateCancel {
        request_id: String,
    },
    ConnectionRotateStatus {
        request_id: String,
    },
    ConnectionRefreshBegin {
        connection_id: String,
        expected_revision: u64,
    },
    ConnectionRefreshCancel {
        operation_id: String,
    },
    ConnectionRefreshStatus {
        operation_id: String,
    },
    ConnectionGet {
        connection_id: String,
    },
    ConnectionListDetail,
    ConnectionEnable {
        connection_id: String,
        expected_revision: u64,
        #[serde(default)]
        require_probe: bool,
    },
    ConnectionDisable {
        connection_id: String,
        expected_revision: u64,
    },
    ConnectionDelete {
        connection_id: String,
        expected_revision: u64,
    },
    ConnectionRestore {
        connection_id: String,
        expected_revision: u64,
    },
    ConnectionPurge {
        connection_id: String,
        expected_revision: u64,
    },
    Subscribe {
        session_id: Option<String>,
    },
    Resume {
        session_id: Option<String>,
        from_event_seq: u64,
    },
    SessionList {
        project_id: String,
        show_archived: bool,
        limit: usize,
    },
    SessionCreate {
        directory: String,
        title: Option<String>,
        /// Optional canonical identity for identity-aware clients.
        #[serde(default)]
        project_id: Option<String>,
        /// Optional canonical workspace for identity-aware clients.
        #[serde(default)]
        workspace_id: Option<String>,
        #[serde(default)]
        origin: SessionOrigin,
    },
    SessionAttach {
        session_id: String,
    },
    SessionLoad {
        session_id: String,
    },
    SessionMessagesLoad {
        session_id: String,
    },
    SessionMessageCounts {
        session_ids: Vec<String>,
    },
    /// Read one bounded page of a delegated run's recorded transcript.
    ///
    /// The read is **session-scoped**: `session_id` names the session the
    /// caller claims, and the daemon re-resolves the run's *own* owning
    /// session from the durable run/task origin before reading a single
    /// row. A client-supplied session id is a claim, never a proof.
    ///
    /// `from_ordinal` is the store's own durable cursor. The daemon clamps
    /// it to a non-negative value and clamps `limit` to the declared page
    /// row ceiling; the response carries the authoritative cursor to pass
    /// back.
    AgentRunTranscriptRead {
        session_id: String,
        /// The canonical durable run id.
        run_id: String,
        /// The cursor to read from. Negative values are clamped to zero.
        from_ordinal: i64,
        /// The requested row count. Clamped to the declared page ceiling.
        limit: u32,
    },
    SessionFork {
        session_id: String,
    },
    /// Launch a session into an isolated checkout.
    ///
    /// Distinct from [`CoreRequest::SessionFork`]: a fork *copies
    /// history*, a launch *places* a session. Overloading `SessionFork`
    /// with a placement would make "fork into the parent's workspace"
    /// and "fork into a new checkout" indistinguishable on the wire.
    SessionLaunch {
        project_id: String,
        intent: SessionLaunchIntentDto,
        /// The parent session, required for a fork.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_session_id: Option<String>,
        placement: SessionLaunchPlacementDto,
        /// The idempotency key. A retry with the same key and the same
        /// request converges on the original launch; a retry with the
        /// same key and a different request is refused.
        idempotency_key: String,
    },
    SessionDelete {
        session_id: String,
        permanent: bool,
    },
    SessionArchive {
        session_id: String,
        unarchive: bool,
    },
    SessionRestore {
        session_id: String,
    },
    SessionShare {
        session_id: String,
    },
    SessionUnshare {
        session_id: String,
    },
    SessionRename {
        session_id: String,
        new_title: String,
    },
    SessionExport {
        session_id: String,
    },
    SessionImportData {
        data: serde_json::Value,
    },
    SessionCreateFromTemplate {
        template: crate::dto::SessionTemplate,
        /// Legacy project projection, now optional for identity-aware
        /// clients that provide the explicit project/workspace context.
        #[serde(default)]
        project_id: Option<String>,
        directory: String,
        /// Optional canonical workspace for identity-aware clients.
        #[serde(default)]
        workspace_id: Option<String>,
    },
    TurnSubmit {
        session_id: String,
        text: String,
        plan_mode: bool,
        model: String,
        agents: Vec<crate::dto::Agent>,
        current_agent_idx: usize,
        messages: Vec<crate::dto::ProviderMessage>,
        /// Per-turn extended-thinking override chosen in the TUI.
        ///
        /// This is a frontend preference, not durable session state: it is
        /// sent on each submit rather than persisted, so it never has to be
        /// migrated and cannot go stale against the model. `None` means "use
        /// the agent/model-profile default" — the pre-existing behavior.
        #[serde(default)]
        reasoning: Option<ReasoningOverride>,
        /// Previously staged human-shell projections to include in this
        /// accepted turn. Empty for ordinary turns.
        #[serde(default)]
        human_shell_promotion_ids: Vec<String>,
    },
    /// Desktop session slice: minimal prompt submission. The
    /// daemon resolves model/agents/messages from durable session
    /// selection and daemon-owned agent configuration, then submits
    /// through the same `TurnSubmit` runtime path. Narrow clients
    /// (desktop) send only user intent; they never resolve or supply
    /// provider identity. Fails closed when no durable model
    /// selection exists.
    SessionPromptSubmit {
        session_id: String,
        text: String,
        plan_mode: bool,
        /// Previously staged human-shell projections to include atomically
        /// with this session-composed prompt.
        #[serde(default)]
        human_shell_promotion_ids: Vec<String>,
    },
    SessionRetry {
        session_id: String,
        #[serde(default)]
        expected_turn_id: Option<String>,
    },
    HumanShellPromotionStage {
        session_id: String,
        promotion_id: String,
        source_id: String,
        projection: String,
    },
    HumanShellPromotionsGet {
        session_id: String,
    },
    /// M002a (ADR-0035): read the durable user prompt queue projection for one
    /// session. Read-only by construction — no queue-mutation variant exists in
    /// this milestone (M002b owns add/edit/delete/reorder, gated on ADR-0037).
    UserPromptQueueList {
        session_id: String,
    },
    /// M002b (ADR-0037): append one entry to the durable queue.
    ///
    /// `entry_id` is client-supplied and is the at-most-once key: a duplicate
    /// retry with the same id converges on the existing entry rather than
    /// creating a second one. That is at-most-once by identity and adds no
    /// receipt namespace, which ADR-0035 forbids.
    ///
    /// On a session whose queue does not exist yet, this is the one operation
    /// that creates it, adopting the calling principal as owner in the same
    /// transaction.
    UserPromptQueueAdd {
        session_id: String,
        entry_id: String,
        text: String,
        /// Optional due time in epoch milliseconds.
        ///
        /// `None` — and any older client that simply omits it — is an
        /// ordinary immediate entry. A due time at or beyond the entry's expiry
        /// is refused with `user_prompt_queue_due_time_after_expiry` rather
        /// than clamped to it.
        #[serde(default)]
        run_at_ms: Option<i64>,
    },
    /// M002b: replace one entry's text. Identity and position are unchanged; an
    /// over-bound edit is refused, never truncated, and an expired entry is
    /// never resurrected.
    UserPromptQueueEdit {
        session_id: String,
        entry_id: String,
        text: String,
        /// Replace the due time in the same transaction.
        #[serde(default)]
        run_at_ms: Option<i64>,
    },
    /// M002b: remove one entry; the rest renumber densely.
    UserPromptQueueDelete {
        session_id: String,
        entry_id: String,
    },
    /// M002b: write the complete desired order of the live entries.
    ///
    /// `entry_ids` is a permutation of the live set, not a patch and not a move;
    /// anything else is refused. Reorder is its own operation rather than an
    /// index argument smuggled through another request, which ADR-0035 forbids.
    UserPromptQueueReorder {
        session_id: String,
        entry_ids: Vec<String>,
    },
    /// M002b (ADR-0037): explicitly claim ownership of this session's queue.
    ///
    /// The only operation that repairs an **unowned** queue, which otherwise has
    /// no authorized mutator at all. It never seizes a queue that already has a
    /// different owner — that is what transfer is for.
    UserPromptQueueAdopt {
        session_id: String,
    },
    /// M002b (ADR-0037): move ownership to a recipient under a CAS revision
    /// fence. Mirrors `SessionControlTransfer`, including its capability
    /// requirement, so two concurrent transfers converge on one winner.
    UserPromptQueueTransfer {
        session_id: String,
        recipient_principal: String,
        expected_revision: u64,
    },
    /// Hand one queued prompt to the turn that is **already
    /// running**, instead of waiting for that turn to finish.
    ///
    /// Deliberately carries no `turn_id`. The daemon resolves the active turn
    /// from its own runtime handle, so a client cannot steer a turn that has
    /// already ended by naming the id it saw a moment ago. The turn that is
    /// running when the daemon reads its handle is the turn that gets it.
    ///
    /// The prompt text is not in the request: the client names the entry, and
    /// the daemon loads the text it already stored under ADR-0035's durability
    /// rule. A client therefore cannot submit text that no queue entry accounts
    /// for.
    UserPromptQueueSendNow {
        session_id: String,
        entry_id: String,
    },
    TurnCancel {
        session_id: String,
        turn_id: String,
    },
    TurnSteer {
        session_id: String,
        turn_id: String,
        text: String,
    },
    AgentSelect {
        session_id: String,
        agent_name: String,
    },
    ModelSelect {
        session_id: String,
        model: String,
        // The thinking level selected in the same gesture as the
        // model. Additive and defaulted: an older client omits it, and the
        // daemon then leaves the stored reasoning selection untouched.
        #[serde(default)]
        reasoning: Option<ReasoningOverride>,
        // The runtime_preferences revision the client last saw. Both
        // dimensions are written under this one compare-and-set, so a model
        // choice can no longer invalidate the client's own cached revision
        // for the reasoning dimension. None skips the check.
        #[serde(default)]
        expected_revision: Option<u64>,
    },
    /// Provider Connections Milestone 3: read the session's current
    /// connection/model selection. Resolves the legacy `provider/model`
    /// string on demand and returns a typed diagnostic when no
    /// connection matches.
    SessionSelectionGet {
        session_id: String,
    },
    /// Provider Connections Milestone 3: list connections available to
    /// the current session for selection. Always redacted; never carries
    /// credentials.
    SessionSelectionList {
        session_id: String,
    },
    /// Provider Connections Milestone 3: write a new connection + model
    /// selection for a session with optimistic revision checks.
    SessionSelectionUpdate {
        request: Box<UpdateSessionSelectionRequest>,
    },
    /// Provider Connections Milestone 3: list the bounded model catalog
    /// for a single connection, scoped to the session's authoritative
    /// context. The catalog revision is returned so stale revisions are
    /// detected.
    SessionSelectionModels {
        session_id: String,
        connection_id: String,
    },
    SessionLifecycleGet {
        session_id: String,
    },
    ModelsRefresh,
    PermissionRespond {
        id: String,
        choice: String,
    },
    QuestionRespond {
        id: String,
        answers: serde_json::Value,
    },
    MemorySearch {
        query: String,
    },
    MemoryList {
        namespace: String,
    },
    MemoryRemember {
        text: String,
        namespace: Option<String>,
    },
    MemoryForget {
        id: String,
    },
    MemoryConsolidate {
        session_id: String,
    },
    HabitCandidateList {
        session_id: String,
        ready_only: bool,
    },
    HabitCandidateDismiss {
        session_id: String,
        habit_id: String,
    },
    TaskList,
    TaskSchedule {
        session_id: String,
        interval_secs: u64,
        message: String,
    },
    TaskDelete {
        id: u64,
    },
    WorktreeList {
        project_dir: String,
    },
    /// Inspect one durable CodeGG-managed worktree.
    ManagedWorktreeGet {
        worktree_id: String,
    },
    /// List bounded durable managed worktree records.
    ManagedWorktreeList {
        #[serde(default)]
        workspace_id: Option<String>,
        #[serde(default)]
        repository_id: Option<String>,
        #[serde(default)]
        run_id: Option<String>,
        #[serde(default)]
        include_removed: bool,
    },
    /// Request safe cleanup. The caller must supply the observed lease
    /// generation so stale cleanup cannot target a re-leased worktree.
    ManagedWorktreeCleanup {
        worktree_id: String,
        lease_generation: u64,
    },
    ManagedWorktreeArchive {
        worktree_id: String,
        lease_generation: u64,
    },
    /// Phase 2: register or look up the workspace rooted at `root`.
    /// Returns the same workspace id on every call (idempotent).
    WorkspaceRegister {
        root: String,
    },
    /// Register or look up one host-canonicalized remote directory as a
    /// target-qualified workspace and bind its logical project. Local-owner
    /// only: the host must be active and connected and the root is validated
    /// as remote text, never through a local path resolver.
    WorkspaceRegisterRemote {
        request: WorkspaceRegisterRemoteRequestDto,
    },
    /// Phase 2: list registered workspaces (archived ones opt-in).
    WorkspaceList {
        include_archived: bool,
    },
    /// Phase 2: archive a workspace. Subsequent turn submissions for its
    /// sessions are rejected until the workspace is rebound or restored.
    WorkspaceArchive {
        workspace_id: String,
    },
    /// Phase 2: snapshot a single workspace by id.
    WorkspaceSnapshotRequest {
        workspace_id: String,
    },
    ProjectAgentTrustRead {
        workspace_id: String,
    },
    ProjectAgentTrustRecord {
        workspace_id: String,
        allowed: bool,
    },
    /// Phase 3: snapshot of every active workspace service bundle.
    /// Used by remote/socket TUIs to render health indicators and by
    /// the `WorkspaceServiceRegistry::evict_idle` task to surface
    /// decisions over the protocol.
    WorkspaceServicesSnapshot,
    /// Phase 3: reload a workspace's configuration snapshot, bumping
    /// the revision seen by future leases. Existing leases continue
    /// to see their previously-held snapshot.
    WorkspaceConfigReload {
        workspace_id: String,
    },
    /// Bounded repositories-panel projection: pinned sessions, active
    /// repositories and their sessions, and live activity (ADR-0103).
    ReposPanelQuery,
    /// Pin or unpin one session in the ordered stack. Returns the fresh
    /// panel snapshot.
    ReposPinToggle {
        session_id: String,
    },
    /// Remove one repository from the panel. Archives the project and its
    /// active sessions without deleting files, workspaces or worktrees.
    /// Returns the fresh panel snapshot.
    ReposProjectRemove {
        project_id: String,
    },
    /// Bounded daemon-mediated directory listing rooted at the daemon
    /// user's home when `path` is absent. With `host_id` the listing runs on
    /// that remote node; absent keeps the local filesystem.
    ReposDirectoryList {
        #[serde(default)]
        path: Option<String>,
        #[serde(default)]
        host_id: Option<String>,
    },
    /// Create one directory under an explicit parent for the repository
    /// picker. `name` must be a single path component. With `host_id` the
    /// directory is created on that remote node.
    ReposDirectoryCreate {
        parent: String,
        name: String,
        #[serde(default)]
        host_id: Option<String>,
    },
    /// Daemon-resolved new-session option lists for one repository
    /// (ADR-0103 D7).
    ReposNewSessionOptions {
        project_id: String,
    },
    /// Start a session from the new-session box's resolved repository /
    /// worktree / branch selection (ADR-0103 D7).
    ReposNewSessionStart {
        project_id: String,
        /// `local`, `new`, or `existing`.
        worktree_kind: String,
        #[serde(default)]
        worktree_id: Option<String>,
        /// Base branch for `new`; absent falls back to the repository default.
        #[serde(default)]
        base_branch: Option<String>,
        /// Target branch for `new`; absent or blank asks the daemon to
        /// generate one.
        #[serde(default)]
        target_branch: Option<String>,
        /// Optional caller idempotency key for the new-worktree launch.
        #[serde(default)]
        idempotency_key: Option<String>,
    },
    /// List durable remote SSH hosts with live connection status.
    RemoteHostList,
    /// Add or revive one remote SSH host. The optional password is
    /// write-only and is never echoed.
    RemoteHostAdd {
        request: RemoteHostAddRequestDto,
    },
    /// Tombstone one remote SSH host, stop its connection and remove its
    /// stored password. Bound remote workspaces and sessions are preserved.
    RemoteHostDelete {
        host_id: String,
    },
    /// Request an immediate connection attempt for one remote SSH host.
    RemoteHostConnect {
        host_id: String,
    },
    /// List durable logical projects.
    ProjectList {
        #[serde(default)]
        include_archived: bool,
        #[serde(default)]
        limit: usize,
    },
    ProjectGet {
        project_id: String,
    },
    ProjectRegister {
        request: ProjectRegisterRequestDto,
    },
    ProjectArchive {
        project_id: String,
    },
    ProjectRestore {
        project_id: String,
    },
    ProjectDelete {
        request: ProjectDeleteRequestDto,
    },
    ProjectUpdate {
        request: ProjectUpdateRequestDto,
    },
    ProjectHealth {
        project_id: String,
        workspace_id: String,
    },
    ProjectCatalogCapabilities,
    /// Bounded global Workspace dashboard.
    /// Enumeration-style: returns only projects visible to the bound
    /// principal (`project.read`). Per-row counts additionally require
    /// `session.read`; rows without it carry `counts_visible == false`
    /// with zeroed counts. `cursor` is the last `project_id` of the
    /// previous page; `limit` clamps to
    /// `work_order::MAX_WORKSPACE_DASHBOARD_LIMIT`.
    WorkspaceDashboard {
        #[serde(default)]
        cursor: Option<String>,
        #[serde(default)]
        limit: Option<u32>,
        #[serde(default)]
        include_archived: bool,
    },
    /// Phase 3: list runs visible from the workspace's RunStore. The
    /// run query parameters mirror `RunStore::list_runs`.
    RunList {
        workspace_id: String,
        query: RunQueryDto,
    },
    /// Phase 3: read a single run record.
    RunGet {
        workspace_id: String,
        run_id: String,
    },
    /// Phase 3: read a range of an artifact's bytes from the
    /// workspace's RunStore. The response is a binary chunk carried
    /// inside a JSON envelope for transport simplicity.
    RunArtifactRead {
        workspace_id: String,
        artifact_id: String,
        start: usize,
        end: usize,
    },
    /// Re-execute a supported historical run as a fresh durable child.
    RunRerun {
        workspace_id: String,
        parent_run_id: String,
        #[serde(default)]
        session_id: Option<String>,
    },
    GoalSet {
        session_id: String,
        project_id: String,
        objective: String,
    },
    GoalFromFile {
        session_id: String,
        project_id: String,
        path: String,
    },
    GoalShow {
        session_id: String,
    },
    GoalPause {
        session_id: String,
    },
    GoalResume {
        session_id: String,
    },
    GoalClear {
        session_id: String,
    },
    GoalDone {
        session_id: String,
    },
    GoalCheckpoint {
        session_id: String,
        project_id: String,
    },
    /// Load the persisted todo list for a session so the TUI can render
    /// it without keeping a separate `Arc<Mutex<TodoState>>` in sync.
    TodoList {
        session_id: String,
    },
    /// Bind an existing, repository-local Eggplan Plan to this session's
    /// CodeGG runtime mirror.
    ///
    /// Host/user-authorized only: it is never a model-selected planning tool,
    /// and it accepts no state-root path, URL, provider policy, or parent
    /// traversal. The repository-local `.eggplan` root under the canonical
    /// workspace is the only accepted state location.
    WorkPlanBindRepository {
        session_id: String,
        eggplan_plan_id: String,
    },
    /// Bounded repository-binding status for the session's active plan.
    WorkPlanRepositoryBinding {
        session_id: String,
    },
    /// Author a one-shot WorkOrder binding request for a repository-local
    /// Eggplan Plan. The model-facing WorkOrder tool cannot
    /// substitute repository paths or provider policy; this operation takes
    /// only a plan identity.
    WorkOrderBindRepository {
        work_order_id: String,
        eggplan_plan_id: String,
    },
    /// Load the active goal snapshot (and progress) for a session.
    ActiveGoalLoad {
        session_id: String,
    },
    /// Set or replace the goal budget. The store revives a
    /// `BudgetLimited` goal to `Active` if the new budget is high
    /// enough to satisfy the existing usage.
    GoalSetBudget {
        session_id: String,
        max_turns: Option<i64>,
        max_model_tokens: Option<i64>,
        max_tool_calls: Option<i64>,
        max_wallclock_secs: Option<i64>,
    },
    SnapshotSession {
        session_id: String,
    },
    SnapshotWorkspace {
        project_dir: String,
    },
    SnapshotModels,
    SnapshotDaemon,
    /// Route a TTS speak request through the daemon's `NotificationRouter`
    /// rather than speaking locally. Used in `RemoteCore` mode where the
    /// local TUI has no audio output of its own.
    ///
    /// `kind` and `priority` are optional string labels (`turn_completed`,
    /// `turn_failed`, `awaiting_input`, `permission_required`,
    /// `question_required`, `subagent_completed`, `subagent_failed`,
    /// `error`; and `low` / `normal` / `high` / `urgent` respectively).
    /// Unknown values fall back to a normal-priority `AwaitingInput`
    /// event so the router still surfaces the message.
    NotificationSpeak {
        text: String,
        kind: Option<String>,
        priority: Option<String>,
        session_id: Option<String>,
    },
    /// Ask the daemon to stop any currently-active TTS playback
    /// (delegates to the `AudioArbiter` interrupt channel).
    NotificationStop,
    // ── Phase 4: Durable Jobs and Schedules ──────────────────────────
    /// Submit a new durable job.
    JobSubmit {
        spec: JobSubmitDto,
    },
    /// Request the current bounded scheduler snapshot.
    SchedulerSnapshot,
    /// Read the host telemetry of the named Eggwork nodes.
    ///
    /// A read-only operator request: it observes a remote node's host and
    /// never creates, mutates or releases a job. `node_id` selects one
    /// `[eggwork.nodes]` table key; `None` asks for every configured node.
    ///
    /// The answer carries one snapshot per node, including the nodes that
    /// could not be read — a node without a usable observation reports a
    /// bounded diagnostic rather than being omitted or zero-filled.
    NodeTelemetry {
        /// The `[eggwork.nodes]` table key to read, or every node.
        #[serde(default)]
        node_id: Option<String>,
    },
    /// Wait for one durable job completion without giving the client direct
    /// access to scheduler internals.
    JobWait {
        job_id: String,
        #[serde(default)]
        timeout_ms: Option<u64>,
    },
    /// Fetch a single job record by id.
    JobGet {
        job_id: String,
    },
    /// List jobs matching a query.
    JobList {
        query: JobQueryDto,
    },
    /// Request cancellation of a running or queued job.
    JobCancel {
        job_id: String,
        #[serde(default)]
        reason: Option<String>,
    },
    /// Retry a failed or timed-out job by creating a new attempt.
    JobRetry {
        job_id: String,
    },
    /// List all attempts for a job.
    JobAttempts {
        job_id: String,
    },
    /// Create a new durable schedule.
    ScheduleCreate {
        spec: ScheduleCreateDto,
    },
    /// List schedules, optionally filtered by workspace.
    ScheduleList {
        #[serde(default)]
        workspace_id: Option<String>,
        #[serde(default)]
        include_archived: bool,
    },
    /// Fetch a single schedule record by id.
    ScheduleGet {
        schedule_id: String,
    },
    /// Pause a schedule.
    SchedulePause {
        schedule_id: String,
    },
    /// Resume a paused schedule.
    ScheduleResume {
        schedule_id: String,
    },
    /// Delete a schedule.
    ScheduleDelete {
        schedule_id: String,
    },
    /// Trigger a recovery pass and return the report.
    JobRecoveryReport,
    // ── Authenticated idle-continuation grants ──
    /// Approve exactly one bounded idle continuation for a background
    /// wait. Identity (principal/session/workspace/model/connection) is
    /// resolved server-side from the transport authority and the owning
    /// session row; the payload carries only locators and bounds, never
    /// identity. Creating the grant IS the approval: the gate requires
    /// `agent.invoke` on the owning session's project, the same authority
    /// sufficient to submit the future turn. No default credentials, no
    /// silent approval, no upgrade of legacy grant rows.
    ContinuationGrantCreate {
        session_id: String,
        notice_job_id: String,
        #[serde(default)]
        allowed_model: Option<String>,
        #[serde(default)]
        allowed_connection: Option<String>,
        #[serde(default)]
        max_continuations: Option<u32>,
        #[serde(default)]
        max_tokens: Option<u64>,
        #[serde(default)]
        max_tool_calls: Option<u32>,
        #[serde(default)]
        max_duration_ms: Option<i64>,
        #[serde(default)]
        ttl_ms: Option<i64>,
    },
    /// Revoke a grant created through `ContinuationGrantCreate`. Scoped
    /// to the owning session; revocation takes effect at the next wake
    /// revalidation and through the existing in-turn controller and
    /// permission paths for a running delegated turn.
    ContinuationGrantRevoke {
        session_id: String,
        grant_id: String,
    },
    /// Inspect one grant bound to the owning session. Unknown or
    /// foreign-session grants read as absent (privacy-safe, same shape
    /// as the job surfaces).
    ContinuationGrantStatus {
        session_id: String,
        grant_id: String,
    },
    // ── Session Projections M2: Replay Protocol ──────────────────────
    /// Query daemon projection replay capabilities and limits.
    ProjectionCapabilities,
    /// Subscribe to a canonical projection stream.
    ProjectionSubscribe {
        request: crate::projection::replay::ProjectionSubscriptionRequest,
    },
    /// Resume from a cursor and optionally receive a snapshot on resync.
    ProjectionResume {
        cursor: crate::projection::replay::ProjectionCursor,
        #[serde(default)]
        include_snapshot_if_resync: bool,
    },
    /// Acknowledge processed projection events.
    ProjectionAck {
        ack: crate::projection::replay::ProjectionAck,
    },
    /// Unsubscribe from a projection stream.
    ProjectionUnsubscribe {
        subscription_id: crate::projection::replay::ProjectionSubscriptionId,
    },
    /// Fetch a snapshot bundle for a stream.
    ProjectionSnapshotGet {
        scope: crate::projection::replay::ProjectionStreamKind,
        scope_id: String,
    },
    // ── Session Projections M3: Artifact Read Protocol ────────────────
    /// Read artifact content through an authorized handle.
    ProjectionArtifactRead {
        request: crate::projection::replay::ProjectionArtifactReadRequest,
        project_id: String,
        context_correlation_id: Option<String>,
    },
    /// List artifact handles for a project.
    ProjectionArtifactList {
        project_id: String,
    },
    // ── Tool Programs M8: Inspect Protocol ──────────────────────────
    /// List tool programs for a session, optionally filtered by state.
    ToolProgramList {
        session_id: String,
        #[serde(default)]
        state_filter: Option<String>,
    },
    /// Inspect a single tool program's detail view.
    ToolProgramInspect {
        program_id: String,
    },
    /// Fetch a page of call history for a tool program.
    ToolProgramCallPage {
        program_id: String,
        #[serde(default)]
        offset: u32,
    },
    /// Recovery-only request that drives Tool Program notification
    /// reconciliation for a session. Only accepted by processes running
    /// in recovery-fixture mode (`CODEGG_TEST_RECOVERY_FIXTURE=1`); the
    /// daemon ignores the request otherwise. Used by cross-process
    /// tests to exercise the production recovery loop without invoking
    /// a real provider turn.
    ToolProgramNotificationReinject {
        session_id: String,
    },
    /// Debug-only request that inspects durable notification and
    /// event state for a session. Only accepted by processes running in
    /// recovery-fixture mode. Used by integration tests to assert
    /// durable state directly rather than relying on report counters.
    ToolProgramRecoveryDebugInspect {
        session_id: String,
        notification_id: String,
    },
    // ── Checked Undo/Reapply ────────────────────────────────────────────
    EditCheckpointList {
        workspace_id: String,
        session_id: String,
        #[serde(default)]
        limit: Option<usize>,
    },
    EditCheckpointGet {
        checkpoint_id: String,
        workspace_id: String,
    },
    EditCheckpointUndo {
        checkpoint_id: String,
        workspace_id: String,
        session_id: String,
    },
    EditCheckpointUndoLatest {
        workspace_id: String,
        session_id: String,
    },
    EditCheckpointReapply {
        checkpoint_id: String,
        workspace_id: String,
        session_id: String,
    },
    EditCheckpointReapplyLatest {
        workspace_id: String,
        session_id: String,
    },
    /// Apply a reviewed LSP preview through the daemon-owned checked edit
    /// history and workspace synchronization boundary.
    LspPreviewApply {
        request: crate::lsp::LspPreviewApplyRequestDto,
    },
    /// Read one reviewable preview candidate the daemon minted.
    LspPreviewRead {
        request: crate::lsp::LspPreviewReadDto,
    },
    /// One bounded LSP read — hover, definition, references, document
    /// symbols, workspace symbols, or semantic tokens
    /// (`via_session` + `file.read`).
    ///
    /// Warm-only by contract (ADR-0012): a read against a server the
    /// daemon has not started returns `NotReady` and never launches one.
    LspReadGet {
        request: crate::lsp::LspReadRequestDto,
    },
    /// One bounded inert LSP completion read — typed candidates with
    /// explicit supported/unsupported edit metadata bound to the synchronized
    /// document snapshot (`via_session` + `file.read`).
    ///
    /// Warm-only by contract (ADR-0021): a read against a server the
    /// daemon has not started returns `NotReady` and never launches one. No
    /// edit is applied; the frontend owns user interaction and controller mutation.
    LspCompletionGet {
        request: crate::lsp::LspCompletionRequestDto,
    },
    /// Fetch the authoritative current diagnostics for a project
    /// (`direct_project` + `file.read`).
    LspDiagnosticsGet {
        request: crate::lsp::LspDiagnosticsGetRequestDto,
    },
    LspServerStatusGet {
        request: crate::lsp::LspServerStatusGetRequestDto,
    },
    LspControl {
        request: crate::lsp::LspControlRequestDto,
    },
    DebugRead {
        request: crate::debug::DebugRequestDto,
    },
    DebugControl {
        request: crate::debug::DebugRequestDto,
    },
    /// The four mutating plugin forms.
    ///
    /// `enable`, `disable`, `remove`, and `install` change a plugin's
    /// activation state or the plugin directory, so the daemon owns them
    /// and authorizes them with the narrow `plugin.manage` capability.
    PluginManage {
        request: crate::plugin_catalogue::PluginManageRequestDto,
    },
    LspWorkflowExecute {
        request: crate::lsp::LspWorkflowRequestDto,
    },
    /// Subscribe to a project's LSP diagnostics stream
    /// (`direct_project` + `file.read`).
    ///
    /// A dedicated request because the generic `ProjectionSubscribe` is gated
    /// at `Opaque + project.observe`, which cannot express the `file.read`
    /// ADR-0012 requires for content-bearing reads. Responds with
    /// `ProjectionSubscribed`, reusing the same subscription owner.
    LspDiagnosticsSubscribe {
        request: crate::lsp::LspDiagnosticsSubscribeRequestDto,
    },
    /// Bounded structural audit query (project-scoped, `audit.read`).
    /// Unknown action/principal filters degrade to empty pages, never to
    /// an error that leaks existence.
    AuditQuery {
        query: AuditQueryRequestDto,
    },
    /// Bounded structural audit export with an integrity digest.
    AuditExport {
        request: AuditExportRequestDto,
    },
    /// Capability negotiation for audit bounds.
    AuditCapabilities,
    // ── Bounded Attach/Resume ────
    /// Query daemon attach/resume capabilities and limits. Unknown
    /// capability strings degrade to `supported: false`, never to an
    /// error that blocks unrelated traffic.
    InteractiveProcessCapabilities,
    /// Create one scheduler-admitted interactive process. Ownership is
    /// derived from the trusted transport connection, never from the
    /// payload (which carries no identity field).
    InteractiveProcessCreate {
        request: crate::interactive_process::InteractiveProcessCreateRequest,
    },
    /// List known process metadata, optionally filtered by workspace.
    InteractiveProcessList {
        #[serde(default)]
        workspace_id: Option<String>,
        #[serde(default)]
        limit: Option<usize>,
    },
    /// Attach the calling connection to a live handle and read bounded
    /// output from an optional cursor.
    InteractiveProcessAttach {
        handle: String,
        #[serde(default)]
        from_seq: Option<u64>,
        #[serde(default)]
        max_bytes: Option<usize>,
    },
    /// Release one caller-owned attachment. The process is unaffected.
    InteractiveProcessDetach {
        attachment_id: String,
    },
    /// Write bounded input through a caller-owned attachment. The
    /// payload names no process handle; the daemon resolves it
    /// server-side so IDs cannot be replayed across owners.
    InteractiveProcessInput {
        attachment_id: String,
        data_b64: String,
    },
    /// Resize through a caller-owned attachment.
    InteractiveProcessResize {
        attachment_id: String,
        cols: u16,
        rows: u16,
    },
    /// Resume bounded output through a caller-owned attachment.
    InteractiveProcessResume {
        attachment_id: String,
        from_seq: u64,
        #[serde(default)]
        max_bytes: Option<usize>,
    },
    /// Terminate the attachment's process (bounded escalation).
    /// Requires attachment ownership plus terminate authority.
    InteractiveProcessTerminate {
        attachment_id: String,
    },
    /// Drop the attachment's handle, freeing scrollback. Live
    /// processes are terminated first (bounded escalation).
    /// Requires attachment ownership plus terminate authority.
    InteractiveProcessRemove {
        attachment_id: String,
    },
    /// Create a bounded, daemon-owned human `!`/`!!` command run.
    HumanShellRunCreate {
        request: crate::human_shell::HumanShellRunCreateRequestDto,
    },
    HumanShellRunCapabilities,
    /// Read a bounded slice of one human shell run's retained output.
    HumanShellRunRead {
        request: crate::human_shell::HumanShellRunReadDto,
    },
    /// Cancel a caller-owned human shell run.
    HumanShellRunCancel {
        request: crate::human_shell::HumanShellRunCancelDto,
    },
    /// List a session's recent human shell runs.
    HumanShellRunList {
        request: crate::human_shell::HumanShellRunListDto,
    },
    // ── Project-Scoped Presence Leases ──
    /// Capability negotiation for the presence surface. Unknown
    /// capability strings degrade to `supported: false`, never to an
    /// error that blocks unrelated traffic.
    PresenceCapabilities,
    /// Heartbeat/renew the caller's own presence contribution for one
    /// project. The principal and client identity come from the
    /// trusted transport connection; the payload carries only
    /// locators plus a semantic activity enum. Requires
    /// `project.observe` on the named project.
    PresenceHeartbeat {
        request: PresenceHeartbeatRequestDto,
    },
    /// Fetch a bounded privacy-filtered presence snapshot for one
    /// project. Requires `project.observe`; denials use the same
    /// `project_not_found` shape as a genuinely absent project so
    /// unauthorized callers cannot infer existence.
    PresenceSnapshotGet {
        project_id: String,
    },
    // ── Project Channel/Message Protocol ──
    //
    // Every chat operation below is project-scoped and requires
    // `project.chat` on the owning project. Channel-scoped requests
    // carry only the channel locator; the daemon resolves the owning
    // project server-side through the durable channel row (unknown
    // channels fail closed). Principals come from transport authority,
    // never from the payload.
    /// Query daemon chat capabilities and bounds.
    ChatCapabilities,
    /// Ensure the default project channel exists (idempotent). Returns
    /// the oldest channel when one already exists.
    ChatChannelEnsure {
        project_id: String,
        #[serde(default)]
        name: Option<String>,
    },
    /// Bounded channel listing for one project, oldest first.
    ChatChannelList {
        project_id: String,
        #[serde(default)]
        limit: Option<usize>,
    },
    /// Bounded message history for one channel, ascending by `seq`.
    ChatHistory {
        channel_id: String,
        #[serde(default)]
        from_seq: Option<u64>,
        #[serde(default)]
        limit: Option<u32>,
    },
    /// Bounded message history for one channel walking *backwards*.
    ///
    /// [`ChatHistory`](Self::ChatHistory) only pages forward
    /// (`seq >= from_seq`), so a client holding the newest messages could
    /// not reach anything before them. This returns the newest `limit`
    /// messages strictly older than `before_seq`. `before_seq = None`
    /// anchors at the newest retained message, which is what a client
    /// opening the window wants.
    ///
    /// Requires a daemon advertising
    /// [`ChatCapabilitiesDto::backward_paging`]; older daemons cannot
    /// serve it and the client must not send it blindly.
    ChatHistoryOlder {
        channel_id: String,
        #[serde(default)]
        before_seq: Option<u64>,
        #[serde(default)]
        limit: Option<u32>,
    },
    /// Send one message. `idempotency_key` scopes retry convergence to
    /// `(channel_id, key)`: a duplicate key returns the original message
    /// without assigning a second sequence number.
    ChatSend {
        channel_id: String,
        body: String,
        #[serde(default)]
        reply_to: Option<String>,
        #[serde(default)]
        thread_root: Option<String>,
        #[serde(default)]
        mentions: Vec<String>,
        #[serde(default)]
        references: Vec<ChatReferenceDto>,
        #[serde(default)]
        idempotency_key: Option<String>,
    },
    /// Edit one message body. Only the original author may edit and the
    /// expected revision must match the stored revision.
    ChatEdit {
        channel_id: String,
        message_id: String,
        expected_revision: u64,
        new_body: String,
    },
    /// Redact one message body to `[REDACTED]`. Only the original author
    /// may redact; prior revisions survive as append-only history.
    ChatRedact {
        channel_id: String,
        message_id: String,
        #[serde(default)]
        expected_revision: Option<u64>,
        #[serde(default)]
        reason: Option<String>,
    },
    /// Advance the caller's read marker. Markers only move forward.
    ChatReadSet {
        channel_id: String,
        last_read_seq: u64,
    },
    /// Fetch the caller's read marker for one channel.
    ChatReadGet {
        channel_id: String,
    },
    /// Set or clear the caller's ephemeral composing lease in one channel.
    ChatComposingSet {
        channel_id: String,
        composing: bool,
    },
    /// Bounded composing snapshot for one channel (content-free).
    ChatComposingList {
        channel_id: String,
    },
    /// Bounded incremental sync from a cursor. Expired cursors receive a
    /// bounded resync page with `resync_required` set.
    ChatSync {
        channel_id: String,
        from_seq: u64,
        #[serde(default)]
        limit: Option<u32>,
    },
    // ── Separately Authorized Structured Chat Actions ──
    //
    // Every action operation below is project-scoped and requires
    // `project.chat` on the owning project.
    // The daemon additionally checks the ordinary semantic capability
    // for the action kind before creating anything: `agent.delegate` for
    // agent_task/review_request, `job.submit` for job_submit, `session.read`
    // for job_reference. Channel-scoped requests carry only the channel
    // locator; the owning project resolves server-side. Principals come
    // from transport authority. Free text is never parsed: only this
    // explicit typed operation can create work.
    /// Submit one structured chat action linked to a message.
    /// `idempotency_key` scopes retry convergence to
    /// `(channel_id, key)`: a duplicate key returns the original action
    /// without creating a second job.
    ChatActionSubmit {
        channel_id: String,
        message_id: String,
        action: ChatActionSubmitDto,
        idempotency_key: String,
    },
    /// Fetch one structured chat action in channel scope.
    ChatActionGet {
        channel_id: String,
        action_id: String,
    },
    /// Bounded action listing for one channel, optionally filtered to
    /// one message. Oldest first.
    ChatActionList {
        channel_id: String,
        #[serde(default)]
        message_id: Option<String>,
        #[serde(default)]
        limit: Option<u32>,
    },
    // ── Chat Access Policy Admin ──
    //
    // Owner-only (`member.manage`) inspection/mutation of the revisioned
    // chat access overlay from ADR-0006. Project operations carry a direct
    // `project_id`; channel operations carry only the channel locator and
    // the daemon resolves the owning project server-side (unknown
    // channels fail closed). `decision: None` clears an override;
    // `expected_revision: Some` enforces optimistic concurrency (stale
    // writes fail with `chat_policy_conflict` and change nothing).
    // Principals come from transport authority, never from the payload
    // except the explicit `principal_id` target of an override row.
    /// Inspect project policy plus one channel policy (when given).
    ChatPolicyGet {
        project_id: String,
        #[serde(default)]
        channel_id: Option<String>,
    },
    /// Bounded listing of every channel policy in one project.
    ChatPolicyList {
        project_id: String,
    },
    /// Set or clear one project principal override. `decision: None`
    /// clears the override row.
    ChatProjectPolicySet {
        project_id: String,
        principal_id: String,
        #[serde(default)]
        decision: Option<ChatPolicyDecisionDto>,
        #[serde(default)]
        expected_revision: Option<u64>,
    },
    /// Set channel mode and/or one channel principal override.
    /// `mode: None` leaves the mode unchanged; `principal_id: None`
    /// leaves overrides unchanged; `decision: None` with a
    /// `principal_id` clears that override row.
    ChatChannelPolicySet {
        channel_id: String,
        #[serde(default)]
        mode: Option<ChatChannelModeDto>,
        #[serde(default)]
        principal_id: Option<String>,
        #[serde(default)]
        decision: Option<ChatPolicyDecisionDto>,
        #[serde(default)]
        expected_revision: Option<u64>,
    },
    // ── Membership/Device-Token Admin ──
    //
    // Membership operations carry a direct `project_id` and require
    // `member.manage` on that project (Owner-only in the current role
    // model). Principal/token operations carry no project locator and are
    // classified `Opaque + project.configure`: ordinary team principals
    // fail closed and only LocalOwner broad policy passes. Token list
    // returns metadata only; create returns the plaintext exactly once.
    // Retrying `TeamTokenCreate` without an explicit idempotency contract
    // mints a new credential per call: after an ambiguous transport
    // failure callers must reconcile through `TeamTokenList` and require
    // explicit user confirmation before re-issuing.
    /// Query team administration capabilities and bounds.
    TeamCapabilities,
    /// Bounded membership listing for one project.
    TeamMembershipList {
        project_id: String,
        #[serde(default)]
        limit: Option<usize>,
    },
    /// Add an existing principal to a project. Fails with
    /// `team_membership_conflict` when the pair already exists (including
    /// revoked rows); re-grants go through `TeamMembershipUpdate` with
    /// the current revision.
    TeamMembershipAdd {
        project_id: String,
        principal_id: String,
        role: String,
    },
    /// Change a membership's role and/or state under CAS revision
    /// protection. Stale writers receive `team_revision_conflict` and
    /// change nothing. `state` accepts `active` or `suspended`
    /// (revocation has its own explicit operation).
    TeamMembershipUpdate {
        project_id: String,
        principal_id: String,
        expected_revision: u64,
        #[serde(default)]
        role: Option<String>,
        #[serde(default)]
        state: Option<String>,
    },
    /// Revoke a membership without deleting its row (monotonic).
    TeamMembershipRevoke {
        project_id: String,
        principal_id: String,
        expected_revision: u64,
    },
    /// Bounded principal listing (LocalOwner-only).
    TeamPrincipalList {
        #[serde(default)]
        limit: Option<usize>,
    },
    /// Create one human/service principal (LocalOwner-only). `kind`
    /// accepts `human` (default) or `service_account`; node and
    /// local-owner kinds are rejected.
    TeamPrincipalCreate {
        #[serde(default)]
        kind: Option<String>,
        display_name: String,
    },
    /// Set a principal's lifecycle status under CAS revision protection
    /// (LocalOwner-only). `status` accepts `active` or `disabled`.
    TeamPrincipalStatusSet {
        principal_id: String,
        status: String,
        expected_revision: u64,
    },
    /// Bounded token metadata listing for one principal (LocalOwner-only,
    /// never secrets).
    TeamTokenList {
        principal_id: String,
    },
    /// Mint one device token for an active principal (LocalOwner-only).
    /// The `cggt_...` plaintext is returned exactly once in
    /// `TeamTokenCreated`; it is denied on the remote WebSocket transport
    /// (`secret_operation_remote_denied`) so issuance stays on the
    /// secret-safe local surface.
    TeamTokenCreate {
        principal_id: String,
        label: String,
        #[serde(default)]
        expires_at_ms: Option<i64>,
        #[serde(default)]
        idempotency_key: Option<String>,
    },
    /// Revoke one device token by id (LocalOwner-only, monotonic and
    /// idempotent; revocation rejects only new authentications).
    TeamTokenRevoke {
        token_id: String,
    },
    // ── Shared-Session Controller Lease ──
    //
    // Turn-scoped controller lease from ADR-0007. `SessionControlGet`
    // inspects the current lease plus bounded inert requests.
    // `SessionControlRequest` records an inert request (never mutates
    // the lease). `SessionControlTransfer` moves control from the
    // current controller to an eligible recipient under CAS revision.
    // `SessionControlRelease` lets the controller release an active
    // lease (terminal completion auto-releases). `SessionControlTakeover`
    // is an explicit Maintainer/Owner recovery with a bounded reason.
    // Principals come from transport authority, never from the payload.
    /// Inspect the current controller lease and bounded requests.
    SessionControlGet {
        session_id: String,
    },
    /// Record an inert control request/suggestion (no lease mutation).
    SessionControlRequest {
        session_id: String,
        #[serde(default)]
        message: Option<String>,
    },
    /// Transfer control to an eligible recipient (controller-only, CAS).
    SessionControlTransfer {
        session_id: String,
        recipient_principal: String,
        expected_revision: u64,
        #[serde(default)]
        reason: Option<String>,
    },
    /// Release an active lease (controller-only; terminal auto-releases).
    SessionControlRelease {
        session_id: String,
        expected_revision: u64,
    },
    /// Forced recovery takeover (Maintainer/Owner, bounded reason, audited).
    SessionControlTakeover {
        session_id: String,
        expected_revision: u64,
        reason: String,
    },
    // ── Approval / Sandbox / Effective Policy ──
    //
    // Principal-scoped, daemon-owned. Payloads carry no identity field;
    // the daemon derives the principal from transport authority. Setting
    // Yolo/Automatic requires normal authenticated authority; the mode
    // change cannot exceed project/admin policy and never overrides an
    // explicit deny. Older clients ignore these variants.
    McpServersGet,
    SnippetList,
    SnippetUpsert {
        request: SnippetUpsertDto,
    },
    SnippetDelete {
        request: SnippetDeleteDto,
    },
    SnippetImport {
        request: SnippetImportDto,
    },
    SnippetExport {
        request: SnippetExportDto,
    },
    /// Read the caller's durable approval/sandbox preference.
    ApprovalPreferenceGet,
    /// Persist the caller's approval mode. CAS via `expected_revision`:
    /// stale writes fail with `preference_conflict` for reload.
    ApprovalModeSet {
        approval_mode: String,
        #[serde(default)]
        expected_revision: Option<u64>,
    },
    /// Persist the caller's sandbox profile. CAS via `expected_revision`.
    SandboxProfileSet {
        sandbox_profile: String,
        #[serde(default)]
        expected_revision: Option<u64>,
    },
    /// Persist the caller's explicit child network intent. CAS via
    /// `expected_revision`; older clients never need to send this request.
    NetworkIntentSet {
        network_intent: String,
        #[serde(default)]
        expected_revision: Option<u64>,
    },
    /// Atomically persist the caller's approval mode and/or sandbox
    /// profile in a single revision bump. Each dimension is optional
    /// (`None` leaves it unchanged; at least one must be `Some`).
    /// Validation runs before any write: an unknown mode/profile name
    /// rejects the whole update and the previous effective policy stands.
    /// CAS via `expected_revision`: stale writes fail with
    /// `preference_conflict` for reload.
    RuntimePolicySet {
        #[serde(default)]
        approval_mode: Option<String>,
        #[serde(default)]
        sandbox_profile: Option<String>,
        #[serde(default)]
        expected_revision: Option<u64>,
    },
    /// Persist the caller's Task-composer
    /// last-used connection/model identity in its own daemon-owned scope.
    /// Each dimension is optional (`None` clears that dimension to "no
    /// Task preference"); the ordinary session preference
    /// (`last_provider_connection_id`/`last_model_id`) is never touched
    /// by this operation (and vice versa). CAS via `expected_revision`:
    /// stale writes fail with `preference_conflict` for reload.
    TaskModelPreferenceSet {
        #[serde(default)]
        connection_id: Option<String>,
        #[serde(default)]
        model_id: Option<String>,
        #[serde(default)]
        expected_revision: Option<u64>,
    },
    /// Read the caller's durable,
    /// principal-scoped extended-thinking selection.
    ///
    /// The principal is derived from transport authority, never from the
    /// request body.
    ReasoningPreferenceGet,
    /// Persist the caller's durable,
    /// principal-scoped extended-thinking selection.
    ///
    /// `selection: None` clears the selection, which puts the turn back
    /// on the agent / model-profile default. The selection is **open**: an
    /// `Effort` selection carries a provider-scoped label verbatim, and
    /// the daemon validates its shape and length before writing it. CAS
    /// via `expected_revision`: stale writes fail with
    /// `preference_conflict` for reload.
    ReasoningPreferenceSet {
        #[serde(default)]
        selection: Option<ReasoningOverride>,
        #[serde(default)]
        expected_revision: Option<u64>,
    },
    /// Read the daemon's reasoning
    /// capability advertisement.
    ///
    /// A client consults this before sending a non-enumerated label; a
    /// daemon that has not advertised the open vocabulary refuses such a
    /// label with a typed error.
    ReasoningCapabilities,
    /// Read the caller's global favorite models. The principal is derived
    /// from transport authority, never from the request body.
    ModelFavoritesGet,
    /// Replace the caller's global favorite models. CAS via
    /// `expected_revision`: stale writes fail with `preference_conflict`.
    ModelFavoritesSet {
        favorites: Vec<ModelFavoriteDto>,
        #[serde(default)]
        expected_revision: Option<u64>,
    },
    /// Read the effective execution-policy snapshot (persisted preference
    /// resolved against built-in defaults). Immutable once captured for a
    /// turn; concurrent mode changes apply on the next boundary.
    ExecutionPolicyGet {
        #[serde(default)]
        session_id: Option<String>,
    },
    // ── Domain, Storage, and Protocol ────────────────────────────────
    //
    // Durable project-level task intent. Waiting work orders are not
    // sessions, jobs, schedules, agent tasks, or work plans: they
    // describe when a normal session may be born. The store persists,
    // validates, and projects waiting work; no work order executes yet
    // (release evaluation and materialization are a later step).
    //
    // Every operation is project-scoped from its first version.
    // `project_id` requests carry the scope directly; ID-only requests
    // carry an opaque locator whose owning project the daemon resolves
    // server-side before capability evaluation.
    /// Query daemon work-order capabilities and bounds.
    WorkOrderCapabilities,
    /// Create one durable waiting work order (idempotent under
    /// `(project_id, idempotency_key)`).
    WorkOrderCreate {
        request: crate::work_order::WorkOrderCreateRequest,
    },
    /// Atomically create a bounded ordered batch of work orders.
    /// Either every item (and the lane ordering) commits or none does.
    WorkOrderBatchCreate {
        request: crate::work_order::WorkOrderBatchCreateRequest,
    },
    /// Bounded work-order listing for one project.
    WorkOrderList {
        project_id: String,
        #[serde(default)]
        state_filter: Option<String>,
        #[serde(default)]
        cursor: Option<String>,
        #[serde(default)]
        limit: Option<u32>,
    },
    /// Fetch one work order by opaque id (owning project resolved
    /// server-side; denials are indistinguishable from absent rows).
    WorkOrderGet {
        work_order_id: String,
    },
    /// Update one waiting work order with CAS revision protection.
    WorkOrderUpdate {
        request: crate::work_order::WorkOrderUpdateRequest,
    },
    /// Mark one work order cancelled (future eligibility inert).
    WorkOrderCancel {
        work_order_id: String,
    },
    /// Pause one active work order.
    WorkOrderPause {
        work_order_id: String,
    },
    /// Resume one paused work order to active.
    WorkOrderResume {
        work_order_id: String,
    },
    /// Create one revisioned sequence lane for a project.
    WorkOrderLaneCreate {
        request: crate::work_order::WorkOrderLaneCreateRequest,
    },
    /// Fetch one lane with its deterministic member order.
    WorkOrderLaneGet {
        lane_id: String,
    },
    /// Bounded lane listing for one project.
    WorkOrderLaneList {
        project_id: String,
        #[serde(default)]
        limit: Option<usize>,
    },
    /// Replace one lane's member order under CAS revision protection.
    WorkOrderLaneReorder {
        request: crate::work_order::WorkOrderLaneReorderRequest,
    },
    /// Attach one existing waiting work order to a lane under CAS
    /// revision protection.
    WorkOrderLaneAttach {
        request: crate::work_order::WorkOrderLaneAttachRequest,
    },
    /// Fetch one occurrence record by opaque id.
    WorkOrderOccurrenceGet {
        occurrence_id: String,
    },
    /// Bounded occurrence listing for one work order.
    WorkOrderOccurrenceList {
        work_order_id: String,
        #[serde(default)]
        limit: Option<u32>,
    },
    /// Bounded per-project summary counts for dashboard projections.
    WorkOrderSummary {
        project_id: String,
    },
    // ── External task triggers ───────────────────────────────────────
    //
    // Narrow capability management over the ordinary authenticated
    // project protocol. Creation requires modify/schedule authority;
    // list/get require read authority; revocation is monotonic. The
    // secret is returned exactly once inside `WorkOrderTrigger.secret`;
    // list/get never carry it. Firing is NOT a Core operation: the
    // bearer fires through the narrow HTTP POST route only, so trigger
    // capabilities can never authorize general Core APIs.
    /// Create one task trigger bound to a work order's external gate.
    WorkOrderTriggerCreate {
        request: crate::work_order::TaskTriggerCreateRequest,
    },
    /// Bounded trigger metadata listing for one project (never secrets).
    WorkOrderTriggerList {
        request: crate::work_order::TaskTriggerListRequest,
    },
    /// Fetch one trigger's metadata by opaque locator (never secrets).
    WorkOrderTriggerGet {
        trigger_id: String,
    },
    /// Revoke one trigger (monotonic; rotation is revoke + create).
    WorkOrderTriggerRevoke {
        trigger_id: String,
    },
    /// Measure the daemon-owned scratch tree.
    ///
    /// The request names nothing: the daemon reports the trees it owns.
    ScratchUsage {
        request: crate::scratch::ScratchUsageRequestDto,
    },
    /// Dispose of one scratch tree.
    ///
    /// The request names a tree by its opaque digest, never by a path. A dry
    /// run is the default: the operator sees the verdict before anything is
    /// removed.
    ScratchReclaim {
        request: crate::scratch::ScratchReclaimRequestDto,
    },
    /// Start one daemon-owned security review run.
    SecurityReviewStart {
        request: crate::security_review::SecurityReviewStartDto,
    },
    /// Read one security review run's daemon-owned state.
    SecurityReviewRead {
        request: crate::security_review::SecurityReviewReadDto,
    },
}

/// An extended-thinking selection for one turn.
///
/// Effort and budget are mutually exclusive on the wire: a budget selects
/// Anthropic-style fixed-budget thinking, an effort selects OpenAI-style
/// reasoning effort.
///
/// `Off` explicitly disables thinking for this turn. It is distinct from the
/// *absent* override, which means "inherit the daemon's resolved selection".
/// The effort label is **open and provider-scoped** (ADR-0049): it is not a
/// level on a fixed enum, so an arbitrary vendor label is carried verbatim,
/// and [`KNOWN_REASONING_EFFORT_LABELS`] is a convenience set for the
/// fallback ordering only.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum ReasoningOverride {
    /// An open, provider-scoped reasoning-effort label.
    ///
    /// The label is carried **verbatim**: it is never normalized,
    /// lower-cased, translated into another label, or mapped onto a
    /// fixed level set. A vendor label such as `xhigh`, `max`, `none` or
    /// `default` is a legitimate value here, exactly as the four known
    /// convenience labels are.
    Effort { level: String },
    /// A fixed token budget for extended thinking.
    Budget { tokens: usize },
    /// Explicitly disable thinking for this turn.
    ///
    /// Distinct from an absent override, which inherits the configured
    /// default.
    Off,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EditorInlineOutcome {
    Generated {
        model: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<String>,
        text: String,
    },
    Refused {
        code: String,
    },
}

pub mod editor_inline_refusal {
    pub const UNSUPPORTED: &str = "unsupported";
    pub const UNKNOWN_MODEL: &str = "unknown_model";
    pub const MODEL_UNAVAILABLE: &str = "model_unavailable";
    pub const REASONING_NOT_ADMITTED: &str = "reasoning_not_admitted";
    pub const INSTRUCTION_TOO_LARGE: &str = "instruction_too_large";
    pub const CONTEXT_TOO_LARGE: &str = "context_too_large";
    pub const PROVIDER_ERROR: &str = "provider_error";
    pub const EMPTY_GENERATION: &str = "empty_generation";
    pub const TIMEOUT: &str = "timeout";
    pub const DOCUMENT_MISMATCH: &str = "document_mismatch";
    pub const DOCUMENT_UNAVAILABLE: &str = "document_unavailable";
}

pub const MAX_EDITOR_INLINE_INSTRUCTION_BYTES: usize = 4_096;

pub const MAX_EDITOR_INLINE_CONTEXT_BYTES: u32 = 16_384;

/// The known reasoning-effort labels, in their historical escalation order.
///
/// This is a **recognized-vocabulary convenience set**, not a model's
/// option set and not a source for the model picker's effort offers. It is
/// the order [`ReasoningMode::cycle`] advances in and the only labels this
/// crate recognizes by name; it authorizes no surface to offer one without a
/// capability record. A label outside this set is legitimate: it is
/// preserved verbatim end to end and is never translated into one of these.
pub const KNOWN_REASONING_EFFORT_LABELS: [&str; 4] = ["minimal", "low", "medium", "high"];

/// Whether `label` is one of the known convenience labels.
///
/// Exact, case-sensitive match: a label is either one of the known
/// spellings or it is an open vendor label. Nothing is folded, and
/// nothing is rejected for being unknown.
pub fn is_known_reasoning_effort_label(label: &str) -> bool {
    KNOWN_REASONING_EFFORT_LABELS.contains(&label)
}

/// The next known label in the fallback ladder.
///
/// Returns `None` when `label` is already the top of the ladder, or
/// when it is not one of the known labels at all — an open vendor label
/// has no defined successor, because this crate does not know the
/// vendor's ordering.
pub fn next_known_reasoning_effort_label(label: &str) -> Option<&'static str> {
    let index = KNOWN_REASONING_EFFORT_LABELS
        .iter()
        .position(|known| *known == label)?;
    KNOWN_REASONING_EFFORT_LABELS.get(index + 1).copied()
}

/// Selector for the extended-thinking mode a turn requests.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ReasoningMode {
    /// Use whatever the agent / model profile configures.
    #[default]
    Inherit,
    /// An open, provider-scoped reasoning-effort label.
    Effort(String),
    /// Fixed extended-thinking token budget.
    Budget(usize),
    /// Explicitly off for this turn.
    Off,
}

impl From<Option<ReasoningOverride>> for ReasoningMode {
    fn from(value: Option<ReasoningOverride>) -> Self {
        match value {
            None => ReasoningMode::Inherit,
            Some(ReasoningOverride::Effort { level }) => ReasoningMode::Effort(level),
            Some(ReasoningOverride::Budget { tokens }) => ReasoningMode::Budget(tokens),
            Some(ReasoningOverride::Off) => ReasoningMode::Off,
        }
    }
}

impl ReasoningMode {
    /// Advance the cycle: inherit → effort ladder → off → inherit.
    ///
    /// The effort ladder is the **fallback** ladder — the known
    /// convenience labels in [`KNOWN_REASONING_EFFORT_LABELS`] — because
    /// this crate holds no per-model capability record. It saturates at
    /// `high`; the cycle then continues to `Off` so a user can always
    /// return to the configured default.
    ///
    /// A label that is **not** one of the known convenience labels has no
    /// successor in this ladder: the vendor's ordering is unknown here,
    /// so the cycle leaves the ladder at `Off` rather than inventing a
    /// neighbouring level for it.
    pub fn cycle(self) -> ReasoningMode {
        match self {
            ReasoningMode::Inherit => {
                ReasoningMode::Effort(KNOWN_REASONING_EFFORT_LABELS[2].to_string())
            }
            ReasoningMode::Effort(level) => match next_known_reasoning_effort_label(&level) {
                Some(next) => ReasoningMode::Effort(next.to_string()),
                None => ReasoningMode::Off,
            },
            ReasoningMode::Budget(_) => ReasoningMode::Off,
            ReasoningMode::Off => ReasoningMode::Inherit,
        }
    }

    /// Whether this mode asks the provider for extended thinking at all.
    ///
    /// Only the modes that pin a concrete value need it; `Inherit` defers to
    /// config and `Off` deliberately asks for none.
    pub fn requests_reasoning(&self) -> bool {
        matches!(self, ReasoningMode::Effort(_) | ReasoningMode::Budget(_))
    }

    /// Short label for the status bar.
    ///
    /// An open vendor label is shown verbatim — it is not folded onto one
    /// of the known convenience labels.
    pub fn label(&self) -> &str {
        match self {
            ReasoningMode::Inherit => "default",
            ReasoningMode::Effort(level) => level.as_str(),
            ReasoningMode::Budget(tokens) => {
                // A static label cannot interpolate; callers use `detail()`.
                let _ = tokens;
                "budget"
            }
            ReasoningMode::Off => "off",
        }
    }

    /// Human-readable label, including the concrete budget amount.
    pub fn detail(&self) -> String {
        match self {
            ReasoningMode::Budget(tokens) => format!("budget {tokens}"),
            other => other.label().to_string(),
        }
    }
}

impl CoreRequest {
    /// Whether this request carries secret material and therefore must be
    /// denied on the remote WebSocket transport.
    ///
    /// The guard is defined by secret-bearing semantics, not by provider
    /// names: any future secret-bearing create/rotate variant must be added
    /// to the `true` arm, and the `secret_bearing_variants_are_denied`
    /// test pins the current set. The remote transport denies with
    /// `secret_operation_remote_denied`.
    pub fn is_secret_bearing(&self) -> bool {
        matches!(
            self,
            Self::EggpoolConnectionCreate { .. }
                | Self::ProviderConnectionCreate { .. }
                | Self::ConnectionRotateSecretStage { .. }
                | Self::ConnectionRotateBegin { .. }
                // The create *response* carries the one-time
                // `cggt_...` plaintext, so issuance stays on the
                // secret-safe local surface (no remote secret delivery).
                | Self::TeamTokenCreate { .. }
                // The optional host password is write-only; it never
                // leaves the local socket.
                | Self::RemoteHostAdd { .. }
        )
    }

    /// Whether this request is served only on the local authenticated socket.
    ///
    /// The remote HTTP/WS surface is reachable by a remote client that has
    /// authenticated to the server but is not the machine's local owner. The
    /// daemon-owned scratch tree is local-owner state, so its operations
    /// never leave the local socket. The remote transport denies with
    /// `local_operation_remote_denied`.
    pub fn is_local_only(&self) -> bool {
        matches!(
            self,
            // The scratch census measures the local owner's disposable
            // cache. The operator disposition removes one of those
            // trees, and it is just as local.
            Self::ScratchUsage { .. } | Self::ScratchReclaim { .. }
            // The import rewrites the owner's global configuration file.
            | Self::ProviderConnectionImport { .. }
            // Remote host SSH/trust/credential operations belong to the
            // machine's local owner only.
            | Self::RemoteHostList
            | Self::RemoteHostAdd { .. }
            | Self::RemoteHostDelete { .. }
            | Self::RemoteHostConnect { .. }
            | Self::WorkspaceRegisterRemote { .. }
        )
    }
}

/// Stable, secret-safe classification of a failed turn.
///
/// Never carries provider text, URLs, credentials, or response bodies.
/// A consumer may branch on the category without ever seeing the failure
/// message, which is the only reason the category exists: the message on
/// [`CoreEvent::TurnFailed`] embeds upstream provider text and can carry
/// secrets, so it must never be projected to an untrusted surface.
///
/// Every variant has exactly one native producer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnFailureCategory {
    /// The provider could not be reached or the response stream broke.
    ProviderTransport,
    /// The provider rejected the credentials.
    ProviderAuth,
    /// The provider refused the request on quota/rate grounds.
    ProviderRateLimit,
    /// The provider request timed out.
    ProviderTimeout,
    /// The provider answered with an API-level failure.
    ProviderApi,
    ProviderRequestBudget,
    /// The turn was cancelled before it completed.
    Cancelled,
    /// The daemon restarted while the turn was active.
    DaemonRestarted,
    /// The agent loop itself failed (invalid identity, invalid request).
    AgentInternal,
    /// The native layer could not classify the failure any more precisely.
    NativeFailureUnspecified,
}

impl TurnFailureCategory {
    /// The stable wire spelling of this category.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ProviderTransport => "provider_transport",
            Self::ProviderAuth => "provider_auth",
            Self::ProviderRateLimit => "provider_rate_limit",
            Self::ProviderTimeout => "provider_timeout",
            Self::ProviderApi => "provider_api",
            Self::ProviderRequestBudget => "provider_request_budget",
            Self::Cancelled => "cancelled",
            Self::DaemonRestarted => "daemon_restarted",
            Self::AgentInternal => "agent_internal",
            Self::NativeFailureUnspecified => "native_failure_unspecified",
        }
    }
}

/// Why provider usage is present or absent on a terminal event.
///
/// The distinction matters because "zero tokens" and "no token information"
/// are different facts: a provider that reports `0` tokens is
/// [`UsageAvailability::NotProvided`], while a turn that died before any
/// provider response is [`UsageAvailability::NotObserved`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageAvailability {
    /// The provider reported usage for this turn.
    Reported,
    /// The turn ended before any provider response reported usage.
    NotObserved,
    /// A provider response arrived but the route does not report usage.
    NotProvided,
    /// Usage was known natively but is not observable at this point.
    LostAtProjection,
    /// Availability could not be established.
    Unspecified,
}

impl UsageAvailability {
    /// The stable wire spelling of this availability reason.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Reported => "reported",
            Self::NotObserved => "not_observed",
            Self::NotProvided => "not_provided",
            Self::LostAtProjection => "lost_at_projection",
            Self::Unspecified => "unspecified",
        }
    }
}

/// Provider-reported usage for a terminal turn, with explicit provenance.
///
/// The token counts are optional so "the provider reported zero" and "the
/// provider reported nothing" stay distinguishable: the counts are absent
/// when the route does not report them, and [`UsageAvailability::availability`]
/// says which of the two happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnUsage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_tokens: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_allowance_micros: Option<u64>,
    pub availability: UsageAvailability,
}

/// Closed class of a content-free cross-session attention notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttentionClass {
    AgentQuestion,
    AgentStopped,
    AgentFailed,
    SubagentStopped,
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CoreEvent {
    /// The daemon's live prompt-queue projection for one
    /// session, pushed because the daemon itself changed it.
    ///
    /// Distinct from the same-named [`CoreResponse`] variant on purpose. The
    /// response answers a client's `UserPromptQueueList`; this one has no
    /// request behind it. Delivery is daemon-initiated and has no reply
    /// channel, so a client learns its queued prompt started running only if the
    /// daemon pushes — otherwise the entry sits displayed as `pending` while its
    /// turn runs.
    UserPromptQueue {
        session_id: String,
        #[serde(default)]
        entries: Vec<UserPromptQueueEntryDto>,
    },
    AssetRefreshCompleted {
        report: AssetRefreshReportDto,
    },
    ConnectionRotated {
        connection_id: String,
        new_revision: u64,
        catalog_revision: Option<String>,
        actor_seam: String,
    },
    ConnectionStateChanged {
        connection_id: String,
        old_state: String,
        new_state: String,
        actor_seam: String,
        at: i64,
    },
    SnapshotSession {
        session_id: String,
    },
    SnapshotWorkspace {
        project_dir: String,
    },
    ProjectRegistered {
        project_id: String,
        project: ProjectSummaryDto,
    },
    ProjectArchived {
        project_id: String,
        project: ProjectSummaryDto,
    },
    ProjectRestored {
        project_id: String,
        project: ProjectSummaryDto,
    },
    ProjectDeleted {
        project_id: String,
        deleted_session_count: usize,
    },
    ProjectUpdated {
        project: ProjectSummaryDto,
        workspace: ProjectWorkspaceSummaryDto,
        previous_display_name: String,
        previous_root: String,
    },
    ProjectHealthChanged {
        project_id: String,
        workspace_id: String,
        health: ProjectHealthDto,
    },
    /// Live connection status of one remote SSH host. Carries only the
    /// stable status token and typed failure code, never raw stderr or
    /// credentials; it is not persisted.
    RemoteHostStatusChanged {
        host_id: String,
        status: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status_detail: Option<String>,
        /// Unauthenticated SHA256 host-key fingerprints for an
        /// `unknown_host_key` failure; empty otherwise.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        unauthenticated_fingerprints: Vec<String>,
    },
    /// One remote host was removed (tombstoned). Bound workspaces and
    /// sessions are preserved.
    RemoteHostRemoved {
        host_id: String,
    },
    SnapshotModels {
        #[serde(skip_serializing_if = "Option::is_none")]
        current_model: Option<String>,
        models: Vec<String>,
    },
    TurnStarted {
        session_id: String,
        turn_id: String,
    },
    TurnTextDelta {
        session_id: String,
        turn_id: String,
        delta: String,
    },
    TurnReasoningDelta {
        session_id: String,
        turn_id: String,
        delta: String,
    },
    ToolStarted {
        session_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        turn_id: Option<String>,
        tool_name: String,
        tool_id: String,
        arguments: String,
    },
    ToolCompleted {
        session_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        turn_id: Option<String>,
        tool_id: String,
        output: String,
        success: bool,
    },
    /// The session's todo list changed.
    ///
    /// Carries the complete current list plus the monotonic `revision`, never
    /// a delta, so a subscriber that missed an earlier envelope still renders
    /// a consistent snapshot. Exists because `AppEvent::TodoUpdated` is
    /// published on the in-process bus, which does not cross the daemon
    /// process boundary -- without this variant a connected TUI only ever saw
    /// the todo list it happened to poll at startup.
    TodoListUpdated {
        session_id: String,
        revision: u64,
        items: Vec<serde_json::Value>,
    },
    PermissionPending {
        id: String,
        session_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        turn_id: Option<String>,
        tool: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        path: Option<String>,
    },
    QuestionPending {
        id: String,
        session_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        turn_id: Option<String>,
        questions: serde_json::Value,
    },
    TurnCompleted {
        session_id: String,
        turn_id: String,
        stop_reason: String,
        /// Provider-reported usage for the turn just finished.
        ///
        /// The TUI footer is the consumer that only ever sees this event:
        /// `AppEvent::AgentFinished` is deliberately not mapped across the
        /// process boundary, so without usage here the footer can never
        /// leave zero in daemon mode. Optional because a turn can end
        /// before usage is known (provider omitted it, or cancellation).
        #[serde(skip_serializing_if = "Option::is_none")]
        input_tokens: Option<usize>,
        #[serde(skip_serializing_if = "Option::is_none")]
        output_tokens: Option<usize>,
        #[serde(skip_serializing_if = "Option::is_none")]
        cached_tokens: Option<usize>,
        #[serde(skip_serializing_if = "Option::is_none")]
        reasoning_tokens: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider_allowance_micros: Option<u64>,
        /// The context window the agent actually resolved for this turn.
        ///
        /// This is `ExecutionPolicy::context_window` — the same number that
        /// decides when compaction fires — not a frontend guess. The footer
        /// renders a percentage against it, so it must travel the process
        /// boundary with the usage counts or the meter measures against a
        /// fabricated limit. `None` means "not yet resolved": a consumer must
        /// not substitute a default window.
        #[serde(skip_serializing_if = "Option::is_none")]
        context_limit: Option<usize>,
    },
    TurnFailed {
        session_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        turn_id: Option<String>,
        message: String,
        /// Stable, secret-safe classification of the failure.
        ///
        /// Never carries provider text, URLs, credentials, or response
        /// bodies. Optional because a persisted `core_event_log` row written
        /// before this field existed must still deserialize, and because a
        /// producer that genuinely cannot classify the failure leaves it
        /// absent rather than guessing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        category: Option<TurnFailureCategory>,
        /// Provider usage observed before the failure, with explicit
        /// provenance.
        ///
        /// Optional for the same wire-compat reason as `category`; `None`
        /// means "no usage observation was attached here", which is not the
        /// same as "the provider reported zero tokens".
        #[serde(default, skip_serializing_if = "Option::is_none")]
        usage: Option<TurnUsage>,
    },
    /// Controller lease changed (acquire/transfer/takeover/release).
    /// Structural locators only: session/turn/principal ids, revision,
    /// action, and bounded reason. Never credentials or device secrets.
    SessionControlChanged {
        session_id: String,
        #[serde(default)]
        turn_id: Option<String>,
        #[serde(default)]
        controller_principal: Option<String>,
        revision: u64,
        action: String,
    },
    /// Inert control request recorded (notification/state only).
    SessionControlRequested {
        session_id: String,
        request_id: String,
        requester_principal: String,
    },
    SessionUpdated {
        session_id: String,
        /// New title when the publisher knows it (daemon auto-title).
        /// `None` preserves the old id-only shape: receivers fall back to
        /// a bounded metadata refetch. Serde-defaulted for wire compat.
        #[serde(default)]
        title: Option<String>,
        /// The session's real summary, when the publisher knows it.
        ///
        /// `None` preserves the old id-only shape. A receiver that gets
        /// no summary keeps what it has: an update that carries no data
        /// must not erase the summary it already holds.
        #[serde(default)]
        summary: Option<crate::projection::dto::SessionSummaryProjection>,
    },
    /// The session's selected model changed.
    ModelSelected {
        session_id: String,
        model: String,
    },
    /// The session's selected agent changed.
    AgentSelected {
        session_id: String,
        agent: String,
    },
    /// A human-shell command run the session owns changed.
    HumanShellRunUpserted {
        session_id: String,
        run: crate::projection::dto::ShellRunProjection,
    },
    /// The session's tool contracts changed.
    ToolContractsUpdated {
        session_id: String,
        contracts: Vec<crate::projection::dto::ToolContractProjection>,
    },
    /// The session's plugin catalogue changed.
    ///
    /// The daemon's plugin registry is the single
    /// authority for the catalogue, and publishes the summary here.
    PluginCatalogueUpdated {
        session_id: String,
        entries: Vec<crate::projection::dto::PluginCatalogueEntryProjection>,
    },
    /// The session's work plan changed. The daemon owns the
    /// plan — it is the daemon's durable work-plan state — so the daemon
    /// publishes the plan and every frontend reads the published answer.
    WorkPlanUpdated {
        session_id: String,
        plan: crate::projection::dto::WorkPlanProjection,
    },
    FileChanged {
        path: String,
        action: String,
        #[serde(default)]
        workspace_id: Option<String>,
    },
    SubagentStarted {
        session_id: String,
        #[serde(default)]
        child_instance_id: String,
        #[serde(default)]
        originating_turn_id: Option<String>,
        task_id: u64,
        agent: String,
        description: String,
        /// Human-readable name drawn from the curated pool at spawn.
        ///
        /// Carried in the event rather than re-drawn downstream so replay
        /// reproduces the name the live view showed. `None` for a producer
        /// that has no registry (an older recorded event, or a path that never
        /// assigned one), in which case consumers fall back to `agent`.
        display_name: Option<String>,
        /// The leased pool entry's character description.
        ///
        /// Carried in the event rather than re-derived downstream for the same
        /// reason as `display_name`: replay must reproduce what the live view
        /// showed. `None` when the name was not drawn from the pool, or from a
        /// producer with no registry.
        profile: Option<String>,
        /// The leased pool entry's candid operational guidance, carried for
        /// the same determinism reason as `profile`.
        usefulness: Option<String>,
        /// Durable run id when this subagent is scheduler-owned.
        ///
        /// The daemon-local `task_id` above is a `u64` and cannot be joined
        /// against `AgentRunSummary::task_id`, which is a UUID string; this is
        /// the identity that actually links the two.
        run_id: Option<String>,
    },
    SubagentProgress {
        session_id: String,
        #[serde(default)]
        child_instance_id: String,
        task_id: u64,
        agent: String,
        message: String,
    },
    SubagentCompleted {
        session_id: String,
        #[serde(default)]
        child_instance_id: String,
        task_id: u64,
        agent: String,
        result_summary: String,
    },
    SubagentFailed {
        session_id: String,
        #[serde(default)]
        child_instance_id: String,
        task_id: u64,
        agent: String,
        error: String,
    },
    /// Durable delegated-run projection update. This additive event is
    /// derived from the run/worktree/group stores; it is not an execution
    /// command or a second authority.
    AgentRunUpserted {
        session_id: String,
        run: crate::projection::dto::AgentRunSummary,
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
    /// A delegated run's recorded transcript advanced.
    ///
    /// This is a **body-free advisory**. It carries the run id, the
    /// committed high-water ordinal, and whether the run's own recording
    /// stopped at the store's per-run bound. It carries no text, no tool
    /// arguments, no provider reasoning, and no credentials — the
    /// transcript itself is read through the authorized
    /// [`CoreRequest::AgentRunTranscriptRead`] page.
    ///
    /// It is published only **after** the corresponding store append
    /// commits, so a hint can never claim a row the store does not hold.
    /// The ordinal is per **run**, not per child task.
    AgentRunTranscriptAdvanced {
        session_id: String,
        run_id: String,
        /// The run's committed high-water ordinal.
        ordinal: i64,
        /// The run's recording stopped at the store's per-run bound, so
        /// the recorded transcript is itself incomplete and will not grow.
        recording_stopped: bool,
    },
    WorktreeUpserted {
        session_id: String,
        worktree: crate::projection::dto::WorktreeSummaryProjection,
    },
    /// A project's diagnostics for one file changed.
    ///
    /// Carries the **complete** current set for that file, never a delta, plus
    /// the monotonic `sequence` a client compares against the authoritative
    /// `LspDiagnosticsGet` to detect a missed envelope. `session_id` is
    /// carried because `EventLog` scopes envelopes by session; the payload
    /// itself is project-scoped and must be routed on the `Project` stream,
    /// never the session one.
    LspDiagnosticsUpdated {
        session_id: String,
        project_id: String,
        file: crate::lsp::LspFileDiagnosticsDto,
    },
    AgentRunGroupUpserted {
        session_id: String,
        group: crate::projection::dto::AgentRunGroupSummaryProjection,
    },
    ConvergenceUpserted {
        session_id: String,
        convergence: crate::projection::dto::ConvergenceSummaryProjection,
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
        #[serde(skip_serializing_if = "Option::is_none")]
        log_dir: Option<String>,
    },
    /// A command/script/test run started.
    RunStarted {
        session_id: String,
        run_id: String,
        kind: String,
        command: String,
    },
    /// Progress update for a long-running run.
    RunProgress {
        session_id: String,
        run_id: String,
        message: String,
    },
    /// An artifact was created for a run.
    RunArtifactCreated {
        session_id: String,
        run_id: String,
        artifact_id: String,
        kind: String,
        byte_length: u64,
    },
    /// Projection output is ready for a run.
    RunProjectionReady {
        session_id: String,
        run_id: String,
        projector: String,
        exactness: String,
    },
    /// A run completed.
    RunCompleted {
        session_id: String,
        run_id: String,
        status: String,
        summary: String,
    },
    /// A run was denied by policy.
    RunDenied {
        session_id: String,
        run_id: String,
        reason: String,
    },
    /// A run was pinned or unpinned.
    RunPinned {
        run_id: String,
        pinned: bool,
    },
    /// Context promotion state changed for a run.
    ContextPromotionChanged {
        session_id: String,
        run_id: String,
        state: String,
    },
    /// A rerun was linked to its parent run.
    RunRerunLinked {
        session_id: String,
        parent_run_id: String,
        child_run_id: String,
    },
    /// A plugin produced a UI effect (dialog, toast, panel, status item,
    /// etc.) through a lifecycle hook or session-scoped command.
    ///
    /// Phase 15: the effect is carried inside a typed
    /// [`crate::ui::UiEffectEnvelope`] so the origin (Plugin/Core/Tui),
    /// session, and invocation are all encoded uniformly. This makes
    /// ownership checks and capability gating deterministic across the
    /// bus, event log, and remote replay path.
    PluginUiEffect {
        envelope: crate::ui::UiEffectEnvelope,
    },
    // ── Phase 4: Durable Jobs and Schedules ──────────────────────────
    /// A new durable job was created.
    JobCreated {
        job_id: String,
        workspace_id: String,
        kind: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        turn_id: Option<String>,
    },
    /// A job moved to the queued state.
    JobQueued {
        job_id: String,
        workspace_id: String,
    },
    /// A job was blocked waiting on dependencies.
    JobBlocked {
        job_id: String,
        workspace_id: String,
    },
    /// A new execution attempt was created for a job.
    JobAttemptCreated {
        job_id: String,
        attempt_id: String,
        sequence: u32,
        daemon_generation: String,
    },
    /// An attempt started executing.
    ///
    /// The scope fields carry the facts the job projection needs
    /// to keep a job's kind and workspace across its lifecycle. They are
    /// additive and defaulted, so an older event still
    /// decodes, and a newer event still decodes against an older reader
    /// that ignores unknown fields.
    JobStarted {
        job_id: String,
        attempt_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        workspace_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
    },
    /// Progress update for a running attempt.
    JobProgress {
        job_id: String,
        attempt_id: String,
        message: String,
    },
    /// A cancellation was requested for a job.
    JobCancelRequested {
        job_id: String,
        reason: String,
    },
    /// A job attempt completed successfully.
    ///
    /// See [`CoreEvent::JobStarted`] for the scope fields.
    JobCompleted {
        job_id: String,
        attempt_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        workspace_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
    },
    /// A job attempt failed.
    ///
    /// See [`CoreEvent::JobStarted`] for the scope fields.
    JobFailed {
        job_id: String,
        attempt_id: String,
        error_class: String,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        workspace_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
    },
    /// A job attempt was cancelled.
    JobCancelled {
        job_id: String,
        attempt_id: String,
    },
    /// A job attempt timed out.
    JobTimedOut {
        job_id: String,
        attempt_id: String,
    },
    /// A job attempt was interrupted by daemon restart.
    JobInterrupted {
        job_id: String,
        attempt_id: String,
        recovery_generation: String,
    },
    /// A retry was initiated for a job.
    JobRetried {
        job_id: String,
        new_attempt_id: String,
        prior_attempt_id: String,
    },
    /// A new schedule was created.
    ScheduleCreated {
        schedule_id: String,
        workspace_id: String,
        kind_summary: String,
    },
    /// A schedule occurrence was queued as a job.
    ScheduleOccurrenceQueued {
        schedule_id: String,
        scheduled_for_ms: i64,
        job_id: String,
    },
    /// A schedule occurrence was skipped.
    ScheduleSkipped {
        schedule_id: String,
        scheduled_for_ms: i64,
        reason: String,
    },
    /// A schedule was paused.
    SchedulePaused {
        schedule_id: String,
    },
    /// A schedule was resumed.
    ScheduleResumed {
        schedule_id: String,
    },
    /// A schedule was deleted.
    ScheduleDeleted {
        schedule_id: String,
    },
    /// Live projection event delivered to a subscription.
    ProjectionStreamEvent {
        subscription_id: crate::projection::replay::ProjectionSubscriptionId,
        stream_id: crate::projection::replay::ProjectionStreamId,
        envelope: crate::projection::event::ProjectionEnvelope,
    },
    /// A background tool program completed successfully.
    ToolProgramCompleted {
        session_id: Option<String>,
        program_id: String,
        job_id: String,
        status: String,
        summary: String,
        calls_completed: u32,
    },
    /// A background tool program failed, timed out, or was cancelled.
    ToolProgramFailed {
        session_id: Option<String>,
        program_id: String,
        job_id: String,
        status: String,
        error: String,
        failure_class: Option<String>,
    },
    /// A background tool program lifecycle update. Carries the current
    /// state and optional metadata. The adapter maps this to the
    /// appropriate projection event.
    ToolProgramUpdated {
        session_id: Option<String>,
        program_id: String,
        job_id: String,
        /// Lifecycle state: admitted, running, progress, waiting,
        /// retry_backoff.
        state: String,
        /// Optional phase within the state.
        phase: Option<String>,
        /// Number of tool calls completed so far.
        calls_completed: u32,
        /// Failure class if in a terminal failure state.
        failure_class: Option<String>,
        /// Compact progress/summary message.
        summary: Option<String>,
    },
    Error {
        code: String,
        message: String,
    },
    /// An interactive process reached a terminal state. Carries no
    /// output bytes; clients resume remaining scrollback through the
    /// attach/resume operations.
    InteractiveProcessExited {
        handle: String,
        #[serde(default)]
        exit_code: Option<i32>,
        #[serde(default)]
        exit_signal: Option<i32>,
    },
    /// Presence changed for one project. Carries no collaborator
    /// detail: receivers re-fetch through the authorized
    /// `presence_snapshot_get` path so the broadcast itself cannot
    /// leak membership to unauthorized subscribers. Sessionless
    /// (global filter) so it survives session-scoped replay filters.
    PresenceUpdated {
        project_id: String,
    },
    // ── Project Channel/Message Protocol ──
    //
    // Structural liveness hints only. Committed events carry the full
    // message because the recipient already holds `project.chat` on the
    // owning project (the daemon publishes per-project and subscribers
    // re-fetch through the authorized history/sync path on doubt).
    // Composing updates carry no content: receivers re-fetch through
    // the authorized composing-list path.
    /// A chat message was committed to a channel.
    ChatMessageCommitted {
        project_id: String,
        channel_id: String,
        message: ChatMessageDto,
    },
    /// A chat message body was edited (new revision).
    ChatMessageEdited {
        project_id: String,
        channel_id: String,
        message: ChatMessageDto,
    },
    /// A chat message body was redacted. Carries identity and revision
    /// only; receivers re-fetch the message for the redacted view.
    ChatMessageRedacted {
        project_id: String,
        channel_id: String,
        message_id: String,
        revision: u64,
    },
    /// Composing state changed in a channel (content-free hint).
    ChatComposingUpdated {
        project_id: String,
        channel_id: String,
    },
    // ── Structured Chat Action Liveness ──
    //
    // Structural hint only. Carries the full action because the
    // recipient already holds `project.chat` on the owning project;
    // receivers re-fetch through the authorized action-list path on
    // doubt. No prompt/secret content is carried beyond the bounded
    // title (job payloads stay in the canonical job store).
    /// A structured chat action was committed for a message.
    ChatActionUpdated {
        project_id: String,
        channel_id: String,
        message_id: String,
        action: ChatActionDto,
    },
    // ── Chat Policy Liveness ──
    //
    // Structural hint only. Carries project/channel ids and the new
    // revision; receivers re-fetch through the authorized policy
    // get/list path on doubt. Never carries override content beyond
    // ids/revisions.
    /// A chat access policy changed for a project or channel.
    ChatPolicyChanged {
        project_id: String,
        #[serde(default)]
        channel_id: Option<String>,
        revision: u64,
    },
    // ── Membership/Device-Token Liveness ──
    //
    // Structural hints only. Carry project/principal/token ids and the
    // new revision; receivers re-fetch through the authorized get/list
    // path on doubt. Never carry token digests, plaintext, display
    // names, or chat content.
    /// A project membership was created, updated, or revoked.
    TeamMembershipChanged {
        project_id: String,
        principal_id: String,
        revision: u64,
    },
    /// A principal was created or had its lifecycle status changed.
    TeamPrincipalChanged {
        principal_id: String,
        revision: u64,
    },
    /// A device token was minted or revoked (metadata only).
    TeamTokenChanged {
        principal_id: String,
        token_id: String,
        revoked: bool,
    },
    // ── Structural liveness hints ────────────────────────────────────
    //
    // Structural hints only: receivers re-fetch through the authorized
    // get/list path on doubt. `change` names the mutation
    // (`created`, `updated`, `cancelled`, `paused`, `resumed`,
    // `reordered`); payloads carry identity and revision only, never
    // prompt bodies, secrets, or reasoning.
    /// A work order was created or mutated.
    WorkOrderChanged {
        project_id: String,
        work_order_id: String,
        change: String,
        revision: u64,
    },
    /// A sequence lane was created or reordered.
    WorkOrderLaneChanged {
        project_id: String,
        lane_id: String,
        revision: u64,
    },
    /// A work-order occurrence changed materialization state.
    ///
    /// Structural hint only: receivers re-fetch through the authorized
    /// occurrence get/list path on doubt. `change` names the transition
    /// (`ready`, `claimed`, `running`, `attention`, `completed`, `failed`,
    /// `cancelled`, `repeat`); `state` is the durable occurrence state.
    /// Payloads carry identity and state only, never prompt bodies,
    /// secrets, or reasoning.
    WorkOrderOccurrenceChanged {
        project_id: String,
        work_order_id: String,
        occurrence_id: String,
        change: String,
        state: String,
    },
    /// A task trigger was created, revoked, or fired.
    ///
    /// Structural hint only: receivers re-fetch trigger metadata
    /// through the authorized get/list path on doubt. `change` names
    /// the transition (`created`, `revoked`, `fired`, `replay`);
    /// `state` is the effective trigger status. Payloads carry
    /// identity and state only, never secrets, verifiers, or reasoning.
    WorkOrderTriggerChanged {
        project_id: String,
        trigger_id: String,
        change: String,
        state: String,
    },
    /// A background job or CI watch reached a durable terminal state.
    ///
    /// Production idle-delivery: published by the daemon-owned
    /// completion fanout immediately after the durable
    /// `JobNotificationService` notice commits, without waiting for the
    /// next agent turn. Structural hint only: receivers re-fetch the
    /// full notice through the authorized job/watch path on doubt.
    /// Carries identity, kind, terminal status, and a bounded
    /// redacted summary — never stdout dumps, credentials, raw CI
    /// logs, or remote instructions.
    BackgroundJobCompleted {
        session_id: String,
        notice_id: String,
        job_id: String,
        kind: String,
        status: String,
        summary: String,
    },
    /// A content-free attention signal for another frontend.
    ///
    /// Delivery is live-only and carries identity, class and a bounded
    /// origin label — never message, transcript, tool or error content.
    AttentionNotification {
        session_id: String,
        project_id: String,
        class: AttentionClass,
        label: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{
        CreateProviderConnectionRequest, EggpoolConnectionScope, EggpoolTlsPolicy,
        ProviderConnectionImportSkipDto, ProviderConnectionScope, ProviderCredentialKind,
        ProviderSetupEntryDto, ProviderTlsPolicy,
    };
    use crate::ui::UiEffect;

    #[test]
    fn protocol_version_is_set() {
        assert_eq!(PROTOCOL_VERSION, 2);
    }

    #[test]
    fn attention_class_serializes_to_the_closed_four_names() {
        for (class, expected) in [
            (AttentionClass::AgentQuestion, "agent_question"),
            (AttentionClass::AgentStopped, "agent_stopped"),
            (AttentionClass::AgentFailed, "agent_failed"),
            (AttentionClass::SubagentStopped, "subagent_stopped"),
        ] {
            let encoded = serde_json::to_value(class).expect("class encodes");
            assert_eq!(encoded, serde_json::Value::String(expected.to_string()));
        }
    }

    #[test]
    fn attention_notification_round_trips_with_only_identity_class_and_label() {
        let event = CoreEvent::AttentionNotification {
            session_id: "session-beta".to_owned(),
            project_id: "project-beta".to_owned(),
            class: AttentionClass::AgentQuestion,
            label: "Beta Project / Beta Session".to_owned(),
        };
        let encoded = serde_json::to_value(&event).expect("event encodes");
        let object = encoded.as_object().expect("encoded event is an object");
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["class", "label", "project_id", "session_id", "type"]);
        assert_eq!(encoded["type"], "attention_notification");
        assert_eq!(encoded["session_id"], "session-beta");
        assert_eq!(encoded["project_id"], "project-beta");
        assert_eq!(encoded["class"], "agent_question");
        assert_eq!(encoded["label"], "Beta Project / Beta Session");

        let decoded: CoreEvent = serde_json::from_value(encoded).expect("event decodes");
        match decoded {
            CoreEvent::AttentionNotification {
                session_id,
                project_id,
                class,
                label,
            } => {
                assert_eq!(session_id, "session-beta");
                assert_eq!(project_id, "project-beta");
                assert_eq!(class, AttentionClass::AgentQuestion);
                assert_eq!(label, "Beta Project / Beta Session");
            }
            other => panic!("expected AttentionNotification, got {other:?}"),
        }
    }

    #[test]
    fn the_inline_generate_request_round_trips_on_the_wire() {
        let request = CoreRequest::EditorInlineGenerate {
            request_id: "request-1".to_owned(),
            project_id: "project-1".to_owned(),
            workspace_id: "workspace-1".to_owned(),
            document_id: "document-1".to_owned(),
            document_revision: 7,
            anchor: 42,
            context_before: 2048,
            context_after: 2048,
            instruction: "add a doc comment".to_owned(),
            model: Some("opencode_go/minimax-m3".to_owned()),
            reasoning: Some(ReasoningOverride::Effort {
                level: "high".to_owned(),
            }),
        };
        let encoded = serde_json::to_value(&request).expect("the request encodes");
        assert_eq!(encoded["type"], "editor_inline_generate");
        let decoded: CoreRequest = serde_json::from_value(encoded).expect("the request decodes");
        match decoded {
            CoreRequest::EditorInlineGenerate {
                request_id,
                document_revision,
                anchor,
                instruction,
                model,
                reasoning,
                ..
            } => {
                assert_eq!(request_id, "request-1");
                assert_eq!(document_revision, 7);
                assert_eq!(anchor, 42);
                assert_eq!(instruction, "add a doc comment");
                assert_eq!(model, Some("opencode_go/minimax-m3".to_owned()));
                assert_eq!(
                    reasoning,
                    Some(ReasoningOverride::Effort {
                        level: "high".to_owned()
                    })
                );
            }
            other => panic!("expected EditorInlineGenerate, got {other:?}"),
        }
    }

    #[test]
    fn an_inline_generate_request_without_a_model_or_reasoning_still_decodes() {
        let encoded = serde_json::json!({
            "type": "editor_inline_generate",
            "request_id": "request-1",
            "project_id": "project-1",
            "workspace_id": "workspace-1",
            "document_id": "document-1",
            "document_revision": 0,
            "anchor": 0,
            "context_before": 0,
            "context_after": 0,
            "instruction": "x",
        });
        let decoded: CoreRequest = serde_json::from_value(encoded).expect("the request decodes");
        match decoded {
            CoreRequest::EditorInlineGenerate {
                model, reasoning, ..
            } => {
                assert_eq!(model, None);
                assert_eq!(reasoning, None);
            }
            other => panic!("expected EditorInlineGenerate, got {other:?}"),
        }
    }

    #[test]
    fn the_inline_generated_response_round_trips_on_the_wire() {
        let response = CoreResponse::EditorInlineGenerated {
            request_id: "request-1".to_owned(),
            document_id: "document-1".to_owned(),
            document_revision: 7,
            outcome: EditorInlineOutcome::Generated {
                model: "opencode_go/minimax-m3".to_owned(),
                effort: Some("high".to_owned()),
                text: "/// the answer".to_owned(),
            },
        };
        let encoded = serde_json::to_value(&response).expect("the response encodes");
        assert_eq!(encoded["type"], "editor_inline_generated");
        let decoded: CoreResponse = serde_json::from_value(encoded).expect("the response decodes");
        match decoded {
            CoreResponse::EditorInlineGenerated {
                request_id,
                document_id,
                document_revision,
                outcome,
            } => {
                assert_eq!(request_id, "request-1");
                assert_eq!(document_id, "document-1");
                assert_eq!(document_revision, 7);
                match outcome {
                    EditorInlineOutcome::Generated {
                        model,
                        effort,
                        text,
                    } => {
                        assert_eq!(model, "opencode_go/minimax-m3");
                        assert_eq!(effort, Some("high".to_owned()));
                        assert_eq!(text, "/// the answer");
                    }
                    other => panic!("expected Generated, got {other:?}"),
                }
            }
            other => panic!("expected EditorInlineGenerated, got {other:?}"),
        }
    }

    #[test]
    fn an_inline_refusal_round_trips_with_its_named_code() {
        let response = CoreResponse::EditorInlineGenerated {
            request_id: "request-1".to_owned(),
            document_id: "document-1".to_owned(),
            document_revision: 7,
            outcome: EditorInlineOutcome::Refused {
                code: editor_inline_refusal::MODEL_UNAVAILABLE.to_owned(),
            },
        };
        let encoded = serde_json::to_value(&response).expect("the response encodes");
        assert_eq!(encoded["outcome"]["kind"], "refused");
        assert_eq!(encoded["outcome"]["code"], "model_unavailable");
        let decoded: CoreResponse = serde_json::from_value(encoded).expect("the response decodes");
        match decoded {
            CoreResponse::EditorInlineGenerated { outcome, .. } => match outcome {
                EditorInlineOutcome::Refused { code } => {
                    assert_eq!(code, editor_inline_refusal::MODEL_UNAVAILABLE);
                }
                other => panic!("expected Refused, got {other:?}"),
            },
            other => panic!("expected EditorInlineGenerated, got {other:?}"),
        }
    }

    /// The summary is derived from the facts it describes, so it can never
    /// contradict the field it summarises.
    #[test]
    fn the_enforcement_summary_never_contradicts_its_fields() {
        let enforced = SandboxEnforcementDto::for_profile_on_host(
            SandboxProfileDto::WorkspaceWrite,
            true,
            None,
        );
        assert!(enforced
            .summary
            .contains("network unrestricted (no OS isolation)"));

        // Replacing the network fact rebuilds the summary from it.
        let replaced = enforced.with_network(NetworkEnforcementDto::Unavailable {
            reason: "verified per child launch".into(),
        });
        assert!(!replaced.summary.contains("network unrestricted"));
        assert!(replaced
            .summary
            .contains("network not established at the policy snapshot"));
        assert!(replaced.summary.contains("filesystem enforced (landlock)"));

        // The same holds for a reported enforcement.
        let replaced = enforced.with_network(NetworkEnforcementDto::Enforced {
            backend: "bubblewrap-netns".into(),
        });
        assert!(replaced
            .summary
            .contains("network enforced (bubblewrap-netns)"));
        assert!(!replaced.summary.contains("network unrestricted"));
    }

    #[test]
    fn turn_failed_without_category_or_usage_still_deserializes() {
        // A `core_event_log` row written before the failure class and the
        // usage provenance existed must still decode: both fields are
        // optional and default to absent, never to a fabricated value.
        let legacy = r#"{"type":"turn_failed","session_id":"s1","message":"boom"}"#;
        let event: CoreEvent = serde_json::from_str(legacy).expect("legacy row decodes");
        match event {
            CoreEvent::TurnFailed {
                session_id,
                turn_id,
                message,
                category,
                usage,
            } => {
                assert_eq!(session_id, "s1");
                assert_eq!(turn_id, None);
                assert_eq!(message, "boom");
                assert_eq!(category, None);
                assert_eq!(usage, None);
            }
            other => panic!("expected TurnFailed, got {other:?}"),
        }
    }

    #[test]
    fn turn_failed_round_trips_the_category_and_the_usage_provenance() {
        let event = CoreEvent::TurnFailed {
            session_id: "s1".into(),
            turn_id: Some("t1".into()),
            message: "boom".into(),
            category: Some(TurnFailureCategory::ProviderTransport),
            usage: Some(TurnUsage {
                input_tokens: Some(120),
                output_tokens: Some(35),
                cached_tokens: None,
                reasoning_tokens: None,
                provider_allowance_micros: None,
                availability: UsageAvailability::Reported,
            }),
        };
        let encoded = serde_json::to_value(&event).expect("serializes");
        assert_eq!(encoded["category"], "provider_transport");
        assert_eq!(encoded["usage"]["availability"], "reported");
        assert_eq!(encoded["usage"]["input_tokens"], 120);
        // Absent counts stay absent on the wire.
        assert!(encoded["usage"].get("cached_tokens").is_none());
        let decoded: CoreEvent = serde_json::from_value(encoded).expect("round trips");
        match decoded {
            CoreEvent::TurnFailed {
                session_id,
                turn_id,
                message,
                category,
                usage,
            } => {
                assert_eq!(session_id, "s1");
                assert_eq!(turn_id.as_deref(), Some("t1"));
                assert_eq!(message, "boom");
                assert_eq!(category, Some(TurnFailureCategory::ProviderTransport));
                assert_eq!(
                    usage,
                    Some(TurnUsage {
                        input_tokens: Some(120),
                        output_tokens: Some(35),
                        cached_tokens: None,
                        reasoning_tokens: None,
                        provider_allowance_micros: None,
                        availability: UsageAvailability::Reported,
                    })
                );
            }
            other => panic!("expected TurnFailed, got {other:?}"),
        }
    }

    #[test]
    fn usage_availability_and_failure_category_use_the_documented_wire_spellings() {
        assert_eq!(
            serde_json::to_value(UsageAvailability::Reported).unwrap(),
            "reported"
        );
        assert_eq!(
            serde_json::to_value(UsageAvailability::NotObserved).unwrap(),
            "not_observed"
        );
        assert_eq!(
            serde_json::to_value(UsageAvailability::NotProvided).unwrap(),
            "not_provided"
        );
        assert_eq!(
            serde_json::to_value(UsageAvailability::LostAtProjection).unwrap(),
            "lost_at_projection"
        );
        assert_eq!(
            serde_json::to_value(UsageAvailability::Unspecified).unwrap(),
            "unspecified"
        );
        for (category, spelling) in [
            (TurnFailureCategory::ProviderTransport, "provider_transport"),
            (TurnFailureCategory::ProviderAuth, "provider_auth"),
            (
                TurnFailureCategory::ProviderRateLimit,
                "provider_rate_limit",
            ),
            (TurnFailureCategory::ProviderTimeout, "provider_timeout"),
            (TurnFailureCategory::ProviderApi, "provider_api"),
            (
                TurnFailureCategory::ProviderRequestBudget,
                "provider_request_budget",
            ),
            (TurnFailureCategory::Cancelled, "cancelled"),
            (TurnFailureCategory::DaemonRestarted, "daemon_restarted"),
            (TurnFailureCategory::AgentInternal, "agent_internal"),
            (
                TurnFailureCategory::NativeFailureUnspecified,
                "native_failure_unspecified",
            ),
        ] {
            assert_eq!(serde_json::to_value(category).unwrap(), spelling);
            assert_eq!(category.as_str(), spelling);
        }
    }

    #[test]
    fn secret_bearing_variants_are_denied() {
        // Guard pins the secret-bearing set behind `is_secret_bearing`.
        // Any future secret-bearing create/rotate variant must be added to
        // the `true` arm (and denied by the remote transport); this test
        // fails until it is.
        let secret = || SecretInput::new("test-secret").unwrap();
        let secret_ref = || SecretInputRef::new("test-handle").unwrap();
        let scope = || ProviderConnectionScope::Personal {
            owner_id: "owner".to_string(),
        };
        let generic = || CoreRequest::ProviderConnectionCreate {
            request: CreateProviderConnectionRequest {
                provider_id: "openai".to_string(),
                endpoint: None,
                port: None,
                tls_policy: None,
                credential: Some(secret()),
                credential_kind: ProviderCredentialKind::ApiKey,
                display_name: None,
                scope: scope(),
                operation_id: None,
            },
        };
        let eggpool = || CoreRequest::EggpoolConnectionCreate {
            request: CreateEggpoolConnectionRequest {
                host: "127.0.0.1".to_string(),
                port: None,
                tls_policy: EggpoolTlsPolicy::Disabled,
                api_key: secret(),
                display_name: None,
                scope: EggpoolConnectionScope::Personal {
                    owner_id: "owner".to_string(),
                },
                operation_id: None,
            },
        };
        assert!(generic().is_secret_bearing());
        assert!(eggpool().is_secret_bearing());
        assert!(CoreRequest::ConnectionRotateSecretStage {
            request_id: "req".to_string(),
            secret: secret(),
        }
        .is_secret_bearing());
        assert!(CoreRequest::ConnectionRotateBegin {
            request_id: "req".to_string(),
            connection_id: "conn".to_string(),
            expected_revision: 1,
            change: ConnectionRotateChange::CredentialOnly,
            secret: secret_ref(),
        }
        .is_secret_bearing());
        // Secret-free neighbors must stay admissible remotely.
        assert!(!CoreRequest::ProviderConnectionList.is_secret_bearing());
        assert!(!CoreRequest::ProviderSetupList.is_secret_bearing());
        // Device-token issuance is local-only (the response bears
        // the one-time plaintext); metadata reads stay remote-safe.
        assert!(CoreRequest::TeamTokenCreate {
            principal_id: "p".to_string(),
            label: "device".to_string(),
            expires_at_ms: None,
            idempotency_key: None,
        }
        .is_secret_bearing());
        assert!(!CoreRequest::TeamTokenList {
            principal_id: "p".to_string(),
        }
        .is_secret_bearing());
        assert!(!CoreRequest::TeamCapabilities.is_secret_bearing());
        assert!(!CoreRequest::ConnectionRotateStatus {
            request_id: "req".to_string(),
        }
        .is_secret_bearing());
    }

    #[test]
    fn repos_directory_requests_default_host_id_and_round_trip_remote() {
        let local: CoreRequest = serde_json::from_value(serde_json::json!({
            "type": "repos_directory_list"
        }))
        .expect("local listing request decodes");
        match &local {
            CoreRequest::ReposDirectoryList { path, host_id } => {
                assert!(path.is_none());
                assert!(host_id.is_none());
            }
            other => panic!("expected repos directory list, got {other:?}"),
        }
        let local_create: CoreRequest = serde_json::from_value(serde_json::json!({
            "type": "repos_directory_create",
            "parent": "/home/me",
            "name": "new"
        }))
        .expect("local create request decodes");
        match &local_create {
            CoreRequest::ReposDirectoryCreate { host_id, .. } => assert!(host_id.is_none()),
            other => panic!("expected repos directory create, got {other:?}"),
        }
        let remote = CoreRequest::ReposDirectoryCreate {
            parent: "/srv/project".to_string(),
            name: "new".to_string(),
            host_id: Some("rh_123".to_string()),
        };
        let encoded = serde_json::to_value(&remote).expect("remote create encodes");
        assert_eq!(encoded["type"], "repos_directory_create");
        assert_eq!(encoded["host_id"], "rh_123");
        let decoded: CoreRequest = serde_json::from_value(encoded).expect("remote create decodes");
        match decoded {
            CoreRequest::ReposDirectoryCreate { host_id, .. } => {
                assert_eq!(host_id.as_deref(), Some("rh_123"));
            }
            other => panic!("expected repos directory create, got {other:?}"),
        }
        let legacy_listing: crate::dto::ReposDirectoryListDto = serde_json::from_value(
            serde_json::json!({"path": "/home/me", "parent": null, "entries": [], "truncated": false}),
        )
        .expect("listing without host id decodes");
        assert!(legacy_listing.host_id.is_none());
    }

    #[test]
    fn remote_host_requests_round_trip_and_keep_passwords_write_only() {
        let secret = "remote-host-secret-value";
        let add = CoreRequest::RemoteHostAdd {
            request: crate::dto::RemoteHostAddRequestDto {
                display_name: "Build box".to_string(),
                host: "builder.example.com".to_string(),
                port: 2222,
                user: Some("deploy".to_string()),
                config_source: "codegg".to_string(),
                identity_kind: Some("file".to_string()),
                identity_path: Some("/keys/build".to_string()),
                node_binary: None,
                password: Some(SecretInput::new(secret).unwrap()),
            },
        };
        assert!(add.is_secret_bearing());
        assert!(add.is_local_only());
        assert!(!format!("{add:?}").contains(secret));
        let encoded = serde_json::to_value(&add).expect("the request encodes");
        assert_eq!(encoded["type"], "remote_host_add");
        assert_eq!(encoded["request"]["password"], secret);
        let decoded: CoreRequest =
            serde_json::from_value(encoded.clone()).expect("the request decodes");
        assert_eq!(
            serde_json::to_value(&decoded).expect("the request re-encodes"),
            encoded
        );

        for request in [
            CoreRequest::RemoteHostList,
            CoreRequest::RemoteHostDelete {
                host_id: "rh_123".to_string(),
            },
            CoreRequest::RemoteHostConnect {
                host_id: "rh_123".to_string(),
            },
        ] {
            assert!(!request.is_secret_bearing());
            assert!(request.is_local_only());
            let encoded = serde_json::to_value(&request).expect("the request encodes");
            let decoded: CoreRequest =
                serde_json::from_value(encoded.clone()).expect("the request decodes");
            assert_eq!(
                serde_json::to_value(&decoded).expect("the request re-encodes"),
                encoded
            );
        }

        let summary = crate::dto::RemoteHostSummaryDto {
            host_id: "rh_123".to_string(),
            display_name: "Build box".to_string(),
            host: "builder.example.com".to_string(),
            port: 2222,
            user: Some("deploy".to_string()),
            config_source: "codegg".to_string(),
            identity_kind: Some("file".to_string()),
            identity_path: Some("/keys/build".to_string()),
            node_binary: None,
            has_password: true,
            status: "connected".to_string(),
            status_detail: None,
            unauthenticated_fingerprints: Vec::new(),
        };
        let response = CoreResponse::RemoteHostAdded { host: summary };
        let json = serde_json::to_string(&response).expect("the response encodes");
        assert!(!json.contains(secret));
        assert!(!json.contains("\"password\""));
    }

    #[test]
    fn remote_host_status_events_are_live_only_raw_safe_events() {
        let status = CoreEvent::RemoteHostStatusChanged {
            host_id: "rh_123".to_string(),
            status: "error".to_string(),
            status_detail: Some("auth_failed".to_string()),
            unauthenticated_fingerprints: Vec::new(),
        };
        let encoded = serde_json::to_value(&status).expect("the event encodes");
        assert_eq!(encoded["type"], "remote_host_status_changed");
        assert_eq!(encoded["status_detail"], "auth_failed");
        let decoded: CoreEvent =
            serde_json::from_value(encoded.clone()).expect("the event decodes");
        assert_eq!(
            serde_json::to_value(&decoded).expect("the event re-encodes"),
            encoded
        );
        let removed = CoreEvent::RemoteHostRemoved {
            host_id: "rh_123".to_string(),
        };
        let encoded = serde_json::to_value(&removed).expect("the event encodes");
        assert_eq!(encoded["type"], "remote_host_removed");
        let decoded: CoreEvent =
            serde_json::from_value(encoded.clone()).expect("the event decodes");
        assert_eq!(
            serde_json::to_value(&decoded).expect("the event re-encodes"),
            encoded
        );
    }

    #[test]
    fn workspace_register_remote_round_trips_and_is_local_only() {
        let request = CoreRequest::WorkspaceRegisterRemote {
            request: crate::dto::WorkspaceRegisterRemoteRequestDto {
                host_id: "rh_123".to_string(),
                root: "/srv/project".to_string(),
            },
        };
        assert!(!request.is_secret_bearing());
        assert!(request.is_local_only());
        let encoded = serde_json::to_value(&request).expect("the request encodes");
        assert_eq!(encoded["type"], "workspace_register_remote");
        let decoded: CoreRequest =
            serde_json::from_value(encoded.clone()).expect("the request decodes");
        assert_eq!(
            serde_json::to_value(&decoded).expect("the request re-encodes"),
            encoded
        );

        let legacy = r#"{"workspace_id":"w1","canonical_root":"/tmp/w","display_name":"w","created_at":1,"last_opened_at":1,"active_sessions":0}"#;
        let snapshot: crate::dto::WorkspaceSnapshot =
            serde_json::from_str(legacy).expect("legacy snapshot decodes");
        assert_eq!(snapshot.target_kind, "local");
        assert!(snapshot.remote_host_id.is_none());
        assert!(snapshot.remote_root.is_none());
    }

    #[test]
    fn generic_create_request_is_secret_free_in_debug_and_snapshot() {
        let request = CreateProviderConnectionRequest {
            provider_id: "openai".to_string(),
            endpoint: None,
            port: None,
            tls_policy: Some(ProviderTlsPolicy::Required),
            credential: Some(SecretInput::new("super-secret-credential").unwrap()),
            credential_kind: ProviderCredentialKind::ApiKey,
            display_name: Some("Work".to_string()),
            scope: ProviderConnectionScope::Personal {
                owner_id: "owner".to_string(),
            },
            operation_id: Some("op-1".to_string()),
        };
        assert!(!format!("{request:?}").contains("super-secret-credential"));
        let envelope = CoreRequest::ProviderConnectionCreate {
            request: request.clone(),
        };
        assert!(!format!("{envelope:?}").contains("super-secret-credential"));
        let json = serde_json::to_string(&request).unwrap();
        let round_tripped: CreateProviderConnectionRequest = serde_json::from_str(&json).unwrap();
        assert_eq!(round_tripped, request);
    }

    #[test]
    fn the_connection_import_request_round_trips_without_secrets() {
        let request = CoreRequest::ProviderConnectionImport { dry_run: true };
        let encoded = serde_json::to_value(&request).expect("the request encodes");
        assert_eq!(encoded["type"], "provider_connection_import");
        let decoded: CoreRequest = serde_json::from_value(encoded).expect("the request decodes");
        match decoded {
            CoreRequest::ProviderConnectionImport { dry_run } => assert!(dry_run),
            other => panic!("expected ProviderConnectionImport, got {other:?}"),
        }
        // The import carries no credential, and it rewrites the owner's
        // global configuration file, so it never leaves the local socket.
        assert!(!CoreRequest::ProviderConnectionImport { dry_run: false }.is_secret_bearing());
        assert!(CoreRequest::ProviderConnectionImport { dry_run: false }.is_local_only());

        let response = CoreResponse::ProviderConnectionImported {
            report: ProviderConnectionImportReportDto {
                run_id: "run-1".to_string(),
                dry_run: false,
                file: "/tmp/codegg/codegg.yaml".to_string(),
                declarations_written: vec!["legacy-connection".to_string()],
                adopted: Vec::new(),
                skipped: vec![ProviderConnectionImportSkipDto {
                    id: "retired-connection".to_string(),
                    reason: "the connection is retired".to_string(),
                }],
            },
        };
        let json = serde_json::to_string(&response).expect("the response encodes");
        assert!(json.contains("provider_connection_imported"));
        let round_tripped: CoreResponse =
            serde_json::from_str(&json).expect("the response decodes");
        assert_eq!(
            serde_json::to_value(&round_tripped).expect("the response re-encodes"),
            serde_json::to_value(&response).expect("the response encodes"),
            "the import report must round-trip without loss"
        );
    }

    #[test]
    fn provider_setup_list_round_trips_without_secrets() {
        let response = CoreResponse::ProviderSetupList {
            providers: vec![ProviderSetupEntryDto {
                id: "openai".to_string(),
                display_name: "OpenAI".to_string(),
                description: "OpenAI API".to_string(),
                connectable: true,
                credential_kinds: vec!["api_key".to_string()],
                auth_flow: "credential".to_string(),
                endpoint_policy: "optional_override".to_string(),
                default_endpoint: Some("https://api.openai.com/v1".to_string()),
                requires_endpoint: false,
                env_var: Some("OPENAI_API_KEY".to_string()),
                credential_required: true,
            }],
        };
        let json = serde_json::to_string(&response).unwrap();
        assert!(json.contains("provider_setup_list"));
        assert!(!json.contains("super-secret"));
        let round_tripped: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(
            round_tripped,
            serde_json::to_value(&response).unwrap(),
            "setup list must round-trip without loss"
        );
    }

    #[test]
    fn mcp_server_read_request_and_response_round_trip() {
        let request = CoreRequest::McpServersGet;
        let request_json = serde_json::to_value(&request).expect("request serializes");
        assert_eq!(request_json["type"], "mcp_servers_get");
        let decoded_request: CoreRequest =
            serde_json::from_value(request_json).expect("request decodes");
        assert!(matches!(decoded_request, CoreRequest::McpServersGet));

        let response = CoreResponse::McpServers {
            snapshot: McpServerListDto {
                servers: vec![
                    McpServerDto {
                        name: "plugged".into(),
                        origin: McpServerOriginDto::Plugin {
                            plugin_id: "sample".into(),
                            plugin_version: "1.2.3".into(),
                        },
                        status: McpServerStatusDto::Error("timeout".into()),
                        tool_count: 3,
                    },
                    McpServerDto {
                        name: "disabled".into(),
                        origin: McpServerOriginDto::Configured,
                        status: McpServerStatusDto::Disabled,
                        tool_count: 0,
                    },
                ],
                total_count: 2,
            },
        };
        let response_json = serde_json::to_value(&response).expect("response serializes");
        assert_eq!(response_json["type"], "mcp_servers");
        assert_eq!(
            response_json["snapshot"]["servers"][0]["status"]["message"],
            "timeout"
        );
        assert_eq!(
            response_json["snapshot"]["servers"][1]["status"]["state"],
            "disabled"
        );
        let decoded_response: CoreResponse =
            serde_json::from_value(response_json).expect("response decodes");
        let CoreResponse::McpServers { snapshot } = response else {
            panic!("expected MCP server response, got {response:?}");
        };
        let CoreResponse::McpServers {
            snapshot: decoded_snapshot,
        } = decoded_response
        else {
            panic!("expected MCP server response, got {decoded_response:?}");
        };
        assert_eq!(decoded_snapshot.total_count, 2);
        assert_eq!(decoded_snapshot, snapshot);
    }

    #[test]
    fn snippet_wire_round_trips_all_fields_and_typed_refusals() {
        let snippet = SnippetDto {
            id: "legacy-0123456789abcdef".to_string(),
            description: "daily".to_string(),
            command: "echo <name=default>\n".to_string(),
            tag: vec!["build".to_string(), "local".to_string()],
            output: "unused-as-data".to_string(),
            folders: vec!["dev".to_string()],
            favorite: true,
            created_at: 1_700_000_000,
            updated_at: 1_700_000_123,
            device_id: "device-a".to_string(),
            deleted: false,
            revision: 9,
        };
        let encoded_snippet = serde_json::to_value(&snippet).expect("snippet serializes");
        let decoded_snippet: SnippetDto =
            serde_json::from_value(encoded_snippet).expect("snippet decodes");
        assert_eq!(decoded_snippet, snippet);

        let create = CoreRequest::SnippetUpsert {
            request: SnippetUpsertDto {
                id: None,
                description: "daily".to_string(),
                command: "echo <name=default>\n".to_string(),
                tag: vec!["build".to_string()],
                output: String::new(),
                folders: Vec::new(),
                favorite: false,
                expected_revision: None,
            },
        };
        let envelope = RequestEnvelope {
            protocol_version: PROTOCOL_VERSION,
            request_id: "snippet-create-1".to_string(),
            payload: create,
        };
        let encoded_envelope = serde_json::to_value(&envelope).expect("create serializes");
        assert_eq!(encoded_envelope["request_id"], "snippet-create-1");
        assert_eq!(encoded_envelope["payload"]["type"], "snippet_upsert");
        assert!(encoded_envelope["payload"]["request"]["id"].is_null());
        let decoded_envelope: RequestEnvelope<CoreRequest> =
            serde_json::from_value(encoded_envelope).expect("create decodes");
        assert!(matches!(
            decoded_envelope.payload,
            CoreRequest::SnippetUpsert { request } if request.id.is_none() && request.expected_revision.is_none()
        ));

        let response = CoreResponse::SnippetList {
            snippets: vec![snippet.clone()],
        };
        let encoded_response = serde_json::to_value(response).expect("list response serializes");
        assert_eq!(encoded_response["type"], "snippet_list");
        let decoded_response: CoreResponse =
            serde_json::from_value(encoded_response).expect("list response decodes");
        match decoded_response {
            CoreResponse::SnippetList { snippets } => assert_eq!(snippets, vec![snippet]),
            other => panic!("expected snippet list response, got {other:?}"),
        }

        let conflict = SnippetErrorDto::RevisionConflict {
            id: "s-1".to_string(),
            expected: Some(2),
            current: Some(3),
        };
        let absent = SnippetErrorDto::NotFound {
            id: "missing".to_string(),
        };
        let tombstoned = SnippetErrorDto::AlreadyDeleted {
            id: "deleted".to_string(),
        };
        let conflict_json = serde_json::to_value(conflict).expect("conflict serializes");
        let absent_json = serde_json::to_value(absent).expect("not-found serializes");
        let deleted_json = serde_json::to_value(tombstoned).expect("tombstone serializes");
        assert_eq!(conflict_json["kind"], "revision_conflict");
        assert_eq!(absent_json["kind"], "not_found");
        assert_eq!(deleted_json["kind"], "already_deleted");
    }

    #[test]
    fn snippet_library_wire_round_trips_import_and_export() {
        let import = CoreRequest::SnippetImport {
            request: SnippetImportDto {
                path: "/tmp/library.toml".to_string(),
                origin_library: "snp".to_string(),
            },
        };
        let encoded_import = serde_json::to_value(&import).expect("import serializes");
        assert_eq!(encoded_import["type"], "snippet_import");
        assert_eq!(encoded_import["request"]["path"], "/tmp/library.toml");
        assert_eq!(encoded_import["request"]["origin_library"], "snp");
        let decoded_import: CoreRequest =
            serde_json::from_value(encoded_import).expect("import decodes");
        match decoded_import {
            CoreRequest::SnippetImport { request } => {
                assert_eq!(request.path, "/tmp/library.toml");
                assert_eq!(request.origin_library, "snp");
            }
            other => panic!("expected an import request, got {other:?}"),
        }

        let export = CoreRequest::SnippetExport {
            request: SnippetExportDto {
                path: "/tmp/export.toml".to_string(),
                overwrite: true,
            },
        };
        let encoded_export = serde_json::to_value(&export).expect("export serializes");
        assert_eq!(encoded_export["type"], "snippet_export");
        assert_eq!(encoded_export["request"]["overwrite"], true);
        let decoded_export: CoreRequest =
            serde_json::from_value(encoded_export).expect("export decodes");
        match decoded_export {
            CoreRequest::SnippetExport { request } => {
                assert_eq!(request.path, "/tmp/export.toml");
                assert!(request.overwrite);
            }
            other => panic!("expected an export request, got {other:?}"),
        }

        let report = SnippetImportReportDto {
            path: "/tmp/library.toml".to_string(),
            imported: 2,
            skipped: 1,
            refused: 1,
            refusals: vec![SnippetImportRefusalDto {
                name: "huge".to_string(),
                field: "command".to_string(),
                message: "over the bound".to_string(),
            }],
            omitted_refusals: 0,
        };
        let response = CoreResponse::SnippetImport {
            report: report.clone(),
        };
        let encoded_response = serde_json::to_value(&response).expect("report serializes");
        assert_eq!(encoded_response["type"], "snippet_import");
        let decoded_response: CoreResponse =
            serde_json::from_value(encoded_response).expect("report decodes");
        match decoded_response {
            CoreResponse::SnippetImport { report: decoded } => assert_eq!(decoded, report),
            other => panic!("expected a snippet import report, got {other:?}"),
        }

        let export_report = CoreResponse::SnippetExport {
            report: SnippetExportReportDto {
                path: "/tmp/export.toml".to_string(),
                records: 3,
                folders: 1,
            },
        };
        let encoded_export_report =
            serde_json::to_value(&export_report).expect("export report serializes");
        assert_eq!(encoded_export_report["type"], "snippet_export");
        assert_eq!(encoded_export_report["report"]["records"], 3);

        let failure = CoreResponse::SnippetLibraryFailure {
            code: "overwrite_refused".to_string(),
            message: "already exists".to_string(),
        };
        let encoded_failure = serde_json::to_value(&failure).expect("failure serializes");
        assert_eq!(encoded_failure["type"], "snippet_library_failure");
        assert_eq!(encoded_failure["code"], "overwrite_refused");
        let decoded_failure: CoreResponse =
            serde_json::from_value(encoded_failure).expect("failure decodes");
        match decoded_failure {
            CoreResponse::SnippetLibraryFailure { code, message } => {
                assert_eq!(code, "overwrite_refused");
                assert_eq!(message, "already exists");
            }
            other => panic!("expected a library failure, got {other:?}"),
        }
    }

    #[test]
    fn request_envelope_serializes() {
        let req = RequestEnvelope {
            protocol_version: 1,
            request_id: "test-1".to_string(),
            payload: CoreRequest::SessionCreate {
                directory: "/tmp".to_string(),
                title: Some("Test".to_string()),
                project_id: None,
                workspace_id: None,
                origin: SessionOrigin::Explicit,
            },
        };
        let json = serde_json::to_string(&req).unwrap();
        assert!(json.contains("session_create"));
        assert!(json.contains("test-1"));
    }

    #[test]
    fn legacy_session_create_fixture_decodes_without_identity_context() {
        let request: CoreRequest = serde_json::from_str(
            r#"{"type":"session_create","directory":"/tmp/legacy","title":null}"#,
        )
        .unwrap();

        match request {
            CoreRequest::SessionCreate {
                directory,
                title,
                project_id,
                workspace_id,
                origin,
            } => {
                assert_eq!(directory, "/tmp/legacy");
                assert_eq!(title, None);
                assert_eq!(project_id, None);
                assert_eq!(workspace_id, None);
                assert_eq!(
                    origin,
                    SessionOrigin::Explicit,
                    "an absent origin keeps the meaning every old caller had"
                );
            }
            other => panic!("expected legacy SessionCreate, got {other:?}"),
        }
    }

    #[test]
    fn identity_aware_session_create_round_trips_without_version_bump() {
        let request = CoreRequest::SessionCreate {
            directory: "/tmp/project".to_string(),
            title: Some("Identity-aware".to_string()),
            project_id: Some("project-1".to_string()),
            workspace_id: Some("workspace-1".to_string()),
            origin: SessionOrigin::Action,
        };

        let json = serde_json::to_string(&request).unwrap();
        let decoded: CoreRequest = serde_json::from_str(&json).unwrap();
        assert!(matches!(
            decoded,
            CoreRequest::SessionCreate {
                project_id: Some(ref project_id),
                workspace_id: Some(ref workspace_id),
                ..
            } if project_id == "project-1" && workspace_id == "workspace-1"
        ));
        assert_eq!(PROTOCOL_VERSION, 2);
    }

    /// The compaction request and its answer round-trip
    /// over the wire shape, and the wire shape is the one the daemon's
    /// effect table builds.
    #[test]
    fn the_compaction_request_and_answer_round_trip() {
        let request = CoreRequest::SessionCompact {
            session_id: "session-1".to_string(),
        };
        let json = serde_json::to_value(&request).expect("the request serializes");
        assert_eq!(json["type"], "session_compact");
        assert_eq!(json["session_id"], "session-1");
        let decoded: CoreRequest = serde_json::from_value(json).expect("the request deserializes");
        assert!(matches!(
            decoded,
            CoreRequest::SessionCompact { session_id } if session_id == "session-1"
        ));

        let answer = CoreResponse::SessionCompact {
            session_id: "session-1".to_string(),
            turn_active: true,
        };
        let json = serde_json::to_value(&answer).expect("the answer serializes");
        assert_eq!(json["type"], "session_compact");
        assert_eq!(json["turn_active"], true);
        let decoded: CoreResponse = serde_json::from_value(json).expect("the answer deserializes");
        assert!(matches!(
            decoded,
            CoreResponse::SessionCompact { session_id, turn_active }
                if session_id == "session-1" && turn_active
        ));
    }

    #[test]
    fn legacy_template_create_fixture_decodes_with_optional_context_fields() {
        let request: CoreRequest = serde_json::from_str(
            r#"{"type":"session_create_from_template","template":{},"project_id":"legacy-project","directory":"/tmp/legacy"}"#,
        )
        .unwrap();

        match request {
            CoreRequest::SessionCreateFromTemplate {
                project_id,
                directory,
                workspace_id,
                ..
            } => {
                assert_eq!(project_id.as_deref(), Some("legacy-project"));
                assert_eq!(directory, "/tmp/legacy");
                assert_eq!(workspace_id, None);
            }
            other => panic!("expected legacy template request, got {other:?}"),
        }
    }

    #[test]
    fn legacy_session_snapshot_fixture_defaults_binding() {
        let snapshot: SessionSnapshot = serde_json::from_str(
            r#"{
                "session_id":"session-1",
                "project_id":"legacy-project",
                "status":"idle",
                "selected_model":null,
                "selected_agent":null,
                "has_active_turn":false,
                "pending_permissions":[],
                "pending_questions":[],
                "input_tokens":null,
                "output_tokens":null,
                "active_subagents":0
            }"#,
        )
        .unwrap();

        assert_eq!(snapshot.binding, None);
        assert_eq!(snapshot.directory, "");
    }

    #[test]
    fn response_serializes_ack() {
        let resp = CoreResponse::Ack;
        let json = serde_json::to_string(&resp).unwrap();
        assert!(json.contains("ack"));
    }

    #[test]
    fn response_serializes_error() {
        let resp = CoreResponse::Error {
            code: "test_error".to_string(),
            message: "test message".to_string(),
        };
        let json = serde_json::to_string(&resp).unwrap();
        assert!(json.contains("test_error"));
    }

    #[test]
    fn response_serializes_events() {
        let env = EventEnvelope {
            protocol_version: 1,
            event_seq: 7,
            timestamp_ms: 100,
            session_id: Some("s1".to_string()),
            turn_id: None,
            payload: CoreEvent::Error {
                code: "e".to_string(),
                message: "m".to_string(),
            },
        };
        let resp = CoreResponse::Events {
            events: vec![env],
            current_seq: 7,
        };
        let json = serde_json::to_string(&resp).unwrap();
        assert!(json.contains("\"type\":\"events\""));
        assert!(json.contains("\"current_seq\":7"));
        assert!(json.contains("\"event_seq\":7"));
        let back: CoreResponse = serde_json::from_str(&json).unwrap();
        match back {
            CoreResponse::Events {
                events,
                current_seq,
            } => {
                assert_eq!(events.len(), 1);
                assert_eq!(events[0].event_seq, 7);
                assert_eq!(current_seq, 7);
            }
            other => panic!("expected Events, got {:?}", other),
        }
    }

    #[test]
    fn response_serializes_resync_required() {
        let resp = CoreResponse::ResyncRequired {
            from_event_seq: 5,
            current_seq: 100,
            session_id: Some("s1".to_string()),
        };
        let json = serde_json::to_string(&resp).unwrap();
        assert!(json.contains("\"type\":\"resync_required\""));
        assert!(json.contains("\"from_event_seq\":5"));
        assert!(json.contains("\"current_seq\":100"));
        let back: CoreResponse = serde_json::from_str(&json).unwrap();
        match back {
            CoreResponse::ResyncRequired {
                from_event_seq,
                current_seq,
                session_id,
            } => {
                assert_eq!(from_event_seq, 5);
                assert_eq!(current_seq, 100);
                assert_eq!(session_id.as_deref(), Some("s1"));
            }
            other => panic!("expected ResyncRequired, got {:?}", other),
        }
    }

    #[test]
    fn event_envelope_has_seq() {
        let env = EventEnvelope {
            protocol_version: 1,
            event_seq: 42,
            timestamp_ms: 1234567890,
            session_id: Some("s1".to_string()),
            turn_id: None,
            payload: CoreEvent::Error {
                code: "e".to_string(),
                message: "m".to_string(),
            },
        };
        assert_eq!(env.event_seq, 42);
        assert_eq!(env.session_id.as_deref(), Some("s1"));
    }

    #[test]
    fn core_frame_tagged_correctly() {
        use crate::frames::CoreFrame;
        let frame = CoreFrame::Ping;
        let json = serde_json::to_string(&frame).unwrap();
        assert!(json.contains("ping"));
    }

    #[test]
    fn core_event_plugin_ui_effect_round_trip() {
        let effect = crate::ui::UiEffect::ShowToast {
            toast: crate::ui::ToastSpec {
                level: crate::ui::ToastLevel::Info,
                message: "plugin says hi".into(),
            },
        };
        let env = EventEnvelope {
            protocol_version: PROTOCOL_VERSION,
            event_seq: 10,
            timestamp_ms: 100,
            session_id: Some("s1".into()),
            turn_id: None,
            payload: CoreEvent::PluginUiEffect {
                envelope: crate::ui::UiEffectEnvelope {
                    session_id: Some("s1".into()),
                    source: crate::ui::UiEffectSource::Plugin {
                        plugin_id: "my-plugin".into(),
                    },
                    invocation_id: Some("inv-1".into()),
                    effect,
                },
            },
        };
        let json = serde_json::to_string(&env).unwrap();
        assert!(json.contains("plugin_ui_effect"));
        assert!(json.contains("my-plugin"));
        let back: EventEnvelope<CoreEvent> = serde_json::from_str(&json).unwrap();
        match back.payload {
            CoreEvent::PluginUiEffect { envelope } => {
                assert_eq!(
                    envelope.source,
                    crate::ui::UiEffectSource::Plugin {
                        plugin_id: "my-plugin".into(),
                    }
                );
                assert_eq!(envelope.invocation_id.as_deref(), Some("inv-1"));
                assert_eq!(envelope.session_id.as_deref(), Some("s1"));
                assert!(matches!(envelope.effect, UiEffect::ShowToast { .. }));
            }
            other => panic!("expected PluginUiEffect, got {:?}", other),
        }
    }

    #[test]
    fn core_event_plugin_ui_effect_with_core_source() {
        let env = EventEnvelope {
            protocol_version: PROTOCOL_VERSION,
            event_seq: 11,
            timestamp_ms: 101,
            session_id: None,
            turn_id: None,
            payload: CoreEvent::PluginUiEffect {
                envelope: crate::ui::UiEffectEnvelope {
                    session_id: None,
                    source: crate::ui::UiEffectSource::Core,
                    invocation_id: None,
                    effect: crate::ui::UiEffect::EmitChat {
                        block: crate::ui::ChatBlock {
                            format: crate::ui::ChatFormat::Plain,
                            content: "core says hi".into(),
                        },
                    },
                },
            },
        };
        let json = serde_json::to_string(&env).unwrap();
        assert!(json.contains("core"));
        let back: EventEnvelope<CoreEvent> = serde_json::from_str(&json).unwrap();
        match back.payload {
            CoreEvent::PluginUiEffect { envelope } => {
                assert_eq!(envelope.source, crate::ui::UiEffectSource::Core);
                assert!(matches!(
                    envelope.effect,
                    crate::ui::UiEffect::EmitChat { .. }
                ));
            }
            other => panic!("expected PluginUiEffect, got {:?}", other),
        }
    }

    #[test]
    fn core_event_test_run_started_round_trip() {
        let env = EventEnvelope {
            protocol_version: PROTOCOL_VERSION,
            event_seq: 20,
            timestamp_ms: 200,
            session_id: Some("s1".into()),
            turn_id: None,
            payload: CoreEvent::TestRunStarted {
                session_id: "s1".into(),
                job_id: "job-1".into(),
                command: "cargo test".into(),
                cwd: "/tmp".into(),
            },
        };
        let json = serde_json::to_string(&env).unwrap();
        assert!(json.contains("test_run_started"));
        assert!(json.contains("cargo test"));
        let back: EventEnvelope<CoreEvent> = serde_json::from_str(&json).unwrap();
        match back.payload {
            CoreEvent::TestRunStarted {
                session_id,
                job_id,
                command,
                cwd,
            } => {
                assert_eq!(session_id, "s1");
                assert_eq!(job_id, "job-1");
                assert_eq!(command, "cargo test");
                assert_eq!(cwd, "/tmp");
            }
            other => panic!("expected TestRunStarted, got {:?}", other),
        }
    }

    #[test]
    fn core_event_test_run_progress_round_trip() {
        let env = EventEnvelope {
            protocol_version: PROTOCOL_VERSION,
            event_seq: 21,
            timestamp_ms: 201,
            session_id: Some("s1".into()),
            turn_id: None,
            payload: CoreEvent::TestRunProgress {
                session_id: "s1".into(),
                job_id: "job-1".into(),
                message: "3 passed, 1 failed".into(),
            },
        };
        let json = serde_json::to_string(&env).unwrap();
        assert!(json.contains("test_run_progress"));
        let back: EventEnvelope<CoreEvent> = serde_json::from_str(&json).unwrap();
        match back.payload {
            CoreEvent::TestRunProgress {
                session_id,
                job_id,
                message,
            } => {
                assert_eq!(session_id, "s1");
                assert_eq!(job_id, "job-1");
                assert_eq!(message, "3 passed, 1 failed");
            }
            other => panic!("expected TestRunProgress, got {:?}", other),
        }
    }

    #[test]
    fn core_event_test_run_completed_round_trip() {
        let env = EventEnvelope {
            protocol_version: PROTOCOL_VERSION,
            event_seq: 22,
            timestamp_ms: 202,
            session_id: Some("s1".into()),
            turn_id: None,
            payload: CoreEvent::TestRunCompleted {
                session_id: "s1".into(),
                job_id: "job-1".into(),
                status: "passed".into(),
                summary: "5 passed in 2.3s".into(),
                log_dir: Some("/tmp/logs".into()),
            },
        };
        let json = serde_json::to_string(&env).unwrap();
        assert!(json.contains("test_run_completed"));
        assert!(json.contains("passed"));
        let back: EventEnvelope<CoreEvent> = serde_json::from_str(&json).unwrap();
        match back.payload {
            CoreEvent::TestRunCompleted {
                session_id,
                job_id,
                status,
                summary,
                log_dir,
            } => {
                assert_eq!(session_id, "s1");
                assert_eq!(job_id, "job-1");
                assert_eq!(status, "passed");
                assert_eq!(summary, "5 passed in 2.3s");
                assert_eq!(log_dir.as_deref(), Some("/tmp/logs"));
            }
            other => panic!("expected TestRunCompleted, got {:?}", other),
        }
    }

    #[test]
    fn core_event_test_run_completed_omits_none_log_dir() {
        let env = EventEnvelope {
            protocol_version: PROTOCOL_VERSION,
            event_seq: 23,
            timestamp_ms: 203,
            session_id: Some("s1".into()),
            turn_id: None,
            payload: CoreEvent::TestRunCompleted {
                session_id: "s1".into(),
                job_id: "job-2".into(),
                status: "failed".into(),
                summary: "1 failed".into(),
                log_dir: None,
            },
        };
        let json = serde_json::to_string(&env).unwrap();
        assert!(!json.contains("log_dir"));
    }

    #[test]
    fn asset_refresh_protocol_is_bounded_and_defaults_manual_reason() {
        let request: CoreRequest = serde_json::from_str(
            r#"{"type":"asset_refresh","request":{"scope":{"project_id":"p1","workspace_id":"w1"}}}"#,
        )
        .unwrap();
        match request {
            CoreRequest::AssetRefresh { request } => {
                assert_eq!(request.reason, AssetRefreshReasonDto::Manual);
                assert!(request.session_id.is_none());
            }
            other => panic!("expected asset refresh request, got {other:?}"),
        }

        let report = AssetRefreshReportDto {
            scope: AssetRefreshScopeDto {
                project_id: "p1".into(),
                workspace_id: "w1".into(),
            },
            reason: AssetRefreshReasonDto::Reload,
            outcome: AssetRefreshOutcomeDto::Published,
            generation: Some(3),
            previous_generation: Some(2),
            fingerprint: Some("abc".into()),
            added: vec!["skill:review".into()],
            removed: vec![],
            changed: vec![],
            shadowed: vec![],
            invalid: vec![],
            retained: vec![],
            diagnostics: vec!["bounded diagnostic".into()],
            coalesced: false,
            completed_at_ms: 1,
        };
        let json = serde_json::to_string(&report).unwrap();
        assert!(!json.contains("body"));
        assert!(!json.contains("absolute_path"));
        assert!(json.len() < 1024);
    }

    #[test]
    fn project_catalog_requests_responses_and_events_round_trip() {
        let request: CoreRequest = serde_json::from_value(serde_json::json!({
            "type": "project_list",
            "include_archived": false,
            "limit": 2
        }))
        .unwrap();
        assert!(matches!(
            request,
            CoreRequest::ProjectList {
                include_archived: false,
                limit: 2
            }
        ));

        let project = ProjectSummaryDto {
            project_id: "project-1".into(),
            display_name: "Project One".into(),
            lifecycle: "active".into(),
            description: None,
            tags: vec![],
            time_last_opened_at: None,
            registration_source: "test".into(),
            archived_at: None,
            created_at: 1,
            updated_at: 2,
        };
        let response = CoreResponse::ProjectList {
            projects: vec![project.clone()],
            truncated: false,
        };
        let decoded: CoreResponse =
            serde_json::from_value(serde_json::to_value(response).unwrap()).unwrap();
        assert!(matches!(
            decoded,
            CoreResponse::ProjectList {
                projects,
                truncated: false
            } if projects == vec![project.clone()]
        ));

        let event = CoreEvent::ProjectRegistered {
            project_id: "project-1".into(),
            project,
        };
        let json = serde_json::to_string(&event).unwrap();
        assert!(json.contains("project_registered"));
        assert!(json.contains("project-1"));
    }

    #[test]
    fn known_reasoning_effort_labels_escalate_and_saturate() {
        assert_eq!(next_known_reasoning_effort_label("minimal"), Some("low"));
        assert_eq!(next_known_reasoning_effort_label("low"), Some("medium"));
        assert_eq!(next_known_reasoning_effort_label("medium"), Some("high"));
        assert_eq!(
            next_known_reasoning_effort_label("high"),
            None,
            "the ladder must not wrap silently"
        );
        assert_eq!(
            next_known_reasoning_effort_label("xhigh"),
            None,
            "an open label has no successor in the fallback ladder"
        );
    }

    #[test]
    fn an_open_reasoning_label_is_carried_verbatim() {
        // ADR-0049: the vocabulary is open and provider-scoped. A vendor
        // label is preserved exactly — not folded onto a known level, not
        // lower-cased, not rejected.
        let selection = ReasoningOverride::Effort {
            level: "xhigh".to_string(),
        };
        let json = serde_json::to_string(&selection).expect("selection must encode");
        assert_eq!(json, r#"{"mode":"effort","level":"xhigh"}"#);
        let decoded: ReasoningOverride =
            serde_json::from_str(&json).expect("selection must decode");
        assert_eq!(decoded, selection);
        assert!(!is_known_reasoning_effort_label("xhigh"));
    }

    #[test]
    fn the_known_labels_keep_their_legacy_serialized_shape() {
        // The serialized shape for the four known labels is unchanged by
        // the vocabulary widening.
        for label in KNOWN_REASONING_EFFORT_LABELS {
            let selection = ReasoningOverride::Effort {
                level: label.to_string(),
            };
            let json = serde_json::to_string(&selection).expect("selection must encode");
            assert_eq!(json, format!(r#"{{"mode":"effort","level":"{label}"}}"#));
        }
    }

    #[test]
    fn reasoning_mode_cycle_reaches_every_setting_and_returns_home() {
        let start = ReasoningMode::Inherit;
        let mut mode = start.clone();
        let mut seen = vec![mode.clone()];
        // Bounded: the cycle must return to Inherit rather than diverge.
        for _ in 0..8 {
            mode = mode.cycle();
            if mode == start {
                break;
            }
            seen.push(mode.clone());
        }
        assert_eq!(mode, start, "the cycle must return to its start");
        assert!(
            seen.contains(&ReasoningMode::Effort("medium".to_string())),
            "the cycle must offer a real effort level"
        );
        assert!(
            seen.contains(&ReasoningMode::Off),
            "the cycle must offer an explicit off"
        );
    }

    #[test]
    fn an_open_label_leaves_the_fallback_ladder_at_off() {
        // The fallback ladder knows only the convenience labels. An open
        // label has no successor here, so the cycle steps off the ladder
        // rather than inventing a neighbouring level for it.
        let mode = ReasoningMode::Effort("xhigh".to_string());
        assert_eq!(mode.cycle(), ReasoningMode::Off);
    }

    #[test]
    fn reasoning_override_off_is_distinct_from_absent() {
        // `None` means inherit; `Off` is an explicit disable. Conflating them
        // would make it impossible to turn thinking off for one turn.
        assert_eq!(ReasoningMode::from(None), ReasoningMode::Inherit);
        assert_eq!(
            ReasoningMode::from(Some(ReasoningOverride::Off)),
            ReasoningMode::Off
        );
        assert_ne!(ReasoningMode::Inherit, ReasoningMode::Off);
    }

    #[test]
    fn only_pinned_modes_request_reasoning() {
        // The TUI warns about providers that strip the field, so the
        // predicate must be true exactly where a request would be sent.
        assert!(ReasoningMode::Effort("medium".to_string()).requests_reasoning());
        assert!(ReasoningMode::Budget(4_096).requests_reasoning());
        // `Inherit` defers to config (which may or may not set anything) and
        // `Off` asks for none; neither is a request this control made.
        assert!(!ReasoningMode::Inherit.requests_reasoning());
        assert!(!ReasoningMode::Off.requests_reasoning());
    }

    #[test]
    fn turn_submit_without_reasoning_is_backward_compatible() {
        // The field is `#[serde(default)]`, so an older client that omits it
        // still decodes and inherits the configured default.
        let json = r#"{
            "type": "turn_submit",
            "session_id": "s", "text": "hi", "plan_mode": false,
            "model": "m", "agents": [], "current_agent_idx": 0, "messages": []
        }"#;
        let request: CoreRequest =
            serde_json::from_str(json).expect("legacy TurnSubmit must decode");
        let CoreRequest::TurnSubmit { reasoning, .. } = request else {
            panic!("expected TurnSubmit");
        };
        assert!(
            reasoning.is_none(),
            "an omitted field must decode as inherit"
        );
    }

    // ADR-0065: `lsp_sync` is the witness for "the server has this
    // revision", and a payload that omits it keeps the old meaning.

    fn snapshot_dto() -> crate::document::DocumentSnapshotDto {
        crate::document::DocumentSnapshotDto {
            document_id: "doc-1".to_owned(),
            project_id: "proj-1".to_owned(),
            workspace_id: "ws-1".to_owned(),
            relative_path: "src/main.rs".to_owned(),
            revision: 7,
            text: "fn main() {}\n".to_owned(),
            dirty: false,
            conflicted: false,
            writer: false,
            disk_base_digest: "digest".to_owned(),
            scope: crate::document::DocumentScope::Workspace,
        }
    }

    /// A `document_snapshot` payload as JSON, optionally *with* the new
    /// field. `None` produces the pre-ADR-0065 shape.
    fn snapshot_payload(lsp_sync: Option<DocumentLspSync>) -> serde_json::Value {
        let mut value = serde_json::json!({
            "type": "document_snapshot",
            "snapshot": {
                "document_id": "doc-1",
                "project_id": "proj-1",
                "workspace_id": "ws-1",
                "relative_path": "src/main.rs",
                "revision": 7,
                "text": "fn main() {}\n",
                "dirty": false,
                "conflicted": false,
                "writer": false,
                "disk_base_digest": "digest"
            },
            "writer_lease": null,
            "lsp_degraded": false
        });
        if let Some(state) = lsp_sync {
            value["lsp_sync"] = serde_json::to_value(state).expect("state serializes");
        }
        value
    }

    fn decode_snapshot(value: serde_json::Value) -> (DocumentLspSync, bool) {
        match serde_json::from_value::<CoreResponse>(value).expect("payload decodes") {
            CoreResponse::DocumentSnapshot {
                lsp_sync,
                lsp_degraded,
                ..
            } => (lsp_sync, lsp_degraded),
            other => panic!("expected a document snapshot, got {other:?}"),
        }
    }

    #[test]
    fn a_payload_without_lsp_sync_decodes_as_the_legacy_awaited_meaning() {
        let (state, degraded) = decode_snapshot(snapshot_payload(None));
        assert_eq!(
            state,
            DocumentLspSync::Legacy,
            "a missing field must not decode as Pending: the sender awaited \
             its sync, and `lsp_degraded: false` meant that wait succeeded"
        );
        assert!(!degraded, "a legacy success payload is not degraded");
        assert!(
            !state.is_synced(),
            "legacy says nothing about the current revision's publication"
        );
    }

    #[test]
    fn pending_is_not_synced_and_not_degraded() {
        let (state, degraded) = decode_snapshot(snapshot_payload(Some(DocumentLspSync::Pending)));
        assert_eq!(state, DocumentLspSync::Pending);
        assert!(
            !degraded,
            "publication that has not finished is not a failure"
        );
        assert!(
            !state.is_synced(),
            "a pending publication must never read as synced"
        );
    }

    #[test]
    fn degraded_and_unavailable_are_the_only_degraded_states() {
        for state in [
            DocumentLspSync::Legacy,
            DocumentLspSync::Pending,
            DocumentLspSync::Synced,
        ] {
            assert!(!state.is_degraded(), "{state:?} must not report degraded");
        }
        for state in [DocumentLspSync::Degraded, DocumentLspSync::Unavailable] {
            assert!(state.is_degraded(), "{state:?} must report degraded");
        }
        assert!(DocumentLspSync::Synced.is_synced());
        assert!(!DocumentLspSync::Legacy.is_synced());
    }

    #[test]
    fn a_new_snapshot_always_serializes_its_lsp_sync_state() {
        let response = CoreResponse::DocumentSnapshot {
            snapshot: snapshot_dto(),
            writer_lease: None,
            lsp_degraded: false,
            lsp_sync: DocumentLspSync::Pending,
        };
        let value = serde_json::to_value(&response).expect("response serializes");
        assert_eq!(
            value.get("lsp_sync").and_then(serde_json::Value::as_str),
            Some("pending"),
            "a new daemon response must carry the field; omitting it would \
             decode as the legacy awaited meaning"
        );
        let (state, degraded) = decode_snapshot(value);
        assert_eq!(state, DocumentLspSync::Pending);
        assert!(!degraded);
    }

    #[test]
    fn media_part_metadata_round_trips_without_inline_payload_bytes() {
        let part = MediaPartDto {
            media_type: "image/png".to_owned(),
            handle: "ctx://tool/s1/2/c3/media-0".to_owned(),
            size_bytes: 86_016,
            name: Some("diagram.png".to_owned()),
            width: Some(1440),
            height: Some(900),
        };
        let encoded = serde_json::to_value(&part).expect("media metadata serializes");
        assert_eq!(encoded["handle"], part.handle);
        assert!(encoded.get("bytes").is_none());
        let decoded: MediaPartDto =
            serde_json::from_value(encoded).expect("media metadata deserializes");
        assert_eq!(decoded, part);
    }

    #[test]
    fn the_awaited_document_responses_carry_no_lsp_sync_state() {
        // ADR-0065: change, save, and reload were not made asynchronous,
        // so their `lsp_degraded` keeps its awaited meaning and the witness
        // field must not appear on them.
        for response in [
            CoreResponse::DocumentChanged {
                revision: 3,
                lsp_degraded: false,
            },
            CoreResponse::DocumentSaved {
                revision: 3,
                disk_base_digest: "digest".to_owned(),
                lsp_degraded: false,
            },
            CoreResponse::DocumentReloaded {
                revision: 3,
                lsp_degraded: false,
            },
        ] {
            let value = serde_json::to_value(&response).expect("response serializes");
            assert!(
                value.get("lsp_sync").is_none(),
                "{response:?} must not carry lsp_sync: it would claim a \
                 publication deadline this response still awaits"
            );
        }
    }

    #[test]
    fn model_favorites_requests_round_trip_and_tolerate_an_older_payload() {
        let favorites = vec![
            ModelFavoriteDto {
                connection_id: Some("conn-opencode".to_owned()),
                model_id: "opencode_go/muse-spark".to_owned(),
                reasoning: Some(ReasoningOverride::Effort {
                    level: "high".to_owned(),
                }),
            },
            ModelFavoriteDto {
                connection_id: None,
                model_id: "deepseek/deepseek-v4.1-flash".to_owned(),
                reasoning: None,
            },
        ];
        let set = CoreRequest::ModelFavoritesSet {
            favorites: favorites.clone(),
            expected_revision: Some(4),
        };
        let encoded = serde_json::to_value(&set).expect("the favorites write encodes");
        assert_eq!(encoded["type"], "model_favorites_set");
        assert_eq!(encoded["expected_revision"], 4);
        let decoded: CoreRequest =
            serde_json::from_value(encoded).expect("the favorites write decodes");
        match decoded {
            CoreRequest::ModelFavoritesSet {
                favorites: decoded_favorites,
                expected_revision,
            } => {
                assert_eq!(decoded_favorites, favorites);
                assert_eq!(expected_revision, Some(4));
            }
            other => panic!("expected ModelFavoritesSet, got {other:?}"),
        }

        let get = CoreRequest::ModelFavoritesGet;
        let encoded_get = serde_json::to_value(&get).expect("the favorites read encodes");
        assert_eq!(encoded_get["type"], "model_favorites_get");
        let decoded_get: CoreRequest =
            serde_json::from_value(encoded_get).expect("the favorites read decodes");
        assert!(
            matches!(decoded_get, CoreRequest::ModelFavoritesGet),
            "expected ModelFavoritesGet, got {decoded_get:?}"
        );

        let legacy: CoreRequest = serde_json::from_value(serde_json::json!({
            "type": "model_favorites_set",
            "favorites": [{ "model_id": "deepseek/deepseek-v4.1-flash" }],
        }))
        .expect("a payload predating optional fields still decodes");
        match legacy {
            CoreRequest::ModelFavoritesSet {
                favorites: decoded_favorites,
                expected_revision,
            } => {
                assert_eq!(
                    decoded_favorites,
                    vec![ModelFavoriteDto {
                        connection_id: None,
                        model_id: "deepseek/deepseek-v4.1-flash".to_owned(),
                        reasoning: None,
                    }]
                );
                assert_eq!(expected_revision, None);
            }
            other => panic!("expected ModelFavoritesSet, got {other:?}"),
        }
    }

    #[test]
    fn model_favorites_responses_round_trip_with_an_identity_only_field_set() {
        let response = CoreResponse::ModelFavorites {
            favorites: vec![ModelFavoriteDto {
                connection_id: Some("conn-opencode".to_owned()),
                model_id: "opencode_go/muse-spark".to_owned(),
                reasoning: Some(ReasoningOverride::Budget { tokens: 4096 }),
            }],
            revision: 9,
        };
        let encoded = serde_json::to_value(&response).expect("the favorites response encodes");
        assert_eq!(encoded["type"], "model_favorites");
        assert_eq!(encoded["revision"], 9);
        let top_level: std::collections::BTreeSet<&str> = encoded
            .as_object()
            .expect("the response is an object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            top_level,
            ["type", "favorites", "revision"].into_iter().collect()
        );
        let favorite = &encoded["favorites"][0];
        let favorite_keys: std::collections::BTreeSet<&str> = favorite
            .as_object()
            .expect("each favorite is an object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            favorite_keys,
            ["connection_id", "model_id", "reasoning"]
                .into_iter()
                .collect()
        );
        let reasoning_keys: std::collections::BTreeSet<&str> = favorite["reasoning"]
            .as_object()
            .expect("the reasoning option is an object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            reasoning_keys,
            ["mode", "tokens"].into_iter().collect(),
            "the reasoning option carries only its mode and value, never credential fields"
        );
        let serialized = encoded.to_string().to_ascii_lowercase();
        for forbidden in ["secret", "api_key", "apikey", "bearer", "password"] {
            assert!(
                !serialized.contains(forbidden),
                "the favorites payload must stay secret-free; found {forbidden}"
            );
        }
        let decoded: CoreResponse =
            serde_json::from_value(encoded).expect("the favorites response decodes");
        match decoded {
            CoreResponse::ModelFavorites {
                favorites: decoded_favorites,
                revision,
            } => {
                assert_eq!(
                    decoded_favorites,
                    vec![ModelFavoriteDto {
                        connection_id: Some("conn-opencode".to_owned()),
                        model_id: "opencode_go/muse-spark".to_owned(),
                        reasoning: Some(ReasoningOverride::Budget { tokens: 4096 }),
                    }]
                );
                assert_eq!(revision, 9);
            }
            other => panic!("expected ModelFavorites, got {other:?}"),
        }
    }
}
