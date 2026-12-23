/// Core protocol conversion helpers for session, message, and provider types.
///
/// Agent-related conversions remain in root `src/protocol_conversions.rs`
/// because the agent module is not extracted into `codegg-core`.
///
/// # Transitional Notes
///
/// These conversions intentionally live in `codegg-core` rather than in
/// `codegg-protocol`. The protocol crate must remain a thin, dependency-free
/// DTO layer; it must not depend on domain or runtime crates such as
/// `codegg-core`, `codegg-providers`, or `codegg-config`.
///
/// Every conversion currently round-trips through `serde_json::Value`. This
/// works because the domain types and DTOs share the same wire names and the
/// same deserialization behaviour, but it is a **transitional compatibility
/// bridge**, not the intended long-term pattern. In a future cleanup pass,
/// prefer explicit `From`/`TryFrom` implementations that avoid the intermediate
/// JSON serialization and provide better compile-time error messages.
// ── Domain → DTO (for constructing protocol responses / requests) ───────
pub fn session_to_dto(
    s: crate::session::Session,
) -> Result<codegg_protocol::dto::Session, serde_json::Error> {
    let json = serde_json::to_value(&s)?;
    serde_json::from_value(json)
}

pub fn message_to_dto(
    m: crate::session::message::Message,
) -> Result<codegg_protocol::dto::Message, serde_json::Error> {
    let json = serde_json::to_value(&m)?;
    serde_json::from_value(json)
}

pub fn provider_message_to_dto(
    m: codegg_providers::Message,
) -> Result<codegg_protocol::dto::ProviderMessage, serde_json::Error> {
    let json = serde_json::to_value(&m)?;
    serde_json::from_value(json)
}

pub fn session_template_to_dto(
    t: codegg_config::schema::SessionTemplate,
) -> Result<codegg_protocol::dto::SessionTemplate, serde_json::Error> {
    let json = serde_json::to_value(&t)?;
    serde_json::from_value(json)
}

pub fn sessions_to_dtos(
    sessions: Vec<crate::session::Session>,
) -> Result<Vec<codegg_protocol::dto::Session>, serde_json::Error> {
    sessions.into_iter().map(session_to_dto).collect()
}

pub fn messages_to_dtos(
    messages: Vec<crate::session::message::Message>,
) -> Result<Vec<codegg_protocol::dto::Message>, serde_json::Error> {
    messages.into_iter().map(message_to_dto).collect()
}

pub fn provider_messages_to_dtos(
    messages: Vec<codegg_providers::Message>,
) -> Result<Vec<codegg_protocol::dto::ProviderMessage>, serde_json::Error> {
    messages.into_iter().map(provider_message_to_dto).collect()
}

// ── DTO → Domain (for consuming protocol responses in the application) ─

pub fn dto_to_session(
    s: codegg_protocol::dto::Session,
) -> Result<crate::session::Session, serde_json::Error> {
    let json = serde_json::to_value(&s)?;
    serde_json::from_value(json)
}

pub fn dto_to_message(
    m: codegg_protocol::dto::Message,
) -> Result<crate::session::message::Message, serde_json::Error> {
    let json = serde_json::to_value(&m)?;
    serde_json::from_value(json)
}

pub fn dto_to_provider_message(
    m: codegg_protocol::dto::ProviderMessage,
) -> Result<codegg_providers::Message, serde_json::Error> {
    let json = serde_json::to_value(&m)?;
    serde_json::from_value(json)
}

pub fn dto_to_session_template(
    t: codegg_protocol::dto::SessionTemplate,
) -> Result<codegg_config::schema::SessionTemplate, serde_json::Error> {
    let json = serde_json::to_value(&t)?;
    serde_json::from_value(json)
}

pub fn dtos_to_sessions(
    sessions: Vec<codegg_protocol::dto::Session>,
) -> Result<Vec<crate::session::Session>, serde_json::Error> {
    sessions.into_iter().map(dto_to_session).collect()
}

pub fn dtos_to_messages(
    messages: Vec<codegg_protocol::dto::Message>,
) -> Result<Vec<crate::session::message::Message>, serde_json::Error> {
    messages.into_iter().map(dto_to_message).collect()
}

pub fn dtos_to_provider_messages(
    messages: Vec<codegg_protocol::dto::ProviderMessage>,
) -> Result<Vec<codegg_providers::Message>, serde_json::Error> {
    messages.into_iter().map(dto_to_provider_message).collect()
}

/// Convert a registered `WorkspaceRecord` into the wire DTO. The active
/// session count is provided by the daemon snapshot builder because the
/// record itself does not own a session index.
pub fn workspace_record_to_dto(
    record: &crate::workspace::WorkspaceRecord,
    active_sessions: usize,
) -> codegg_protocol::dto::WorkspaceSnapshot {
    let (target_kind, remote_host_id, remote_root) = match &record.target {
        crate::workspace::WorkspaceTarget::Local => ("local".to_string(), None, None),
        crate::workspace::WorkspaceTarget::Ssh { host, root } => (
            "ssh".to_string(),
            Some(host.as_str().to_string()),
            Some(root.as_str().to_string()),
        ),
    };
    codegg_protocol::dto::WorkspaceSnapshot {
        workspace_id: record.id.as_str().to_string(),
        canonical_root: record.canonical_root.to_string_lossy().into_owned(),
        display_name: record.display_name.clone(),
        target_kind,
        remote_host_id,
        remote_root,
        created_at: record.created_at.timestamp_millis(),
        last_opened_at: record.last_opened_at.timestamp_millis(),
        archived_at: record.archived_at.map(|d| d.timestamp_millis()),
        active_sessions,
        services_active: false,
        active_leases: 0,
        config_revision: 0,
    }
}

/// Convert a registered `WorkspaceRecord` plus an active
/// `WorkspaceServiceSnapshot` into the wire DTO. Used by the
/// `WorkspaceList` handler so clients see service health inline with
/// the workspace metadata.
pub fn workspace_record_with_services_to_dto(
    record: &crate::workspace::WorkspaceRecord,
    active_sessions: usize,
    service: Option<&crate::workspace_services::WorkspaceServiceSnapshot>,
) -> codegg_protocol::dto::WorkspaceSnapshot {
    let mut dto = workspace_record_to_dto(record, active_sessions);
    if let Some(snap) = service {
        dto.services_active = true;
        dto.active_leases = snap.active_leases;
        dto.config_revision = snap.config_revision;
    }
    dto
}

/// Phase 3: convert a workspace service snapshot to the wire DTO.
pub fn workspace_service_snapshot_to_dto(
    snap: &crate::workspace_services::WorkspaceServiceSnapshot,
) -> codegg_protocol::dto::WorkspaceServiceHealthDto {
    codegg_protocol::dto::WorkspaceServiceHealthDto {
        workspace_id: snap.workspace_id.as_str().to_string(),
        canonical_root: snap.canonical_root.to_string_lossy().into_owned(),
        display_name: snap.display_name.clone(),
        activated_at: snap.activated_at.timestamp_millis(),
        last_used_at: snap.last_used_at.timestamp_millis(),
        active_leases: snap.active_leases,
        config_revision: snap.config_revision,
    }
}

/// Convert a durable managed worktree to its bounded protocol projection.
pub fn managed_worktree_to_dto(
    record: &crate::worktree_service::WorktreeRecord,
) -> codegg_protocol::dto::ManagedWorktreeDto {
    codegg_protocol::dto::ManagedWorktreeDto {
        worktree_id: record.worktree_id.to_string(),
        project_id: record.project_id.to_string(),
        repository_id: record.repository_id.to_string(),
        workspace_id: record.workspace_id.to_string(),
        node_id: record.node_id.as_ref().map(ToString::to_string),
        repository_root: record.repository_root.to_string_lossy().into_owned(),
        path: record.path.to_string_lossy().into_owned(),
        branch: record.branch.clone(),
        base_commit: record.base_commit.clone(),
        managed: record.managed,
        state: record.state.as_str().to_string(),
        health: record.health.as_str().to_string(),
        lease_generation: record.lease_generation,
        owner_run_id: record.owner_run_id.as_ref().map(ToString::to_string),
        created_at: record.created_at,
        updated_at: record.updated_at,
    }
}

// ── Project Catalog conversion helpers ──────────────────────────────────

fn bounded_wire_text(value: &str, max: usize) -> String {
    if value.len() <= max {
        return value.to_string();
    }
    let mut end = max;
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_string()
}

fn optional_bounded_wire_text(value: &str, max: usize) -> Option<String> {
    (value.len() <= max).then(|| value.to_string())
}

/// Convert durable project metadata without exposing unbounded catalog text.
pub fn project_catalog_record_to_dto(
    record: &crate::project_catalog::ProjectCatalogRecord,
) -> codegg_protocol::dto::ProjectSummaryDto {
    codegg_protocol::dto::ProjectSummaryDto {
        project_id: record.project_id.as_str().to_string(),
        display_name: bounded_wire_text(
            &record.display_name,
            codegg_protocol::dto::MAX_PROJECT_TEXT_LENGTH,
        ),
        lifecycle: match record.lifecycle {
            crate::project_storage::ProjectLifecycle::Active => "active",
            crate::project_storage::ProjectLifecycle::Archived => "archived",
        }
        .to_string(),
        description: record
            .description
            .as_deref()
            .map(|value| bounded_wire_text(value, codegg_protocol::dto::MAX_PROJECT_TEXT_LENGTH)),
        tags: record
            .tags
            .iter()
            .take(codegg_protocol::dto::MAX_PROJECT_TAGS)
            .map(|value| bounded_wire_text(value, codegg_protocol::dto::MAX_PROJECT_TEXT_LENGTH))
            .collect(),
        time_last_opened_at: record
            .time_last_opened_at
            .map(|value| value.timestamp_millis()),
        registration_source: bounded_wire_text(
            &record.registration_source,
            codegg_protocol::dto::MAX_PROJECT_TEXT_LENGTH,
        ),
        archived_at: record.archived_at.map(|value| value.timestamp_millis()),
        created_at: record.created_at.timestamp_millis(),
        updated_at: record.updated_at.timestamp_millis(),
    }
}

pub fn project_workspace_summary_to_dto(
    summary: &crate::project_catalog::WorkspaceSummary,
) -> codegg_protocol::dto::ProjectWorkspaceSummaryDto {
    codegg_protocol::dto::ProjectWorkspaceSummaryDto {
        workspace_id: summary.workspace_id.as_str().to_string(),
        display_name: bounded_wire_text(
            &summary.display_name,
            codegg_protocol::dto::MAX_PROJECT_TEXT_LENGTH,
        ),
        canonical_root: if summary.target.is_local() {
            optional_bounded_wire_text(
                &summary.canonical_root.to_string_lossy(),
                codegg_protocol::dto::MAX_PROJECT_PATH_LENGTH,
            )
        } else {
            None
        },
    }
}

pub fn project_health_record_to_dto(
    record: &crate::project_catalog::ProjectHealthRecord,
) -> codegg_protocol::dto::ProjectHealthRecordDto {
    codegg_protocol::dto::ProjectHealthRecordDto {
        project_id: record.project_id.as_str().to_string(),
        status: record.status.as_str().to_string(),
        error_code: record
            .error_code
            .as_deref()
            .map(|value| bounded_wire_text(value, codegg_protocol::dto::MAX_PROJECT_TEXT_LENGTH)),
        error_message: record
            .error_message
            .as_deref()
            .map(|value| bounded_wire_text(value, codegg_protocol::dto::MAX_PROJECT_TEXT_LENGTH)),
        source: bounded_wire_text(
            &record.source,
            codegg_protocol::dto::MAX_PROJECT_TEXT_LENGTH,
        ),
        evaluated_at: record.evaluated_at.timestamp_millis(),
        notes: record
            .notes
            .as_deref()
            .map(|value| bounded_wire_text(value, codegg_protocol::dto::MAX_PROJECT_TEXT_LENGTH)),
    }
}

pub fn project_details_to_dto(
    record: &crate::project_catalog::ProjectCatalogRecord,
    workspaces: &[crate::project_catalog::WorkspaceSummary],
    session_count: usize,
    health: Option<&crate::project_catalog::ProjectHealthRecord>,
) -> codegg_protocol::dto::ProjectDetailsDto {
    codegg_protocol::dto::ProjectDetailsDto {
        project: project_catalog_record_to_dto(record),
        workspaces: workspaces
            .iter()
            .take(codegg_protocol::dto::MAX_PROJECT_WORKSPACES)
            .map(project_workspace_summary_to_dto)
            .collect(),
        session_count,
        health: health.map(project_health_record_to_dto),
    }
}

/// Phase 3: convert a config diagnostic to the wire DTO.
pub fn config_diagnostic_to_dto(
    diag: &crate::workspace_services::ConfigDiagnostic,
) -> codegg_protocol::dto::ConfigDiagnosticDto {
    let severity = match diag.severity {
        crate::workspace_services::ConfigDiagnosticSeverity::Warning => "warning",
        crate::workspace_services::ConfigDiagnosticSeverity::Error => "error",
    };
    codegg_protocol::dto::ConfigDiagnosticDto {
        severity: severity.to_string(),
        source: diag.source.to_string_lossy().into_owned(),
        message: diag.message.clone(),
    }
}

/// Phase 3: convert a `RunQueryDto` into the workspace-local
/// `RunStore::list_runs` query. Filters are intentionally loose; the
/// store applies them in-memory and returns matches in start order.
pub fn run_query_from_dto(query: codegg_protocol::dto::RunQueryDto) -> crate::run_store::RunQuery {
    let kind = query.kinds.into_iter().find_map(|s| run_kind_from_str(&s));
    let status = query
        .statuses
        .into_iter()
        .find_map(|s| run_status_from_str(&s));
    let since = query
        .since_ms
        .and_then(chrono::DateTime::<chrono::Utc>::from_timestamp_millis);
    let until = query
        .until_ms
        .and_then(chrono::DateTime::<chrono::Utc>::from_timestamp_millis);
    let limit = if query.limit == 0 {
        Some(100)
    } else {
        Some(query.limit)
    };
    crate::run_store::RunQuery {
        kind,
        status,
        session_id: None,
        since,
        until,
        limit,
    }
}

fn run_kind_from_str(s: &str) -> Option<crate::run_store::RunKind> {
    use crate::run_store::RunKind;
    Some(match s {
        "raw_shell" => RunKind::RawShell,
        "managed_process" => RunKind::ManagedProcess,
        "test" => RunKind::Test,
        "git_read" => RunKind::GitRead,
        "git_mutation" => RunKind::GitMutation,
        "search" => RunKind::Search,
        "python" => RunKind::Python,
        "native_tool" => RunKind::NativeTool,
        "command" => RunKind::Command,
        _ => return None,
    })
}

fn run_status_from_str(s: &str) -> Option<crate::run_store::RunStatus> {
    use crate::run_store::RunStatus;
    Some(match s {
        "running" => RunStatus::Running,
        "complete" => RunStatus::Complete,
        "failed" => RunStatus::Failed,
        "timed_out" => RunStatus::TimedOut,
        "cancelled" => RunStatus::Cancelled,
        "incomplete" => RunStatus::Incomplete,
        _ => return None,
    })
}

/// Phase 3: convert a run summary into the wire DTO.
pub fn run_summary_to_dto(
    summary: &crate::run_store::RunSummary,
    workspace_id: Option<&str>,
) -> codegg_protocol::dto::RunSummaryDto {
    codegg_protocol::dto::RunSummaryDto {
        run_id: summary.run_id.as_str().to_string(),
        kind: run_kind_to_str(&summary.kind).to_string(),
        status: run_status_to_str(&summary.status).to_string(),
        started_at_ms: summary.started_at.timestamp_millis(),
        completed_at_ms: summary.completed_at.map(|d| d.timestamp_millis()),
        command: summary.command.clone(),
        workspace_id: workspace_id.map(|s| s.to_string()),
    }
}

/// Phase 3: convert a full run manifest into the wire DTO.
pub fn run_manifest_to_dto(
    manifest: &crate::run_store::RunManifest,
    workspace_id: Option<&str>,
) -> codegg_protocol::dto::RunRecordDto {
    codegg_protocol::dto::RunRecordDto {
        run_id: manifest.run_id.as_str().to_string(),
        kind: run_kind_to_str(&manifest.kind).to_string(),
        status: run_status_to_str(&manifest.status).to_string(),
        started_at_ms: manifest.started_at.timestamp_millis(),
        completed_at_ms: manifest.completed_at.map(|d| d.timestamp_millis()),
        command: manifest.invocation.command.clone(),
        argv: manifest.invocation.argv.clone().unwrap_or_default(),
        backend_family: Some(manifest.backend.family.clone()),
        backend_detail: manifest.backend.detail.clone(),
        workspace_id: workspace_id.map(|s| s.to_string()),
        artifacts: manifest
            .artifacts
            .iter()
            .map(|a| codegg_protocol::dto::RunArtifactSummaryDto {
                artifact_id: a.artifact_id.as_str().to_string(),
                kind: artifact_kind_to_str(&a.kind).to_string(),
                size: a.byte_length,
                sha256: Some(a.sha256.clone()),
            })
            .collect(),
    }
}

fn run_kind_to_str(k: &crate::run_store::RunKind) -> &'static str {
    use crate::run_store::RunKind;
    match k {
        RunKind::RawShell => "raw_shell",
        RunKind::ManagedProcess => "managed_process",
        RunKind::Test => "test",
        RunKind::GitRead => "git_read",
        RunKind::GitMutation => "git_mutation",
        RunKind::Search => "search",
        RunKind::Python => "python",
        RunKind::NativeTool => "native_tool",
        RunKind::Command => "command",
    }
}

fn run_status_to_str(s: &crate::run_store::RunStatus) -> &'static str {
    use crate::run_store::RunStatus;
    match s {
        RunStatus::Running => "running",
        RunStatus::Complete => "complete",
        RunStatus::Failed => "failed",
        RunStatus::TimedOut => "timed_out",
        RunStatus::Cancelled => "cancelled",
        RunStatus::Incomplete => "incomplete",
    }
}

fn artifact_kind_to_str(k: &crate::run_store::ArtifactKind) -> &'static str {
    use crate::run_store::ArtifactKind;
    match k {
        ArtifactKind::Stdout => "stdout",
        ArtifactKind::Stderr => "stderr",
        ArtifactKind::CombinedLog => "combined_log",
        ArtifactKind::CommandSource => "command_source",
        ArtifactKind::TestReport => "test_report",
        ArtifactKind::TestLog => "test_log",
        ArtifactKind::UnifiedDiff => "unified_diff",
        ArtifactKind::ChangedFiles => "changed_files",
        ArtifactKind::Projection => "projection",
        ArtifactKind::RtkProjection => "rtk_projection",
        ArtifactKind::StructuredJson => "structured_json",
        ArtifactKind::PolicyEvidence => "policy_evidence",
    }
}

// ── Phase 4: Durable Jobs and Schedules conversion helpers ───────────

pub fn job_kind_to_str(k: crate::jobs::JobKind) -> &'static str {
    k.as_str()
}

pub fn job_kind_from_str(s: &str) -> crate::jobs::JobKind {
    crate::jobs::JobKind::from_str_lossy(s)
}

pub fn job_priority_to_str(p: crate::jobs::JobPriority) -> &'static str {
    p.as_str()
}

pub fn job_priority_from_str(s: &str) -> crate::jobs::JobPriority {
    crate::jobs::JobPriority::from_str_lossy(s)
}

pub fn job_state_to_str(s: crate::jobs::JobState) -> &'static str {
    s.as_str()
}

pub fn job_state_from_str(s: &str) -> crate::jobs::JobState {
    crate::jobs::JobState::from_str_lossy(s)
}

pub fn attempt_state_to_str(s: crate::jobs::AttemptState) -> &'static str {
    s.as_str()
}

pub fn attempt_state_from_str(s: &str) -> crate::jobs::AttemptState {
    crate::jobs::AttemptState::from_str_lossy(s)
}

pub fn idempotency_to_str(i: crate::jobs::IdempotencyClass) -> &'static str {
    match i {
        crate::jobs::IdempotencyClass::ReadOnly => "read_only",
        crate::jobs::IdempotencyClass::SafeRepeat => "safe_repeat",
        crate::jobs::IdempotencyClass::Conditional => "conditional",
        crate::jobs::IdempotencyClass::NonIdempotent => "non_idempotent",
        crate::jobs::IdempotencyClass::Destructive => "destructive",
    }
}

pub fn idempotency_from_str(s: &str) -> Result<crate::jobs::IdempotencyClass, String> {
    match s {
        "read_only" => Ok(crate::jobs::IdempotencyClass::ReadOnly),
        "safe_repeat" => Ok(crate::jobs::IdempotencyClass::SafeRepeat),
        "conditional" => Ok(crate::jobs::IdempotencyClass::Conditional),
        "non_idempotent" => Ok(crate::jobs::IdempotencyClass::NonIdempotent),
        "destructive" => Ok(crate::jobs::IdempotencyClass::Destructive),
        _ => Err(format!("unknown idempotency class: {s}")),
    }
}

pub fn schedule_state_to_str(s: crate::jobs::ScheduleState) -> &'static str {
    s.as_str()
}

pub fn schedule_state_from_str(s: &str) -> crate::jobs::ScheduleState {
    crate::jobs::ScheduleState::from_str_lossy(s)
}

pub fn overlap_policy_to_str(p: crate::jobs::OverlapPolicy) -> &'static str {
    match p {
        crate::jobs::OverlapPolicy::SkipIfRunning => "skip_if_running",
        crate::jobs::OverlapPolicy::QueueOne => "queue_one",
        crate::jobs::OverlapPolicy::Allow => "allow",
    }
}

pub fn overlap_policy_from_str(s: &str) -> Result<crate::jobs::OverlapPolicy, String> {
    match s {
        "skip_if_running" => Ok(crate::jobs::OverlapPolicy::SkipIfRunning),
        "queue_one" => Ok(crate::jobs::OverlapPolicy::QueueOne),
        "allow" => Ok(crate::jobs::OverlapPolicy::Allow),
        _ => Err(format!("unknown overlap policy: {s}")),
    }
}

pub fn cancel_outcome_to_str(o: crate::jobs::CancelOutcome) -> &'static str {
    match o {
        crate::jobs::CancelOutcome::Cancelled => "cancelled",
        crate::jobs::CancelOutcome::Requested => "requested",
        crate::jobs::CancelOutcome::AlreadyTerminal => "already_terminal",
    }
}

pub fn missed_run_policy_to_str(p: &crate::jobs::MissedRunPolicy) -> serde_json::Value {
    serde_json::to_value(p).unwrap_or_else(|e| {
        tracing::error!(error = %e, "protocol_conversion: MissedRunPolicy serialization failed");
        serde_json::Value::Null
    })
}

pub fn schedule_kind_to_value(k: &crate::jobs::ScheduleKind) -> serde_json::Value {
    serde_json::to_value(k).unwrap_or_else(|e| {
        tracing::error!(error = %e, "protocol_conversion: ScheduleKind serialization failed");
        serde_json::Value::Null
    })
}

pub fn job_source_to_value(s: &crate::jobs::JobSource) -> serde_json::Value {
    serde_json::to_value(s).unwrap_or_else(|e| {
        tracing::error!(error = %e, "protocol_conversion: JobSource serialization failed");
        serde_json::Value::Null
    })
}

pub fn job_payload_to_value(p: &crate::jobs::JobPayload) -> serde_json::Value {
    serde_json::to_value(p).unwrap_or_else(|e| {
        tracing::error!(error = %e, "protocol_conversion: JobPayload serialization failed");
        serde_json::Value::Null
    })
}

pub fn retry_policy_to_value(p: &crate::jobs::RetryPolicy) -> serde_json::Value {
    serde_json::to_value(p).unwrap_or_else(|e| {
        tracing::error!(error = %e, "protocol_conversion: RetryPolicy serialization failed");
        serde_json::Value::Null
    })
}

pub fn job_template_to_value(t: &crate::jobs::schedule::JobTemplate) -> serde_json::Value {
    serde_json::to_value(t).unwrap_or_else(|e| {
        tracing::error!(error = %e, "protocol_conversion: JobTemplate serialization failed");
        serde_json::Value::Null
    })
}

pub fn missed_run_policy_from_value(
    v: &serde_json::Value,
) -> Result<crate::jobs::MissedRunPolicy, String> {
    serde_json::from_value(v.clone()).map_err(|e| format!("invalid missed_run_policy: {e}"))
}

pub fn schedule_kind_from_value(
    v: &serde_json::Value,
) -> Result<crate::jobs::ScheduleKind, String> {
    serde_json::from_value(v.clone()).map_err(|e| format!("invalid schedule kind: {e}"))
}

pub fn job_source_from_value(v: &serde_json::Value) -> Result<crate::jobs::JobSource, String> {
    serde_json::from_value(v.clone()).map_err(|e| format!("invalid job source: {e}"))
}

pub fn job_payload_from_value(v: &serde_json::Value) -> Result<crate::jobs::JobPayload, String> {
    serde_json::from_value(v.clone()).map_err(|e| format!("invalid job payload: {e}"))
}

pub fn retry_policy_from_value(v: &serde_json::Value) -> Result<crate::jobs::RetryPolicy, String> {
    serde_json::from_value(v.clone()).map_err(|e| format!("invalid retry policy: {e}"))
}

pub fn job_template_from_value(
    v: &serde_json::Value,
) -> Result<crate::jobs::schedule::JobTemplate, String> {
    serde_json::from_value(v.clone()).map_err(|e| format!("invalid job template: {e}"))
}

/// DTO → Domain: decode the optional execution target of a job or
/// schedule template.
///
/// An omitted target is the local executor, which is exactly the
/// behavior of every client that predates explicit targeting. A
/// malformed target is a typed refusal and never a silent fallback to
/// local execution: a client that asked for a remote node must not
/// receive a local job instead.
pub fn execution_target_from_dto(
    target: Option<codegg_protocol::dto::ExecutionTargetDto>,
) -> Result<crate::jobs::ExecutionTarget, String> {
    use codegg_protocol::dto::ExecutionTargetDto;
    match target {
        None | Some(ExecutionTargetDto::Local) => Ok(crate::jobs::ExecutionTarget::Local),
        Some(ExecutionTargetDto::EggworkNode { node_id }) => {
            let target = crate::jobs::ExecutionTarget::EggworkNode { node_id };
            target
                .validate()
                .map_err(|reason| format!("invalid execution target: {reason}"))?;
            Ok(target)
        }
        Some(ExecutionTargetDto::Invalid { reason }) => {
            Err(format!("invalid execution target: {reason}"))
        }
    }
}

/// Domain → DTO: convert a `JobSummary` into the wire DTO.
pub fn job_summary_to_dto(
    s: &crate::jobs::store::JobSummary,
) -> codegg_protocol::dto::JobSummaryDto {
    codegg_protocol::dto::JobSummaryDto {
        job_id: s.job_id.as_str().to_string(),
        workspace_id: s.workspace_id.as_str().to_string(),
        session_id: None, // populated by daemon handler from labels/context
        kind: job_kind_to_str(s.kind).to_string(),
        priority: job_priority_to_str(s.priority).to_string(),
        state: job_state_to_str(s.state).to_string(),
        attempt_count: s.attempt_count,
        current_attempt_id: s
            .current_attempt_id
            .as_ref()
            .map(|a| a.as_str().to_string()),
        schedule_id: s.schedule_id.as_ref().map(|sid| sid.as_str().to_string()),
        cancel_requested_at: s.cancel_requested_at.map(|d| d.timestamp_millis()),
        created_at_ms: s.created_at.timestamp_millis(),
        updated_at_ms: s.updated_at.timestamp_millis(),
        labels: std::collections::HashMap::new(), // populated by daemon handler
        target_node_id: s.target_node_id.clone(),
    }
}

/// Domain → DTO: convert a `JobRecord` into the wire DTO.
pub fn job_record_to_dto(r: &crate::jobs::JobRecord) -> codegg_protocol::dto::JobRecordDto {
    codegg_protocol::dto::JobRecordDto {
        job_id: r.job_id.as_str().to_string(),
        workspace_id: r.workspace_id.as_str().to_string(),
        session_id: r.session_id.clone(),
        turn_id: r.turn_id.clone(),
        kind: job_kind_to_str(r.kind).to_string(),
        source: job_source_to_value(&r.source),
        priority: job_priority_to_str(r.priority).to_string(),
        payload: job_payload_to_value(&r.payload),
        state: job_state_to_str(r.state).to_string(),
        current_attempt_id: r
            .current_attempt_id
            .as_ref()
            .map(|a| a.as_str().to_string()),
        attempt_count: r.attempt_count,
        retry_policy: retry_policy_to_value(&r.retry_policy),
        idempotency: idempotency_to_str(r.idempotency).to_string(),
        not_before: r.not_before.map(|d| d.timestamp_millis()),
        deadline: r.deadline.map(|d| d.timestamp_millis()),
        schedule_id: r.schedule_id.as_ref().map(|sid| sid.as_str().to_string()),
        created_at_ms: r.created_at.timestamp_millis(),
        updated_at_ms: r.updated_at.timestamp_millis(),
        terminal_at_ms: r.terminal_at.map(|d| d.timestamp_millis()),
        cancel_requested_at: r.cancel_requested_at.map(|d| d.timestamp_millis()),
        cancel_reason: r.cancel_reason.clone(),
        labels: r.labels.clone(),
        target_node_id: r.target.eggwork_node_id().map(str::to_owned),
    }
}

/// Domain → DTO: convert a `JobAttempt` into the wire DTO.
pub fn job_attempt_to_dto(a: &crate::jobs::JobAttempt) -> codegg_protocol::dto::JobAttemptDto {
    codegg_protocol::dto::JobAttemptDto {
        attempt_id: a.attempt_id.as_str().to_string(),
        job_id: a.job_id.as_str().to_string(),
        sequence: a.sequence,
        state: attempt_state_to_str(a.state).to_string(),
        daemon_generation: a.daemon_generation.as_str().to_string(),
        executor: a.executor.clone(),
        run_id: a.run_id.as_ref().map(|rid| rid.as_str().to_string()),
        heartbeat_at_ms: a.heartbeat_at.map(|d| d.timestamp_millis()),
        started_at_ms: a.started_at.map(|d| d.timestamp_millis()),
        completed_at_ms: a.completed_at.map(|d| d.timestamp_millis()),
        error_message: a.error.as_ref().map(|e| e.message.clone()),
        error_class: a.error.as_ref().map(|e| failure_class_to_str(e.class)),
        created_at_ms: a.created_at.timestamp_millis(),
        updated_at_ms: a.updated_at.timestamp_millis(),
    }
}

/// Domain → DTO: convert a `ScheduleSummary` into the wire DTO.
pub fn schedule_summary_to_dto(
    s: &crate::jobs::ScheduleSummary,
) -> codegg_protocol::dto::ScheduleSummaryDto {
    codegg_protocol::dto::ScheduleSummaryDto {
        schedule_id: s.schedule_id.clone(),
        workspace_id: s.workspace_id.clone(),
        session_id: None, // populated by daemon handler
        kind: schedule_kind_to_value(&s.kind),
        state: schedule_state_to_str(s.state).to_string(),
        overlap_policy: String::new(), // populated by daemon handler from full record
        missed_run_policy: serde_json::Value::Null, // populated by daemon handler
        next_run_at_ms: s.next_run_at.map(|d| d.timestamp_millis()),
        last_occurrence_at_ms: s.last_occurrence_at.map(|d| d.timestamp_millis()),
        created_at_ms: 0, // populated by daemon handler from full record
        updated_at_ms: 0, // populated by daemon handler from full record
    }
}

/// Domain → DTO: convert a `ScheduleRecord` into the wire DTO.
pub fn schedule_record_to_dto(
    r: &crate::jobs::ScheduleRecord,
) -> codegg_protocol::dto::ScheduleRecordDto {
    codegg_protocol::dto::ScheduleRecordDto {
        schedule_id: r.schedule_id.as_str().to_string(),
        workspace_id: r.workspace_id.as_str().to_string(),
        session_id: r.session_id.clone(),
        kind: schedule_kind_to_value(&r.kind),
        job_template: job_template_to_value(&r.job_template),
        state: schedule_state_to_str(r.state).to_string(),
        overlap_policy: overlap_policy_to_str(r.overlap_policy).to_string(),
        missed_run_policy: missed_run_policy_to_str(&r.missed_run_policy),
        next_run_at_ms: r.next_run_at.map(|d| d.timestamp_millis()),
        last_occurrence_at_ms: r.last_occurrence_at.map(|d| d.timestamp_millis()),
        created_at_ms: r.created_at.timestamp_millis(),
        updated_at_ms: r.updated_at.timestamp_millis(),
        target_node_id: r.job_template.target_node_id().map(str::to_owned),
    }
}

/// Domain → DTO: convert a `RecoveryReport` into the wire DTO.
pub fn recovery_report_to_dto(
    r: &crate::jobs::RecoveryReport,
) -> codegg_protocol::dto::RecoveryReportDto {
    codegg_protocol::dto::RecoveryReportDto {
        interrupted_attempts: r.interrupted_attempts,
        requeued_jobs: r.requeued_jobs,
        terminal_jobs: r.terminal_jobs,
        schedules_reconciled: r.schedules_reconciled,
    }
}

/// Domain → DTO: convert a `CancelResult` into the wire DTO.
pub fn cancel_result_to_dto(
    r: &crate::jobs::CancelResult,
) -> codegg_protocol::dto::CancelResultDto {
    codegg_protocol::dto::CancelResultDto {
        job_id: r.job_id.as_str().to_string(),
        outcome: cancel_outcome_to_str(r.state).to_string(),
        terminal: r.terminal,
    }
}

/// DTO → Domain: convert a `JobSubmitDto` into a `NewJob`.
pub fn job_submit_from_dto(
    d: codegg_protocol::dto::JobSubmitDto,
) -> Result<crate::jobs::NewJob, String> {
    let kind = job_kind_from_str(&d.kind);
    if kind == crate::jobs::JobKind::Unsupported {
        return Err(format!("unsupported job kind: {}", d.kind));
    }
    let priority = job_priority_from_str(&d.priority);
    let source = job_source_from_value(&d.source)?;
    let payload = job_payload_from_value(&d.payload)?;
    let idempotency = idempotency_from_str(&d.idempotency)?;
    let retry_policy = crate::jobs::RetryPolicy {
        max_attempts: d.retry_max_attempts.max(1),
        backoff: crate::jobs::BackoffPolicy::None,
        retryable_failures: d
            .retryable_failures
            .iter()
            .filter_map(|s| failure_class_from_str(s))
            .collect(),
    };
    let timeout = d
        .timeout_ms
        .map(|ms| std::time::Duration::from_millis(ms as u64));
    let not_before = d
        .not_before_ms
        .and_then(chrono::DateTime::<chrono::Utc>::from_timestamp_millis);
    let deadline = d
        .deadline_ms
        .and_then(chrono::DateTime::<chrono::Utc>::from_timestamp_millis);
    let schedule_id = d.schedule_id.map(crate::jobs::ScheduleId::new_unchecked);
    let depends_on: Vec<crate::jobs::JobId> = d
        .depends_on
        .into_iter()
        .map(crate::jobs::JobId::new_unchecked)
        .collect();
    let resource_request = crate::jobs::ResourceRequest::for_kind(kind);
    let target = execution_target_from_dto(d.target)?;
    // The remote limit request rides on the job's durable resource request.
    // It is the only channel through which a client may express a physical
    // remote limit; the abstract scheduler tokens beside it are never
    // translated into node limits.
    let mut resource_request = resource_request;
    resource_request.remote = remote_resource_limits_from_dto(d.remote_resources)?;

    Ok(crate::jobs::NewJob {
        workspace_id: crate::workspace::WorkspaceId::new_unchecked(d.workspace_id),
        session_id: d.session_id,
        turn_id: d.turn_id,
        kind,
        source,
        priority,
        payload,
        resource_request,
        timeout,
        retry_policy,
        idempotency,
        not_before,
        deadline,
        schedule_id,
        depends_on,
        parent_job_id: None,
        parent_attempt_id: None,
        parent_call_id: None,
        parent_program_id: None,
        parent_instruction_sequence: None,
        relation_kind: None,
        target,
    })
}

/// DTO → Domain: convert wire remote resource limits into the durable
/// request type.
///
/// The conversion only *decodes*. It refuses a shape it cannot
/// understand, but it does not judge the values: a zero limit, an
/// overflowing limit, a limit above the operator's ceiling, and a
/// downgrade attempt are all policy questions, and the host boundary
/// answers them with one typed vocabulary
/// (`remote_limit_invalid_value`, `remote_limit_exceeds_ceiling`,
/// `remote_limit_downgrade_refused`, `remote_limit_not_configured`).
/// Deciding them here would answer them with the wrong code.
pub fn remote_resource_limits_from_dto(
    d: Option<codegg_protocol::dto::RemoteResourceLimitsDto>,
) -> Result<Option<crate::jobs::RemoteResourceLimits>, String> {
    let Some(d) = d else { return Ok(None) };
    let codegg_protocol::dto::RemoteResourceLimitsDto::Limits {
        memory_bytes,
        cpu_quota_milli_percent,
        pids,
    } = d
    else {
        let codegg_protocol::dto::RemoteResourceLimitsDto::Invalid { reason } = d else {
            unreachable!("remote resource limits decode to exactly two shapes")
        };
        return Err(format!("invalid remote resource limits: {reason}"));
    };
    if memory_bytes.is_none() && cpu_quota_milli_percent.is_none() && pids.is_none() {
        return Ok(None);
    }
    Ok(Some(crate::jobs::RemoteResourceLimits {
        memory_bytes: remote_resource_limit_from_dto(memory_bytes),
        cpu_quota_milli_percent: remote_resource_limit_from_dto(cpu_quota_milli_percent),
        pids: remote_resource_limit_from_dto(pids),
    }))
}

fn remote_resource_limit_from_dto(
    limit: Option<codegg_protocol::dto::RemoteResourceLimitDto>,
) -> Option<crate::jobs::RemoteResourceLimit> {
    limit.map(|limit| crate::jobs::RemoteResourceLimit {
        value: limit.value,
        enforcement: match limit.enforcement {
            codegg_protocol::dto::RemoteLimitEnforcementDto::Required => {
                crate::jobs::RemoteLimitEnforcement::Required
            }
            codegg_protocol::dto::RemoteLimitEnforcementDto::BestEffort => {
                crate::jobs::RemoteLimitEnforcement::BestEffort
            }
        },
    })
}

/// DTO → Domain: convert a `ScheduleCreateDto` into a `ScheduleTemplate`.
pub fn schedule_create_from_dto(
    d: codegg_protocol::dto::ScheduleCreateDto,
) -> Result<crate::jobs::ScheduleTemplate, String> {
    let kind = schedule_kind_from_value(&d.kind)?;
    let job_template = job_template_from_value(&d.job_template)?;
    // The template's target is decoded by the domain type, so a malformed
    // node id (empty, oversized, or carrying characters outside the
    // identifier charset) is a typed refusal here rather than a template
    // that could never be admitted.
    job_template
        .target
        .validate()
        .map_err(|reason| format!("invalid execution target: {reason}"))?;
    let overlap_policy = overlap_policy_from_str(&d.overlap_policy)?;
    let missed_run_policy = missed_run_policy_from_value(&d.missed_run_policy)?;

    Ok(crate::jobs::ScheduleTemplate {
        workspace_id: crate::workspace::WorkspaceId::new_unchecked(d.workspace_id),
        session_id: d.session_id,
        kind,
        job_template,
        overlap_policy,
        missed_run_policy,
        next_run_at: None,
        labels: d.labels,
    })
}

fn failure_class_from_str(s: &str) -> Option<crate::jobs::FailureClass> {
    match s {
        "transient" => Some(crate::jobs::FailureClass::Transient),
        "timeout" => Some(crate::jobs::FailureClass::Timeout),
        "cancelled" => Some(crate::jobs::FailureClass::Cancelled),
        "permission" => Some(crate::jobs::FailureClass::Permission),
        "validation" => Some(crate::jobs::FailureClass::Validation),
        "execution" => Some(crate::jobs::FailureClass::Execution),
        "unknown" => Some(crate::jobs::FailureClass::Unknown),
        _ => None,
    }
}

fn failure_class_to_str(c: crate::jobs::FailureClass) -> String {
    match c {
        crate::jobs::FailureClass::Transient => "transient",
        crate::jobs::FailureClass::Timeout => "timeout",
        crate::jobs::FailureClass::Cancelled => "cancelled",
        crate::jobs::FailureClass::Permission => "permission",
        crate::jobs::FailureClass::Validation => "validation",
        crate::jobs::FailureClass::Execution => "execution",
        crate::jobs::FailureClass::Unknown => "unknown",
    }
    .to_string()
}

// ── Edit checkpoint: checked undo/reapply conversions ────────────────

pub fn checkpoint_summary_to_dto(
    s: &crate::snapshot::checked_restore::CheckpointSummary,
) -> codegg_protocol::dto::EditCheckpointSummaryDto {
    codegg_protocol::dto::EditCheckpointSummaryDto {
        id: s.id.clone(),
        workspace_id: s.workspace_id.clone(),
        session_id: s.session_id.clone(),
        turn_id: s.turn_id.clone(),
        batch_seq: s.batch_seq,
        created_at: s.created_at,
        file_count: s.file_count,
        paths: s.paths.clone(),
        restorable: s.restorable,
    }
}

pub fn checkpoint_to_detail_dto(
    cp: &crate::snapshot::checkpoint::EditCheckpoint,
) -> codegg_protocol::dto::EditCheckpointDetailDto {
    codegg_protocol::dto::EditCheckpointDetailDto {
        id: cp.id.clone(),
        workspace_id: cp.workspace_id.clone(),
        session_id: cp.session_id.clone(),
        turn_id: cp.turn_id.clone(),
        batch_seq: cp.batch_seq,
        created_at: cp.created_at,
        files: cp
            .files
            .iter()
            .map(|f| codegg_protocol::dto::EditCheckpointFileSummaryDto {
                path: f.path.clone(),
                pre_present: !f.pre.is_absent(),
                post_present: !f.post.is_absent(),
            })
            .collect(),
    }
}

pub fn checked_restore_outcome_to_dto(
    outcome: &crate::snapshot::checked_restore::CheckedRestoreOutcome,
) -> codegg_protocol::dto::EditRestoreResultDto {
    use crate::snapshot::checked_restore::CheckedRestoreOutcome as O;
    match outcome {
        O::Applied {
            checkpoint_id,
            workspace_id,
            session_id,
            direction,
            restored_paths,
        } => codegg_protocol::dto::EditRestoreResultDto::Applied {
            checkpoint_id: checkpoint_id.clone(),
            workspace_id: workspace_id.clone(),
            session_id: session_id.clone(),
            direction: direction.to_string(),
            restored_paths: restored_paths.clone(),
        },
        O::Conflict {
            checkpoint_id,
            workspace_id,
            direction,
            stale_paths,
        } => codegg_protocol::dto::EditRestoreResultDto::Conflict {
            checkpoint_id: checkpoint_id.clone(),
            workspace_id: workspace_id.clone(),
            direction: direction.to_string(),
            stale_paths: stale_paths.clone(),
        },
        O::NotFound { checkpoint_id } => codegg_protocol::dto::EditRestoreResultDto::NotFound {
            checkpoint_id: checkpoint_id.clone(),
        },
        O::WrongWorkspace {
            checkpoint_id,
            expected_workspace,
            actual_workspace,
        } => codegg_protocol::dto::EditRestoreResultDto::WrongWorkspace {
            checkpoint_id: checkpoint_id.clone(),
            expected_workspace: expected_workspace.clone(),
            actual_workspace: actual_workspace.clone(),
        },
        O::WrongSession {
            checkpoint_id,
            expected_session,
            actual_session,
        } => codegg_protocol::dto::EditRestoreResultDto::WrongSession {
            checkpoint_id: checkpoint_id.clone(),
            expected_session: expected_session.clone(),
            actual_session: actual_session.clone(),
        },
        O::PathValidationFailed {
            checkpoint_id,
            invalid_paths,
            reason,
        } => codegg_protocol::dto::EditRestoreResultDto::PathValidationFailed {
            checkpoint_id: checkpoint_id.clone(),
            invalid_paths: invalid_paths.clone(),
            reason: reason.clone(),
        },
        O::PermissionDenied {
            checkpoint_id,
            denied_paths,
            reason,
        } => codegg_protocol::dto::EditRestoreResultDto::PermissionDenied {
            checkpoint_id: checkpoint_id.clone(),
            denied_paths: denied_paths.clone(),
            reason: reason.clone(),
        },
        O::PartialFailure {
            checkpoint_id,
            workspace_id,
            direction,
            applied_paths,
            failed_paths,
            error,
        } => codegg_protocol::dto::EditRestoreResultDto::PartialFailure {
            checkpoint_id: checkpoint_id.clone(),
            workspace_id: workspace_id.clone(),
            direction: direction.to_string(),
            applied_paths: applied_paths.clone(),
            failed_paths: failed_paths.clone(),
            error: error.clone(),
        },
        O::Unsupported {
            checkpoint_id,
            reason,
        } => codegg_protocol::dto::EditRestoreResultDto::Unsupported {
            checkpoint_id: checkpoint_id.clone(),
            reason: reason.clone(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::message::{Message, MessageData, PartData, PartInfo, ToolStatus};

    /// A message whose single part is a tool call, with part and tool-call ids
    /// deliberately different so a collapse is visible.
    fn tool_call_message() -> Message {
        Message {
            id: "m1".to_string(),
            session_id: "s".to_string(),
            time_created: 1,
            time_updated: 2,
            data: MessageData {
                id: "m1".to_string(),
                session_id: "s".to_string(),
                message_id: "m1".to_string(),
                parts: vec![PartInfo {
                    id: "m1_0".to_string(),
                    session_id: "s".to_string(),
                    message_id: "m1".to_string(),
                    data: PartData::ToolCall {
                        id: "call_1".to_string(),
                        name: "read".to_string(),
                        input: serde_json::json!({}),
                        output: None,
                        status: ToolStatus::Pending,
                    },
                }],
                role: None,
            },
        }
    }

    /// The round trip the `dto::PartInfo` doc comment claims and that nothing
    /// exercised: `message_to_dto` must accept a message containing a tool
    /// call and preserve both ids, in both directions.
    #[test]
    fn message_to_dto_accepts_a_tool_call_and_preserves_both_ids() {
        let dto = message_to_dto(tool_call_message()).expect("message_to_dto for a tool call");
        assert_eq!(dto.id, "m1");
        assert_eq!(dto.data.parts.len(), 1);
        let part = &dto.data.parts[0];
        assert_eq!(part.id, "m1_0");
        assert_eq!(part.message_id, "m1");
        match &part.data {
            codegg_protocol::dto::PartData::ToolCall { id, name, .. } => {
                assert_eq!(id, "call_1", "the tool-call id must survive the bridge");
                assert_eq!(name, "read");
            }
            other => panic!("expected a tool-call part, got {other:?}"),
        }

        let back = dto_to_message(dto).expect("dto_to_message for a tool call");
        assert_eq!(back.data.parts.len(), 1);
        assert_eq!(back.data.parts[0].id, "m1_0");
        match &back.data.parts[0].data {
            PartData::ToolCall { id, .. } => {
                assert_eq!(id, "call_1", "the tool-call id must survive the return leg");
            }
            other => panic!("expected a tool-call part, got {other:?}"),
        }
    }

    /// `dto::PartInfo`'s doc comment says the two types are kept in step by the
    /// JSON round trip. This pins that claim for both shapes that exist:
    /// canonical rows, and rows written before `toolCallID` existed.
    #[test]
    fn both_crates_decode_the_same_tool_call_part_json() {
        const CANONICAL: &str = r#"{"id":"m1_0","sessionID":"s","messageID":"m1",
            "type":"tool_call","toolCallID":"call_1","name":"read","input":{},
            "output":null,"status":"pending"}"#;
        const PRE_RENAME: &str = r#"{"id":"call_1","sessionID":"s","messageID":"m1",
            "type":"tool_call","name":"read","input":{},"output":null,
            "status":"pending"}"#;

        for (label, json) in [("canonical", CANONICAL), ("pre-rename", PRE_RENAME)] {
            let domain: PartInfo = serde_json::from_str(json)
                .unwrap_or_else(|error| panic!("{label}: domain decode failed: {error}"));
            let wire: codegg_protocol::dto::PartInfo = serde_json::from_str(json)
                .unwrap_or_else(|error| panic!("{label}: dto decode failed: {error}"));
            assert_eq!(domain.id, wire.id, "{label}: part id");
            assert_eq!(domain.session_id, wire.session_id, "{label}: session id");
            assert_eq!(domain.message_id, wire.message_id, "{label}: message id");
            match (&domain.data, &wire.data) {
                (
                    PartData::ToolCall {
                        id: domain_call,
                        status: domain_status,
                        ..
                    },
                    codegg_protocol::dto::PartData::ToolCall {
                        id: wire_call,
                        status: wire_status,
                        ..
                    },
                ) => {
                    assert_eq!(domain_call, wire_call, "{label}: tool-call id");
                    // Distinct Rust types on each side; the contract is that
                    // they agree on the wire spelling.
                    assert_eq!(
                        serde_json::to_value(domain_status).expect("serialize domain status"),
                        serde_json::to_value(wire_status).expect("serialize dto status"),
                        "{label}: tool status"
                    );
                }
                other => panic!("{label}: expected two tool-call parts, got {other:?}"),
            }
        }
    }
}
