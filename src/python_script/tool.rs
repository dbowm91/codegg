use std::sync::Arc;

use async_trait::async_trait;
use serde_json::json;

use crate::error::ToolError;
use crate::scheduler::submission::{JobSubmissionService, SubmissionKey};
use crate::tool::{Tool, ToolCategory};

use super::types::{PythonExecutionMode, PythonRunResult, PythonScriptRequest};

/// Upper bound on a model-supplied `timeout`, in seconds.
const MAX_TIMEOUT_SECS: u64 = 900;

/// Result of a delegated Python run. The `run_id` is `Some` iff a `RunStore`
/// record was successfully begun — it is the proof of delegated ownership.
#[derive(Debug, Clone)]
pub struct DelegatedPythonRun {
    pub result: PythonRunResult,
    pub run_id: Option<codegg_core::run_store::RunId>,
}

impl DelegatedPythonRun {
    pub fn into_result(self) -> PythonRunResult {
        self.result
    }
    pub fn result(&self) -> &PythonRunResult {
        &self.result
    }
}

/// Execute a Python script and persist the run to the canonical RunStore.
///
/// This is the single entry point for canonical Python delegation — both
/// the model-facing `PythonScriptTool` and `BashTool`'s active routing
/// dispatcher must use this function so that Python ownership is real,
/// not a label applied after direct `python3 -c` execution.
///
/// Returns the run result plus an optional `RunId` proving that the
/// delegated record was begun. `run_id` is `None` only when `run_store`
/// is `None` or when `begin_run` failed (logged but non-fatal).
#[cfg(test)]
pub async fn execute_and_persist_python_script(
    request: &PythonScriptRequest,
    run_store: Option<&Arc<dyn codegg_core::run_store::RunStore>>,
) -> DelegatedPythonRun {
    let result = super::executor::execute_python_script(request).await;
    let run_id = if let Some(store) = run_store {
        persist_python_run(store, request, &result).await
    } else {
        None
    };
    DelegatedPythonRun { result, run_id }
}

/// Build a `RunDraft` from a Python request and result. Used by both the
/// executor (which calls `begin_run` before execution and `complete_run`
/// after) and the legacy `persist_python_run` helper.
fn build_python_run_draft(
    request: &PythonScriptRequest,
    result: &PythonRunResult,
) -> codegg_core::run_store::RunDraft {
    use codegg_core::run_store::*;

    let cwd = request.cwd.clone();
    let workspace_root = request
        .workspace_root
        .clone()
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| cwd.clone());

    RunDraft {
        kind: RunKind::Python,
        invocation: RunInvocation {
            command: "python3".to_string(),
            argv: Some(vec!["python3".to_string(), "<script>".to_string()]),
            script_hash: result.script_body_hash.clone(),
        },
        session_id: request.session_id.clone(),
        parent_run_id: None,
        workspace_root,
        cwd,
        backend: BackendRecord {
            family: "python_script".to_string(),
            detail: Some(format!("{:?}", request.mode)),
        },
        risk: RiskRecord {
            level: format!("{:?}", result.risk.level),
            has_subprocess: result.capabilities.subprocess,
            has_git_mutation: false,
            has_destructive_mutation: result.capabilities.destructive_fs,
        },
        planned_backend: Some(PlannedBackend::PythonScript),
        actual_backend: Some(ActualBackend::PythonScript),
        ownership: RunOwnership::DelegatedBackend,
        asset_provenance: None,
    }
}

/// Write artifacts (stdout, stderr, diff) to an active RunStore record.
pub(crate) async fn write_python_run_artifacts(
    store: &Arc<dyn codegg_core::run_store::RunStore>,
    handle: &codegg_core::run_store::RunHandle,
    result: &PythonRunResult,
) {
    use codegg_core::run_store::*;

    if !result.stdout.is_empty() {
        if let Err(e) = store
            .write_artifact(
                handle,
                ArtifactInput {
                    kind: ArtifactKind::Stdout,
                    data: result.stdout.as_bytes().to_vec(),
                    mime_type: "text/plain".to_string(),
                    safe_for_model: false,
                },
            )
            .await
        {
            tracing::warn!("python script: failed to write stdout artifact: {e}");
        }
    }

    if !result.stderr.is_empty() {
        if let Err(e) = store
            .write_artifact(
                handle,
                ArtifactInput {
                    kind: ArtifactKind::Stderr,
                    data: result.stderr.as_bytes().to_vec(),
                    mime_type: "text/plain".to_string(),
                    safe_for_model: false,
                },
            )
            .await
        {
            tracing::warn!("python script: failed to write stderr artifact: {e}");
        }
    }

    if let Some(ref diff) = result.diff {
        if let Err(e) = store
            .write_artifact(
                handle,
                ArtifactInput {
                    kind: ArtifactKind::UnifiedDiff,
                    data: diff.as_bytes().to_vec(),
                    mime_type: "text/plain".to_string(),
                    safe_for_model: false,
                },
            )
            .await
        {
            tracing::warn!("python script: failed to write diff artifact: {e}");
        }
    }
}

/// Complete a Python run in the RunStore with the final status and metadata.
pub(crate) async fn complete_python_run(
    store: &Arc<dyn codegg_core::run_store::RunStore>,
    handle: codegg_core::run_store::RunHandle,
    result: &PythonRunResult,
) -> Option<codegg_core::run_store::RunId> {
    use chrono::Utc;
    use codegg_core::run_store::*;

    let status = match &result.status {
        super::types::PythonRunStatus::Success => RunStatus::Complete,
        super::types::PythonRunStatus::Failed(_) => RunStatus::Failed,
        super::types::PythonRunStatus::TimedOut => RunStatus::TimedOut,
        super::types::PythonRunStatus::SpawnError => RunStatus::Failed,
    };

    if let Err(e) = store
        .complete_run(
            handle.clone(),
            RunCompletion {
                status,
                completed_at: Utc::now(),
                permissions: vec![],
                sandbox: Some(SandboxRecord {
                    os_isolation: result.os_filesystem_isolation,
                    network_isolation: result.os_network_isolation,
                    read_roots: result.effective_read_roots.clone(),
                    write_roots: result.effective_write_roots.clone(),
                }),
                projection: None,
                changes: result
                    .changed_files
                    .iter()
                    .map(|p| ChangedPathRecord {
                        path: p.clone(),
                        kind: "modified".to_string(),
                    })
                    .collect(),
                rerun: None,
                actual_backend: Some(ActualBackend::PythonScript),
                fallback: None,

                remote_resources: None,
            },
        )
        .await
    {
        tracing::warn!("python script: failed to complete RunStore run: {e}");
    }

    Some(handle.run_id)
}

/// Begin a Python run in the RunStore. Returns a handle for subsequent
/// artifact writes and completion. The run is visible as "active" immediately.
pub async fn begin_python_run(
    store: &Arc<dyn codegg_core::run_store::RunStore>,
    request: &PythonScriptRequest,
    result: &PythonRunResult,
) -> Option<codegg_core::run_store::RunHandle> {
    let draft = build_python_run_draft(request, result);
    match store.begin_run(draft).await {
        Ok(handle) => Some(handle),
        Err(e) => {
            tracing::warn!("python script: failed to begin RunStore run: {e}");
            None
        }
    }
}

/// Persist a completed Python run to the RunStore. Best-effort; errors
/// are logged but do not propagate. Returns the `RunId` if the run was
/// successfully begun — callers use this as proof of delegated ownership.
///
/// This is the legacy combined helper. For executor-owned runs, prefer
/// `begin_python_run` + `write_python_run_artifacts` + `complete_python_run`.
pub async fn persist_python_run(
    store: &Arc<dyn codegg_core::run_store::RunStore>,
    request: &PythonScriptRequest,
    result: &PythonRunResult,
) -> Option<codegg_core::run_store::RunId> {
    let handle = begin_python_run(store, request, result).await?;
    write_python_run_artifacts(store, &handle, result).await;
    complete_python_run(store, handle, result).await
}

/// Model-facing tool for executing Python scripts with safety analysis.
///
/// PythonScriptTool materializes scripts to temp files, runs static risk
/// analysis, captures changed files for Transform mode, and projects
/// results safely. Use this instead of bash for Python one-off scripts,
/// analysis, bulk transforms, and custom verification.
pub struct PythonScriptTool {
    #[allow(dead_code)]
    run_store: Option<Arc<dyn codegg_core::run_store::RunStore>>,
    submission_service: Option<Arc<JobSubmissionService>>,
    /// The session's workspace root: the default script `workdir` and the
    /// containment root for the spawned interpreter.
    workspace_root: Option<std::path::PathBuf>,
    default_workdir: Option<std::path::PathBuf>,
    /// Bound session identity: selects the persistent session scratch dir
    /// for `CODEGG_SCRATCH_DIR` like `bash`, and feeds the Python job row.
    session_id: Option<String>,
}

impl PythonScriptTool {
    pub fn new() -> Self {
        Self {
            run_store: None,
            submission_service: None,
            workspace_root: None,
            default_workdir: None,
            session_id: None,
        }
    }

    pub fn with_run_store(store: Arc<dyn codegg_core::run_store::RunStore>) -> Self {
        Self {
            run_store: Some(store),
            submission_service: None,
            workspace_root: None,
            default_workdir: None,
            session_id: None,
        }
    }

    pub fn with_submission_service(mut self, service: Arc<JobSubmissionService>) -> Self {
        self.submission_service = Some(service);
        self
    }

    pub fn with_workspace_root(mut self, root: std::path::PathBuf) -> Self {
        self.workspace_root = Some(root);
        self
    }

    pub fn with_default_workdir(mut self, directory: std::path::PathBuf) -> Self {
        self.default_workdir = Some(directory);
        self
    }

    pub fn with_session_id(mut self, session_id: impl Into<String>) -> Self {
        self.session_id = Some(session_id.into());
        self
    }

    pub fn with_scheduler(
        run_store: Option<Arc<dyn codegg_core::run_store::RunStore>>,
        submission_service: Option<Arc<JobSubmissionService>>,
    ) -> Self {
        Self {
            run_store,
            submission_service,
            workspace_root: None,
            default_workdir: None,
            session_id: None,
        }
    }
}

impl Default for PythonScriptTool {
    fn default() -> Self {
        Self::new()
    }
}

impl PythonScriptTool {
    fn apply_default_workdir(&self, mut input: serde_json::Value) -> serde_json::Value {
        let base = self
            .default_workdir
            .as_ref()
            .or(self.workspace_root.as_ref());
        match input["workdir"].as_str() {
            Some(raw) if !std::path::Path::new(raw).is_absolute() => {
                if let Some(base) = base {
                    input["workdir"] =
                        serde_json::Value::String(base.join(raw).to_string_lossy().into_owned());
                }
            }
            None => {
                if let Some(directory) = &self.default_workdir {
                    input["workdir"] =
                        serde_json::Value::String(directory.to_string_lossy().into());
                }
            }
            _ => {}
        }
        input
    }

    /// Execute Python through the scheduler. Creates a durable job, waits
    /// for completion, and returns the projected result.
    async fn execute_via_scheduler(
        &self,
        request: &PythonScriptRequest,
        submission: &Arc<JobSubmissionService>,
        sandbox_profile: Option<codegg_core::approval::SandboxProfile>,
        network_intent: codegg_core::approval::NetworkIntent,
        invocation_key: Option<&str>,
    ) -> Result<String, ToolError> {
        use codegg_core::jobs::{
            ExecutionTarget, IdempotencyClass, JobKind, JobPayload, JobPriority, JobSource, NewJob,
            RetryPolicy,
        };

        let workspace_root = request
            .workspace_root
            .clone()
            .or_else(|| request.cwd.canonicalize().ok())
            .unwrap_or_else(|| request.cwd.clone());

        let workspace_id = submission
            .workspace_id_for_root(&workspace_root)
            .await
            .map_err(|e| ToolError::Execution(format!("workspace registration failed: {e}")))?;

        let source_hash = crate::python_script::source_store::compute_digest(&request.code);

        let timeout = std::time::Duration::from_secs(request.timeout_secs.unwrap_or(60));

        // Idempotency: read-only modes are safe to repeat; transform is not
        let idempotency = match request.mode {
            PythonExecutionMode::Analyze | PythonExecutionMode::Verify => {
                IdempotencyClass::SafeRepeat
            }
            PythonExecutionMode::Transform => IdempotencyClass::NonIdempotent,
        };

        let key = python_submission_key(request, &source_hash, invocation_key)?;

        let payload = JobPayload::Python {
            script_path: String::new(),
            args: vec![],
            mode: request.mode.to_string(),
            source: Some(request.code.clone()),
            source_hash: Some(source_hash.clone()),
            submission_key: Some(key.as_str().to_string()),
            cwd: Some(request.cwd.to_string_lossy().to_string()),
            timeout_secs: request.timeout_secs,
            sandbox_profile,
            network_intent,
        };

        let mut labels = std::collections::HashMap::new();
        labels.insert(
            "workspace_root".to_string(),
            workspace_root.to_string_lossy().to_string(),
        );
        if let Some(ref intent) = request.intent {
            labels.insert("intent".to_string(), intent.clone());
        }

        let spec = NewJob {
            workspace_id: workspace_id.clone(),
            session_id: request.session_id.clone(),
            turn_id: None,
            kind: JobKind::Python,
            source: JobSource::Interactive,
            priority: JobPriority::Interactive,
            payload,
            resource_request: codegg_core::jobs::ResourceRequest::for_kind(JobKind::Python),
            timeout: Some(timeout),
            retry_policy: RetryPolicy::no_retry(),
            idempotency,
            not_before: None,
            deadline: None,
            schedule_id: None,
            depends_on: vec![],
            parent_job_id: None,
            parent_attempt_id: None,
            parent_call_id: None,
            parent_program_id: None,
            parent_instruction_sequence: None,
            relation_kind: None,
            target: ExecutionTarget::default(),
        };

        let submitted = submission
            .submit_with_labels(Some(key), spec, labels)
            .await
            .map_err(|e| ToolError::Execution(format!("scheduler submission failed: {e}")))?;

        // Wait for completion
        let completion = submission
            .scheduler()
            .wait_for_completion(
                &submitted.job_id,
                timeout + std::time::Duration::from_secs(30),
            )
            .await
            .map_err(|e| ToolError::Execution(format!("scheduler wait failed: {e}")))?;

        // The executor already projected the run (see executors.rs); return its
        // summary directly instead of re-projecting it into a second header.
        Ok(completion.summary.clone())
    }
}

#[async_trait]
impl Tool for PythonScriptTool {
    fn remote_class(&self) -> crate::tool::RemoteToolClass {
        crate::tool::RemoteToolClass::MustRefuse
    }

    fn name(&self) -> &str {
        "python_script"
    }

    fn description(&self) -> &str {
        "Execute Python scripts with static risk analysis, mode-based capability control, and safe projection. Use the least-powerful mode: 'analyze' for read-only analysis, 'transform' for workspace file changes (writes are scoped to the workspace plus $CODEGG_SCRATCH_DIR; /etc, /tmp-outside and rmtree stay denied), 'verify' for tests with subprocess. Static analysis is textual: importing subprocess denies even if never called; a pure read of a sensitive path denies read_sensitive, never destructive_fs. Prefer native tools for simple read/write/edit/test/git operations."
    }

    fn parameters(&self) -> serde_json::Value {
        json!({
            "type": "object",
            "properties": {
                "code": {
                    "type": "string",
                    "description": "Python code to execute. Materialized to a temp file automatically."
                },
                "mode": {
                    "type": "string",
                    "enum": ["analyze", "transform", "verify"],
                    "description": "Execution mode. Use 'analyze' (default) for read-only. 'transform' for file changes. 'verify' for tests with subprocess."
                },
                "workdir": {
                    "type": "string",
                    "description": "Working directory. Defaults to current directory."
                },
                "timeout": {
                    "type": "number",
                    "description": "Wall-clock timeout in seconds. Default 60 for analyze/transform, 300 for verify. Clamped to 900."
                },
                "intent": {
                    "type": "string",
                    "description": "Optional description of what this script does."
                }
            },
            "required": ["code"]
        })
    }

    fn category(&self) -> ToolCategory {
        ToolCategory::ShellExec
    }

    /// Mode-gated Python execution is specialist next to `bash`;
    /// deferred for ordinary turns, still callable via the broker.
    fn defer_loading(&self) -> bool {
        crate::tool::disclosure::is_deferred_by_default(self.name())
    }

    async fn execute(&self, input: serde_json::Value) -> Result<String, ToolError> {
        let input = self.apply_default_workdir(input);
        let request = build_python_request(
            &input,
            self.workspace_root.as_deref(),
            self.session_id.as_deref(),
        )?;

        // Scheduler-owned path: submit through JobSubmissionService
        if let Some(ref submission) = self.submission_service {
            return self
                .execute_via_scheduler(
                    &request,
                    submission,
                    None,
                    codegg_core::approval::NetworkIntent::LegacyUnrestricted,
                    None,
                )
                .await;
        }

        // No fallback: scheduler admission is required for production Python execution
        Err(ToolError::Disabled(
            "Python execution requires scheduler admission; scheduler is disabled".into(),
        ))
    }

    async fn execute_structured(
        &self,
        input: serde_json::Value,
        ctx: Option<crate::tool::backend::ToolExecutionContext>,
    ) -> Result<crate::tool::backend::StructuredToolResult, ToolError> {
        let input = self.apply_default_workdir(input);
        let session_id = ctx
            .as_ref()
            .and_then(|context| context.session_id.clone())
            .or_else(|| self.session_id.clone());
        let invocation_key = ctx
            .as_ref()
            .and_then(|context| context.invocation_key.clone());
        let request = build_python_request(
            &input,
            self.workspace_root.as_deref(),
            session_id.as_deref(),
        )?;
        let snapshot = crate::tool::authorization::accepted_execution_snapshot(
            ctx.as_ref()
                .and_then(|context| context.execution_authorization.as_ref()),
        )
        .map_err(|reason| match reason {
            crate::tool::authorization::SpecializedRouteUnavailable::MissingAuthorization
            | crate::tool::authorization::SpecializedRouteUnavailable::InvalidAuthorization => {
                ToolError::Permission(reason.to_string())
            }
            crate::tool::authorization::SpecializedRouteUnavailable::ConstrainedBackendUnavailable { .. } => {
                ToolError::BackendUnavailable(reason.to_string())
            }
        })?;
        let profile = snapshot.sandbox_profile();
        let network_intent = snapshot.network_intent();
        if profile == codegg_core::approval::SandboxProfile::ReadOnly
            && request.mode == super::types::PythonExecutionMode::Transform
        {
            return Err(ToolError::BackendUnavailable(
                "Python transform requires the accepted WorkspaceWrite profile; select it before running this script".into(),
            ));
        }
        let Some(submission) = self.submission_service.as_ref() else {
            return Err(ToolError::BackendUnavailable(
                "Python execution requires scheduler admission".into(),
            ));
        };
        let output = self
            .execute_via_scheduler(
                &request,
                submission,
                Some(profile),
                network_intent,
                invocation_key.as_deref(),
            )
            .await?;
        Ok(crate::tool::backend::StructuredToolResult::legacy(
            self.name(),
            output,
        ))
    }
}

/// Build a `PythonScriptRequest` from model-facing JSON input.
///
/// `workspace_root` is the session's workspace: the default script `workdir`,
/// the base a relative `workdir` resolves against, and the containment root.
fn build_python_request(
    input: &serde_json::Value,
    workspace_root: Option<&std::path::Path>,
    session_id: Option<&str>,
) -> Result<PythonScriptRequest, ToolError> {
    let code = input
        .get("code")
        .and_then(|v| v.as_str())
        .ok_or_else(|| ToolError::Format("missing 'code' parameter".into()))?;

    let mode_str = input
        .get("mode")
        .and_then(|v| v.as_str())
        .unwrap_or("analyze");

    let mode = match mode_str {
        "analyze" => PythonExecutionMode::Analyze,
        "transform" => PythonExecutionMode::Transform,
        "verify" => PythonExecutionMode::Verify,
        _ => {
            return Err(ToolError::Format(format!(
                "invalid mode '{mode_str}': expected analyze, transform, or verify"
            )))
        }
    };

    // The script runs in the session's workspace, never the daemon's launch
    // directory. A relative `workdir` resolves against that same root under
    // the same containment rule every file path obeys, because the interpreter
    // process would otherwise have the OS resolve it against the process cwd.
    //
    // Both branches share the resolver so an omitted and an explicit root
    // produce the same canonical spelling of one directory.
    let workdir = match (
        input.get("workdir").and_then(|v| v.as_str()),
        workspace_root,
    ) {
        (Some(raw), Some(root)) => {
            crate::tool::util::resolve_workdir(std::path::Path::new(raw), root)?
        }
        (Some(raw), None) => std::path::PathBuf::from(raw),
        (None, Some(root)) => crate::tool::util::resolve_workdir(root, root)?,
        // No workspace authority: refuse rather than run somewhere the
        // session does not own.
        (None, None) => {
            return Err(ToolError::Execution(
                "no workspace root is bound to this tool; pass 'workdir' explicitly".to_string(),
            ))
        }
    };

    let default_timeout = match mode {
        PythonExecutionMode::Verify => 300,
        _ => 60,
    };
    // The tool's wait bound is `timeout + 30s`, so an uncapped model-supplied
    // timeout turns any dispatch or execution stall into a silent, output-free
    // wait of arbitrary length. Clamp rather than reject: a larger request is
    // a reasonable intent, just not one that may hold the turn open.
    let timeout = Some(
        input
            .get("timeout")
            .and_then(|v| v.as_u64())
            .unwrap_or(default_timeout)
            .clamp(1, MAX_TIMEOUT_SECS),
    );

    let intent = input
        .get("intent")
        .and_then(|v| v.as_str())
        .map(String::from);

    Ok(PythonScriptRequest {
        code: code.to_string(),
        mode,
        cwd: workdir,
        // Canonical, so the containment root and the job's derived workspace id
        // agree no matter how the root was spelled on the way in.
        workspace_root: workspace_root.and_then(|root| root.canonicalize().ok()),
        timeout_secs: timeout,
        session_id: session_id.map(String::from),
        intent,
    })
}

/// Derive the per-invocation submission key for a Python job.
///
/// The key binds the source hash to the invocation identity plus the request
/// shape (mode, cwd, intent), so distinct calls with identical source never
/// collide or replay while a transport retry of one call keeps its key. The
/// digest bounds the key well under `MAX_SUBMISSION_KEY_BYTES`.
pub(crate) fn python_submission_key(
    request: &PythonScriptRequest,
    source_hash: &str,
    invocation_key: Option<&str>,
) -> Result<SubmissionKey, ToolError> {
    use sha2::{Digest, Sha256};
    let nonce = match invocation_key.filter(|key| !key.is_empty()) {
        Some(key) => key.to_string(),
        None => uuid::Uuid::new_v4().to_string(),
    };
    let mut hasher = Sha256::new();
    hasher.update(source_hash.as_bytes());
    hasher.update(b"\n");
    hasher.update(request.mode.to_string().as_bytes());
    hasher.update(b"\n");
    hasher.update(request.cwd.to_string_lossy().as_bytes());
    hasher.update(b"\n");
    hasher.update(request.intent.as_deref().unwrap_or("").as_bytes());
    hasher.update(b"\n");
    hasher.update(nonce.as_bytes());
    let identity = format!("{:x}", hasher.finalize());
    SubmissionKey::new(format!("python:{source_hash}:{}", &identity[..32]))
        .map_err(|e| ToolError::Execution(format!("invalid submission key: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_default_workdir_applies_only_when_per_call_workdir_is_absent() {
        let root = tempfile::tempdir().unwrap();
        let nested = root.path().join("crates");
        std::fs::create_dir(&nested).unwrap();
        let tool = PythonScriptTool::new()
            .with_workspace_root(root.path().to_path_buf())
            .with_default_workdir(nested.clone());
        let input = tool.apply_default_workdir(serde_json::json!({"code":"print(1)"}));
        let request = build_python_request(&input, Some(root.path()), None).unwrap();
        assert_eq!(request.cwd, nested.canonicalize().unwrap());
        let explicit =
            tool.apply_default_workdir(serde_json::json!({"code":"print(1)","workdir":"."}));
        let request = build_python_request(&explicit, Some(root.path()), None).unwrap();
        assert_eq!(request.cwd, nested.canonicalize().unwrap());
    }

    #[test]
    fn request_carries_the_bound_session_id_for_scratch_parity() {
        let root = tempfile::tempdir().unwrap();
        let request = build_python_request(
            &serde_json::json!({"code":"print(1)"}),
            Some(root.path()),
            Some("session-scratch-parity"),
        )
        .unwrap();
        assert_eq!(
            request.session_id.as_deref(),
            Some("session-scratch-parity")
        );
    }

    #[test]
    fn submission_key_is_per_invocation_and_stable_for_one_call() {
        let request = PythonScriptRequest {
            code: "print('dedupe-probe')".into(),
            mode: PythonExecutionMode::Analyze,
            cwd: std::path::PathBuf::from("/workspace"),
            workspace_root: None,
            timeout_secs: Some(10),
            session_id: None,
            intent: Some("first".into()),
        };
        let hash = crate::python_script::source_store::compute_digest(&request.code);
        let first = python_submission_key(&request, &hash, Some("invocation-a")).unwrap();
        let second = python_submission_key(&request, &hash, Some("invocation-b")).unwrap();
        let retry = python_submission_key(&request, &hash, Some("invocation-a")).unwrap();
        assert_ne!(first.as_str(), second.as_str());
        assert_eq!(first.as_str(), retry.as_str());
        assert!(first.as_str().len() <= 256);
        let mut different_intent = request.clone();
        different_intent.intent = Some("second".into());
        let same_nonce_different_intent =
            python_submission_key(&different_intent, &hash, Some("invocation-a")).unwrap();
        assert_ne!(first.as_str(), same_nonce_different_intent.as_str());
        let fresh_a = python_submission_key(&request, &hash, None).unwrap();
        let fresh_b = python_submission_key(&request, &hash, None).unwrap();
        assert_ne!(fresh_a.as_str(), fresh_b.as_str());
    }

    fn constrained_context() -> crate::tool::backend::ToolExecutionContext {
        let mut context = crate::tool::backend::ToolExecutionContext::with_backend(
            crate::tool::backend::ToolBackendKind::Native,
        );
        let snapshot = codegg_core::approval::ExecutionPolicySnapshot::capture(
            codegg_core::approval::ApprovalMode::Interactive,
            codegg_core::approval::SandboxProfile::WorkspaceWrite,
            Some("principal".into()),
            Some("session".into()),
            None,
            Some("policy-r1".into()),
            None,
        );
        context.execution_authorization =
            Some(crate::tool::authorization::ExecutionAuthorizationContext {
                snapshot,
                receipt: crate::permission::PermissionDecisionReceipt {
                    decision_id: "decision-1".into(),
                    outcome: crate::permission::PermissionLevel::Allow,
                    source: "test".into(),
                    issued_at: 1,
                    policy_revision: Some("policy-r1".into()),
                },
                command_preflight: None,
                scratch_scope: None,
            });
        context
    }

    #[test]
    fn tool_name_and_category() {
        let tool = PythonScriptTool::new();
        assert_eq!(tool.name(), "python_script");
        assert_eq!(tool.category(), ToolCategory::ShellExec);
    }

    #[test]
    fn parameters_schema() {
        let tool = PythonScriptTool::new();
        let params = tool.parameters();
        let props = params.get("properties").unwrap();
        assert!(props.get("code").is_some());
        assert!(props.get("mode").is_some());
        let required = params.get("required").unwrap().as_array().unwrap();
        assert!(required.contains(&json!("code")));
        assert!(!required.contains(&json!("mode")));
    }

    #[tokio::test]
    async fn constrained_python_route_refuses_before_scheduler_submission() {
        let tool = PythonScriptTool::new().with_workspace_root(std::env::temp_dir());
        let error = tool
            .execute_structured(
                json!({"code": "print('must not run')"}),
                Some(constrained_context()),
            )
            .await
            .unwrap_err();
        assert!(matches!(error, ToolError::BackendUnavailable(_)));
    }

    #[tokio::test]
    async fn readonly_python_transform_is_refused_before_scheduler_submission() {
        let tool = PythonScriptTool::new().with_workspace_root(std::env::temp_dir());
        let mut context = constrained_context();
        let authorization = context
            .execution_authorization
            .as_mut()
            .expect("accepted fixture authority");
        authorization.snapshot = codegg_core::approval::ExecutionPolicySnapshot::capture(
            codegg_core::approval::ApprovalMode::Interactive,
            codegg_core::approval::SandboxProfile::ReadOnly,
            Some("principal".into()),
            Some("session".into()),
            None,
            Some("policy-r1".into()),
            None,
        );
        let error = tool
            .execute_structured(
                json!({"code": "open('output', 'w').write('x')", "mode": "transform"}),
                Some(context),
            )
            .await
            .expect_err("read-only authority must not submit a transform");
        assert!(matches!(error, ToolError::BackendUnavailable(_)));
    }
}
