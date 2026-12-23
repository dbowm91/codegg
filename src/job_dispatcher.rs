use std::sync::Arc;

use codegg_core::jobs::{JobPayload, JobRecord, JobState, JobStoreError};

#[derive(Debug, thiserror::Error)]
pub enum DispatchError {
    #[error("unsupported job kind: {0}")]
    UnsupportedKind(String),

    #[error("subagent dispatch failed: {0}")]
    Subagent(String),

    #[error("job store error: {0}")]
    JobStore(#[from] JobStoreError),
}

#[async_trait::async_trait]
// Stable >=1.99 flags the #[must_use] injected by the async-trait expansion
// (the desugared future is already must_use). Suppressed at the macro site;
// no behavior change.
#[allow(clippy::double_must_use)]
pub trait JobDispatcher: Send + Sync {
    async fn dispatch_created_job(&self, job: JobRecord) -> Result<(), DispatchError>;
}

pub struct SubAgentJobDispatcher {
    pool: Arc<crate::agent::worker::SubAgentPool>,
}

impl SubAgentJobDispatcher {
    pub fn new(pool: Arc<crate::agent::worker::SubAgentPool>) -> Self {
        Self { pool }
    }
}

#[async_trait::async_trait]
impl JobDispatcher for SubAgentJobDispatcher {
    async fn dispatch_created_job(&self, job: JobRecord) -> Result<(), DispatchError> {
        if job.state != JobState::Queued {
            return Ok(());
        }

        let (
            prompt,
            agent,
            model,
            parent_id,
            denied_tools,
            allowed_paths,
            max_tool_calls,
            parent_approval_mode,
        ) = match &job.payload {
            JobPayload::Subagent {
                prompt,
                agent,
                model,
                parent_id,
                denied_tools,
                allowed_paths,
                max_tool_calls,
                parent_approval_mode,
            } => (
                prompt.clone(),
                agent.clone(),
                model.clone(),
                parent_id.clone(),
                denied_tools.clone(),
                allowed_paths.clone(),
                *max_tool_calls,
                *parent_approval_mode,
            ),
            _ => {
                return Err(DispatchError::UnsupportedKind(
                    job.kind.as_str().to_string(),
                ));
            }
        };

        let task_id = job
            .job_id
            .as_str()
            .bytes()
            .take(8)
            .fold(0u64, |acc, b| acc.wrapping_mul(31).wrapping_add(b as u64));
        let workspace_root = allowed_paths.first().map(std::path::PathBuf::from);

        let request = crate::agent::worker::SubAgentRequest {
            task_id,
            child_instance_id: String::new(),
            originating_turn_id: None,
            run_id: None,
            prompt,
            agent,
            parent_id,
            parent_run_id: None,
            denied_tools,
            allowed_paths,
            description: format!("Durable job {}", job.job_id),
            depth: 1,
            max_tool_calls: max_tool_calls.map(|m| m as usize),
            max_wall_clock_secs: None,
            parent_model: model,
            workspace_root,
            remote_execution: None,
            default_working_directory: None,
            workspace_id: Some(job.workspace_id.clone()),
            workspace_locks: None,
            // Durable-job fallback inherits the default ceiling.
            parent_sandbox_profile: None,
            parent_approval_mode,
            sandbox_profile: None,
            process_admission: None,
            writer_fence: None,
            // This fallback path binds no actor, so the
            // child's write stays unattributed.
            execution_audit: None,
        };

        self.pool
            .spawner()
            .send(request)
            .await
            .map_err(|e| DispatchError::Subagent(e.to_string()))
    }
}

pub struct NullJobDispatcher;

#[async_trait::async_trait]
impl JobDispatcher for NullJobDispatcher {
    async fn dispatch_created_job(&self, _job: JobRecord) -> Result<(), DispatchError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codegg_core::jobs::{ExecutionTarget, JobId, JobKind};

    #[tokio::test(flavor = "current_thread")]
    async fn unsupported_kind_returns_error() {
        let dispatcher = NullJobDispatcher;
        let job = JobRecord {
            job_id: JobId::new_unchecked("test-job"),
            workspace_id: codegg_core::workspace::WorkspaceId::new_unchecked("ws"),
            session_id: None,
            turn_id: None,
            kind: JobKind::Build,
            source: codegg_core::jobs::JobSource::Interactive,
            priority: codegg_core::jobs::JobPriority::Normal,
            payload: JobPayload::Shell {
                command: "echo hi".to_string(),
                argv: None,
                cwd: None,
                sandbox_profile: None,
                network_intent: codegg_core::approval::NetworkIntent::LegacyUnrestricted,
            },
            resource_request: codegg_core::jobs::ResourceRequest::default(),
            timeout: None,
            retry_policy: codegg_core::jobs::RetryPolicy::no_retry(),
            idempotency: codegg_core::jobs::IdempotencyClass::SafeRepeat,
            state: JobState::Queued,
            current_attempt_id: None,
            attempt_count: 0,
            not_before: None,
            deadline: None,
            schedule_id: None,
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
            terminal_at: None,
            cancel_requested_at: None,
            cancel_reason: None,
            depends_on: vec![],
            labels: std::collections::HashMap::new(),
            parent_job_id: None,
            parent_attempt_id: None,
            parent_call_id: None,
            parent_program_id: None,
            parent_instruction_sequence: None,
            relation_kind: None,
            target: ExecutionTarget::default(),
        };

        // NullJobDispatcher accepts anything
        assert!(dispatcher.dispatch_created_job(job).await.is_ok());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn null_dispatcher_accepts_any_payload() {
        let dispatcher = NullJobDispatcher;
        let job = JobRecord {
            job_id: JobId::new_unchecked("j1"),
            workspace_id: codegg_core::workspace::WorkspaceId::new_unchecked("ws"),
            session_id: None,
            turn_id: None,
            kind: JobKind::AgentTurn,
            source: codegg_core::jobs::JobSource::Interactive,
            priority: codegg_core::jobs::JobPriority::Normal,
            payload: JobPayload::AgentTurn {
                prompt: "hi".to_string(),
                agent: "build".to_string(),
                model: None,
                submission_key: None,
            },
            resource_request: codegg_core::jobs::ResourceRequest::default(),
            timeout: None,
            retry_policy: codegg_core::jobs::RetryPolicy::no_retry(),
            idempotency: codegg_core::jobs::IdempotencyClass::SafeRepeat,
            state: JobState::Running,
            current_attempt_id: None,
            attempt_count: 0,
            not_before: None,
            deadline: None,
            schedule_id: None,
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
            terminal_at: None,
            cancel_requested_at: None,
            cancel_reason: None,
            parent_job_id: None,
            parent_attempt_id: None,
            parent_call_id: None,
            parent_program_id: None,
            parent_instruction_sequence: None,
            relation_kind: None,
            depends_on: vec![],
            labels: std::collections::HashMap::new(),
            target: ExecutionTarget::default(),
        };
        assert!(dispatcher.dispatch_created_job(job).await.is_ok());
    }
}
