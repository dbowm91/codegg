use async_trait::async_trait;
use serde_json::json;
use std::path::PathBuf;
use std::time::Duration;

use crate::error::ToolError;
use crate::git_mutation_projector::project_mutation;
use crate::git_mutations::{GitEnvPolicy, GitMutationError, GitMutationExecutor};
use crate::git_mutations_ops as gm_ops;
use crate::git_service::{GitExecutionService, GitPayload};
use crate::tool::backend::{StructuredToolResult, ToolExecutionContext};
use crate::tool::writer_fence::{
    acquire_writer_permit, settle_writer_fence, writer_fence_key, NativeEffectClass,
    WriterFenceOutcome,
};
use crate::tool::{Tool, ToolCategory};
use codegg_git::parse_git_argv;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChildGitPolicy {
    /// An isolated child may stage and commit its own work. Network,
    /// history-rewrite, remote/config, reset, clean, and recovery operations
    /// remain parent/operator authorities.
    LocalCommitOnly,
}

pub struct GitTool {
    timeout: Duration,
    workdir: PathBuf,
    run_store: Option<std::sync::Arc<dyn codegg_core::run_store::RunStore>>,
    child_policy: Option<ChildGitPolicy>,
    /// Refuse every invocation `codegg-git` does not classify as read-only.
    ///
    /// Set for an agent that declares `git_read_only`. It is enforced here, at
    /// the tool boundary, rather than only in the permission ruleset: a
    /// permission level answers "may this run?", while this answers "may this
    /// agent do this specific git call?", and only the tool sees the argv that
    /// distinguishes `branch` from `branch -d`.
    read_only_only: bool,
    /// Agent name for the refusal message. Never used for routing.
    agent_label: String,
    /// The private index publication backend.
    ///
    /// `None` means the `Add` mutation is refused rather than downgraded to
    /// the legacy in-place `git add` route.
    publication: Option<std::sync::Arc<crate::git_publication::GitIndexPublisher>>,
}

impl GitTool {
    pub fn new() -> Self {
        Self {
            timeout: Duration::from_secs(30),
            workdir: crate::tool::util::unresolved_workspace_root(),
            run_store: None,
            child_policy: None,
            read_only_only: false,
            agent_label: "unknown".to_string(),
            publication: None,
        }
    }

    /// Restrict this tool to read-only git, enforced per invocation.
    pub fn with_read_only_only(mut self, enabled: bool, agent_label: String) -> Self {
        self.read_only_only = enabled;
        self.agent_label = agent_label;
        self
    }

    pub fn with_workdir(mut self, dir: PathBuf) -> Self {
        self.workdir = dir;
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn with_run_store(
        mut self,
        store: std::sync::Arc<dyn codegg_core::run_store::RunStore>,
    ) -> Self {
        self.run_store = Some(store);
        self
    }

    pub fn with_child_policy(mut self, policy: ChildGitPolicy) -> Self {
        self.child_policy = Some(policy);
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

    /// Determine if this exact git invocation is read-only.
    ///
    /// The authority is `codegg-git`'s typed risk model, not the subcommand
    /// name. The previous name-only list classified `branch`, `tag`, `remote`,
    /// `stash`, and `worktree` as read-only, which meant `git branch -d x`,
    /// `git tag v1`, `git remote add`, and `git worktree add` all passed a
    /// read-only gate they never should have. Parsing the argv separates the
    /// list form from the mutate form because those share a name but not a
    /// risk.
    ///
    /// An unparseable argv is treated as **not** read-only: a gate that
    /// degrades open on input it does not understand is not a gate.
    fn invocation_is_read_only(subcommand: &str, args: &[String]) -> bool {
        let mut argv = vec!["git".to_string(), subcommand.to_string()];
        argv.extend_from_slice(args);
        match parse_git_argv(&argv) {
            Ok(operation) => {
                operation.is_read_only()
                    || (matches!(
                        &operation,
                        codegg_git::operation::GitOperation::ManagedGitArgv { .. }
                    ) && codegg_git::operation::subcommand_is_read_only(subcommand))
            }
            Err(_) => false,
        }
    }

    /// Try to execute a structured read via GitExecutionService.
    async fn try_structured_read(
        &self,
        subcommand: &str,
        args: &[String],
    ) -> Option<Result<String, ToolError>> {
        let full_argv = {
            let mut v = vec!["git".to_string(), subcommand.to_string()];
            v.extend_from_slice(args);
            v
        };

        let operation = parse_git_argv(&full_argv).ok()?;
        let service = GitExecutionService::new().with_timeout(self.timeout);
        let root = self.workdir.as_path();

        match service.execute(&operation, root).await {
            Ok(result) => Some(Ok(format_structured_result(subcommand, &result))),
            Err(_) => None, // Fall back to raw execution
        }
    }
}

impl Default for GitTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for GitTool {
    fn remote_class(&self) -> crate::tool::RemoteToolClass {
        crate::tool::RemoteToolClass::PerTarget
    }

    fn name(&self) -> &str {
        "git"
    }

    fn causal_contract(&self) -> Option<crate::tool_advisor::causal_frontier::ToolCausalContract> {
        crate::tool_advisor::causal_frontier::native_causal_contract("git")
    }

    fn description(&self) -> &str {
        "Execute git operations. Split: `git` owns summaries plus typed mutations and recovery (explicit workdir selects the checkout for mutations; defaults to the session workspace root when workdir is absent). Read-only subcommands (status, diff, log, show, blame, branch, tag, remote, worktree, stash, rev-parse, for-each-ref) return structured JSON results via egggit — but for bounded reads prefer `git_query` (status, diff, log, branches), which resolves the session workspace root, takes no workdir argument, and returns porcelain display plus JSON results. Prefer the typed `mutation` action (stage_paths, commit, branch_create, merge, revert, push, reset_hard, clean, …) for local, network, and destructive operations — they route through a snapshot-based executor with state-delta, env hardening, and RunStore persistence. For in-progress operations (merge/rebase/cherry-pick/revert), use `operation_state` (read) and `recover` (write: continue | abort | skip) — these inspect plumbing, refuse cross-operation misuse, and return a typed `RecoveryOutcome`. Conflicts are NOT auto-resolved: edit conflict markers in the worktree, `git add <path>` to stage the resolution, then run `recover` with `continue`."
    }

    fn parameters(&self) -> serde_json::Value {
        json!({
            "type": "object",
            "properties": {
                "subcommand": {
                    "type": "string",
                    "description": "Git subcommand (e.g., status, log, diff, branch, add, commit, checkout). May be empty when using the typed mutation API."
                },
                "args": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Arguments to pass to the git subcommand"
                },
                "mutation": {
                    "type": "string",
                    "enum": [
                        "stage_paths", "stage_all", "stage_tracked",
                        "unstage_paths", "unstage_all",
                        "commit", "commit_amend",
                        "branch_create", "branch_switch", "branch_create_and_switch", "branch_delete",
                        "detach",
                        "restore_worktree", "restore_staged", "restore_both",
                        "stash_push", "stash_apply", "stash_pop", "stash_drop",
                        "merge", "rebase", "cherry_pick", "revert", "abort",
                        "fetch", "pull", "push",
                        "remote_add", "remote_remove", "remote_set_url", "remote_rename",
                        "config_get", "config_set", "config_unset",
                        "reset_soft", "reset_mixed", "reset_hard", "reset_merge", "reset_keep",
                        "reset_paths",
                        "clean_preview", "clean"
                    ],
                    "description": "Typed mutation action. Preferred over raw subcommand for local mutations and network/destructive operations."
                },
                "recover": {
                    "type": "string",
                    "enum": ["continue", "abort", "skip"],
                    "description": "Operation-aware recovery action for an in-progress merge/rebase/cherry-pick/revert. Inspects the active operation state and refuses cross-operation misuse. Must be paired with NO subcommand/mutation (recover is mutually exclusive with both)."
                },
                "operation_state": {
                    "type": "boolean",
                    "description": "When true, the tool returns the typed in-progress operation state (merge/rebase/cherry-pick/revert/bisect/am/sequencer/none) plus conflicted paths and legal recovery actions instead of executing a subcommand. Mutually exclusive with `mutation`, `recover`, and `subcommand`."
                },
                "paths": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Repo-relative paths (used by stage_paths, unstage_paths, restore_*)"
                },
                "name": {
                    "type": "string",
                    "description": "Branch, tag, or stash name (used by branch_*, tag_*, stash_*)"
                },
                "target": {
                    "type": "string",
                    "description": "Revision (HEAD~1, branch, sha, etc.) for switch / detach / cherry-pick / revert / rebase from / merge"
                },
                "rev": {
                    "type": "string",
                    "description": "Revision expression for cherry-pick or revert"
                },
                "from": {
                    "type": "string",
                    "description": "Revision expression for merge (default current)"
                },
                "message": {
                    "type": "string",
                    "description": "Commit/merge message"
                },
                "no_edit": {
                    "type": "boolean",
                    "description": "Skip editor / keep conflict state for revert"
                },
                "force": {
                    "type": "boolean",
                    "description": "Force flag for branch_delete (lowercase -d → -D)"
                },
                "include_untracked": {
                    "type": "boolean",
                    "description": "Pass --include-untracked to stash push"
                },
                "keep_index": {
                    "type": "boolean",
                    "description": "Pass --keep-index to stash push"
                },
                "remote": {
                    "type": "string",
                    "description": "Remote name (fetch, pull, push, remote_*)"
                },
                "url": {
                    "type": "string",
                    "description": "URL (remote_add, remote_set_url, push)"
                },
                "old_name": {
                    "type": "string",
                    "description": "Old remote name (remote_rename)"
                },
                "refspecs": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Refspecs to fetch or push (fetch, push)"
                },
                "all": {
                    "type": "boolean",
                    "description": "Pass --all (fetch, push)"
                },
                "prune": {
                    "type": "boolean",
                    "description": "Pass --prune (fetch)"
                },
                "strategy": {
                    "type": "string",
                    "enum": ["ff-only", "rebase", "merge", "ff"],
                    "description": "Pull strategy (pull)"
                },
                "force_with_lease": {
                    "type": "boolean",
                    "description": "Pass --force-with-lease to push (safer than --force)"
                },
                "force_push": {
                    "type": "boolean",
                    "description": "Pass --force to push (DANGEROUS, requires explicit permission)"
                },
                "set_upstream": {
                    "type": "boolean",
                    "description": "Pass --set-upstream to push"
                },
                "key": {
                    "type": "string",
                    "description": "Config key (config_get, config_set, config_unset) — must be allowlisted"
                },
                "value": {
                    "type": "string",
                    "description": "Config value (config_set)"
                },
                "scope": {
                    "type": "string",
                    "enum": ["local", "global", "worktree"],
                    "description": "Config scope (default: local)"
                },
                "mode": {
                    "type": "string",
                    "enum": ["soft", "mixed", "hard", "merge", "keep"],
                    "description": "Reset mode (used by reset_* actions)"
                },
                "dry_run": {
                    "type": "boolean",
                    "description": "Preview only: commit returns the message preview without mutating; clean_preview equivalent for clean (default: false)"
                },
                "ignored": {
                    "type": "boolean",
                    "description": "Include ignored files (clean, clean_preview)"
                },
                "directories": {
                    "type": "boolean",
                    "description": "Remove untracked directories (clean, clean_preview)"
                },
                "workdir": {
                    "type": "string",
                    "description": "Working directory for git command (default: session workspace root; explicit workdir selects the checkout for mutations)"
                },
                "timeout": {
                    "type": "number",
                    "description": "Timeout in seconds (default: 30)"
                }
            },
            "required": []
        })
    }

    fn category(&self) -> ToolCategory {
        ToolCategory::Mutating
    }

    async fn execute(&self, input: serde_json::Value) -> Result<String, ToolError> {
        self.execute_inner(input, None).await
    }

    async fn execute_structured(
        &self,
        input: serde_json::Value,
        ctx: Option<ToolExecutionContext>,
    ) -> Result<StructuredToolResult, ToolError> {
        let output = self.execute_inner(input, ctx.as_ref()).await?;
        Ok(StructuredToolResult::legacy("git", output))
    }
}

impl GitTool {
    /// Shared execution body for [`Tool::execute`] (no audit context,
    /// older silent behavior) and [`Tool::execute_structured`]
    /// (threads the trusted context plus the shared emitter
    /// into the executor so each executed mutation emits the single
    /// `git_operation` event; read-only paths never emit).
    async fn execute_inner(
        &self,
        input: serde_json::Value,
        audit_ctx: Option<&ToolExecutionContext>,
    ) -> Result<String, ToolError> {
        let workdir = input["workdir"]
            .as_str()
            .map(PathBuf::from)
            .unwrap_or_else(|| self.workdir.clone());

        let timeout_secs = input["timeout"].as_u64().unwrap_or(30);
        let timeout = Duration::from_secs(timeout_secs);

        if !workdir.exists() {
            return Err(ToolError::Execution(format!(
                "working directory does not exist: {}",
                workdir.display()
            )));
        }

        // Typed mutation API — preferred over raw argv for local mutations.
        if let Some(mutation) = input["mutation"].as_str() {
            return self
                .dispatch_mutation(mutation, &input, &workdir, timeout_secs, audit_ctx)
                .await;
        }

        // Operation-state discovery — returns the typed active state.
        if input["operation_state"].as_bool().unwrap_or(false) {
            return self.dispatch_operation_state(&workdir, timeout_secs).await;
        }

        // Operation-aware recovery — continue/abort/skip.
        if let Some(recover) = input["recover"].as_str() {
            return self
                .dispatch_recover(recover, &workdir, timeout_secs, audit_ctx)
                .await;
        }

        let subcommand = input["subcommand"]
            .as_str()
            .ok_or_else(|| ToolError::Execution("missing 'subcommand' parameter".to_string()))?;

        let mut args: Vec<String> = input["args"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        // A10: `git(subcommand:"log", args:["log","-5"])` repeats the
        // subcommand inside `args` (`git log log -5`). Git then errors to
        // stderr while the wrapper reported empty output + exit 0. Strip
        // the duplicated leading subcommand so the read shares `git_query`
        // resolution instead of failing opaquely.
        if args.first().map(String::as_str) == Some(subcommand) {
            args.remove(0);
        }

        if self.read_only_only && !Self::invocation_is_read_only(subcommand, &args) {
            return Err(ToolError::Permission(format!(
                "agent '{}' is granted read-only git access; \
                 `git {}` is not a read-only operation",
                self.agent_label.clone(),
                subcommand
            )));
        }

        if self.child_policy.is_some() && !Self::invocation_is_read_only(subcommand, &args) {
            return Err(ToolError::Permission(
                "isolated child Git policy requires typed local stage/commit operations".into(),
            ));
        }

        // Try structured read for read-only operations
        if Self::invocation_is_read_only(subcommand, &args) {
            let tool = GitTool {
                timeout,
                workdir: workdir.clone(),
                run_store: self.run_store.clone(),
                child_policy: self.child_policy,
                read_only_only: self.read_only_only,
                agent_label: self.agent_label.clone(),
                publication: self.publication.clone(),
            };
            if let Some(result) = tool.try_structured_read(subcommand, &args).await {
                return result;
            }
        }

        // Fall back to raw execution. `args` stays owned here because the
        // read-only audit gate further down still classifies the invocation.
        let full_args = {
            let mut full = vec![subcommand.to_string()];
            full.extend(args.iter().cloned());
            full
        };

        tracing::info!(
            "Running git command in {}: git {:?}",
            workdir.display(),
            full_args
        );

        // Apply the shared Git env policy so the raw fallback path is
        // hardened identically to typed mutations, ending the prior
        // raw-fallback hardening gap (Phase F design limitation).
        let env_policy = GitEnvPolicy::default();
        let argv_for_run: Vec<String> = {
            let mut v = vec!["git".to_string()];
            v.extend(full_args.clone());
            v
        };

        let mut cmd = match env_policy.apply(&argv_for_run, &workdir) {
            Ok(command) => command,
            Err(outcome) => {
                if !Self::invocation_is_read_only(subcommand, &args) {
                    emit_raw_git_audit(audit_ctx, subcommand, "policy_blocked").await;
                }
                return Err(ToolError::Execution(outcome.to_string()));
            }
        };

        // The raw fallback is an untyped compatibility path: it has no typed
        // effect class, so the fence is told `Unknown` and refuses it under
        // a shared profile rather than let an unclassified effect write the
        // checkout. The permit is taken after the env policy accepted the
        // argv and before the command runs, and is held until the command
        // settles. A read-only invocation never takes one.
        let mutating = !Self::invocation_is_read_only(subcommand, &args);
        let permit = if mutating {
            let repo_root = resolve_repo_root_path(&workdir);
            acquire_writer_permit(
                audit_ctx,
                NativeEffectClass::Unknown,
                vec![repo_root.clone()],
                writer_fence_key(
                    &format!("raw:{subcommand}"),
                    std::slice::from_ref(&repo_root),
                    audit_ctx,
                ),
            )
            .await?
        } else {
            None
        };

        let output = match tokio::time::timeout(timeout, cmd.output()).await {
            Ok(Ok(output)) => Ok(output),
            Ok(Err(e)) => Err(ToolError::Execution(e.to_string())),
            Err(_) => {
                // Spawned then reaped by the deadline. Mutating
                // subcommands describe the timeout once; read-only
                // subcommands stay silent.
                if mutating {
                    emit_raw_git_audit(audit_ctx, subcommand, "timeout").await;
                }
                Err(ToolError::Timeout(format!(
                    "git command timed out after {timeout_secs}s"
                )))
            }
        };

        // The raw path has no state delta to offer, so the exit status is
        // the only evidence: a clean exit settles the permit, while a
        // failed or reaped command leaves the checkout in an unknown state
        // and parks the permit instead of releasing it.
        let outcome = match &output {
            Ok(output) if output.status.success() => WriterFenceOutcome::Settled,
            Ok(output) => WriterFenceOutcome::Unproven(format!(
                "git {subcommand} exited with code {}",
                output.status.code().unwrap_or(-1)
            )),
            Err(error) => WriterFenceOutcome::Unproven(error.to_string()),
        };
        settle_writer_fence(permit, outcome, output.is_err()).await?;
        let output = output?;

        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);

        let mut result = String::new();
        if !stdout.is_empty() {
            result.push_str(&stdout);
        }
        if !stderr.is_empty() {
            if !result.is_empty() {
                result.push_str("\n--- stderr ---\n");
            } else {
                result.push_str("--- stderr ---\n");
            }
            result.push_str(&stderr);
        }
        // A10: never report a false empty success — an empty stdout+stderr
        // body is marked explicitly so the agent does not read it as
        // evidence.
        if result.trim().is_empty() {
            result.push_str("(empty git output; check stderr/exit code — a duplicated subcommand in `args` is stripped automatically)");
        }

        result.push_str(&format!(
            "\n\n[exit code: {}]",
            output.status.code().unwrap_or(-1)
        ));

        // The raw fallback executes real mutations outside the
        // typed executor, so it owns their single `git_operation`
        // event here. Read-only subcommands never emit.
        if !Self::invocation_is_read_only(subcommand, &args) {
            let terminal = if output.status.success() {
                "completed"
            } else {
                "rejected"
            };
            emit_raw_git_audit(audit_ctx, subcommand, terminal).await;
        }

        Ok(result)
    }
}

impl GitTool {
    /// Dispatch a typed mutation action. All branches run through the
    /// shared `GitMutationExecutor`, which captures snapshots, computes
    /// state deltas, and applies env hardening. When `audit_ctx` carries
    /// the threaded audit pair, the executor emits the single
    /// `git_operation` event for the executed transition.
    ///
    /// A mutating action takes the checkout writer permit
    /// immediately before the dispatch and holds it until the effect
    /// settles, so a checkout this run does not own is refused *before* the
    /// first index, worktree, ref or config effect. A read-only action
    /// takes no permit at all and is never refused by the fence.
    async fn dispatch_mutation(
        &self,
        mutation: &str,
        input: &serde_json::Value,
        workdir: &std::path::Path,
        timeout_secs: u64,
        audit_ctx: Option<&ToolExecutionContext>,
    ) -> Result<String, ToolError> {
        if matches!(self.child_policy, Some(ChildGitPolicy::LocalCommitOnly))
            && !matches!(
                mutation,
                "stage_paths"
                    | "stage_all"
                    | "stage_tracked"
                    | "unstage_paths"
                    | "unstage_all"
                    | "commit"
            )
        {
            return Err(ToolError::Permission(format!(
                "isolated child Git policy denies mutation '{mutation}'"
            )));
        }

        // One resolution of the repository root, shared by the fence
        // target, the typed executor and the RunStore record, so the fence
        // contains exactly the checkout the action writes.
        let repo_root = resolve_repo_root_path(workdir);

        if !typed_mutation_mutates(mutation) {
            // A read-only action writes nothing: no permit, no refusal.
            return self
                .run_typed_mutation(
                    mutation,
                    input,
                    workdir,
                    timeout_secs,
                    audit_ctx,
                    &repo_root,
                )
                .await
                .map(|report| report.output)
                .map_err(GitDispatchError::into_tool_error);
        }

        let permit = acquire_writer_permit(
            audit_ctx,
            NativeEffectClass::GitMutation,
            vec![repo_root.clone()],
            writer_fence_key(mutation, std::slice::from_ref(&repo_root), audit_ctx),
        )
        .await?;

        let result = self
            .run_typed_mutation(
                mutation,
                input,
                workdir,
                timeout_secs,
                audit_ctx,
                &repo_root,
            )
            .await;

        let outcome = match &result {
            Ok(report) if report.changed => WriterFenceOutcome::Settled,
            Ok(_) => WriterFenceOutcome::NoEffect,
            Err(error) => error.fence_outcome(),
        };
        settle_writer_fence(permit, outcome, result.is_err()).await?;
        result
            .map(|report| report.output)
            .map_err(GitDispatchError::into_tool_error)
    }

    /// The typed mutation dispatch itself.
    ///
    /// Split out of [`Self::dispatch_mutation`] so the writer permit can be
    /// held *around* the whole effect: every exit path, including the
    /// early refusals inside an action arm, returns here and is settled by
    /// the caller.
    async fn run_typed_mutation(
        &self,
        mutation: &str,
        input: &serde_json::Value,
        workdir: &std::path::Path,
        timeout_secs: u64,
        audit_ctx: Option<&ToolExecutionContext>,
        repo_root: &std::path::Path,
    ) -> Result<TypedMutationReport, GitDispatchError> {
        let exec = GitMutationExecutor::new()
            .with_env_policy(GitEnvPolicy::default())
            .with_timeout(Duration::from_secs(timeout_secs.max(1)));
        // Thread the daemon-built audit pair so the executed
        // mutation emits the single executor-owned `git_operation`
        // event. Absent in legacy/harness callers (silent).
        let exec = match audit_ctx.and_then(|ctx| ctx.live_audit_hook()) {
            Some((audit, emitter)) => exec
                .with_execution_audit(audit.clone())
                .with_audit_emitter(emitter.clone()),
            None => exec,
        };
        let exec = match audit_ctx.and_then(|ctx| ctx.execution_authorization.clone()) {
            Some(authorization) => exec.with_execution_authorization(authorization),
            None => exec,
        };
        // The `Add` mutation publishes the repository index through the
        // private index publication backend.
        let exec = match self.publication.clone() {
            Some(publication) => exec.with_publication(publication),
            None => exec,
        };
        let paths = || -> Vec<String> {
            input["paths"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default()
        };
        let name = input["name"].as_str();
        let target = input["target"].as_str();
        let rev = input["rev"].as_str();
        let from = input["from"].as_str();
        let _ = from; // reserved for future merge --from support
        let message = input["message"].as_str();
        let no_edit = input["no_edit"].as_bool().unwrap_or(false);
        let force = input["force"].as_bool().unwrap_or(false);
        let include_untracked = input["include_untracked"].as_bool().unwrap_or(false);
        let keep_index = input["keep_index"].as_bool().unwrap_or(false);

        // Phase E parameters (network, config, destructive).
        let remote = input["remote"].as_str();
        let url = input["url"].as_str();
        let old_name = input["old_name"].as_str();
        let all = input["all"].as_bool().unwrap_or(false);
        let prune = input["prune"].as_bool().unwrap_or(false);
        let strategy = input["strategy"].as_str();
        let force_with_lease = input["force_with_lease"].as_bool().unwrap_or(false);
        let force_push = input["force_push"].as_bool().unwrap_or(false);
        let set_upstream = input["set_upstream"].as_bool().unwrap_or(false);
        let refspecs: Vec<String> = input["refspecs"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let key = input["key"].as_str();
        let value = input["value"].as_str();
        let scope = input["scope"].as_str();
        let dry_run = input["dry_run"].as_bool().unwrap_or(false);
        let ignored = input["ignored"].as_bool().unwrap_or(false);
        let directories = input["directories"].as_bool().unwrap_or(false);

        let result = match mutation {
            "stage_paths" => gm_ops::stage_paths(&exec, workdir, paths()).await,
            "stage_all" => gm_ops::stage_all(&exec, workdir).await,
            "stage_tracked" => gm_ops::stage_tracked(&exec, workdir).await,
            "unstage_paths" => gm_ops::unstage_paths(&exec, workdir, paths()).await,
            "unstage_all" => gm_ops::unstage_all(&exec, workdir).await,
            "commit" => {
                let sel = if !paths().is_empty() {
                    crate::git_mutations::CommitSelection::StagePaths(paths())
                } else {
                    crate::git_mutations::CommitSelection::StageAll
                };
                let msg = message
                    .ok_or_else(|| {
                        GitDispatchError::BeforeEffect(ToolError::Execution(
                            "commit requires 'message' parameter".to_string(),
                        ))
                    })?
                    .to_string();
                if dry_run {
                    return Ok(TypedMutationReport {
                        output: format!(
                            "dry_run: commit preview — message {msg:?}, selection {sel:?} (no mutation made)"
                        ),
                        changed: false,
                    });
                }
                gm_ops::commit_with_selection(
                    &exec,
                    workdir,
                    sel,
                    &msg,
                    false,
                    input["allow_empty"].as_bool().unwrap_or(false),
                )
                .await
                .map(|o| o.mutation)
            }
            "commit_amend" => {
                let msg = message.unwrap_or("HEAD");
                if dry_run {
                    return Ok(TypedMutationReport {
                        output: format!(
                            "dry_run: commit_amend preview — message {msg:?} (no mutation made)"
                        ),
                        changed: false,
                    });
                }
                gm_ops::commit_with_selection(
                    &exec,
                    workdir,
                    crate::git_mutations::CommitSelection::AlreadyStaged,
                    msg,
                    true,
                    input["allow_empty"].as_bool().unwrap_or(false),
                )
                .await
                .map(|o| o.mutation)
            }
            "branch_create" => {
                let n = require_mutation_param(name, "name")?;
                gm_ops::branch_create(&exec, workdir, n, target, force).await
            }
            "branch_switch" => {
                let n = require_mutation_param(name, "name")?;
                gm_ops::switch_branch(&exec, workdir, n, force).await
            }
            "branch_create_and_switch" => {
                let n = require_mutation_param(name, "name")?;
                gm_ops::create_and_switch(&exec, workdir, n, target).await
            }
            "branch_delete" => {
                let n = require_mutation_param(name, "name")?;
                gm_ops::branch_delete(&exec, workdir, n, force).await
            }
            "detach" => {
                let t = require_mutation_param(target, "target")?;
                gm_ops::detach_at(&exec, workdir, t).await
            }
            "restore_worktree" => gm_ops::restore_worktree(&exec, workdir, paths(), target).await,
            "restore_staged" => gm_ops::restore_staged(&exec, workdir, paths()).await,
            "restore_both" => gm_ops::restore_both(&exec, workdir, paths(), target).await,
            "stash_push" => {
                gm_ops::stash_push(&exec, workdir, message, include_untracked, Vec::new()).await
            }
            "stash_apply" => {
                let n = name.unwrap_or("stash@{0}");
                gm_ops::stash_apply(&exec, workdir, Some(n), keep_index).await
            }
            "stash_pop" => {
                let n = name.unwrap_or("stash@{0}");
                gm_ops::stash_pop(&exec, workdir, Some(n), keep_index).await
            }
            "stash_drop" => {
                let n = require_mutation_param(name, "name")?;
                gm_ops::stash_drop(&exec, workdir, n).await
            }
            "merge" => {
                let revs = match target {
                    Some(t) => vec![t.to_string()],
                    None => vec!["HEAD".to_string()],
                };
                gm_ops::merge(
                    &exec,
                    workdir,
                    revs,
                    input["no_ff"].as_bool().unwrap_or(false),
                    None,
                )
                .await
            }
            "rebase" => {
                let upstream = target.map(String::from);
                gm_ops::rebase(&exec, workdir, upstream.as_deref(), upstream.as_deref()).await
            }
            "cherry_pick" => {
                let revs = rev
                    .map(|r| vec![r.to_string()])
                    .or_else(|| target.map(|t| vec![t.to_string()]))
                    .ok_or_else(|| branch_param("rev"))?;
                gm_ops::cherry_pick(&exec, workdir, revs).await
            }
            "revert" => {
                let revs = rev
                    .map(|r| vec![r.to_string()])
                    .or_else(|| target.map(|t| vec![t.to_string()]))
                    .ok_or_else(|| branch_param("rev"))?;
                gm_ops::revert(&exec, workdir, revs, no_edit).await
            }
            "abort" => gm_ops::abort_in_progress(&exec, workdir).await,

            // ---- Phase E: network operations ----
            "fetch" => {
                crate::git_network_ops::fetch(&exec, workdir, remote, refspecs, prune, all).await
            }
            "pull" => {
                let pull_strategy = match strategy {
                    Some("ff-only") => crate::git_network_ops::PullStrategy::FastForwardOnly,
                    Some("rebase") => crate::git_network_ops::PullStrategy::Rebase,
                    Some("merge") => crate::git_network_ops::PullStrategy::Merge,
                    Some("ff") => crate::git_network_ops::PullStrategy::FastForwardOnly,
                    None => crate::git_network_ops::PullStrategy::Merge,
                    Some(other) => {
                        return Err(GitDispatchError::BeforeEffect(ToolError::Execution(
                            format!("unknown pull strategy: {other}"),
                        )));
                    }
                };
                crate::git_network_ops::pull(&exec, workdir, remote, target, pull_strategy, false)
                    .await
            }
            "push" => {
                let push_force = if force_push {
                    crate::git_network_ops::PushForce::Force
                } else if force_with_lease {
                    crate::git_network_ops::PushForce::ForceWithLease { expected_sha: None }
                } else {
                    crate::git_network_ops::PushForce::Normal
                };
                let req = crate::git_network_ops::PushRequest {
                    remote: remote.map(String::from),
                    branch: target.map(String::from),
                    set_upstream,
                    force: push_force,
                    tags: all,
                    delete: false,
                    dry_run: false,
                };
                crate::git_network_ops::push(&exec, workdir, req).await
            }

            // ---- Phase E: remote management ----
            "remote_add" => {
                let r = remote.ok_or_else(|| branch_param("remote"))?;
                let u = url.ok_or_else(|| branch_param("url"))?;
                crate::git_network_ops::remote_add(&exec, workdir, r, u).await
            }
            "remote_remove" => {
                let r = remote.ok_or_else(|| branch_param("remote"))?;
                crate::git_network_ops::remote_remove(&exec, workdir, r).await
            }
            "remote_set_url" => {
                let r = remote.ok_or_else(|| branch_param("remote"))?;
                let u = url.ok_or_else(|| branch_param("url"))?;
                crate::git_network_ops::remote_set_url(&exec, workdir, r, u, false).await
            }
            "remote_rename" => {
                let r = remote.ok_or_else(|| branch_param("remote"))?;
                let o = old_name.ok_or_else(|| branch_param("old_name"))?;
                crate::git_network_ops::remote_rename(&exec, workdir, o, r).await
            }

            // ---- Phase E: git config ----
            "config_get" => {
                let k = key.ok_or_else(|| branch_param("key"))?;
                let local = scope_unwrap_local(scope)?;
                crate::git_network_ops::config_get(&exec, workdir, k, local).await
            }
            "config_set" => {
                let k = key.ok_or_else(|| branch_param("key"))?;
                let v = value.ok_or_else(|| branch_param("value"))?;
                let local = scope_unwrap_local(scope)?;
                crate::git_network_ops::config_set(&exec, workdir, k, v, local).await
            }
            "config_unset" => {
                let k = key.ok_or_else(|| branch_param("key"))?;
                let local = scope_unwrap_local(scope)?;
                crate::git_network_ops::config_unset(&exec, workdir, k, local).await
            }

            // ---- Phase E: destructive reset/clean ----
            "reset_soft" => {
                let t = target.unwrap_or("HEAD");
                crate::git_network_ops::reset_soft(&exec, workdir, Some(t)).await
            }
            "reset_mixed" => {
                let t = target.unwrap_or("HEAD");
                crate::git_network_ops::reset_mixed(&exec, workdir, Some(t)).await
            }
            "reset_hard" => {
                let t = target.ok_or_else(|| branch_param("target"))?;
                crate::git_network_ops::reset_hard(&exec, workdir, Some(t)).await
            }
            "reset_merge" => {
                let t = target.ok_or_else(|| branch_param("target"))?;
                crate::git_network_ops::reset_merge(&exec, workdir, Some(t)).await
            }
            "reset_keep" => {
                let t = target.ok_or_else(|| branch_param("target"))?;
                crate::git_network_ops::reset_keep(&exec, workdir, Some(t)).await
            }
            "reset_paths" => crate::git_network_ops::reset_paths(&exec, workdir, paths()).await,
            "clean_preview" => {
                let _ = (ignored, directories);
                let preview = crate::git_network_ops::clean_preview(&exec, workdir, paths())
                    .await
                    .map_err(map_mutation_err)?;
                let mut out = String::new();
                if preview.is_empty() {
                    out.push_str("clean preview: nothing to remove\n");
                } else {
                    out.push_str(&format!(
                        "clean preview: {} entries would be removed\n",
                        preview.len()
                    ));
                    for entry in &preview.entries {
                        out.push_str(&format!("  - {} ({:?})\n", entry.path, entry.kind));
                    }
                }
                return Ok(TypedMutationReport {
                    output: out,
                    changed: false,
                });
            }
            "clean" => {
                let req = crate::git_network_ops::CleanRequest {
                    force: !dry_run,
                    dirs: directories,
                    ignored,
                    paths: paths(),
                };
                if req.is_broad() {
                    return Err(GitDispatchError::BeforeEffect(ToolError::Execution(
                        "broad ignored cleanup (clean --include-ignored at root) is rejected \
                         by policy; scope to specific paths or remove --ignored"
                            .to_string(),
                    )));
                }
                if dry_run {
                    let preview =
                        crate::git_network_ops::clean_preview(&exec, workdir, req.paths.clone())
                            .await
                            .map_err(map_mutation_err)?;
                    let mut out = String::new();
                    if preview.is_empty() {
                        out.push_str("clean preview: nothing to remove\n");
                    } else {
                        out.push_str(&format!(
                            "clean preview: {} entries would be removed\n",
                            preview.len()
                        ));
                        for entry in &preview.entries {
                            out.push_str(&format!("  - {} ({:?})\n", entry.path, entry.kind));
                        }
                    }
                    return Ok(TypedMutationReport {
                        output: out,
                        changed: false,
                    });
                }
                crate::git_network_ops::clean(&exec, workdir, req).await
            }

            other => {
                return Err(GitDispatchError::BeforeEffect(ToolError::Execution(
                    format!("unknown mutation action: {other}"),
                )))
            }
        }
        .map_err(map_mutation_err)?;
        // Best-effort persistence to RunStore. The repository root is the one
        // the fence already contained, so the record and the write agree.
        let result_opt = crate::git_run_store::persist_mutation(
            &self.run_store,
            &result,
            workdir,
            repo_root,
            "git_native",
            Some(mutation.to_string()),
        )
        .await;
        if result_opt.is_none() {
            tracing::warn!("failed to persist git mutation to RunStore");
        }
        Ok(TypedMutationReport {
            output: project_mutation(&result),
            changed: typed_mutation_mutates(mutation),
        })
    }

    /// Inspect the active operation state via `egggit::detect_operation_state_for_root`.
    /// Returns a typed string describing the active operation family,
    /// the typed label, and the legal recovery actions.
    async fn dispatch_operation_state(
        &self,
        workdir: &std::path::Path,
        _timeout_secs: u64,
    ) -> Result<String, ToolError> {
        let state = egggit::detect_operation_state_for_root(workdir)
            .map_err(|e| ToolError::Execution(format!("operation-state probe failed: {e}")))?
            .into_value();
        let available_actions: Vec<&'static str> = state
            .available_actions()
            .into_iter()
            .map(|a| a.label())
            .collect();
        let label = state.label();
        let family = state.family().label();
        let mut out = String::new();
        out.push_str(&format!("operation state: {family}\n"));
        out.push_str(&format!("label: {label}\n"));
        let actions_str = if available_actions.is_empty() {
            "<none>".to_string()
        } else {
            available_actions.join(", ")
        };
        out.push_str(&format!("available_actions: {actions_str}\n"));
        Ok(out)
    }

    /// Run an operation-aware recovery action (continue | abort | skip).
    ///
    /// Threads the audit pair like [`Self::dispatch_mutation`]: the
    /// executed recovery transition emits one `git_operation` event
    /// through the shared executor.
    async fn dispatch_recover(
        &self,
        action: &str,
        workdir: &std::path::Path,
        timeout_secs: u64,
        audit_ctx: Option<&ToolExecutionContext>,
    ) -> Result<String, ToolError> {
        let parsed_action = match action {
            "continue" => egggit::RecoveryAction::Continue,
            "abort" => egggit::RecoveryAction::Abort,
            "skip" => egggit::RecoveryAction::Skip,
            other => {
                return Err(ToolError::Execution(format!(
                    "unknown recover action: {other} (expected continue | abort | skip)"
                )));
            }
        };
        let exec = GitMutationExecutor::new()
            .with_env_policy(GitEnvPolicy::default())
            .with_timeout(Duration::from_secs(timeout_secs.max(1)));
        // Same audit pairing as mutations; the recovery
        // transition emits one `git_operation` event.
        let exec = match audit_ctx.and_then(|ctx| ctx.live_audit_hook()) {
            Some((audit, emitter)) => exec
                .with_execution_audit(audit.clone())
                .with_audit_emitter(emitter.clone()),
            None => exec,
        };
        let exec = match audit_ctx.and_then(|ctx| ctx.execution_authorization.clone()) {
            Some(authorization) => exec.with_execution_authorization(authorization),
            None => exec,
        };
        let result = match parsed_action {
            egggit::RecoveryAction::Continue => {
                crate::git_recovery::continue_in_progress(&exec, workdir).await
            }
            egggit::RecoveryAction::Abort => {
                crate::git_recovery::abort_in_progress_typed(&exec, workdir).await
            }
            egggit::RecoveryAction::Skip => {
                crate::git_recovery::skip_in_progress(&exec, workdir).await
            }
        };
        let result = result.map_err(map_mutation_err)?;
        let repo_root = crate::git_mutations::resolve_repo_root(workdir)
            .map(|r| r.as_path().to_path_buf())
            .unwrap_or_else(|_| workdir.to_path_buf());
        // Phase F: detect the family BEFORE the action so we can label
        // the projection accurately even when the action is a no-op.
        let family = egggit::detect_operation_state_for_root(workdir)
            .map(|fact| fact.into_value().family().label().to_string())
            .unwrap_or_else(|_| "none".to_string());
        let persisted_run_id = crate::git_run_store::persist_recovery(
            &self.run_store,
            &result,
            workdir,
            &repo_root,
            action,
        )
        .await;
        if persisted_run_id.is_none() && self.run_store.is_some() {
            tracing::warn!("git recovery completed but its RunStore record was not persisted");
        }
        Ok(crate::git_mutation_projector::project_recovery(
            &result, action, &family,
        ))
    }
}

fn branch_param(label: &str) -> ToolError {
    ToolError::Execution(format!("mutation requires '{label}' parameter"))
}

/// A missing mutation parameter is refused *before* any effect, so it
/// releases the checkout rather than parking it.
fn require_mutation_param<T>(value: Option<T>, label: &str) -> Result<T, GitDispatchError> {
    value.ok_or_else(|| GitDispatchError::BeforeEffect(branch_param(label)))
}

// ---------------------------------------------------------------------------
// The checkout writer fence
// ---------------------------------------------------------------------------

/// The outcome of one typed Git mutation.
///
/// `changed` records whether the action was one that writes to the checkout.
/// A read-only action reports `false` and never takes a permit.
#[derive(Debug, Clone)]
struct TypedMutationReport {
    output: String,
    changed: bool,
}

/// Why a typed Git mutation did not complete.
///
/// The distinction is what the writer permit's release evidence depends on:
/// a refusal *before* any effect proves the checkout is untouched, while a
/// failure *during* the effect leaves the checkout in an unknown state and
/// must park the permit rather than free it.
#[derive(Debug)]
enum GitDispatchError {
    /// Refused before any index, worktree, ref or config effect.
    BeforeEffect(ToolError),
    /// The effect was attempted and failed; the checkout may be partly
    /// changed.
    AfterEffect(ToolError),
}

impl From<ToolError> for GitDispatchError {
    /// The default is the *safe* reading: a Git command that failed may have
    /// applied part of its effect, so the checkout is treated as changed.
    /// Pre-effect refusals are marked explicitly.
    fn from(error: ToolError) -> Self {
        Self::AfterEffect(error)
    }
}

impl GitDispatchError {
    fn into_tool_error(self) -> ToolError {
        match self {
            Self::BeforeEffect(error) | Self::AfterEffect(error) => error,
        }
    }

    /// The release evidence this failure supports.
    fn fence_outcome(&self) -> WriterFenceOutcome {
        match self {
            Self::BeforeEffect(_) => WriterFenceOutcome::NoEffect,
            Self::AfterEffect(error) => WriterFenceOutcome::Unproven(error.to_string()),
        }
    }
}

/// Whether a typed mutation writes to the checkout.
///
/// A read-only action takes no permit and is never refused by the fence:
/// readers overlap freely, and a read is not a write.
fn typed_mutation_mutates(mutation: &str) -> bool {
    !matches!(mutation, "config_get" | "clean_preview")
}

/// The repository root a mutation operates on.
///
/// This is the same resolution the typed executor uses, so the fence
/// contains exactly the checkout the action writes. When the path is not a
/// repository the action cannot succeed either, so the path itself is the
/// honest target.
fn resolve_repo_root_path(workdir: &std::path::Path) -> std::path::PathBuf {
    crate::git_mutations::resolve_repo_root(workdir)
        .map(|root| root.as_path().to_path_buf())
        .unwrap_or_else(|_| workdir.to_path_buf())
}

/// Emit one structural `git_operation` event for a raw-fallback
/// mutation, or stay silent.
///
/// The raw path executes without snapshots, so there is no post-state
/// digest: the idempotency scope binds (label, empty ref digest,
/// outcome). The label is the subcommand token only when it is a
/// bounded `[a-z-]` token; anything else becomes `unknown` so caller
/// input can never widen the audit vocabulary. Read-only subcommands
/// never reach this function.
async fn emit_raw_git_audit(
    audit_ctx: Option<&ToolExecutionContext>,
    subcommand: &str,
    outcome_label: &str,
) {
    let Some(ctx) = audit_ctx else { return };
    let Some((audit, emitter)) = ctx.live_audit_hook() else {
        return;
    };
    let valid = !subcommand.is_empty()
        && subcommand.len() <= 32
        && subcommand
            .chars()
            .all(|c| c.is_ascii_lowercase() || c == '-');
    let label = if valid { subcommand } else { "unknown" };
    let ref_digest = codegg_core::audit_instrumentation::structural_digest(b"");
    let scope = format!("{label}|{ref_digest}|{outcome_label}");
    crate::git_mutations::emit_git_operation_parts(
        audit,
        emitter,
        label,
        &ref_digest,
        outcome_label,
        &scope,
    )
    .await;
}

/// Resolve the `scope` JSON parameter (local | global | worktree) into
/// the local-only boolean expected by git_network_ops.
///
/// Anything other than `local` is rejected because Phase E intentionally
/// disallows global config writes (those belong in `~/.gitconfig`
/// outside the repo boundary).
fn scope_unwrap_local(scope: Option<&str>) -> Result<bool, ToolError> {
    match scope {
        None | Some("local") => Ok(true),
        Some(other) => Err(ToolError::Execution(format!(
            "unsupported config scope '{other}'; only 'local' is allowed"
        ))),
    }
}

fn map_mutation_err(e: GitMutationError) -> ToolError {
    match e {
        GitMutationError::Policy(outcome) => ToolError::Execution(outcome.to_string()),
        GitMutationError::Precondition(s) => ToolError::Execution(format!("precondition: {s}")),
        GitMutationError::Path(s) => ToolError::Execution(format!("path: {s}")),
        GitMutationError::Ref(s) => ToolError::Execution(format!("ref: {s}")),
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

/// Format a structured git execution result into a human-readable string.
fn format_structured_result(
    _subcommand: &str,
    result: &crate::git_service::GitExecutionResult,
) -> String {
    let mut output = String::new();

    match &result.payload {
        Some(GitPayload::Status(status)) => {
            output.push_str(&format!("Branch: {}\n", status.branch));
            output.push_str(&format!(
                "HEAD: {}\n",
                status.commit_hash.as_deref().unwrap_or("unknown")
            ));
            output.push_str(&format!(
                "Dirty: {}\n",
                if status.is_dirty { "yes" } else { "no" }
            ));
            if status.stash_count > 0 {
                output.push_str(&format!("Stashes: {}\n", status.stash_count));
            }
        }
        Some(GitPayload::DiffSummary(summary)) => {
            output.push_str(&format!(
                "{} file(s) changed, +{} -{}\n",
                summary.files_changed, summary.insertions, summary.deletions
            ));
            for file in &summary.files {
                output.push_str(&format!("  {} ({})\n", file.path, file.kind));
            }
        }
        Some(GitPayload::DiffText(text)) => {
            output.push_str(text);
        }
        Some(GitPayload::DiffResult(result)) => {
            output.push_str(&format!(
                "{} file(s) changed, +{} -{}\n",
                result.files.len(),
                result.total_insertions,
                result.total_deletions
            ));
            for file in &result.files {
                let binary = if file.is_binary { " [binary]" } else { "" };
                let rename = file
                    .old_path
                    .as_deref()
                    .map(|old| format!(" (was {})", old))
                    .unwrap_or_default();
                output.push_str(&format!(
                    "  {} ({}){}{}\n",
                    file.path, file.kind, rename, binary
                ));
            }
        }
        Some(GitPayload::Show(show)) => {
            let short_hash = if show.hash.len() > 7 {
                &show.hash[..7]
            } else {
                &show.hash
            };
            output.push_str(&format!("commit {}\n", short_hash));
            output.push_str(&format!("Author: {}\n", show.author));
            output.push_str(&format!("Date: {}\n\n", show.date));
            output.push_str(&format!("{}\n\n", show.message));
            if !show.files.is_empty() {
                output.push_str(&format!("{} file(s) changed\n", show.files.len()));
            }
            if !show.patch.is_empty() {
                output.push_str(&show.patch);
            }
        }
        Some(GitPayload::Log(commits)) => {
            for commit in commits {
                output.push_str(&format!(
                    "{} {}\n",
                    &commit.hash[..7.min(commit.hash.len())],
                    commit.message
                ));
            }
        }
        Some(GitPayload::Branches(branches)) => {
            for branch in branches {
                let marker = if branch.current { "* " } else { "  " };
                output.push_str(&format!("{}{}\n", marker, branch.name));
            }
        }
        Some(GitPayload::Tags(tags)) => {
            for tag in tags {
                output.push_str(&format!("{}\n", tag));
            }
        }
        Some(GitPayload::Remotes(remotes)) => {
            for remote in remotes {
                if let Some(url) = &remote.url {
                    output.push_str(&format!("{}\t{}\n", remote.name, url));
                } else {
                    output.push_str(&format!("{}\n", remote.name));
                }
            }
        }
        Some(GitPayload::Worktrees(worktrees)) => {
            for wt in worktrees {
                let marker = if wt.is_current { "* " } else { "  " };
                output.push_str(&format!("{}{} ({})\n", marker, wt.path, wt.branch));
            }
        }
        Some(GitPayload::Stashes(stashes)) => {
            for stash in stashes {
                let msg = stash.message.as_deref().unwrap_or("");
                output.push_str(&format!("{}: {}\n", stash.ref_name, msg));
            }
        }
        Some(GitPayload::ChangedFiles(files)) => {
            for file in files {
                output.push_str(&format!("{} ({})\n", file.path, file.kind));
            }
        }
        _ => {
            // Fall back to raw output
            output.push_str(&result.stdout);
        }
    }

    if !result.stderr.is_empty() {
        output.push_str("\n--- stderr ---\n");
        output.push_str(&result.stderr);
    }

    output.push_str(&format!("\n\n[exit code: {}]", result.exit_code));
    output
}

#[cfg(test)]
mod schema_tests {
    //! Schema snapshot tests for the `git` tool.
    //!
    //! These tests pin the model-facing schema in two forms: the JSON
    //! `properties`/`enum` surface (intended for snapshot diffing in code
    //! review) and a high-level structural shape (intended for catching
    //! accidental breaking changes such as the removal of the
    //! `operation_state` parameter or a regression that turns the
    //! `mutation` enum back into a free string).

    use super::*;
    use serde_json::Value;

    fn params() -> Value {
        GitTool::new().parameters()
    }

    #[test]
    fn unsupported_config_scopes_fail_closed() {
        assert!(scope_unwrap_local(None).unwrap());
        assert!(scope_unwrap_local(Some("local")).unwrap());
        assert!(scope_unwrap_local(Some("global")).is_err());
        assert!(scope_unwrap_local(Some("worktree")).is_err());
    }

    #[test]
    fn mutation_enum_includes_phase_f_recovery_aliases() {
        let schema = params();
        let mutation_enum = schema["properties"]["mutation"]["enum"]
            .as_array()
            .expect("mutation.enum should be an array");
        let names: Vec<&str> = mutation_enum.iter().filter_map(|v| v.as_str()).collect();
        // Local mutations (Phase D)
        assert!(names.contains(&"merge"), "merge mutation missing");
        assert!(names.contains(&"rebase"), "rebase mutation missing");
        assert!(
            names.contains(&"cherry_pick"),
            "cherry_pick mutation missing"
        );
        assert!(names.contains(&"revert"), "revert mutation missing");
        assert!(names.contains(&"abort"), "abort mutation missing");
        // Network mutations (Phase E)
        assert!(names.contains(&"fetch"), "fetch mutation missing");
        assert!(names.contains(&"push"), "push mutation missing");
        // Destructive (Phase E)
        assert!(names.contains(&"reset_hard"), "reset_hard mutation missing");
        assert!(names.contains(&"clean"), "clean mutation missing");
        // Counted: maintain a healthy pressure on the schema's stability.
        assert!(
            names.len() >= 35,
            "expected at least 35 mutation actions, got {}: {names:?}",
            names.len()
        );
    }

    #[test]
    fn recover_parameter_present_with_canonical_enum() {
        let schema = params();
        let recover_enum = schema["properties"]["recover"]["enum"]
            .as_array()
            .expect("recover.enum should be an array");
        let names: Vec<&str> = recover_enum.iter().filter_map(|v| v.as_str()).collect();
        assert_eq!(
            names,
            vec!["continue", "abort", "skip"],
            "recover.enum must be exactly ['continue','abort','skip']"
        );
    }

    #[test]
    fn operation_state_parameter_present() {
        let schema = params();
        let op = &schema["properties"]["operation_state"];
        assert!(op.is_object(), "operation_state should exist as a property");
        assert_eq!(op["type"], "boolean");
    }

    #[test]
    fn description_mentions_recovery_and_conflicts() {
        let binding = GitTool::new();
        let desc = binding.description();
        assert!(
            desc.contains("operation_state") || desc.contains("recover"),
            "description should advertise the operation_state/recover parameters, got: {desc}"
        );
        // We want agents to understand conflicts are NOT auto-resolved.
        assert!(
            desc.contains("conflict") || desc.contains("Conflicts"),
            "description should call out conflict handling, got: {desc}"
        );
    }

    #[test]
    fn parameters_pin_top_level_keys() {
        let schema = params();
        let top_keys: Vec<&str> = schema["properties"]
            .as_object()
            .expect("properties is object")
            .keys()
            .map(String::as_str)
            .collect();
        for required in [
            "subcommand",
            "args",
            "mutation",
            "recover",
            "operation_state",
            "paths",
            "name",
            "target",
            "remote",
            "url",
            "message",
            "force",
            "workdir",
            "timeout",
        ] {
            assert!(
                top_keys.contains(&required),
                "schema drift: missing top-level parameter `{required}`; got {top_keys:?}"
            );
        }
    }

    #[test]
    fn recover_is_mutually_exclusive_with_mutation_via_description() {
        // The schema does not (yet) enforce mutual exclusion at the JSON
        // level; we surface the contract via the field description.
        let schema = params();
        assert!(
            schema["properties"]["recover"]["description"]
                .as_str()
                .unwrap_or("")
                .contains("mutually exclusive")
                || schema["properties"]["recover"]["description"]
                    .as_str()
                    .unwrap_or("")
                    .contains("Mutually exclusive"),
            "recover.description must note mutual exclusion with mutation"
        );
    }

    #[tokio::test]
    async fn isolated_child_denies_network_and_history_mutations() {
        let tool = GitTool::new().with_child_policy(ChildGitPolicy::LocalCommitOnly);
        for input in [
            serde_json::json!({"mutation": "push", "workdir": "."}),
            serde_json::json!({"mutation": "reset_hard", "target": "HEAD", "workdir": "."}),
            serde_json::json!({"mutation": "remote_add", "remote": "x", "url": "https://example.invalid", "workdir": "."}),
            serde_json::json!({"subcommand": "push", "args": [], "workdir": "."}),
        ] {
            let error = tool.execute(input).await.unwrap_err();
            assert!(
                matches!(error, ToolError::Permission(_)),
                "unexpected child-policy result: {error:?}"
            );
        }
    }

    /// The per-invocation classification that `git_read_only` is enforced with.
    ///
    /// The old name-only list called `branch`, `tag`, `remote`, `stash`, and
    /// `worktree` read-only, so `git remote add` and `git stash` sailed through
    /// a gate that was supposed to stop them. These assertions are the list
    /// form vs the mutate form of the *same* subcommand name.
    #[test]
    fn list_and_mutate_forms_classify_differently() {
        let args = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(GitTool::invocation_is_read_only(
            "branch",
            &args(&["--show-current"])
        ));
        assert!(!GitTool::invocation_is_read_only(
            "branch",
            &args(&["-D", "topic"])
        ));
        assert!(GitTool::invocation_is_read_only("remote", &args(&["-v"])));
        assert!(!GitTool::invocation_is_read_only(
            "remote",
            &args(&["add", "origin", "https://example.invalid/x.git"])
        ));
        assert!(GitTool::invocation_is_read_only("stash", &args(&["list"])));
        assert!(!GitTool::invocation_is_read_only("stash", &args(&["push"])));
        assert!(GitTool::invocation_is_read_only("tag", &args(&["-l"])));
        assert!(!GitTool::invocation_is_read_only("tag", &args(&["v1.0.0"])));
    }

    #[test]
    fn plainly_read_only_commands_stay_read_only() {
        let args = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(GitTool::invocation_is_read_only("status", &args(&[])));
        assert!(GitTool::invocation_is_read_only(
            "log",
            &args(&["--oneline", "-n", "5"])
        ));
        assert!(GitTool::invocation_is_read_only(
            "diff",
            &args(&["--", "src/lib.rs"])
        ));
        assert!(GitTool::invocation_is_read_only("show", &args(&["HEAD"])));
    }

    /// An argv the typed parser cannot classify must not open the gate.
    #[test]
    fn an_unparseable_invocation_is_not_read_only() {
        let args = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(!GitTool::invocation_is_read_only(
            "not-a-git-subcommand",
            &args(&["--whatever"])
        ));
        // But a flag the parser does not recognise on a genuinely read-only
        // command is still that command: `status` cannot write whatever follows.
        assert!(GitTool::invocation_is_read_only(
            "status",
            &args(&["-Z", "x"])
        ));
    }

    #[tokio::test]
    async fn a_read_only_agent_is_refused_every_mutating_form() {
        let tool = GitTool::new().with_read_only_only(true, "explore".to_string());
        for input in [
            serde_json::json!({"subcommand": "branch", "args": ["-D", "topic"], "workdir": "."}),
            serde_json::json!({"subcommand": "remote", "args": ["add", "o", "https://example.invalid"], "workdir": "."}),
            serde_json::json!({"subcommand": "stash", "args": ["push"], "workdir": "."}),
            serde_json::json!({"subcommand": "push", "args": ["origin", "main"], "workdir": "."}),
        ] {
            let error = tool.execute(input.clone()).await.unwrap_err();
            assert!(
                matches!(error, ToolError::Permission(ref message) if message.contains("read-only git")),
                "expected a read-only refusal for {input}, got {error:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_read_only_agent_may_still_inspect() {
        // `status` is permitted to *reach* execution; whether it then succeeds
        // depends on the fixture directory, which is not what is under test.
        // The gate must not refuse it.
        let tool = GitTool::new().with_read_only_only(true, "explore".to_string());
        let result = tool
            .execute(serde_json::json!({"subcommand": "status", "args": [], "workdir": "."}))
            .await;
        if let Err(error) = result {
            assert!(
                !matches!(&error, ToolError::Permission(ref m) if m.contains("read-only git")),
                "a read-only agent must not be refused `git status`: {error:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_read_only_agent_may_use_the_four_unmodelled_read_verbs() {
        for verb in ["rev-parse", "for-each-ref", "ls-files", "cat-file"] {
            assert!(
                GitTool::invocation_is_read_only(verb, &[]),
                "`git {verb}` is read-only by git's own contract"
            );
        }
        let tool = GitTool::new().with_read_only_only(true, "explore".to_string());
        for verb in ["rev-parse", "for-each-ref", "ls-files", "cat-file"] {
            let result = tool
                .execute(serde_json::json!({"subcommand": verb, "args": [], "workdir": "."}))
                .await;
            if let Err(error) = result {
                assert!(
                    !matches!(&error, ToolError::Permission(ref m) if m.contains("read-only git")),
                    "a read-only agent must not be refused `git {verb}`: {error:?}"
                );
            }
        }
    }

    /// F12: the `git` description documents the split (summaries plus typed
    /// mutations/recovery live here; bounded porcelain+JSON reads live in
    /// `git_query`) without changing any shape.
    #[test]
    fn git_description_documents_summary_mutation_split() {
        let tool = GitTool::new();
        let desc = tool.description();
        assert!(
            desc.contains("summaries") && desc.contains("porcelain display plus JSON"),
            "git description must document the split, got: {desc}"
        );
        assert!(
            desc.contains("git_query"),
            "git description must point at git_query, got: {desc}"
        );
    }
}
