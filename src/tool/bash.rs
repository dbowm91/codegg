//! Model-facing `bash` tool facade.
//!
//! `BashTool` remains the single model-facing shell tool. This file owns
//! only configuration/builders and the high-level execution sequence:
//!
//! ```text
//! parse/classify
//!  -> authorize/path/child policy
//!  -> route to scheduler or local supervised process
//!  -> collect bounded result
//!  -> project/redact/persist
//!  -> return structured tool result
//! ```
//!
//! Responsibility owners:
//!
//! - policy/classification glue: [`policy`] (advisory risk patterns, allowlist,
//!   child-workspace ceiling, kill switches, intent-family adapters).
//! - supervised execution: [`process`] (raw-shell spawn, native/managed
//!   dispatch, scheduler submission, [`process::DispatchOutcome`]).
//! - output/result handling: [`output`] (truncation, routing metadata,
//!   RunStore persistence, result shaping).
//!
//! Existing canonical owners are invoked, never duplicated:
//! `tool::destructive`, scheduler services, shell/projector helpers,
//! sandbox modules, and command-intent services.

pub mod output;
pub mod policy;
pub mod process;

// The temporary-Git-repository fixture used by the routing tests below lives
// in a `tests/` directory: `src/tool/bash.rs` is a canonical finite path, and
// the execution-ownership guard forbids a direct process spawn anywhere in it.
#[cfg(test)]
#[path = "bash/tests/git_fixture.rs"]
pub(crate) mod git_fixture;

pub(crate) use policy::validate_child_workspace_command;
pub use process::DispatchOutcome;

use async_trait::async_trait;
use serde_json::json;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// Shell timeout used when neither the broker nor the caller supplies one.
pub(crate) const DEFAULT_SHELL_TIMEOUT_SECS: u64 = 120;

/// Ceiling the model may not exceed by asking for a longer `timeout`.
///
/// One hour, matching the bound the config validator already enforces on
/// `server.tool_timeout_seconds`. Stated in the tool schema so the model can
/// see the limit instead of discovering it by having its call killed.
pub(crate) const MAX_SHELL_TIMEOUT_SECS: u64 = 3600;

use crate::command_intent::pipeline::prepare_command;
use crate::command_intent::CommandIntentContext;
use crate::command_outcome::{ActualExecutor, ExecutionOutcome};
use crate::config::schema::CommandIntentConfig;
use crate::error::ToolError;
use crate::preflight::{PreflightDecision, PreflightService};
use crate::security::sandbox::{get_default_allowed_paths, get_sensitive_paths, SandboxConfig};
use crate::tool::backend::{StructuredToolResult, ToolExecutionContext};
use crate::tool::{Tool, ToolCategory};

#[derive(Clone)]
pub struct BashTool {
    pub(crate) timeout: Duration,
    pub(crate) max_output_lines: usize,
    pub(crate) max_output_bytes: usize,
    pub(crate) blocked_commands: HashSet<&'static str>,
    pub(crate) allowed_paths: Option<Vec<String>>,
    pub(crate) deny_all: bool,
    pub(crate) allowlist: Option<HashSet<&'static str>>,
    pub(crate) landlock_sandbox: Option<SandboxConfig>,
    configured_sandbox_profile: Option<codegg_core::approval::SandboxProfile>,
    pub(crate) preflight: Option<Arc<PreflightService>>,
    pub(crate) command_intent_config: Option<CommandIntentConfig>,
    pub(crate) run_store: Option<Arc<dyn codegg_core::run_store::RunStore>>,
    pub(crate) submission: Option<Arc<crate::scheduler::JobSubmissionService>>,
    pub(crate) job_notifications:
        Option<Arc<crate::scheduler::job_notifications::JobNotificationService>>,
    pub(crate) asset_pin:
        Option<Arc<std::sync::Mutex<crate::agent::asset_snapshot::RuntimeAssetPin>>>,
    pub(crate) routing_disabled_override: Option<bool>,
    pub(crate) workspace_root: Option<PathBuf>,
    /// Per-turn default directory; workspace_root remains the independent
    /// filesystem and sandbox ceiling.
    pub(crate) default_workdir: Option<PathBuf>,
    /// Root of the isolated child-Git worktree, when the child Git policy is
    /// active. This is the ceiling `validate_child_workspace_command`
    /// enforces, and it is deliberately **separate** from `workspace_root`:
    /// that field is the ordinary session workspace (default `workdir`,
    /// command-intent context) and is populated for every session, whereas the
    /// ceiling is a child-Git-only lexical restriction. Deriving the ceiling
    /// from `workspace_root` made every ordinary `bash` call reject any
    /// absolute path outside the workspace — including `/dev/null`,
    /// `/tmp/…`, and `/usr/bin/git`.
    pub(crate) child_workspace_ceiling: Option<PathBuf>,
    pub(crate) windows_shell: Option<crate::config::schema::WindowsShellKind>,
    /// The private index publication backend.
    ///
    /// A bash-routed `git add` is an authorized `Add`, so it must reach the
    /// same publisher the native `git` and `commit` tools reach. Without it,
    /// the typed executor **refuses** the `Add` — it does not fall back to
    /// the in-place route — so an ordinary `git add` in a shell would break.
    pub(crate) publication: Option<Arc<crate::git_publication::GitIndexPublisher>>,
}

impl BashTool {
    pub fn new() -> Self {
        Self {
            timeout: Duration::from_secs(120),
            max_output_lines: 2000,
            max_output_bytes: 50_000,
            blocked_commands: policy::default_blocked_commands(),
            allowed_paths: None,
            deny_all: false,
            allowlist: None,
            landlock_sandbox: None,
            configured_sandbox_profile: None,
            preflight: None,
            command_intent_config: None,
            run_store: None,
            submission: None,
            job_notifications: None,
            asset_pin: None,
            routing_disabled_override: None,
            workspace_root: None,
            default_workdir: None,
            child_workspace_ceiling: None,
            windows_shell: None,
            publication: None,
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn with_blocked_commands(mut self, commands: Vec<&'static str>) -> Self {
        self.blocked_commands = commands.into_iter().collect();
        self
    }

    pub fn with_allowed_paths(mut self, paths: Vec<String>) -> Self {
        self.allowed_paths = Some(paths);
        self
    }

    pub fn with_workspace_root(mut self, root: PathBuf) -> Self {
        self.workspace_root = Some(root);
        self
    }

    pub fn with_default_workdir(mut self, directory: PathBuf) -> Self {
        self.default_workdir = Some(directory);
        self
    }

    /// Bound the isolated child-Git worktree ceiling. Only meaningful when the
    /// child Git policy is configured; see `child_workspace_ceiling`.
    pub fn with_child_workspace_ceiling(mut self, root: PathBuf) -> Self {
        self.child_workspace_ceiling = Some(root);
        self
    }

    pub fn with_windows_shell(
        mut self,
        shell: Option<crate::config::schema::WindowsShellKind>,
    ) -> Self {
        self.windows_shell = shell;
        self
    }

    pub fn with_deny_all(mut self) -> Self {
        self.deny_all = true;
        self
    }

    pub fn with_allowlist(mut self, commands: Vec<&'static str>) -> Self {
        self.allowlist = Some(commands.into_iter().collect());
        self
    }

    pub fn with_run_store(mut self, store: Arc<dyn codegg_core::run_store::RunStore>) -> Self {
        self.run_store = Some(store);
        self
    }

    /// Give the bash-routed Git mutations the private index
    /// publication backend, so a bash `git add` is published rather than
    /// refused.
    pub fn with_publication(
        mut self,
        publication: Arc<crate::git_publication::GitIndexPublisher>,
    ) -> Self {
        self.publication = Some(publication);
        self
    }

    pub fn with_submission(
        mut self,
        submission: Arc<crate::scheduler::JobSubmissionService>,
    ) -> Self {
        self.submission = Some(submission);
        self
    }

    pub fn with_job_notifications(
        mut self,
        service: Arc<crate::scheduler::job_notifications::JobNotificationService>,
    ) -> Self {
        self.job_notifications = Some(service);
        self
    }

    pub fn with_asset_pin(
        mut self,
        asset_pin: Arc<std::sync::Mutex<crate::agent::asset_snapshot::RuntimeAssetPin>>,
    ) -> Self {
        self.asset_pin = Some(asset_pin);
        self
    }

    pub fn with_landlock_sandbox(mut self, enabled: bool) -> Self {
        if enabled {
            let mut config = SandboxConfig::new();
            config.enabled = true;
            config.allowed_paths = get_default_allowed_paths();
            config.deny_paths = get_sensitive_paths();
            self.landlock_sandbox = Some(config);
        }
        self
    }

    pub fn with_landlock_sandbox_custom(mut self, config: SandboxConfig) -> Self {
        self.landlock_sandbox = Some(config);
        self
    }

    /// Configure the sandbox profile this tool instance was built to enforce.
    ///
    /// The per-call accepted authorization still has to match this profile;
    /// this setting alone does not grant execution authority.
    pub fn with_configured_sandbox_profile(
        mut self,
        profile: codegg_core::approval::SandboxProfile,
    ) -> Self {
        self.configured_sandbox_profile = Some(profile);
        self
    }

    pub fn with_preflight(mut self, service: PreflightService) -> Self {
        self.preflight = Some(Arc::new(service));
        self
    }

    pub fn with_command_intent_config(mut self, config: CommandIntentConfig) -> Self {
        self.command_intent_config = Some(config);
        self
    }

    pub fn with_routing_disabled_env(mut self, disabled: bool) -> Self {
        self.routing_disabled_override = Some(disabled);
        self
    }

    pub fn with_sandbox_mode(mut self, mode: crate::security::sandbox::SandboxMode) -> Self {
        if let Some(ref mut config) = self.landlock_sandbox {
            config.mode = mode;
        } else {
            let mut config = SandboxConfig::new();
            config.enabled = true;
            config.mode = mode;
            config.allowed_paths = crate::security::sandbox::get_default_allowed_paths();
            config.deny_paths = crate::security::sandbox::get_sensitive_paths();
            self.landlock_sandbox = Some(config);
        }
        self
    }

    /// Apply the resolved [`codegg_core::approval::SandboxProfile`]
    /// using the authoritative workspace root.
    ///
    /// - `ReadOnly`/`WorkspaceWrite` build an enabled [`SandboxConfig`]
    ///   over exactly `workspace_root`.
    /// - `FullHost` clears any sandbox config (explicit no containment).
    pub fn with_sandbox_profile(
        mut self,
        profile: codegg_core::approval::SandboxProfile,
        workspace_root: &std::path::Path,
    ) -> Self {
        match crate::security::sandbox::sandbox_config_for_profile(profile, workspace_root) {
            Some(config) => {
                self.landlock_sandbox = Some(config);
            }
            None => {
                debug_assert!(profile.is_full_host());
                self.landlock_sandbox = None;
            }
        }
        self.configured_sandbox_profile = Some(profile);
        self
    }

    /// Whether this tool carries an enabled Landlock config.
    pub fn has_landlock_config(&self) -> bool {
        self.landlock_sandbox.as_ref().is_some_and(|c| c.enabled)
    }

    /// Truthful enforcement for the current config/host.
    ///
    /// `requested` is the daemon-resolved profile. Filesystem enforcement
    /// reflects host Landlock availability. Approval mode never alters this
    /// value.
    ///
    /// This is the **profile on the host**, not a launch. Its network field
    /// is the profile's network posture, because an obtained network
    /// boundary belongs to a launch: the launch reports it on its outcome,
    /// and the audit record states it from there. A snapshot cannot report
    /// an obtained boundary, so it does not claim one.
    pub fn sandbox_enforcement(
        &self,
        requested: codegg_core::approval::SandboxProfile,
    ) -> codegg_core::approval::SandboxEnforcement {
        use codegg_core::approval::SandboxEnforcement;
        if requested.is_full_host() {
            return SandboxEnforcement::for_full_host();
        }
        match self.landlock_sandbox.as_ref() {
            Some(config) if config.enabled => {
                crate::security::sandbox::resolve_sandbox_enforcement(requested)
            }
            _ => SandboxEnforcement::for_constrained_unavailable(
                requested,
                "bash has no enabled sandbox config for this workspace (unsupported host or missing root); failing closed, never FullHost",
            ),
        }
    }

    /// Emit one structural `command_execute` event for a real
    /// dispatch, or stay silent.
    ///
    /// Emits only when `audit_ctx` carries BOTH the trusted
    /// execution-audit context and the shared bounded emitter. The
    /// digest covers normalized command/argv bytes only; command text
    /// never enters audit metadata. Retries of one logical invocation
    /// reuse the deterministic event id via the invocation key so the
    /// store returns the stored row instead of duplicating it.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn emit_command_audit(
        &self,
        audit_ctx: Option<&ToolExecutionContext>,
        family: &str,
        digest_hex: &str,
        outcome: &str,
        route: Option<&str>,
        filesystem_enforcement: Option<&str>,
        network_enforcement: Option<&str>,
        risk_level: Option<&str>,
        result_metadata: Option<crate::live_execution_audit::CommandExecutionResultMetadata>,
    ) {
        let Some(ctx) = audit_ctx else { return };
        let Some((audit, emitter)) = ctx.live_audit_hook() else {
            return;
        };
        let scope = crate::live_execution_audit::invocation_scope(
            ctx.invocation_key.as_deref(),
            digest_hex,
            outcome,
        );
        crate::live_execution_audit::emit_command_execute_with_result(
            emitter,
            audit,
            digest_hex,
            family,
            outcome,
            &scope,
            ctx.execution_authorization.as_ref(),
            route,
            filesystem_enforcement,
            // The network boundary is recorded only when it was observed. A
            // record that asserted "unrestricted" for every authorized
            // command would state a boundary nobody saw, and it would
            // contradict the launch when the launch obtained one.
            network_enforcement,
            risk_level,
            result_metadata,
        )
        .await;
    }
}

fn sandbox_outcome_label(
    outcome: &crate::managed_process::SandboxExecutionOutcome,
    authorization: Option<&crate::tool::authorization::ExecutionAuthorizationContext>,
) -> String {
    match outcome {
        crate::managed_process::SandboxExecutionOutcome::Disabled
            if authorization.is_some_and(|auth| auth.snapshot.sandbox_profile().is_full_host()) =>
        {
            "full_host".into()
        }
        crate::managed_process::SandboxExecutionOutcome::Disabled => "disabled".into(),
        crate::managed_process::SandboxExecutionOutcome::Enforced { backend, abi, .. } => {
            format!(
                "enforced:{backend}:abi={}",
                abi.map_or_else(|| "none".into(), |v| v.to_string())
            )
        }
        #[cfg(all(windows, feature = "windows-sandbox-test-support"))]
        crate::managed_process::SandboxExecutionOutcome::TestOnlyAppContainer { .. } => {
            "test_only_appcontainer_no_filesystem_claim".into()
        }
    }
}

/// The obtained network boundary, as the audit record states it.
///
/// The audit states the boundary the launch **obtained**, never the one it
/// requested. A record that named the request would overstate what the
/// system actually provided; a record that asserted a boundary nobody
/// observed would understate it.
fn network_outcome_label(outcome: &crate::managed_process::SandboxExecutionOutcome) -> String {
    use codegg_core::approval::NetworkEnforcement;
    match outcome {
        crate::managed_process::SandboxExecutionOutcome::Enforced { network, .. } => {
            match network {
                NetworkEnforcement::Enforced { backend } => format!("enforced:{backend}"),
                NetworkEnforcement::Unrestricted => "unrestricted".into(),
                NetworkEnforcement::Unavailable { .. } => "unavailable".into(),
            }
        }
        // A disabled sandbox means the child ran with the host's network, so
        // "unrestricted" is the obtained fact rather than a request.
        crate::managed_process::SandboxExecutionOutcome::Disabled => "unrestricted".into(),
        #[cfg(all(windows, feature = "windows-sandbox-test-support"))]
        crate::managed_process::SandboxExecutionOutcome::TestOnlyAppContainer { .. } => {
            "unrestricted".into()
        }
    }
}

fn intent_risk_label(
    intent: Option<&crate::command_intent::CommandIntent>,
) -> Option<&'static str> {
    use crate::command_intent::RiskLevel;
    Some(match intent?.risk.level {
        RiskLevel::Safe => "safe",
        RiskLevel::Low => "low",
        RiskLevel::Medium => "medium",
        RiskLevel::High => "high",
        RiskLevel::Critical => "critical",
    })
}

/// F2: trailing `&` inside a background job is redundant — the scheduler
/// already backgrounds the whole command, and a surviving `&` child keeps
/// the output pipe open so the job fails opaquely. Detect a single trailing
/// unquoted `&` (not `&&`) and fail closed with a typed hint.
///
/// Quote-awareness comes from the existing shell-split: a quoted `&` is
/// literal and never yields a `Background` reason, so it cannot trigger.
fn has_redundant_background_operator(command: &str) -> bool {
    let trimmed = command.trim_end();
    if trimmed.is_empty() || !trimmed.ends_with('&') || trimmed.ends_with("&&") {
        return false;
    }
    match crate::command_intent::shell_shape::parse_shell_words(command) {
        crate::command_intent::shell_shape::ShellShape::ComplexShell { reasons } => {
            reasons.contains(&crate::command_intent::shell_shape::ShellComplexityReason::Background)
        }
        _ => false,
    }
}

/// A15: plan-mode compound read-only check. Split `| && || ; &` outside
/// quotes; allow when every segment is read-only. A leading `cd` into the
/// session root (or bare `cd`) is a no-op for planning purposes.
fn plan_mode_compound_is_read_only(
    command: &str,
    context: &crate::command_intent::CommandIntentContext,
) -> bool {
    use crate::command_intent::{
        classify_command_with_context, shell_shape::parse_shell_words, CommandIntentKind,
    };
    let segments = split_plan_segments(command);
    if segments.len() < 2 {
        return false;
    }
    // Reject shapes the splitter cannot see through (substitution,
    // expansion, heredoc, unbalanced quotes): same rule as permission
    // scopes — fall back to the single-intent verdict.
    match parse_shell_words(command) {
        crate::command_intent::shell_shape::ShellShape::ComplexShell { reasons } => {
            use crate::command_intent::shell_shape::ShellComplexityReason;
            if reasons.iter().any(|r| {
                matches!(
                    r,
                    ShellComplexityReason::CommandSubstitution
                        | ShellComplexityReason::VariableExpansion
                        | ShellComplexityReason::Heredoc
                        | ShellComplexityReason::UnbalancedQuotes
                        | ShellComplexityReason::Redirection
                        | ShellComplexityReason::Background
                )
            }) {
                return false;
            }
        }
        _ => return false,
    }
    for segment in segments {
        let seg = segment.trim();
        if seg.is_empty() {
            continue;
        }
        // `cd <ws>` / bare `cd` is a planning no-op; any other `cd` is not.
        if seg == "cd" || seg.starts_with("cd ") {
            let target = seg.strip_prefix("cd").unwrap_or("").trim();
            let target = target.trim_matches(|c| c == '\'' || c == '"').trim();
            if target.is_empty() {
                continue;
            }
            let allowed = context
                .workspace_root
                .as_ref()
                .map(|root| {
                    let root_str = root.to_string_lossy();
                    target == root_str.as_ref()
                        || target == "."
                        || target.starts_with(root_str.as_ref())
                })
                .unwrap_or(false)
                || context
                    .cwd
                    .as_ref()
                    .map(|cwd| {
                        let cwd_str = cwd.to_string_lossy();
                        target == cwd_str.as_ref()
                    })
                    .unwrap_or(false);
            if allowed {
                continue;
            }
            return false;
        }
        // `head`/`tail` truncations of a read-only stream stay read-only.
        let sub_context = CommandIntentContext {
            workspace_root: context.workspace_root.clone(),
            cwd: context.cwd.clone(),
        };
        let intent = classify_command_with_context(seg, &sub_context);
        if !matches!(
            intent.kind,
            CommandIntentKind::GitReadOnly
                | CommandIntentKind::SearchReadOnly
                | CommandIntentKind::FileRead
        ) {
            return false;
        }
    }
    true
}

fn split_plan_segments(command: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut chars = command.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            current.push(ch);
            if let Some(escaped) = chars.next() {
                current.push(escaped);
            }
            continue;
        }
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            _ => {}
        }
        if !in_single && !in_double && matches!(ch, ';' | '|' | '&' | '\n' | '\r') {
            if !current.trim().is_empty() {
                segments.push(std::mem::take(&mut current));
            } else {
                current.clear();
            }
            if matches!(ch, '|' | '&') && chars.peek() == Some(&ch) {
                chars.next();
            }
            continue;
        }
        current.push(ch);
    }
    if !current.trim().is_empty() {
        segments.push(current);
    }
    segments
}

impl Default for BashTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for BashTool {
    fn remote_class(&self) -> crate::tool::RemoteToolClass {
        crate::tool::RemoteToolClass::ForwardedProcess
    }

    fn name(&self) -> &str {
        "bash"
    }

    // Policy sources under crates/codegg-sandbox/src: policy.rs::sensitive_deny_paths and
    // seatbelt.rs::sbpl_profile; lib.rs::{sandbox_profile_for_mode, resolve_sandbox_enforcement}.
    fn description(&self) -> &str {
        "Routing: use bash for general POSIX sh commands (pipelines; on Unix commands run under sh -c, not bash, and Windows uses the configured shell); use terminal only for compat one-shot, test for test runners, python_script for Python. Execute a shell command and return its output. File tools are jailed to the workspace. Where CodeGG installs a sandboxed profile, it denies credential paths and confines writes to the workspace and launch-scoped scratch; egress is unrestricted by default, and offline-network isolation is separate and applies only when explicitly requested and enforced. DangerFullAccess maps to FullHost and installs no sandbox profile. Absolute paths outside workspace/scratch trigger an advisory path-guard warning, not a deny. See tool_search for the shell chooser. For web search and URL fetching, prefer the `websearch` and `webfetch` tools — they handle rate limits, SSRF protection, and bot detection. `curl`/`wget` to arbitrary URLs is permitted but discouraged; use them only when a tool is genuinely unsuitable. Set execution_mode=background for long builds/tests to receive a stable JobHandle immediately and one terminal notification on completion without blocking or polling."
    }

    fn parameters(&self) -> serde_json::Value {
        json!({
            "type": "object",
            "properties": {
                "command": {
                    "type": "string",
                    "description": "The shell command to execute"
                },
                "workdir": {
                    "type": "string",
                    "description": "Working directory for command execution"
                },
                "timeout": {
                    "type": "number",
                    "minimum": 1,
                    "maximum": 3600,
                    "description": format!(
                        "Timeout in seconds (default: {DEFAULT_SHELL_TIMEOUT_SECS}, \
                         max: {MAX_SHELL_TIMEOUT_SECS}); must be positive integer 1..3600; 0 rejected (use background for no-wait). A command that exceeds it is \
                         terminated and its partial output is returned as the tool result. \
                         Raise this for work that legitimately takes a long time -- a full \
                         build or test suite -- rather than polling in a loop; do not raise \
                         it to wait on something that should be fast, because a hung command \
                         will hold the turn until it expires. Whole-valued floats coerced; fractions rejected."
                    )
                },
                "execution_mode": {
                    "type": "string",
                    "enum": ["foreground", "background"],
                    "description": "Execution mode. 'foreground' (default) blocks until completion and returns output. 'background' returns a stable JobHandle immediately for scheduler-backed routes; one terminal notification arrives without polling. Direct-only routes (native tool, git, rejected) fail closed in background without spawning."
                },
                "on_complete": {
                    "type": "string",
                    "enum": ["notify_only", "resume_owner"],
                    "description": "Background completion disposition (default notify_only). notify_only persists one durable notice for the next turn without spending model tokens. resume_owner additionally records a next-turn continuation marker and, only with an explicit host-trusted continuation grant, may start one bounded idle owner turn; without a grant idle dispatch stays notify-only. User cancel, expiry, or revocation wins before any invocation. Applies to background only."
                }
            },
            "required": ["command"]
        })
    }

    fn category(&self) -> ToolCategory {
        ToolCategory::ShellExec
    }

    async fn execute(&self, input: serde_json::Value) -> Result<String, ToolError> {
        self.execute_inner(input, None).await
    }

    async fn execute_structured(
        &self,
        input: serde_json::Value,
        ctx: Option<ToolExecutionContext>,
    ) -> Result<StructuredToolResult, ToolError> {
        // Refuse a process launch under the restricted shared
        // profile, before the tool runs and before any process exists.
        crate::tool::process_admission::admit_tool_process("bash", ctx.as_ref()).await?;
        let output = self.execute_inner(input, ctx.as_ref()).await?;
        Ok(StructuredToolResult::legacy("bash", output))
    }
}

impl BashTool {
    /// Shared execution body for [`Tool::execute`] (no audit context,
    /// older silent behavior) and [`Tool::execute_structured`]
    /// (emits one structural `command_execute` event per real process
    /// dispatch when the broker threaded the trusted context plus
    /// the shared emitter).
    async fn execute_inner(
        &self,
        input: serde_json::Value,
        audit_ctx: Option<&ToolExecutionContext>,
    ) -> Result<String, ToolError> {
        use crate::command_intent::pipeline::CommandPipelineResult;
        use policy::{plan_family, plan_to_planned_backend, RoutingMetric};

        let command = input["command"]
            .as_str()
            .ok_or_else(|| ToolError::Execution("missing 'command' parameter".to_string()))?;

        // 1. parse/classify gate: length and deterministic pre-spawn policy.
        if self.deny_all {
            return Err(ToolError::Permission("bash tool is disabled".to_string()));
        }

        if command.len() > policy::MAX_COMMAND_LENGTH {
            return Err(ToolError::Execution(format!(
                "command exceeds maximum length of {} bytes",
                policy::MAX_COMMAND_LENGTH
            )));
        }

        if let Some(authorization) = audit_ctx.and_then(|ctx| ctx.execution_authorization.as_ref())
        {
            let requested = authorization.snapshot.sandbox_profile();
            if self.configured_sandbox_profile != Some(requested) {
                return Err(ToolError::Permission(format!(
                    "sandbox policy changed before execution: accepted {}, executor configured {:?}",
                    requested.as_str(),
                    self.configured_sandbox_profile.map(|profile| profile.as_str())
                )));
            }
            if requested.requires_filesystem_containment()
                && !self.sandbox_enforcement(requested).filesystem.is_enforced()
            {
                return Err(ToolError::Permission(format!(
                    "required filesystem sandbox for {} is unavailable; command was not launched",
                    requested.as_str()
                )));
            }
        }

        let parts: Vec<&str> = command.split_whitespace().collect();
        self.check_command_security(command, &parts)?;

        let preflight_warning = if let Some(authorization) =
            audit_ctx.and_then(|ctx| ctx.execution_authorization.as_ref())
        {
            // The agent boundary already evaluated command preflight before
            // approval. Reuse its bounded result; never run a second scan
            // that could produce a contradictory decision after approval.
            authorization
                .command_preflight
                .as_ref()
                .and_then(|result| result.summary.clone())
        } else if let Some(ref svc) = self.preflight {
            match svc.check_command(command).await {
                PreflightDecision::Block { findings } => {
                    return Err(ToolError::Execution(format!(
                        "preflight blocked command: {}",
                        PreflightDecision::Block { findings }.summary()
                    )));
                }
                PreflightDecision::Warn { findings } => {
                    let warning = PreflightDecision::Warn { findings }.summary();
                    tracing::warn!(target: "preflight", "{}", warning);
                    Some(warning)
                }
                _ => None,
            }
        } else {
            None
        };

        // 2. authorize/path/child policy (all fail-closed, all pre-spawn).
        // The isolated child-Git worktree ceiling applies only when that policy
        // is active. It is a lexical "stays inside the child worktree" check,
        // not a general sandbox, so applying it to ordinary sessions would
        // reject every absolute path outside the workspace — most visibly
        // `2>/dev/null`, which tokenizes to `/dev/null`.
        if let Some(root) = self.child_workspace_ceiling.as_ref() {
            policy::validate_child_workspace_command(command, &[], root)?;
        }

        // The broker resolves one effective timeout per call and threads it
        // through the execution context, so the batch wrapper and this
        // child process can never disagree. Falling back to the argument
        // (then the historical 120s default) keeps a direct, unbrokered
        // invocation working.
        // N3/R6: `timeout` must be a positive integer 1..=3600. Whole-valued
        // floats coerce (120.0 -> 120) via the shared tolerant parser;
        // zero, negatives, NaN, and fractions fail with `must be a positive
        // integer` (mirrors `test.rs::parse_positive_seconds`) instead of
        // silently clamping or falling back to the default.
        let timeout_secs = if let Some(ms) = audit_ctx.and_then(|ctx| ctx.timeout_ms) {
            ms.div_ceil(1000)
        } else if let Some(raw) = input.get("timeout") {
            let secs = crate::tool::util::json_usize(raw).ok_or_else(|| {
                ToolError::Execution("timeout must be a positive integer".to_string())
            })?;
            if !(1..=3600).contains(&secs) {
                return Err(ToolError::Execution(
                    "timeout must be a positive integer".to_string(),
                ));
            }
            secs as u64
        } else {
            DEFAULT_SHELL_TIMEOUT_SECS
        };
        let execution_timeout = Duration::from_secs(timeout_secs.clamp(1, MAX_SHELL_TIMEOUT_SECS));

        let default_directory = self
            .default_workdir
            .as_ref()
            .or(self.workspace_root.as_ref());
        let workdir = match input["workdir"].as_str() {
            Some(raw) => {
                let requested = PathBuf::from(raw);
                if requested.is_absolute() {
                    Some(requested.to_string_lossy().into_owned())
                } else {
                    Some(
                        default_directory
                            .ok_or_else(|| ToolError::MissingWorkspaceRoot {
                                context:
                                    "bash received a relative workdir without a workspace root"
                                        .to_owned(),
                            })?
                            .join(requested)
                            .to_string_lossy()
                            .into_owned(),
                    )
                }
            }
            None => default_directory.map(|root| root.to_string_lossy().into_owned()),
        };

        // Resolve canonical working directory
        let mut canonical_workdir: Option<PathBuf> = None;

        if let Some(ref paths) = self.allowed_paths {
            if let Some(ref dir) = workdir {
                let workdir = dir.clone();
                let paths = paths.clone();
                let (allowed, canonical) = tokio::task::spawn_blocking(move || {
                    let canonical_dir = std::fs::canonicalize(&workdir).map_err(|_| {
                        ToolError::Permission(format!(
                            "working directory '{workdir}' could not be resolved"
                        ))
                    })?;

                    let mut allowed = false;
                    for path in &paths {
                        let canonical_path = std::fs::canonicalize(path).map_err(|_| {
                            ToolError::Permission(format!(
                                "allowed path '{path}' could not be resolved"
                            ))
                        })?;
                        if canonical_dir.starts_with(&canonical_path) {
                            allowed = true;
                            break;
                        }
                    }
                    Ok::<_, ToolError>((allowed, canonical_dir))
                })
                .await
                .map_err(|e| ToolError::Execution(format!("spawn_blocking failed: {}", e)))??;

                if allowed {
                    canonical_workdir = Some(canonical);
                } else {
                    return Err(ToolError::Permission(format!(
                        "working directory '{dir}' is not in allowed paths"
                    )));
                }
            } else if !paths.is_empty() {
                return Err(ToolError::Permission(
                    "workdir must be specified when allowed_paths is set".to_string(),
                ));
            }
        }

        // Canonical pipeline: normalize/classify, plan, and derive the
        // executor target once. The explicit context keeps production cwd
        // authority out of the classifier and planner.
        let context = CommandIntentContext {
            workspace_root: self.workspace_root.clone(),
            cwd: canonical_workdir
                .clone()
                .or_else(|| workdir.as_ref().map(PathBuf::from)),
        };
        let pipeline: CommandPipelineResult = prepare_command(command, &context);
        let (intent, plan, decision, routing_metadata) = {
            let metadata =
                output::build_routing_metadata(self.command_intent_config.as_ref(), &pipeline);
            (
                Some(pipeline.intent.clone()),
                Some(pipeline.plan.clone()),
                Some(pipeline.dispatch.clone()),
                metadata,
            )
        };

        // D1: advisory path-guard warning (never a deny). Reuses the
        // prepare_command pipeline; the sandbox remains the enforcer.
        let scratch_root: Option<PathBuf> =
            std::env::var_os("CODEGG_SCRATCH_DIR").map(PathBuf::from);
        let path_guard_warning = policy::outside_workspace_warning(
            &pipeline,
            self.workspace_root.as_deref(),
            scratch_root.as_deref(),
        );

        // P2: plan-mode read-only intent gate for bash. `disclosure::plan_allowed`
        // keeps `bash` in the plan surface, but a shell string can still mutate
        // (rm/mv, git commit, cargo publish, build/lint/format, FileWrite), so
        // the tool refines by intent: only GitReadOnly/SearchReadOnly/FileRead
        // (managed status/diff/log, grep) run; everything else refuses with
        // `Permission` naming `plan_exit`. Uses the existing
        // command-intent classifier; no new error type.
        // A15: parse pipelines the way preflight splits segments and allow
        // when every segment is read-only; a leading `cd` into an allowed
        // root is a no-op. Mutations stay blocked.
        if audit_ctx.is_some_and(|ctx| ctx.plan_mode) {
            let allowed = intent.as_ref().is_some_and(|intent| {
                matches!(
                    intent.kind,
                    crate::command_intent::CommandIntentKind::GitReadOnly
                        | crate::command_intent::CommandIntentKind::SearchReadOnly
                        | crate::command_intent::CommandIntentKind::FileRead
                )
            }) || plan_mode_compound_is_read_only(command, &context);
            if !allowed {
                return Err(ToolError::Permission(format!(
                    "plan mode blocks 'bash': command '{command}' is not read-only in plan mode; use plan_exit to leave plan mode"
                )));
            }
        }

        tracing::info!(
            command_digest = %crate::live_execution_audit::command_digest_str(command),
            "dispatching command"
        );
        // With no explicit `workdir` on the request, the session's
        // workspace root is the default working directory — the same rule
        // `PythonJobExecutor` and `TestJobExecutor` already follow. Set after
        // `context` so command-intent classification keeps seeing exactly what
        // the request stated. The daemon's process directory is never the
        // default; with neither an explicit workdir nor a session root, the
        // dispatch below fails with `ToolError::MissingWorkspaceRoot`.
        if canonical_workdir.is_none() {
            canonical_workdir = self.workspace_root.clone();
        }
        let start = std::time::Instant::now();

        // 3. route to scheduler or local supervised process.
        let should_active_route = if let (Some(ref cic), Some(ref _intent), Some(ref plan)) =
            (&self.command_intent_config, &intent, &plan)
        {
            // Use plan_family so destructive / network / local mutations get
            // their own RouteLevel gate. Fall back to intent_kind_to_family
            // when the plan family is unresolved (e.g., RawShell intent).
            let family = plan_family(plan);
            let active_for_family = family.map(|f| cic.is_active_for_family(f)).unwrap_or(false);
            let plan_valid = plan.validate_for_active_routing().is_ok();
            let kill_switch_active = family.map(|f| self.check_kill_switches(f)).unwrap_or(true);
            let sandbox_enabled = self
                .landlock_sandbox
                .as_ref()
                .is_some_and(|config| config.enabled);
            active_for_family && plan_valid && !kill_switch_active && !sandbox_enabled
        } else {
            false
        };

        // Background: explicit opt-in only, after all safety checks
        // above (deny, length, security, preflight, workspace) and with the
        // admitted plan frozen. Foreground remains the default.
        let execution_mode = input
            .get("execution_mode")
            .and_then(|v| v.as_str())
            .unwrap_or("foreground");
        let is_background = matches!(execution_mode.to_lowercase().as_str(), "background" | "bg");
        if is_background {
            // F2: reject a redundant shell background operator before
            // context admission and regardless of the selected job route.
            if has_redundant_background_operator(command) {
                return Err(ToolError::Execution(
                    "redundant `&` — background execution_mode already backgrounds the whole command; drop it"
                        .to_string(),
                ));
            }
            let mut bg = Self::background_ctx(audit_ctx)?;
            bg.disposition = input
                .get("on_complete")
                .and_then(|v| v.as_str())
                .map(crate::scheduler::job_notifications::JobCompletionDisposition::from_str)
                .unwrap_or(
                    crate::scheduler::job_notifications::JobCompletionDisposition::NotifyOnly,
                );
            // Safety decisions above are frozen to this admitted operation;
            // the background submitter never reparses or broadens scope.
            let handle_value = if should_active_route {
                let (decision_ref, plan_ref) = match (decision.as_ref(), plan.as_ref()) {
                    (Some(d), Some(p)) => (d, p),
                    _ => {
                        return Err(ToolError::Execution(
                            "internal invariant violated: active routing requires a decision and plan"
                                .to_string(),
                        ));
                    }
                };
                self.dispatch_command_target_background(
                    decision_ref,
                    plan_ref,
                    canonical_workdir.as_deref(),
                    execution_timeout,
                    &bg,
                )
                .await?
            } else {
                // Adopt the canonical scheduler-backed Shell translation for
                // raw-shell background (same executor/approval/sandbox as the
                // foreground Shell route); never a detached PID or unsupervised
                // host shell.
                self.submit_shell_background(
                    command,
                    canonical_workdir.as_deref(),
                    execution_timeout,
                    &bg,
                )
                .await?
            };
            // Audit represents submission, not process completion.
            let digest = crate::live_execution_audit::command_digest_str(command);
            self.emit_command_audit(
                audit_ctx,
                "bash",
                &digest,
                "submitted",
                Some("scheduler_background"),
                None,
                // The child has not run yet, so no network boundary was
                // obtained. The field is omitted rather than asserted.
                None,
                intent_risk_label(intent.as_ref()),
                None,
            )
            .await;
            return Ok(serde_json::to_string_pretty(&handle_value).unwrap_or_default());
        }

        let (mut result, output, execution_outcome, delegated_run_id) = if should_active_route {
            // ACTIVE ROUTING: dispatch to structured backend
            tracing::info!("Active routing dispatch for: {command}");
            // `should_active_route` requires `(command_intent_config,
            // intent, plan)` to all be `Some`; mirror that here so we
            // don't unwrap against a future refactor that decouples
            // active-routing from these options.
            let (decision_ref, plan_ref) = match (decision.as_ref(), plan.as_ref()) {
                (Some(d), Some(p)) => (d, p),
                _ => {
                    return Err(ToolError::Execution(
                        "internal invariant violated: active routing requires a decision and plan"
                            .to_string(),
                    ));
                }
            };
            let planned_backend = plan_to_planned_backend(Some(&plan_ref.backend));

            match self
                .dispatch_command_target(
                    decision_ref,
                    plan_ref,
                    canonical_workdir.as_deref(),
                    workdir.as_deref().map(std::path::Path::new),
                    execution_timeout,
                    audit_ctx,
                )
                .await
            {
                Ok(outcome) => {
                    // A missing RunId means persistence was unavailable, not
                    // that execution failed. The delegated backend has already
                    // run the command; retrying through the shell here would
                    // execute the test script twice and could repeat mutations.
                    let is_delegated_intent = matches!(
                        &outcome.executor,
                        ActualExecutor::TestRunner { .. } | ActualExecutor::PythonScript { .. }
                    );
                    if is_delegated_intent && outcome.delegated_run_id.is_none() {
                        tracing::warn!(
                            "Delegated dispatcher for {:?} returned no RunId; \
                             retaining the delegated result and using caller persistence when available",
                            outcome.executor
                        );
                        if let Some(ref plan) = plan {
                            self.record_routing_metric(RoutingMetric {
                                family: plan_family(plan)
                                    .unwrap_or(crate::config::schema::CommandIntentFamily::Tests),
                                decision: "active_routing_delegation_without_runid".to_string(),
                                fallback: self.run_store.is_some(),
                            });
                        }
                    }
                    // One structural `command_execute` event for the
                    // real dispatch. The Git route stays silent here: the
                    // executor owns that single `git_operation` event.
                    let terminal = if outcome.output.status.success() {
                        crate::live_execution_audit::OUTCOME_SUCCESS
                    } else {
                        crate::live_execution_audit::OUTCOME_FAILURE
                    };
                    if let Some((family, digest)) =
                        crate::live_execution_audit::audit_shape_for_executor(&outcome.executor)
                    {
                        self.emit_command_audit(
                            audit_ctx,
                            family,
                            &digest,
                            terminal,
                            Some(crate::live_execution_audit::route_label_for_executor(
                                &outcome.executor,
                            )),
                            audit_ctx
                                .and_then(|ctx| ctx.execution_authorization.as_ref())
                                .map(|_| "full_host"),
                            // The executor does not carry the launch's
                            // obtained boundary, so nothing is asserted.
                            None,
                            intent_risk_label(intent.as_ref()),
                            None,
                        )
                        .await;
                    }
                    let exec_outcome =
                        ExecutionOutcome::identity(planned_backend, outcome.executor.clone());
                    (
                        outcome.result,
                        outcome.output,
                        exec_outcome,
                        outcome.delegated_run_id,
                    )
                }
                Err(e) => {
                    // Admission or executor failure is terminal for the
                    // active route. Falling back to raw shell here would
                    // execute the command a second time or bypass the
                    // scheduler entirely.
                    if let Some(ref plan) = plan {
                        self.record_routing_metric(RoutingMetric {
                            family: plan_family(plan)
                                .unwrap_or(crate::config::schema::CommandIntentFamily::Tests),
                            decision: "active_routing_rejected".to_string(),
                            fallback: false,
                        });
                    }
                    // A timeout means the process was spawned and
                    // then killed by the deadline — a real dispatch with
                    // a distinguishable terminal outcome, never success.
                    // All other errors precede dispatch: no event.
                    if matches!(e, ToolError::Timeout(_)) {
                        if let Some((family, digest)) =
                            crate::live_execution_audit::planned_audit_shape(decision_ref)
                        {
                            self.emit_command_audit(
                                audit_ctx,
                                family,
                                &digest,
                                crate::live_execution_audit::OUTCOME_TIMEOUT,
                                Some("active_route"),
                                Some("full_host"),
                                None,
                                intent_risk_label(intent.as_ref()),
                                None,
                            )
                            .await;
                        }
                    }
                    return Err(e);
                }
            }
        } else {
            // OBSERVE MODE: run via raw shell (existing behavior)
            let argv = vec!["sh".to_string(), "-c".to_string(), command.to_string()];
            let (result, output, sandbox_outcome, result_metadata) = match self
                .execute_via_raw_shell_with_authorization(
                    command,
                    canonical_workdir.as_deref(),
                    execution_timeout,
                    audit_ctx.and_then(|ctx| ctx.execution_authorization.clone()),
                    audit_ctx.and_then(|ctx| ctx.session_id.as_deref()),
                    audit_ctx.and_then(|ctx| ctx.cancellation.clone()),
                )
                .await
            {
                Ok(pair) => pair,
                Err(ToolError::Timeout(message)) => {
                    // Spawned then reaped by the deadline — emit
                    // the timeout outcome, then propagate the error.
                    self.emit_command_audit(
                        audit_ctx,
                        "shell",
                        &crate::live_execution_audit::command_digest_str(command),
                        crate::live_execution_audit::OUTCOME_TIMEOUT,
                        Some("raw_shell"),
                        Some("timeout_outcome_not_reported"),
                        // The launch outcome was not reported, so no network
                        // boundary was observed.
                        None,
                        intent_risk_label(intent.as_ref()),
                        None,
                    )
                    .await;
                    return Err(ToolError::Timeout(message));
                }
                Err(other) => return Err(other),
            };
            // One structural event for the completed shell
            // dispatch; exit status decides success vs failure.
            let terminal = if output.status.success() {
                crate::live_execution_audit::OUTCOME_SUCCESS
            } else {
                crate::live_execution_audit::OUTCOME_FAILURE
            };
            self.emit_command_audit(
                audit_ctx,
                "shell",
                &crate::live_execution_audit::command_digest_str(command),
                terminal,
                Some("raw_shell"),
                Some(&sandbox_outcome_label(
                    &sandbox_outcome,
                    audit_ctx.and_then(|ctx| ctx.execution_authorization.as_ref()),
                )),
                // The launch's obtained boundary, stated as observed.
                Some(&network_outcome_label(&sandbox_outcome)),
                intent_risk_label(intent.as_ref()),
                Some(
                    crate::live_execution_audit::CommandExecutionResultMetadata {
                        exit_code: result_metadata.exit_code,
                        output_truncated: result_metadata.output_truncated,
                        cleanup: result_metadata.cleanup,
                        helper: result_metadata.helper,
                    },
                ),
            )
            .await;
            let planned = plan_to_planned_backend(plan.as_ref().map(|p| &p.backend));
            let actual = ActualExecutor::RawShell {
                command: command.to_string(),
                argv,
            };
            (
                result,
                output,
                ExecutionOutcome::identity(planned, actual),
                None,
            )
        };

        let elapsed = start.elapsed();
        tracing::info!("Completed in {elapsed:?}");

        // 4. collect bounded result (already bounded by the process module)
        // and persist with session/run/workspace attribution.
        let intent_kind = intent
            .as_ref()
            .map(|i| i.kind)
            .unwrap_or(crate::command_intent::CommandIntentKind::RawShell);
        let (persist_run, ownership) =
            self.persistence_decision(&execution_outcome, delegated_run_id.as_ref());
        self.persist_caller_run(
            command,
            &output,
            &execution_outcome,
            intent_kind,
            routing_metadata.as_ref(),
            canonical_workdir.as_ref(),
            workdir.as_deref(),
            persist_run,
            ownership,
        )
        .await;

        // 5. project/redact/persist suffixes and return the structured result.
        // F3: advisories APPEND (`result + "\n\n" + warning`), never prepend.
        // Byte/line caps apply to the command output BEFORE merging, so
        // warnings never eat output.
        result = output::truncate_output(&result, self.max_output_lines, self.max_output_bytes);
        if let Some(warning) = preflight_warning {
            result = format!("{}\n\n{}", result, warning);
        }
        if let Some(warning) = path_guard_warning {
            result = format!("{}\n\n{}", result, warning);
        }

        result = output::append_routing_suffix(result, routing_metadata.as_ref());

        Ok(result)
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    use crate::command_intent::CommandIntentKind;
    use crate::config::schema::CommandIntentFamily;
    use crate::config::schema::RouteLevel;

    #[test]
    fn tool_catalog_description_bounds_sandbox_and_egress_claims() {
        let tool = BashTool::new();
        let description = tool.description();
        assert!(description.contains("Where CodeGG installs a sandboxed profile"));
        assert!(description.contains("denies credential paths"));
        assert!(description.contains("confines writes to the workspace and launch-scoped scratch"));
        assert!(description.contains("egress is unrestricted by default"));
        assert!(description.contains("offline-network isolation"));
        assert!(description.contains("DangerFullAccess maps to FullHost"));
        assert!(description.contains("installs no sandbox profile"));
    }

    /// A `BashTool` with no `workspace_root` has no directory it is
    /// allowed to run in, and now fails closed with
    /// `ToolError::MissingWorkspaceRoot` instead of inheriting the test
    /// process's cwd. Tests that exercise routing or execution must therefore
    /// name a root explicitly, which is what the daemon always does.
    fn rooted_bash() -> BashTool {
        let mut tool = BashTool::new();
        // The repo, not temp: some tests run real `git` commands, and the
        // repository is what the process cwd used to supply implicitly.
        tool.workspace_root = Some(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")));
        tool
    }

    /// A `BashTool` whose workspace root is a temporary Git repository owned
    /// by exactly one test.
    ///
    /// `rooted_bash()` points at the host checkout, so a test that runs a real
    /// `git` command reads whatever repository the test process happened to
    /// be started in. Two such tests running at once read the same
    /// repository, and the same test reads a different one depending on where
    /// cargo was invoked. A per-test repository removes that shared state.
    ///
    /// The `TempDir` is returned alongside the tool so the repository stays
    /// alive for the whole test and is removed afterwards.
    fn rooted_bash_in_temp_git_repo() -> (tempfile::TempDir, BashTool) {
        let (dir, root) = super::git_fixture::temp_git_repo();
        let mut tool = BashTool::new();
        tool.workspace_root = Some(root);
        (dir, tool)
    }

    /// The audit's network field states the boundary the launch **obtained**.
    ///
    /// The anti-overclaim case is the third one: a launch that could not
    /// determine its network boundary is recorded as `unavailable`, never as
    /// `unrestricted` — reporting "no isolation" for a boundary nobody
    /// observed would be a claim, and a claim in an audit record is worse
    /// than an absence.
    #[test]
    fn the_audit_network_label_states_the_obtained_boundary() {
        use crate::managed_process::SandboxExecutionOutcome;
        use codegg_core::approval::NetworkEnforcement;

        let enforced = SandboxExecutionOutcome::Enforced {
            backend: crate::security::sandbox::BackendId::BUBBLEWRAP,
            abi: None,
            network: NetworkEnforcement::Enforced {
                backend: "bubblewrap-netns".into(),
            },
            guarantees: vec![],
            limits: vec![],
        };
        assert_eq!(
            network_outcome_label(&enforced),
            "enforced:bubblewrap-netns"
        );

        let unrestricted = SandboxExecutionOutcome::Enforced {
            backend: crate::security::sandbox::BackendId::BUBBLEWRAP,
            abi: None,
            network: NetworkEnforcement::Unrestricted,
            guarantees: vec![],
            limits: vec![],
        };
        assert_eq!(network_outcome_label(&unrestricted), "unrestricted");

        let unavailable = SandboxExecutionOutcome::Enforced {
            backend: crate::security::sandbox::BackendId::BUBBLEWRAP,
            abi: None,
            network: NetworkEnforcement::Unavailable {
                reason: "not observed".into(),
            },
            guarantees: vec![],
            limits: vec![],
        };
        assert_eq!(network_outcome_label(&unavailable), "unavailable");

        // A disabled sandbox means the child ran with the host's network, so
        // "unrestricted" is the obtained fact.
        assert_eq!(
            network_outcome_label(&SandboxExecutionOutcome::Disabled),
            "unrestricted"
        );
    }

    /// A bash-routed `git add` is an authorized `Add`, so the bash
    /// tool must build its Git mutation executor **with** the private index
    /// publication backend.
    ///
    /// Without it the typed executor refuses the `Add` rather than falling
    /// back to the in-place `git add` route, so an ordinary `git add` in a
    /// shell would break with "the private index publication backend is not
    /// configured".
    #[tokio::test]
    async fn the_bash_git_executor_carries_the_publication_backend() {
        use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
        use std::str::FromStr;

        let url = format!(
            "file:codegg_bash_publication_{}?mode=memory&cache=shared",
            uuid::Uuid::new_v4().simple()
        );
        let options = SqliteConnectOptions::from_str(&url)
            .expect("valid sqlite options")
            .create_if_missing(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .expect("connect to in-memory sqlite");
        let store = std::sync::Arc::new(
            codegg_core::git_publication::GitIndexPublicationStore::new(pool.clone()),
        );
        let publisher = std::sync::Arc::new(crate::git_publication::GitIndexPublisher::new(
            store,
            std::env::temp_dir(),
            std::sync::Arc::new(crate::git_publication::ContainedGitIndexStaging::new(
                std::path::PathBuf::from("/usr/bin/git"),
            )),
            std::time::Duration::from_secs(1),
        ));

        let without = BashTool::new();
        assert!(
            without
                .git_mutation_executor(std::time::Duration::from_secs(1))
                .publication
                .is_none(),
            "a bash tool without a backend must not claim one"
        );

        let with = BashTool::new().with_publication(publisher);
        assert!(
            with.git_mutation_executor(std::time::Duration::from_secs(1))
                .publication
                .is_some(),
            "a bash-routed `git add` must reach the publisher"
        );
    }

    fn accepted_full_host_context() -> ToolExecutionContext {
        let mut context =
            ToolExecutionContext::with_backend(crate::tool::backend::ToolBackendKind::Native);
        context.execution_authorization =
            Some(crate::tool::authorization::ExecutionAuthorizationContext {
                snapshot: codegg_core::approval::ExecutionPolicySnapshot::capture(
                    codegg_core::approval::ApprovalMode::Yolo,
                    codegg_core::approval::SandboxProfile::FullHost,
                    None,
                    Some("session".into()),
                    Some("agent".into()),
                    Some("policy".into()),
                    None,
                ),
                receipt: crate::permission::PermissionDecisionReceipt::allowed(
                    "yolo",
                    Some("policy".into()),
                ),
                command_preflight: None,
                scratch_scope: None,
            });
        context
    }

    async fn execute_with_accepted_full_host(
        tool: &BashTool,
        input: serde_json::Value,
    ) -> Result<String, ToolError> {
        let context = accepted_full_host_context();
        let tool = tool
            .clone()
            .with_configured_sandbox_profile(codegg_core::approval::SandboxProfile::FullHost);
        tool.execute_inner(input, Some(&context)).await
    }

    #[tokio::test(flavor = "current_thread")]
    async fn background_server_command_refuses_a_redundant_trailing_ampersand() {
        let (_directory, tool) = rooted_bash_in_temp_git_repo();
        let error = execute_with_accepted_full_host(
            &tool,
            serde_json::json!({
                "command": "python3 -m http.server 5173 &",
                "execution_mode": "background"
            }),
        )
        .await
        .expect_err("a background job must refuse its own trailing ampersand");

        assert!(error.to_string().contains("redundant `&`"), "{error}");
        assert!(error.to_string().contains("drop it"));
    }

    #[test]
    fn builder_defaults_match_documented_contract() {
        let tool = rooted_bash();
        assert_eq!(tool.timeout, Duration::from_secs(120));
        assert_eq!(tool.max_output_lines, 2000);
        assert_eq!(tool.max_output_bytes, 50_000);
        assert!(!tool.deny_all);
        assert!(tool.allowed_paths.is_none());
        assert!(tool.allowlist.is_none());
        assert!(tool.landlock_sandbox.is_none());
        assert!(tool.run_store.is_none());
        assert!(tool.submission.is_none());
        assert_eq!(tool.name(), "bash");
        assert_eq!(tool.category(), ToolCategory::ShellExec);
    }

    #[tokio::test]
    async fn accepted_constrained_profile_refuses_full_host_bash_configuration() {
        let root = tempfile::tempdir().expect("workspace tempdir");
        let marker = root.path().join("must-not-exist");
        let tool = rooted_bash()
            .with_sandbox_profile(codegg_core::approval::SandboxProfile::FullHost, root.path());
        let mut context =
            ToolExecutionContext::with_backend(crate::tool::backend::ToolBackendKind::Native);
        context.execution_authorization =
            Some(crate::tool::authorization::ExecutionAuthorizationContext {
                snapshot: codegg_core::approval::ExecutionPolicySnapshot::capture(
                    codegg_core::approval::ApprovalMode::Yolo,
                    codegg_core::approval::SandboxProfile::WorkspaceWrite,
                    None,
                    Some("session".into()),
                    Some("agent".into()),
                    Some("policy".into()),
                    None,
                ),
                receipt: crate::permission::PermissionDecisionReceipt::allowed(
                    "yolo",
                    Some("policy".into()),
                ),
                command_preflight: None,
                scratch_scope: None,
            });

        let result = tool
            .execute_inner(
                serde_json::json!({"command": format!("touch {}", marker.display())}),
                Some(&context),
            )
            .await;

        assert!(matches!(result, Err(ToolError::Permission(_))));
        assert!(!marker.exists());
    }

    #[test]
    fn command_intent_mode_default_is_observe() {
        let mode = crate::config::schema::CommandIntentMode::default();
        assert_eq!(mode, crate::config::schema::CommandIntentMode::Observe);
    }

    #[test]
    fn command_intent_config_mode_helper() {
        let mut config = CommandIntentConfig::default();
        assert_eq!(
            config.mode(),
            crate::config::schema::CommandIntentMode::Observe
        );
        assert!(!config.is_route_mode());
        assert!(!config.is_active_mode());

        config.mode = Some(crate::config::schema::CommandIntentMode::Route);
        assert_eq!(
            config.mode(),
            crate::config::schema::CommandIntentMode::Route
        );
        assert!(config.is_route_mode());
        assert!(config.is_active_mode());
    }

    #[test]
    fn active_mode_is_active() {
        let mut config = CommandIntentConfig::default();
        config.mode = Some(crate::config::schema::CommandIntentMode::Active);
        assert!(config.is_active_mode());
        assert!(config.is_route_mode());
    }

    #[test]
    fn family_level_defaults_to_observe_when_mode_is_observe() {
        let config = CommandIntentConfig::default();
        assert_eq!(
            config.family_level(CommandIntentFamily::Tests),
            RouteLevel::Observe
        );
    }

    #[test]
    fn family_level_defaults_to_active_when_mode_is_active() {
        let mut config = CommandIntentConfig::default();
        config.mode = Some(crate::config::schema::CommandIntentMode::Active);
        assert_eq!(
            config.family_level(CommandIntentFamily::Tests),
            RouteLevel::Active
        );
    }

    #[test]
    fn family_level_uses_override_when_set() {
        let mut config = CommandIntentConfig::default();
        config.mode = Some(crate::config::schema::CommandIntentMode::Active);
        config.route_tests = Some(RouteLevel::Off);
        assert_eq!(
            config.family_level(CommandIntentFamily::Tests),
            RouteLevel::Off
        );
        assert_eq!(
            config.family_level(CommandIntentFamily::GitRead),
            RouteLevel::Active
        );
    }

    #[test]
    fn is_active_for_family_requires_active_mode() {
        let mut config = CommandIntentConfig::default();
        config.route_safe_commands = Some(true);
        config.route_tests = Some(RouteLevel::Active);
        assert!(!config.is_active_for_family(CommandIntentFamily::Tests));

        config.mode = Some(crate::config::schema::CommandIntentMode::Active);
        assert!(config.is_active_for_family(CommandIntentFamily::Tests));
    }

    #[test]
    fn is_active_for_family_requires_active_level() {
        let mut config = CommandIntentConfig::default();
        config.mode = Some(crate::config::schema::CommandIntentMode::Active);
        config.route_tests = Some(RouteLevel::Observe);
        assert!(!config.is_active_for_family(CommandIntentFamily::Tests));

        config.route_tests = Some(RouteLevel::Active);
        assert!(config.is_active_for_family(CommandIntentFamily::Tests));
    }

    #[test]
    fn route_level_default_is_observe() {
        assert_eq!(RouteLevel::default(), RouteLevel::Observe);
    }

    #[test]
    fn config_all_new_families_default_to_off() {
        let config = CommandIntentConfig::default();
        assert!(!config.is_enabled(CommandIntentFamily::Build));
        assert!(!config.is_enabled(CommandIntentFamily::Lint));
        assert!(!config.is_enabled(CommandIntentFamily::Format));
    }

    #[tokio::test]
    async fn bash_no_config_produces_no_routing_metadata() {
        let tool = rooted_bash();
        let input = serde_json::json!({"command": "echo hello"});
        let result = tool.execute(input).await.unwrap();
        assert!(result.contains("hello"));
        assert!(!result.contains("[intent:"));
    }

    #[tokio::test]
    async fn bash_with_config_attaches_routing_metadata() {
        let mut cic = CommandIntentConfig::default();
        cic.route_safe_commands = Some(true);
        cic.route_tests = Some(RouteLevel::Observe);

        let tool = rooted_bash().with_command_intent_config(cic);
        let input = serde_json::json!({"command": "echo hello"});
        let result = tool.execute(input).await.unwrap();
        assert!(result.contains("[intent:"));
        assert!(result.contains("backend:"));
        assert!(result.contains("routing:"));
    }

    #[tokio::test]
    async fn bash_test_command_metadata_when_enabled() {
        let mut cic = CommandIntentConfig::default();
        cic.route_safe_commands = Some(true);
        cic.route_tests = Some(RouteLevel::Observe);

        let tool = rooted_bash().with_command_intent_config(cic);
        let input = serde_json::json!({"command": "cargo test --help"});
        let result = tool.execute(input).await.unwrap();
        assert!(result.contains("intent: test"));
        assert!(result.contains("backend: test-runner"));
        assert!(result.contains("projector: test-report"));
        assert!(result.contains("routing: enabled"));
    }

    #[tokio::test]
    async fn bash_test_command_metadata_when_disabled() {
        let mut cic = CommandIntentConfig::default();
        cic.route_safe_commands = Some(true);
        cic.route_tests = Some(RouteLevel::Off);

        let tool = rooted_bash().with_command_intent_config(cic);
        let input = serde_json::json!({"command": "cargo test --help"});
        let result = tool.execute(input).await.unwrap();
        assert!(result.contains("intent: test"));
        assert!(result.contains("routing: disabled"));
    }

    #[tokio::test]
    async fn bash_git_readonly_metadata() {
        let mut cic = CommandIntentConfig::default();
        cic.route_safe_commands = Some(true);
        cic.route_git_read = Some(RouteLevel::Observe);

        let (_repo, tool) = rooted_bash_in_temp_git_repo();
        let tool = tool.with_command_intent_config(cic);
        let input = serde_json::json!({"command": "git status"});
        let result = tool.execute(input).await.unwrap();
        assert!(result.contains("intent: git-readonly"));
        assert!(result.contains("backend: git"));
        assert!(result.contains("routing: enabled"));
    }

    #[tokio::test]
    async fn bash_search_metadata() {
        let mut cic = CommandIntentConfig::default();
        cic.route_safe_commands = Some(true);
        cic.route_search = Some(RouteLevel::Observe);

        let tool = rooted_bash().with_command_intent_config(cic);
        let input = serde_json::json!({"command": "grep -rn 'pattern' src/"});
        let result = tool.execute(input).await.unwrap();
        assert!(result.contains("intent: search-readonly"));
        assert!(result.contains("backend: managed-argv"));
        assert!(result.contains("projector: file-search"));
        assert!(result.contains("routing: enabled"));
    }

    #[tokio::test]
    async fn bash_python_metadata_when_disabled() {
        let mut cic = CommandIntentConfig::default();
        cic.route_safe_commands = Some(true);
        cic.route_python = Some(RouteLevel::Off);

        let tool = rooted_bash().with_command_intent_config(cic);
        let input = serde_json::json!({"command": "python3 -c 'print(1)'"});
        let result = tool.execute(input).await.unwrap();
        assert!(result.contains("python"));
        assert!(result.contains("routing: disabled"));
    }

    #[tokio::test]
    async fn bash_raw_shell_metadata() {
        let mut cic = CommandIntentConfig::default();
        cic.route_safe_commands = Some(true);
        cic.route_tests = Some(RouteLevel::Off);

        let tool = rooted_bash().with_command_intent_config(cic);
        let input = serde_json::json!({"command": "echo hello"});
        let result = tool.execute(input).await.unwrap();
        assert!(result.contains("intent: raw-shell"));
        assert!(result.contains("backend: raw-shell"));
        assert!(result.contains("routing: disabled"));
    }

    #[tokio::test]
    async fn observe_mode_runs_raw_shell_for_test_command() {
        let mut cic = CommandIntentConfig::default();
        cic.route_safe_commands = Some(true);
        cic.route_tests = Some(RouteLevel::Observe);
        cic.mode = Some(crate::config::schema::CommandIntentMode::Observe);

        let tool = rooted_bash().with_command_intent_config(cic);
        let input = serde_json::json!({"command": "echo observe-test-ok"});
        let result = tool.execute(input).await.unwrap();
        assert!(
            result.contains("observe-test-ok"),
            "command must execute via raw shell"
        );
        assert!(result.contains("mode: observe"));
        assert!(result.contains("intent: raw-shell"));
    }

    #[tokio::test]
    async fn observe_mode_appends_metadata() {
        let mut cic = CommandIntentConfig::default();
        cic.route_safe_commands = Some(true);
        cic.route_tests = Some(RouteLevel::Observe);

        let tool = rooted_bash().with_command_intent_config(cic);
        let input = serde_json::json!({"command": "echo hello"});
        let result = tool.execute(input).await.unwrap();
        assert!(result.contains("[intent:"), "metadata must be present");
        assert!(
            result.contains("mode: observe"),
            "mode must appear in metadata"
        );
    }

    #[tokio::test]
    async fn observe_mode_is_default_when_not_set() {
        let mut cic = CommandIntentConfig::default();
        cic.route_safe_commands = Some(true);

        let tool = rooted_bash().with_command_intent_config(cic);
        let input = serde_json::json!({"command": "echo default-mode"});
        let result = tool.execute(input).await.unwrap();
        assert!(
            result.contains("mode: observe"),
            "default mode must be observe"
        );
    }

    #[tokio::test]
    async fn route_mode_falls_back_to_observe_and_warns() {
        let mut cic = CommandIntentConfig::default();
        cic.route_safe_commands = Some(true);
        cic.route_tests = Some(RouteLevel::Observe);
        cic.mode = Some(crate::config::schema::CommandIntentMode::Route);

        let tool = rooted_bash().with_command_intent_config(cic);
        let input = serde_json::json!({"command": "echo route-fallback-ok"});
        let result = tool.execute(input).await.unwrap();
        assert!(
            result.contains("route-fallback-ok"),
            "command must execute even in route mode"
        );
        assert!(
            result.contains("mode: route (fallback: observe)"),
            "metadata must show route fallback"
        );
    }

    #[tokio::test]
    async fn route_mode_does_not_change_execution_path() {
        let mut cic = CommandIntentConfig::default();
        cic.route_safe_commands = Some(true);
        cic.route_tests = Some(RouteLevel::Observe);
        cic.route_git_read = Some(RouteLevel::Observe);
        cic.route_search = Some(RouteLevel::Observe);
        cic.route_python = Some(RouteLevel::Observe);
        cic.mode = Some(crate::config::schema::CommandIntentMode::Route);

        let tool = rooted_bash().with_command_intent_config(cic);

        let input = serde_json::json!({"command": "echo routing-inactive"});
        let result = tool.execute(input).await.unwrap();
        assert!(
            result.contains("routing-inactive"),
            "must execute via raw shell"
        );

        let input = serde_json::json!({"command": "echo git-fallback"});
        let result = tool.execute(input).await.unwrap();
        assert!(
            result.contains("git-fallback"),
            "must execute via raw shell"
        );
    }

    #[tokio::test]
    async fn no_config_produces_no_metadata_no_mode() {
        let tool = rooted_bash();
        let input = serde_json::json!({"command": "echo clean"});
        let result = tool.execute(input).await.unwrap();
        assert!(result.contains("clean"));
        assert!(!result.contains("[intent:"), "no metadata without config");
        assert!(!result.contains("mode:"), "no mode without config");
    }

    #[tokio::test]
    async fn route_safe_commands_true_alone_does_not_enable_routing() {
        let mut cic = CommandIntentConfig::default();
        cic.route_safe_commands = Some(true);
        cic.route_tests = Some(RouteLevel::Observe);

        let tool = rooted_bash().with_command_intent_config(cic);
        let input = serde_json::json!({"command": "cargo test --help"});
        let result = tool.execute(input).await.unwrap();
        assert!(result.contains("intent: test"), "must classify as test");
        assert!(
            result.contains("mode: observe"),
            "must remain in observe mode"
        );
        assert!(
            result.contains("routing: enabled"),
            "family can be enabled for metadata annotation"
        );
    }

    #[tokio::test]
    async fn active_mode_routes_git_to_native_tool() {
        std::env::remove_var("CODEGG_ROUTING_DISABLE");
        let mut cic = CommandIntentConfig::default();
        cic.route_safe_commands = Some(true);
        cic.route_git_read = Some(RouteLevel::Active);
        cic.mode = Some(crate::config::schema::CommandIntentMode::Active);

        let (_repo, tool) = rooted_bash_in_temp_git_repo();
        let tool = tool.with_command_intent_config(cic);
        let input = serde_json::json!({"command": "git status"});
        let result = execute_with_accepted_full_host(&tool, input).await.unwrap();
        assert!(
            result.contains("[exit code:"),
            "command must produce exit code in output: {}",
            result
        );
        assert!(
            result.contains("mode: active"),
            "metadata must show active mode: {}",
            result
        );
    }

    #[tokio::test]
    async fn active_mode_test_command_requires_scheduler() {
        std::env::remove_var("CODEGG_ROUTING_DISABLE");
        let mut cic = CommandIntentConfig::default();
        cic.route_safe_commands = Some(true);
        cic.route_tests = Some(RouteLevel::Active);
        cic.mode = Some(crate::config::schema::CommandIntentMode::Active);

        let tool = rooted_bash().with_command_intent_config(cic);
        let input = serde_json::json!({"command": "cargo test --help"});
        let error = execute_with_accepted_full_host(&tool, input)
            .await
            .expect_err("active test routing must not bypass the scheduler");
        assert!(error.to_string().contains("requires the daemon scheduler"));
    }

    #[tokio::test]
    async fn observe_mode_still_runs_raw_shell_for_git() {
        let mut cic = CommandIntentConfig::default();
        cic.route_safe_commands = Some(true);
        cic.route_git_read = Some(RouteLevel::Observe);
        cic.mode = Some(crate::config::schema::CommandIntentMode::Observe);

        let (_repo, tool) = rooted_bash_in_temp_git_repo();
        let tool = tool.with_command_intent_config(cic);
        let input = serde_json::json!({"command": "git status"});
        let result = tool.execute(input).await.unwrap();
        assert!(result.contains("mode: observe"));
        assert!(result.contains("[exit code:"));
    }

    #[tokio::test]
    async fn active_mode_off_level_kill_switch_prevents_routing() {
        let mut cic = CommandIntentConfig::default();
        cic.route_safe_commands = Some(true);
        cic.route_git_read = Some(RouteLevel::Off);
        cic.mode = Some(crate::config::schema::CommandIntentMode::Active);

        let (_repo, tool) = rooted_bash_in_temp_git_repo();
        let tool = tool.with_command_intent_config(cic);
        let input = serde_json::json!({"command": "git status"});
        let result = tool.execute(input).await.unwrap();
        assert!(
            result.contains("mode: active"),
            "metadata shows active mode"
        );
        assert!(result.contains("routing: disabled"), "routing is disabled");
    }

    #[tokio::test]
    async fn env_kill_switch_disables_active_routing() {
        let mut cic = CommandIntentConfig::default();
        cic.route_safe_commands = Some(true);
        cic.route_git_read = Some(RouteLevel::Active);
        cic.mode = Some(crate::config::schema::CommandIntentMode::Active);

        let (_repo, tool) = rooted_bash_in_temp_git_repo();
        let tool = tool
            .with_routing_disabled_env(true)
            .with_command_intent_config(cic);
        let input = serde_json::json!({"command": "git status"});
        let result = tool.execute(input).await.unwrap();
        assert!(result.contains("[exit code:"));
    }

    #[tokio::test]
    async fn active_mode_build_command_requires_scheduler() {
        std::env::remove_var("CODEGG_ROUTING_DISABLE");
        let mut cic = CommandIntentConfig::default();
        cic.route_safe_commands = Some(true);
        cic.route_build = Some(RouteLevel::Active);
        cic.mode = Some(crate::config::schema::CommandIntentMode::Active);

        let tool = rooted_bash().with_command_intent_config(cic);
        let input = serde_json::json!({"command": "cargo check"});
        let error = execute_with_accepted_full_host(&tool, input)
            .await
            .expect_err("build routing must not bypass the scheduler");
        assert!(error.to_string().contains("requires the daemon scheduler"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn active_mode_python_command_routes() {
        std::env::remove_var("CODEGG_ROUTING_DISABLE");
        let mut cic = CommandIntentConfig::default();
        cic.route_safe_commands = Some(true);
        cic.route_python = Some(RouteLevel::Active);
        cic.mode = Some(crate::config::schema::CommandIntentMode::Active);

        let tool = rooted_bash().with_command_intent_config(cic);
        let input = serde_json::json!({"command": "python3 -c 'print(42)'"});
        let error = execute_with_accepted_full_host(&tool, input)
            .await
            .expect_err("python routing must not bypass the scheduler");
        assert!(
            error.to_string().contains("requires scheduler admission"),
            "python routing must return typed scheduler-unavailable error: {}",
            error
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn scheduler_unavailable_python_returns_typed_error() {
        std::env::remove_var("CODEGG_ROUTING_DISABLE");
        let mut cic = CommandIntentConfig::default();
        cic.route_safe_commands = Some(true);
        cic.route_python = Some(RouteLevel::Active);
        cic.mode = Some(crate::config::schema::CommandIntentMode::Active);

        let tool = rooted_bash().with_command_intent_config(cic);
        let input = serde_json::json!({"command": "python3 -c 'import sys; print(sys.version)'"});
        let error = execute_with_accepted_full_host(&tool, input)
            .await
            .expect_err("scheduler unavailability must not panic");
        let msg = error.to_string();
        assert!(
            msg.contains("scheduler admission") || msg.contains("scheduler is disabled"),
            "must return typed scheduler error without panic: {}",
            msg
        );
    }

    #[tokio::test]
    async fn active_mode_search_command_requires_scheduler() {
        std::env::remove_var("CODEGG_ROUTING_DISABLE");
        let mut cic = CommandIntentConfig::default();
        cic.route_safe_commands = Some(true);
        cic.route_search = Some(RouteLevel::Active);
        cic.mode = Some(crate::config::schema::CommandIntentMode::Active);

        let tool = rooted_bash().with_command_intent_config(cic);
        let input = serde_json::json!({"command": "rg --version"});
        let error = execute_with_accepted_full_host(&tool, input)
            .await
            .expect_err("search routing must not bypass the scheduler");
        assert!(error.to_string().contains("requires the daemon scheduler"));
    }

    #[tokio::test]
    async fn route_mode_alias_uses_active_git_route_with_accepted_authority() {
        let mut cic = CommandIntentConfig::default();
        cic.route_safe_commands = Some(true);
        cic.route_git_read = Some(RouteLevel::Active);
        cic.mode = Some(crate::config::schema::CommandIntentMode::Route);

        let (_repo, tool) = rooted_bash_in_temp_git_repo();
        let tool = tool.with_command_intent_config(cic);
        let input = serde_json::json!({"command": "git status"});
        let result = execute_with_accepted_full_host(&tool, input).await.unwrap();
        assert!(result.contains("[exit code:"));
        assert!(
            result.contains("backend: git"),
            "deprecated route mode must use the active Git route"
        );
    }

    #[tokio::test]
    async fn active_mode_raw_shell_falls_back_to_raw_shell() {
        let mut cic = CommandIntentConfig::default();
        cic.route_safe_commands = Some(true);
        cic.mode = Some(crate::config::schema::CommandIntentMode::Active);

        let tool = rooted_bash().with_command_intent_config(cic);
        let input = serde_json::json!({"command": "echo active-fallback"});
        let result = tool.execute(input).await.unwrap();
        assert!(
            result.contains("active-fallback"),
            "command must execute via raw shell fallback"
        );
    }

    #[test]
    fn built_in_risk_pattern_does_not_terminally_reject() {
        // Built-in risk classifiers inform review but do not reject in the
        // tool-side text policy.
        let tool = rooted_bash();
        let parts: Vec<&str> = "rm -rf /".split_whitespace().collect();
        assert!(tool.check_command_security("rm -rf /", &parts).is_ok());
        assert!(policy::find_ask_pattern("rm -rf /").is_some());
    }

    #[test]
    fn child_git_ceiling_cannot_be_bypassed_by_shell_spelling() {
        let dir = tempfile::tempdir().expect("child ceiling test root");
        let root = dir.path();
        assert!(super::policy::validate_child_workspace_command("echo ok", &[], root).is_ok());
        assert!(super::policy::validate_child_workspace_command("cd /tmp", &[], root).is_err());
        assert!(
            super::policy::validate_child_workspace_command("echo hi; cd ..", &[], root).is_err()
        );
    }

    #[test]
    fn unused_intent_import_stays_available_for_future_routing() {
        let _ = CommandIntentKind::RawShell;
    }
}

#[cfg(test)]
mod timeout_execution_tests {
    use super::*;
    use crate::tool::backend::ToolExecutionContext;

    /// A `BashTool` with no `workspace_root` has no directory it is
    /// allowed to run in, and now fails closed with
    /// `ToolError::MissingWorkspaceRoot` instead of inheriting the test
    /// process's cwd. Tests that exercise routing or execution must therefore
    /// name a root explicitly, which is what the daemon always does.
    fn rooted_bash() -> BashTool {
        let mut tool = BashTool::new();
        // The repo, not temp: some tests run real `git` commands, and the
        // repository is what the process cwd used to supply implicitly.
        tool.workspace_root = Some(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")));
        tool
    }

    /// End-to-end proof against a real child: a timed-out command reports
    /// what it managed to print. Before this change the tool returned only
    /// the command name and the drained pipes were discarded.
    #[tokio::test]
    async fn a_timed_out_command_still_reports_what_it_printed() {
        let tool = rooted_bash();
        let input = serde_json::json!({
            "command": "echo BUILD-STEP-42-OK; sleep 30",
            "timeout": 2
        });
        let err = tool
            .execute(input)
            .await
            .expect_err("sleep 30 must time out");
        let text = err.to_string();
        assert!(
            text.contains("BUILD-STEP-42-OK"),
            "partial output must reach the model: {text}"
        );
        assert!(text.contains("timed out"), "{text}");
    }

    /// The context the broker threads in wins over the argument default, so
    /// the wrapper and the child cannot end up on different durations.
    #[tokio::test]
    async fn the_brokered_timeout_governs_the_child_process() {
        let tool = rooted_bash();
        let mut ctx =
            ToolExecutionContext::with_backend(crate::tool::backend::ToolBackendKind::Native);
        ctx.timeout_ms = Some(2_000);
        let err = tool
            .execute_inner(serde_json::json!({ "command": "sleep 30" }), Some(&ctx))
            .await
            .expect_err("brokered 2s timeout must fire");
        assert!(err.to_string().contains("timed out"), "{err}");
    }

    /// A command that finishes inside a model-granted long budget is not
    /// cut off: the whole point of the model-visible timeout is that a
    /// legitimate slow run survives.
    #[tokio::test]
    async fn a_model_requested_long_timeout_is_not_cut_short() {
        let tool = rooted_bash();
        let mut ctx =
            ToolExecutionContext::with_backend(crate::tool::backend::ToolBackendKind::Native);
        ctx.timeout_ms = Some(30_000);
        let out = tool
            .execute_inner(
                serde_json::json!({ "command": "sleep 2; echo LONG-RUN-SURVIVED" }),
                Some(&ctx),
            )
            .await
            .expect("a 2s command inside a 30s budget must succeed");
        assert!(out.contains("LONG-RUN-SURVIVED"), "{out}");
    }

    #[tokio::test]
    async fn session_scratch_is_shared_across_bash_invocations() {
        // The test allocates a real scratch tree, so it must not do that in
        // the developer's own scratch root.
        let _scratch_root = crate::scratch::isolated_scratch_root("bash-scratch");
        let session_id = format!("scratch-trajectory-{}", uuid::Uuid::new_v4());
        let scratch = crate::scratch::session_scratch_dir(&session_id).unwrap();
        let mut ctx =
            ToolExecutionContext::with_backend(crate::tool::backend::ToolBackendKind::Native);
        ctx.session_id = Some(session_id);
        let tool = rooted_bash();
        tool.execute_inner(
            serde_json::json!({
                "command": "printf session-scratch-ok > \"$CODEGG_SCRATCH_DIR/trajectory.txt\""
            }),
            Some(&ctx),
        )
        .await
        .expect("first invocation writes a session scratch artifact");
        let output = tool
            .execute_inner(
                serde_json::json!({ "command": "cat \"$CODEGG_SCRATCH_DIR/trajectory.txt\"" }),
                Some(&ctx),
            )
            .await
            .expect("second invocation reads the same session scratch artifact");
        assert!(output.contains("session-scratch-ok"), "{output}");
        let environment = tool
            .execute_inner(
                serde_json::json!({
                    "command": "printf '%s|%s|%s|%s' \"$CODEGG_SCRATCH_DIR\" \"$TMPDIR\" \"$TMP\" \"$TEMP\""
                }),
                Some(&ctx),
            )
            .await
            .expect("managed Bash receives all scratch environment variables");
        let values = environment
            .lines()
            .find(|line| line.contains('|'))
            .expect("scratch variables are printed")
            .split('|')
            .collect::<Vec<_>>();
        assert_eq!(values, vec![scratch.to_string_lossy().as_ref(); 4]);
        std::fs::remove_dir_all(scratch).expect("remove test-owned scratch directory");
    }

    #[test]
    fn plan_mode_allows_pipes_and_cd_noop_but_blocks_mutation() {
        use crate::command_intent::CommandIntentContext;
        let root = std::path::PathBuf::from("/repo");
        let ctx = CommandIntentContext {
            workspace_root: Some(root.clone()),
            cwd: Some(root.clone()),
        };
        assert!(plan_mode_compound_is_read_only(
            "git status --porcelain | head",
            &ctx
        ));
        assert!(plan_mode_compound_is_read_only(
            "cd /repo && git status",
            &ctx
        ));
        assert!(!plan_mode_compound_is_read_only(
            "echo hi && rm -rf /tmp/x",
            &ctx
        ));
        assert!(!plan_mode_compound_is_read_only("ls > /tmp/out", &ctx));
    }
}
