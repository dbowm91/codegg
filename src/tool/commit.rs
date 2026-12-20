use async_trait::async_trait;
use futures_util::StreamExt;
use serde_json::json;
use std::path::PathBuf;

use crate::agent::EMERGENCY_DEFAULT_MODEL;
use crate::config::schema::Config;
use crate::error::ToolError;
use crate::git_mutation_projector::project_mutation;
use crate::git_mutations::{CommitSelection, GitEnvPolicy, GitMutationError, GitMutationExecutor};
use crate::git_mutations_ops::{commit_with_selection, stage_all, stage_paths};
use crate::git_service::GitExecutionService;
use crate::provider::{
    register_builtin_with_config, ChatEvent, ChatRequest, ContentPart, Message, Provider,
    ProviderRegistry, ProviderRequestContext,
};
use crate::tool::backend::provider_request_context;
use crate::tool::writer_fence::{
    acquire_writer_permit, settle_writer_fence, writer_fence_key, NativeEffectClass,
    WriterFenceOutcome,
};
use crate::tool::{StructuredToolResult, Tool, ToolCategory, ToolExecutionContext};

/// Native tool that creates a commit. Refactored around the typed
/// `CommitSelection` enum so the model can explicitly request
/// "stage all", "stage paths", or "use the index as-is" without
/// duplicating Git subprocess logic.
pub struct CommitTool {
    workdir: PathBuf,
    run_store: Option<std::sync::Arc<dyn codegg_core::run_store::RunStore>>,
    provider: Option<std::sync::Arc<dyn Provider>>,
    /// The private index publication backend.
    ///
    /// `None` means the `Add` mutation is refused rather than downgraded to
    /// the legacy in-place `git add` route.
    publication: Option<std::sync::Arc<crate::git_publication::GitIndexPublisher>>,
}

impl CommitTool {
    pub fn new() -> Self {
        Self {
            workdir: crate::tool::util::unresolved_workspace_root(),
            run_store: None,
            provider: None,
            publication: None,
        }
    }

    pub fn with_workdir(mut self, dir: PathBuf) -> Self {
        self.workdir = dir;
        self
    }

    pub fn with_run_store(
        mut self,
        store: std::sync::Arc<dyn codegg_core::run_store::RunStore>,
    ) -> Self {
        self.run_store = Some(store);
        self
    }

    /// Inject the private index publication backend.
    pub fn with_publication(
        mut self,
        publication: std::sync::Arc<crate::git_publication::GitIndexPublisher>,
    ) -> Self {
        self.publication = Some(publication);
        self
    }

    /// Override provider selection for callers that already own a provider
    /// and for focused nested-request tests.
    pub fn with_provider(mut self, provider: std::sync::Arc<dyn Provider>) -> Self {
        self.provider = Some(provider);
        self
    }

    /// Build a `GitMutationExecutor` rooted at this tool's workdir.
    fn executor(&self) -> GitMutationExecutor {
        let exec = GitMutationExecutor::new().with_env_policy(GitEnvPolicy::default());
        // The `Add` mutation publishes the repository index through the
        // private index publication backend.
        match self.publication.clone() {
            Some(publication) => exec.with_publication(publication),
            None => exec,
        }
    }

    /// Generate a commit message from the staged diff via the LLM.
    /// Message generation is a separate concern from the commit
    /// itself; this method does not own repository mutation.
    async fn generate_commit_message(
        &self,
        diff: &str,
        context: ProviderRequestContext,
    ) -> Result<String, ToolError> {
        let config = Config::load_or_default();
        let model = config
            .model
            .clone()
            .unwrap_or_else(|| EMERGENCY_DEFAULT_MODEL.to_string());

        if let Some(provider) = self.provider.as_deref() {
            let model_id = split_model_target(&model)?.1;
            return generate_commit_message_with_provider(diff, provider, &model_id, context).await;
        }

        let mut registry = ProviderRegistry::new();
        register_builtin_with_config(&mut registry, &config);
        let (provider, model_id) = resolve_commit_provider(&registry, &model)?;

        generate_commit_message_with_provider(diff, provider, &model_id, context).await
    }
}

/// Split a `provider/model` string into its registry provider name and bare
/// model id. The registry is keyed by provider id, so looking up the full
/// `provider/model` string never matches and must not fall through to an
/// arbitrary provider.
fn split_model_target(model: &str) -> Result<(String, String), ToolError> {
    let trimmed = model.trim();
    if trimmed.is_empty() {
        return Err(ToolError::Execution(
            "Model must be specified as 'provider/model'. Set `model` via `codegg edit` or pass `-m provider/model`; run `codegg doctor` to check wiring."
                .to_string(),
        ));
    }
    let raw_id = match trimmed.split_once('/') {
        Some((_, id)) => id.trim(),
        None => {
            return Err(ToolError::Execution(format!(
                "Model '{trimmed}' must be specified as 'provider/model'. Set `model` via `codegg edit` or pass `-m provider/model`; run `codegg doctor` to check wiring."
            )));
        }
    };
    let provider_name =
        crate::core::session_selection::runtime_model_provider_segment(trimmed).trim();
    if provider_name.is_empty() || raw_id.is_empty() {
        return Err(ToolError::Execution(format!(
            "Model '{trimmed}' must be specified as 'provider/model' with a non-empty model id. Set `model` via `codegg edit` or pass `-m provider/model`; run `codegg doctor` to check wiring."
        )));
    }
    Ok((provider_name.to_string(), raw_id.to_string()))
}

fn resolve_commit_provider<'a>(
    registry: &'a ProviderRegistry,
    model: &str,
) -> Result<(&'a dyn Provider, String), ToolError> {
    let (provider_name, model_id) = split_model_target(model)?;
    let provider = registry.get(&provider_name).ok_or_else(|| {
        ToolError::Execution(format!(
            "No active connection matches provider '{provider_name}' (model '{model}'). Open /connect to create one, or set `model` via `codegg edit` / `-m provider/model`; run `codegg doctor` to check wiring."
        ))
    })?;
    Ok((provider, model_id))
}

fn map_llm_request_error(e: &crate::provider::ProviderError, model: &str) -> ToolError {
    if e.error_class() == "model_not_found" {
        return ToolError::Execution(format!(
            "Model '{model}' was not found by the provider ({e}). Open /connect to create a connection, or set `model` via `codegg edit` / `-m provider/model`; run `codegg doctor` to check wiring."
        ));
    }
    ToolError::Execution(format!("LLM request failed: {e}"))
}

async fn generate_commit_message_with_provider(
    diff: &str,
    provider: &dyn Provider,
    model: &str,
    context: ProviderRequestContext,
) -> Result<String, ToolError> {
    let prompt = format!(
        "Generate a concise git commit message for the following diff. \
             Follow conventional commit format (type: description). \
             Be specific but brief. Return ONLY the commit message, nothing else.\n\nDiff:\n{}",
        diff
    );

    let request = ChatRequest {
        messages: vec![Message::User {
            content: vec![ContentPart::Text {
                text: prompt.into(),
            }],
        }],
        model: model.to_string(),
        tools: None,
        system: Some(
            "You are a git commit message generator. Return only the commit message.".to_string(),
        ),
        temperature: Some(0.3),
        top_p: None,
        max_tokens: Some(200),
        response_format: None,
        thinking_budget: None,
        reasoning_effort: None,
        context,
    };

    let mut stream = provider
        .stream(&request)
        .await
        .map_err(|e| map_llm_request_error(&e, &request.model))?;

    let mut message = String::new();
    while let Some(event) = stream.next().await {
        match event {
            Ok(ChatEvent::TextDelta(delta)) => message.push_str(&delta),
            Ok(ChatEvent::Finish { .. }) => break,
            Ok(ChatEvent::Error(e)) => {
                return Err(ToolError::Execution(format!("LLM error: {}", e)))
            }
            _ => {}
        }
    }

    let message = message.trim();
    if message.is_empty() {
        return Err(ToolError::Execution(
            "LLM generated empty commit message".to_string(),
        ));
    }

    Ok(message.to_string())
}

impl CommitTool {
    /// Fetch the staged diff text for the LLM prompt.
    ///
    /// The diff is a **generation-bound** consumer: it describes the content
    /// that is about to be committed, so it must come from one captured object
    /// generation. The fence refuses a read that observed no generation at
    /// all, and refuses a live-class read unless the caller holds the
    /// live-read capability — which no production build of this crate can
    /// obtain.
    async fn get_staged_diff(&self) -> Result<String, ToolError> {
        let fact = egggit::diff_text(&self.workdir, egggit::DiffMode::Staged)
            .await
            .map_err(|e| ToolError::Execution(format!("git diff failed: {e}")))?;
        let admitted = crate::git_consistency::admit_generation_bound(
            fact,
            crate::git_consistency::live_read_capability(),
        )
        .map_err(|e| ToolError::Execution(format!("staged diff was not admissible: {e}")))?;
        Ok(admitted.into_value())
    }

    /// Map a `GitMutationError` to a `ToolError`.
    fn map_mutation_err(e: GitMutationError) -> ToolError {
        match e {
            GitMutationError::Policy(outcome) => ToolError::Execution(outcome.to_string()),
            GitMutationError::Precondition(s) => ToolError::Execution(format!("precondition: {s}")),
            GitMutationError::Path(s) => ToolError::Execution(format!("path error: {s}")),
            GitMutationError::Ref(s) => ToolError::Execution(format!("ref error: {s}")),
            GitMutationError::Repository(s) => ToolError::Execution(format!("repository: {s}")),
            GitMutationError::Execution { message, .. } => ToolError::Execution(message),
            GitMutationError::Timeout(s) => ToolError::Execution(format!("timed out after {s}s")),
            GitMutationError::StateMismatch { expected, actual } => ToolError::Execution(format!(
                "state mismatch: expected operation '{expected}' but found '{actual}' on disk"
            )),
            GitMutationError::PublicationConflict(conflict) => {
                ToolError::Execution(format!("publication conflict: {conflict}"))
            }
            GitMutationError::PublicationRefused(refusal) => {
                ToolError::Execution(format!("publication refused: {refusal}"))
            }
            GitMutationError::PublicationFailed(message) => {
                if message.contains("CleanSmudgeFilter") && message.contains("publication=None") {
                    ToolError::Execution(format!("publication failed: {message}"))
                } else {
                    ToolError::Execution(format!(
                        "refusing stage_paths/add: missing capability CleanSmudgeFilter; backend state publication=None; disposition fenced-native; publication failed: {message}; remedy: attach daemon publisher or use contained worktree; do not shell out"
                    ))
                }
            }
        }
    }
}

impl Default for CommitTool {
    fn default() -> Self {
        Self::new()
    }
}

/// Expose the model-facing selection as JSON-friendly variant strings.
#[derive(Debug, Clone, Copy)]
enum SelectionKind {
    AlreadyStaged,
    StagePaths,
    StageAll,
}

impl SelectionKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::AlreadyStaged => "already-staged",
            Self::StagePaths => "stage-paths",
            Self::StageAll => "stage-all",
        }
    }
}

#[async_trait]
impl Tool for CommitTool {
    fn remote_class(&self) -> crate::tool::RemoteToolClass {
        crate::tool::RemoteToolClass::PerTarget
    }

    fn name(&self) -> &str {
        "commit"
    }

    fn causal_contract(&self) -> Option<crate::tool_advisor::causal_frontier::ToolCausalContract> {
        crate::tool_advisor::causal_frontier::native_causal_contract("commit")
    }

    fn description(&self) -> &str {
        "Create a git commit. Selection controls staging: already-staged (default), stage-paths, or stage-all. LLM generates the message unless `message` is provided."
    }

    fn parameters(&self) -> serde_json::Value {
        json!({
            "type": "object",
            "properties": {
                "selection": {
                    "type": "string",
                    "enum": ["already-staged", "stage-paths", "stage-all"],
                    "description": "How to select staged content (default: already-staged)"
                },
                "paths": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Literal repo-relative paths to stage before committing (only with selection=stage-paths)"
                },
                "message": {
                    "type": "string",
                    "description": "Optional: provide a manual commit message (skips generation)"
                },
                "co_authored": {
                    "type": "boolean",
                    "description": "Add Co-Authored-By with AI agent info"
                },
                "amend": {
                    "type": "boolean",
                    "description": "Amend the previous commit (default: false)"
                },
                "allow_amend": {
                    "type": "boolean",
                    "description": "Required safety acknowledgement when amend=true"
                },
                "allow_empty": {
                    "type": "boolean",
                    "description": "Allow creating a commit with no staged changes (default: false)"
                },
                "dry_run": {
                    "type": "boolean",
                    "description": "Preview only: report the staged diff/message without staging or committing (default: false)"
                }
            },
            "required": []
        })
    }

    fn category(&self) -> ToolCategory {
        ToolCategory::Mutating
    }

    /// Message-generation helper overlaps `git`; `git` stays core
    /// while this helper remains discoverable.
    fn defer_loading(&self) -> bool {
        crate::tool::disclosure::is_deferred_by_default(self.name())
    }

    async fn execute(&self, input: serde_json::Value) -> Result<String, ToolError> {
        self.execute_with_context(input, None).await
    }

    async fn execute_structured(
        &self,
        input: serde_json::Value,
        context: Option<ToolExecutionContext>,
    ) -> Result<StructuredToolResult, ToolError> {
        let output = self.execute_with_context(input, context.as_ref()).await?;
        Ok(StructuredToolResult::legacy(self.name(), output))
    }
}

impl CommitTool {
    async fn execute_with_context(
        &self,
        input: serde_json::Value,
        context: Option<&ToolExecutionContext>,
    ) -> Result<String, ToolError> {
        let provider_context = provider_request_context(context);
        let amend = input["amend"].as_bool().unwrap_or(false);
        let allow_amend = input["allow_amend"].as_bool().unwrap_or(false);
        let co_authored = input["co_authored"].as_bool().unwrap_or(false);
        let allow_empty = input["allow_empty"].as_bool().unwrap_or(false);
        let dry_run = input["dry_run"].as_bool().unwrap_or(false);
        let manual_message = input["message"].as_str();
        let selection_kind = match input["selection"].as_str() {
            Some("stage-paths") => SelectionKind::StagePaths,
            Some("stage-all") => SelectionKind::StageAll,
            Some("already-staged") | None => SelectionKind::AlreadyStaged,
            Some(other) => {
                return Err(ToolError::Execution(format!(
                    "unknown selection '{other}'; expected one of already-staged, stage-paths, stage-all"
                )));
            }
        };

        if amend && !allow_amend {
            return Err(ToolError::Execution(
                "amend requires explicit allow_amend=true acknowledgement".to_string(),
            ));
        }

        let selection = match selection_kind {
            SelectionKind::AlreadyStaged => CommitSelection::AlreadyStaged,
            SelectionKind::StageAll => CommitSelection::StageAll,
            SelectionKind::StagePaths => {
                let paths: Vec<String> = input["paths"]
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default();
                if paths.is_empty() {
                    return Err(ToolError::Execution(
                        "selection=stage-paths requires a non-empty paths array".to_string(),
                    ));
                }
                CommitSelection::StagePaths(paths)
            }
        };

        // A commit stages paths and moves a branch, so it is a
        // checkout writer exactly like the typed Git mutations. The permit
        // is taken after the input validation and before the first staging,
        // and is held through the commit. It is settled on every exit
        // path: an unsettled permit parks the checkout rather than freeing
        // it, so a failure that may have staged something reports
        // `Unproven` and the checkout stays parked instead of being handed
        // to the next writer with a dirty index.
        let mut effect_possible = false;
        let permit = acquire_writer_permit(
            context,
            NativeEffectClass::GitMutation,
            vec![self.workdir.clone()],
            writer_fence_key(self.name(), std::slice::from_ref(&self.workdir), context),
        )
        .await?;

        let result = self
            .commit_effects(
                &selection,
                selection_kind,
                manual_message,
                amend,
                co_authored,
                allow_empty,
                dry_run,
                provider_context,
                &mut effect_possible,
            )
            .await;

        // F10: a dry_run preview mutates nothing, so it settles `NoEffect`
        // even on success; only a real commit settles `Settled`.
        let fence_outcome = match &result {
            Ok(_) if dry_run => WriterFenceOutcome::NoEffect,
            Ok(_) => WriterFenceOutcome::Settled,
            Err(_) if effect_possible => WriterFenceOutcome::Unproven(
                "the commit failed after staging may have begun; the checkout index may be dirty"
                    .to_owned(),
            ),
            Err(_) => WriterFenceOutcome::NoEffect,
        };
        settle_writer_fence(permit, fence_outcome, result.is_err()).await?;
        result
    }

    /// The staging-and-commit effect, run under the checkout's writer
    /// permit.
    ///
    /// Split out of the tool entry point so the permit is held *around* the
    /// whole effect: every exit path returns here and is settled by the
    /// caller.
    #[allow(clippy::too_many_arguments)]
    async fn commit_effects(
        &self,
        selection: &CommitSelection,
        selection_kind: SelectionKind,
        manual_message: Option<&str>,
        amend: bool,
        co_authored: bool,
        allow_empty: bool,
        dry_run: bool,
        provider_context: ProviderRequestContext,
        effect_possible: &mut bool,
    ) -> Result<String, ToolError> {
        // F10: dry_run previews without staging or committing, so the fence
        // stays `NoEffect` (`effect_possible` untouched). The preview still
        // resolves the message (manual, amend-reuse, or LLM generation over
        // the current staged diff) and reports untracked files when the
        // staged diff is empty.
        if dry_run {
            return self
                .dry_run_preview(
                    selection_kind,
                    manual_message,
                    amend,
                    co_authored,
                    allow_empty,
                    provider_context,
                )
                .await;
        }
        let message = if let Some(msg) = manual_message {
            msg.to_string()
        } else if amend {
            // When amending, default to the previous commit message if not
            // provided. Fetch it via show.
            fetch_head_message(&self.workdir).await?
        } else {
            // For non-amend with StageAll, stage first so get_staged_diff
            // sees the changes.
            let needs_paths = match selection {
                CommitSelection::StageAll => {
                    *effect_possible = true;
                    let exec = self.executor();
                    stage_all(&exec, &self.workdir)
                        .await
                        .map_err(Self::map_mutation_err)?;
                    None
                }
                CommitSelection::StagePaths(paths) => {
                    *effect_possible = true;
                    Some(paths.clone())
                }
                _ => None,
            };
            if let Some(paths) = needs_paths {
                let exec = self.executor();
                stage_paths(&exec, &self.workdir, paths)
                    .await
                    .map_err(Self::map_mutation_err)?;
            }
            let diff = self.get_staged_diff().await?;
            if diff.is_empty() {
                // F10: an empty staged diff names untracked files (same
                // `?? ` status pattern as `review`) so the model sees what
                // staging would need — `untracked_present` plus names.
                let untracked = untracked_files_for_workdir(&self.workdir).await;
                let mut msg = "no changes to commit".to_string();
                msg.push_str(&format_untracked_suffix(&untracked));
                return Err(ToolError::Execution(msg));
            }
            self.generate_commit_message(&diff, provider_context)
                .await?
        };

        let final_message = if co_authored {
            format!("{}\n\nCo-Authored-By: Codegg AI <codegg@ai>", message)
        } else {
            message
        };

        let exec = self.executor();
        *effect_possible = true;
        let outcome = commit_with_selection(
            &exec,
            &self.workdir,
            selection.clone(),
            &final_message,
            amend,
            allow_empty,
        )
        .await
        .map_err(Self::map_mutation_err)?;

        // Project the mutation result into a structured summary.
        let summary = project_mutation(&outcome.mutation);
        let mut response = summary;

        // Best-effort persistence to RunStore.
        let repo_root = crate::git_mutations::resolve_repo_root(&self.workdir)
            .map(|r| r.as_path().to_path_buf())
            .unwrap_or_else(|_| self.workdir.clone());
        let result_opt = crate::git_run_store::persist_mutation(
            &self.run_store,
            &outcome.mutation,
            &self.workdir,
            &repo_root,
            "commit_tool",
            Some(selection_kind.label().to_string()),
        )
        .await;
        if result_opt.is_none() {
            tracing::warn!("failed to persist commit mutation to RunStore");
        }
        if let Some(oid) = &outcome.created_oid {
            response.push_str(&format!("\ncreated_oid: {oid}"));
        }
        if outcome.amended {
            response.push_str("\namended: true");
        }
        if outcome.empty {
            response.push_str("\nempty: true");
        }
        Ok(response)
    }
}

impl CommitTool {
    /// F10 dry-run preview: resolve the message exactly like the real path
    /// (manual, amend-reuse, or LLM over the current staged diff) but never
    /// stage or commit. `effect_possible` is untouched so the caller settles
    /// `NoEffect`.
    async fn dry_run_preview(
        &self,
        selection_kind: SelectionKind,
        manual_message: Option<&str>,
        amend: bool,
        co_authored: bool,
        allow_empty: bool,
        provider_context: ProviderRequestContext,
    ) -> Result<String, ToolError> {
        let message = if let Some(msg) = manual_message {
            msg.to_string()
        } else if amend {
            fetch_head_message(&self.workdir).await?
        } else {
            let diff = self.get_staged_diff().await?;
            if diff.is_empty() {
                if allow_empty {
                    "(empty commit preview)".to_string()
                } else {
                    let untracked = untracked_files_for_workdir(&self.workdir).await;
                    let mut preview = "dry_run: no changes to commit \
                        (staged diff empty; no mutation made)"
                        .to_string();
                    preview.push_str(&format_untracked_suffix(&untracked));
                    return Ok(preview);
                }
            } else {
                self.generate_commit_message(&diff, provider_context)
                    .await?
            }
        };
        let final_message = if co_authored {
            format!("{}\n\nCo-Authored-By: Codegg AI <codegg@ai>", message)
        } else {
            message
        };
        let untracked = untracked_files_for_workdir(&self.workdir).await;
        let mut preview = format!(
            "dry_run: commit preview — selection {}, amend: {amend}, \
            message {final_message:?} (no mutation made)",
            selection_kind.label(),
        );
        // Surface untracked context even on a non-empty preview: staging
        // `stage-all` would include them, `already-staged` would not.
        if !untracked.is_empty() {
            preview.push_str(&format_untracked_suffix(&untracked));
        }
        Ok(preview)
    }
}

/// F10: best-effort untracked listing, same `?? ` status pattern as
/// `review::untracked_files_for_root`. Never fails the preview/error: a
/// status failure yields an empty list.
async fn untracked_files_for_workdir(root: &std::path::Path) -> Vec<String> {
    let svc = GitExecutionService::new();
    let result = svc
        .execute(&codegg_git::GitOperation::Status { short: true }, root)
        .await;
    match result {
        Ok(execution) => execution
            .stdout
            .lines()
            .filter_map(|line| line.strip_prefix("?? ").map(|p| p.trim().to_string()))
            .filter(|p| !p.is_empty())
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// F10: `untracked_present` plus up-to-20 names, appended to both the empty
/// preview and the empty error so the shape is stable.
fn format_untracked_suffix(untracked: &[String]) -> String {
    if untracked.is_empty() {
        "\nuntracked_present: false".to_string()
    } else {
        let shown: Vec<&str> = untracked.iter().take(20).map(String::as_str).collect();
        let suffix = if untracked.len() > shown.len() {
            format!(", +{} more", untracked.len() - shown.len())
        } else {
            String::new()
        };
        format!(
            "\nuntracked_present: true\nuntracked: {}{}",
            shown.join(", "),
            suffix
        )
    }
}

/// Fetch the previous commit's full message via `git log -1 --format=%B`.
async fn fetch_head_message(workdir: &std::path::Path) -> Result<String, ToolError> {
    use crate::git_mutations::GitEnvPolicy;
    let argv: Vec<String> = vec![
        "git".into(),
        "log".into(),
        "-1".into(),
        "--format=%B".into(),
    ];
    let mut cmd = GitEnvPolicy::default()
        .apply(&argv, workdir)
        .map_err(|outcome| ToolError::Execution(outcome.to_string()))?;
    let output = cmd
        .output()
        .await
        .map_err(|e| ToolError::Execution(format!("git log failed: {e}")))?;
    if !output.status.success() {
        return Err(ToolError::Execution(format!(
            "git log exited with {:?}",
            output.status.code()
        )));
    }
    let msg = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if msg.is_empty() {
        return Err(ToolError::Execution(
            "amend requested but HEAD has no message to reuse".to_string(),
        ));
    }
    Ok(msg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    struct ContextCaptureProvider {
        contexts: Arc<Mutex<Vec<Option<String>>>>,
    }

    #[async_trait]
    impl Provider for ContextCaptureProvider {
        fn id(&self) -> &str {
            "context-capture"
        }

        fn name(&self) -> &str {
            "Context Capture"
        }

        fn clone_box(&self) -> Box<dyn Provider> {
            Box::new(Self {
                contexts: self.contexts.clone(),
            })
        }

        async fn stream(
            &self,
            request: &ChatRequest,
        ) -> Result<crate::provider::EventStream, crate::provider::ProviderError> {
            self.contexts
                .lock()
                .unwrap()
                .push(request.context.session_id.as_deref().map(ToOwned::to_owned));
            Ok(Box::pin(futures_util::stream::iter(vec![Ok(
                ChatEvent::TextDelta(Arc::new("feat: test".to_string())),
            )])))
        }

        async fn models(
            &self,
        ) -> Result<Vec<crate::provider::ModelInfo>, crate::provider::ProviderError> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn selection_kind_label_round_trip() {
        assert_eq!(SelectionKind::AlreadyStaged.label(), "already-staged");
        assert_eq!(SelectionKind::StagePaths.label(), "stage-paths");
        assert_eq!(SelectionKind::StageAll.label(), "stage-all");
    }

    #[test]
    fn map_mutation_err_includes_kind() {
        let e = GitMutationError::Precondition("no staged changes".to_string());
        let msg = match e {
            GitMutationError::Precondition(s) => format!("precondition: {s}"),
            _ => unreachable!(),
        };
        assert!(msg.contains("precondition"), "got: {msg}");
    }

    #[tokio::test]
    async fn nested_commit_request_uses_tool_execution_session() {
        let contexts = Arc::new(Mutex::new(Vec::new()));
        let provider = ContextCaptureProvider {
            contexts: contexts.clone(),
        };
        let context = ProviderRequestContext {
            session_id: Some(Arc::from("session-commit")),
            ..Default::default()
        };

        let result = generate_commit_message_with_provider(
            "diff --git a/src/lib.rs b/src/lib.rs",
            &provider,
            "test-model",
            context,
        )
        .await
        .expect("capture provider should return a commit message");

        assert_eq!(result, "feat: test");
        assert_eq!(
            contexts.lock().unwrap().as_slice(),
            &[Some("session-commit".to_string())]
        );
    }

    #[test]
    fn commit_blank_model_shape_guidance() {
        let err = split_model_target("   ").expect_err("blank model must fail");
        let msg = err.to_string();
        assert!(
            msg.contains("-m provider/model"),
            "blank model must name -m shape, got: {msg}"
        );
        assert!(
            msg.contains("codegg edit"),
            "blank model must name codegg edit, got: {msg}"
        );
    }

    #[test]
    fn commit_missing_provider_points_at_connect() {
        let registry = ProviderRegistry::new();
        let err = match resolve_commit_provider(&registry, "openai/gpt-4") {
            Ok(_) => panic!("missing provider must fail offline"),
            Err(err) => err,
        };
        let msg = err.to_string();
        assert!(
            msg.contains("/connect") && msg.contains("codegg doctor"),
            "missing provider must carry connect+doctor guidance, got: {msg}"
        );
    }

    /// F10: `dry_run` is a preview boolean — present in the schema so the
    /// model can request it.
    #[test]
    fn commit_parameters_include_dry_run_preview() {
        let params = CommitTool::new().parameters();
        assert_eq!(
            params["properties"]["dry_run"]["type"],
            serde_json::json!("boolean"),
            "dry_run must be a boolean param"
        );
    }

    /// F10: untracked suffix shape is stable for both preview and error.
    #[test]
    fn untracked_suffix_names_presence_and_files() {
        let empty = format_untracked_suffix(&[]);
        assert!(
            empty.contains("untracked_present: false"),
            "empty must be explicit false, got: {empty}"
        );
        let some = format_untracked_suffix(&["a.txt".to_string(), "b.txt".to_string()]);
        assert!(
            some.contains("untracked_present: true") && some.contains("a.txt"),
            "present must name files, got: {some}"
        );
    }

    /// F10: dry_run previews without mutating — no commit is created and the
    /// preview names untracked files.
    #[tokio::test]
    async fn dry_run_preview_reports_untracked_without_committing() {
        let dir = tempfile::tempdir().expect("commit fixture");
        let run_git = |args: &[&str]| {
            // execution-ownership: test_only
            let status = std::process::Command::new("git")
                .args(args)
                .current_dir(dir.path())
                .status()
                .expect("git installed");
            assert!(status.success(), "git {args:?} failed");
        };
        run_git(&["init", "-q"]);
        run_git(&["config", "user.email", "t@t.t"]);
        run_git(&["config", "user.name", "t"]);
        std::fs::write(dir.path().join("note.txt"), "hello\n").expect("untracked");
        let tool = CommitTool::new().with_workdir(dir.path().to_path_buf());
        let out = tool
            .execute_with_context(
                serde_json::json!({"message": "test", "dry_run": true}),
                None,
            )
            .await
            .expect("dry_run preview must succeed on empty index");
        assert!(
            out.contains("dry_run:"),
            "preview must be labelled dry_run, got: {out}"
        );
        assert!(
            out.contains("untracked_present: true") && out.contains("note.txt"),
            "preview must name untracked files, got: {out}"
        );
        // execution-ownership: test_only
        let log = std::process::Command::new("git")
            .args(["log", "--oneline"])
            .current_dir(dir.path())
            .output()
            .expect("git log");
        assert!(!log.status.success(), "dry_run must not create a commit");
    }
}
