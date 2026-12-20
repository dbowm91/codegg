use codegg_protocol::core::CoreEvent;
use codegg_protocol::projection::dto::VisibilityClass;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SafePublicationClass {
    Safe,
    Internal,
    ClientLocal,
    Sensitive,
}

pub fn classify(event: &CoreEvent) -> SafePublicationClass {
    match event {
        // The prompt-queue projection carries **user prompt
        // text**, so it is `ClientLocal`, never `Safe`.
        //
        // `Safe` would be a real widening. The `UserPromptQueueList` *request*
        // path is gated by a descriptor that requires `session.read`, but this
        // event arrives through `event_log.publish`, which feeds the projection
        // sink as well as the frontend stream — so marking it `Safe` would put a
        // user's queued prompt text into the durable projection store behind a
        // check the request path never ran. `ClientLocal` reaches the session's
        // own frontend event stream, which is where delivery's push has to land,
        // and is denied at the projection disclosure boundary.
        CoreEvent::UserPromptQueue { .. } => SafePublicationClass::ClientLocal,
        CoreEvent::TurnStarted { .. } => SafePublicationClass::Safe,
        CoreEvent::TurnTextDelta { .. } => SafePublicationClass::Safe,
        CoreEvent::ToolStarted { .. } => SafePublicationClass::Safe,
        CoreEvent::ToolCompleted { .. } => SafePublicationClass::Safe,
        CoreEvent::PermissionPending { .. } => SafePublicationClass::Safe,
        CoreEvent::TurnCompleted { .. } => SafePublicationClass::Safe,
        CoreEvent::TurnFailed { .. } => SafePublicationClass::Safe,
        CoreEvent::SubagentStarted { .. } => SafePublicationClass::Safe,
        CoreEvent::SubagentProgress { .. } => SafePublicationClass::Safe,
        CoreEvent::SubagentCompleted { .. } => SafePublicationClass::Safe,
        CoreEvent::SubagentFailed { .. } => SafePublicationClass::Safe,
        CoreEvent::AgentRunUpserted { .. } => SafePublicationClass::Safe,
        CoreEvent::AgentRunProgress { .. } => SafePublicationClass::Safe,
        CoreEvent::AgentRunTerminal { .. } => SafePublicationClass::Safe,
        CoreEvent::AgentRunControlUpdated { .. } => SafePublicationClass::Safe,
        // The transcript-advanced hint carries a run id, a committed
        // ordinal, and a flag. No text, no tool arguments, no reasoning, no
        // credentials — so it is classified like the rest of the run
        // family. The transcript *body* still crosses only through the
        // authorized page read, never through this event.
        CoreEvent::AgentRunTranscriptAdvanced { .. } => SafePublicationClass::Safe,
        CoreEvent::WorktreeUpserted { .. } => SafePublicationClass::Safe,
        CoreEvent::AgentRunGroupUpserted { .. } => SafePublicationClass::Safe,
        CoreEvent::FileChanged { .. } => SafePublicationClass::Safe,
        CoreEvent::RunStarted { .. } => SafePublicationClass::Safe,
        CoreEvent::RunProgress { .. } => SafePublicationClass::Safe,
        CoreEvent::RunArtifactCreated { .. } => SafePublicationClass::Safe,
        CoreEvent::RunCompleted { .. } => SafePublicationClass::Safe,
        CoreEvent::RunDenied { .. } => SafePublicationClass::Safe,
        CoreEvent::TestRunStarted { .. } => SafePublicationClass::Safe,
        CoreEvent::TestRunProgress { .. } => SafePublicationClass::Safe,
        CoreEvent::TestRunCompleted { .. } => SafePublicationClass::Safe,
        CoreEvent::JobCreated { .. } => SafePublicationClass::Safe,
        CoreEvent::JobStarted { .. } => SafePublicationClass::Safe,
        CoreEvent::JobCompleted { .. } => SafePublicationClass::Safe,
        CoreEvent::JobFailed { .. } => SafePublicationClass::Safe,
        CoreEvent::AssetRefreshCompleted { .. } => SafePublicationClass::Safe,
        CoreEvent::SessionUpdated { .. } => SafePublicationClass::Safe,
        CoreEvent::ModelSelected { .. } => SafePublicationClass::Safe,
        CoreEvent::AgentSelected { .. } => SafePublicationClass::Safe,
        CoreEvent::HumanShellRunUpserted { .. } => SafePublicationClass::Safe,
        CoreEvent::ToolContractsUpdated { .. } => SafePublicationClass::Safe,
        CoreEvent::PluginCatalogueUpdated { .. } => SafePublicationClass::Safe,
        // The daemon owns the plan, so the published plan is
        // the daemon's own state.
        CoreEvent::WorkPlanUpdated { .. } => SafePublicationClass::Safe,
        CoreEvent::ProjectRegistered { .. } => SafePublicationClass::Safe,
        CoreEvent::ProjectRestored { .. } => SafePublicationClass::Safe,
        CoreEvent::ProjectDeleted { .. } => SafePublicationClass::Safe,
        CoreEvent::ProjectUpdated { .. } => SafePublicationClass::Safe,
        // Diagnostics carry source messages, code, and snippets, so
        // publishing them `Safe` is only correct because they are gated at
        // `file.read` rather than the generic projection stream's
        // `Opaque + project.observe`. That gate lives on
        // `CoreRequest::LspDiagnosticsSubscribe`, which is a dedicated
        // request precisely because the generic subscribe cannot express a
        // `file.read` requirement.
        //
        // If that subscribe variant were ever removed or re-pointed at the
        // generic gate, this class would become a disclosure regression. The
        // coupling is deliberate and worth stating rather than leaving as a
        // coincidence.
        CoreEvent::LspDiagnosticsUpdated { .. } => SafePublicationClass::Safe,
        CoreEvent::TurnReasoningDelta { .. } => SafePublicationClass::Internal,
        CoreEvent::ConnectionRotated { .. } => SafePublicationClass::Sensitive,
        CoreEvent::ConnectionStateChanged { .. } => SafePublicationClass::Sensitive,
        CoreEvent::Error { .. } => SafePublicationClass::Safe,
        CoreEvent::SnapshotSession { .. } => SafePublicationClass::Safe,
        CoreEvent::SnapshotWorkspace { .. } => SafePublicationClass::Safe,
        CoreEvent::SnapshotModels { .. } => SafePublicationClass::Safe,
        CoreEvent::ProjectArchived { .. } => SafePublicationClass::Safe,
        CoreEvent::ProjectHealthChanged { .. } => SafePublicationClass::Safe,
        // Remote host status is live runtime state (ids plus stable status
        // tokens only). It is delivered live and never persisted as history.
        CoreEvent::RemoteHostStatusChanged { .. } => SafePublicationClass::Internal,
        CoreEvent::RemoteHostRemoved { .. } => SafePublicationClass::Internal,
        CoreEvent::PluginUiEffect { .. } => SafePublicationClass::Internal,
        CoreEvent::JobQueued { .. } => SafePublicationClass::Safe,
        CoreEvent::JobBlocked { .. } => SafePublicationClass::Safe,
        CoreEvent::JobAttemptCreated { .. } => SafePublicationClass::Safe,
        CoreEvent::JobProgress { .. } => SafePublicationClass::Safe,
        CoreEvent::JobCancelRequested { .. } => SafePublicationClass::Safe,
        CoreEvent::JobCancelled { .. } => SafePublicationClass::Safe,
        CoreEvent::JobTimedOut { .. } => SafePublicationClass::Safe,
        CoreEvent::JobInterrupted { .. } => SafePublicationClass::Safe,
        CoreEvent::JobRetried { .. } => SafePublicationClass::Safe,
        CoreEvent::ScheduleCreated { .. } => SafePublicationClass::Safe,
        CoreEvent::ScheduleOccurrenceQueued { .. } => SafePublicationClass::Safe,
        CoreEvent::ScheduleSkipped { .. } => SafePublicationClass::Safe,
        CoreEvent::SchedulePaused { .. } => SafePublicationClass::Safe,
        CoreEvent::ScheduleResumed { .. } => SafePublicationClass::Safe,
        CoreEvent::ScheduleDeleted { .. } => SafePublicationClass::Safe,
        CoreEvent::RunPinned { .. } => SafePublicationClass::Safe,
        CoreEvent::ContextPromotionChanged { .. } => SafePublicationClass::Safe,
        CoreEvent::RunRerunLinked { .. } => SafePublicationClass::Safe,
        CoreEvent::RunProjectionReady { .. } => SafePublicationClass::Safe,
        CoreEvent::ProjectionStreamEvent { .. } => SafePublicationClass::Internal,
        CoreEvent::ToolProgramCompleted { .. } => SafePublicationClass::Safe,
        CoreEvent::ToolProgramFailed { .. } => SafePublicationClass::Safe,
        CoreEvent::ToolProgramUpdated { .. } => SafePublicationClass::Safe,
        CoreEvent::QuestionPending { .. } => SafePublicationClass::Safe,
        CoreEvent::ConvergenceUpserted { .. } => SafePublicationClass::Safe,
        // Terminal-state notice carries only the handle plus exit
        // code/signal. No output bytes, no secrets: safe to publish.
        CoreEvent::InteractiveProcessExited { .. } => SafePublicationClass::Safe,
        // Update carries only the project id, no
        // collaborator detail. Receivers re-fetch through the authorized
        // snapshot path; the event itself never leaks membership.
        CoreEvent::PresenceUpdated { .. } => SafePublicationClass::Safe,
        // Committed/edited events carry the
        // secret-redacted message to project subscribers (the daemon
        // publishes per-project and receivers re-fetch through the
        // authorized history/sync path on doubt). Redacted/composing
        // hints carry identity and revision only, never content.
        CoreEvent::ChatMessageCommitted { .. } => SafePublicationClass::Safe,
        CoreEvent::ChatMessageEdited { .. } => SafePublicationClass::Safe,
        CoreEvent::ChatMessageRedacted { .. } => SafePublicationClass::Safe,
        CoreEvent::ChatComposingUpdated { .. } => SafePublicationClass::Safe,
        // Action hint carries the bounded action
        // projection (ids/kind/title/status only) to project
        // subscribers; prompts stay in the canonical job store.
        CoreEvent::ChatActionUpdated { .. } => SafePublicationClass::Safe,
        // Policy hint carries
        // project/channel ids and the new revision only. Receivers
        // re-fetch through the authorized policy get/list path; the
        // event itself never carries override content.
        CoreEvent::ChatPolicyChanged { .. } => SafePublicationClass::Safe,
        // Membership/principal/token
        // hints carry ids and the new revision only. Receivers re-fetch
        // through the authorized list path; the events never carry
        // token digests, plaintext, display names, or chat content.
        CoreEvent::TeamMembershipChanged { .. } => SafePublicationClass::Safe,
        CoreEvent::TeamPrincipalChanged { .. } => SafePublicationClass::Safe,
        CoreEvent::TeamTokenChanged { .. } => SafePublicationClass::Safe,
        // Change hints carry identity, change kind,
        // and revision only. Receivers re-fetch through the authorized
        // get/list path; the event itself never carries prompt bodies,
        // secrets, or reasoning.
        CoreEvent::WorkOrderChanged { .. } => SafePublicationClass::Safe,
        CoreEvent::WorkOrderLaneChanged { .. } => SafePublicationClass::Safe,
        // Occurrence hints carry identity, change kind,
        // and state only (never prompt bodies, secrets, or reasoning).
        CoreEvent::WorkOrderOccurrenceChanged { .. } => SafePublicationClass::Safe,
        // Trigger hints carry trigger identity, change
        // kind, and effective status only (never secrets or verifiers).
        CoreEvent::WorkOrderTriggerChanged { .. } => SafePublicationClass::Safe,
        // Control hints carry
        // session/turn/controller ids, revision, and the action only.
        // Receivers re-fetch through the authorized control get path;
        // the events never carry credentials or device secrets.
        CoreEvent::SessionControlChanged { .. } => SafePublicationClass::Safe,
        CoreEvent::SessionControlRequested { .. } => SafePublicationClass::Safe,
        // Todo snapshot hints carry the session id, a monotonic revision, and
        // the list itself. That list is task text the user authored through
        // the tool surface and already reads back through the authorized
        // todo path, so it is classified Safe rather than Internal.
        CoreEvent::TodoListUpdated { .. } => SafePublicationClass::Safe,
        // Durable background completion hint carries identity, kind,
        // terminal status, and a bounded redacted summary only. Receivers
        // re-fetch the full notice through the authorized job/watch path
        // on doubt; the event itself never carries stdout, credentials,
        // raw CI logs, or remote instructions.
        CoreEvent::BackgroundJobCompleted { .. } => SafePublicationClass::Safe,
        // Attention notifications carry identity, class and a bounded label
        // only, and are delivered live over raw transport — never projected.
        CoreEvent::AttentionNotification { .. } => SafePublicationClass::Internal,
    }
}

pub fn visibility_for_class(class: SafePublicationClass) -> VisibilityClass {
    match class {
        SafePublicationClass::Safe => VisibilityClass::Public,
        SafePublicationClass::Internal => VisibilityClass::Internal,
        SafePublicationClass::ClientLocal => VisibilityClass::ClientLocal,
        SafePublicationClass::Sensitive => VisibilityClass::Sensitive,
    }
}

pub fn is_persistent(class: SafePublicationClass) -> bool {
    matches!(class, SafePublicationClass::Safe)
}

pub fn has_safe_origin(event: &CoreEvent) -> bool {
    match event {
        CoreEvent::TurnStarted { session_id, .. } => !session_id.is_empty(),
        CoreEvent::TurnTextDelta { session_id, .. } => !session_id.is_empty(),
        CoreEvent::ToolStarted { session_id, .. } => !session_id.is_empty(),
        CoreEvent::ToolCompleted { session_id, .. } => !session_id.is_empty(),
        CoreEvent::PermissionPending { session_id, .. } => !session_id.is_empty(),
        CoreEvent::TurnCompleted { session_id, .. } => !session_id.is_empty(),
        CoreEvent::TurnFailed { session_id, .. } => !session_id.is_empty(),
        CoreEvent::SubagentStarted { session_id, .. } => !session_id.is_empty(),
        CoreEvent::SubagentProgress { session_id, .. } => !session_id.is_empty(),
        CoreEvent::SubagentCompleted { session_id, .. } => !session_id.is_empty(),
        CoreEvent::SubagentFailed { session_id, .. } => !session_id.is_empty(),
        CoreEvent::AgentRunUpserted { session_id, .. } => !session_id.is_empty(),
        CoreEvent::AgentRunProgress { session_id, .. } => !session_id.is_empty(),
        CoreEvent::AgentRunTerminal { session_id, .. } => !session_id.is_empty(),
        CoreEvent::AgentRunControlUpdated { session_id, .. } => !session_id.is_empty(),
        CoreEvent::AgentRunTranscriptAdvanced { session_id, .. } => !session_id.is_empty(),
        CoreEvent::WorktreeUpserted { session_id, .. } => !session_id.is_empty(),
        CoreEvent::AgentRunGroupUpserted { session_id, .. } => !session_id.is_empty(),
        CoreEvent::RunStarted { session_id, .. } => !session_id.is_empty(),
        CoreEvent::RunProgress { session_id, .. } => !session_id.is_empty(),
        CoreEvent::RunArtifactCreated { session_id, .. } => !session_id.is_empty(),
        CoreEvent::RunCompleted { session_id, .. } => !session_id.is_empty(),
        CoreEvent::RunDenied { session_id, .. } => !session_id.is_empty(),
        CoreEvent::TestRunStarted { session_id, .. } => !session_id.is_empty(),
        CoreEvent::TestRunProgress { session_id, .. } => !session_id.is_empty(),
        CoreEvent::TestRunCompleted { session_id, .. } => !session_id.is_empty(),
        CoreEvent::RunRerunLinked { session_id, .. } => !session_id.is_empty(),
        CoreEvent::SessionUpdated { session_id, .. } => !session_id.is_empty(),
        CoreEvent::ModelSelected { session_id, .. } => !session_id.is_empty(),
        CoreEvent::AgentSelected { session_id, .. } => !session_id.is_empty(),
        CoreEvent::HumanShellRunUpserted { session_id, .. } => !session_id.is_empty(),
        CoreEvent::ToolContractsUpdated { session_id, .. } => !session_id.is_empty(),
        CoreEvent::PluginCatalogueUpdated { session_id, .. } => !session_id.is_empty(),
        CoreEvent::WorkPlanUpdated { session_id, .. } => !session_id.is_empty(),
        CoreEvent::FileChanged { .. } => true,
        CoreEvent::JobCreated { session_id, .. } => session_id.is_some(),
        CoreEvent::ToolProgramCompleted { session_id, .. } => session_id.is_some(),
        CoreEvent::ToolProgramFailed { session_id, .. } => session_id.is_some(),
        CoreEvent::ToolProgramUpdated { session_id, .. } => session_id.is_some(),
        CoreEvent::ConvergenceUpserted { session_id, .. } => !session_id.is_empty(),
        CoreEvent::SessionControlChanged { session_id, .. } => !session_id.is_empty(),
        CoreEvent::SessionControlRequested { session_id, .. } => !session_id.is_empty(),
        CoreEvent::BackgroundJobCompleted { session_id, .. } => !session_id.is_empty(),
        CoreEvent::AttentionNotification { session_id, .. } => !session_id.is_empty(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_core_event_variants_classified() {
        let events = vec![
            CoreEvent::TurnStarted {
                session_id: "s".into(),
                turn_id: "t".into(),
            },
            CoreEvent::TurnTextDelta {
                session_id: "s".into(),
                turn_id: "t".into(),
                delta: "x".into(),
            },
            CoreEvent::TurnReasoningDelta {
                session_id: "s".into(),
                turn_id: "t".into(),
                delta: "r".into(),
            },
            CoreEvent::ToolStarted {
                session_id: "s".into(),
                turn_id: None,
                tool_name: "bash".into(),
                tool_id: "t1".into(),
                arguments: "{}".into(),
            },
            CoreEvent::ToolCompleted {
                session_id: "s".into(),
                turn_id: None,
                tool_id: "t1".into(),
                output: "ok".into(),
                success: true,
            },
            CoreEvent::PermissionPending {
                id: "p1".into(),
                session_id: "s".into(),
                turn_id: None,
                tool: "bash".into(),
                path: None,
            },
            CoreEvent::TurnCompleted {
                input_tokens: None,
                output_tokens: None,
                cached_tokens: None,
                reasoning_tokens: None,
                provider_allowance_micros: None,
                context_limit: None,
                session_id: "s".into(),
                turn_id: "t".into(),
                stop_reason: "end_turn".into(),
            },
            CoreEvent::TurnFailed {
                session_id: "s".into(),
                turn_id: None,
                message: "err".into(),
                category: None,
                usage: None,
            },
            CoreEvent::SubagentStarted {
                session_id: "s".into(),
                child_instance_id: String::new(),
                originating_turn_id: None,
                task_id: 1,
                agent: "a".into(),
                description: "d".into(),
                display_name: Some("Sally".into()),
                profile: Some("Reconnaissance generalist.".into()),
                usefulness: Some("Useful for broad recon.".into()),
                run_id: None,
            },
            CoreEvent::SubagentProgress {
                session_id: "s".into(),
                child_instance_id: String::new(),
                task_id: 1,
                agent: "a".into(),
                message: "m".into(),
            },
            CoreEvent::SubagentCompleted {
                session_id: "s".into(),
                child_instance_id: String::new(),
                task_id: 1,
                agent: "a".into(),
                result_summary: "r".into(),
            },
            CoreEvent::SubagentFailed {
                session_id: "s".into(),
                child_instance_id: String::new(),
                task_id: 1,
                agent: "a".into(),
                error: "e".into(),
            },
            CoreEvent::FileChanged {
                path: "f".into(),
                action: "modified".into(),
                workspace_id: None,
            },
            CoreEvent::RunStarted {
                session_id: "s".into(),
                run_id: "r".into(),
                kind: "test".into(),
                command: "cargo test".into(),
            },
            CoreEvent::RunProgress {
                session_id: "s".into(),
                run_id: "r".into(),
                message: "m".into(),
            },
            CoreEvent::RunArtifactCreated {
                session_id: "s".into(),
                run_id: "r".into(),
                artifact_id: "a".into(),
                kind: "log".into(),
                byte_length: 100,
            },
            CoreEvent::RunCompleted {
                session_id: "s".into(),
                run_id: "r".into(),
                status: "ok".into(),
                summary: "s".into(),
            },
            CoreEvent::RunDenied {
                session_id: "s".into(),
                run_id: "r".into(),
                reason: "denied".into(),
            },
            CoreEvent::TestRunStarted {
                session_id: "s".into(),
                job_id: "j".into(),
                command: "cargo test".into(),
                cwd: "/tmp".into(),
            },
            CoreEvent::TestRunProgress {
                session_id: "s".into(),
                job_id: "j".into(),
                message: "m".into(),
            },
            CoreEvent::TestRunCompleted {
                session_id: "s".into(),
                job_id: "j".into(),
                status: "ok".into(),
                summary: "s".into(),
                log_dir: None,
            },
            CoreEvent::JobCreated {
                job_id: "j".into(),
                workspace_id: "w".into(),
                kind: "test".into(),
                session_id: Some("s".into()),
                turn_id: None,
            },
            CoreEvent::JobStarted {
                job_id: "j".into(),
                attempt_id: "a".into(),
                session_id: Some("s".into()),
                workspace_id: Some("w".into()),
                kind: Some("test".into()),
            },
            CoreEvent::JobCompleted {
                job_id: "j".into(),
                attempt_id: "a".into(),
                session_id: Some("s".into()),
                workspace_id: Some("w".into()),
                kind: Some("test".into()),
            },
            CoreEvent::JobFailed {
                job_id: "j".into(),
                attempt_id: "a".into(),
                error_class: "e".into(),
                message: "m".into(),
                session_id: Some("s".into()),
                workspace_id: Some("w".into()),
                kind: Some("test".into()),
            },
            CoreEvent::AssetRefreshCompleted {
                report: codegg_protocol::core::AssetRefreshReportDto {
                    scope: codegg_protocol::core::AssetRefreshScopeDto {
                        project_id: "p".into(),
                        workspace_id: "w".into(),
                    },
                    reason: codegg_protocol::core::AssetRefreshReasonDto::Manual,
                    outcome: codegg_protocol::core::AssetRefreshOutcomeDto::Published,
                    generation: None,
                    previous_generation: None,
                    fingerprint: None,
                    added: vec![],
                    removed: vec![],
                    changed: vec![],
                    shadowed: vec![],
                    invalid: vec![],
                    retained: vec![],
                    diagnostics: vec![],
                    coalesced: false,
                    completed_at_ms: 0,
                },
            },
            CoreEvent::SessionUpdated {
                session_id: "s".into(),
                title: None,
                summary: None,
            },
            CoreEvent::ProjectRegistered {
                project_id: "p".into(),
                project: codegg_protocol::dto::ProjectSummaryDto {
                    project_id: "p".into(),
                    display_name: "p".into(),
                    lifecycle: "active".into(),
                    description: None,
                    tags: vec![],
                    time_last_opened_at: None,
                    registration_source: "test".into(),
                    archived_at: None,
                    created_at: 0,
                    updated_at: 0,
                },
            },
            CoreEvent::ProjectRestored {
                project_id: "p".into(),
                project: codegg_protocol::dto::ProjectSummaryDto {
                    project_id: "p".into(),
                    display_name: "p".into(),
                    lifecycle: "active".into(),
                    description: None,
                    tags: vec![],
                    time_last_opened_at: None,
                    registration_source: "test".into(),
                    archived_at: None,
                    created_at: 0,
                    updated_at: 0,
                },
            },
            CoreEvent::ConnectionRotated {
                connection_id: "c".into(),
                new_revision: 2,
                catalog_revision: None,
                actor_seam: "test".into(),
            },
            CoreEvent::ConnectionStateChanged {
                connection_id: "c".into(),
                old_state: "active".into(),
                new_state: "disabled".into(),
                actor_seam: "test".into(),
                at: 0,
            },
            CoreEvent::Error {
                code: "e".into(),
                message: "m".into(),
            },
            CoreEvent::SnapshotSession {
                session_id: "s".into(),
            },
            CoreEvent::SnapshotWorkspace {
                project_dir: "/tmp".into(),
            },
            CoreEvent::SnapshotModels {
                current_model: None,
                models: vec![],
            },
            CoreEvent::ProjectArchived {
                project_id: "p".into(),
                project: codegg_protocol::dto::ProjectSummaryDto {
                    project_id: "p".into(),
                    display_name: "p".into(),
                    lifecycle: "archived".into(),
                    description: None,
                    tags: vec![],
                    time_last_opened_at: None,
                    registration_source: "test".into(),
                    archived_at: None,
                    created_at: 0,
                    updated_at: 0,
                },
            },
            CoreEvent::ProjectHealthChanged {
                project_id: "p".into(),
                workspace_id: "w".into(),
                health: codegg_protocol::dto::ProjectHealthDto {
                    project_id: "p".into(),
                    workspace_id: "w".into(),
                    overall: "available".into(),
                    catalog: codegg_protocol::dto::ProjectHealthLayerDto {
                        state: "ok".into(),
                        code: None,
                        message: None,
                    },
                    workspace: codegg_protocol::dto::ProjectHealthLayerDto {
                        state: "ok".into(),
                        code: None,
                        message: None,
                    },
                    assets: codegg_protocol::dto::ProjectHealthLayerDto {
                        state: "ok".into(),
                        code: None,
                        message: None,
                    },
                    services: codegg_protocol::dto::ProjectHealthLayerDto {
                        state: "ok".into(),
                        code: None,
                        message: None,
                    },
                    diagnostics: vec![],
                    durable: None,
                },
            },
            CoreEvent::QuestionPending {
                id: "q".into(),
                session_id: "s".into(),
                turn_id: None,
                questions: serde_json::json!({"header":"h","prompt":"p"}),
            },
            CoreEvent::JobQueued {
                job_id: "j".into(),
                workspace_id: "w".into(),
            },
            CoreEvent::JobBlocked {
                job_id: "j".into(),
                workspace_id: "w".into(),
            },
            CoreEvent::JobAttemptCreated {
                job_id: "j".into(),
                attempt_id: "a".into(),
                sequence: 1,
                daemon_generation: "g".into(),
            },
            CoreEvent::JobProgress {
                job_id: "j".into(),
                attempt_id: "a".into(),
                message: "m".into(),
            },
            CoreEvent::JobCancelRequested {
                job_id: "j".into(),
                reason: "r".into(),
            },
            CoreEvent::JobCancelled {
                job_id: "j".into(),
                attempt_id: "a".into(),
            },
            CoreEvent::JobTimedOut {
                job_id: "j".into(),
                attempt_id: "a".into(),
            },
            CoreEvent::JobInterrupted {
                job_id: "j".into(),
                attempt_id: "a".into(),
                recovery_generation: "g".into(),
            },
            CoreEvent::JobRetried {
                job_id: "j".into(),
                new_attempt_id: "a2".into(),
                prior_attempt_id: "a1".into(),
            },
            CoreEvent::ScheduleCreated {
                schedule_id: "sch".into(),
                workspace_id: "w".into(),
                kind_summary: "k".into(),
            },
            CoreEvent::ScheduleOccurrenceQueued {
                schedule_id: "sch".into(),
                scheduled_for_ms: 0,
                job_id: "j".into(),
            },
            CoreEvent::ScheduleSkipped {
                schedule_id: "sch".into(),
                scheduled_for_ms: 0,
                reason: "r".into(),
            },
            CoreEvent::SchedulePaused {
                schedule_id: "sch".into(),
            },
            CoreEvent::ScheduleResumed {
                schedule_id: "sch".into(),
            },
            CoreEvent::ScheduleDeleted {
                schedule_id: "sch".into(),
            },
            CoreEvent::RunPinned {
                run_id: "r".into(),
                pinned: true,
            },
            CoreEvent::ContextPromotionChanged {
                session_id: "s".into(),
                run_id: "r".into(),
                state: "promoted".into(),
            },
            CoreEvent::RunRerunLinked {
                session_id: "s".into(),
                parent_run_id: "r1".into(),
                child_run_id: "r2".into(),
            },
            CoreEvent::RunProjectionReady {
                session_id: "s".into(),
                run_id: "r".into(),
                projector: "p".into(),
                exactness: "exact".into(),
            },
            CoreEvent::ToolProgramCompleted {
                session_id: Some("s".into()),
                program_id: "tp-1".into(),
                job_id: "j".into(),
                status: "completed".into(),
                summary: "ok".into(),
                calls_completed: 1,
            },
            CoreEvent::ToolProgramFailed {
                session_id: Some("s".into()),
                program_id: "tp-1".into(),
                job_id: "j".into(),
                status: "failed".into(),
                error: "err".into(),
                failure_class: None,
            },
            CoreEvent::ToolProgramUpdated {
                session_id: Some("s".into()),
                program_id: "tp-1".into(),
                job_id: "j".into(),
                state: "running".into(),
                phase: None,
                calls_completed: 2,
                failure_class: None,
                summary: None,
            },
            CoreEvent::ProjectionStreamEvent {
                subscription_id: codegg_protocol::projection::replay::ProjectionSubscriptionId(
                    "sub".into(),
                ),
                stream_id: codegg_protocol::projection::replay::ProjectionStreamId("s".into()),
                envelope: codegg_protocol::projection::event::ProjectionEnvelope::session_event(
                    1,
                    0,
                    "s",
                    None,
                    codegg_protocol::projection::event::ProjectionEvent::Diagnostic {
                        code: "d".into(),
                        message: "m".into(),
                    },
                ),
            },
            CoreEvent::AgentRunTranscriptAdvanced {
                session_id: "s".into(),
                run_id: "run-1".into(),
                ordinal: 12,
                recording_stopped: false,
            },
            CoreEvent::AttentionNotification {
                session_id: "s".into(),
                project_id: "p".into(),
                class: codegg_protocol::core::AttentionClass::AgentQuestion,
                label: "Project / Session".into(),
            },
            CoreEvent::RemoteHostStatusChanged {
                host_id: "rh_1".into(),
                status: "error".into(),
                status_detail: Some("auth_failed".into()),
                unauthenticated_fingerprints: Vec::new(),
            },
            CoreEvent::RemoteHostRemoved {
                host_id: "rh_1".into(),
            },
        ];

        for event in &events {
            let class = classify(event);
            assert!(
                matches!(
                    class,
                    SafePublicationClass::Safe
                        | SafePublicationClass::Internal
                        | SafePublicationClass::ClientLocal
                        | SafePublicationClass::Sensitive
                ),
                "event not classified: {:?}",
                event
            );
        }
    }

    #[test]
    fn attention_notification_is_internal_and_requires_a_session_origin() {
        let event = CoreEvent::AttentionNotification {
            session_id: "s".into(),
            project_id: "p".into(),
            class: codegg_protocol::core::AttentionClass::AgentQuestion,
            label: "Project / Session".into(),
        };
        assert_eq!(classify(&event), SafePublicationClass::Internal);
        assert!(!is_persistent(classify(&event)));
        assert_eq!(
            visibility_for_class(classify(&event)),
            VisibilityClass::Internal
        );
        assert!(has_safe_origin(&event));

        let empty_origin = CoreEvent::AttentionNotification {
            session_id: String::new(),
            project_id: "p".into(),
            class: codegg_protocol::core::AttentionClass::AgentFailed,
            label: "Project / Session".into(),
        };
        assert!(!has_safe_origin(&empty_origin));
    }

    #[test]
    fn internal_events_never_persistent() {
        let events = vec![
            CoreEvent::TurnReasoningDelta {
                session_id: "s".into(),
                turn_id: "t".into(),
                delta: "x".into(),
            },
            CoreEvent::ProjectionStreamEvent {
                subscription_id: codegg_protocol::projection::replay::ProjectionSubscriptionId(
                    "sub".into(),
                ),
                stream_id: codegg_protocol::projection::replay::ProjectionStreamId("s".into()),
                envelope: codegg_protocol::projection::event::ProjectionEnvelope::session_event(
                    1,
                    0,
                    "s",
                    None,
                    codegg_protocol::projection::event::ProjectionEvent::Diagnostic {
                        code: "d".into(),
                        message: "m".into(),
                    },
                ),
            },
            CoreEvent::RemoteHostStatusChanged {
                host_id: "rh_1".into(),
                status: "connected".into(),
                status_detail: None,
                unauthenticated_fingerprints: Vec::new(),
            },
            CoreEvent::RemoteHostRemoved {
                host_id: "rh_1".into(),
            },
        ];
        for event in &events {
            assert!(!is_persistent(classify(event)));
        }
    }

    #[test]
    fn sensitive_events_never_persistent() {
        let events = vec![
            CoreEvent::ConnectionRotated {
                connection_id: "c".into(),
                new_revision: 2,
                catalog_revision: None,
                actor_seam: "test".into(),
            },
            CoreEvent::ConnectionStateChanged {
                connection_id: "c".into(),
                old_state: "active".into(),
                new_state: "disabled".into(),
                actor_seam: "test".into(),
                at: 0,
            },
        ];
        for event in &events {
            assert!(!is_persistent(classify(event)));
        }
    }
}
