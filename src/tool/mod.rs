//! Tool registry and built-in tools.

pub mod apply_patch;
pub mod authorization;
pub mod backend;
pub mod backend_config;
pub mod bash;
pub mod batch;
pub mod batch_fetch;
pub mod broker;
pub mod catalog;
pub mod ci_watch;
pub mod codesearch;
pub mod commit;
pub mod contract;
pub mod destructive;
pub mod deterministic;
pub mod diff;
pub mod disabled;
pub mod disclosure;
pub mod edit;
pub mod evidence_bundle;
pub mod extension;
pub mod factory;
pub mod formatter;
pub mod git;
pub mod git_read;
pub mod glob;
pub mod goal;
pub mod grep;
pub mod image;
pub mod integrated_config;
pub mod invalid;
pub mod job;
pub mod list;
pub mod lsp;
pub mod lsp_preview_apply;
pub mod lsp_read;
pub(crate) mod lsp_security;
pub mod mcp_resource;
pub mod memory;
pub mod patch_util;
pub mod plan;
#[path = "../plan_corpus_repository_binding.rs"]
pub mod plan_corpus_repository_binding;
pub mod plugin;
pub mod present;
pub mod process_admission;
pub mod process_capability;
pub mod program_cache;
pub mod program_manifest;
pub mod question;
pub mod read;
pub mod remote;
pub mod replace;
pub mod repo_fetch;
pub mod repo_map;
pub mod repo_search;
pub mod research;
pub mod research_search;
pub mod review;
pub mod risk;
pub mod security;
pub mod security_search;
pub mod session_working_directory;
pub mod skill;
pub mod skill_proposal;
pub mod task;
pub mod terminal;
pub mod test;
pub mod todo;
pub mod tool_program;
pub mod tool_program_context;
pub mod tool_program_ledger;
pub mod tool_program_result;
pub mod tool_program_source;
pub mod tool_search;
pub mod util;
pub mod verify;
pub mod webfetch;
pub mod websearch;
pub mod work_order;
pub mod work_plan;
pub mod write;
pub mod writer_fence;

use async_trait::async_trait;
use codegg_core::decision::DecisionEngine as _;
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

pub use crate::browser;
use crate::error::ToolError;

pub use backend::{
    BackendDomain, ExternalToolBackendConfig, StructuredToolResult, ToolBackendConfig,
    ToolBackendKind, ToolExecutionContext, ToolImplementationBackend, ToolProvenance, ToolTrust,
};

pub use broker::{
    BrokerAuthority, BrokerError, BrokerInvocationContext, BrokerResult, ToolBroker,
    ToolBrokerConfig,
};

pub mod retry;

pub use contract::{
    ContractValidationError, IdempotencyClass, ToolArtifactHandle, ToolCaller, ToolCallerPolicy,
    ToolContract, ToolContractCatalog, ToolEffectClass, ToolProjectionPolicy, ToolRetryPolicy,
    ToolTerminalStatus, ToolValue,
};
pub use remote::{
    RemoteAttachment, RemoteAttachmentIdentity, RemoteProxyTool, RemoteRefusalTool,
    RemoteRegistryError, RemoteToolClass,
};

/// Turn-local, explicitly owned preview registry shared by model-facing LSP tools;
/// dropping the owning registry drops preview state.
pub type LspPreviewRegistryHandle =
    Arc<parking_lot::Mutex<egglsp::preview_registry::PreviewArtifactRegistry>>;

static DEFAULT_REGISTRY: Lazy<ToolRegistry> = Lazy::new(ToolRegistry::with_defaults);

#[inline]
pub fn default_registry() -> &'static ToolRegistry {
    &DEFAULT_REGISTRY
}

/// Classification of a tool's safety properties, used by the permission system to
/// short-circuit read-only and safe-mutating tools so they never prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolCategory {
    ReadOnly,
    SafeMutating,
    Mutating,
    ShellExec,
}

impl ToolCategory {
    /// Whether this category should never produce a permission prompt (except policy escalation).
    pub fn is_permission_free(self) -> bool {
        matches!(self, ToolCategory::ReadOnly | ToolCategory::SafeMutating)
    }
}

#[async_trait]
// async-trait's desugared future is already `#[must_use]`; suppress the macro-injected lint (stable >=1.99).
#[allow(clippy::double_must_use)]
pub trait Tool: Send + Sync {
    fn name(&self) -> &str;
    fn description(&self) -> &str;
    fn parameters(&self) -> serde_json::Value;
    async fn execute(&self, input: serde_json::Value) -> Result<String, ToolError>;

    /// How this tool behaves on a remote workspace (ADR-0072 D8). Every implementation
    /// must declare exactly one class; `scripts/check_remote_tool_classification.py` verifies it.
    fn remote_class(&self) -> RemoteToolClass;

    /// Tool safety category; defaults to `Mutating` (conservative).
    fn category(&self) -> ToolCategory {
        ToolCategory::Mutating
    }

    /// Set the list of tool names available for on-demand discovery; default is no-op.
    fn set_available_tools(&mut self, _tools: Vec<String>) {}

    /// Whether this tool is deferred from every request and loaded on demand via `tool_search`.
    fn defer_loading(&self) -> bool {
        false
    }

    /// Opt-in structured execution; the default delegates to `execute()` with a legacy provenance
    /// record. Tools with backend metadata should override to attach provenance/trust/timing.
    async fn execute_structured(
        &self,
        input: serde_json::Value,
        ctx: Option<ToolExecutionContext>,
    ) -> Result<StructuredToolResult, ToolError> {
        // Restricted shared-checkout profile refuses unqualified process surfaces at the
        // tool boundary before any process exists. The default is the widest net; any
        // override must perform the same check.
        // c005-denial: tool-boundary
        crate::tool::process_admission::admit_tool_process(self.name(), ctx.as_ref()).await?;
        let output = self.execute(input).await?;
        Ok(StructuredToolResult::legacy(self.name(), output))
    }

    /// Whether the tool appears in model-facing definitions; defaults to `true` (can still be invoked by name).
    fn expose_in_definitions(&self) -> bool {
        true
    }

    /// Whether the registered implementation has a functional execution backend for this turn.
    fn has_functional_backend(&self) -> bool {
        true
    }

    /// Tool contract metadata; the default builds a conservative legacy contract
    /// (direct-only, non-idempotent, no cache, no retry).
    fn contract(&self, tool_name: &str, input_schema: serde_json::Value) -> contract::ToolContract {
        contract::ToolContract::legacy(tool_name, input_schema)
    }

    /// Causal preconditions/effects contract for the causal-frontier experiment; `None`
    /// means "not causally classifiable" and changes no authorization, retry, cache, or permission.
    fn causal_contract(&self) -> Option<crate::tool_advisor::causal_frontier::ToolCausalContract> {
        None
    }
}

/// Forwarding impl so a heterogeneous `Box<dyn Tool>` can be registered; used by
/// `ToolRegistry::with_options` fail-closed arms.
#[async_trait]
impl Tool for Box<dyn Tool> {
    fn name(&self) -> &str {
        self.as_ref().name()
    }

    fn description(&self) -> &str {
        self.as_ref().description()
    }

    fn parameters(&self) -> serde_json::Value {
        self.as_ref().parameters()
    }

    async fn execute(&self, input: serde_json::Value) -> Result<String, ToolError> {
        self.as_ref().execute(input).await
    }

    fn category(&self) -> ToolCategory {
        self.as_ref().category()
    }

    fn remote_class(&self) -> RemoteToolClass {
        self.as_ref().remote_class()
    }

    fn set_available_tools(&mut self, tools: Vec<String>) {
        self.as_mut().set_available_tools(tools);
    }

    fn defer_loading(&self) -> bool {
        self.as_ref().defer_loading()
    }

    async fn execute_structured(
        &self,
        input: serde_json::Value,
        ctx: Option<ToolExecutionContext>,
    ) -> Result<StructuredToolResult, ToolError> {
        self.as_ref().execute_structured(input, ctx).await
    }

    fn expose_in_definitions(&self) -> bool {
        self.as_ref().expose_in_definitions()
    }

    fn has_functional_backend(&self) -> bool {
        self.as_ref().has_functional_backend()
    }

    fn contract(&self, tool_name: &str, input_schema: serde_json::Value) -> contract::ToolContract {
        self.as_ref().contract(tool_name, input_schema)
    }

    fn causal_contract(&self) -> Option<crate::tool_advisor::causal_frontier::ToolCausalContract> {
        self.as_ref().causal_contract()
    }
}

/// Refuse a workspace-scoped tool with no resolved root rather than register it
/// against the sentinel root; the wrapper preserves the tool's contract and is introspectable.
pub(crate) fn unrooted(inner: Box<dyn Tool>) -> Box<dyn Tool> {
    Box::new(crate::tool::disabled::UnrootedTool::wrapping(inner))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolResult {
    pub tool_name: String,
    pub input: serde_json::Value,
    pub output: String,
    pub success: bool,
}

pub struct ToolRegistry {
    tools: HashMap<String, Box<dyn Tool>>,
    todo_state: Arc<tokio::sync::Mutex<crate::task_state::TodoState>>,
    catalog: catalog::ToolCatalog,
    tool_search_session: tool_search::ToolSearchSession,
    tool_backends: ToolBackendConfig,
    integrated_config: integrated_config::IntegratedToolRuntimeConfig,
    search_runtime: crate::search_backend::SearchRuntimeContext,
    sandbox_profile: codegg_core::approval::SandboxProfile,
    lsp_preview_registry: Option<LspPreviewRegistryHandle>,
    lsp_service: Option<Arc<crate::lsp::service::LspService>>,
    decision_engine: Arc<dyn codegg_core::decision::DecisionEngine>,
    decision_backend: crate::tool_advisor::DecisionBackendResolution,
    advisor_mode: crate::tool_advisor::AdvisorMode,
    /// The process admission policy for this registry's execution scope. `None` means
    /// an ordinary profile, not the restricted shared profile.
    process_admission: Option<crate::tool::process_admission::SharedProcessAdmission>,
    default_working_directory: Option<std::path::PathBuf>,
    plan_corpus_binding:
        Option<crate::tool::plan_corpus_repository_binding::PlanCorpusRepositoryBinding>,
    plan_corpus_pool: Option<sqlx::SqlitePool>,
    /// Present only after `into_remote_registry` converts this registry to a remote proxy.
    remote_attachment: Option<remote::RemoteAttachmentIdentity>,
}

impl Default for ToolRegistry {
    fn default() -> Self {
        Self::with_defaults()
    }
}

/// Authoritative input for tool registration; other constructors wrap this and call `with_options`.
#[derive(Default)]
pub struct ToolRegistryOptions {
    /// Optional local advisor configuration; `None` keeps default-off behavior.
    pub tool_advisor: Option<codegg_config::schema::ToolAdvisorConfig>,
    /// Optional backend config resolved with the advisor policy as one per-turn snapshot.
    pub decision_engine: Option<codegg_config::schema::DecisionEngineConfig>,
    /// Optional shared todo state; `None` registers a default in-memory `TodoWriteTool`.
    pub todo_state: Option<Arc<tokio::sync::Mutex<crate::task_state::TodoState>>>,
    /// Optional task-state policy; with `todo_state`, gates whether todowrite/todoread register.
    pub todo_policy: Option<crate::model_profile::types::TaskStatePolicy>,
    /// Optional SQLite pool for session-todo persistence.
    pub pool: Option<sqlx::SqlitePool>,
    /// Optional session id paired with `pool` for session-todo persistence.
    pub session_id: Option<String>,
    /// Optional pre-built LSP service; `None` refuses both LSP tools rather than create one.
    pub lsp_service: Option<Arc<crate::lsp::service::LspService>>,
    /// Daemon-owned editor document authority for dirty-preview rejection.
    pub document_service: Option<Arc<crate::document_service::DocumentService>>,
    /// Optional turn-local preview registry; creates an isolated handle when absent.
    pub lsp_preview_registry: Option<LspPreviewRegistryHandle>,
    /// Resolved per-domain backend configuration exposed to wrappers without re-parsing.
    pub tool_backends: ToolBackendConfig,
    pub browser: Option<codegg_config::schema::BrowserConfig>,
    /// Optional shared artifact store; with `context_session_id` enables `context_read`.
    pub context_artifact_store: Option<Arc<dyn crate::context::ContextArtifactStore>>,
    /// Optional session id required alongside `context_artifact_store` for `context_read`.
    pub context_session_id: Option<String>,
    /// Whether the `context_read` tool should be registered.
    pub context_read_enabled: bool,
    /// Optional LSP semantic-cache config; `None` uses the disabled default.
    pub lsp_cache_config: Option<egglsp::cache::LspCacheConfig>,
    /// Resolved evidence/search backend config; `None` uses the default.
    pub evidence_config: Option<integrated_config::EvidenceBackendRuntimeConfig>,
    /// Resolved deterministic (eggsact) config; `None` uses the default.
    pub deterministic_config: Option<integrated_config::DeterministicToolsRuntimeConfig>,
    /// Resolved preflight config; `None` uses the default.
    pub preflight_config: Option<integrated_config::PreflightRuntimeConfig>,
    /// Optional run store; `Some` persists structured command/script records with artifact handles.
    pub run_store: Option<Arc<dyn codegg_core::run_store::RunStore>>,
    /// Private index publication backend. When `None`, `Add` is refused rather than
    /// falling back to the unsafe in-place `git add` route.
    pub publication: Option<Arc<crate::git_publication::GitIndexPublisher>>,
    /// Daemon-owned scheduler submission facade for heavy work.
    pub submission: Option<Arc<crate::scheduler::JobSubmissionService>>,
    /// Optional command-intent classification/routing configuration for Bash.
    pub command_intent: Option<crate::config::schema::CommandIntentConfig>,
    /// Explicit Windows shell selection for raw shell commands; `None` uses the platform default.
    pub windows_shell: Option<crate::config::schema::WindowsShellKind>,
    /// Canonical workspace root for filesystem tools; a missing root is explicit and refused.
    pub workspace_root: Option<std::path::PathBuf>,
    /// Canonical per-turn session default directory; `workspace_root` remains the authority and ceiling.
    pub working_directory: Option<std::path::PathBuf>,
    /// Restrict a child Git tool to local staging and commit operations.
    pub child_git_policy: Option<crate::tool::git::ChildGitPolicy>,
    /// Restrict the Git tool to read-only invocations for the named agent; distinct from
    /// `child_git_policy`, which governs an isolated child worktree's git authority.
    pub git_read_only: Option<String>,
    /// Immutable runtime-asset snapshot captured for the current turn.
    pub asset_snapshot: Option<Arc<crate::agent::asset_snapshot::ProjectAssetSnapshot>>,
    /// Shared path-free audit identity for recording skill activations.
    pub asset_pin: Option<Arc<std::sync::Mutex<crate::agent::asset_snapshot::RuntimeAssetPin>>>,
    /// Optional notification service for background tool program completions.
    pub notification_service:
        Option<Arc<crate::scheduler::tool_program_notifications::ToolProgramNotificationService>>,
    /// Optional job notification service; enables `test` background mode and the `job` control tool.
    pub job_notification_service:
        Option<Arc<crate::scheduler::job_notifications::JobNotificationService>>,
    /// Optional GitHub Actions watch service; enables `ci_watch`.
    pub ci_watch_service: Option<Arc<crate::scheduler::ci_watch::CiWatchService>>,
    /// Explicit runtime-owned search/MCP services for wrappers; production registries must
    /// pass the bootstrapped context so tools never consult process-global slots.
    pub search_runtime: Option<crate::search_backend::SearchRuntimeContext>,
    /// Turn-resolved provider handed to `research`; paired with `research_model`, enables
    /// the model-backed phases. Without it research uses deterministic fallbacks.
    pub research_provider: Option<Arc<dyn crate::provider::Provider>>,
    /// Model id paired with `research_provider`; both must be `Some` for model-backed research.
    pub research_model: Option<String>,
    /// Resolved sandbox profile for shell execution; `None` means `WorkspaceWrite`. Pass
    /// `FullHost` only for an explicit user-selected FullHost turn.
    pub sandbox_profile: Option<codegg_core::approval::SandboxProfile>,
    /// Daemon-owned curated memory store used by the bounded read tools.
    pub memory_store: Option<Arc<codegg_core::memory::MemoryStore>>,
    /// Host-resolved memory namespace set; unscoped constructors remain user-only.
    pub memory_read_scope: Option<codegg_core::memory::MemoryReadScope>,
    /// Stable host-derived project identity for resolving the planning corpus read root;
    /// distinct from `memory_read_scope`'s hashed namespace set.
    pub project_identity: Option<String>,
    /// Host-owned resolved extension catalog used by read-only discovery.
    pub extension_catalog: Option<Arc<crate::plugin::marketplace::MarketplaceService>>,
    /// Process admission policy for this execution scope; `None` leaves the ordinary
    /// profile where processes are unrestricted.
    pub process_admission: Option<crate::tool::process_admission::SharedProcessAdmission>,
}

/// Build the session's `research` tool, split out so network authorization and
/// model-backed phase decisions are directly testable.
pub(crate) fn build_research_tool(
    workspace_root: &std::path::Path,
    provider: Option<Arc<dyn crate::provider::Provider>>,
    model: Option<String>,
    search_runtime: crate::search_backend::SearchRuntimeContext,
) -> crate::tool::research::ResearchTool {
    // The research service is always rooted explicitly; an unrooted registry refuses the tool.
    let tool = crate::tool::research::ResearchTool::new(std::sync::Arc::new(
        crate::research::service::ResearchService::new(workspace_root.to_path_buf()),
    ))
    .with_search_runtime(search_runtime);
    match (provider, model) {
        (Some(provider), Some(model)) => tool.with_model_backed_phases(provider, model),
        // Either half alone leaves the provider/model guard unsatisfied; a lone provider is inert.
        _ => tool,
    }
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self {
            tools: HashMap::new(),
            todo_state: Arc::new(tokio::sync::Mutex::new(crate::task_state::TodoState::new())),
            catalog: catalog::ToolCatalog::new(),
            tool_search_session: tool_search::ToolSearchSession::new(),
            tool_backends: ToolBackendConfig::default(),
            integrated_config: integrated_config::IntegratedToolRuntimeConfig::default(),
            search_runtime: crate::search_backend::SearchRuntimeContext::default(),
            sandbox_profile: codegg_core::approval::SandboxProfile::WorkspaceWrite,
            lsp_preview_registry: None,
            lsp_service: None,
            decision_engine: Arc::new(codegg_core::decision::NoopDecisionEngine),
            decision_backend: crate::tool_advisor::DecisionBackendResolution {
                backend: "noop".into(),
                detail: "tool advisor is disabled".into(),
                state: codegg_core::decision::BackendState::Off,
                capabilities: codegg_core::decision::NoopDecisionEngine.capabilities(),
                promotion_qualified: false,
            },
            advisor_mode: crate::tool_advisor::AdvisorMode::Off,
            process_admission: None,
            default_working_directory: None,
            plan_corpus_binding: None,
            plan_corpus_pool: None,
            remote_attachment: None,
        }
    }

    /// Single authoritative registration sequence; other constructors build options and call this.
    pub fn with_options(options: ToolRegistryOptions) -> Self {
        Self::with_options_and_tool_search_session(options, tool_search::ToolSearchSession::new())
    }

    pub fn with_options_and_tool_search_session(
        options: ToolRegistryOptions,
        tool_search_session: tool_search::ToolSearchSession,
    ) -> Self {
        let mut registry = Self::new();
        registry.tool_search_session = tool_search_session;
        let todo_state = options
            .todo_state
            .clone()
            .unwrap_or_else(|| Arc::clone(&registry.todo_state));
        let todo_policy = options
            .todo_policy
            .clone()
            .unwrap_or_else(crate::model_profile::types::TaskStatePolicy::explicit_todo);
        registry.todo_state = Arc::clone(&todo_state);
        let workspace_root = options.workspace_root.clone();
        let plan_corpus_binding = options.project_identity.as_deref().and_then(|identity| {
            match crate::tool::plan_corpus_repository_binding::PlanCorpusRepositoryBinding::resolve(
                identity,
                workspace_root.as_deref(),
            ) {
                Ok(binding) => Some(binding),
                Err(error) => {
                    tracing::warn!(%error, "planning corpus read root is unavailable");
                    None
                }
            }
        });
        registry.plan_corpus_binding = plan_corpus_binding.clone();
        registry.plan_corpus_pool = options.pool.clone();
        registry.default_working_directory = options.working_directory.clone();
        let (decision_engine, decision_backend) = crate::tool_advisor::decision_engine_from_config(
            options.tool_advisor.as_ref(),
            options.decision_engine.as_ref(),
        );
        registry.decision_engine = Arc::clone(&decision_engine);
        registry.decision_backend = decision_backend.clone();
        let configured_mode = options
            .tool_advisor
            .as_ref()
            .map(|config| crate::tool_advisor::AdvisorMode::parse(config.mode.as_deref()))
            .unwrap_or(crate::tool_advisor::AdvisorMode::Off);
        registry.advisor_mode = if !options
            .tool_advisor
            .as_ref()
            .is_some_and(|config| config.enabled.unwrap_or(false))
        {
            crate::tool_advisor::AdvisorMode::Off
        } else if configured_mode == crate::tool_advisor::AdvisorMode::Promote
            && !decision_backend.promotion_qualified
        {
            tracing::warn!(
                backend = %decision_backend.backend,
                "advisor promotion requested but backend/artifact is not qualified; using observe"
            );
            crate::tool_advisor::AdvisorMode::Observe
        } else {
            configured_mode
        };
        // Explicit runtime-owned search/MCP services; no wrapper consults process-global slots.
        let search_runtime = options.search_runtime.clone().unwrap_or_default();

        registry.register(crate::tool::browser::tools::BrowserTool::new(
            options.browser.clone(),
        ));
        registry.register(crate::tool::browser::tools::BrowserActTool::new(
            options.browser.clone(),
        ));

        let bash_tool = if let Some(ref store) = options.run_store {
            crate::tool::bash::BashTool::default().with_run_store(store.clone())
        } else {
            crate::tool::bash::BashTool::default()
        };
        // A bash-routed `git add` reaches the same private-index publisher; without it `Add` refuses.
        let bash_tool = match options.publication.as_ref() {
            Some(publication) => bash_tool.with_publication(publication.clone()),
            None => bash_tool,
        };
        let bash_tool = bash_tool.with_windows_shell(options.windows_shell);
        let bash_tool = if let Some(root) = workspace_root.as_ref() {
            bash_tool.with_allowed_paths(vec![root.to_string_lossy().into_owned()])
        } else {
            bash_tool
        };
        // `BashTool::workspace_root` is the default workdir, pre-spawn child-workspace policy,
        // and command-intent context; leave it set independent of `child_git_policy`.
        let bash_tool = match workspace_root.clone() {
            Some(root) => bash_tool.with_workspace_root(root),
            None => bash_tool,
        };
        let bash_tool = match options.working_directory.clone() {
            Some(directory) => bash_tool.with_default_workdir(directory),
            None => bash_tool,
        };
        // The isolated child-Git worktree ceiling is separate and keyed on child Git policy;
        // never infer it from the ordinary workspace root.
        let bash_tool = match (&options.child_git_policy, workspace_root.as_ref()) {
            (Some(_), Some(root)) => bash_tool.with_child_workspace_ceiling(root.clone()),
            _ => bash_tool,
        };
        let bash_tool = if let Some(command_intent) = options.command_intent.clone() {
            bash_tool.with_command_intent_config(command_intent)
        } else {
            bash_tool
        };
        let bash_tool = if let Some(submission) = options.submission.clone() {
            bash_tool.with_submission(submission)
        } else {
            bash_tool
        };
        let bash_tool = if let Some(ref svc) = options.job_notification_service {
            bash_tool.with_job_notifications(svc.clone())
        } else {
            bash_tool
        };
        let bash_tool = if let Some(asset_pin) = options.asset_pin.clone() {
            bash_tool.with_asset_pin(asset_pin)
        } else {
            bash_tool
        };
        // Thread the resolved sandbox profile into BashTool using the authoritative workspace
        // root; FullHost intentionally carries no containment.
        let sandbox_profile = options
            .sandbox_profile
            .unwrap_or(codegg_core::approval::SandboxProfile::WorkspaceWrite);
        let bash_tool = if sandbox_profile.is_full_host() {
            tracing::info!(
                "sandbox profile FullHost: bash runs without CodeGG filesystem containment (explicit, auditable)"
            );
            bash_tool.with_configured_sandbox_profile(sandbox_profile)
        } else if workspace_root.is_none() {
            tracing::warn!(
                profile = sandbox_profile.as_str(),
                "sandbox profile requested without a workspace root; execution will refuse unavailable containment"
            );
            bash_tool.with_configured_sandbox_profile(sandbox_profile)
        } else if let Some(root) = workspace_root.as_ref() {
            match crate::security::sandbox::sandbox_config_for_profile(sandbox_profile, root) {
                Some(config) => bash_tool
                    .with_landlock_sandbox_custom(config)
                    .with_configured_sandbox_profile(sandbox_profile),
                None => bash_tool.with_configured_sandbox_profile(sandbox_profile),
            }
        } else {
            bash_tool.with_configured_sandbox_profile(sandbox_profile)
        };
        let verify_bash = bash_tool.clone();
        registry.register(bash_tool);
        registry.register(crate::tool::verify::VerifyTool::new(verify_bash));
        // `None` arms refuse rather than default; every `X::default()` seeds `allowed_root` from cwd.
        let read_tool = match workspace_root.as_ref() {
            Some(root) => crate::tool::read::ReadTool::default().with_allowed_root(root.clone()),
            None => crate::tool::read::ReadTool::default(),
        };
        let read_tool = match plan_corpus_binding.as_ref() {
            Some(binding) if workspace_root.is_some() => {
                read_tool.with_additional_read_root(binding.root.clone())
            }
            _ => read_tool,
        };
        registry.register_boxed(match workspace_root.as_ref() {
            Some(_) => Box::new(read_tool) as Box<dyn Tool>,
            None => unrooted(Box::new(read_tool)),
        });
        registry.register_boxed(match workspace_root.as_ref() {
            Some(root) => {
                Box::new(crate::tool::edit::EditTool::default().with_allowed_root(root.clone()))
                    as Box<dyn Tool>
            }
            None => unrooted(Box::new(crate::tool::edit::EditTool::default())),
        });
        registry.register_boxed(match workspace_root.as_ref() {
            Some(root) => {
                Box::new(crate::tool::write::WriteTool::default().with_allowed_root(root.clone()))
                    as Box<dyn Tool>
            }
            None => unrooted(Box::new(crate::tool::write::WriteTool::default())),
        });
        registry.register_boxed(match workspace_root.as_ref() {
            Some(root) => {
                Box::new(crate::tool::glob::GlobTool::default().with_allowed_root(root.clone()))
                    as Box<dyn Tool>
            }
            None => unrooted(Box::new(crate::tool::glob::GlobTool::default())),
        });
        registry.register_boxed(match workspace_root.as_ref() {
            Some(root) => {
                Box::new(crate::tool::grep::GrepTool::default().with_allowed_root(root.clone()))
                    as Box<dyn Tool>
            }
            None => unrooted(Box::new(crate::tool::grep::GrepTool::default())),
        });
        registry.register_boxed(match workspace_root.as_ref() {
            Some(root) => {
                Box::new(crate::tool::list::ListTool::default().with_allowed_root(root.clone()))
                    as Box<dyn Tool>
            }
            None => unrooted(Box::new(crate::tool::list::ListTool::default())),
        });
        registry.register(crate::tool::task::TaskTool::default());
        registry.register(
            crate::tool::webfetch::WebFetchTool::default()
                .with_search_runtime(search_runtime.clone()),
        );
        registry.register(crate::tool::websearch::WebSearchTool::with_search_runtime(
            search_runtime.clone(),
        ));
        // No resolved root: refuse the research tool; the cwd-rooted default is test-only.
        let research_tool: Box<dyn Tool> = match options.workspace_root.as_ref() {
            Some(root) => Box::new(build_research_tool(
                root,
                options.research_provider.clone(),
                options.research_model.clone(),
                search_runtime.clone(),
            )),
            None => unrooted(Box::new(crate::tool::research::ResearchTool::new(
                std::sync::Arc::new(crate::research::service::ResearchService::new(
                    std::path::PathBuf::new(),
                )),
            ))),
        };
        registry.register(research_tool);

        // Evidence/search wrappers register only when the backend is enabled and configured.
        let evidence_cfg = options.evidence_config.as_ref();
        let evidence_enabled = evidence_cfg.is_none_or(|c| c.enabled);
        let evidence_is_eggsearch = evidence_cfg.is_none_or(|c| c.backend == "eggsearch");
        if evidence_enabled && evidence_is_eggsearch {
            registry.register(
                crate::tool::repo_search::RepoSearchTool::with_search_runtime(
                    search_runtime.clone(),
                ),
            );
            registry.register(crate::tool::repo_fetch::RepoFetchTool::with_search_runtime(
                search_runtime.clone(),
            ));
            registry.register(
                crate::tool::security_search::SecuritySearchTool::with_search_runtime(
                    search_runtime.clone(),
                ),
            );
            registry.register(
                crate::tool::research_search::ResearchSearchTool::with_search_runtime(
                    search_runtime.clone(),
                ),
            );
            registry.register(crate::tool::repo_map::RepoMapTool::with_search_runtime(
                search_runtime.clone(),
            ));
            registry.register(
                crate::tool::batch_fetch::BatchFetchTool::with_search_runtime(
                    search_runtime.clone(),
                ),
            );
            registry.register(
                crate::tool::evidence_bundle::EvidenceBundleTool::with_search_runtime(
                    search_runtime.clone(),
                ),
            );
        } else {
            tracing::info!(
                evidence_enabled,
                evidence_backend = evidence_cfg.map_or("default", |c| c.backend.as_str()),
                "Evidence/search backend not eggsearch — expanded evidence wrappers omitted from registry"
            );
        }
        registry.register(crate::tool::image::ImageTool::default());
        registry.register(
            crate::tool::codesearch::CodeSearchTool::with_search_runtime(search_runtime.clone()),
        );
        registry.register(crate::tool::question::QuestionTool);
        registry.register(crate::tool::mcp_resource::McpResourceSearchTool::new(
            search_runtime.clone(),
        ));
        registry.register(crate::tool::mcp_resource::McpResourceReadTool::new(
            search_runtime.clone(),
        ));
        if let Some(store) = options.memory_store.clone() {
            let scope = options
                .memory_read_scope
                .clone()
                .unwrap_or_else(codegg_core::memory::MemoryReadScope::user_only);
            registry.register(crate::tool::memory::MemorySearchTool::new(
                store.clone(),
                scope.clone(),
            ));
            registry.register(crate::tool::memory::MemoryGetTool::new(store, scope));
        }
        if let Some(catalog) = options.extension_catalog.clone() {
            registry.register(crate::tool::extension::ExtensionSearchTool::new(
                catalog.clone(),
            ));
            registry.register(crate::tool::extension::ExtensionInstallRequestTool::new(
                catalog,
            ));
        }

        if todo_policy.mode != crate::model_profile::types::TodoMode::Disabled
            && (todo_policy.allow_model_todo_read || todo_policy.allow_model_todo_write)
        {
            let write_tool = match (options.pool.clone(), options.session_id.clone()) {
                (Some(pool), Some(session_id)) => {
                    crate::tool::todo::TodoWriteTool::with_persistence(
                        Arc::clone(&todo_state),
                        todo_policy.clone(),
                        pool,
                        session_id,
                    )
                }
                _ => crate::tool::todo::TodoWriteTool::new(
                    Arc::clone(&todo_state),
                    todo_policy.clone(),
                ),
            };
            let write_tool = match plan_corpus_binding.as_ref() {
                Some(binding) => write_tool.with_corpus_binding(binding.clone()),
                None => write_tool,
            };
            registry.register(write_tool);
            let read_tool =
                crate::tool::todo::TodoReadTool::new(Arc::clone(&todo_state), todo_policy.clone());
            let read_tool = match (options.pool.clone(), plan_corpus_binding.as_ref()) {
                (Some(pool), Some(binding)) => read_tool.with_corpus(pool, binding.clone()),
                (None, Some(binding)) => read_tool.with_binding(binding.clone()),
                _ => read_tool,
            };
            registry.register(read_tool);
        }

        // --- WorkPlan tools: bounded reads/updates whenever a session pool is present. ---
        if let (Some(pool), Some(session_id)) = (options.pool.clone(), options.session_id.clone()) {
            registry.register(crate::tool::work_plan::WorkPlanGetTool::new(
                pool.clone(),
                session_id.clone(),
            ));
            registry.register(crate::tool::work_plan::WorkPlanUpdateItemTool::new(
                pool, session_id,
            ));
        }

        registry.register(
            crate::tool::skill::SkillTool::with_snapshot(options.asset_snapshot, options.asset_pin)
                .with_workspace_root(workspace_root.clone()),
        );
        registry.register(crate::tool::skill_proposal::SkillProposalTool::default());
        registry.register_boxed(match workspace_root.as_ref() {
            Some(root) => Box::new(
                crate::tool::apply_patch::ApplyPatchTool::default().with_allowed_root(root.clone()),
            ) as Box<dyn Tool>,
            None => unrooted(Box::new(crate::tool::apply_patch::ApplyPatchTool::default())),
        });
        registry.register_boxed(match workspace_root.as_ref() {
            Some(root) => {
                Box::new(crate::tool::diff::DiffTool::default().with_allowed_root(root.clone()))
                    as Box<dyn Tool>
            }
            None => unrooted(Box::new(crate::tool::diff::DiffTool::default())),
        });
        registry.register_boxed(match workspace_root.as_ref() {
            Some(root) => Box::new(
                crate::tool::replace::ReplaceTool::default().with_allowed_root(root.clone()),
            ) as Box<dyn Tool>,
            None => unrooted(Box::new(crate::tool::replace::ReplaceTool::default())),
        });
        registry.register(crate::tool::review::ReviewTool::default());
        registry.register_boxed(match workspace_root.as_ref() {
            Some(root) if options.child_git_policy.is_some() => Box::new(
                crate::tool::terminal::TerminalTool::default()
                    .with_workdir(
                        options
                            .working_directory
                            .clone()
                            .unwrap_or_else(|| root.clone()),
                    )
                    .with_allowed_root(root.clone()),
            ) as Box<dyn Tool>,
            Some(root) => Box::new(
                crate::tool::terminal::TerminalTool::default().with_workdir(
                    options
                        .working_directory
                        .clone()
                        .unwrap_or_else(|| root.clone()),
                ),
            ) as Box<dyn Tool>,
            None => unrooted(Box::new(crate::tool::terminal::TerminalTool::default())),
        });
        let test_tool = if let Some(ref store) = options.run_store {
            crate::tool::test::TestTool::with_run_store(store.clone())
        } else {
            crate::tool::test::TestTool::default()
        };
        let test_tool = if let Some(submission) = options.submission.clone() {
            test_tool.with_submission(submission)
        } else {
            test_tool
        };
        let test_tool = if let Some(session_id) = options.session_id.clone() {
            test_tool.with_session_id(session_id)
        } else {
            test_tool
        };
        let test_tool = if let Some(ref svc) = options.job_notification_service {
            test_tool.with_job_notifications(svc.clone())
        } else {
            test_tool
        };
        // Test workdir defaults to the session workspace root, never the daemon process cwd.
        let test_tool = match workspace_root.as_ref() {
            Some(root) => test_tool.with_workspace_root(root.clone()),
            None => test_tool,
        };
        let test_tool = match options.working_directory.clone() {
            Some(directory) => test_tool.with_default_workdir(directory),
            None => test_tool,
        };
        registry.register(test_tool);
        // Bounded job control; same auth as JobGet/JobWait/JobCancel plus exact-owner session scope.
        {
            let mut job_tool = crate::tool::job::JobTool::new();
            if let Some(submission) = options.submission.clone() {
                job_tool = job_tool.with_submission(submission);
            }
            if let Some(ref svc) = options.job_notification_service {
                job_tool = job_tool.with_notifications(svc.clone());
            }
            registry.register(job_tool);
        }
        // Discoverable GitHub Actions watcher; the model never polls GitHub directly.
        {
            let mut watch_tool = crate::tool::ci_watch::CiWatchTool::new();
            if let Some(ref svc) = options.ci_watch_service {
                watch_tool = watch_tool.with_service(svc.clone());
            }
            registry.register(watch_tool);
        }
        // Python execution is scheduler-owned; without the submission service it fails closed as Disabled.
        let python_tool = crate::python_script::tool::PythonScriptTool::with_scheduler(
            options.run_store.clone(),
            options.submission.clone(),
        );
        // Same workspace authority as the test tool; script runs contained to the session workspace.
        let python_tool = match workspace_root.as_ref() {
            Some(root) => python_tool.with_workspace_root(root.clone()),
            None => python_tool,
        };
        let python_tool = match options.working_directory.clone() {
            Some(directory) => python_tool.with_default_workdir(directory),
            None => python_tool,
        };
        let python_tool = match options.session_id.clone() {
            Some(session_id) => python_tool.with_session_id(session_id),
            None => python_tool,
        };
        registry.register(python_tool);
        let tool_program_tool = if let Some(submission) = options.submission.clone() {
            let mut tool =
                crate::tool::tool_program::ToolProgramTool::new().with_submission(submission);
            if let Some(ref svc) = options.notification_service {
                tool = tool.with_notification_service(svc.clone());
            }
            tool
        } else {
            crate::tool::tool_program::ToolProgramTool::new()
        };
        registry.register(tool_program_tool);
        // No resolved root: refuse rather than default to the daemon process cwd.
        let git_tool: Box<dyn Tool> = match options.workspace_root.clone() {
            Some(root) => {
                let tool = crate::tool::git::GitTool::default().with_workdir(root);
                let tool = if let Some(policy) = options.child_git_policy {
                    tool.with_child_policy(policy)
                } else {
                    tool
                };
                let tool = if let Some(agent) = options.git_read_only {
                    tool.with_read_only_only(true, agent)
                } else {
                    tool
                };
                let tool = if let Some(ref store) = options.run_store {
                    tool.with_run_store(store.clone())
                } else {
                    tool
                };
                // `Add` publishes through the private index backend; without it `Add` refuses.
                let tool = if let Some(ref publication) = options.publication {
                    tool.with_publication(publication.clone())
                } else {
                    tool
                };
                Box::new(tool)
            }
            None => unrooted(Box::new(crate::tool::git::GitTool::default())),
        };
        registry.register_boxed(git_tool);

        // Hidden program-only git read adapter: operation-scoped reads over the canonical
        // git service, hidden from definitions and tool_search.
        registry.register_boxed(match workspace_root.as_ref() {
            Some(root) => Box::new(
                crate::tool::git_read::GitReadTool::default().with_workdir(
                    options
                        .working_directory
                        .clone()
                        .unwrap_or_else(|| root.clone()),
                ),
            ) as Box<dyn Tool>,
            None => unrooted(Box::new(crate::tool::git_read::GitReadTool::default())),
        });
        // Model-facing read facade over the hidden adapter; direct-only and deferred.
        registry.register_boxed(match workspace_root.as_ref() {
            Some(root) => Box::new(
                crate::tool::git_read::GitQueryTool::default().with_workdir(
                    options
                        .working_directory
                        .clone()
                        .unwrap_or_else(|| root.clone()),
                ),
            ) as Box<dyn Tool>,
            None => unrooted(Box::new(crate::tool::git_read::GitQueryTool::default())),
        });

        let scoped_m004_lsp = options.lsp_service.as_ref().filter(|service| {
            workspace_root.as_ref().is_some_and(|root| {
                crate::lsp::m004::service_is_scoped_for(service, sandbox_profile, root)
            })
        });
        let lsp_service_refusal =
            if sandbox_profile.requires_filesystem_containment() && scoped_m004_lsp.is_none() {
                // Never attach the daemon-wide FullHost client map to a constrained turn.
                Some("LSP process isolation is unavailable for constrained profiles")
            } else if options.lsp_service.is_none() {
                Some("LSP service is not attached to this turn")
            } else {
                None
            };
        if let Some(reason) = lsp_service_refusal {
            // Both adapters refuse together: the turn gets the shared verified service identity or neither tool.
            registry.register(crate::tool::disabled::DisabledTool::new(
                "lsp",
                "Query a language server for code intelligence.",
                reason,
            ));
            registry.register(crate::tool::disabled::DisabledTool::new(
                "lsp_read",
                "Read bounded facts from a language server.",
                reason,
            ));
        } else {
            let lsp_backend = options
                .tool_backends
                .backend_for(crate::tool::backend::BackendDomain::Lsp);
            let lsp_fallback = options
                .tool_backends
                .lsp
                .as_ref()
                .map(|c| c.fallback_to_native())
                .unwrap_or(true);
            // One shared service for `lsp` and hidden `lsp_read` so both observe identical state.
            let lsp_service_shared = if sandbox_profile.requires_filesystem_containment() {
                scoped_m004_lsp
                    .expect("constrained branch checked M004 LSP scope")
                    .clone()
            } else {
                options
                    .lsp_service
                    .expect("unconstrained branch checked attached LSP service")
            };
            let lsp_preview_registry = options.lsp_preview_registry.unwrap_or_else(|| {
                Arc::new(parking_lot::Mutex::new(
                    egglsp::preview_registry::PreviewArtifactRegistry::new(),
                ))
            });
            registry.lsp_service = Some(lsp_service_shared.clone());
            registry.lsp_preview_registry = Some(lsp_preview_registry.clone());
            match lsp_backend {
                ToolImplementationBackend::Native | ToolImplementationBackend::Builtin => {
                    let tool = crate::tool::lsp::LspTool::with_cache_config(
                        lsp_service_shared.clone(),
                        options.lsp_cache_config,
                    )
                    .with_preview_registry(lsp_preview_registry.clone());
                    registry.register(match workspace_root.as_ref() {
                        Some(root) => tool.with_allowed_root(root.clone()),
                        None => tool,
                    });
                }
                ToolImplementationBackend::Disabled => {
                    registry.register(crate::tool::disabled::DisabledTool::new(
                    "lsp",
                    crate::tool::lsp::LspTool::new(lsp_service_shared.clone()).description(),
                    "lsp backend is configured as 'disabled' ([tool_backends.lsp].backend = \"disabled\")",
                ));
                }
                ToolImplementationBackend::Mcp => {
                    if lsp_fallback {
                        // MCP configured without a live server: keep the native wrapper (`fallback-native`).
                        let tool = crate::tool::lsp::LspTool::with_cache_config(
                            lsp_service_shared.clone(),
                            options.lsp_cache_config,
                        )
                        .with_preview_registry(lsp_preview_registry.clone());
                        registry.register(match workspace_root.as_ref() {
                            Some(root) => tool.with_allowed_root(root.clone()),
                            None => tool,
                        });
                    } else {
                        // MCP configured, no fallback: hide the model-visible tool; diagnostic is `unavailable`.
                        registry.register(crate::tool::disabled::DisabledTool::new(
                        "lsp",
                        "Experimental: Query LSP server for code intelligence.",
                        "lsp MCP backend is configured but no MCP server is connected and fallback_to_native is false; set [tool_backends.lsp].backend = \"native\" or \"disabled\" or enable fallback_to_native",
                    ));
                    }
                }
            }
            // Hidden program-only LSP read adapter: always registered, fails closed as typed
            // errors without a live server, hidden from definitions and tool_search.
            {
                let tool = crate::tool::lsp_read::LspReadTool::new(lsp_service_shared);
                registry.register(match workspace_root.as_ref() {
                    Some(root) => tool.with_allowed_root(root.clone()),
                    None => tool,
                });
            }
        }

        let commit_tool = if let Some(root) = workspace_root.as_ref() {
            crate::tool::commit::CommitTool::new().with_workdir(root.clone())
        } else {
            crate::tool::commit::CommitTool::new()
        };
        let commit_tool = if let Some(ref store) = options.run_store {
            commit_tool.with_run_store(store.clone())
        } else {
            commit_tool
        };
        // The commit tool stages through the same private index publication backend.
        let commit_tool = if let Some(ref publication) = options.publication {
            commit_tool.with_publication(publication.clone())
        } else {
            commit_tool
        };
        // `Commit` takes the same fail-closed `None` arm as other workspace tools; registering
        // it directly kept the sentinel workdir and could take the writer permit before failing.
        let commit_tool: Box<dyn Tool> = match workspace_root.as_ref() {
            Some(_) => Box::new(commit_tool),
            None => unrooted(Box::new(commit_tool)),
        };
        registry.register_boxed(commit_tool);

        let sec_backend = options
            .tool_backends
            .backend_for(crate::tool::backend::BackendDomain::Security);
        let sec_fallback = options
            .tool_backends
            .security
            .as_ref()
            .map(|c| c.fallback_to_native())
            .unwrap_or(true);
        match sec_backend {
            ToolImplementationBackend::Native | ToolImplementationBackend::Builtin => {
                registry.register(crate::tool::security::SecurityTool);
            }
            ToolImplementationBackend::Disabled => {
                registry.register(crate::tool::disabled::DisabledTool::new(
                    "security",
                    crate::tool::security::SecurityTool.description(),
                    "security backend is configured as 'disabled' ([tool_backends.security].backend = \"disabled\")",
                ));
            }
            ToolImplementationBackend::Mcp => {
                if sec_fallback {
                    // MCP configured without a live server: keep the native wrapper (`fallback-native`).
                    registry.register(crate::tool::security::SecurityTool);
                } else {
                    // MCP configured, no fallback: hide the model-visible tool; diagnostic is `unavailable`.
                    registry.register(crate::tool::disabled::DisabledTool::new(
                        "security",
                        "Deterministic security scanning tool.",
                        "security MCP backend is configured but no MCP server is connected and fallback_to_native is false; set [tool_backends.security].backend = \"native\" or \"disabled\" or enable fallback_to_native",
                    ));
                }
            }
        }
        registry.register(crate::tool::plan::PlanEnterTool);
        registry.register(crate::tool::plan::PlanExitTool);

        let det_cfg = options.deterministic_config.clone().unwrap_or_default();
        if det_cfg.enabled && det_cfg.backend != "disabled" {
            let eggsact_config = crate::eggsact::adapter::EggsactConfig {
                profile: det_cfg.profile.clone(),
                audience: det_cfg.model_audience.clone(),
                max_output_chars: det_cfg.max_output_chars,
            };
            match crate::eggsact::adapter::EggsactRuntime::new(eggsact_config) {
                Ok(eggsact_runtime) => {
                    let runtime = std::sync::Arc::new(eggsact_runtime);
                    let (visible, deferred) =
                        crate::tool::deterministic::build_eggsact_tools(runtime);
                    for tool in visible {
                        registry.register(tool);
                    }
                    for tool in deferred {
                        registry.register(tool);
                    }
                }
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        profile = %det_cfg.profile,
                        "failed to initialize eggsact runtime; deterministic tools skipped"
                    );
                }
            }
        }

        registry.register(crate::tool::invalid::InvalidTool);

        let mut search_tool = crate::tool::tool_search::ToolSearchTool::with_session(
            Arc::new(registry.catalog().clone()),
            registry.tool_search_session.clone(),
        );
        if let Some(config) = options.tool_advisor.as_ref() {
            let mode = registry.advisor_mode;
            let timeout =
                std::time::Duration::from_millis(config.timeout_ms.unwrap_or(25).clamp(1, 1_000));
            tracing::info!(
                backend = %decision_backend.backend,
                backend_state = ?decision_backend.state,
                capabilities = ?decision_backend.capabilities,
                detail = %decision_backend.detail,
                mode = ?mode,
                "tool advisor decision backend configuration"
            );
            search_tool.set_decision_engine(Arc::clone(&decision_engine), mode, timeout);
            search_tool.set_advisor_policy(
                config.disclosure_threshold.unwrap_or(0.5),
                config.max_promotions.unwrap_or(2),
            );
        }
        registry.register(search_tool);

        // Stash resolved backend config for diagnostics and wrappers that consult it at call time.
        registry.tool_backends = options.tool_backends;
        registry.integrated_config = integrated_config::IntegratedToolRuntimeConfig {
            evidence: options.evidence_config,
            deterministic: options.deterministic_config,
            preflight: options.preflight_config,
        };
        registry.search_runtime = search_runtime;
        registry.sandbox_profile = sandbox_profile;
        // Carry the process admission policy so broker and tool pre-spawn checks see the same authority.
        registry.process_admission = options.process_admission.clone();

        if options.context_read_enabled {
            if let (Some(store), Some(session_id)) =
                (options.context_artifact_store, options.context_session_id)
            {
                registry.register(crate::context::ContextReadTool::new(store, session_id));
            }
        }

        registry
    }

    pub fn decision_engine(&self) -> Arc<dyn codegg_core::decision::DecisionEngine> {
        Arc::clone(&self.decision_engine)
    }

    pub fn decision_backend(&self) -> &crate::tool_advisor::DecisionBackendResolution {
        &self.decision_backend
    }

    pub fn advisor_mode(&self) -> crate::tool_advisor::AdvisorMode {
        self.advisor_mode
    }

    pub fn with_defaults() -> Self {
        Self::with_options(ToolRegistryOptions::default())
    }

    /// Build a registry from a loaded `Config`; resolved backend config flows to `tool_backends`.
    pub fn with_config(config: &crate::config::schema::Config) -> Self {
        let tool_backends = ToolBackendConfig::from_config(config);
        let integrated = integrated_config::resolve_integrated_config(config);
        Self::with_options(ToolRegistryOptions {
            git_read_only: None,
            tool_advisor: config.tool_advisor.clone(),
            decision_engine: config.decision_engine.clone(),
            tool_backends,
            browser: config.browser.clone(),
            lsp_cache_config: convert_lsp_cache_config(&config.lsp_semantic_cache),
            evidence_config: integrated.evidence,
            deterministic_config: integrated.deterministic,
            preflight_config: integrated.preflight,
            command_intent: config.command_intent.clone(),
            windows_shell: config.shell.as_ref().and_then(|shell| shell.windows_shell),
            search_runtime: Some(crate::search_backend::SearchRuntimeContext::from_config(
                &config.search.clone().unwrap_or_default(),
            )),
            ..ToolRegistryOptions::default()
        })
    }

    /// Build a registry from a loaded `Config` plus a bootstrapped search/MCP runtime context;
    /// production startup must use this so wrappers receive the live MCP handle.
    pub fn with_config_and_search_runtime(
        config: &crate::config::schema::Config,
        search_runtime: crate::search_backend::SearchRuntimeContext,
    ) -> Self {
        Self::with_config_and_search_runtime_for_workspace(config, search_runtime, None)
    }

    pub fn with_config_and_search_runtime_for_workspace(
        config: &crate::config::schema::Config,
        search_runtime: crate::search_backend::SearchRuntimeContext,
        workspace_root: Option<std::path::PathBuf>,
    ) -> Self {
        let tool_backends = ToolBackendConfig::from_config(config);
        let integrated = integrated_config::resolve_integrated_config(config);
        Self::with_options(ToolRegistryOptions {
            git_read_only: None,
            workspace_root,
            tool_advisor: config.tool_advisor.clone(),
            decision_engine: config.decision_engine.clone(),
            tool_backends,
            browser: config.browser.clone(),
            lsp_cache_config: convert_lsp_cache_config(&config.lsp_semantic_cache),
            evidence_config: integrated.evidence,
            deterministic_config: integrated.deterministic,
            preflight_config: integrated.preflight,
            command_intent: config.command_intent.clone(),
            windows_shell: config.shell.as_ref().and_then(|shell| shell.windows_shell),
            search_runtime: Some(search_runtime),
            ..ToolRegistryOptions::default()
        })
    }

    pub fn register(&mut self, tool: impl Tool + 'static) {
        self.register_boxed(Box::new(tool));
    }

    /// Register an already-boxed tool, for runtime choice between unrelated concrete
    /// types (e.g. `UnrootedTool` standing in for a workspace tool).
    pub fn register_boxed(&mut self, tool: Box<dyn Tool>) {
        let name = tool.name().to_string();
        self.catalog.register(&tool);
        self.tools.insert(name, tool);
    }

    /// Resolve relative path inputs against this turn's session directory; the tool validates the rest.
    pub(crate) fn apply_working_directory_defaults(
        &self,
        tool_name: &str,
        input: &mut serde_json::Value,
    ) {
        let Some(default_directory) = self.default_working_directory.as_ref() else {
            return;
        };
        let (path_fields, workdir_field) = match tool_name {
            "read" | "write" | "edit" | "replace" | "apply_patch" | "diff" | "list" | "grep"
            | "glob" => (&["path"][..], false),
            "lsp" | "lsp_read" => (&["path", "file_path"][..], false),
            "git" | "bash" | "test" | "python_script" => (&[][..], true),
            _ => return,
        };
        let Some(object) = input.as_object_mut() else {
            return;
        };
        for key in path_fields {
            if let Some(raw) = object.get(*key).and_then(serde_json::Value::as_str) {
                let path = std::path::Path::new(raw);
                if !path.is_absolute() {
                    object.insert(
                        (*key).to_owned(),
                        serde_json::Value::String(
                            default_directory.join(path).to_string_lossy().into_owned(),
                        ),
                    );
                }
            }
        }
        if matches!(tool_name, "list" | "grep" | "glob") && object.get("path").is_none() {
            object.insert(
                "path".to_owned(),
                serde_json::Value::String(default_directory.to_string_lossy().into_owned()),
            );
        }
        if workdir_field {
            match object.get("workdir").and_then(serde_json::Value::as_str) {
                Some(raw) if !std::path::Path::new(raw).is_absolute() => {
                    object.insert(
                        "workdir".to_owned(),
                        serde_json::Value::String(
                            default_directory.join(raw).to_string_lossy().into_owned(),
                        ),
                    );
                }
                None if tool_name == "git" => {
                    object.insert(
                        "workdir".to_owned(),
                        serde_json::Value::String(default_directory.to_string_lossy().into_owned()),
                    );
                }
                _ => {}
            }
        }
    }

    /// Return the one checklist state shared by registered todo tools and the agent loop.
    pub fn todo_state(&self) -> Arc<tokio::sync::Mutex<crate::task_state::TodoState>> {
        Arc::clone(&self.todo_state)
    }

    pub async fn commit_plan_corpus_on_turn(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<Option<crate::tool::plan_corpus_repository_binding::CorpusLifecycleStatus>, String>
    {
        let (Some(binding), Some(pool)) = (&self.plan_corpus_binding, &self.plan_corpus_pool)
        else {
            return Ok(None);
        };
        binding
            .commit_if_dirty(pool, session_id, turn_id)
            .await
            .map_err(|error| error.to_string())
    }

    pub fn get(&self, name: &str) -> Option<&dyn Tool> {
        self.tools.get(name).map(|t| t.as_ref())
    }

    pub fn catalog(&self) -> &catalog::ToolCatalog {
        &self.catalog
    }

    pub fn tool_search_session(&self) -> tool_search::ToolSearchSession {
        self.tool_search_session.clone()
    }

    pub fn catalog_mut(&mut self) -> &mut catalog::ToolCatalog {
        &mut self.catalog
    }

    pub fn set_search_mode(&mut self, mode: catalog::SearchMode) {
        self.catalog.set_search_mode(mode);
    }

    pub fn register_deferred_names(&mut self, names: &[String]) {
        self.catalog.register_deferred_names(names);
    }

    pub fn list(&self) -> Vec<&dyn Tool> {
        self.tools.values().map(|t| t.as_ref()).collect()
    }

    pub fn tool_names(&self) -> impl Iterator<Item = &str> {
        self.tools.keys().map(|s| s.as_str())
    }

    pub fn filter_out(&mut self, denied_tools: &[String]) {
        for tool_name in denied_tools {
            if tool_name.contains('*') || tool_name.contains('?') {
                if let Ok(glob) = globset::Glob::new(tool_name) {
                    let matcher = glob.compile_matcher();
                    let to_remove: Vec<String> = self
                        .tools
                        .keys()
                        .filter(|name| matcher.is_match(name))
                        .cloned()
                        .collect();
                    for name in to_remove {
                        tracing::info!(tool_name = %name, "Tool filtered out (denied by pattern)");
                        self.tools.remove(&name);
                    }
                }
            } else if self.tools.remove(tool_name).is_some() {
                tracing::info!(tool_name = %tool_name, "Tool filtered out (denied)");
            }
        }
    }

    /// Keep only a closed allowlist set so newly registered tools stay unavailable until deliberately added.
    pub fn retain_only(&mut self, allowed_tools: &[&str]) {
        self.tools
            .retain(|_, tool| allowed_tools.iter().any(|allowed| *allowed == tool.name()));
    }

    pub fn definitions(&self) -> Vec<crate::provider::ToolDefinition> {
        let interner = crate::util::interner::tool_interner();
        self.tools
            .values()
            .filter(|t| t.expose_in_definitions())
            .map(|t| crate::provider::ToolDefinition {
                name: interner.intern(t.name()).to_string(),
                description: interner.intern(t.description()).to_string(),
                parameters: t.parameters(),
                defer_loading: if t.defer_loading() { Some(true) } else { None },
            })
            .collect()
    }

    /// Build a session registry using the loaded `Config`'s resolved `[tool_backends]` config;
    /// production session paths must use this so registration agrees with configuration.
    pub fn with_session_config_defaults(
        config: &crate::config::schema::Config,
        todo_state: std::sync::Arc<tokio::sync::Mutex<crate::task_state::TodoState>>,
        policy: crate::model_profile::types::TaskStatePolicy,
        pool: Option<sqlx::SqlitePool>,
        session_id: Option<String>,
    ) -> Self {
        let integrated = integrated_config::resolve_integrated_config(config);
        Self::with_options(ToolRegistryOptions {
            git_read_only: None,
            tool_advisor: config.tool_advisor.clone(),
            decision_engine: config.decision_engine.clone(),
            todo_state: Some(todo_state),
            todo_policy: Some(policy),
            pool,
            session_id,
            project_identity: None,
            lsp_service: None,
            document_service: None,
            lsp_preview_registry: None,
            tool_backends: ToolBackendConfig::from_config(config),
            browser: config.browser.clone(),
            context_artifact_store: None,
            context_session_id: None,
            context_read_enabled: false,
            lsp_cache_config: convert_lsp_cache_config(&config.lsp_semantic_cache),
            evidence_config: integrated.evidence,
            deterministic_config: integrated.deterministic,
            preflight_config: integrated.preflight,
            run_store: None,
            publication: None,
            submission: None,
            command_intent: config.command_intent.clone(),
            windows_shell: config.shell.as_ref().and_then(|shell| shell.windows_shell),
            workspace_root: None,
            working_directory: None,
            child_git_policy: None,
            asset_snapshot: None,
            asset_pin: None,
            notification_service: None,
            job_notification_service: None,
            ci_watch_service: None,
            search_runtime: Some(crate::search_backend::SearchRuntimeContext::from_config(
                &config.search.clone().unwrap_or_default(),
            )),
            research_provider: None,
            research_model: None,
            sandbox_profile: None,
            memory_store: None,
            memory_read_scope: None,
            extension_catalog: None,
            process_admission: None,
        })
    }

    /// Session registry with all-native backend defaults; **drops `[tool_backends]` config**.
    /// Tests/non-config-aware callers only; production must use `with_session_config_defaults`.
    pub fn with_session_defaults(
        todo_state: std::sync::Arc<tokio::sync::Mutex<crate::task_state::TodoState>>,
        policy: crate::model_profile::types::TaskStatePolicy,
        pool: Option<sqlx::SqlitePool>,
        session_id: Option<String>,
    ) -> Self {
        Self::with_options(ToolRegistryOptions {
            git_read_only: None,
            tool_advisor: None,
            decision_engine: None,
            todo_state: Some(todo_state),
            todo_policy: Some(policy),
            pool,
            session_id,
            project_identity: None,
            lsp_service: None,
            document_service: None,
            lsp_preview_registry: None,
            tool_backends: ToolBackendConfig::default(),
            browser: None,
            context_artifact_store: None,
            context_session_id: None,
            context_read_enabled: false,
            lsp_cache_config: None,
            evidence_config: None,
            deterministic_config: None,
            preflight_config: None,
            run_store: None,
            publication: None,
            submission: None,
            command_intent: None,
            windows_shell: None,
            workspace_root: None,
            working_directory: None,
            child_git_policy: None,
            asset_snapshot: None,
            asset_pin: None,
            notification_service: None,
            job_notification_service: None,
            ci_watch_service: None,
            search_runtime: None,
            research_provider: None,
            research_model: None,
            sandbox_profile: None,
            memory_store: None,
            memory_read_scope: None,
            extension_catalog: None,
            process_admission: None,
        })
    }

    pub fn set_search_tool_available_tools(&mut self, available: Vec<String>) {
        if let Some(tool) = self.tools.get_mut("tool_search") {
            tool.set_available_tools(available);
        }
    }

    /// Resolved backend configuration captured at construction for diagnostics and wrappers.
    pub fn tool_backends(&self) -> &ToolBackendConfig {
        &self.tool_backends
    }

    /// Identity of the daemon-resolved LSP service used by this registry (diagnostic evidence, not authority).
    pub fn lsp_service_identity(&self) -> Option<usize> {
        self.lsp_service
            .as_ref()
            .map(|service| Arc::as_ptr(service) as usize)
    }

    /// Clone the turn-local preview handle for a sibling host-owned adapter.
    pub fn lsp_preview_registry(&self) -> Option<LspPreviewRegistryHandle> {
        self.lsp_preview_registry.clone()
    }

    /// Resolved integrated tool backend config (evidence, deterministic, preflight) for diagnostics.
    pub fn integrated_config(&self) -> &integrated_config::IntegratedToolRuntimeConfig {
        &self.integrated_config
    }

    /// Explicit runtime-owned search/MCP context captured at construction.
    pub fn search_runtime(&self) -> &crate::search_backend::SearchRuntimeContext {
        &self.search_runtime
    }

    /// Resolved sandbox profile captured at construction (`WorkspaceWrite` when builder passed `None`).
    pub fn sandbox_profile(&self) -> codegg_core::approval::SandboxProfile {
        self.sandbox_profile
    }

    /// The process admission policy for this registry's scope. `None` means an
    /// ordinary profile, not the restricted shared profile.
    pub fn process_admission(
        &self,
    ) -> Option<&crate::tool::process_admission::SharedProcessAdmission> {
        self.process_admission.as_ref()
    }

    pub fn contains(&self, name: &str) -> bool {
        self.tools.contains_key(name)
    }

    /// Registered tool's static causal contract for the causal-frontier experiment;
    /// `None` means unclassifiable and never affects broker, permission, retry, cache, or disclosure.
    pub fn causal_contract_of(
        &self,
        name: &str,
    ) -> Option<crate::tool_advisor::causal_frontier::ToolCausalContract> {
        let tool = self.get(name)?;
        tool.causal_contract()
            .or_else(|| crate::tool_advisor::causal_frontier::native_causal_contract(name))
    }

    /// Run a tool by name, preferring `execute_structured` so provenance/trust metadata is recorded.
    pub async fn execute_capture(
        &self,
        name: &str,
        input: serde_json::Value,
        ctx: Option<ToolExecutionContext>,
    ) -> Result<StructuredToolResult, crate::error::ToolError> {
        let tool = self
            .get(name)
            .ok_or_else(|| crate::error::ToolError::NotFound(name.to_string()))?;
        let start = std::time::Instant::now();
        let result = tool.execute_structured(input, ctx).await;
        let elapsed_ms = start.elapsed().as_millis() as u64;
        match result {
            Ok(mut structured) => {
                if let Some(p) = structured.provenance.as_mut() {
                    if p.elapsed_ms.is_none() {
                        p.elapsed_ms = Some(elapsed_ms);
                    }
                } else {
                    structured.provenance = Some(ToolProvenance::legacy(name));
                }
                tracing::debug!(
                    tool = %name,
                    backend = structured.provenance.as_ref().map(|p| p.backend.as_str()).unwrap_or(""),
                    implementation = structured.provenance.as_ref().map(|p| p.implementation.as_str()).unwrap_or(""),
                    elapsed_ms,
                    "tool executed via structured path"
                );
                Ok(structured)
            }
            Err(e) => Err(e),
        }
    }

    /// Build a runtime status report for the configurable backends from actually registered
    /// tools plus resolved config; `mcp_server_names` supplies live MCP server names.
    pub fn backend_report(
        &self,
        mcp_server_names: Option<&[String]>,
    ) -> Vec<RegistryBackendStatus> {
        use crate::tool::backend::{BackendDomain, ToolImplementationBackend};
        use RegistryBackendStatusKind as Kind;

        // Classify a registered tool as "native", "disabled" (stub), or absent.
        let classify_registered = |name: &str| -> RegisteredKind {
            match self.tools.get(name) {
                None => RegisteredKind::Absent,
                Some(t) => {
                    if t.expose_in_definitions() {
                        RegisteredKind::Native
                    } else {
                        RegisteredKind::DisabledStub
                    }
                }
            }
        };

        let mut out = Vec::with_capacity(3);
        for (domain, tool_name) in [
            (BackendDomain::Lsp, "lsp"),
            (BackendDomain::Security, "security"),
            (BackendDomain::Context, "context"),
        ] {
            let cfg = self.tool_backends.cfg_for(domain);
            let configured = cfg.and_then(|c| c.backend);
            let registered = classify_registered(tool_name);

            let (status, backend_label) = match configured {
                Some(ToolImplementationBackend::Disabled) => {
                    (Kind::Disabled, "disabled".to_string())
                }
                Some(ToolImplementationBackend::Mcp) => {
                    let server = cfg.and_then(|c| c.server_name.as_deref());
                    let connected = match (server, mcp_server_names) {
                        (Some(s), Some(names)) => names.iter().any(|n| n == s),
                        _ => false,
                    };
                    let fallback = cfg.map(|c| c.fallback_to_native()).unwrap_or(true);
                    match (fallback, connected, registered) {
                        // MCP configured, no fallback, no live server: tool hidden from model.
                        (false, false, _) => (Kind::ConfiguredButUnavailable, "mcp".to_string()),
                        // MCP configured, no fallback, live server: hidden disabled stub keeps diagnostics honest.
                        (false, true, _) => (Kind::ConfiguredButUnavailable, "mcp".to_string()),
                        // MCP configured, fallback enabled, live server: native wrapper is the live path.
                        (true, true, _) => (Kind::FallbackToNative, "mcp".to_string()),
                        // MCP configured, fallback enabled, no live server: native wrapper active.
                        (true, false, _) => (Kind::FallbackToNative, "mcp".to_string()),
                    }
                }
                Some(ToolImplementationBackend::Builtin) => match registered {
                    RegisteredKind::Native => (Kind::Active, "builtin".to_string()),
                    _ => (Kind::ConfiguredButUnavailable, "builtin".to_string()),
                },
                Some(ToolImplementationBackend::Native) | None => match registered {
                    RegisteredKind::Native => (Kind::Active, "native".to_string()),
                    _ => (Kind::ConfiguredButUnavailable, "native".to_string()),
                },
            };

            out.push(RegistryBackendStatus {
                domain: match domain {
                    BackendDomain::Lsp => "lsp",
                    BackendDomain::Security => "security",
                    BackendDomain::Context => "context",
                },
                tool: tool_name,
                backend: backend_label,
                status,
            });
        }
        out
    }
}

/// Runtime status of a single configurable tool backend, derived from config and registered tools.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryBackendStatus {
    pub domain: &'static str,
    pub tool: &'static str,
    pub backend: String,
    pub status: RegistryBackendStatusKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegistryBackendStatusKind {
    Active,
    Disabled,
    ConfiguredButUnavailable,
    /// Backend unavailable but `fallback_to_native` keeps the native wrapper live.
    FallbackToNative,
}

/// Internal classification for `backend_report`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RegisteredKind {
    Native,
    DisabledStub,
    Absent,
}

impl std::fmt::Display for RegistryBackendStatusKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RegistryBackendStatusKind::Active => write!(f, "active"),
            RegistryBackendStatusKind::Disabled => write!(f, "disabled"),
            RegistryBackendStatusKind::ConfiguredButUnavailable => {
                write!(f, "unavailable")
            }
            RegistryBackendStatusKind::FallbackToNative => write!(f, "fallback-native"),
        }
    }
}

/// Convert config-layer semantic cache config into the egglsp cache config.
pub fn convert_lsp_cache_config(
    cfg: &Option<crate::config::schema::LspSemanticCacheConfig>,
) -> Option<egglsp::cache::LspCacheConfig> {
    let cfg = cfg.as_ref()?;
    let mode = match cfg.mode.as_deref() {
        Some("memory") => egglsp::cache::LspCacheMode::Memory,
        _ => egglsp::cache::LspCacheMode::Disabled,
    };
    Some(egglsp::cache::LspCacheConfig {
        mode,
        max_entries: cfg.max_entries.unwrap_or(64),
        max_bytes: cfg.max_bytes.unwrap_or(4 * 1024 * 1024),
        ttl_seconds: cfg.ttl_seconds.unwrap_or(300),
    })
}

#[cfg(test)]
mod lsp_profile_isolation_tests {
    use super::*;

    #[test]
    fn broker_path_defaults_use_captured_directory_without_replacing_root() {
        let root = tempfile::tempdir().unwrap();
        let nested = root.path().join("crates");
        std::fs::create_dir(&nested).unwrap();
        let registry = ToolRegistry::with_options(ToolRegistryOptions {
            workspace_root: Some(root.path().to_path_buf()),
            working_directory: Some(nested.clone()),
            ..Default::default()
        });
        let mut read = serde_json::json!({"path":"codegg-core/src/lib.rs"});
        registry.apply_working_directory_defaults("read", &mut read);
        assert_eq!(
            read["path"],
            nested
                .join("codegg-core/src/lib.rs")
                .to_string_lossy()
                .as_ref()
        );
        let mut git = serde_json::json!({"operation":"status"});
        registry.apply_working_directory_defaults("git", &mut git);
        assert_eq!(git["workdir"], nested.to_string_lossy().as_ref());
        let mut bash = serde_json::json!({"command":"pwd", "workdir":"src"});
        registry.apply_working_directory_defaults("bash", &mut bash);
        assert_eq!(
            bash["workdir"],
            nested.join("src").to_string_lossy().as_ref()
        );
        let mut test = serde_json::json!({"scope":"workspace", "workdir":"tests"});
        registry.apply_working_directory_defaults("test", &mut test);
        assert_eq!(
            test["workdir"],
            nested.join("tests").to_string_lossy().as_ref()
        );
        let mut python = serde_json::json!({"script":"print(1)", "workdir":"scripts"});
        registry.apply_working_directory_defaults("python_script", &mut python);
        assert_eq!(
            python["workdir"],
            nested.join("scripts").to_string_lossy().as_ref()
        );
        let mut absolute =
            serde_json::json!({"path":root.path().join("Cargo.toml").to_string_lossy()});
        registry.apply_working_directory_defaults("read", &mut absolute);
        assert_eq!(
            absolute["path"],
            root.path().join("Cargo.toml").to_string_lossy().as_ref()
        );
        let mut patch = serde_json::json!({"path":"src/main.rs", "patch":""});
        registry.apply_working_directory_defaults("apply_patch", &mut patch);
        assert_eq!(
            patch["path"],
            nested.join("src/main.rs").to_string_lossy().as_ref()
        );
        let mut list = serde_json::json!({"max_depth":1});
        registry.apply_working_directory_defaults("list", &mut list);
        assert_eq!(list["path"], nested.to_string_lossy().as_ref());
        let mut lsp = serde_json::json!({"operation":"definition", "file_path":"src/main.rs"});
        registry.apply_working_directory_defaults("lsp", &mut lsp);
        assert_eq!(
            lsp["file_path"],
            nested.join("src/main.rs").to_string_lossy().as_ref()
        );
    }

    #[test]
    fn constrained_profile_does_not_bind_shared_lsp_service() {
        let service = crate::lsp::service::LspService::new_arc(crate::lsp::config_lsp_to_egglsp(
            crate::config::schema::LspConfig::default(),
        ));
        let registry = ToolRegistry::with_options(ToolRegistryOptions {
            sandbox_profile: Some(codegg_core::approval::SandboxProfile::WorkspaceWrite),
            lsp_service: Some(service),
            ..ToolRegistryOptions::default()
        });

        assert!(registry.contains("lsp"));
        assert!(registry.contains("lsp_read"));
        assert!(registry.lsp_service_identity().is_none());
        assert!(registry.lsp_preview_registry().is_none());
        let lsp = registry.get("lsp").expect("constrained LSP stub");
        assert!(lsp.description().contains("language server"));
        assert_eq!(
            registry
                .backend_report(None)
                .into_iter()
                .find(|row| row.domain == "lsp")
                .expect("LSP report row")
                .status,
            RegistryBackendStatusKind::ConfiguredButUnavailable
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn full_host_profile_refuses_unattached_lsp_service() {
        let registry = ToolRegistry::with_options(ToolRegistryOptions {
            sandbox_profile: Some(codegg_core::approval::SandboxProfile::FullHost),
            ..ToolRegistryOptions::default()
        });
        let reason = "LSP service is not attached to this turn";

        assert!(registry.contains("lsp"));
        assert!(registry.contains("lsp_read"));
        assert!(registry.lsp_service_identity().is_none());
        assert!(registry.lsp_preview_registry().is_none());
        for name in ["lsp", "lsp_read"] {
            let tool = registry.get(name).expect("unattached LSP refusal");
            assert!(!tool.expose_in_definitions(), "{name} refusal stays hidden");
            let error = tool
                .execute(serde_json::json!({}))
                .await
                .expect_err("unattached LSP tool must refuse");
            assert!(
                format!("{error:?}").contains(reason),
                "{name} refusal should name the missing service, got {error:?}"
            );
        }
    }

    #[test]
    fn full_host_profile_preserves_shared_lsp_service() {
        let service = crate::lsp::service::LspService::new_arc(crate::lsp::config_lsp_to_egglsp(
            crate::config::schema::LspConfig::default(),
        ));
        let expected_identity = Arc::as_ptr(&service) as usize;
        let registry = ToolRegistry::with_options(ToolRegistryOptions {
            sandbox_profile: Some(codegg_core::approval::SandboxProfile::FullHost),
            lsp_service: Some(service),
            ..ToolRegistryOptions::default()
        });

        assert!(registry.contains("lsp"));
        assert!(registry.contains("lsp_read"));
        assert_eq!(registry.lsp_service_identity(), Some(expected_identity));
        assert!(registry.lsp_preview_registry().is_some());
    }

    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "current_thread")]
    async fn constrained_profile_binds_only_its_daemon_owned_m004_lsp_scope() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path().canonicalize().unwrap();
        let scope = crate::lsp::m004::M004LspServiceScope::new(
            codegg_core::approval::SandboxProfile::WorkspaceWrite,
            root.clone(),
            egglsp::config::LspConfig::default(),
        )
        .unwrap();
        let service = scope.service();
        let expected_identity = Arc::as_ptr(&service) as usize;
        let registry = ToolRegistry::with_options(ToolRegistryOptions {
            sandbox_profile: Some(codegg_core::approval::SandboxProfile::WorkspaceWrite),
            workspace_root: Some(root),
            lsp_service: Some(service),
            ..ToolRegistryOptions::default()
        });

        assert!(registry.contains("lsp"));
        assert!(registry.contains("lsp_read"));
        assert_eq!(registry.lsp_service_identity(), Some(expected_identity));
        assert!(registry.lsp_preview_registry().is_some());
        scope.shutdown().await;
    }
}

#[cfg(test)]
mod headless_workspace_binding_tests {
    use super::*;

    #[tokio::test]
    async fn configured_headless_registry_binds_workspace_tools_to_the_invocation_root() {
        let workspace = tempfile::tempdir().expect("workspace");
        let outside = tempfile::tempdir().expect("outside workspace");
        std::fs::write(workspace.path().join("inside.txt"), "inside")
            .expect("write in-workspace fixture");
        let outside_path = outside.path().join("outside.txt");
        std::fs::write(&outside_path, "outside").expect("write outside fixture");
        let config = crate::config::schema::Config::default();
        let registry = ToolRegistry::with_config_and_search_runtime_for_workspace(
            &config,
            crate::search_backend::SearchRuntimeContext::default(),
            Some(workspace.path().to_path_buf()),
        );
        let read = registry.get("read").expect("read tool is registered");

        let inside = read
            .execute(serde_json::json!({"path": "inside.txt"}))
            .await
            .expect("relative in-workspace read is available");
        assert!(inside.contains("inside"));

        let outside_result = read
            .execute(serde_json::json!({"path": outside_path.to_string_lossy()}))
            .await;
        assert!(
            matches!(outside_result, Err(crate::error::ToolError::Permission(_))),
            "headless workspace tools must refuse sibling paths: {outside_result:?}"
        );
    }

    #[tokio::test]
    async fn rootless_configured_registry_keeps_workspace_tools_fail_closed() {
        let workspace = tempfile::tempdir().expect("workspace");
        std::fs::write(workspace.path().join("inside.txt"), "inside").expect("write fixture");
        let config = crate::config::schema::Config::default();
        let registry = ToolRegistry::with_config_and_search_runtime(
            &config,
            crate::search_backend::SearchRuntimeContext::default(),
        );
        let result = registry
            .get("read")
            .expect("read tool is registered")
            .execute(serde_json::json!({"path": workspace.path().join("inside.txt")}))
            .await;
        assert!(
            matches!(
                result,
                Err(crate::error::ToolError::MissingWorkspaceRoot { .. })
            ),
            "a rootless registry must not adopt a path supplied by the model: {result:?}"
        );
    }
}

#[cfg(test)]
mod python_submission_wiring_tests {
    use super::*;
    use crate::error::ToolError;
    use codegg_core::workspace::{InMemoryWorkspaceStore, WorkspaceRegistry};
    use codegg_core::workspace_services::{
        ProductionWorkspaceServicesFactory, WorkspaceServicePolicy, WorkspaceServiceRegistry,
    };

    /// Build a real `JobSubmissionService` matching production wiring in `src/core/daemon_turns.rs`.
    async fn submission_service_for_test() -> Arc<crate::scheduler::JobSubmissionService> {
        use codegg_core::jobs::{DaemonGeneration, InMemoryJobStore, JobStore};

        let root = tempfile::tempdir().expect("temp workspace");
        let workspace_registry = WorkspaceRegistry::load(Arc::new(InMemoryWorkspaceStore::new()))
            .await
            .expect("workspace registry");
        workspace_registry
            .get_or_register(root.path())
            .await
            .expect("register workspace");
        let services = WorkspaceServiceRegistry::new(
            workspace_registry,
            Arc::new(ProductionWorkspaceServicesFactory),
            WorkspaceServicePolicy::default(),
        );
        let store: Arc<dyn JobStore> = Arc::new(InMemoryJobStore::new());
        let scheduler = crate::scheduler::JobScheduler::new(
            store.clone(),
            services.clone(),
            crate::scheduler::ResolvedSchedulerConfig::default(),
            DaemonGeneration::new_unchecked("gen-test"),
        );
        crate::scheduler::JobSubmissionService::new(
            store,
            scheduler,
            services,
            DaemonGeneration::new_unchecked("gen-test"),
        )
    }

    /// Harness starts no worker; a queued Python job is the wiring proof, not the wait.
    #[tokio::test]
    async fn python_tool_is_constructed_with_submission_service() {
        use codegg_core::jobs::{JobKind, JobState, JobStoreQuery};

        // Both halves share a workspace root so the submission service stays the only variable.
        let root = tempfile::tempdir().expect("workspace fixture");
        let workspace_root = Some(root.path().to_path_buf());

        let unwired = ToolRegistry::with_options(ToolRegistryOptions {
            git_read_only: None,
            workspace_root: workspace_root.clone(),
            ..ToolRegistryOptions::default()
        });
        let unwired_result = unwired
            .get("python_script")
            .expect("registered")
            .execute(serde_json::json!({
                "code": "print('hello-python')",
                "mode": "analyze"
            }))
            .await;
        assert!(
            matches!(
                &unwired_result,
                Err(ToolError::Disabled(msg)) if msg.contains("scheduler admission")
            ),
            "negative control: an unscheduled registry must still fail closed, got {unwired_result:?}"
        );

        let submission = submission_service_for_test().await;
        let store = Arc::clone(submission.scheduler().store());
        let registry = ToolRegistry::with_options(ToolRegistryOptions {
            git_read_only: None,
            workspace_root,
            submission: Some(submission),
            ..ToolRegistryOptions::default()
        });
        let mut probe = tokio::spawn(async move {
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
            loop {
                let jobs = store
                    .list_jobs(JobStoreQuery {
                        kinds: vec![JobKind::Python],
                        limit: Some(4),
                        ..JobStoreQuery::default()
                    })
                    .await
                    .expect("list jobs");
                if !jobs.is_empty() {
                    return jobs;
                }
                if tokio::time::Instant::now() >= deadline {
                    panic!("wired python_script admitted no Python job within 2s");
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        });
        let execute = registry
            .get("python_script")
            .expect("python_script must be registered")
            .execute(serde_json::json!({
                "code": "print('hello-python')",
                "mode": "analyze"
            }));
        tokio::select! {
            result = execute => {
                probe.abort();
                if let Err(ToolError::Disabled(msg)) = result {
                    panic!(
                        "python_script must not fail closed on scheduler admission when a \
                         submission service is configured: {msg}"
                    );
                }
                panic!(
                    "execute finished without an observable Python job, so admission was not proven: {result:?}"
                );
            }
            joined = &mut probe => {
                let jobs = joined.expect("admission probe");
                assert_eq!(
                    jobs.len(),
                    1,
                    "wired python_script must admit exactly one Python job, got {jobs:?}"
                );
                assert_eq!(jobs[0].kind, JobKind::Python);
                assert_eq!(
                    jobs[0].state,
                    JobState::Queued,
                    "admission must queue the job, not finish it in this workerless harness"
                );
            }
        }
    }

    /// The permission layer must classify `python_script` as `ShellExec`, the same tier as `bash`.
    #[test]
    fn python_script_is_classified_as_shell_exec() {
        assert_eq!(
            crate::permission::tool_category_for_name("python_script"),
            ToolCategory::ShellExec
        );
    }

    /// The tool's reported category must agree with the permission layer's name-based map.
    #[test]
    fn python_script_category_agrees_with_permission_map() {
        let declared = crate::python_script::tool::PythonScriptTool::new().category();
        assert_eq!(
            declared,
            crate::permission::tool_category_for_name("python_script"),
            "tool category and permission map disagree for python_script"
        );
    }
}

#[cfg(test)]
mod bash_workdir_wiring_tests {
    use super::*;
    use codegg_core::approval::SandboxProfile;

    /// `BashTool::workspace_root` is populated independently of `child_git_policy`; an omitted
    /// `workdir` resolves from it rather than failing the `allowed_paths` check.
    #[tokio::test]
    async fn bash_without_workdir_runs_in_the_configured_workspace_root() {
        let root = tempfile::tempdir().expect("workspace tempdir");
        let registry = ToolRegistry::with_options(ToolRegistryOptions {
            git_read_only: None,
            workspace_root: Some(root.path().to_path_buf()),
            sandbox_profile: Some(SandboxProfile::FullHost),
            ..ToolRegistryOptions::default()
        });

        let result = registry
            .get("bash")
            .expect("bash must be registered")
            .execute(serde_json::json!({ "command": "pwd" }))
            .await;

        let output = match result {
            Ok(output) => output,
            Err(error) => panic!(
                "bash must default its workdir to the workspace root rather than \
                 reject the call: {error:?}"
            ),
        };
        let canonical_root =
            std::fs::canonicalize(root.path()).expect("canonicalize workspace root");
        assert!(
            output.contains(canonical_root.to_string_lossy().as_ref()),
            "bash must execute in the workspace root {}, got: {output}",
            canonical_root.display()
        );
    }

    /// A session rooted at one repo resolves relative paths against it, never the daemon cwd.
    #[tokio::test]
    async fn a_relative_read_resolves_under_the_workspace_root() {
        let root = tempfile::tempdir().expect("workspace tempdir");
        std::fs::create_dir_all(root.path().join("src/http")).expect("fixture layout");
        std::fs::write(
            root.path().join("src/http/ratelimit.rs"),
            b"fn limited() {}",
        )
        .expect("fixture file");

        let registry = ToolRegistry::with_options(ToolRegistryOptions {
            git_read_only: None,
            workspace_root: Some(root.path().to_path_buf()),
            ..ToolRegistryOptions::default()
        });

        let output = registry
            .get("read")
            .expect("read must be registered")
            .execute(serde_json::json!({ "path": "src/http/ratelimit.rs" }))
            .await
            .expect("a relative read must resolve inside the workspace root");

        assert!(
            output.contains("fn limited()"),
            "the read must return the workspace file's contents; got: {output}"
        );
    }

    /// `glob`/`list`/`grep` resolve relative paths against `allowed_root`, not the process cwd.
    #[tokio::test]
    async fn relative_search_paths_resolve_under_the_workspace_root() {
        let root = tempfile::tempdir().expect("workspace tempdir");
        std::fs::create_dir_all(root.path().join("src")).expect("fixture layout");
        std::fs::write(root.path().join("src/needle.rs"), b"fn needle() {}").expect("fixture file");

        let registry = ToolRegistry::with_options(ToolRegistryOptions {
            git_read_only: None,
            workspace_root: Some(root.path().to_path_buf()),
            ..ToolRegistryOptions::default()
        });

        let glob = registry
            .get("glob")
            .expect("glob must be registered")
            .execute(serde_json::json!({ "pattern": "**/*.rs" }))
            .await
            .expect("a relative glob must search the workspace root");
        assert!(
            glob.contains("needle.rs"),
            "glob must search the workspace, not the daemon cwd; got: {glob}"
        );

        let listing = registry
            .get("list")
            .expect("list must be registered")
            .execute(serde_json::json!({ "path": "src" }))
            .await
            .expect("a relative list must resolve inside the workspace root");
        assert!(
            listing.contains("needle.rs"),
            "list must resolve under the workspace root; got: {listing}"
        );
    }

    /// `glob` walks the validated request path (`.` when omitted), not the process cwd,
    /// so canonical matches under the workspace are kept.
    #[tokio::test]
    async fn a_glob_with_no_path_searches_the_workspace_root() {
        let root = tempfile::tempdir().expect("workspace tempdir");
        std::fs::create_dir_all(root.path().join("src")).expect("fixture layout");
        std::fs::write(root.path().join("src/needle.rs"), b"fn needle() {}").expect("fixture file");

        let registry = ToolRegistry::with_options(ToolRegistryOptions {
            git_read_only: None,
            workspace_root: Some(root.path().to_path_buf()),
            ..ToolRegistryOptions::default()
        });

        let output = registry
            .get("glob")
            .expect("glob must be registered")
            .execute(serde_json::json!({ "pattern": "**/*.rs" }))
            .await
            .expect("an omitted path must mean the workspace root");

        assert!(
            output.contains("needle.rs"),
            "glob must walk the workspace root; got: {output}"
        );
    }

    /// `list` validates a relative path instead of discarding it in favor of cwd.
    #[tokio::test]
    async fn a_list_with_no_path_lists_the_workspace_root() {
        let root = tempfile::tempdir().expect("workspace tempdir");
        std::fs::create_dir_all(root.path().join("src")).expect("fixture layout");
        std::fs::write(root.path().join("src/needle.rs"), b"fn needle() {}").expect("fixture file");

        let registry = ToolRegistry::with_options(ToolRegistryOptions {
            git_read_only: None,
            workspace_root: Some(root.path().to_path_buf()),
            ..ToolRegistryOptions::default()
        });

        let output = registry
            .get("list")
            .expect("list must be registered")
            .execute(serde_json::json!({}))
            .await
            .expect("an omitted path must mean the workspace root");

        assert!(
            output.contains("needle.rs"),
            "list must walk the workspace root, not the daemon cwd; got: {output}"
        );
    }

    /// Negative control: absolute paths outside the workspace remain a permission error.
    #[tokio::test]
    async fn a_relative_read_still_cannot_escape_the_workspace_root() {
        let root = tempfile::tempdir().expect("workspace tempdir");
        let outside = tempfile::tempdir().expect("outside tempdir");
        let outside_file = outside.path().join("secret.txt");
        std::fs::write(&outside_file, b"nope").expect("outside file");

        let registry = ToolRegistry::with_options(ToolRegistryOptions {
            git_read_only: None,
            workspace_root: Some(root.path().to_path_buf()),
            ..ToolRegistryOptions::default()
        });

        let result = registry
            .get("read")
            .expect("read must be registered")
            .execute(serde_json::json!({ "path": outside_file.to_string_lossy() }))
            .await;

        let refused = match &result {
            Err(crate::error::ToolError::Permission(_)) => true,
            Err(crate::error::ToolError::Execution(message)) => message.starts_with("refused:"),
            _ => false,
        };
        assert!(
            refused,
            "an absolute path outside the workspace must stay refused; got {:?}",
            result.err()
        );
    }

    /// Negative control: `allowed_paths` without a resolvable `workspace_root` rejects an unqualified `workdir`.
    #[tokio::test]
    async fn allowed_paths_without_any_workdir_authority_is_rejected() {
        let tool = crate::tool::bash::BashTool::new()
            .with_allowed_paths(vec!["/definitely/not/a/real/path".to_string()]);

        let result = tool.execute(serde_json::json!({ "command": "pwd" })).await;

        assert!(
            matches!(&result, Err(ToolError::Permission(message))
                if message.contains("workdir must be specified when allowed_paths is set")),
            "expected the no-workdir-authority rejection, got {result:?}"
        );
    }

    /// Negative control: the child-Git worktree ceiling is child-Git-only; an ordinary session
    /// with a workspace root still accepts an absolute path outside it (e.g. `/dev/null`).
    #[tokio::test]
    async fn dev_null_redirect_is_not_treated_as_a_child_worktree_escape() {
        let root = tempfile::tempdir().expect("workspace tempdir");
        let registry = ToolRegistry::with_options(ToolRegistryOptions {
            git_read_only: None,
            workspace_root: Some(root.path().to_path_buf()),
            sandbox_profile: Some(SandboxProfile::FullHost),
            ..ToolRegistryOptions::default()
        });

        let result = registry
            .get("bash")
            .expect("bash must be registered")
            .execute(serde_json::json!({ "command": "printf ok 2>/dev/null" }))
            .await;

        match result {
            Ok(output) => assert!(
                output.contains("ok"),
                "the redirect must be honoured, got: {output}"
            ),
            Err(error) => panic!(
                "a 2>/dev/null redirect must not be rejected as a worktree escape: {error:?}"
            ),
        }
    }

    /// The ceiling stays armed when the child Git policy is what activates it.
    #[tokio::test]
    async fn child_git_policy_still_arms_the_worktree_ceiling() {
        let root = tempfile::tempdir().expect("workspace tempdir");
        let tool = crate::tool::bash::BashTool::new()
            .with_workspace_root(root.path().to_path_buf())
            .with_child_workspace_ceiling(root.path().to_path_buf())
            .with_allowed_paths(vec![root.path().to_string_lossy().into_owned()]);

        let result = tool
            .execute(serde_json::json!({ "command": "cat /etc/hosts" }))
            .await;

        assert!(
            matches!(&result, Err(ToolError::Permission(message))
                if message.contains("isolated child shell path is outside worktree")),
            "expected the child worktree ceiling to reject /etc/hosts, got {result:?}"
        );
    }
}

#[cfg(test)]
mod backend_report_tests {
    use super::*;
    use crate::tool::backend::{
        ExternalToolBackendConfig, ToolBackendConfig, ToolImplementationBackend,
    };

    fn attached_test_lsp_service() -> std::sync::Arc<crate::lsp::service::LspService> {
        crate::lsp::service::LspService::new_arc(crate::lsp::config_lsp_to_egglsp(
            crate::config::schema::LspConfig::default(),
        ))
    }

    fn build_with_backends(backends: ToolBackendConfig) -> ToolRegistry {
        ToolRegistry::with_options(ToolRegistryOptions {
            git_read_only: None,
            tool_backends: backends,
            lsp_service: Some(attached_test_lsp_service()),
            sandbox_profile: Some(codegg_core::approval::SandboxProfile::FullHost),
            ..ToolRegistryOptions::default()
        })
    }

    #[test]
    fn all_native_with_default_registry_reports_active_for_registered_domains() {
        let registry = ToolRegistry::with_options(ToolRegistryOptions {
            lsp_service: Some(attached_test_lsp_service()),
            sandbox_profile: Some(codegg_core::approval::SandboxProfile::FullHost),
            ..ToolRegistryOptions::default()
        });
        let report = registry.backend_report(None);
        assert_eq!(report.len(), 3);
        // `lsp` and `security` are real tools; `context` has no wrapper tool, so it reports
        // `ConfiguredButUnavailable` (its helpers are inlined into prompt/compaction).
        for r in &report {
            if r.domain == "lsp" || r.domain == "security" {
                assert_eq!(
                    r.status,
                    RegistryBackendStatusKind::Active,
                    "expected active for {}, got {:?}",
                    r.domain,
                    r.status
                );
                assert_eq!(r.backend, "native");
            } else {
                assert_eq!(r.backend, "native");
            }
        }
    }

    #[test]
    fn disabled_lsp_reports_disabled() {
        let mut backends = ToolBackendConfig::all_native();
        backends.lsp = Some(ExternalToolBackendConfig {
            backend: Some(ToolImplementationBackend::Disabled),
            ..Default::default()
        });
        let registry = build_with_backends(backends);
        let report = registry.backend_report(None);
        let lsp = report.iter().find(|r| r.domain == "lsp").unwrap();
        assert_eq!(lsp.status, RegistryBackendStatusKind::Disabled);
    }

    #[test]
    fn mcp_without_connected_server_reports_unavailable() {
        let mut backends = ToolBackendConfig::all_native();
        backends.lsp = Some(ExternalToolBackendConfig {
            backend: Some(ToolImplementationBackend::Mcp),
            server_name: Some("egglsp".to_string()),
            fallback_to_native: Some(false),
            ..Default::default()
        });
        let registry = build_with_backends(backends);
        let report = registry.backend_report(Some(&[]));
        let lsp = report.iter().find(|r| r.domain == "lsp").unwrap();
        assert_eq!(
            lsp.status,
            RegistryBackendStatusKind::ConfiguredButUnavailable
        );
    }

    #[test]
    fn mcp_with_fallback_reports_fallback_native() {
        let mut backends = ToolBackendConfig::all_native();
        backends.security = Some(ExternalToolBackendConfig {
            backend: Some(ToolImplementationBackend::Mcp),
            server_name: Some("eggsentry".to_string()),
            fallback_to_native: Some(true),
            ..Default::default()
        });
        let registry = build_with_backends(backends);
        let report = registry.backend_report(Some(&[]));
        let sec = report.iter().find(|r| r.domain == "security").unwrap();
        assert_eq!(sec.status, RegistryBackendStatusKind::FallbackToNative);
    }

    #[test]
    fn mcp_with_connected_server_reports_fallback_native() {
        // With a connected MCP server and fallback enabled, the live path is the native wrapper (`fallback-native`).
        let mut backends = ToolBackendConfig::all_native();
        backends.lsp = Some(ExternalToolBackendConfig {
            backend: Some(ToolImplementationBackend::Mcp),
            server_name: Some("egglsp".to_string()),
            fallback_to_native: Some(true),
            ..Default::default()
        });
        let registry = build_with_backends(backends);
        let names = vec!["egglsp".to_string()];
        let report = registry.backend_report(Some(&names));
        let lsp = report.iter().find(|r| r.domain == "lsp").unwrap();
        assert_eq!(lsp.status, RegistryBackendStatusKind::FallbackToNative);
        assert_eq!(lsp.backend, "mcp");
    }

    #[test]
    fn mcp_with_connected_server_no_fallback_reports_unavailable() {
        // With fallback disabled, only a hidden disabled stub is registered even with a connected server.
        let mut backends = ToolBackendConfig::all_native();
        backends.lsp = Some(ExternalToolBackendConfig {
            backend: Some(ToolImplementationBackend::Mcp),
            server_name: Some("egglsp".to_string()),
            fallback_to_native: Some(false),
            ..Default::default()
        });
        let registry = build_with_backends(backends);
        let names = vec!["egglsp".to_string()];
        let report = registry.backend_report(Some(&names));
        let lsp = report.iter().find(|r| r.domain == "lsp").unwrap();
        assert_eq!(
            lsp.status,
            RegistryBackendStatusKind::ConfiguredButUnavailable
        );
    }

    #[test]
    fn status_kind_display_values() {
        assert_eq!(RegistryBackendStatusKind::Active.to_string(), "active");
        assert_eq!(RegistryBackendStatusKind::Disabled.to_string(), "disabled");
        assert_eq!(
            RegistryBackendStatusKind::ConfiguredButUnavailable.to_string(),
            "unavailable"
        );
        assert_eq!(
            RegistryBackendStatusKind::FallbackToNative.to_string(),
            "fallback-native"
        );
    }

    #[test]
    fn disabled_lsp_registers_disabled_stub() {
        let mut backends = ToolBackendConfig::all_native();
        backends.lsp = Some(ExternalToolBackendConfig {
            backend: Some(ToolImplementationBackend::Disabled),
            ..Default::default()
        });
        let registry = build_with_backends(backends);
        let lsp = registry
            .get("lsp")
            .expect("disabled lsp stub should be registered");
        assert_eq!(lsp.name(), "lsp");
        // Calling should fail with the configured reason.
        let result =
            futures_executor::block_on(lsp.execute(serde_json::json!({"operation": "hover"})));
        let err = result.unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("lsp backend is configured as 'disabled'"),
            "got: {msg}"
        );
    }

    #[test]
    fn disabled_security_registers_disabled_stub() {
        let mut backends = ToolBackendConfig::all_native();
        backends.security = Some(ExternalToolBackendConfig {
            backend: Some(ToolImplementationBackend::Disabled),
            ..Default::default()
        });
        let registry = build_with_backends(backends);
        let sec = registry
            .get("security")
            .expect("disabled security stub should be registered");
        let result = futures_executor::block_on(
            sec.execute(serde_json::json!({"action": "classify_command"})),
        );
        assert!(result.is_err());
    }

    #[test]
    fn mcp_lsp_with_fallback_registers_native_wrapper() {
        let mut backends = ToolBackendConfig::all_native();
        backends.lsp = Some(ExternalToolBackendConfig {
            backend: Some(ToolImplementationBackend::Mcp),
            server_name: Some("egglsp".to_string()),
            fallback_to_native: Some(true),
            ..Default::default()
        });
        let registry = build_with_backends(backends);
        // With fallback enabled the native wrapper is registered and is the live path.
        let lsp = registry
            .get("lsp")
            .expect("native lsp wrapper should be registered when fallback is on");
        assert_eq!(lsp.name(), "lsp");
        let defs = registry.definitions();
        assert!(
            defs.iter().any(|d| d.name == "lsp"),
            "lsp should be model-visible when fallback is on"
        );
    }

    #[test]
    fn mcp_lsp_without_fallback_registers_hidden_stub() {
        let mut backends = ToolBackendConfig::all_native();
        backends.lsp = Some(ExternalToolBackendConfig {
            backend: Some(ToolImplementationBackend::Mcp),
            server_name: Some("egglsp".to_string()),
            fallback_to_native: Some(false),
            ..Default::default()
        });
        let registry = build_with_backends(backends);
        // Disabled stub is registered for diagnostics but hidden from the model.
        let lsp = registry
            .get("lsp")
            .expect("disabled lsp stub should be registered");
        let defs = registry.definitions();
        assert!(
            !defs.iter().any(|d| d.name == "lsp"),
            "lsp should NOT be model-visible when fallback is off"
        );
        // Calling the stub still surfaces a clear reason.
        let result =
            futures_executor::block_on(lsp.execute(serde_json::json!({"operation": "hover"})));
        let err = result.unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("lsp MCP backend is configured but no MCP server is connected"),
            "got: {msg}"
        );
    }

    #[test]
    fn mcp_security_with_fallback_registers_native_wrapper() {
        let mut backends = ToolBackendConfig::all_native();
        backends.security = Some(ExternalToolBackendConfig {
            backend: Some(ToolImplementationBackend::Mcp),
            server_name: Some("eggsentry".to_string()),
            fallback_to_native: Some(true),
            ..Default::default()
        });
        let registry = build_with_backends(backends);
        let sec = registry
            .get("security")
            .expect("native security wrapper should be registered when fallback is on");
        assert_eq!(sec.name(), "security");
        let defs = registry.definitions();
        assert!(
            defs.iter().any(|d| d.name == "security"),
            "security should be model-visible when fallback is on"
        );
    }

    #[test]
    fn mcp_security_without_fallback_registers_hidden_stub() {
        let mut backends = ToolBackendConfig::all_native();
        backends.security = Some(ExternalToolBackendConfig {
            backend: Some(ToolImplementationBackend::Mcp),
            server_name: Some("eggsentry".to_string()),
            fallback_to_native: Some(false),
            ..Default::default()
        });
        let registry = build_with_backends(backends);
        let sec = registry
            .get("security")
            .expect("disabled security stub should be registered");
        let defs = registry.definitions();
        assert!(
            !defs.iter().any(|d| d.name == "security"),
            "security should NOT be model-visible when fallback is off"
        );
        let result = futures_executor::block_on(
            sec.execute(serde_json::json!({"action": "classify_command"})),
        );
        let err = result.unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("security MCP backend is configured but no MCP server is connected"),
            "got: {msg}"
        );
    }

    #[test]
    fn builtin_lsp_treated_as_native() {
        let mut backends = ToolBackendConfig::all_native();
        backends.lsp = Some(ExternalToolBackendConfig {
            backend: Some(ToolImplementationBackend::Builtin),
            ..Default::default()
        });
        let registry = build_with_backends(backends);
        // The real LspTool is registered (Builtin == Native for lsp).
        let lsp = registry
            .get("lsp")
            .expect("real lsp tool should be registered");
        assert!(lsp.description().contains("LSP server"));
    }
}

#[cfg(test)]
mod compatibility_surface_tests {
    use super::*;

    #[test]
    fn unqualified_decision_backend_cannot_enable_promotion() {
        let advisor = codegg_config::schema::ToolAdvisorConfig {
            enabled: Some(true),
            mode: Some("promote".into()),
            runtime_backend: Some("sdm_local_v1".into()),
            ..Default::default()
        };
        let registry = ToolRegistry::with_options(ToolRegistryOptions {
            git_read_only: None,
            tool_advisor: Some(advisor),
            ..ToolRegistryOptions::default()
        });
        assert_eq!(
            registry.advisor_mode(),
            crate::tool_advisor::AdvisorMode::Observe
        );
        assert!(!registry.decision_backend().promotion_qualified);
    }

    #[test]
    fn default_registry_serves_canonical_todo_write_without_legacy_duplicate() {
        // The no-session-context fallback registers the canonical `TodoWriteTool`.
        let registry = ToolRegistry::with_options(ToolRegistryOptions::default());
        let tool = registry
            .get("todowrite")
            .expect("todowrite should be registered without session context");
        assert_eq!(tool.name(), "todowrite");
        let read = registry
            .get("todoread")
            .expect("todoread should be paired with todowrite");
        assert_eq!(read.name(), "todoread");
        assert_eq!(read.category(), crate::tool::ToolCategory::ReadOnly);
        assert_eq!(
            read.category(),
            crate::permission::tool_category_for_name("todoread")
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn registry_todoread_returns_empty_page_without_custom_state() {
        let registry = ToolRegistry::with_options(ToolRegistryOptions::default());
        let output = registry
            .get("todoread")
            .expect("todoread should be registered")
            .execute(serde_json::json!({}))
            .await
            .expect("empty checklist is a valid read");
        let page: serde_json::Value = serde_json::from_str(&output).expect("JSON page");

        assert_eq!(page["items"], serde_json::json!([]));
        assert_eq!(page["total"], 0);
        assert_eq!(page["has_more"], false);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn registry_todoread_uses_custom_shared_state() {
        let mut state = crate::task_state::TodoState::new();
        state.items.push(crate::task_state::TodoItem {
            id: "registry-todo".to_string(),
            content: "shared item".to_string(),
            status: crate::task_state::TodoStatus::Pending,
            priority: crate::task_state::TodoPriority::Medium,
            blocker: None,
            plan_ref: None,
            plan_digest: None,
        });
        let shared = Arc::new(tokio::sync::Mutex::new(state));
        let registry = ToolRegistry::with_options(ToolRegistryOptions {
            todo_state: Some(Arc::clone(&shared)),
            ..ToolRegistryOptions::default()
        });
        let output = registry
            .get("todoread")
            .expect("todoread should be registered")
            .execute(serde_json::json!({}))
            .await
            .expect("read shared checklist");
        let page: serde_json::Value = serde_json::from_str(&output).expect("JSON page");

        assert_eq!(page["total"], 1);
        assert_eq!(page["items"][0]["id"], "registry-todo");
        assert_eq!(page["items"][0]["content"], "shared item");
        assert!(Arc::ptr_eq(&shared, &registry.todo_state));
    }

    #[test]
    fn removed_multiedit_has_no_registry_path() {
        // Neither default nor session registry resolves `Multiedit`.
        let registry = ToolRegistry::with_defaults();
        assert!(registry.get("multiedit").is_none());
        let session_registry = ToolRegistry::with_options(ToolRegistryOptions::default());
        assert!(session_registry.get("multiedit").is_none());
    }

    #[test]
    fn retained_codesearch_alias_delegates_to_canonical_repo_search() {
        // `Codesearch` is a coding-profile alias with the same read-only category as its canonical name.
        let registry = ToolRegistry::with_defaults();
        let alias = registry
            .get("codesearch")
            .expect("codesearch alias should be registered");
        let canonical = registry
            .get("repo_search")
            .expect("canonical repo_search should be registered");
        assert_eq!(alias.category(), canonical.category());
        assert!(alias.description().contains("repo_search"));
    }

    #[test]
    fn build_research_tool_enables_model_backed_phases_when_a_provider_is_supplied() {
        // The turn's provider reaches research; without it runs use deterministic fallbacks.
        use crate::config::schema::{SearchBackendConfig, SearchConfig};

        let root = std::path::PathBuf::from("/tmp/research-wiring");
        let tool = build_research_tool(
            &root,
            Some(Arc::new(crate::research::tests::StubProvider)),
            Some("m".to_string()),
            crate::search_backend::SearchRuntimeContext::new(SearchConfig {
                backend: Some(SearchBackendConfig::Eggsearch),
                ..Default::default()
            }),
        );
        assert!(tool.model_backed_phases_enabled());
        assert_eq!(tool.name(), "research");
    }

    #[test]
    fn build_research_tool_without_a_provider_stays_deterministic() {
        // Default registry passes no provider; research stays on its fallbacks rather than borrowing ambient state.
        let root = std::path::PathBuf::from("/tmp/research-wiring");
        let tool = build_research_tool(
            &root,
            None,
            None,
            crate::search_backend::SearchRuntimeContext::default(),
        );
        assert!(!tool.model_backed_phases_enabled());
    }

    #[test]
    fn build_research_tool_ignores_a_provider_without_a_model() {
        // A lone provider is inert; the registry guards locally instead of relying on coordinator gating.
        let root = std::path::PathBuf::from("/tmp/research-wiring");
        let tool = build_research_tool(
            &root,
            Some(Arc::new(crate::research::tests::StubProvider)),
            None,
            crate::search_backend::SearchRuntimeContext::default(),
        );
        assert!(!tool.model_backed_phases_enabled());
    }
}
