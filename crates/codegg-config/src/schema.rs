use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const CONFIG_VERSION: &str = "1";
pub const MIN_SUPPORTED_VERSION: &str = "1";
pub const VIRTUAL_MODEL_PREFIX: &str = "virtual:";

// --- AuthConfig (inline copy from root crate) ---

/// Configuration-side auth descriptor. This is the shape that lives in
/// `ProviderConfig::auth` and lets providers express richer auth modes than a
/// single static API-key string.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AuthConfig {
    /// API key from environment, inline value, or encrypted config value.
    ApiKey {
        /// Optional override for the env var name (defaults to
        /// `{PROVIDER}_API_KEY` for backward compatibility).
        env: Option<String>,
        /// Optional explicit API key value. Prefer env vars or the credential
        /// store over this field.
        value: Option<String>,
        /// Optional pre-encrypted value (see `crate::config::encryption`).
        encrypted_value: Option<String>,
    },
    /// Reference to a credential stored in the user-level credential store.
    Stored {
        /// Optional account id, used when multiple accounts exist for one
        /// provider.
        account_id: Option<String>,
    },
    /// External command that returns a credential on stdout (e.g. an
    /// officially-supported CLI that brokers access to a provider).
    ExternalCommand {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        timeout_ms: Option<u64>,
    },
    /// OAuth device-code / PKCE flow. Reserved for providers that publish a
    /// stable, public contract. The first pass parses this variant but
    /// resolution returns `AuthError::Unsupported`.
    OAuthDevice {
        client_id: String,
        #[serde(default)]
        scopes: Vec<String>,
        auth_url: String,
        token_url: String,
    },
    /// Explicitly no auth configured. Useful as a marker in defaults.
    None,
}

impl Default for AuthConfig {
    fn default() -> Self {
        AuthConfig::ApiKey {
            env: None,
            value: None,
            encrypted_value: None,
        }
    }
}

impl AuthConfig {
    /// Returns true if this variant represents an API-key-shaped credential.
    pub fn is_api_key(&self) -> bool {
        matches!(self, AuthConfig::ApiKey { .. })
    }
}

// --- ModelProfileConfig (inline copy from root crate) ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PromptProfileKind {
    FrontierReasoning,
    FrontierExecutor,
    FastExecutor,
    LocalStrict,
    ToolFragile,
    LongContextPlanner,
    Reviewer,
    Summarizer,
    #[default]
    Default,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ReliabilityTier {
    Low,
    #[default]
    Medium,
    High,
}

/// Coarse, repository-owned model capability policy for orchestration.
/// Unknown and absent values must never imply automatic convergence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OrchestrationTier {
    #[default]
    SoloPreferred,
    DelegationCapable,
    ConvergenceCapable,
}

/// The status of one reasoning-capability dimension.
///
/// The vocabulary is the kernel's own (`Supported | Unsupported | Unknown |
/// Mixed | Conflicting`), mirrored here because the kernel's type is not
/// serializable and this record has to round-trip through adapter assets
/// and operator configuration.
///
/// `Unknown` is the status of an **undeclared** dimension. It is not
/// `Unsupported`: "nobody has published a contract for this" is not the
/// same claim as "the model refuses this".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningCapabilityStatus {
    /// The dimension is accepted.
    Supported,
    /// The dimension is refused.
    Unsupported,
    /// Nobody has declared the dimension.
    #[default]
    Unknown,
    /// The dimension is accepted for some variants but not others.
    Mixed,
    /// Two sources disagree about the dimension.
    Conflicting,
}

/// The largest accepted reasoning-effort label set a record may declare.
pub const MAX_REASONING_CAPABILITY_LABELS: usize = 32;

/// The largest accepted length of one reasoning-effort label, in bytes.
pub const MAX_REASONING_CAPABILITY_LABEL_BYTES: usize = 64;

/// The per-model reasoning capability record (ADR-0050).
///
/// Every dimension is independent and carries its own status, so an
/// undeclared dimension stays `Unknown` instead of collapsing into
/// `Unsupported`.
///
/// The accepted-effort-label set is an **open, provider-scoped** string
/// set. It is never a fixed enumeration: one vendor's ladder is not
/// another vendor's ladder, and a label is never fabricated here.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ReasoningCapabilityRecord {
    /// Status of the **effort** dimension.
    pub effort_status: ReasoningCapabilityStatus,
    /// The accepted reasoning-effort labels.
    ///
    /// `None` means "no ladder was published for this model". A
    /// `Supported` effort dimension always carries one, because a
    /// supported dimension with no set could not be checked.
    pub accepted_effort_labels: Option<Vec<String>>,

    /// Status of the **disable** dimension: may reasoning be turned off?
    pub disable_status: ReasoningCapabilityStatus,

    /// Status of the **budget** dimension: is a fixed token budget accepted?
    pub budget_status: ReasoningCapabilityStatus,
    /// The smallest accepted fixed thinking budget, in tokens.
    pub min_thinking_budget: Option<usize>,
    /// The largest accepted fixed thinking budget, in tokens.
    pub max_thinking_budget: Option<usize>,

    /// Status of the **always-reasons** property.
    pub always_reasons_status: ReasoningCapabilityStatus,
    /// Whether the model always reasons.
    ///
    /// `Some(true)` is the always-reasons property: the model has no off
    /// switch, so the disable dimension cannot be `Supported`.
    pub always_reasons: Option<bool>,
}

impl ReasoningCapabilityRecord {
    /// Validate the record's internal consistency.
    ///
    /// Returns one message per problem. The caller decides what to do
    /// with them: an adapter asset that fails validation does not build,
    /// and an operator override that fails validation is refused rather
    /// than trusted verbatim.
    pub fn validate(&self) -> Vec<String> {
        let mut errors = Vec::new();

        if let Some(labels) = &self.accepted_effort_labels {
            if labels.is_empty() {
                errors.push("accepted_effort_labels must not be empty".to_string());
            }
            if labels.len() > MAX_REASONING_CAPABILITY_LABELS {
                errors.push(format!(
                    "accepted_effort_labels declares {} labels; maximum is {MAX_REASONING_CAPABILITY_LABELS}",
                    labels.len()
                ));
            }
            let mut seen = std::collections::BTreeSet::new();
            for label in labels {
                if label.trim().is_empty() {
                    errors.push("accepted_effort_labels contains an empty label".to_string());
                    continue;
                }
                if label.len() > MAX_REASONING_CAPABILITY_LABEL_BYTES {
                    errors.push(format!(
                        "accepted_effort_labels entry '{label}' exceeds {MAX_REASONING_CAPABILITY_LABEL_BYTES} bytes"
                    ));
                }
                if !seen.insert(label.as_str()) {
                    errors.push(format!(
                        "accepted_effort_labels contains the duplicate label '{label}'"
                    ));
                }
            }
        }

        match self.effort_status {
            ReasoningCapabilityStatus::Supported => {
                if self.accepted_effort_labels.is_none() {
                    errors.push(
                        "effort_status 'supported' requires an accepted_effort_labels set"
                            .to_string(),
                    );
                }
            }
            ReasoningCapabilityStatus::Unsupported => {
                if self.accepted_effort_labels.is_some() {
                    errors.push(
                        "effort_status 'unsupported' must not declare accepted_effort_labels"
                            .to_string(),
                    );
                }
            }
            _ => {
                if self.accepted_effort_labels.is_some()
                    && self.effort_status == ReasoningCapabilityStatus::Unknown
                {
                    errors.push(
                        "accepted_effort_labels requires an effort_status of 'supported' or 'mixed'"
                            .to_string(),
                    );
                }
            }
        }

        if let (Some(min), Some(max)) = (self.min_thinking_budget, self.max_thinking_budget) {
            if min > max {
                errors.push(format!(
                    "min_thinking_budget ({min}) exceeds max_thinking_budget ({max})"
                ));
            }
        }
        if self.budget_status == ReasoningCapabilityStatus::Unsupported
            && (self.min_thinking_budget.is_some() || self.max_thinking_budget.is_some())
        {
            errors.push(
                "budget_status 'unsupported' must not declare a thinking-budget range".to_string(),
            );
        }

        match (self.always_reasons_status, self.always_reasons) {
            (ReasoningCapabilityStatus::Supported, Some(true))
            | (ReasoningCapabilityStatus::Unsupported, Some(false))
            | (ReasoningCapabilityStatus::Unknown, None)
            | (ReasoningCapabilityStatus::Mixed, None)
            | (ReasoningCapabilityStatus::Conflicting, None) => {}
            (status, always) => errors.push(format!(
                "always_reasons ({always:?}) is inconsistent with always_reasons_status ({status:?}); \
                 'supported' requires true, 'unsupported' requires false, and \
                 'unknown'/'mixed'/'conflicting' require an absent value"
            )),
        }

        if self.always_reasons == Some(true)
            && self.disable_status == ReasoningCapabilityStatus::Supported
        {
            errors.push(
                "always_reasons 'true' requires a disable_status that is not 'supported'"
                    .to_string(),
            );
        }

        errors
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelProfileConfig {
    pub prompt_profile: Option<PromptProfileKind>,
    pub family: Option<String>,

    pub context_window: Option<usize>,
    pub max_output_tokens: Option<usize>,

    pub tool_call_reliability: Option<ReliabilityTier>,
    pub instruction_adherence: Option<ReliabilityTier>,
    pub patch_reliability: Option<ReliabilityTier>,
    pub orchestration_tier: Option<OrchestrationTier>,

    pub supports_late_system_messages: Option<bool>,
    pub prefers_user_control_messages: Option<bool>,
    pub prefers_small_patches: Option<bool>,
    pub requires_explicit_tool_contract: Option<bool>,
    pub requires_post_tool_continue_nudge: Option<bool>,

    /// Explicit textual tool-call repair grammar, if this exact model needs
    /// compatibility with a provider/model adapter that emits tool syntax in
    /// text. `None` is structured-tool-only.
    pub text_tool_repair: Option<String>,

    pub default_reasoning_effort: Option<String>,
    pub default_thinking_budget: Option<usize>,

    /// The operator's reasoning-capability override for this model.
    ///
    /// It is authoritative for the dimensions it declares and may only
    /// narrow the compiled adapter baseline: it cannot widen a
    /// dimension's accepted set beyond what the baseline declares.
    pub reasoning_capability: Option<ReasoningCapabilityRecord>,

    pub max_parallel_tools: Option<usize>,
    pub preferred_tools: Option<Vec<String>>,
    pub disabled_tools: Option<Vec<String>>,

    pub task_state_policy: Option<TaskStatePolicyConfig>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TodoMode {
    Disabled,
    SparsePlan,
    #[default]
    ExplicitTodo,
    GuidedCurrentTask,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TodoUpdateFrequency {
    Never,
    MilestonesOnly,
    #[default]
    MilestonesAndTaskSwitches,
    HarnessManaged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CompletedTodoExposure {
    #[default]
    NoneUnlessAsked,
    SummaryOnly,
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SubagentTodoAccess {
    #[default]
    None,
    ReadOnlyScoped,
    NoMutation,
    Full,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskStatePolicyConfig {
    pub mode: Option<TodoMode>,
    pub max_total_items: Option<usize>,
    pub expose_completed_items: Option<CompletedTodoExposure>,
    pub allow_model_todo_read: Option<bool>,
    pub allow_model_todo_write: Option<bool>,
    pub require_single_in_progress: Option<bool>,
    pub require_blocker_reason: Option<bool>,
    pub inject_after_tool_calls: Option<usize>,
    pub inject_on_resume: Option<bool>,
    pub inject_after_compaction: Option<bool>,
    /// Reserved for the delegation decision; checklist access remains parent-only.
    pub subagent_todo_access: Option<SubagentTodoAccess>,
}

// --- Schema types (from root config::schema) ---

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(untagged)]
pub enum AutoupdateConfig {
    Bool(bool),
    Notify(String),
}

impl Default for AutoupdateConfig {
    fn default() -> Self {
        AutoupdateConfig::Bool(true)
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct Config {
    #[serde(rename = "$schema")]
    pub schema: Option<String>,
    pub version: Option<String>,
    pub log_level: Option<String>,
    pub model: Option<String>,
    pub small_model: Option<String>,
    pub medium_model: Option<String>,
    pub auto_route_models: Option<bool>,
    pub model_routers: Option<HashMap<String, ModelRouterConfig>>,
    pub default_agent: Option<String>,
    pub username: Option<String>,
    pub share: Option<String>,
    /// Accepted and preserved for backward compatibility, but inert: no
    /// production code path reads it and nothing schedules an upgrade
    /// automatically. `codegg upgrade` runs only on explicit user invocation.
    /// Removal would break existing config files, so the field is retained.
    /// See `architecture/upgrade.md`.
    pub autoupdate: Option<AutoupdateConfig>,
    pub server: Option<ServerConfig>,
    pub provider: Option<HashMap<String, ProviderConfig>>,
    /// Daemon-owned provider-connection refresh policy. Background work is
    /// disabled by default; explicit refresh remains bounded by these caps.
    #[serde(rename = "provider_refresh", alias = "provider_connections")]
    pub provider_connections: Option<ProviderConnectionsConfig>,
    pub connections: Option<HashMap<String, ConnectionDeclaration>>,
    pub disabled_providers: Option<Vec<String>>,
    pub enabled_providers: Option<Vec<String>>,
    pub agent: Option<HashMap<String, AgentConfig>>,
    pub mcp: Option<HashMap<String, McpEntry>>,
    pub permission: Option<PermissionConfig>,
    /// Automatic approval reviewer preferences (additive, all optional).
    /// When absent or when `model` is absent, `Automatic` escalations safely
    /// defer to the human.
    pub approval_reviewer: Option<ApprovalReviewerConfig>,
    /// Optional bounded second-model consultation. It grants no tool authority.
    pub advisor: Option<AdvisorConfig>,
    pub compaction: Option<CompactionConfig>,
    pub execution: Option<ExecutionConfig>,
    pub subagent: Option<SubagentConfig>,
    pub skills: Option<SkillsConfig>,
    pub commands: Option<HashMap<String, CommandConfig>>,
    pub templates: Option<HashMap<String, SessionTemplate>>,
    pub instructions: Option<Vec<String>>,
    pub layout: Option<String>,
    pub tools: Option<HashMap<String, bool>>,
    pub formatter: Option<FormatterConfig>,
    pub lsp: Option<LspConfig>,
    pub browser: Option<BrowserConfig>,
    pub lsp_process_admission: Option<LspProcessAdmissionConfig>,
    pub lsp_semantic_cache: Option<LspSemanticCacheConfig>,
    pub watcher: Option<WatcherConfig>,
    pub snapshot: Option<bool>,
    pub snapshot_config: Option<SnapshotConfig>,
    pub plugin: Option<Vec<PluginSpec>>,
    pub enterprise: Option<EnterpriseConfig>,
    pub experimental: Option<ExperimentalConfig>,
    pub mode: Option<HashMap<String, ModeConfig>>,
    pub keybinds: Option<HashMap<String, String>>,
    pub vim_mode: Option<bool>,
    /// Saved side-panel hotkeys: digit -> panel type.
    ///
    /// Written by the panel manager (`Ctrl+Alt+W` / `Shift+S`) when a digit
    /// is assigned, and read back at startup so `Ctrl+1` means the same
    /// panel in the next session. Values are the panel's config key
    /// (`sessions`, `chat`, `terminal`, `help`); unknown values are dropped
    /// on load rather than failing the boot, because a typo in a preference
    /// is not worth refusing to start over.
    pub panel_hotkeys: Option<HashMap<String, String>>,
    /// Which edge the side panel is docked to: `right`, `left` or `bottom`.
    ///
    /// Written by the panel manager's layout strip (`p`). Absent or
    /// unrecognised means `right`, which is the layout that shipped first —
    /// so a config that predates this key, or a hand-edited typo, still
    /// starts with a panel the user recognises rather than with none.
    pub panel_placement: Option<String>,
    pub panel_layout: Option<HashMap<String, String>>,
    pub hooks: Option<Vec<HookConfigEntry>>,
    pub notifications: Option<NotificationConfig>,
    pub daemon: Option<DaemonConfig>,
    /// The daemon-owned scratch retention policy.
    pub scratch: Option<ScratchConfig>,
    pub scheduler: Option<SchedulerConfig>,
    pub catalog: Option<CatalogConfig>,
    /// Explicit, opt-in project discovery configuration.
    pub discovery: Option<DiscoveryConfig>,
    pub tool_deferral: Option<ToolDeferralConfig>,
    /// Optional local tool-selection advisor. Disabled unless explicitly enabled.
    pub tool_advisor: Option<ToolAdvisorConfig>,
    /// Optional System One decision backend. No network use unless enabled.
    pub decision_engine: Option<DecisionEngineConfig>,
    pub model_profile: Option<HashMap<String, ModelProfileConfig>>,
    pub security: Option<SecurityConfig>,
    pub research: Option<ResearchConfig>,
    pub theme: Option<ThemeConfig>,
    pub statusline: Option<StatusLineConfig>,
    pub session_panel: Option<SessionPanelConfig>,
    /// Optional `/repos` panel defaults (ADR-0103 D7). Every field is
    /// optional and invalid values fall back to the documented defaults.
    pub repos: Option<ReposConfig>,
    pub search: Option<SearchConfig>,
    /// Per-domain tool backend selection (Phase 3 of the native tool
    /// crates plan). Each entry is a generic selector that the
    /// `ToolRegistry` resolves into the actual implementation.
    pub tool_backends: Option<ToolBackendConfigSchema>,
    /// Context ledger and artifact projection settings.
    pub context: Option<ContextConfig>,
    /// Cache-aware context packer settings.
    pub context_packer: Option<ContextPackerConfig>,
    /// Gated active context policy (first use: tool-palette reduction driven by effective-cost diagnostics).
    /// Disabled by default; observe -> warn -> tool_palette_reduce rollout.
    pub context_policy: Option<ContextPolicyConfig>,
    /// Human shell feature configuration.
    pub human_shell: Option<HumanShellConfig>,
    /// Shell output projection configuration.
    pub shell: Option<ShellConfig>,
    /// Deterministic tools (eggsact-backed) configuration.
    pub deterministic_tools: Option<DeterministicToolsConfig>,
    /// Harness-side eggsact preflight configuration.
    pub preflight: Option<PreflightConfig>,
    /// Command intent classification and routing configuration.
    pub command_intent: Option<CommandIntentConfig>,
    /// Conservative, opt-in policy for bounded produce/verify convergence.
    pub orchestration: Option<OrchestrationConfig>,
    /// Named Eggwork nodes for fixed-target remote execution. Absent by
    /// default; Eggwork-targeted jobs require an entry here.
    pub eggwork: Option<EggworkConfig>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(default)]
pub struct LspProcessAdmissionConfig {
    pub max_concurrent_starts: usize,
    pub max_admitted_starts: usize,
    pub max_live_servers: Option<usize>,
}

impl Default for LspProcessAdmissionConfig {
    fn default() -> Self {
        Self {
            max_concurrent_starts: 2,
            max_admitted_starts: 8,
            max_live_servers: None,
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct DecisionEngineConfig {
    pub enabled: bool,
    pub backend: String,
    pub profile: String,
    pub base_url: Option<String>,
    pub model: Option<String>,
    pub auth: Option<AuthConfig>,
    pub timeout_ms: u64,
    pub discover_models: bool,
}

impl Default for DecisionEngineConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            backend: "system_one".into(),
            profile: "reference".into(),
            base_url: None,
            model: None,
            auth: None,
            timeout_ms: 2_000,
            discover_models: false,
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct OrchestrationConfig {
    pub auto_convergence: bool,
    pub default_max_cycles: u8,
    pub max_producers_per_cycle: u8,
    pub max_wall_clock_ms: Option<u64>,
}

impl Default for OrchestrationConfig {
    fn default() -> Self {
        Self {
            auto_convergence: false,
            default_max_cycles: 2,
            max_producers_per_cycle: 1,
            max_wall_clock_ms: None,
        }
    }
}

impl OrchestrationConfig {
    pub const HARD_MAX_CYCLES: u8 = 4;
    pub const HARD_MAX_PRODUCERS_PER_CYCLE: u8 = 3;
    pub const HARD_MAX_WALL_CLOCK_MS: u64 = 24 * 60 * 60 * 1_000;

    pub fn bounded(&self) -> Self {
        Self {
            auto_convergence: self.auto_convergence,
            default_max_cycles: self.default_max_cycles.clamp(1, Self::HARD_MAX_CYCLES),
            max_producers_per_cycle: self
                .max_producers_per_cycle
                .clamp(1, Self::HARD_MAX_PRODUCERS_PER_CYCLE),
            max_wall_clock_ms: self
                .max_wall_clock_ms
                .map(|value| value.clamp(1, Self::HARD_MAX_WALL_CLOCK_MS)),
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct ProviderConnectionsConfig {
    pub background_refresh: bool,
    pub max_concurrent_refreshes: usize,
    pub global_refresh_cap: usize,
    pub refresh_connect_timeout_ms: u64,
    pub refresh_read_timeout_ms: u64,
    pub refresh_overall_timeout_ms: u64,
    pub health_stale_after_ms: u64,
    pub refresh_backoff_base_ms: u64,
}

impl Default for ProviderConnectionsConfig {
    fn default() -> Self {
        Self {
            background_refresh: false,
            max_concurrent_refreshes: 1,
            global_refresh_cap: 4,
            refresh_connect_timeout_ms: 3_000,
            refresh_read_timeout_ms: 5_000,
            refresh_overall_timeout_ms: 10_000,
            health_stale_after_ms: 5 * 60 * 1_000,
            refresh_backoff_base_ms: 1_000,
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionTlsPolicy {
    Required,
    Optional,
    Disabled,
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionScopeKind {
    Personal,
    Project,
    Deployment,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ConnectionScope {
    pub kind: ConnectionScopeKind,
    pub owner: Option<String>,
    pub project_id: Option<String>,
    pub deployment_id: Option<String>,
}

impl ConnectionScope {
    pub fn merge(&mut self, other: &Self) {
        if self.kind != other.kind {
            self.owner = None;
            self.project_id = None;
            self.deployment_id = None;
        }
        self.kind = other.kind;
        if other.owner.is_some() {
            self.owner.clone_from(&other.owner);
        }
        if other.project_id.is_some() {
            self.project_id.clone_from(&other.project_id);
        }
        if other.deployment_id.is_some() {
            self.deployment_id.clone_from(&other.deployment_id);
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct ConnectionDeclaration {
    pub provider_kind: Option<String>,
    pub display_name: Option<String>,
    pub endpoint: Option<String>,
    pub tls_policy: Option<ConnectionTlsPolicy>,
    pub scope: Option<ConnectionScope>,
    pub auth: Option<AuthConfig>,
    pub account_id: Option<String>,
    pub enabled: Option<bool>,
}

pub fn is_grammar_safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-')
        })
}

fn connection_endpoint_scheme(endpoint: &str) -> Option<&str> {
    endpoint.split_once("://").map(|(scheme, _)| scheme)
}

impl ConnectionDeclaration {
    fn validation_errors(&self) -> Vec<String> {
        let mut errors = Vec::new();
        if self
            .provider_kind
            .as_deref()
            .is_none_or(|value| value.trim().is_empty())
        {
            errors.push("provider_kind is required".to_string());
        }
        let endpoint = self
            .endpoint
            .as_deref()
            .filter(|value| !value.trim().is_empty());
        match endpoint {
            None => errors.push("endpoint is required".to_string()),
            Some(endpoint) => {
                let scheme = connection_endpoint_scheme(endpoint);
                if !scheme.is_some_and(|scheme| {
                    scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
                }) {
                    errors.push("tls_policy requires an http or https endpoint".to_string());
                }
            }
        }
        if let Some(scope) = &self.scope {
            errors.extend(scope.validation_errors());
        }
        if let (
            Some(AuthConfig::Stored {
                account_id: Some(auth_account),
            }),
            Some(legacy_account),
        ) = (self.auth.as_ref(), self.account_id.as_deref())
        {
            if auth_account != legacy_account {
                errors.push("account_id conflicts with auth.stored.account_id".to_string());
            }
        }
        errors
    }

    pub fn resolve(
        &self,
        id: &str,
        layer: Option<crate::ConfigLayerKind>,
        global_scope_owner: Option<&str>,
    ) -> Result<Self, Vec<String>> {
        let mut errors = self.validation_errors();
        let mut resolved = self.clone();
        let display_name = self.display_name.clone().unwrap_or_else(|| id.to_string());
        if !is_grammar_safe_name(&display_name) {
            errors.push("display_name must satisfy the model-name grammar".to_string());
        }
        resolved.display_name = Some(display_name);

        resolved.tls_policy = self.tls_policy.or_else(|| {
            self.endpoint
                .as_deref()
                .and_then(connection_endpoint_scheme)
                .and_then(|scheme| {
                    if scheme.eq_ignore_ascii_case("https") {
                        Some(ConnectionTlsPolicy::Required)
                    } else if scheme.eq_ignore_ascii_case("http") {
                        Some(ConnectionTlsPolicy::Disabled)
                    } else {
                        None
                    }
                })
        });

        resolved.scope = match (&self.scope, layer) {
            (Some(scope), _) => Some(scope.clone()),
            (None, None) => None,
            (None, Some(crate::ConfigLayerKind::Global)) => match global_scope_owner {
                Some(owner) => Some(ConnectionScope {
                    kind: ConnectionScopeKind::Personal,
                    owner: Some(owner.to_string()),
                    project_id: None,
                    deployment_id: None,
                }),
                None => {
                    errors.push("scope.owner is required to resolve global scope".to_string());
                    None
                }
            },
            (None, Some(_)) => {
                errors.push("scope is required".to_string());
                None
            }
        };
        if self.scope.is_none() {
            if let Some(scope) = &resolved.scope {
                errors.extend(scope.validation_errors());
            }
        }

        let mut auth = self
            .auth
            .clone()
            .unwrap_or(AuthConfig::Stored { account_id: None });
        if let AuthConfig::Stored { account_id } = &mut auth {
            if account_id.is_none() {
                *account_id = self.account_id.clone().or_else(|| Some(id.to_string()));
            }
        }
        resolved.auth = Some(auth);
        resolved.enabled = Some(self.enabled.unwrap_or(true));

        if errors.is_empty() {
            Ok(resolved)
        } else {
            Err(errors)
        }
    }

    pub fn merge(&mut self, other: &Self) {
        if other.provider_kind.is_some() {
            self.provider_kind.clone_from(&other.provider_kind);
        }
        if other.display_name.is_some() {
            self.display_name.clone_from(&other.display_name);
        }
        if other.endpoint.is_some() {
            self.endpoint.clone_from(&other.endpoint);
        }
        if other.tls_policy.is_some() {
            self.tls_policy = other.tls_policy;
        }
        if let Some(scope) = &other.scope {
            match &mut self.scope {
                Some(existing) => existing.merge(scope),
                None => self.scope = Some(scope.clone()),
            }
        }
        if other.auth.is_some() {
            self.auth.clone_from(&other.auth);
        }
        if other.account_id.is_some() {
            self.account_id.clone_from(&other.account_id);
        }
        if other.enabled.is_some() {
            self.enabled = other.enabled;
        }
    }
}

impl ConnectionScope {
    fn validation_errors(&self) -> Vec<String> {
        let mut errors = Vec::new();
        let fields = [
            ("owner", self.owner.as_deref()),
            ("project_id", self.project_id.as_deref()),
            ("deployment_id", self.deployment_id.as_deref()),
        ];
        for (field, value) in fields {
            if value.is_some_and(|value| value.trim().is_empty()) {
                errors.push(format!("scope.{field} must not be empty"));
            }
        }
        match self.kind {
            ConnectionScopeKind::Personal => {
                if self
                    .owner
                    .as_deref()
                    .is_none_or(|value| value.trim().is_empty())
                {
                    errors.push("scope.owner is required for personal scope".to_string());
                }
                if self.project_id.is_some() {
                    errors.push("scope.project_id must be absent for personal scope".to_string());
                }
                if self.deployment_id.is_some() {
                    errors
                        .push("scope.deployment_id must be absent for personal scope".to_string());
                }
            }
            ConnectionScopeKind::Project => {
                if self
                    .project_id
                    .as_deref()
                    .is_none_or(|value| value.trim().is_empty())
                {
                    errors.push("scope.project_id is required for project scope".to_string());
                }
                if self.owner.is_some() {
                    errors.push("scope.owner must be absent for project scope".to_string());
                }
                if self.deployment_id.is_some() {
                    errors.push("scope.deployment_id must be absent for project scope".to_string());
                }
            }
            ConnectionScopeKind::Deployment => {
                if self
                    .deployment_id
                    .as_deref()
                    .is_none_or(|value| value.trim().is_empty())
                {
                    errors.push("scope.deployment_id is required for deployment scope".to_string());
                }
                if self.owner.is_some() {
                    errors.push("scope.owner must be absent for deployment scope".to_string());
                }
                if self.project_id.is_some() {
                    errors.push("scope.project_id must be absent for deployment scope".to_string());
                }
            }
        }
        errors
    }
}

/// Named Eggwork node profiles for fixed-target remote execution.
///
/// The daemon resolves a job's `ExecutionTarget::EggworkNode { node_id }`
/// against this table at execution time. Jobs persist only the node id;
/// endpoints and key material stay daemon/config-owned and are never written
/// into job rows, diagnostics, or audit metadata.
///
/// Client-driven targeting is a separate, administrator-owned decision:
/// `allowed_target_nodes` names the nodes a client may target, and the
/// `required_*_policy` fields are the daemon-wide posture ceiling a
/// targetable node must declare. Both default to "nothing is
/// targetable", so a daemon that never opts in refuses every remote
/// target at the host boundary.
/// Maximum bytes the remote node accepts for a memory limit (1 PiB).
///
/// Mirrors the bound the node itself validates; a value above it is a
/// configuration error rather than a silently clamped limit.
pub const MAX_REMOTE_MEMORY_BYTES: u64 = 1_125_899_906_842_624;

/// Maximum value the remote node accepts for a CPU quota limit.
///
/// The unit is *milli-percent of one CPU*, not milliseconds of CPU time:
/// `1000` means one full CPU (`100.0%`), `2000` means two CPUs (`200.0%`).
pub const MAX_REMOTE_CPU_QUOTA_MILLI_PERCENT: u64 = 1_000_000;

/// Maximum value the remote node accepts for a process/thread limit.
pub const MAX_REMOTE_PIDS: u64 = 1_000_000;

/// How strongly a remote resource limit must hold on the node.
///
/// `Required` is a hard contract: the daemon refuses to submit when the
/// node cannot enforce the limit. `BestEffort` is advisory: the node may
/// decline to apply it, and the outcome is reported truthfully as
/// *not applied* rather than being silently downgraded to *not requested*.
#[derive(Deserialize, Serialize, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RemoteLimitEnforcement {
    /// The node must enforce the limit or the submission is refused.
    #[default]
    Required,
    /// The node may apply the limit; a node that cannot says so.
    BestEffort,
}

/// One remote resource dimension: a value plus how strongly it must hold.
///
/// The unit is carried by the *field* that holds this value, never by the
/// value itself:
///
/// - `memory_bytes` — bytes of resident memory (`MemoryMax`).
/// - `cpu_quota_milli_percent` — milli-percent of one CPU's quota
///   (`CPUQuota`); this is **not** a CPU-time budget.
/// - `pids` — process/thread count (`TasksMax`).
#[derive(Deserialize, Serialize, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[serde(default)]
pub struct RemoteResourceLimit {
    /// The limit value in the dimension's own unit. Must be greater than
    /// zero; zero is a configuration error, not "unlimited".
    pub value: u64,
    /// How strongly the limit must hold. Defaults to `required`.
    pub enforcement: RemoteLimitEnforcement,
}

/// A set of remote resource limits across the three supported dimensions.
///
/// An absent dimension means the dimension is *not requested* — the node
/// applies no limit for it. This preserves the older behavior (no
/// remote limits) unless an operator configures one.
#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq, Eq)]
#[serde(default)]
pub struct RemoteResourceLimits {
    /// Resident-memory limit in bytes.
    pub memory_bytes: Option<RemoteResourceLimit>,
    /// CPU quota limit in milli-percent of one CPU.
    pub cpu_quota_milli_percent: Option<RemoteResourceLimit>,
    /// Process/thread limit.
    pub pids: Option<RemoteResourceLimit>,
}

impl RemoteResourceLimits {
    /// `true` when no dimension carries a limit.
    pub fn is_empty(&self) -> bool {
        self.memory_bytes.is_none() && self.cpu_quota_milli_percent.is_none() && self.pids.is_none()
    }

    /// Validate every configured dimension against the node's own bounds.
    pub fn validate(&self, scope: &str, errors: &mut Vec<String>) {
        for (field, limit, max) in [
            ("memory_bytes", self.memory_bytes, MAX_REMOTE_MEMORY_BYTES),
            (
                "cpu_quota_milli_percent",
                self.cpu_quota_milli_percent,
                MAX_REMOTE_CPU_QUOTA_MILLI_PERCENT,
            ),
            ("pids", self.pids, MAX_REMOTE_PIDS),
        ] {
            let Some(limit) = limit else { continue };
            if limit.value == 0 {
                errors.push(format!(
                    "{scope}.{field}: limit value must be greater than zero (zero is not 'unlimited')"
                ));
                continue;
            }
            if limit.value > max {
                errors.push(format!(
                    "{scope}.{field}: limit value exceeds the node's maximum of {max}"
                ));
            }
        }
    }

    /// Merge an overlay onto this set, one dimension at a time.
    ///
    /// A dimension present in the overlay replaces the base dimension
    /// outright, including its enforcement kind: an operator that writes
    /// `best_effort` over a `required` limit is making that dimension
    /// advisory on purpose.
    pub fn merge(&mut self, other: &RemoteResourceLimits) {
        if other.memory_bytes.is_some() {
            self.memory_bytes = other.memory_bytes;
        }
        if other.cpu_quota_milli_percent.is_some() {
            self.cpu_quota_milli_percent = other.cpu_quota_milli_percent;
        }
        if other.pids.is_some() {
            self.pids = other.pids;
        }
    }
}

/// Bounded wait-and-retry budget for a remote submission that hits node
/// contention (the node is busy) or a transient node outage.
///
/// The wait always stays on the *same* node: it never re-targets another
/// node and never falls back to local execution. A node that is draining or
/// that lacks a required capability is a policy outcome, not contention,
/// and is never waited on.
#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq, Eq)]
#[serde(default)]
pub struct EggworkRemoteRetryPolicy {
    /// How many times a retryable remote outcome may be waited on and
    /// retried. `0` disables waiting entirely.
    pub max_waits: Option<u32>,
    /// Delay before the first wait, in milliseconds.
    pub initial_backoff_ms: Option<u64>,
    /// Upper bound on a single wait, in milliseconds.
    pub max_backoff_ms: Option<u64>,
    /// Total wall-clock budget for all waits of one attempt, in
    /// milliseconds.
    pub deadline_ms: Option<u64>,
}

impl EggworkRemoteRetryPolicy {
    /// Resolved wait budget with conservative defaults.
    ///
    /// The defaults preserve prior behavior in spirit: a remote job still
    /// runs, but a momentarily busy node no longer fails the attempt
    /// outright. The budget is bounded in every dimension so a saturated
    /// node cannot produce an unbounded retry loop.
    pub fn resolve(&self) -> ResolvedRemoteRetryPolicy {
        ResolvedRemoteRetryPolicy {
            max_waits: self.max_waits.unwrap_or(DEFAULT_REMOTE_MAX_WAITS).min(16),
            initial_backoff_ms: self
                .initial_backoff_ms
                .unwrap_or(DEFAULT_REMOTE_INITIAL_BACKOFF_MS)
                .min(DEFAULT_REMOTE_MAX_BACKOFF_MS),
            max_backoff_ms: self
                .max_backoff_ms
                .unwrap_or(DEFAULT_REMOTE_MAX_BACKOFF_MS)
                .min(DEFAULT_REMOTE_MAX_BACKOFF_MS),
            deadline_ms: self
                .deadline_ms
                .unwrap_or(DEFAULT_REMOTE_RETRY_DEADLINE_MS)
                .min(DEFAULT_REMOTE_MAX_DEADLINE_MS),
        }
    }
}

/// Default number of waits a remote submission may take on contention.
pub const DEFAULT_REMOTE_MAX_WAITS: u32 = 2;
/// Default delay before the first remote wait.
pub const DEFAULT_REMOTE_INITIAL_BACKOFF_MS: u64 = 250;
/// Default upper bound on a single remote wait.
pub const DEFAULT_REMOTE_MAX_BACKOFF_MS: u64 = 5_000;
/// Default total wall-clock budget for one attempt's remote waits.
pub const DEFAULT_REMOTE_RETRY_DEADLINE_MS: u64 = 30_000;
/// Hard ceiling on the configured total wait budget.
pub const DEFAULT_REMOTE_MAX_DEADLINE_MS: u64 = 600_000;

/// A remote wait budget with every field resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedRemoteRetryPolicy {
    pub max_waits: u32,
    pub initial_backoff_ms: u64,
    pub max_backoff_ms: u64,
    pub deadline_ms: u64,
}

impl Default for ResolvedRemoteRetryPolicy {
    fn default() -> Self {
        EggworkRemoteRetryPolicy::default().resolve()
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct EggworkConfig {
    pub nodes: Option<HashMap<String, EggworkNodeProfile>>,
    /// Nodes a client may target by name.
    ///
    /// Each entry is a key of the `nodes` table above — the same
    /// identifier an `ExecutionTarget::EggworkNode { node_id }` carries.
    /// `None` (the default) means no node may be targeted: remote
    /// execution stays unreachable from the protocol until an
    /// administrator names the approved nodes here.
    pub allowed_target_nodes: Option<Vec<String>>,
    /// Minimum filesystem isolation posture a targetable node must
    /// declare in its own profile.
    ///
    /// `None` means the node's own declaration governs and no daemon
    /// ceiling applies.
    pub required_isolation_policy: Option<EggworkIsolationPolicy>,
    /// Minimum network posture a targetable node must declare in its
    /// own profile.
    ///
    /// `None` means the node's own declaration governs and no daemon
    /// ceiling applies.
    pub required_network_policy: Option<EggworkNetworkPolicy>,
    /// Bounded wait-and-retry budget for remote submissions that hit node
    /// contention or a transient node outage.
    pub remote_retry: Option<EggworkRemoteRetryPolicy>,
}

impl EggworkConfig {
    pub fn merge(&mut self, other: &EggworkConfig) {
        if let Some(ref nodes) = other.nodes {
            match self.nodes {
                Some(ref mut existing) => {
                    for (name, profile) in nodes {
                        if let Some(current) = existing.get_mut(name) {
                            current.merge(profile);
                        } else {
                            existing.insert(name.clone(), profile.clone());
                        }
                    }
                }
                None => self.nodes = Some(nodes.clone()),
            }
        }
        if other.allowed_target_nodes.is_some() {
            self.allowed_target_nodes = other.allowed_target_nodes.clone();
        }
        if other.required_isolation_policy.is_some() {
            self.required_isolation_policy = other.required_isolation_policy;
        }
        if other.required_network_policy.is_some() {
            self.required_network_policy = other.required_network_policy;
        }
        if other.remote_retry.is_some() {
            self.remote_retry = other.remote_retry.clone();
        }
    }

    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();
        if let Some(ref nodes) = self.nodes {
            validate_bound(&mut errors, "eggwork.nodes", nodes.len(), 0, 64);
            for (name, profile) in nodes {
                profile.validate(name, &mut errors);
            }
        }
        if let Some(ref allowed) = self.allowed_target_nodes {
            validate_bound(
                &mut errors,
                "eggwork.allowed_target_nodes",
                allowed.len(),
                0,
                64,
            );
            for node_id in allowed {
                if node_id.trim().is_empty() {
                    errors.push("eggwork.allowed_target_nodes: node id must not be empty".into());
                    continue;
                }
                // A target names a key of the node table. An allowlist
                // entry that names no configured node can never be
                // satisfied, so it is a configuration error rather than a
                // silently ignored line.
                if self.node(node_id).is_none() {
                    errors.push(format!(
                        "eggwork.allowed_target_nodes: '{node_id}' is not a configured [eggwork.nodes] entry"
                    ));
                }
            }
        }
        if let Some(ref retry) = self.remote_retry {
            let scope = "eggwork.remote_retry";
            if let Some(max_waits) = retry.max_waits {
                validate_bound(&mut errors, &format!("{scope}.max_waits"), max_waits, 0, 16);
            }
            for (field, value) in [
                ("initial_backoff_ms", retry.initial_backoff_ms),
                ("max_backoff_ms", retry.max_backoff_ms),
                ("deadline_ms", retry.deadline_ms),
            ] {
                if let Some(value) = value {
                    validate_bound(&mut errors, &format!("{scope}.{field}"), value, 0, 600_000);
                }
            }
            if let (Some(initial), Some(max)) = (retry.initial_backoff_ms, retry.max_backoff_ms) {
                if initial > max {
                    errors.push(format!(
                        "{scope}.initial_backoff_ms must not exceed {scope}.max_backoff_ms"
                    ));
                }
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    /// Resolved remote wait budget for this configuration.
    pub fn resolved_remote_retry(&self) -> ResolvedRemoteRetryPolicy {
        self.remote_retry
            .as_ref()
            .map(|policy| policy.resolve())
            .unwrap_or_default()
    }

    /// Resolve the profile selected by an Eggwork execution target.
    pub fn node(&self, name: &str) -> Option<&EggworkNodeProfile> {
        self.nodes.as_ref().and_then(|nodes| nodes.get(name))
    }

    /// `true` when `name` is approved for client-driven targeting.
    ///
    /// An absent allowlist approves nothing.
    pub fn allows_targeting(&self, name: &str) -> bool {
        self.allowed_target_nodes
            .as_ref()
            .is_some_and(|allowed| allowed.iter().any(|entry| entry == name))
    }
}

/// One named Eggwork node. Secret material is referenced by file path and
/// resolved at use time; the private key path is redacted from `Debug`.
#[derive(Deserialize, Serialize, Clone, Default, PartialEq)]
#[serde(default)]
pub struct EggworkNodeProfile {
    /// Canonical node id. When absent, the table key is authoritative.
    pub node_id: Option<String>,
    /// HTTPS endpoint of the node (no credentials, query, or fragment).
    pub endpoint: Option<String>,
    /// PEM file holding the CA certificate used to trust the node.
    pub ca_cert_path: Option<String>,
    /// PEM file holding the client certificate presented to the node.
    pub client_cert_path: Option<String>,
    /// PEM file holding the client private key. Never logged or serialized
    /// into diagnostics beyond this reference.
    pub client_key_path: Option<String>,
    /// Optional capability names the node must advertise before execution.
    pub required_capabilities: Option<Vec<String>>,
    /// Required filesystem isolation posture for remote execution.
    pub isolation_policy: Option<EggworkIsolationPolicy>,
    /// Required network posture for remote execution.
    pub network_policy: Option<EggworkNetworkPolicy>,
    /// Operator ceiling for the resource limits this node may be asked to
    /// enforce. Absent means "no limits configured", which preserves the
    /// older behavior of running remote work unconstrained.
    pub resource_limits: Option<RemoteResourceLimits>,
    /// Maximum number of remote executions CodeGG will admit for this node
    /// at once. Absent falls back to the controller's local process-slot
    /// budget, which preserves the effective concurrency bound that remote
    /// work had before the local/remote budgets were split.
    pub max_concurrent_executions: Option<u32>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EggworkIsolationPolicy {
    #[default]
    None,
    Required,
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EggworkNetworkPolicy {
    #[default]
    Unrestricted,
    Disabled,
}

impl std::fmt::Debug for EggworkNodeProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EggworkNodeProfile")
            .field("node_id", &self.node_id)
            .field("endpoint", &self.endpoint)
            .field("ca_cert_path", &self.ca_cert_path)
            .field("client_cert_path", &self.client_cert_path)
            .field(
                "client_key_path",
                &self.client_key_path.as_ref().map(|_| "[redacted]"),
            )
            .field("required_capabilities", &self.required_capabilities)
            .field("isolation_policy", &self.isolation_policy)
            .field("network_policy", &self.network_policy)
            .field("resource_limits", &self.resource_limits)
            .field("max_concurrent_executions", &self.max_concurrent_executions)
            .finish()
    }
}

impl EggworkNodeProfile {
    pub fn merge(&mut self, other: &EggworkNodeProfile) {
        if other.node_id.is_some() {
            self.node_id.clone_from(&other.node_id);
        }
        if other.endpoint.is_some() {
            self.endpoint.clone_from(&other.endpoint);
        }
        if other.ca_cert_path.is_some() {
            self.ca_cert_path.clone_from(&other.ca_cert_path);
        }
        if other.client_cert_path.is_some() {
            self.client_cert_path.clone_from(&other.client_cert_path);
        }
        if other.client_key_path.is_some() {
            self.client_key_path.clone_from(&other.client_key_path);
        }
        if other.required_capabilities.is_some() {
            self.required_capabilities
                .clone_from(&other.required_capabilities);
        }
        if other.isolation_policy.is_some() {
            self.isolation_policy = other.isolation_policy;
        }
        if other.network_policy.is_some() {
            self.network_policy = other.network_policy;
        }
        if let Some(ref limits) = other.resource_limits {
            match self.resource_limits {
                Some(ref mut existing) => existing.merge(limits),
                None => self.resource_limits = Some(limits.clone()),
            }
        }
        if other.max_concurrent_executions.is_some() {
            self.max_concurrent_executions = other.max_concurrent_executions;
        }
    }

    /// Effective node id: explicit field wins, otherwise the table key.
    pub fn effective_node_id<'a>(&'a self, table_key: &'a str) -> &'a str {
        self.node_id.as_deref().unwrap_or(table_key)
    }

    fn validate(&self, table_key: &str, errors: &mut Vec<String>) {
        let scope = format!("eggwork.nodes[{table_key}]");
        validate_optional_text(
            errors,
            &format!("{scope}.node_id"),
            self.node_id.as_deref(),
            128,
            false,
        );
        if let Some(ref endpoint) = self.endpoint {
            validate_https_endpoint(errors, &format!("{scope}.endpoint"), endpoint);
        }
        for (field, value) in [
            ("ca_cert_path", self.ca_cert_path.as_deref()),
            ("client_cert_path", self.client_cert_path.as_deref()),
            ("client_key_path", self.client_key_path.as_deref()),
        ] {
            validate_optional_text(errors, &format!("{scope}.{field}"), value, 1024, true);
            if let Some(path) = value {
                if path.contains('\0') {
                    errors.push(format!("{scope}.{field} cannot contain NUL"));
                }
            }
        }
        validate_string_list(
            errors,
            &format!("{scope}.required_capabilities"),
            &self.required_capabilities,
            64,
        );
        if let Some(ref limits) = self.resource_limits {
            limits.validate(&format!("{scope}.resource_limits"), errors);
        }
        if let Some(max_concurrent) = self.max_concurrent_executions {
            validate_bound(
                errors,
                &format!("{scope}.max_concurrent_executions"),
                max_concurrent,
                1,
                4096,
            );
        }
    }
}

/// Endpoint metadata must be a bare HTTPS URL: no credentials, query, or
/// fragment. Mirrors the provider-connection endpoint policy without taking
/// a URL-parser dependency.
fn validate_https_endpoint(errors: &mut Vec<String>, name: &str, endpoint: &str) {
    if endpoint.is_empty() {
        errors.push(format!("{name} cannot be empty"));
        return;
    }
    if endpoint.len() > 1024 {
        errors.push(format!("{name} exceeds maximum length of 1024 bytes"));
        return;
    }
    if endpoint.chars().any(char::is_control) {
        errors.push(format!("{name} cannot contain NUL or control characters"));
        return;
    }
    let rest = match endpoint.strip_prefix("https://") {
        Some(rest) => rest,
        None => {
            errors.push(format!("{name} must use the https scheme"));
            return;
        }
    };
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() {
        errors.push(format!("{name} must include a host"));
        return;
    }
    if authority.contains('@') {
        errors.push(format!("{name} must not embed credentials"));
    }
    if rest.contains('?') || rest.contains('#') {
        errors.push(format!("{name} must not carry a query or fragment"));
    }
}

/// Configuration for the context ledger and artifact projection system.
#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct ContextConfig {
    /// Enable the artifact store for persisting tool outputs.
    pub artifact_store: Option<bool>,
    /// Enable tool output projection (compression before model sees it).
    pub project_tool_outputs: Option<bool>,
    /// Maximum tokens for successful tool output before summarization.
    pub max_success_tokens: Option<usize>,
    /// Maximum tokens for failed tool output before summarization.
    pub max_failure_tokens: Option<usize>,
    /// Preserve full tool output in debug logs even when projected.
    pub lossless_debug: Option<bool>,
}

/// Configuration for the cache-aware context packer.
#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct ContextPackerConfig {
    pub enabled: Option<bool>,
    pub observe_only: Option<bool>,
    pub stable_prefix: Option<bool>,
    pub max_stable_prefix_tokens: Option<usize>,
    pub max_volatile_tokens: Option<usize>,
    pub log_diagnostics: Option<bool>,
}

/// Gated active context policy modes. Defaults to Observe (no mutation).
/// Rollout: observe (diagnostics only) -> warn (logs decisions without change) -> tool_palette_reduce (first active use).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ContextPolicyMode {
    #[default]
    Observe,
    Warn,
    ToolPaletteReduce,
}

/// Volatile-tail compaction policy mode. Defaults to Observe (no mutation).
/// Rollout: observe (diagnostics only) -> warn (logs decisions without change) -> compact (apply tombstone replacements).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VolatileTailPolicyMode {
    #[default]
    Observe,
    Warn,
    Compact,
}

/// Configuration for gated active context policies.
/// First supported policy: deterministic tool-palette reduction driven by EffectiveCostAnalysis (ReviewToolPalette).
/// Second supported policy: volatile-tail compaction for late-context pressure relief.
/// All active behavior is disabled unless explicitly enabled with mode=tool_palette_reduce.
#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct ContextPolicyConfig {
    /// Master enable for the policy layer. When false (default), policy decisions are Noop regardless of mode.
    pub enabled: Option<bool>,
    /// Policy mode controlling behavior: observe (log only), warn (warn on would-reduce), tool_palette_reduce (apply reductions to request.tools only).
    pub mode: Option<ContextPolicyMode>,
    /// Minimum number of cache observations (per-model ContextCacheStats entries) required before active reduction decisions.
    pub min_cache_observations: Option<usize>,
    /// If true, consider ReviewToolPalette recommendations from EffectiveCostAnalysis as a trigger for warn/reduce.
    pub review_tool_palette_threshold: Option<bool>,
    /// Hard cap on tool definitions sent to the provider when reduction is active. Required tools may cause overflow (logged, not truncated).
    pub max_tool_definitions: Option<usize>,
    /// Tool names that must always be kept if present in the filtered palette (e.g. context_read, tool_search, todowrite).
    pub always_include_tools: Option<Vec<String>>,
    /// Tool names that must never be removed by the reducer (even if not in always_include).
    pub never_reduce_tools: Option<Vec<String>>,
    /// Emit structured policy decision logs (info for decisions, debug for selected/omitted names).
    pub log_policy_decisions: Option<bool>,

    // --- Volatile-tail compaction fields ---
    /// Enable volatile-tail compaction. When false (default), no tail compaction occurs.
    pub volatile_tail_compaction: Option<bool>,
    /// Volatile-tail policy mode: observe (diagnostics only), warn (dry-run logs), compact (apply tombstone replacements).
    pub volatile_tail_mode: Option<VolatileTailPolicyMode>,
    /// Minimum total volatile-tail candidate tokens required before compaction is considered.
    pub min_volatile_tokens_for_compaction: Option<usize>,
    /// Number of recent transcript messages to preserve from compaction (always kept untouched).
    pub preserve_recent_messages: Option<usize>,
    /// Maximum tokens to compact in a single volatile-tail pass.
    pub max_compacted_tail_tokens: Option<usize>,
    /// When true, volatile-tail compaction only fires when EffectiveCostAction::CompactVolatileTailFirst is the recommended action.
    pub require_effective_cost_signal: Option<bool>,
    /// When true, only compact tool-result messages in the first pass (skip user/assistant messages).
    pub compact_tool_results_only_first: Option<bool>,
}

impl ContextPolicyConfig {
    pub fn enabled(&self) -> bool {
        self.enabled.unwrap_or(false)
    }
    pub fn mode(&self) -> ContextPolicyMode {
        self.mode.unwrap_or_default()
    }
    pub fn min_cache_observations(&self) -> usize {
        self.min_cache_observations.unwrap_or(3)
    }
    pub fn review_tool_palette_threshold(&self) -> bool {
        self.review_tool_palette_threshold.unwrap_or(true)
    }
    pub fn max_tool_definitions(&self) -> usize {
        self.max_tool_definitions.unwrap_or(24)
    }
    pub fn always_include_tools(&self) -> Vec<String> {
        self.always_include_tools.clone().unwrap_or_else(|| {
            vec![
                "context_read".into(),
                "tool_search".into(),
                "todowrite".into(),
            ]
        })
    }
    pub fn never_reduce_tools(&self) -> Vec<String> {
        self.never_reduce_tools.clone().unwrap_or_default()
    }
    pub fn log_policy_decisions(&self) -> bool {
        self.log_policy_decisions.unwrap_or(true)
    }

    // --- Volatile-tail compaction accessors ---

    pub fn volatile_tail_compaction(&self) -> bool {
        self.volatile_tail_compaction.unwrap_or(false)
    }
    pub fn volatile_tail_mode(&self) -> VolatileTailPolicyMode {
        self.volatile_tail_mode.unwrap_or_default()
    }
    pub fn min_volatile_tokens_for_compaction(&self) -> usize {
        self.min_volatile_tokens_for_compaction.unwrap_or(12000)
    }
    pub fn preserve_recent_messages(&self) -> usize {
        self.preserve_recent_messages.unwrap_or(12)
    }
    pub fn max_compacted_tail_tokens(&self) -> usize {
        self.max_compacted_tail_tokens.unwrap_or(8000)
    }
    pub fn require_effective_cost_signal(&self) -> bool {
        self.require_effective_cost_signal.unwrap_or(true)
    }
    pub fn compact_tool_results_only_first(&self) -> bool {
        self.compact_tool_results_only_first.unwrap_or(true)
    }
}

/// Web search/fetch backend configuration.
///
/// Output caps apply to both the full telemetry envelope and the compact
/// `detail:"summary"` / `compact:true` projection (canonical_name/path/
/// description only, mirroring `tool_search` detail). `include_local`
/// selects eggsearch local retrieval against the daemon-authorized root;
/// when no authorized root is bound the wrapper falls back to the
/// invocation workspace_root with a typed reason, otherwise use
/// list/glob on a local checkout.
#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct SearchConfig {
    /// Which backend to use.
    pub backend: Option<SearchBackendConfig>,
    /// Whether to expose raw `mcp__eggsearch__*` tools to the model.
    pub expose_raw_mcp_tools: Option<bool>,
    /// Output cap for `websearch` results, in characters.
    pub max_search_output_chars: Option<usize>,
    /// Output cap for `webfetch` results, in characters.
    pub max_fetch_output_chars: Option<usize>,
    /// Output cap for repo search/fetch/map results, in characters.
    pub max_repo_output_chars: Option<usize>,
    /// Output cap for security search results, in characters.
    pub max_security_output_chars: Option<usize>,
    /// Output cap for research search results, in characters.
    pub max_research_output_chars: Option<usize>,
    /// Output cap for batch fetch results, in characters.
    pub max_batch_output_chars: Option<usize>,
    /// Output cap for evidence bundle results, in characters.
    pub max_evidence_output_chars: Option<usize>,
    /// Output cap for repo_search results, in characters.
    /// Falls back to `max_repo_output_chars` when unset.
    pub max_repo_search_output_chars: Option<usize>,
    /// Output cap for repo_fetch results, in characters.
    /// Falls back to `max_repo_output_chars` when unset.
    pub max_repo_fetch_output_chars: Option<usize>,
    /// Output cap for repo_map results, in characters.
    /// Falls back to `max_repo_output_chars` when unset.
    pub max_repo_map_output_chars: Option<usize>,
    /// Eggsearch-specific configuration.
    pub eggsearch: Option<EggsearchConfig>,
}

impl SearchConfig {
    pub fn backend(&self) -> SearchBackendConfig {
        self.backend.unwrap_or(SearchBackendConfig::Eggsearch)
    }

    pub fn expose_raw_mcp_tools(&self) -> bool {
        self.expose_raw_mcp_tools.unwrap_or(false)
    }

    pub fn max_search_output_chars(&self) -> usize {
        self.max_search_output_chars.unwrap_or(12_000)
    }

    pub fn max_fetch_output_chars(&self) -> usize {
        self.max_fetch_output_chars.unwrap_or(20_000)
    }

    pub fn max_repo_output_chars(&self) -> usize {
        self.max_repo_output_chars.unwrap_or(15_000)
    }

    pub fn max_security_output_chars(&self) -> usize {
        self.max_security_output_chars.unwrap_or(10_000)
    }

    pub fn max_research_output_chars(&self) -> usize {
        self.max_research_output_chars.unwrap_or(15_000)
    }

    pub fn max_batch_output_chars(&self) -> usize {
        self.max_batch_output_chars.unwrap_or(50_000)
    }

    pub fn max_evidence_output_chars(&self) -> usize {
        self.max_evidence_output_chars.unwrap_or(100_000)
    }

    pub fn max_repo_search_output_chars(&self) -> usize {
        self.max_repo_search_output_chars
            .unwrap_or_else(|| self.max_repo_output_chars())
    }

    pub fn max_repo_fetch_output_chars(&self) -> usize {
        self.max_repo_fetch_output_chars
            .unwrap_or_else(|| self.max_repo_output_chars())
    }

    pub fn max_repo_map_output_chars(&self) -> usize {
        self.max_repo_map_output_chars
            .unwrap_or_else(|| self.max_repo_output_chars())
    }
}

#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SearchBackendConfig {
    /// Use the external eggsearch MCP server.
    Eggsearch,
    /// Disable web search/fetch entirely.
    Disabled,
}

impl<'de> Deserialize<'de> for SearchBackendConfig {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        match value.as_str() {
            "eggsearch" => Ok(Self::Eggsearch),
            "disabled" => Ok(Self::Disabled),
            "builtin" => Err(serde::de::Error::custom(
                "search.backend = \"builtin\" was removed; configure the managed or explicit eggsearch sidecar, or set search.backend = \"disabled\"",
            )),
            _ => Err(serde::de::Error::custom(format!(
                "unknown search.backend {value:?}; expected \"eggsearch\" or \"disabled\""
            ))),
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct EggsearchConfig {
    pub enabled: Option<bool>,
    pub server_name: Option<String>,
    pub command: Option<String>,
    pub args: Option<Vec<String>>,
    pub timeout_ms: Option<u64>,
    pub repo_timeout_ms: Option<u64>,
    pub security_timeout_ms: Option<u64>,
    pub research_timeout_ms: Option<u64>,
    pub batch_fetch_timeout_ms: Option<u64>,
    pub provider_status_timeout_ms: Option<u64>,
    pub env: Option<HashMap<String, String>>,
}

/// Categorizes tool types for timeout lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolTimeoutKind {
    /// Default timeout for web_search, web_fetch, repo_search, repo_fetch, repo_map.
    Default,
    /// Timeout for security_search.
    Security,
    /// Timeout for research_search.
    Research,
    /// Timeout for batch_fetch.
    BatchFetch,
    /// Timeout for provider_status (best-effort diagnostic).
    ProviderStatus,
}

impl EggsearchConfig {
    pub fn server_name(&self) -> &str {
        self.server_name.as_deref().unwrap_or("eggsearch")
    }

    pub fn command(&self) -> &str {
        self.command.as_deref().unwrap_or("eggsearch")
    }

    /// `true` only when `[search.eggsearch].command` was explicitly set.
    ///
    /// The runtime uses this to distinguish an advanced user override from
    /// the managed default. `command()` alone cannot make that distinction
    /// because it returns the legacy `"eggsearch"` fallback when the field
    /// is absent; callers that need the managed `codegg-eggsearch` sibling
    /// must check this first.
    pub fn has_explicit_command(&self) -> bool {
        self.command.as_ref().is_some_and(|c| !c.trim().is_empty())
    }

    /// Explicit override command, if any. Returns `None` when the field is
    /// absent or blank so blank values fall through to managed resolution
    /// rather than spawning an empty command.
    pub fn explicit_command(&self) -> Option<&str> {
        self.command
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
    }

    pub fn args(&self) -> Vec<String> {
        self.args
            .clone()
            .unwrap_or_else(|| vec!["mcp".to_string(), "stdio".to_string()])
    }

    pub fn timeout_ms(&self) -> u64 {
        self.timeout_ms.unwrap_or(60_000)
    }

    /// Return the timeout in milliseconds for the given tool kind.
    /// Falls back to the base `timeout_ms` when the specific field is unset.
    pub fn timeout_ms_for(&self, kind: ToolTimeoutKind) -> u64 {
        match kind {
            ToolTimeoutKind::Default => self.timeout_ms(),
            ToolTimeoutKind::Security => self.security_timeout_ms.unwrap_or(self.timeout_ms()),
            ToolTimeoutKind::Research => self.research_timeout_ms.unwrap_or(self.timeout_ms()),
            ToolTimeoutKind::BatchFetch => self.batch_fetch_timeout_ms.unwrap_or(self.timeout_ms()),
            ToolTimeoutKind::ProviderStatus => self.provider_status_timeout_ms.unwrap_or(15_000),
        }
    }

    pub fn env(&self) -> HashMap<String, String> {
        self.env.clone().unwrap_or_default()
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct SnapshotConfig {
    pub max_files: usize,
    pub max_file_bytes: u64,
    pub max_total_bytes: u64,
}

impl Default for SnapshotConfig {
    fn default() -> Self {
        Self {
            max_files: 5_000,
            max_file_bytes: 1_000_000,
            max_total_bytes: 20_000_000,
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct HookConfigEntry {
    pub event: String,
    #[serde(flatten)]
    pub hook: HookConfig,
}

impl Default for HookConfigEntry {
    fn default() -> Self {
        Self {
            event: "pre_tool_execute".to_string(),
            hook: HookConfig::ShellCommand {
                command: "echo 'default hook'".to_string(),
                timeout_secs: None,
            },
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HookConfig {
    ShellCommand {
        command: String,
        #[serde(default)]
        timeout_secs: Option<u64>,
    },
    #[deprecated(note = "InlineScript is not implemented. Use ShellCommand instead.")]
    InlineScript {
        script: String,
        #[serde(default)]
        timeout_secs: Option<u64>,
    },
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct ServerConfig {
    pub port: Option<u16>,
    pub hostname: Option<String>,
    pub token: Option<String>,
    pub mdns: Option<bool>,
    pub mdns_domain: Option<String>,
    pub cors: Option<Vec<String>>,
    pub cors_origins: Option<Vec<String>>,
    pub tool_timeout_seconds: Option<u64>,
    pub max_parallel_tools: Option<usize>,
}

impl ServerConfig {
    pub fn merge(&mut self, other: &ServerConfig) {
        if other.port.is_some() {
            self.port.clone_from(&other.port);
        }
        if other.hostname.is_some() {
            self.hostname.clone_from(&other.hostname);
        }
        if other.token.is_some() {
            self.token.clone_from(&other.token);
        }
        if other.mdns.is_some() {
            self.mdns.clone_from(&other.mdns);
        }
        if other.mdns_domain.is_some() {
            self.mdns_domain.clone_from(&other.mdns_domain);
        }
        if other.cors.is_some() {
            self.cors.clone_from(&other.cors);
        }
        if other.cors_origins.is_some() {
            self.cors_origins.clone_from(&other.cors_origins);
        }
        if other.tool_timeout_seconds.is_some() {
            self.tool_timeout_seconds
                .clone_from(&other.tool_timeout_seconds);
        }
        if other.max_parallel_tools.is_some() {
            self.max_parallel_tools
                .clone_from(&other.max_parallel_tools);
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct ProviderConfig {
    pub api_key: Option<String>,
    pub encrypted_api_key: Option<String>,
    pub encrypted: Option<bool>,
    pub base_url: Option<String>,
    pub enterprise_url: Option<String>,
    pub set_cache_key: Option<bool>,
    pub timeout: Option<ProviderTimeout>,
    pub whitelist: Option<Vec<String>>,
    pub blacklist: Option<Vec<String>>,
    pub models: Option<HashMap<String, ModelConfig>>,
    pub options: Option<HashMap<String, serde_json::Value>>,
    /// New typed auth descriptor. When present, takes precedence over
    /// `api_key` / `encrypted_api_key` during credential resolution.
    pub auth: Option<AuthConfig>,
    /// Optional account id used to disambiguate multiple accounts in the
    /// user-level credential store.
    pub account_id: Option<String>,
}

impl ProviderConfig {
    pub fn api_key(&self, prefix: &str) -> Option<String> {
        let env_key = format!("{}_API_KEY", prefix.to_uppercase().replace('-', "_"));
        if let Ok(env_val) = std::env::var(&env_key) {
            return Some(env_val);
        }

        if let Some(ref api_key) = self.api_key {
            return Some(api_key.clone());
        }

        // Encrypted key decryption is delegated to the root crate's crypto module.
        // The config crate does not own the crypto primitives.

        None
    }

    pub fn merge(&mut self, other: &ProviderConfig) {
        if other.api_key.is_some() {
            self.api_key.clone_from(&other.api_key);
        }
        if other.encrypted_api_key.is_some() {
            self.encrypted_api_key.clone_from(&other.encrypted_api_key);
        }
        if other.encrypted.is_some() {
            self.encrypted.clone_from(&other.encrypted);
        }
        if other.base_url.is_some() {
            self.base_url.clone_from(&other.base_url);
        }
        if other.enterprise_url.is_some() {
            self.enterprise_url.clone_from(&other.enterprise_url);
        }
        if other.set_cache_key.is_some() {
            self.set_cache_key.clone_from(&other.set_cache_key);
        }
        if other.timeout.is_some() {
            self.timeout.clone_from(&other.timeout);
        }
        if other.whitelist.is_some() {
            self.whitelist.clone_from(&other.whitelist);
        }
        if other.blacklist.is_some() {
            self.blacklist.clone_from(&other.blacklist);
        }
        if other.models.is_some() {
            self.models.clone_from(&other.models);
        }
        if other.options.is_some() {
            self.options.clone_from(&other.options);
        }
        if other.auth.is_some() {
            self.auth.clone_from(&other.auth);
        }
        if other.account_id.is_some() {
            self.account_id.clone_from(&other.account_id);
        }
    }
}

/// Default setup (response headers) inactivity bound in milliseconds.
pub const DEFAULT_PROVIDER_SETUP_TIMEOUT_MS: u64 = 1_800_000;
/// Default first-event inactivity bound in milliseconds.
pub const DEFAULT_PROVIDER_FIRST_EVENT_TIMEOUT_MS: u64 = 1_800_000;
/// Default inter-event stream inactivity bound in milliseconds.
pub const DEFAULT_PROVIDER_IDLE_TIMEOUT_MS: u64 = 1_800_000;
/// Default total attempts for one provider inference request, including the first.
pub const DEFAULT_PROVIDER_RETRY_ATTEMPTS: u8 = 3;
/// Hard ceiling for configured provider retry attempts.
pub const MAX_PROVIDER_RETRY_ATTEMPTS: u8 = 8;

/// Configurable per-provider inference inactivity bounds.
///
/// Every bound is optional and defaults to the value above. No field accepts a
/// total request deadline; `deny_unknown_fields` rejects a key such as
/// `total_ms` instead of silently ignoring it.
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct ProviderTimeoutPhases {
    /// Setup (response headers) inactivity bound in milliseconds.
    pub setup_ms: Option<u64>,
    /// First streamed event inactivity bound in milliseconds.
    pub first_event_ms: Option<u64>,
    /// Inter-event stream inactivity bound in milliseconds.
    pub idle_ms: Option<u64>,
    /// Total attempts including the first, bounded by the retry-chain ceiling.
    pub retry_attempts: Option<u8>,
}

impl Default for ProviderTimeoutPhases {
    fn default() -> Self {
        Self {
            setup_ms: Some(DEFAULT_PROVIDER_SETUP_TIMEOUT_MS),
            first_event_ms: Some(DEFAULT_PROVIDER_FIRST_EVENT_TIMEOUT_MS),
            idle_ms: Some(DEFAULT_PROVIDER_IDLE_TIMEOUT_MS),
            retry_attempts: Some(DEFAULT_PROVIDER_RETRY_ATTEMPTS),
        }
    }
}

/// Fully resolved provider inference bounds. `None` means that phase has no
/// inactivity bound (disabled); retries remain attempt-bounded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedProviderTimeout {
    pub setup: Option<Duration>,
    pub first_event: Option<Duration>,
    pub idle: Option<Duration>,
    pub retry_attempts: u8,
}

impl Default for ResolvedProviderTimeout {
    fn default() -> Self {
        Self {
            setup: Some(Duration::from_millis(DEFAULT_PROVIDER_SETUP_TIMEOUT_MS)),
            first_event: Some(Duration::from_millis(
                DEFAULT_PROVIDER_FIRST_EVENT_TIMEOUT_MS,
            )),
            idle: Some(Duration::from_millis(DEFAULT_PROVIDER_IDLE_TIMEOUT_MS)),
            retry_attempts: DEFAULT_PROVIDER_RETRY_ATTEMPTS,
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(untagged)]
pub enum ProviderTimeout {
    /// Legacy shape: one inactivity bound in milliseconds for setup,
    /// first-event and inter-event waits. It is not a total deadline.
    Ms(u64),
    /// `true` disables all inactivity bounds; `false` selects defaults.
    Disabled(bool),
    /// Phase-specific inactivity bounds.
    Phases(ProviderTimeoutPhases),
}

impl Default for ProviderTimeout {
    fn default() -> Self {
        ProviderTimeout::Phases(ProviderTimeoutPhases::default())
    }
}

impl ProviderTimeout {
    /// Resolve configured bounds, applying long defaults for omitted fields.
    /// No value maps to a total wall-clock deadline.
    pub fn resolve(&self) -> ResolvedProviderTimeout {
        match self {
            Self::Ms(ms) => {
                let bound = Some(Duration::from_millis(*ms));
                ResolvedProviderTimeout {
                    setup: bound,
                    first_event: bound,
                    idle: bound,
                    retry_attempts: DEFAULT_PROVIDER_RETRY_ATTEMPTS,
                }
            }
            Self::Disabled(true) => ResolvedProviderTimeout {
                setup: None,
                first_event: None,
                idle: None,
                retry_attempts: DEFAULT_PROVIDER_RETRY_ATTEMPTS,
            },
            Self::Disabled(false) => ResolvedProviderTimeout::default(),
            Self::Phases(phases) => ResolvedProviderTimeout {
                setup: Some(Duration::from_millis(
                    phases.setup_ms.unwrap_or(DEFAULT_PROVIDER_SETUP_TIMEOUT_MS),
                )),
                first_event: Some(Duration::from_millis(
                    phases
                        .first_event_ms
                        .unwrap_or(DEFAULT_PROVIDER_FIRST_EVENT_TIMEOUT_MS),
                )),
                idle: Some(Duration::from_millis(
                    phases.idle_ms.unwrap_or(DEFAULT_PROVIDER_IDLE_TIMEOUT_MS),
                )),
                retry_attempts: phases
                    .retry_attempts
                    .unwrap_or(DEFAULT_PROVIDER_RETRY_ATTEMPTS)
                    .clamp(1, MAX_PROVIDER_RETRY_ATTEMPTS),
            },
        }
    }

    /// Validate configured bounds. Every bound must be positive; no field
    /// represents a total deadline.
    pub fn validate(&self) -> Vec<String> {
        let mut errors = Vec::new();
        match self {
            Self::Ms(ms) => {
                if *ms == 0 {
                    errors.push("timeout must be positive".to_string());
                }
            }
            Self::Disabled(_) => {}
            Self::Phases(phases) => {
                for (name, value) in [
                    ("setup_ms", phases.setup_ms),
                    ("first_event_ms", phases.first_event_ms),
                    ("idle_ms", phases.idle_ms),
                ] {
                    if value == Some(0) {
                        errors.push(format!("{name} must be positive"));
                    }
                }
                if let Some(attempts) = phases.retry_attempts {
                    if attempts == 0 {
                        errors.push("retry_attempts must be positive".to_string());
                    } else if attempts > MAX_PROVIDER_RETRY_ATTEMPTS {
                        errors.push(format!(
                            "retry_attempts must be at most {MAX_PROVIDER_RETRY_ATTEMPTS}"
                        ));
                    }
                }
            }
        }
        errors
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq, Eq)]
#[serde(default)]
pub struct ModelCapabilitiesConfig {
    pub image: Option<bool>,
    pub audio: Option<bool>,
    pub video: Option<bool>,
    pub document: Option<bool>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct ModelConfig {
    pub name: Option<String>,
    pub variants: Option<HashMap<String, ModelVariant>>,
    pub capabilities: Option<ModelCapabilitiesConfig>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct ModelVariant {
    pub disabled: Option<bool>,
    pub thinking_budget: Option<usize>,
    pub reasoning_effort: Option<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct AgentConfig {
    pub name: Option<String>,
    pub role: Option<String>,
    pub model: Option<String>,
    pub fallback_model: Option<String>,
    pub variant: Option<String>,
    pub mode: Option<String>,
    pub temperature: Option<f64>,
    pub top_p: Option<f64>,
    pub prompt: Option<String>,
    pub prompt_file: Option<String>,
    pub description: Option<String>,
    pub color: Option<String>,
    pub steps: Option<u32>,
    pub hidden: Option<bool>,
    pub selectable: Option<bool>,
    pub subagent: Option<bool>,
    pub default: Option<bool>,
    pub disable: Option<bool>,
    pub permission: Option<HashMap<String, PermissionRule>>,
    pub tools: Option<HashMap<String, bool>>,
    pub options: Option<HashMap<String, serde_json::Value>>,
    pub runtime_kind: Option<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(untagged)]
pub enum PermissionRule {
    Action(String),
    Object(HashMap<String, String>),
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct McpEntry {
    #[serde(flatten)]
    pub inner: Option<McpServerConfig>,
    pub enabled: Option<bool>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct McpServerConfig {
    #[serde(rename = "type")]
    pub server_type: Option<String>,
    pub command: Option<String>,
    pub args: Option<Vec<String>>,
    pub env: Option<HashMap<String, String>>,
    pub environment: Option<HashMap<String, String>>,
    pub url: Option<String>,
    pub headers: Option<HashMap<String, String>>,
    pub transport: Option<String>,
    pub timeout: Option<u64>,
    pub oauth: Option<McpOAuthConfig>,
    pub reconnect: Option<McpReconnectConfig>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct McpReconnectConfig {
    pub enabled: Option<bool>,
    pub max_retries: Option<u64>,
    pub base_delay_secs: Option<u64>,
    pub max_delay_secs: Option<u64>,
    pub heartbeat_interval_secs: Option<u64>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct McpOAuthConfig {
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
    pub scope: Option<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct PermissionConfig {
    pub default: Option<String>,
    pub read: Option<PermissionRule>,
    pub edit: Option<PermissionRule>,
    pub glob: Option<PermissionRule>,
    pub grep: Option<PermissionRule>,
    pub list: Option<PermissionRule>,
    pub bash: Option<PermissionRule>,
    pub bash_allow_patterns: Option<Vec<String>>,
    /// Best-effort invocation-text denials. This cannot contain equivalent
    /// behavior expressed through another command or tool.
    pub bash_deny_patterns: Option<Vec<String>>,
    /// Extra shell patterns that escalate to an approval prompt.
    ///
    /// Additive to built-in risk signals such as pipe-to-shell, raw block
    /// device redirects, system-path writes, and catastrophic command shapes.
    /// This is a review signal, not an execution boundary.
    pub bash_ask_patterns: Option<Vec<String>>,
    pub allow_all_bash: Option<bool>,
    pub task: Option<PermissionRule>,
    pub todowrite: Option<String>,
    pub question: Option<String>,
    pub webfetch: Option<String>,
    pub websearch: Option<String>,
    pub codesearch: Option<String>,
    pub lsp: Option<PermissionRule>,
    pub doom_loop: Option<String>,
    pub skill: Option<PermissionRule>,
    pub tools: Option<HashMap<String, String>>,
    pub paths: Option<Vec<String>>,
    pub doomloop_threshold: Option<usize>,
    pub sandbox_mode: Option<String>,
    /// Seconds to wait for a human decision on an approval request before
    /// denying it. Omit (the default) to wait indefinitely.
    ///
    /// Absent means the request stays pending — with its dialog up and the
    /// turn parked — until the user answers. Set this only if unattended
    /// runs must fail closed on their own; the turn is denied with
    /// `timeout_deny`, which is deliberately distinct from a user deny.
    pub approval_timeout_secs: Option<u64>,
}

/// Automatic approval reviewer preferences.
///
/// All fields are optional and bounded. This config selects the fast/cheap
/// reviewer model and its safety bounds; it never grants authority, changes
/// the sandbox profile, or overrides a deterministic deny. Absent config
/// means the reviewer is unavailable and `Automatic` defers to the human.
#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct ApprovalReviewerConfig {
    /// Preferred reviewer model id (for example `"openai/gpt-4o-mini"` or a
    /// bare model id resolved against the primary provider). When `None`,
    /// the reviewer is unavailable and Automatic defers to the human.
    pub model: Option<String>,
    /// Maximum read-only investigation calls per review. Default 2, hard
    /// cap 3 (values above 3 are clamped).
    pub max_investigation_calls: Option<usize>,
    /// Reviewer deadline in milliseconds. Default 30_000, clamped to
    /// 1_000..=120_000.
    pub deadline_ms: Option<u64>,
    /// Maximum reviewer output characters collected from the provider
    /// stream. Default 4000, clamped to 512..=16_384.
    pub max_output_chars: Option<usize>,
    /// When `true`, reviewer unavailability/malformed/timeout maps to an
    /// explicit deny (headless/noninteractive operation). When `false`
    /// (default), it maps to `DeferUser` (interactive human fallback).
    pub headless_deny: Option<bool>,
    /// Equivalent-denial backstop: after this many denials of the same
    /// normalized action, stop re-invoking the reviewer and defer/deny.
    /// Default 3, clamped to 1..=10.
    pub max_equivalent_denials: Option<usize>,
}

impl ApprovalReviewerConfig {
    pub fn resolved_max_investigation_calls(&self) -> usize {
        self.max_investigation_calls.unwrap_or(2).min(3)
    }

    pub fn resolved_deadline_ms(&self) -> u64 {
        self.deadline_ms.unwrap_or(30_000).clamp(1_000, 120_000)
    }

    pub fn resolved_max_output_chars(&self) -> usize {
        self.max_output_chars.unwrap_or(4_000).clamp(512, 16_384)
    }

    pub fn resolved_headless_deny(&self) -> bool {
        self.headless_deny.unwrap_or(false)
    }

    pub fn resolved_max_equivalent_denials(&self) -> usize {
        self.max_equivalent_denials.unwrap_or(3).clamp(1, 10)
    }

    /// Bounded model id, if configured. Empty/oversize values are treated
    /// as absent (reviewer unavailable) rather than failing config load.
    pub fn resolved_model(&self) -> Option<String> {
        self.model.as_ref().and_then(|m| {
            let trimmed = m.trim().to_owned();
            if trimmed.is_empty() || trimmed.len() > 256 || trimmed.contains('\0') {
                None
            } else {
                Some(trimmed)
            }
        })
    }
    /// Merge a later config layer into this one: every top-level field
    /// that is set in `other` wins. Nested blocks are replaced wholesale
    /// (a block you specify overrides the whole block, it does not
    /// merge key-by-key with the layer beneath it).
    pub fn merge(&mut self, other: &Self) {
        if other.model.is_some() {
            self.model.clone_from(&other.model);
        }
        if other.max_investigation_calls.is_some() {
            self.max_investigation_calls
                .clone_from(&other.max_investigation_calls);
        }
        if other.deadline_ms.is_some() {
            self.deadline_ms.clone_from(&other.deadline_ms);
        }
        if other.max_output_chars.is_some() {
            self.max_output_chars.clone_from(&other.max_output_chars);
        }
        if other.headless_deny.is_some() {
            self.headless_deny.clone_from(&other.headless_deny);
        }
        if other.max_equivalent_denials.is_some() {
            self.max_equivalent_denials
                .clone_from(&other.max_equivalent_denials);
        }
    }
}

/// Configuration for one bounded second-model consultation.
///
/// This section is intentionally separate from the local `tool_advisor`, which
/// only ranks tool exposure. Missing `model` keeps consultation off.
#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct AdvisorConfig {
    /// `provider/model`, or a bare id resolved only against the turn provider.
    pub model: Option<String>,
    /// Deadline in milliseconds (default 300_000, clamp 30_000..=300_000).
    pub deadline_ms: Option<u64>,
    /// Advice character cap (default 6_000, clamp 1_000..=16_384).
    pub max_output_chars: Option<usize>,
    /// Provider-scoped reasoning effort selection.
    pub reasoning_effort: Option<String>,
    /// Reasoning token budget selection.
    pub thinking_budget: Option<usize>,
}

impl AdvisorConfig {
    pub fn resolved_model(&self) -> Option<String> {
        self.model.as_ref().and_then(|model| {
            let model = model.trim();
            (!model.is_empty() && model.len() <= 256 && !model.contains('\0'))
                .then(|| model.to_owned())
        })
    }

    pub fn resolved_deadline_ms(&self) -> u64 {
        self.deadline_ms.unwrap_or(300_000).clamp(30_000, 300_000)
    }

    pub fn resolved_max_output_chars(&self) -> usize {
        self.max_output_chars.unwrap_or(6_000).clamp(1_000, 16_384)
    }

    /// Merge non-absent fields from a later config layer.
    pub fn merge(&mut self, other: &Self) {
        if other.model.is_some() {
            self.model.clone_from(&other.model);
        }
        if other.deadline_ms.is_some() {
            self.deadline_ms = other.deadline_ms;
        }
        if other.max_output_chars.is_some() {
            self.max_output_chars = other.max_output_chars;
        }
        if other.reasoning_effort.is_some() {
            self.reasoning_effort.clone_from(&other.reasoning_effort);
        }
        if other.thinking_budget.is_some() {
            self.thinking_budget = other.thinking_budget;
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CompactionModeConfig {
    Programmatic,
    Agent,
    Hybrid,
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CompactionPolicyConfig {
    Conservative,
    Balanced,
    Cheap,
    Emergency,
    LosslessDebug,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct CompactionConfig {
    pub enabled: Option<bool>,
    pub auto: Option<bool>,
    pub mode: Option<CompactionModeConfig>,
    pub policy: Option<CompactionPolicyConfig>,
    pub prune: Option<bool>,
    pub max_tokens: Option<usize>,
    pub threshold: Option<f64>,
    pub reserved: Option<usize>,
    pub summarize_model: Option<String>,
    pub model: Option<String>,
    pub max_tool_output_tokens: Option<usize>,
    pub max_summary_tokens: Option<usize>,
    pub max_events: Option<usize>,
    pub keep_recent_messages: Option<usize>,
    pub validate: Option<bool>,
    pub preserve_evidence: Option<bool>,
    pub inject_context_frame: Option<bool>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct SubagentConfig {
    /// Whether task delegation is available to agents that explicitly allow it.
    pub enabled: Option<bool>,
    pub max_concurrent: Option<usize>,
    pub max_depth: Option<usize>,
    /// Optional target allowlist. An empty list preserves the legacy
    /// first-level behavior and permits every resolved target.
    pub allowed_agents: Option<Vec<String>>,
    pub denied_agents: Option<Vec<String>>,
    pub max_direct_children: Option<usize>,
    pub max_active_descendants: Option<usize>,
    pub max_total_child_tool_calls: Option<usize>,
    pub wall_clock_timeout_secs: Option<u64>,
}

/// Minimum explicit subagent wall-clock timeout. A shorter explicit value is
/// refused rather than treated as a default.
pub const MIN_SUBAGENT_WALL_CLOCK_TIMEOUT_SECS: u64 = 1200;

impl SubagentConfig {
    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();
        if let Some(seconds) = self.wall_clock_timeout_secs {
            if seconds < MIN_SUBAGENT_WALL_CLOCK_TIMEOUT_SECS {
                errors.push(format!(
                    "subagent.wall_clock_timeout_secs must be at least {MIN_SUBAGENT_WALL_CLOCK_TIMEOUT_SECS} (or omit it for no timeout)"
                ));
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct ExecutionConfig {
    pub max_turns: Option<usize>,
    pub max_tool_calls: Option<usize>,
    pub max_tokens: Option<usize>,
    pub wall_clock_timeout_secs: Option<u64>,
}

impl ExecutionConfig {
    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();
        if self.max_turns == Some(0) {
            errors.push("execution.max_turns must be greater than 0".to_string());
        }
        if self.max_tool_calls == Some(0) {
            errors.push("execution.max_tool_calls must be greater than 0".to_string());
        }
        if self.max_tokens == Some(0) {
            errors.push("execution.max_tokens must be greater than 0".to_string());
        }
        if self.wall_clock_timeout_secs == Some(0) {
            errors.push("execution.wall_clock_timeout_secs must be greater than 0".to_string());
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct SkillsConfig {
    /// Set to `false` to disable skill discovery entirely; every discovery
    /// source is cleared, so no skills are loaded and the `skill` tool finds
    /// nothing. Defaults to enabled.
    pub enabled: Option<bool>,
    /// Extra skill directories to discover, in addition to the built-in
    /// roots. Each entry is a skills directory **itself** — so
    /// `"/opt/skills"` discovers `/opt/skills/<name>/SKILL.md` directly and
    /// is *not* treated as a parent that gets `<vendor>/skills` appended.
    /// Configured roots rank lowest, so they can never shadow a well-known
    /// root's skill name; shadowed alternatives are still reported as
    /// diagnostics. Non-directory entries are skipped.
    pub paths: Option<Vec<String>>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct CommandConfig {
    pub template: String,
    pub description: Option<String>,
    pub agent: Option<String>,
    pub model: Option<String>,
    /// Execution runtime. `None` or `Template` uses the template path.
    pub runtime: Option<CommandRuntimeKind>,
    /// Process command executable (required when runtime = "process").
    pub command: Option<String>,
    /// Arguments for process-backed commands.
    pub args: Option<Vec<String>>,
    /// Stdin mode for process commands.
    pub stdin: Option<CommandStdinMode>,
    /// Stdout parsing mode for process commands.
    pub stdout: Option<CommandStdoutMode>,
    /// Timeout in milliseconds for process commands (default 5000).
    pub timeout_ms: Option<u64>,
    /// Working directory override for process commands.
    pub cwd: Option<String>,
    /// Extra environment variables (`KEY=VALUE`) for process commands.
    pub env: Option<Vec<String>>,
    /// Output surfaces for process command responses.
    pub output: Option<Vec<String>>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CommandRuntimeKind {
    #[default]
    Template,
    Process,
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CommandStdinMode {
    #[default]
    None,
    Json,
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CommandStdoutMode {
    Text,
    Json,
    #[default]
    Auto,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct SessionTemplate {
    pub name: String,
    pub description: Option<String>,
    pub agent: Option<String>,
    pub model: Option<String>,
    pub instructions: Option<Vec<String>>,
    pub tags: Option<Vec<String>>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(untagged)]
pub enum FormatterConfig {
    Disabled(bool),
    Rules(HashMap<String, FormatterRule>),
}

impl Default for FormatterConfig {
    fn default() -> Self {
        FormatterConfig::Rules(HashMap::new())
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct FormatterRule {
    pub disabled: Option<bool>,
    pub command: Option<Vec<String>>,
    pub environment: Option<HashMap<String, String>>,
    pub extensions: Option<Vec<String>>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(untagged)]
pub enum LspConfig {
    Disabled(bool),
    Rules(HashMap<String, LspRule>),
}

impl Default for LspConfig {
    fn default() -> Self {
        LspConfig::Rules(HashMap::new())
    }
}

/// Restart mode as serialized in the config layer.
///
/// Mirrors the `egglsp` crate's `LspRestartModeConfig`.
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LspRestartModeConfig {
    Disabled,
    OnUnexpectedExit,
}

/// Configuration for the LSP semantic memory cache.
#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct LspSemanticCacheConfig {
    /// Cache mode: "disabled" (default) or "memory".
    pub mode: Option<String>,
    /// Maximum number of cache entries (default 64).
    pub max_entries: Option<usize>,
    /// Maximum cache size in bytes (default 4194304 = 4 MB).
    pub max_bytes: Option<usize>,
    /// Cache TTL in seconds (default 300 = 5 minutes).
    pub ttl_seconds: Option<u64>,
}

/// Restart policy as serialized in the config layer.
///
/// Mirrors the `egglsp` crate's `LspRestartPolicyConfig`.
#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq, Eq)]
#[serde(default)]
pub struct LspRestartPolicyConfig {
    /// `"disabled"` or `"on_unexpected_exit"`.
    pub mode: Option<LspRestartModeConfig>,
    /// Max consecutive restart attempts before marking the server failed.
    pub max_attempts: Option<u32>,
    /// Initial backoff in milliseconds.
    pub initial_backoff_ms: Option<u64>,
    /// Maximum backoff in milliseconds.
    pub max_backoff_ms: Option<u64>,
    /// Seconds of health required before resetting the attempt counter.
    pub reset_after_healthy_secs: Option<u64>,
}

impl LspRestartPolicyConfig {
    /// Merge non-None fields from `other` into `self`.
    pub fn merge_with_profile(&mut self, other: &LspRestartPolicyConfig) {
        if other.mode.is_some() {
            self.mode.clone_from(&other.mode);
        }
        if other.max_attempts.is_some() {
            self.max_attempts.clone_from(&other.max_attempts);
        }
        if other.initial_backoff_ms.is_some() {
            self.initial_backoff_ms
                .clone_from(&other.initial_backoff_ms);
        }
        if other.max_backoff_ms.is_some() {
            self.max_backoff_ms.clone_from(&other.max_backoff_ms);
        }
        if other.reset_after_healthy_secs.is_some() {
            self.reset_after_healthy_secs
                .clone_from(&other.reset_after_healthy_secs);
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(untagged)]
#[allow(clippy::large_enum_variant)]
pub enum LspRule {
    Disabled {
        disabled: bool,
    },
    Active {
        command: Vec<String>,
        extensions: Option<Vec<String>>,
        disabled: Option<bool>,
        env: Option<HashMap<String, String>>,
        initialization: Option<HashMap<String, serde_json::Value>>,
        workspace_configuration: Option<HashMap<String, serde_json::Value>>,
        restart: Option<LspRestartPolicyConfig>,
    },
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct WatcherConfig {
    pub ignore: Option<Vec<String>>,
    #[serde(default = "default_debounce_duration_ms")]
    pub debounce_duration_ms: Option<u64>,
}

fn default_debounce_duration_ms() -> Option<u64> {
    Some(500)
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct EnterpriseConfig {
    pub url: Option<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct ExperimentalConfig {
    pub disable_paste_summary: Option<bool>,
    pub batch_tool: Option<bool>,
    pub lsp_tool: Option<bool>,
    pub open_telemetry: Option<bool>,
    pub primary_tools: Option<Vec<String>>,
    pub continue_loop_on_deny: Option<bool>,
    pub mcp_timeout: Option<u64>,
    pub memory_auto_consolidate: Option<bool>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct ModeConfig {
    pub description: Option<String>,
    pub default: Option<String>,
    pub inherit: Option<bool>,
    pub tools: Option<HashMap<String, String>>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct QuietHoursConfig {
    pub start_hour: Option<u8>,
    pub end_hour: Option<u8>,
    pub timezone: Option<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct NotificationConfig {
    pub enabled: Option<bool>,
    pub on_task_complete: Option<bool>,
    pub on_error: Option<bool>,
    pub audio: Option<NotificationAudioConfig>,
    pub quiet_hours: Option<QuietHoursConfig>,
    /// Whether attention notifications from other sessions are rendered.
    pub cross_session: Option<bool>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct NotificationAudioConfig {
    pub enabled: Option<bool>,
    pub backend: Option<String>,
    pub command: Option<String>,
    pub args: Option<Vec<String>>,
    pub speak: Option<Vec<String>>,
    pub interrupt_on: Option<Vec<String>>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct DaemonConfig {
    pub enabled: Option<bool>,
    /// Auto-start the user-scoped singleton daemon when a frontend (TUI,
    /// HTTP server) tries to connect and none is running. Default `true`
    /// for production; may be set to `false` to opt out and require
    /// explicit `codegg daemon start` invocations.
    pub auto_start: Option<bool>,
    pub socket: Option<String>,
    pub project_scope: Option<String>,
    pub event_log_capacity: Option<usize>,
    /// Per-instance daemon mode for the connecting frontend.
    /// - `daemon_client` (default): connect-or-start against the user-scoped
    ///   singleton daemon.
    /// - `standalone_inproc`: run the core in-process; visible non-production mode.
    /// - `standalone_stdio`: spawn a `core-stdio` subprocess; compatibility.
    pub mode: Option<DaemonModeConfig>,
    /// How long to wait for a freshly started daemon to become ready.
    /// Default: 10000 ms.
    pub startup_timeout_ms: Option<u64>,
    /// How long to wait for graceful shutdown of the daemon accept loop
    /// before forcing exit. Default: 10000 ms.
    pub shutdown_timeout_ms: Option<u64>,
}
impl DaemonConfig {
    /// Merge a later config layer into this one: every top-level field
    /// that is set in `other` wins. Nested blocks are replaced wholesale
    /// (a block you specify overrides the whole block, it does not
    /// merge key-by-key with the layer beneath it).
    pub fn merge(&mut self, other: &Self) {
        if other.enabled.is_some() {
            self.enabled.clone_from(&other.enabled);
        }
        if other.auto_start.is_some() {
            self.auto_start.clone_from(&other.auto_start);
        }
        if other.socket.is_some() {
            self.socket.clone_from(&other.socket);
        }
        if other.project_scope.is_some() {
            self.project_scope.clone_from(&other.project_scope);
        }
        if other.event_log_capacity.is_some() {
            self.event_log_capacity
                .clone_from(&other.event_log_capacity);
        }
        if other.mode.is_some() {
            self.mode.clone_from(&other.mode);
        }
        if other.startup_timeout_ms.is_some() {
            self.startup_timeout_ms
                .clone_from(&other.startup_timeout_ms);
        }
        if other.shutdown_timeout_ms.is_some() {
            self.shutdown_timeout_ms
                .clone_from(&other.shutdown_timeout_ms);
        }
    }
}

/// The daemon-owned scratch retention policy.
///
/// The daemon owns one disposable scratch tree per session. Scratch contents
/// are disposable by contract, so the tree is reclaimed once its session has
/// been idle for longer than the retention window. The defaults are derived
/// from that disposal contract: they are **specified**, not measured.
///
/// Every field is optional so a config layer that sets one key does not
/// reset the others: an absent field inherits the layer beneath it.
#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq, Eq)]
#[serde(default)]
pub struct ScratchConfig {
    /// Whether the daemon-owned sweep runs at all. Off means the sweep never
    /// fires; the existing event-driven reclaimers are unaffected either way.
    pub enabled: Option<bool>,
    /// Age, in days, past which an **idle** session's scratch tree is
    /// reclaimable. A value below `1` is clamped — `0` would mean "reclaim
    /// every idle tree immediately", which is not a policy anyone can intend.
    pub retention_days: Option<u32>,
    /// How often the sweep runs, in minutes. A value below `5` is clamped, so
    /// a mistyped value cannot become a busy loop.
    pub sweep_interval_minutes: Option<u32>,
    /// How long a tree whose digest matches no durable session is left alone
    /// before it is reclaimed as an orphan, in hours. The grace period
    /// absorbs the window in which a tree exists before its durable session
    /// row is visible to the sweeper.
    pub orphan_grace_hours: Option<u32>,
}

/// The resolved retention policy: every default applied, every floor
/// enforced.
///
/// This is what the daemon acts on. The configured form and the resolved
/// form are separate types because "unset" and "set to the default" are
/// different things until the merge has run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScratchRetentionSettings {
    /// Whether the daemon-owned sweep runs at all.
    pub enabled: bool,
    /// Age, in days, past which an idle session's scratch tree is
    /// reclaimable.
    pub retention_days: u32,
    /// How often the sweep runs, in minutes.
    pub sweep_interval_minutes: u32,
    /// The orphan grace period, in hours.
    pub orphan_grace_hours: u32,
}

/// The floors the retention policy enforces.
///
/// A value below a floor is clamped rather than rejected: a mistyped
/// retention window must not become "reclaim every tree now", and it must
/// not stop the daemon from starting either.
pub const SCRATCH_RETENTION_DAYS_FLOOR: u32 = 1;
pub const SCRATCH_SWEEP_INTERVAL_MINUTES_FLOOR: u32 = 5;
pub const SCRATCH_ORPHAN_GRACE_HOURS_FLOOR: u32 = 1;

/// The built-in defaults, before any measurement.
pub const SCRATCH_RETENTION_DAYS_DEFAULT: u32 = 14;
pub const SCRATCH_SWEEP_INTERVAL_MINUTES_DEFAULT: u32 = 360;
pub const SCRATCH_ORPHAN_GRACE_HOURS_DEFAULT: u32 = 24;

impl ScratchConfig {
    /// Merge a later config layer into this one: every field that is set in
    /// `other` wins, and every field that is absent in `other` is inherited
    /// from the layer beneath it.
    pub fn merge(&mut self, other: &Self) {
        if other.enabled.is_some() {
            self.enabled.clone_from(&other.enabled);
        }
        if other.retention_days.is_some() {
            self.retention_days.clone_from(&other.retention_days);
        }
        if other.sweep_interval_minutes.is_some() {
            self.sweep_interval_minutes
                .clone_from(&other.sweep_interval_minutes);
        }
        if other.orphan_grace_hours.is_some() {
            self.orphan_grace_hours
                .clone_from(&other.orphan_grace_hours);
        }
    }

    /// The resolved policy, with every default applied and every floor
    /// enforced.
    pub fn effective(&self) -> ScratchRetentionSettings {
        ScratchRetentionSettings {
            enabled: self.enabled.unwrap_or(true),
            retention_days: self
                .retention_days
                .unwrap_or(SCRATCH_RETENTION_DAYS_DEFAULT)
                .max(SCRATCH_RETENTION_DAYS_FLOOR),
            sweep_interval_minutes: self
                .sweep_interval_minutes
                .unwrap_or(SCRATCH_SWEEP_INTERVAL_MINUTES_DEFAULT)
                .max(SCRATCH_SWEEP_INTERVAL_MINUTES_FLOOR),
            orphan_grace_hours: self
                .orphan_grace_hours
                .unwrap_or(SCRATCH_ORPHAN_GRACE_HOURS_DEFAULT)
                .max(SCRATCH_ORPHAN_GRACE_HOURS_FLOOR),
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DaemonModeConfig {
    #[default]
    DaemonClient,
    StandaloneInproc,
    StandaloneStdio,
}

/// Phase 5: global admission control scheduler. Daemon mode defaults to
/// enabled and mandatory; observe/active remain explicit compatibility
/// labels for diagnostics and staged deployments.
#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq, Eq)]
#[serde(default, rename_all = "snake_case")]
pub struct SchedulerConfig {
    pub enabled: Option<bool>,
    /// Rollout mode: observe and active are explicit staged labels;
    /// mandatory is the production authority mode.
    pub rollout: Option<SchedulerRolloutConfig>,
    pub reconcile_interval_ms: Option<u64>,
    pub resources: Option<SchedulerResourceConfig>,
    pub queue: Option<SchedulerQueueConfig>,
    pub fairness: Option<SchedulerFairnessConfig>,
    /// Keyed quota limits. The limit belongs to the
    /// configuration, never to the job request.
    pub quota: Option<SchedulerQuotaConfig>,
}
impl SchedulerConfig {
    /// Merge a later config layer into this one: every top-level field
    /// that is set in `other` wins. Nested blocks are replaced wholesale
    /// (a block you specify overrides the whole block, it does not
    /// merge key-by-key with the layer beneath it).
    pub fn merge(&mut self, other: &Self) {
        if other.enabled.is_some() {
            self.enabled.clone_from(&other.enabled);
        }
        if other.rollout.is_some() {
            self.rollout.clone_from(&other.rollout);
        }
        if other.reconcile_interval_ms.is_some() {
            self.reconcile_interval_ms
                .clone_from(&other.reconcile_interval_ms);
        }
        if other.resources.is_some() {
            self.resources.clone_from(&other.resources);
        }
        if other.queue.is_some() {
            self.queue.clone_from(&other.queue);
        }
        if other.fairness.is_some() {
            self.fairness.clone_from(&other.fairness);
        }
        if other.quota.is_some() {
            self.quota.clone_from(&other.quota);
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SchedulerRolloutConfig {
    #[default]
    Observe,
    Active,
    Mandatory,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq, Eq)]
#[serde(default, rename_all = "snake_case")]
pub struct SchedulerResourceConfig {
    pub max_process_slots: Option<u32>,
    pub max_cpu_weight: Option<u32>,
    pub max_memory_mb_hint: Option<u64>,
    pub max_io_weight: Option<u32>,
    pub max_network_slots: Option<u32>,
    /// Bound on the remote transfers the controller may have in flight at
    /// once.
    ///
    /// This is the controller's own cost of moving a workspace to a node
    /// and streaming events back. It is a *separate* budget from
    /// `max_network_slots`, which measures the network demand of local
    /// jobs: charging a remote transfer against the local network budget
    /// would throttle remote work by an unrelated dimension.
    pub max_remote_transfers: Option<u32>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq, Eq)]
#[serde(default, rename_all = "snake_case")]
pub struct SchedulerQueueConfig {
    pub max_total: Option<usize>,
    pub max_per_workspace: Option<usize>,
    pub max_interactive_per_session: Option<usize>,
    pub claim_batch: Option<usize>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq, Eq)]
#[serde(default, rename_all = "snake_case")]
pub struct SchedulerFairnessConfig {
    pub interactive_weight: Option<u32>,
    pub normal_weight: Option<u32>,
    pub background_weight: Option<u32>,
    pub maintenance_weight: Option<u32>,
    pub max_high_priority_burst: Option<u32>,
    pub aging_secs: Option<u64>,
}

/// Keyed quota limits.
///
/// A quota is a *count* of weighted slots per scope, where the scope is
/// a canonical workspace. The limit is configuration-owned: a job may
/// ask for slots, but it can never widen the bound it is measured
/// against.
#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq, Eq)]
#[serde(default, rename_all = "snake_case")]
pub struct SchedulerQuotaConfig {
    /// Maximum concurrent build-class jobs per canonical workspace.
    ///
    /// Must be greater than zero. Defaults to one, which preserves the
    /// older behaviour of one build-class job at a time within a
    /// workspace while letting unrelated workspaces build concurrently.
    pub max_concurrent_builds_per_workspace: Option<u32>,
    /// Optional aggregate build-class ceiling per canonical repository.
    /// Absent disables repository-wide admission and preserves the policy.
    pub max_concurrent_builds_per_repository: Option<u32>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct CatalogConfig {
    pub enabled: Option<bool>,
    pub deferred_tools: Option<Vec<String>>,
    pub search_max_results: Option<usize>,
}

/// Maximum number of configured discovery roots.
pub const MAX_DISCOVERY_ROOTS: usize = 64;
/// Maximum length of a discovery root id in bytes.
pub const MAX_DISCOVERY_ROOT_ID_BYTES: usize = 128;
/// Maximum length of a discovery root name in bytes.
pub const MAX_DISCOVERY_ROOT_NAME_BYTES: usize = 256;
/// Maximum length of a discovery path in bytes.
pub const MAX_DISCOVERY_PATH_BYTES: usize = 4_096;
/// Maximum number of ignore patterns or directory markers on one root.
pub const MAX_DISCOVERY_PATTERNS: usize = 256;
/// Maximum length of one ignore pattern or directory marker in bytes.
pub const MAX_DISCOVERY_PATTERN_BYTES: usize = 512;

/// Configuration for bounded, explicitly-enabled local project discovery.
///
/// `Config::default()` leaves this section absent.  An explicitly supplied
/// section is also disabled and empty by default, so discovery cannot become
/// active because a config object was merely deserialized.
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct DiscoveryConfig {
    pub enabled: Option<bool>,
    pub roots: Option<Vec<DiscoveryRootConfig>>,
    /// Maximum number of roots scanned at once by a future coordinator.
    pub max_concurrent_scans: Option<usize>,
}

impl Default for DiscoveryConfig {
    fn default() -> Self {
        Self {
            enabled: Some(false),
            roots: Some(Vec::new()),
            max_concurrent_scans: None,
        }
    }
}

impl DiscoveryConfig {
    pub fn enabled(&self) -> bool {
        self.enabled.unwrap_or(false)
    }

    pub fn roots(&self) -> &[DiscoveryRootConfig] {
        self.roots.as_deref().unwrap_or(&[])
    }

    pub fn max_concurrent_scans(&self) -> usize {
        self.max_concurrent_scans.unwrap_or(1)
    }

    /// Merge a later config layer into this one. Root entries are merged by
    /// stable id/name where possible and otherwise by normalized path.
    pub fn merge(&mut self, other: &Self) {
        if other.enabled.is_some() {
            self.enabled = other.enabled;
        }
        if other.max_concurrent_scans.is_some() {
            self.max_concurrent_scans = other.max_concurrent_scans;
        }

        if let Some(incoming_roots) = &other.roots {
            let roots = self.roots.get_or_insert_with(Vec::new);
            for incoming in incoming_roots {
                if let Some(existing) = roots
                    .iter_mut()
                    .find(|existing| discovery_roots_match(existing, incoming))
                {
                    existing.merge(incoming);
                } else {
                    roots.push(incoming.clone());
                }
            }
        }
    }

    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();

        if let Some(max) = self.max_concurrent_scans {
            validate_bound(&mut errors, "discovery.max_concurrent_scans", max, 1, 16);
        }

        let roots = self.roots();
        if roots.len() > MAX_DISCOVERY_ROOTS {
            errors.push(format!(
                "discovery.roots has {} entries; maximum is {}",
                roots.len(),
                MAX_DISCOVERY_ROOTS
            ));
        }

        for (index, root) in roots.iter().enumerate() {
            if let Err(root_errors) = root.validate() {
                errors.extend(
                    root_errors
                        .into_iter()
                        .map(|error| format!("discovery.roots[{index}]: {error}")),
                );
            }
        }

        for (left_index, left) in roots.iter().enumerate() {
            for (right_index, right) in roots.iter().enumerate().skip(left_index + 1) {
                if let (Some(left_id), Some(right_id)) = (&left.id, &right.id) {
                    if left_id == right_id {
                        errors.push(format!(
                            "discovery.roots[{left_index}] and discovery.roots[{right_index}] duplicate id '{left_id}'"
                        ));
                    }
                }
                if let (Some(left_name), Some(right_name)) = (&left.name, &right.name) {
                    if left_name == right_name {
                        errors.push(format!(
                            "discovery.roots[{left_index}] and discovery.roots[{right_index}] duplicate name '{left_name}'"
                        ));
                    }
                }
                if let (Some(left_path), Some(right_path)) =
                    (left.normalized_path(), right.normalized_path())
                {
                    if paths_overlap(&left_path, &right_path) {
                        errors.push(format!(
                            "discovery.roots[{left_index}] and discovery.roots[{right_index}] have overlapping paths"
                        ));
                    }
                }
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

/// A single explicitly configured local discovery root.
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct DiscoveryRootConfig {
    pub id: Option<String>,
    pub name: Option<String>,
    #[serde(alias = "root", alias = "root_path", alias = "local_path")]
    pub path: Option<String>,
    pub mode: Option<DiscoveryMode>,
    pub enabled: Option<bool>,
    /// Monotonically increasing identity revision for reload/merge consumers.
    pub revision: Option<u64>,
    pub max_depth: Option<usize>,
    #[serde(alias = "max_entries")]
    pub max_visited_entries: Option<usize>,
    pub max_candidates: Option<usize>,
    #[serde(alias = "max_elapsed_time_ms", alias = "max_duration_ms")]
    pub max_elapsed_ms: Option<u64>,
    #[serde(alias = "stat_read_concurrency")]
    pub stat_concurrency: Option<usize>,
    #[serde(alias = "git_concurrency")]
    pub git_probe_concurrency: Option<usize>,
    pub include_hidden: Option<bool>,
    pub symlink_policy: Option<SymlinkPolicy>,
    #[serde(alias = "ignore_patterns", alias = "ignore_names")]
    pub ignore: Option<Vec<String>>,
    pub directory_markers: Option<Vec<String>>,
    pub direct_child_only: Option<bool>,
}

impl Default for DiscoveryRootConfig {
    fn default() -> Self {
        Self {
            id: None,
            name: None,
            path: None,
            mode: None,
            enabled: Some(true),
            revision: None,
            max_depth: None,
            max_visited_entries: None,
            max_candidates: None,
            max_elapsed_ms: None,
            stat_concurrency: None,
            git_probe_concurrency: None,
            include_hidden: Some(false),
            symlink_policy: Some(SymlinkPolicy::NoFollow),
            ignore: Some(Vec::new()),
            directory_markers: Some(Vec::new()),
            direct_child_only: Some(false),
        }
    }
}

impl DiscoveryRootConfig {
    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    pub fn path(&self) -> Option<&str> {
        self.path.as_deref()
    }

    pub fn root_path(&self) -> Option<&str> {
        self.path()
    }

    pub fn mode(&self) -> DiscoveryMode {
        self.mode.unwrap_or_default()
    }

    pub fn enabled(&self) -> bool {
        self.enabled.unwrap_or(true)
    }

    pub fn max_depth(&self) -> usize {
        self.max_depth.unwrap_or(4)
    }

    pub fn max_visited_entries(&self) -> usize {
        self.max_visited_entries.unwrap_or(10_000)
    }

    pub fn max_candidates(&self) -> usize {
        self.max_candidates.unwrap_or(1_000)
    }

    pub fn max_elapsed_ms(&self) -> u64 {
        self.max_elapsed_ms.unwrap_or(10_000)
    }

    pub fn stat_concurrency(&self) -> usize {
        self.stat_concurrency.unwrap_or(4)
    }

    pub fn git_probe_concurrency(&self) -> usize {
        self.git_probe_concurrency.unwrap_or(2)
    }

    pub fn include_hidden(&self) -> bool {
        self.include_hidden.unwrap_or(false)
    }

    pub fn symlink_policy(&self) -> SymlinkPolicy {
        self.symlink_policy.unwrap_or_default()
    }

    pub fn ignore(&self) -> Vec<String> {
        self.ignore.clone().unwrap_or_default()
    }

    pub fn ignore_patterns(&self) -> Vec<String> {
        self.ignore()
    }

    pub fn directory_markers(&self) -> Vec<String> {
        self.directory_markers.clone().unwrap_or_default()
    }

    pub fn direct_child_only(&self) -> bool {
        self.direct_child_only.unwrap_or(false)
    }

    fn normalized_path(&self) -> Option<PathBuf> {
        self.path.as_deref().map(lexically_normalize)
    }

    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();

        validate_optional_text(
            &mut errors,
            "id",
            self.id.as_deref(),
            MAX_DISCOVERY_ROOT_ID_BYTES,
            false,
        );
        validate_optional_text(
            &mut errors,
            "name",
            self.name.as_deref(),
            MAX_DISCOVERY_ROOT_NAME_BYTES,
            false,
        );
        validate_optional_text(
            &mut errors,
            "path",
            self.path.as_deref(),
            MAX_DISCOVERY_PATH_BYTES,
            true,
        );

        if self.id.is_none() && self.name.is_none() {
            errors.push("id or name is required".to_string());
        }
        if matches!(self.path.as_deref(), None | Some("")) {
            errors.push("path is required and cannot be empty".to_string());
        }

        if let Some(value) = self.revision {
            validate_bound(&mut errors, "revision", value, 1, u64::MAX);
        }
        if let Some(value) = self.max_depth {
            validate_bound(&mut errors, "max_depth", value, 1, 32);
        }
        if let Some(value) = self.max_visited_entries {
            validate_bound(&mut errors, "max_visited_entries", value, 1, 1_000_000);
        }
        if let Some(value) = self.max_candidates {
            validate_bound(&mut errors, "max_candidates", value, 1, 100_000);
        }
        if self.max_candidates() > self.max_visited_entries() {
            errors.push("max_candidates cannot exceed max_visited_entries".to_string());
        }
        if let Some(value) = self.max_elapsed_ms {
            validate_bound(&mut errors, "max_elapsed_ms", value, 1, 600_000);
        }
        if let Some(value) = self.stat_concurrency {
            validate_bound(&mut errors, "stat_concurrency", value, 1, 64);
        }
        if let Some(value) = self.git_probe_concurrency {
            validate_bound(&mut errors, "git_probe_concurrency", value, 1, 32);
        }

        validate_string_list(&mut errors, "ignore", &self.ignore, MAX_DISCOVERY_PATTERNS);
        validate_string_list(
            &mut errors,
            "directory_markers",
            &self.directory_markers,
            MAX_DISCOVERY_PATTERNS,
        );

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    fn merge(&mut self, other: &Self) {
        if other.id.is_some() {
            self.id = other.id.clone();
        }
        if other.name.is_some() {
            self.name = other.name.clone();
        }
        if other.path.is_some() {
            self.path = other.path.clone();
        }
        if other.mode.is_some() {
            self.mode = other.mode;
        }
        if other.enabled.is_some() {
            self.enabled = other.enabled;
        }
        if other.revision.is_some() {
            self.revision = other.revision;
        }
        if other.max_depth.is_some() {
            self.max_depth = other.max_depth;
        }
        if other.max_visited_entries.is_some() {
            self.max_visited_entries = other.max_visited_entries;
        }
        if other.max_candidates.is_some() {
            self.max_candidates = other.max_candidates;
        }
        if other.max_elapsed_ms.is_some() {
            self.max_elapsed_ms = other.max_elapsed_ms;
        }
        if other.stat_concurrency.is_some() {
            self.stat_concurrency = other.stat_concurrency;
        }
        if other.git_probe_concurrency.is_some() {
            self.git_probe_concurrency = other.git_probe_concurrency;
        }
        if other.include_hidden.is_some() {
            self.include_hidden = other.include_hidden;
        }
        if other.symlink_policy.is_some() {
            self.symlink_policy = other.symlink_policy;
        }
        if other.ignore.is_some() {
            self.ignore = other.ignore.clone();
        }
        if other.directory_markers.is_some() {
            self.directory_markers = other.directory_markers.clone();
        }
        if other.direct_child_only.is_some() {
            self.direct_child_only = other.direct_child_only;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryMode {
    /// Discover repository roots by looking for Git metadata.
    #[default]
    Git,
    /// Discover explicitly marked directories.
    #[serde(alias = "directories")]
    Directory,
    /// Permit both Git repositories and explicitly marked directories.
    Mixed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SymlinkPolicy {
    /// Do not traverse symbolic links.
    #[default]
    NoFollow,
    /// Traverse links only when the resolved target remains within the root.
    #[serde(alias = "follow", alias = "within_root")]
    FollowWithinRoot,
}

fn is_model_reference(model: &str) -> bool {
    model.contains('/') || model.starts_with(VIRTUAL_MODEL_PREFIX)
}

fn validate_bound<T>(errors: &mut Vec<String>, name: &str, value: T, min: T, max: T)
where
    T: Ord + std::fmt::Display + Copy,
{
    if value < min {
        errors.push(format!("{name} must be at least {min}"));
    } else if value > max {
        errors.push(format!("{name} exceeds maximum {max}"));
    }
}

fn validate_optional_text(
    errors: &mut Vec<String>,
    name: &str,
    value: Option<&str>,
    max_bytes: usize,
    allow_path_separator: bool,
) {
    let Some(value) = value else { return };
    if value.is_empty() && !allow_path_separator {
        errors.push(format!("{name} cannot be empty"));
    }
    if value.len() > max_bytes {
        errors.push(format!(
            "{name} exceeds maximum length of {max_bytes} bytes"
        ));
    }
    if value.chars().any(char::is_control) {
        errors.push(format!("{name} cannot contain NUL or control characters"));
    }
}

fn validate_string_list(
    errors: &mut Vec<String>,
    name: &str,
    values: &Option<Vec<String>>,
    max_items: usize,
) {
    let Some(values) = values else { return };
    if values.len() > max_items {
        errors.push(format!(
            "{name} has {} entries; maximum is {max_items}",
            values.len()
        ));
    }
    for (index, value) in values.iter().enumerate() {
        validate_optional_text(
            errors,
            &format!("{name}[{index}]"),
            Some(value),
            MAX_DISCOVERY_PATTERN_BYTES,
            false,
        );
    }
}

fn lexically_normalize(path: &str) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in Path::new(path).components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if !normalized.pop() {
                    normalized.push(component.as_os_str());
                }
            }
            _ => normalized.push(component.as_os_str()),
        }
    }
    normalized
}

fn paths_overlap(left: &Path, right: &Path) -> bool {
    left == right || left.starts_with(right) || right.starts_with(left)
}

fn discovery_roots_match(left: &DiscoveryRootConfig, right: &DiscoveryRootConfig) -> bool {
    match (&left.id, &right.id) {
        (Some(left), Some(right)) if left == right => return true,
        (Some(_), Some(_)) => {}
        _ => {}
    }
    if let (Some(left), Some(right)) = (&left.name, &right.name) {
        if left == right {
            return true;
        }
    }
    match (left.normalized_path(), right.normalized_path()) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

/// Configuration for tool deferral and partitioning behavior.
#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct ToolDeferralConfig {
    /// Whether tool deferral is enabled (default: true).
    pub defer_loading: Option<bool>,
    /// Tools that are never deferred, always included in initial requests.
    pub always_loaded: Option<Vec<String>>,
    /// Search mode for deferred tool discovery: "keyword", "bm25", "embeddings".
    pub search_mode: Option<String>,
    /// Maximum number of tools sent in the initial request.
    pub max_initial_tools: Option<usize>,
}
impl ToolDeferralConfig {
    /// Merge a later config layer into this one: every top-level field
    /// that is set in `other` wins. Nested blocks are replaced wholesale
    /// (a block you specify overrides the whole block, it does not
    /// merge key-by-key with the layer beneath it).
    pub fn merge(&mut self, other: &Self) {
        if other.defer_loading.is_some() {
            self.defer_loading.clone_from(&other.defer_loading);
        }
        if other.always_loaded.is_some() {
            self.always_loaded.clone_from(&other.always_loaded);
        }
        if other.search_mode.is_some() {
            self.search_mode.clone_from(&other.search_mode);
        }
        if other.max_initial_tools.is_some() {
            self.max_initial_tools.clone_from(&other.max_initial_tools);
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct ToolAdvisorConfig {
    pub enabled: Option<bool>,
    pub mode: Option<String>,
    /// Explicit artifact/runtime selector. `sdm_local_v1` never guesses format.
    pub runtime_backend: Option<String>,
    pub model_path: Option<String>,
    /// Optional exact digest required before the artifact is accepted.
    pub expected_artifact_sha256: Option<String>,
    pub max_candidates: Option<usize>,
    pub timeout_ms: Option<u64>,
    /// Minimum advisor score for pre-turn experimental disclosure.
    pub disclosure_threshold: Option<f64>,
    /// Hard cap on tools made initially visible by proactive disclosure.
    pub max_promotions: Option<usize>,
    /// Maximum serialized schema bytes added by proactive disclosure.
    pub max_disclosure_schema_bytes: Option<usize>,
    pub training_data: Option<ToolAdvisorTrainingDataConfig>,
    pub remote: Option<ToolAdvisorRemoteConfig>,
    /// Causal-frontier observe-mode integration. Default off.
    pub causal_frontier: Option<ToolAdvisorCausalFrontierConfig>,
}

impl Default for ToolAdvisorConfig {
    fn default() -> Self {
        Self {
            enabled: Some(false),
            mode: Some("off".to_string()),
            runtime_backend: None,
            model_path: None,
            expected_artifact_sha256: None,
            max_candidates: Some(16),
            timeout_ms: Some(25),
            disclosure_threshold: Some(0.5),
            max_promotions: Some(2),
            max_disclosure_schema_bytes: Some(16 * 1024),
            training_data: None,
            remote: None,
            causal_frontier: None,
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct ToolAdvisorCausalFrontierConfig {
    /// Causal-frontier request-preparation integration: "off" (default,
    /// behaviorally identical to main), "observe" (evaluate the
    /// frontier after `ResolvedToolSurface` resolution and record bounded
    /// local diagnostics without changing provider definitions, deferral,
    /// or authority), or "active" (opt-in bounded promotion: at most
    /// two causally admissible deferred tools promoted within a 16 KiB
    /// schema budget; everything else unchanged).
    pub mode: Option<String>,
}

impl Default for ToolAdvisorCausalFrontierConfig {
    fn default() -> Self {
        Self {
            mode: Some("off".to_string()),
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct ToolAdvisorTrainingDataConfig {
    pub capture: Option<String>,
    pub include_content: Option<bool>,
    pub max_bytes: Option<u64>,
    pub max_age_days: Option<u32>,
}

impl Default for ToolAdvisorTrainingDataConfig {
    fn default() -> Self {
        Self {
            capture: Some("off".to_string()),
            include_content: Some(false),
            max_bytes: Some(16 * 1024 * 1024),
            max_age_days: Some(30),
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct ToolAdvisorRemoteConfig {
    pub enabled: Option<bool>,
    pub endpoint: Option<String>,
    pub include_content: Option<bool>,
}

impl Default for ToolAdvisorRemoteConfig {
    fn default() -> Self {
        Self {
            enabled: Some(false),
            endpoint: None,
            include_content: Some(false),
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(untagged)]
pub enum PluginSpec {
    Path(String),
    WithOptions(String, HashMap<String, serde_json::Value>),
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct ModelRouterConfig {
    pub selector_model: String,
    pub default_model: String,
    pub routes: HashMap<String, ModelRouteConfig>,
    pub sticky: bool,
    pub affinity_ttl_s: f64,
    pub selector_timeout_s: f64,
    pub max_input_bytes: u64,
    pub repair_attempts: u8,
}

impl Default for ModelRouterConfig {
    fn default() -> Self {
        Self {
            selector_model: String::new(),
            default_model: String::new(),
            routes: HashMap::new(),
            sticky: false,
            affinity_ttl_s: 43_200.0,
            selector_timeout_s: 2.0,
            max_input_bytes: 2_048,
            repair_attempts: 1,
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct ModelRouteConfig {
    pub model: String,
    pub description: String,
}

impl Config {
    /// Load the merged configuration, logging parse or filesystem failures
    /// before falling back to defaults so a broken config is never silent.
    pub fn load_or_default() -> Self {
        Self::load().unwrap_or_else(|error| {
            tracing::warn!(error = %error, "failed to load config; using defaults");
            Self::default()
        })
    }

    pub fn load() -> Result<Self, crate::error::ConfigError> {
        let paths = crate::paths::resolve_config_paths();
        if paths.is_empty() {
            tracing::warn!("No config files found, using defaults");
            return Ok(Config::default());
        }
        let configs: Result<Vec<_>, _> =
            paths.iter().map(|p| crate::paths::load_config(p)).collect();
        let configs = configs?;
        let mut config = crate::paths::merge_configs(&configs);

        // Decryption of `provider.<id>.encrypted_api_key` happens during
        // credential resolution in the providers crate via
        // `resolve_provider_credential`. The config crate intentionally
        // does not own the encryption pipeline, so this load hook is a
        // no-op.

        config.migrate();

        if let Err(errors) = config.validate() {
            let msg = errors.join("; ");
            tracing::warn!(errors = %msg, "config validation warnings");
        }

        Ok(config)
    }

    pub fn save(&self) -> Result<(), crate::error::ConfigError> {
        let path = crate::paths::find_project_config()
            .or_else(crate::paths::global_config_path)
            .ok_or_else(|| {
                crate::error::ConfigError::Invalid("Could not determine config path to save".into())
            })?;

        self.save_to(&path)
    }

    /// Write to the **global** (per-user) config, never the project config.
    ///
    /// A preference belongs to the account, not to whichever repository is
    /// open. `save()` prefers `find_project_config()`, so it confined a
    /// preference to one checkout and risked writing user state into a
    /// tracked file.
    pub fn save_global(&self) -> Result<(), crate::error::ConfigError> {
        let path = crate::paths::global_config_path().ok_or_else(|| {
            crate::error::ConfigError::Invalid(
                "Could not determine global config path to save".into(),
            )
        })?;

        self.save_to(&path)
    }

    fn save_to(&self, path: &std::path::Path) -> Result<(), crate::error::ConfigError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                crate::error::ConfigError::Invalid(format!("Failed to create config dir: {}", e))
            })?;
        }

        // Credentials live in the credential store or the typed
        // `provider.<id>.auth.encrypted_value` field; this crate does not own
        // the encryption pipeline.
        let to_save = self.clone();

        let content = serde_json::to_string_pretty(&to_save).map_err(|e| {
            crate::error::ConfigError::Parse(format!("Failed to serialize config: {}", e))
        })?;

        write_atomic(path, &content).map_err(|e| {
            crate::error::ConfigError::Invalid(format!("Failed to write config file: {}", e))
        })
    }

    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();

        if let Some(connections) = &self.connections {
            for (id, declaration) in connections {
                if id.contains('.') {
                    errors.push(format!(
                        "connections.{id}: connection id `{id}` must not contain a dot"
                    ));
                }
                if let Err(problems) = declaration.resolve(id, None, None) {
                    for problem in problems {
                        errors.push(format!("connections.{id}: {problem}"));
                    }
                }
            }
        }

        if let Some(ref profiles) = self.model_profile {
            for (model, profile) in profiles {
                let Some(capability) = &profile.reasoning_capability else {
                    continue;
                };
                for problem in capability.validate() {
                    errors.push(format!(
                        "model_profile.{model}.reasoning_capability: {problem}"
                    ));
                }
            }
        }

        if let Some(ref level) = self.log_level {
            match level.as_str() {
                "debug" | "info" | "warn" | "error" | "trace" => {}
                _ => errors.push(format!(
                    "invalid log_level '{}': must be one of debug, info, warn, error, trace",
                    level
                )),
            }
        }

        if let Some(ref share) = self.share {
            match share.as_str() {
                "manual" | "auto" | "disabled" => {}
                _ => errors.push(format!(
                    "invalid share value '{}': must be one of manual, auto, disabled",
                    share
                )),
            }
        }

        if let Some(ref model) = self.model {
            if !is_model_reference(model) {
                errors.push(format!(
                    "invalid model '{}': must be in format provider/model",
                    model
                ));
            }
        }

        if let Some(ref small_model) = self.small_model {
            if !is_model_reference(small_model) {
                errors.push(format!(
                    "invalid small_model '{}': must be in format provider/model",
                    small_model
                ));
            }
        }

        if let Some(ref medium_model) = self.medium_model {
            if !is_model_reference(medium_model) {
                errors.push(format!(
                    "invalid medium_model '{}': must be in format provider/model",
                    medium_model
                ));
            }
        }

        if let Some(ref providers) = self.provider {
            for (name, provider) in providers {
                if let Some(ref timeout) = provider.timeout {
                    for problem in timeout.validate() {
                        errors.push(format!("provider.{name}.timeout: {problem}"));
                    }
                }
                if let Some(ref models) = provider.models {
                    for (model_name, model_cfg) in models {
                        if let Some(ref variants) = model_cfg.variants {
                            for variant_name in variants.keys() {
                                if variant_name.is_empty() {
                                    errors.push(format!(
                                        "empty variant name in provider '{}' model '{}'",
                                        name, model_name
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }

        if let Some(ref mcp) = self.mcp {
            for (name, entry) in mcp {
                if let Some(ref server) = entry.inner {
                    if let Some(ref stype) = server.server_type {
                        match stype.as_str() {
                            "local" => {
                                if server.command.is_none() {
                                    errors.push(format!(
                                        "MCP server '{}' of type 'local' requires a command",
                                        name
                                    ));
                                }
                            }
                            "remote" => {
                                if server.url.is_none() {
                                    errors.push(format!(
                                        "MCP server '{}' of type 'remote' requires a url",
                                        name
                                    ));
                                }
                            }
                            _ => errors.push(format!(
                                "invalid MCP server type '{}' for server '{}': must be local or remote",
                                stype, name
                            )),
                        }
                    }
                }
            }
        }

        if let Some(ref commands) = self.commands {
            for (name, cmd) in commands {
                let is_process = cmd.runtime == Some(CommandRuntimeKind::Process);
                if is_process {
                    if cmd.command.is_none() {
                        errors.push(format!(
                            "command '{}' has runtime 'process' but no 'command' field",
                            name
                        ));
                    }
                } else if cmd.template.is_empty() {
                    errors.push(format!("command '{}' has an empty template", name));
                }
            }
        }

        if let Some(ref server) = self.server {
            if let Some(port) = server.port {
                if port < 1024 {
                    errors.push(format!("port {} is in privileged range (1024-65535)", port));
                }
            }
            if let Some(timeout) = server.tool_timeout_seconds {
                if timeout == 0 {
                    errors.push("tool_timeout_seconds cannot be 0".to_string());
                }
                if timeout > 3600 {
                    errors.push("tool_timeout_seconds exceeds 1 hour".to_string());
                }
            }
            if let Some(max) = server.max_parallel_tools {
                if max == 0 {
                    errors.push("max_parallel_tools cannot be 0".to_string());
                }
                if max > 100 {
                    errors.push("max_parallel_tools exceeds 100".to_string());
                }
            }
        }

        if let Some(ref compaction) = self.compaction {
            if let Some(threshold) = compaction.threshold {
                if !(0.1..=1.0).contains(&threshold) {
                    errors.push(format!(
                        "compaction threshold {} must be between 0.1 and 1.0",
                        threshold
                    ));
                }
            }
            if let Some(limit) = compaction.max_tokens {
                if limit < 1000 {
                    errors.push("compaction max_tokens must be at least 1000".to_string());
                }
            }
        }

        if let Some(ref agents) = self.agent {
            for (name, agent) in agents {
                if let Some(ref mode) = agent.mode {
                    match mode.as_str() {
                        "subagent" | "primary" | "all" => {}
                        _ => errors.push(format!(
                            "invalid mode '{}' for agent '{}': must be one of subagent, primary, all",
                            mode, name
                        )),
                    }
                }
                if let Some(ref color) = agent.color {
                    if !color.starts_with('#')
                        && !matches!(
                            color.as_str(),
                            "primary"
                                | "secondary"
                                | "accent"
                                | "success"
                                | "warning"
                                | "error"
                                | "info"
                        )
                    {
                        errors.push(format!(
                            "invalid color '{}' for agent '{}': must be hex color or theme color name",
                            color, name
                        ));
                    }
                }
            }
        }

        if let Some(ref execution) = self.execution {
            if let Err(execution_errors) = execution.validate() {
                errors.extend(execution_errors);
            }
        }

        if let Some(ref subagent) = self.subagent {
            if let Err(subagent_errors) = subagent.validate() {
                errors.extend(subagent_errors);
            }
        }

        if let Some(ref hs) = self.human_shell {
            if let Err(hs_errors) = hs.validate() {
                errors.extend(hs_errors);
            }
        }

        if let Some(ref shell) = self.shell {
            if let Some(ref output) = shell.output {
                if let Err(output_errors) = output.validate() {
                    errors.extend(output_errors);
                }
            }
        }

        if let Some(ref dt) = self.deterministic_tools {
            if let Err(dt_errors) = dt.validate() {
                errors.extend(dt_errors);
            }
        }

        if let Some(ref pf) = self.preflight {
            if let Err(pf_errors) = pf.validate() {
                errors.extend(pf_errors);
            }
        }

        if let Some(ref discovery) = self.discovery {
            if let Err(discovery_errors) = discovery.validate() {
                errors.extend(discovery_errors);
            }
        }

        if let Some(ref eggwork) = self.eggwork {
            if let Err(eggwork_errors) = eggwork.validate() {
                errors.extend(eggwork_errors);
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    pub fn migrate(&mut self) {
        let version = self.version.clone().unwrap_or_else(|| "0".to_string());

        if version == "0" {
            self.migrate_from_v0();
        }

        self.version = Some(CONFIG_VERSION.to_string());
    }

    fn migrate_from_v0(&mut self) {
        if let Some(ref version) = self.version {
            if version == "0" {
                tracing::info!("Migrating config from v0 to v1");
            }
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct SecurityConfig {
    pub enabled: bool,
    pub mode: SecurityMode,
    pub prompt_hints: bool,
    pub max_findings_in_prompt: usize,
    pub gates: SecurityGateConfig,
    pub profiles: SecurityProfileConfig,
    pub sensitive_paths: Vec<SensitivePathConfig>,
    pub allowed_network_domains: Vec<String>,
    /// Best-effort invocation-text denials; not an OS execution boundary.
    pub denied_commands: Vec<String>,
    pub auto_invoke_review_agent: bool,
}

impl Default for SecurityConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: SecurityMode::Ambient,
            prompt_hints: true,
            max_findings_in_prompt: 5,
            gates: SecurityGateConfig::default(),
            profiles: SecurityProfileConfig::default(),
            sensitive_paths: Vec::new(),
            allowed_network_domains: Vec::new(),
            denied_commands: Vec::new(),
            auto_invoke_review_agent: true,
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SecurityMode {
    Off,
    Ambient,
    Strict,
    Review,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct SecurityGateConfig {
    pub ask_on_high_risk_command: bool,
    /// Explicit opt-in text classifier denial. Omitted config is advisory.
    pub deny_critical_commands: Option<bool>,
    pub ask_on_network_exfiltration: bool,
    pub ask_on_secret_exposure: bool,
    pub ask_on_dependency_risk: bool,
    pub enforce_in_exec_mode: bool,
}

impl Default for SecurityGateConfig {
    fn default() -> Self {
        Self {
            ask_on_high_risk_command: true,
            deny_critical_commands: None,
            ask_on_network_exfiltration: true,
            ask_on_secret_exposure: true,
            ask_on_dependency_risk: false,
            enforce_in_exec_mode: false,
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct SecurityProfileConfig {
    pub ambient_on_tool_call: bool,
    pub pre_commit_on_final: bool,
    pub dependency_delta_on_manifest_change: bool,
}

impl Default for SecurityProfileConfig {
    fn default() -> Self {
        Self {
            ambient_on_tool_call: true,
            pre_commit_on_final: false,
            dependency_delta_on_manifest_change: true,
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct SensitivePathConfig {
    pub glob: String,
    pub reason: Option<String>,
    pub review_level: Option<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct ResearchConfig {
    pub search_provider: Option<SearchProviderConfig>,
    /// Trigger heuristic configuration.
    pub auto_trigger: Option<ResearchAutoTriggerConfig>,
}
impl ResearchConfig {
    /// Merge a later config layer into this one: every top-level field
    /// that is set in `other` wins. Nested blocks are replaced wholesale
    /// (a block you specify overrides the whole block, it does not
    /// merge key-by-key with the layer beneath it).
    pub fn merge(&mut self, other: &Self) {
        if other.search_provider.is_some() {
            self.search_provider.clone_from(&other.search_provider);
        }
        if other.auto_trigger.is_some() {
            self.auto_trigger.clone_from(&other.auto_trigger);
        }
    }
}

/// Per-domain tool backend selection.
#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct ToolBackendConfigSchema {
    /// Backend for the LSP domain.
    pub lsp: Option<ExternalToolBackendConfigSchema>,
    /// Backend for the deterministic security domain.
    pub security: Option<ExternalToolBackendConfigSchema>,
    /// Backend for context-packing helpers.
    pub context: Option<ExternalToolBackendConfigSchema>,
}

impl ToolBackendConfigSchema {
    /// Resolve the effective backend for a given domain key, defaulting
    /// to `Native` when unset.
    pub fn backend_for(&self, domain: &str) -> Option<ToolImplementationBackendSchema> {
        let section = match domain {
            "lsp" => self.lsp.as_ref(),
            "security" => self.security.as_ref(),
            "context" => self.context.as_ref(),
            _ => None,
        };
        section.and_then(|s| s.backend)
    }
    /// Merge a later config layer into this one: every top-level field
    /// that is set in `other` wins. Nested blocks are replaced wholesale
    /// (a block you specify overrides the whole block, it does not
    /// merge key-by-key with the layer beneath it).
    pub fn merge(&mut self, other: &Self) {
        if other.lsp.is_some() {
            self.lsp.clone_from(&other.lsp);
        }
        if other.security.is_some() {
            self.security.clone_from(&other.security);
        }
        if other.context.is_some() {
            self.context.clone_from(&other.context);
        }
    }
}

/// Resolved per-domain backend configuration (config-time view).
#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct ExternalToolBackendConfigSchema {
    /// Which backend kind to use.
    pub backend: Option<ToolImplementationBackendSchema>,
    /// Whether to expose raw `mcp__*__tool` definitions in the model
    /// catalog when a native wrapper exists.
    pub expose_raw_mcp_tools: Option<bool>,
    /// Whether to fall back to the in-tree implementation if the
    /// configured backend is unavailable.
    pub fallback_to_native: Option<bool>,
    /// MCP server name (when `backend = Mcp`).
    pub server_name: Option<String>,
    /// Command to spawn (when `backend = Mcp` and the server is
    /// local stdio).
    pub command: Option<String>,
    /// Args for the spawned process.
    pub args: Option<Vec<String>>,
    /// Per-call timeout in milliseconds.
    pub timeout_ms: Option<u64>,
    /// Environment variables to set on the spawned process.
    pub env: Option<HashMap<String, String>>,
}

/// Which implementation backs a given tool domain (config-time view).
#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ToolImplementationBackendSchema {
    /// Direct in-process Rust implementation.
    Native,
    /// External MCP server.
    Mcp,
    /// In-tree built-in / legacy implementation.
    Builtin,
    /// The tool domain is disabled; the wrapper tool should hide
    /// itself or return a clear "disabled" error.
    Disabled,
}

impl ToolImplementationBackendSchema {
    pub fn label(self) -> &'static str {
        match self {
            ToolImplementationBackendSchema::Native => "native",
            ToolImplementationBackendSchema::Mcp => "mcp",
            ToolImplementationBackendSchema::Builtin => "builtin",
            ToolImplementationBackendSchema::Disabled => "disabled",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AnsiMode {
    #[default]
    SgrOnly,
    Strip,
    Raw,
}

impl AnsiMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            AnsiMode::SgrOnly => "sgr-only",
            AnsiMode::Strip => "strip",
            AnsiMode::Raw => "raw",
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct HumanShellConfig {
    pub enabled: Option<bool>,
    pub default_timeout_secs: Option<u64>,
    pub max_history_entries: Option<usize>,
    pub max_bytes_per_command: Option<usize>,
    pub max_total_bytes: Option<usize>,
    pub ansi: Option<AnsiMode>,
    pub confirm_dangerous: Option<bool>,
    pub auto_promote_bangbang: Option<bool>,
}

impl HumanShellConfig {
    pub fn enabled(&self) -> bool {
        self.enabled.unwrap_or(true)
    }

    pub fn default_timeout_secs(&self) -> u64 {
        self.default_timeout_secs.unwrap_or(300)
    }

    pub fn max_history_entries(&self) -> usize {
        self.max_history_entries.unwrap_or(100)
    }

    pub fn max_bytes_per_command(&self) -> usize {
        self.max_bytes_per_command.unwrap_or(1_000_000)
    }

    pub fn max_total_bytes(&self) -> usize {
        self.max_total_bytes.unwrap_or(8_000_000)
    }

    pub fn ansi(&self) -> AnsiMode {
        self.ansi.unwrap_or_default()
    }

    pub fn confirm_dangerous(&self) -> bool {
        self.confirm_dangerous.unwrap_or(true)
    }

    pub fn auto_promote_bangbang(&self) -> bool {
        self.auto_promote_bangbang.unwrap_or(true)
    }

    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();

        if let Some(0) = self.default_timeout_secs {
            errors.push("human_shell.default_timeout_secs cannot be 0".to_string());
        }
        if let Some(t) = self.default_timeout_secs {
            if t > 3600 {
                errors.push("human_shell.default_timeout_secs exceeds 1 hour".to_string());
            }
        }
        if let Some(0) = self.max_history_entries {
            errors.push("human_shell.max_history_entries cannot be 0".to_string());
        }
        if let Some(n) = self.max_history_entries {
            if n > 10_000 {
                errors.push("human_shell.max_history_entries exceeds 10,000".to_string());
            }
        }
        if let Some(0) = self.max_bytes_per_command {
            errors.push("human_shell.max_bytes_per_command cannot be 0".to_string());
        }
        if let Some(b) = self.max_bytes_per_command {
            if b > 100_000_000 {
                errors.push("human_shell.max_bytes_per_command exceeds 100MB".to_string());
            }
        }
        if let Some(0) = self.max_total_bytes {
            errors.push("human_shell.max_total_bytes cannot be 0".to_string());
        }
        if let Some(b) = self.max_total_bytes {
            if b > 1_000_000_000 {
                errors.push("human_shell.max_total_bytes exceeds 1GB".to_string());
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
    /// Merge a later config layer into this one: every top-level field
    /// that is set in `other` wins. Nested blocks are replaced wholesale
    /// (a block you specify overrides the whole block, it does not
    /// merge key-by-key with the layer beneath it).
    pub fn merge(&mut self, other: &Self) {
        if other.enabled.is_some() {
            self.enabled.clone_from(&other.enabled);
        }
        if other.default_timeout_secs.is_some() {
            self.default_timeout_secs
                .clone_from(&other.default_timeout_secs);
        }
        if other.max_history_entries.is_some() {
            self.max_history_entries
                .clone_from(&other.max_history_entries);
        }
        if other.max_bytes_per_command.is_some() {
            self.max_bytes_per_command
                .clone_from(&other.max_bytes_per_command);
        }
        if other.max_total_bytes.is_some() {
            self.max_total_bytes.clone_from(&other.max_total_bytes);
        }
        if other.ansi.is_some() {
            self.ansi.clone_from(&other.ansi);
        }
        if other.confirm_dangerous.is_some() {
            self.confirm_dangerous.clone_from(&other.confirm_dangerous);
        }
        if other.auto_promote_bangbang.is_some() {
            self.auto_promote_bangbang
                .clone_from(&other.auto_promote_bangbang);
        }
    }
}

/// Projection policy for shell command output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProjectionPolicyKind {
    /// Raw output only, minimal safety truncation, no redaction.
    Off,
    /// Native projectors + conservative fallbacks. Default.
    #[default]
    Safe,
    /// RTK backend (config only for now, falls back to safe).
    Rtk,
    /// Smaller budgets, more truncation.
    Aggressive,
}

/// Redaction policy for model-visible command output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProjectionRedactPolicy {
    /// Never redact model-visible output.
    Off,
    /// Redact only for ModelContext target. Default.
    #[default]
    ModelOnly,
    /// Redact for all targets.
    All,
}

/// RTK sub-configuration (used when projection = "rtk").
#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct ShellOutputRtkConfig {
    pub enabled: Option<bool>,
    pub path: Option<String>,
    pub eligible_only: Option<bool>,
    pub timeout_ms: Option<u64>,
    pub allow_side_effecting_commands: Option<bool>,
}

/// Per-command projection rule override.
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct ShellOutputRuleConfig {
    /// Glob pattern to match commands (e.g., "cargo test*").
    pub pattern: String,
    /// Projector name to use for matching commands.
    pub projector: Option<String>,
    /// Override max tokens for model output.
    pub max_model_output_tokens: Option<usize>,
    /// Override max bytes for output.
    pub max_output_bytes: Option<usize>,
}

/// Shell output projection configuration.
#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct ShellOutputConfig {
    /// Projection policy: off | safe | rtk | aggressive (default: safe).
    pub projection: Option<ProjectionPolicyKind>,
    /// Whether to retain raw output for expansion handles (default: true).
    pub retain_raw: Option<bool>,
    /// Redaction policy for model-visible output (default: model_only).
    pub redact_model_visible_output: Option<ProjectionRedactPolicy>,
    /// Max tokens for model-facing projection (default: 4000).
    pub max_model_output_tokens: Option<usize>,
    /// Max bytes for TUI transcript projection (default: 200000).
    pub max_tui_output_bytes: Option<usize>,
    /// Show projection metadata in TUI (default: true).
    pub show_projection_metadata: Option<bool>,
    /// Prefer native projectors over generic fallbacks (default: true).
    pub prefer_native_projectors: Option<bool>,
    /// RTK sub-configuration (only used when projection = "rtk").
    pub rtk: Option<ShellOutputRtkConfig>,
    /// Per-command projection rules.
    pub rules: Option<Vec<ShellOutputRuleConfig>>,
}

impl ShellOutputConfig {
    pub fn projection_kind(&self) -> ProjectionPolicyKind {
        self.projection.unwrap_or_default()
    }

    pub fn retain_raw(&self) -> bool {
        self.retain_raw.unwrap_or(true)
    }

    pub fn redact_policy(&self) -> ProjectionRedactPolicy {
        self.redact_model_visible_output.unwrap_or_default()
    }

    pub fn max_model_output_tokens(&self) -> usize {
        self.max_model_output_tokens.unwrap_or(4000)
    }

    pub fn max_tui_output_bytes(&self) -> usize {
        self.max_tui_output_bytes.unwrap_or(200_000)
    }

    pub fn show_projection_metadata(&self) -> bool {
        self.show_projection_metadata.unwrap_or(true)
    }

    pub fn prefer_native_projectors(&self) -> bool {
        self.prefer_native_projectors.unwrap_or(true)
    }

    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();

        if let Some(0) = self.max_model_output_tokens {
            errors.push("shell.output.max_model_output_tokens cannot be 0".to_string());
        }
        if let Some(t) = self.max_model_output_tokens {
            if t > 100_000 {
                errors.push("shell.output.max_model_output_tokens exceeds 100,000".to_string());
            }
        }
        if let Some(0) = self.max_tui_output_bytes {
            errors.push("shell.output.max_tui_output_bytes cannot be 0".to_string());
        }
        if let Some(b) = self.max_tui_output_bytes {
            if b > 10_000_000 {
                errors.push("shell.output.max_tui_output_bytes exceeds 10MB".to_string());
            }
        }
        if let Some(ref rtk) = self.rtk {
            if let Some(0) = rtk.timeout_ms {
                errors.push("shell.output.rtk.timeout_ms cannot be 0".to_string());
            }
            if let Some(t) = rtk.timeout_ms {
                if t > 60_000 {
                    errors.push("shell.output.rtk.timeout_ms exceeds 60s".to_string());
                }
            }
            if let Some(ref path) = rtk.path {
                if path.is_empty() {
                    errors.push("shell.output.rtk.path cannot be empty".to_string());
                }
            }
        }
        if self.projection == Some(ProjectionPolicyKind::Off) && self.retain_raw == Some(false) {
            errors.push(
                "shell.output: projection=off with retain_raw=false risks unbounded output"
                    .to_string(),
            );
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

/// Top-level shell configuration.
#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct ShellConfig {
    pub output: Option<ShellOutputConfig>,
    /// Explicit native Windows shell for model shell commands. `None` uses
    /// the platform default; shell selection never changes structured argv.
    pub windows_shell: Option<WindowsShellKind>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum WindowsShellKind {
    #[serde(rename = "powershell")]
    PowerShell,
    #[serde(rename = "cmd")]
    Cmd,
    #[serde(rename = "git-bash")]
    GitBash,
    #[serde(rename = "wsl")]
    Wsl,
}

impl ShellConfig {
    /// Merge a later config layer into this one: every top-level field
    /// that is set in `other` wins. Nested blocks are replaced wholesale
    /// (a block you specify overrides the whole block, it does not
    /// merge key-by-key with the layer beneath it).
    pub fn merge(&mut self, other: &Self) {
        if other.output.is_some() {
            self.output.clone_from(&other.output);
        }
        if other.windows_shell.is_some() {
            self.windows_shell = other.windows_shell;
        }
    }
}

/// Configuration for eggsact-backed deterministic tools.
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct DeterministicToolsConfig {
    /// Enable deterministic tools.
    pub enabled: bool,
    /// Backend type: "native" or "disabled".
    pub backend: String,
    /// Eggsact profile name.
    pub profile: String,
    /// Tool audience for model-facing calls.
    pub model_audience: String,
    /// Tool audience for harness-side calls.
    pub harness_audience: String,
    /// Expose expert-tier tools to the model.
    pub expose_expert_tools: bool,
    /// Maximum output characters before truncation.
    pub max_output_chars: usize,
}

impl Default for DeterministicToolsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            backend: "native".to_string(),
            profile: "codegg_core".to_string(),
            model_audience: "model".to_string(),
            harness_audience: "harness".to_string(),
            expose_expert_tools: false,
            max_output_chars: 12_000,
        }
    }
}

impl DeterministicToolsConfig {
    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();

        if self.backend != "native" && self.backend != "disabled" {
            errors.push(format!(
                "invalid deterministic_tools.backend: '{}' (expected 'native' or 'disabled')",
                self.backend
            ));
        }

        if self.profile.trim().is_empty() {
            errors.push(format!(
                "invalid deterministic_tools.profile: '{}' (profile names are validated by the linked eggsact runtime)",
                self.profile
            ));
        }

        if self.model_audience != "model" && self.model_audience != "harness" {
            errors.push(format!(
                "invalid deterministic_tools.model_audience: '{}' (expected 'model' or 'harness')",
                self.model_audience
            ));
        }
        if self.harness_audience != "harness" && self.harness_audience != "model" {
            errors.push(format!(
                "invalid deterministic_tools.harness_audience: '{}' (expected 'harness' or 'model')",
                self.harness_audience
            ));
        }

        if self.max_output_chars == 0 {
            errors.push("deterministic_tools.max_output_chars must be > 0".into());
        }
        if self.max_output_chars > 1_000_000 {
            errors.push(format!(
                "deterministic_tools.max_output_chars ({}) exceeds maximum of 1,000,000",
                self.max_output_chars
            ));
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

/// Configuration for command intent classification and routing.
///
/// **Observe-only invariant**: Setting `route_safe_commands = true` alone does
/// NOT enable active execution routing. The `mode` field controls whether
/// classification produces metadata only (Observe, default) or actively routes
/// commands to structured backends (Active).
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct CommandIntentConfig {
    /// Operating mode: `observe` (metadata only, raw shell) or `active` (active routing).
    /// Default: `observe`.
    pub mode: Option<CommandIntentMode>,
    /// Enable safe command routing (master toggle for family-level enablement).
    /// Controls metadata annotation (`routing: enabled/disabled`) in observe mode.
    /// Does NOT enable active routing — use `mode` for that.
    pub route_safe_commands: Option<bool>,
    /// Route level for test commands.
    pub route_tests: Option<RouteLevel>,
    /// Route level for read-only git commands.
    pub route_git_read: Option<RouteLevel>,
    /// Route level for safe search/list/read commands.
    pub route_search: Option<RouteLevel>,
    /// Route level for Python commands.
    pub route_python: Option<RouteLevel>,
    /// Route level for build commands (cargo build, make, etc.).
    pub route_build: Option<RouteLevel>,
    /// Route level for lint commands (cargo clippy, etc.).
    pub route_lint: Option<RouteLevel>,
    /// Route level for format commands (cargo fmt, etc.).
    pub route_format: Option<RouteLevel>,
    /// Track U: local-mutating git operations (add, commit, branch create/switch,
    /// stash push/apply/pop, restore, merge, rebase, cherry-pick, revert).
    /// Default: `off` (conservative). These operations are available via the
    /// typed `git` tool action API; command-intent routing only promotes
    /// bash-originated simple mutations when explicitly enabled.
    pub route_git_local_mutation: Option<RouteLevel>,
    /// Phase E: network git operations (fetch, pull, push, remote).
    /// Default: `off` (these operations are always available via the
    /// typed `git` tool action API; command-intent routing only routes
    /// when this is set to `observe` or `active`).
    pub route_git_network: Option<RouteLevel>,
    /// Phase E: destructive git operations (reset, clean).
    /// Default: `off`.
    pub route_git_destructive: Option<RouteLevel>,
}

impl Default for CommandIntentConfig {
    fn default() -> Self {
        Self {
            mode: Some(CommandIntentMode::Observe),
            route_safe_commands: Some(false),
            route_tests: None,
            route_git_read: None,
            route_search: None,
            route_python: None,
            route_build: None,
            route_lint: None,
            route_format: None,
            route_git_local_mutation: None,
            route_git_network: None,
            route_git_destructive: None,
        }
    }
}

impl CommandIntentConfig {
    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();

        let family_active = [
            self.route_tests.as_ref(),
            self.route_git_read.as_ref(),
            self.route_search.as_ref(),
            self.route_python.as_ref(),
            self.route_build.as_ref(),
            self.route_lint.as_ref(),
            self.route_format.as_ref(),
            self.route_git_local_mutation.as_ref(),
            self.route_git_network.as_ref(),
            self.route_git_destructive.as_ref(),
        ]
        .iter()
        .any(|lvl| matches!(lvl, Some(RouteLevel::Active)));

        if family_active && !self.is_active_mode() {
            errors.push(
                "command_intent: one or more families have Active level but global mode is not Active"
                    .to_string(),
            );
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    /// Returns the effective intent mode, defaulting to Observe.
    pub fn mode(&self) -> CommandIntentMode {
        self.mode.unwrap_or(CommandIntentMode::Observe)
    }

    /// Returns true if the mode is Active (or the deprecated Route alias).
    pub fn is_active_mode(&self) -> bool {
        matches!(
            self.mode(),
            CommandIntentMode::Active | CommandIntentMode::Route
        )
    }

    /// Returns true if the mode is Route (deprecated alias for Active).
    /// Prefer `is_active_mode()` for new code.
    pub fn is_route_mode(&self) -> bool {
        self.is_active_mode()
    }

    /// Returns the effective `RouteLevel` for a given family.
    ///
    /// If the family has a specific override, that is used. Otherwise,
    /// the global mode determines the default:
    /// - `Active` mode → `RouteLevel::Active`
    /// - `Observe` mode → `RouteLevel::Observe`
    pub fn family_level(&self, family: CommandIntentFamily) -> RouteLevel {
        let family_override = match family {
            CommandIntentFamily::Tests => self.route_tests,
            CommandIntentFamily::GitRead => self.route_git_read,
            CommandIntentFamily::GitLocalMutation => self.route_git_local_mutation,
            CommandIntentFamily::GitNetwork => self.route_git_network,
            CommandIntentFamily::GitDestructive => self.route_git_destructive,
            CommandIntentFamily::Search => self.route_search,
            CommandIntentFamily::Python => self.route_python,
            CommandIntentFamily::Build => self.route_build,
            CommandIntentFamily::Lint => self.route_lint,
            CommandIntentFamily::Format => self.route_format,
        };
        family_override.unwrap_or_else(|| match self.mode() {
            CommandIntentMode::Active | CommandIntentMode::Route => RouteLevel::Active,
            CommandIntentMode::Observe => RouteLevel::Observe,
        })
    }

    /// Returns true if metadata annotation is enabled for the given family.
    ///
    /// Requires `route_safe_commands = true` AND the family's effective level
    /// is not `Off`.
    pub fn is_enabled(&self, family: CommandIntentFamily) -> bool {
        let master = self.route_safe_commands.unwrap_or(false);
        if !master {
            return false;
        }
        !matches!(self.family_level(family), RouteLevel::Off)
    }

    /// Returns true if active routing is enabled for a specific family.
    ///
    /// Requires global mode == Active AND family effective level == Active.
    pub fn is_active_for_family(&self, family: CommandIntentFamily) -> bool {
        if !self.is_active_mode() {
            return false;
        }
        matches!(self.family_level(family), RouteLevel::Active)
    }
    /// Merge a later config layer into this one: every top-level field
    /// that is set in `other` wins. Nested blocks are replaced wholesale
    /// (a block you specify overrides the whole block, it does not
    /// merge key-by-key with the layer beneath it).
    pub fn merge(&mut self, other: &Self) {
        if other.mode.is_some() {
            self.mode.clone_from(&other.mode);
        }
        if other.route_safe_commands.is_some() {
            self.route_safe_commands
                .clone_from(&other.route_safe_commands);
        }
        if other.route_tests.is_some() {
            self.route_tests.clone_from(&other.route_tests);
        }
        if other.route_git_read.is_some() {
            self.route_git_read.clone_from(&other.route_git_read);
        }
        if other.route_search.is_some() {
            self.route_search.clone_from(&other.route_search);
        }
        if other.route_python.is_some() {
            self.route_python.clone_from(&other.route_python);
        }
        if other.route_build.is_some() {
            self.route_build.clone_from(&other.route_build);
        }
        if other.route_lint.is_some() {
            self.route_lint.clone_from(&other.route_lint);
        }
        if other.route_format.is_some() {
            self.route_format.clone_from(&other.route_format);
        }
        if other.route_git_local_mutation.is_some() {
            self.route_git_local_mutation
                .clone_from(&other.route_git_local_mutation);
        }
        if other.route_git_network.is_some() {
            self.route_git_network.clone_from(&other.route_git_network);
        }
        if other.route_git_destructive.is_some() {
            self.route_git_destructive
                .clone_from(&other.route_git_destructive);
        }
    }
}

/// Command intent routing families for config-gated routing.
///
/// Track U split the Git families so local mutations, network operations,
/// and destructive operations can be gated independently. `GitRead` remains
/// the read-only family; the three new families cover the mutating surfaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommandIntentFamily {
    Tests,
    GitRead,
    /// Local-mutating git operations (add, commit, branch create/switch,
    /// restore, stash push/apply/pop, merge, rebase, cherry-pick, revert).
    /// Operations that touch only the local repository — no network and no
    /// destructive scope.
    GitLocalMutation,
    /// Network git operations (fetch, pull, push, remote *).
    /// Operations that talk to a remote.
    GitNetwork,
    /// Destructive git operations (reset --hard/merge/keep, clean -f,
    /// force push, destructive branch/tag deletion).
    /// Operations that may discard history or worktree state.
    GitDestructive,
    Search,
    Python,
    Build,
    Lint,
    Format,
}

/// Per-family route level controlling how commands in a family are handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RouteLevel {
    /// No routing, no metadata annotation.
    Off,
    /// Metadata annotation only (default for enabled families).
    #[default]
    Observe,
    /// Active routing to structured backends.
    Active,
}

/// Controls whether command intent classification produces metadata only (Observe)
/// or actively routes execution to structured backends (Active).
///
/// **Observe mode** (default): Classifies commands, computes routing metadata,
/// and appends it to model-visible output. All commands execute via raw shell.
///
/// **Active mode**: Routes commands to structured backends. Per-family control
/// via `RouteLevel` on each family field.
///
/// **Route** is a deprecated alias for Active, kept for deserialization
/// compatibility with existing configs.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandIntentMode {
    /// Metadata only, raw shell execution. Safe default.
    #[default]
    Observe,
    /// Active routing to structured backends.
    Active,
    /// Deprecated alias for `Active`. Deserializes from `"route"` but
    /// serializes as `"active"`.
    #[serde(rename = "route", skip_serializing)]
    Route,
}

/// Configuration for harness-side eggsact preflight checks.
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct PreflightConfig {
    /// Enable preflight checks.
    pub enabled: Option<bool>,
    /// Operating mode: off, observe, warn, block_on_definite.
    pub mode: Option<PreflightMode>,
    /// Enable patch/edit preflights.
    pub patch: Option<bool>,
    /// Enable config write preflights.
    pub config: Option<bool>,
    /// Enable shell command preflights.
    pub shell: Option<bool>,
    /// Enable unicode/identifier safety checks.
    pub unicode: Option<bool>,
    /// Log findings to tracing.
    pub log_findings: Option<bool>,
    /// Include findings in model-visible tool output.
    pub model_visible_findings: Option<bool>,
}

impl Default for PreflightConfig {
    fn default() -> Self {
        Self {
            enabled: Some(true),
            mode: Some(PreflightMode::Warn),
            patch: Some(true),
            config: Some(true),
            shell: Some(true),
            unicode: Some(true),
            log_findings: Some(true),
            model_visible_findings: Some(true),
        }
    }
}

impl PreflightConfig {
    pub fn validate(&self) -> Result<(), Vec<String>> {
        let errors = Vec::new();

        // PreflightMode is an enum so it always deserializes to a valid
        // variant; this block is for forward compatibility.
        if let Some(ref mode) = self.mode {
            let _ = match mode {
                PreflightMode::Off => "off",
                PreflightMode::Observe => "observe",
                PreflightMode::Warn => "warn",
                PreflightMode::BlockOnDefinite => "block_on_definite",
            };
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
    /// Merge a later config layer into this one: every top-level field
    /// that is set in `other` wins. Nested blocks are replaced wholesale
    /// (a block you specify overrides the whole block, it does not
    /// merge key-by-key with the layer beneath it).
    pub fn merge(&mut self, other: &Self) {
        if other.enabled.is_some() {
            self.enabled.clone_from(&other.enabled);
        }
        if other.mode.is_some() {
            self.mode.clone_from(&other.mode);
        }
        if other.patch.is_some() {
            self.patch.clone_from(&other.patch);
        }
        if other.config.is_some() {
            self.config.clone_from(&other.config);
        }
        if other.shell.is_some() {
            self.shell.clone_from(&other.shell);
        }
        if other.unicode.is_some() {
            self.unicode.clone_from(&other.unicode);
        }
        if other.log_findings.is_some() {
            self.log_findings.clone_from(&other.log_findings);
        }
        if other.model_visible_findings.is_some() {
            self.model_visible_findings
                .clone_from(&other.model_visible_findings);
        }
    }
}

/// Preflight operating mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PreflightMode {
    Off,
    Observe,
    Warn,
    BlockOnDefinite,
}

/// User-facing theme configuration.
#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct ThemeConfig {
    pub name: Option<String>,
    pub source: Option<ThemeSourceConfig>,
    pub path: Option<String>,
    pub directories: Option<Vec<String>>,
    pub validate_contrast: Option<bool>,
    pub fallback: Option<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct BrowserConfig {
    pub egress: Option<BrowserEgressConfig>,
    pub allow_hosts: Option<Vec<String>>,
    pub executable: Option<String>,
    pub headless: Option<String>,
    pub idle_timeout_secs: Option<u64>,
    pub viewport: Option<String>,
    pub review: Option<BrowserReviewConfig>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct BrowserReviewConfig {
    pub viewports: Option<Vec<String>>,
    pub overflow_tolerance_px: Option<f64>,
    pub max_viewports: Option<u8>,
    pub max_offenders: Option<u8>,
    pub console_sample_limit: Option<u8>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BrowserEgressConfig {
    Public,
    LocalOnly,
}

/// User-facing status line configuration.
#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct StatusLineConfig {
    /// The ordered ids of the footer's segments. Absent means the defaults.
    pub segments: Option<Vec<String>>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct SessionPanelConfig {
    /// Ordered section ids; absent keeps the built-in selection.
    pub sections: Option<Vec<String>>,
}

/// Optional `/repos` panel defaults (ADR-0103 D7).
///
/// Unknown or malformed values never fail config parsing; the accessor
/// methods resolve the documented fallbacks instead.
#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct ReposConfig {
    /// Default worktree choice in the new-session box: `new` (default) or
    /// `local`. Any other value falls back to `new`.
    pub new_session_worktree: Option<String>,
    /// Preferred base branch for `New worktree` (default `main`). Absent or
    /// blank falls back to `main`, then the repository default/current branch.
    pub new_session_branch: Option<String>,
    /// Optional repository selector (project id or repository label) that
    /// pre-selects a repository in the new-session box.
    pub default_repository: Option<String>,
}

impl ReposConfig {
    /// Resolve the default new-session worktree kind: `new` unless the
    /// configuration explicitly says `local`.
    pub fn new_session_worktree_kind(&self) -> &'static str {
        match self
            .new_session_worktree
            .as_deref()
            .map(|value| value.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("local") => "local",
            _ => "new",
        }
    }

    /// Resolve the configured base branch name, falling back to `main`.
    pub fn new_session_branch_name(&self) -> String {
        self.new_session_branch
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| "main".to_string())
    }

    /// Resolve the optional configured repository selector; blank is absent.
    pub fn default_repository_selector(&self) -> Option<&str> {
        self.default_repository
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ThemeSourceConfig {
    Auto,
    Builtin,
    Native,
    Halloy,
}

impl Default for ResearchAutoTriggerConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            min_confidence: 0.7,
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct ResearchAutoTriggerConfig {
    pub enabled: bool,
    /// Minimum confidence (0.0-1.0) at which to inject the hint.
    pub min_confidence: f32,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct SearchProviderConfig {
    pub provider: Option<String>,
    pub api_key: Option<String>,
}

static STAGING_SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Replace `path` with `content` in one step: a plain write truncates first,
/// so two writers leave a document that parses as neither.
pub(crate) fn write_atomic(path: &std::path::Path, content: &str) -> std::io::Result<()> {
    use std::io::Write;

    let directory = path.parent().unwrap_or_else(|| std::path::Path::new("."));
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "config".to_string());
    let sequence = STAGING_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let staging = directory.join(format!(".{name}.tmp-{}-{sequence}", std::process::id()));

    let written = std::fs::File::create(&staging).and_then(|mut file| {
        file.write_all(content.as_bytes())?;
        file.sync_all()
    });
    if let Err(error) = written {
        let _ = std::fs::remove_file(&staging);
        return Err(error);
    }

    if let Err(error) = std::fs::rename(&staging, path) {
        let _ = std::fs::remove_file(&staging);
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notifications_cross_session_is_additive_and_defaults_absent() {
        let absent: Config = serde_json::from_str("{}").expect("empty config parses");
        assert!(absent.notifications.is_none());

        let empty_block: Config =
            serde_json::from_str(r#"{"notifications":{}}"#).expect("empty block parses");
        assert_eq!(
            empty_block.notifications.and_then(|n| n.cross_session),
            None
        );

        let disabled: Config = serde_json::from_str(r#"{"notifications":{"cross_session":false}}"#)
            .expect("cross_session false parses");
        assert_eq!(
            disabled.notifications.and_then(|n| n.cross_session),
            Some(false)
        );

        let enabled: Config = serde_json::from_str(r#"{"notifications":{"cross_session":true}}"#)
            .expect("cross_session true parses");
        assert_eq!(
            enabled.notifications.and_then(|n| n.cross_session),
            Some(true)
        );
    }

    #[test]
    fn advisor_config_is_additive_and_distinct_from_tool_advisor() {
        let absent: Config = serde_json::from_str("{}").expect("empty config parses");
        assert!(absent.advisor.is_none());

        let defaults = AdvisorConfig::default();
        assert_eq!(defaults.resolved_deadline_ms(), 300_000);
        assert_eq!(defaults.resolved_max_output_chars(), 6_000);

        let low = AdvisorConfig {
            deadline_ms: Some(1),
            max_output_chars: Some(1),
            ..Default::default()
        };
        assert_eq!(low.resolved_deadline_ms(), 30_000);
        assert_eq!(low.resolved_max_output_chars(), 1_000);

        let high = AdvisorConfig {
            deadline_ms: Some(u64::MAX),
            max_output_chars: Some(usize::MAX),
            ..Default::default()
        };
        assert_eq!(high.resolved_deadline_ms(), 300_000);
        assert_eq!(high.resolved_max_output_chars(), 16_384);

        let legacy: Config = serde_json::from_str(
            r#"{"advisor":{"model":"fixture/reviewer","max_consultations_per_turn":2}}"#,
        )
        .expect("the removed legacy count is ignored");
        let legacy_advisor = legacy.advisor.expect("advisor block is retained");
        assert_eq!(
            legacy_advisor.resolved_model().as_deref(),
            Some("fixture/reviewer")
        );
        assert!(serde_json::to_value(legacy_advisor)
            .expect("advisor config serializes")
            .get("max_consultations_per_turn")
            .is_none());

        let both: Config = serde_json::from_str(
            r#"{"advisor":{"model":"fixture/reviewer","reasoning_effort":"high","thinking_budget":512},"tool_advisor":{"enabled":true}}"#
        ).expect("both independent config sections parse");
        assert_eq!(
            both.advisor
                .as_ref()
                .and_then(|v| v.resolved_model())
                .as_deref(),
            Some("fixture/reviewer")
        );
        assert_eq!(
            both.advisor
                .as_ref()
                .and_then(|v| v.reasoning_effort.as_deref()),
            Some("high")
        );
        assert_eq!(
            both.advisor.as_ref().and_then(|v| v.thinking_budget),
            Some(512)
        );
        assert_eq!(
            both.tool_advisor.as_ref().and_then(|v| v.enabled),
            Some(true)
        );
    }

    fn valid_discovery_root(path: &str, id: &str) -> DiscoveryRootConfig {
        DiscoveryRootConfig {
            id: Some(id.to_string()),
            path: Some(path.to_string()),
            ..Default::default()
        }
    }

    #[test]
    fn retired_keys_and_provider_refresh_alias_preserve_compatibility() {
        let config: TaskStatePolicyConfig =
            serde_json::from_str(r#"{"update_frequency":"never","subagent_todo_access":"none"}"#)
                .expect("removed unknown config key remains backward compatible");

        assert_eq!(config.subagent_todo_access, Some(SubagentTodoAccess::None));
        assert_eq!(config.max_total_items, None);
        {
            const POLICY: &str = r#"{"background_refresh":true,"max_concurrent_refreshes":2,"global_refresh_cap":7,"refresh_connect_timeout_ms":1100,"refresh_read_timeout_ms":2200,"refresh_overall_timeout_ms":3300,"health_stale_after_ms":4400,"refresh_backoff_base_ms":5500}"#;
            let legacy: Config =
                serde_json::from_str(&format!(r#"{{"provider_connections":{POLICY}}}"#))
                    .expect("legacy refresh key remains accepted");
            let canonical: Config =
                serde_json::from_str(&format!(r#"{{"provider_refresh":{POLICY}}}"#))
                    .expect("canonical refresh key parses");
            assert_eq!(legacy, canonical);
            let serialized = serde_json::to_value(legacy).expect("config serializes");
            assert_eq!(
                serialized["provider_refresh"],
                serde_json::from_str::<serde_json::Value>(POLICY)
                    .expect("all eight policy values parse"),
                "all eight legacy policy values are retained"
            );
            assert!(serialized.get("provider_connections").is_none());
            assert_eq!(
                CONFIG_VERSION, "1",
                "this alias does not require a version bump"
            );
        }
    }

    #[test]
    fn critical_command_deny_gate_preserves_presence() {
        let omitted: SecurityGateConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(omitted.deny_critical_commands, None);
        let explicit: SecurityGateConfig =
            serde_json::from_str(r#"{"deny_critical_commands":true}"#).unwrap();
        assert_eq!(explicit.deny_critical_commands, Some(true));
    }

    #[test]
    fn subagent_delegation_bounds_deserialize_additively() {
        let config: Config = serde_json::from_str(
            r#"{
                "subagent": {
                    "enabled": true,
                    "max_concurrent": 2,
                    "max_depth": 3,
                    "allowed_agents": ["general", "explore"],
                    "denied_agents": ["build"],
                    "max_direct_children": 4,
                    "max_active_descendants": 5,
                    "max_total_child_tool_calls": 40,
                    "wall_clock_timeout_secs": 1200
                }
            }"#,
        )
        .expect("delegation config should deserialize");
        let subagent = config.subagent.expect("subagent config");
        assert_eq!(subagent.enabled, Some(true));
        assert_eq!(subagent.max_depth, Some(3));
        assert_eq!(subagent.max_direct_children, Some(4));
        assert_eq!(subagent.max_active_descendants, Some(5));
        assert_eq!(subagent.max_total_child_tool_calls, Some(40));
        assert_eq!(subagent.wall_clock_timeout_secs, Some(1200));
        assert!(subagent.validate().is_ok());
        let omitted: SubagentConfig = serde_json::from_str("{}").expect("omitted config");
        assert_eq!(omitted.wall_clock_timeout_secs, None);
        assert!(omitted.validate().is_ok());
    }

    #[test]
    fn subagent_wall_clock_floor_and_execution_caps_are_opt_in() {
        let short: SubagentConfig =
            serde_json::from_str(r#"{"wall_clock_timeout_secs": 600}"#).unwrap();
        assert!(short
            .validate()
            .expect_err("a short wall clock is refused")
            .iter()
            .any(|error| error.contains("at least 1200")));

        let config: Config = serde_json::from_str(
            r#"{"execution":{"max_turns":3,"max_tool_calls":8,"max_tokens":99,"wall_clock_timeout_secs":1200}}"#,
        )
        .unwrap();
        let execution = config.execution.expect("execution config");
        assert_eq!(execution.max_turns, Some(3));
        assert_eq!(execution.max_tool_calls, Some(8));
        assert_eq!(execution.max_tokens, Some(99));
        assert_eq!(execution.wall_clock_timeout_secs, Some(1200));
        assert!(execution.validate().is_ok());

        let unbounded: Config = serde_json::from_str("{}").unwrap();
        assert!(unbounded.execution.is_none());
    }

    #[test]
    fn discovery_defaults_are_disabled_and_bounded() {
        let config = DiscoveryConfig::default();
        assert!(!config.enabled());
        assert!(config.roots().is_empty());
        assert_eq!(config.max_concurrent_scans(), 1);

        let root = DiscoveryRootConfig::default();
        assert_eq!(root.mode(), DiscoveryMode::Git);
        assert_eq!(root.max_depth(), 4);
        assert_eq!(root.max_visited_entries(), 10_000);
        assert_eq!(root.max_candidates(), 1_000);
        assert_eq!(root.max_elapsed_ms(), 10_000);
        assert_eq!(root.stat_concurrency(), 4);
        assert_eq!(root.git_probe_concurrency(), 2);
        assert!(!root.include_hidden());
        assert_eq!(root.symlink_policy(), SymlinkPolicy::NoFollow);
    }

    #[test]
    fn discovery_config_is_serde_compatible() {
        let config: Config = serde_json::from_str(
            r#"{
                "discovery": {
                    "enabled": true,
                    "max_concurrent_scans": 2,
                    "roots": [{
                        "id": "work",
                        "path": "/workspaces",
                        "mode": "mixed",
                        "symlink_policy": "follow_within_root",
                        "max_entries": 2000,
                        "ignore_patterns": ["target"]
                    }]
                }
            }"#,
        )
        .expect("discovery config should deserialize");
        let discovery = config.discovery.expect("discovery section");
        assert!(discovery.enabled());
        assert_eq!(discovery.max_concurrent_scans(), 2);
        let root = &discovery.roots()[0];
        assert_eq!(root.mode(), DiscoveryMode::Mixed);
        assert_eq!(root.symlink_policy(), SymlinkPolicy::FollowWithinRoot);
        assert_eq!(root.max_visited_entries(), 2_000);
        assert_eq!(root.ignore_patterns(), vec!["target"]);
    }

    #[test]
    fn discovery_validation_rejects_unsafe_text_and_bounds() {
        let root = DiscoveryRootConfig {
            id: Some("bad\0id".to_string()),
            name: Some("x".repeat(MAX_DISCOVERY_ROOT_NAME_BYTES + 1)),
            path: Some("/tmp/work\nspace".to_string()),
            revision: Some(0),
            max_depth: Some(0),
            max_visited_entries: Some(2),
            max_candidates: Some(3),
            max_elapsed_ms: Some(0),
            stat_concurrency: Some(0),
            git_probe_concurrency: Some(33),
            ignore: Some(vec![String::new()]),
            ..Default::default()
        };
        let errors = root.validate().expect_err("invalid discovery root");
        assert!(errors.iter().any(|error| error.contains("control")));
        assert!(errors.iter().any(|error| error.contains("maximum length")));
        assert!(errors.iter().any(|error| error.contains("revision")));
        assert!(errors.iter().any(|error| error.contains("max_depth")));
        assert!(errors
            .iter()
            .any(|error| error.contains("max_candidates cannot exceed")));
        assert!(errors.iter().any(|error| error.contains("max_elapsed_ms")));
        assert!(errors
            .iter()
            .any(|error| error.contains("stat_concurrency")));
        assert!(errors
            .iter()
            .any(|error| error.contains("git_probe_concurrency")));
        assert!(errors.iter().any(|error| error.contains("ignore[0]")));
    }

    #[test]
    fn discovery_validation_rejects_duplicate_and_overlapping_roots() {
        let config = DiscoveryConfig {
            enabled: Some(true),
            roots: Some(vec![
                valid_discovery_root("/tmp/projects", "one"),
                valid_discovery_root("/tmp/projects/child", "two"),
                valid_discovery_root("/tmp/other", "one"),
            ]),
            ..Default::default()
        };
        let errors = config.validate().expect_err("overlapping roots");
        assert!(errors
            .iter()
            .any(|error| error.contains("overlapping paths")));
        assert!(errors.iter().any(|error| error.contains("duplicate id")));
    }

    #[test]
    fn connection_declaration_minimum_fields_validate() {
        let config: Config = serde_json::from_str(
            r#"{"connections":{"work-anthropic":{"provider_kind":"anthropic","endpoint":"https://api.anthropic.com","auth":{"type":"stored"}}}}"#,
        )
        .expect("minimal declaration parses");
        config
            .validate()
            .unwrap_or_else(|errors| panic!("minimal declaration should validate: {errors:?}"));
        let resolved = config.connections.as_ref().unwrap()["work-anthropic"]
            .resolve("work-anthropic", None, None)
            .expect("minimal declaration resolves");
        assert_eq!(resolved.display_name.as_deref(), Some("work-anthropic"));
        assert_eq!(resolved.tls_policy, Some(ConnectionTlsPolicy::Required));
        assert_eq!(resolved.enabled, Some(true));
        assert_eq!(
            resolved.auth,
            Some(AuthConfig::Stored {
                account_id: Some("work-anthropic".to_string())
            })
        );
    }

    /// The endpoint is required in the file. A declaration that names a
    /// provider but no address is not a connection the daemon can resolve, so
    /// the file refuses it rather than letting the row supply one.
    #[test]
    fn connection_declaration_requires_an_endpoint() {
        let config: Config = serde_json::from_str(
            r#"{"connections":{"work-anthropic":{"provider_kind":"anthropic","auth":{"type":"stored"}}}}"#,
        )
        .expect("endpoint-free declaration parses");
        let errors = config
            .validate()
            .expect_err("a declaration without an endpoint must be refused");
        assert!(
            errors.iter().any(|error| error.contains("endpoint")),
            "the missing field is named: {errors:?}"
        );
    }

    #[test]
    fn connection_declaration_scope_can_be_layer_aware() {
        let config: Config = serde_json::from_str(
            r#"{"connections":{"work-anthropic":{"provider_kind":"anthropic","display_name":"work-anthropic","endpoint":"https://api.anthropic.com","tls_policy":"required"}}}"#,
        )
        .expect("scope-free declaration parses");
        config
            .validate()
            .unwrap_or_else(|errors| panic!("merged validation cannot require scope: {errors:?}"));
        let declaration = &config.connections.as_ref().unwrap()["work-anthropic"];
        let global = declaration
            .resolve(
                "work-anthropic",
                Some(crate::ConfigLayerKind::Global),
                Some("owner-global"),
            )
            .expect("global layer provides its owner");
        assert_eq!(
            global.scope,
            Some(ConnectionScope {
                kind: ConnectionScopeKind::Personal,
                owner: Some("owner-global".to_string()),
                project_id: None,
                deployment_id: None,
            })
        );
        let project_errors = declaration
            .resolve(
                "work-anthropic",
                Some(crate::ConfigLayerKind::Project),
                None,
            )
            .expect_err("project layer still requires a scope");
        assert!(project_errors
            .iter()
            .any(|error| error.contains("scope is required")));
    }

    #[test]
    fn connection_declaration_rejects_unsafe_display_names() {
        let config: Config = serde_json::from_str(
            r#"{"connections":{"work-anthropic":{"provider_kind":"anthropic","display_name":"Work Anthropic","endpoint":"https://api.anthropic.com","tls_policy":"required","scope":{"kind":"personal","owner":"owner-1"}}}}"#,
        )
        .expect("declaration parses");
        let errors = config
            .validate()
            .expect_err("grammar-unsafe display name must be refused");
        assert!(
            errors.iter().any(|error| error.contains("display_name")),
            "field is named: {errors:?}"
        );
        let defaulted: ConnectionDeclaration = serde_json::from_str(
            r#"{"provider_kind":"anthropic","endpoint":"https://api.anthropic.com"}"#,
        )
        .expect("defaulted declaration parses");
        let resolved = defaulted
            .resolve("work-anthropic", None, None)
            .expect("safe connection id supplies a safe display name");
        assert_eq!(resolved.display_name.as_deref(), Some("work-anthropic"));
        assert!(is_grammar_safe_name(
            resolved.display_name.as_deref().unwrap()
        ));
        assert_eq!(
            resolved.auth,
            Some(AuthConfig::Stored {
                account_id: Some("work-anthropic".to_string())
            })
        );
    }

    #[test]
    fn connection_declaration_rejects_conflicting_account_ids() {
        let config: Config = serde_json::from_str(
            r#"{"connections":{"work-anthropic":{"provider_kind":"anthropic","display_name":"work-anthropic","endpoint":"https://api.anthropic.com","tls_policy":"required","scope":{"kind":"personal","owner":"owner-1"},"auth":{"type":"stored","account_id":"auth-account"},"account_id":"legacy-account"}}}"#,
        )
        .expect("declaration parses");
        let errors = config
            .validate()
            .expect_err("conflicting account ids must be refused");
        assert!(
            errors.iter().any(|error| error.contains("account_id")),
            "field is named: {errors:?}"
        );
    }

    #[test]
    fn connection_declaration_keeps_legacy_account_id_as_stored_auth_fallback() {
        let declaration: ConnectionDeclaration = serde_json::from_str(
            r#"{"provider_kind":"openai","endpoint":"https://example.invalid","auth":{"type":"stored"},"account_id":"legacy-account"}"#,
        )
        .expect("legacy declaration parses");
        let resolved = declaration
            .resolve("work-id", None, None)
            .expect("legacy account fallback resolves");
        assert_eq!(
            resolved.auth,
            Some(AuthConfig::Stored {
                account_id: Some("legacy-account".to_string())
            })
        );
    }

    #[test]
    fn connection_declaration_defaults_http_tls_policy_and_refuses_other_schemes() {
        let http: ConnectionDeclaration = serde_json::from_str(
            r#"{"provider_kind":"openai","endpoint":"http://localhost:1234"}"#,
        )
        .expect("http declaration parses");
        assert_eq!(
            http.resolve("local", None, None)
                .expect("http defaults")
                .tls_policy,
            Some(ConnectionTlsPolicy::Disabled)
        );
        let unsupported: ConnectionDeclaration = serde_json::from_str(
            r#"{"provider_kind":"openai","endpoint":"ftp://localhost/model"}"#,
        )
        .expect("unsupported scheme declaration parses");
        assert!(unsupported
            .resolve("local", None, None)
            .expect_err("unsupported scheme must not resolve")
            .iter()
            .any(|error| error.contains("tls_policy")));
    }

    #[test]
    fn connection_scope_requires_exactly_the_matching_reference() {
        let valid = |scope: serde_json::Value| {
            let config: Config = serde_json::from_value(scope).expect("scope config parses");
            config
                .validate()
                .expect("matching scope reference validates");
        };
        for (kind, reference, value) in [
            ("personal", "owner", "owner-1"),
            ("project", "project_id", "project-1"),
            ("deployment", "deployment_id", "deployment-1"),
        ] {
            valid(serde_json::json!({
                "connections": { "work": {
                    "provider_kind": "openai",
                    "display_name": "work",
                    "endpoint": "https://example.invalid",
                    "tls_policy": "required",
                    "scope": { "kind": kind, reference: value }
                }}
            }));
        }

        for (scope, field) in [
            (serde_json::json!({ "kind": "personal" }), "owner"),
            (
                serde_json::json!({ "kind": "project", "project_id": "p", "owner": "o" }),
                "owner",
            ),
            (
                serde_json::json!({ "kind": "deployment", "deployment_id": "d", "project_id": "p" }),
                "project_id",
            ),
        ] {
            let raw = serde_json::json!({
                "connections": { "bad-id": {
                    "provider_kind": "openai",
                    "display_name": "work",
                    "endpoint": "https://example.invalid",
                    "tls_policy": "required",
                    "scope": scope
                }}
            });
            let config: Config = serde_json::from_value(raw).expect("bad references still parse");
            let errors = config.validate().expect_err("mismatched scope refuses");
            assert!(
                errors
                    .iter()
                    .any(|error| { error.contains("connections.bad-id") && error.contains(field) }),
                "connection id and field are named: {errors:?}"
            );
        }

        let config: Config = serde_json::from_value(serde_json::json!({
            "connections": { "bad.id": {
                "provider_kind": "openai",
                "display_name": "work",
                "endpoint": "https://example.invalid",
                "tls_policy": "required",
                "scope": { "kind": "personal", "owner": "owner-1" }
            }}
        }))
        .expect("dotted id parses as a map key");
        let errors = config.validate().expect_err("dotted id is refused");
        assert!(errors
            .iter()
            .any(|error| error.contains("bad.id") && error.contains("dot")));
    }

    #[test]
    fn config_validation_includes_discovery_and_connection_errors() {
        let config = Config {
            discovery: Some(DiscoveryConfig {
                max_concurrent_scans: Some(0),
                roots: Some(vec![valid_discovery_root("/tmp/projects", "one")]),
                ..Default::default()
            }),
            ..Default::default()
        };
        let errors = config.validate().expect_err("invalid discovery config");
        assert!(errors
            .iter()
            .any(|error| error.contains("discovery.max_concurrent_scans")));
        {
            let config: Config = serde_json::from_str(r#"{"connections":{"work-id":{"provider_kind":"anthropic","display_name":"work","tls_policy":"required","scope":{"kind":"personal","owner":"local-user"}}}}"#)
            .expect("partial declaration remains inspectable");
            let errors = config
                .validate()
                .expect_err("missing endpoint fails validation");
            assert_eq!(
                errors.len(),
                1,
                "one diagnostic is returned per incomplete id"
            );
            assert!(
                errors[0].contains("connections.work-id"),
                "id is named: {errors:?}"
            );
            assert!(errors[0].contains("endpoint"), "field is named: {errors:?}");

            let error =
                serde_json::from_str::<Config>(r#"{"connections":{"bad-id":{"endpont":"typo"}}}"#)
                    .expect_err("unknown declaration field is rejected");
            assert!(
                error.to_string().contains("endpont"),
                "unknown field is named: {error}"
            );
        }
    }

    #[test]
    fn search_config_default_backend_is_eggsearch() {
        let cfg = SearchConfig::default();
        assert_eq!(cfg.backend(), SearchBackendConfig::Eggsearch);
        assert!(!cfg.expose_raw_mcp_tools());
        assert_eq!(cfg.max_search_output_chars(), 12_000);
        assert_eq!(cfg.max_fetch_output_chars(), 20_000);
    }

    #[test]
    fn eggsearch_config_resolves_defaults() {
        let egg = EggsearchConfig::default();
        assert_eq!(egg.server_name(), "eggsearch");
        assert_eq!(egg.command(), "eggsearch");
        assert_eq!(egg.args(), vec!["mcp", "stdio"]);
        assert_eq!(egg.timeout_ms(), 60_000);
        assert!(egg.env().is_empty());
    }

    #[test]
    fn eggsearch_config_resolves_overrides() {
        let egg = EggsearchConfig {
            enabled: Some(true),
            server_name: Some("alt".to_string()),
            command: Some("/usr/local/bin/eggsearch".to_string()),
            args: Some(vec!["serve".to_string()]),
            timeout_ms: Some(15_000),
            repo_timeout_ms: None,
            security_timeout_ms: None,
            research_timeout_ms: None,
            batch_fetch_timeout_ms: None,
            provider_status_timeout_ms: None,
            env: Some(Default::default()),
        };
        assert_eq!(egg.server_name(), "alt");
        assert_eq!(egg.command(), "/usr/local/bin/eggsearch");
        assert_eq!(egg.args(), vec!["serve"]);
        assert_eq!(egg.timeout_ms(), 15_000);
    }

    #[test]
    fn search_section_parses() {
        let json = r#"{
            "search": {
                "backend": "eggsearch",
                "expose_raw_mcp_tools": true,
                "max_search_output_chars": 5000,
                "max_fetch_output_chars": 8000,
                "eggsearch": {
                    "enabled": true,
                    "command": "eggsearch-test",
                    "args": ["mcp", "stdio"],
                    "timeout_ms": 30000
                }
            }
        }"#;
        let cfg: Config = serde_json::from_str(json).expect("parse");
        let s = cfg.search.expect("search section");
        assert_eq!(s.backend(), SearchBackendConfig::Eggsearch);
        assert!(s.expose_raw_mcp_tools());
        assert_eq!(s.max_search_output_chars(), 5000);
        assert_eq!(s.max_fetch_output_chars(), 8000);
        let egg = s.eggsearch.expect("eggsearch section");
        assert_eq!(egg.command(), "eggsearch-test");
        assert_eq!(egg.timeout_ms(), 30_000);
    }

    #[test]
    fn removed_search_backend_values_fail_with_migration_guidance() {
        let error = serde_json::from_str::<Config>(r#"{"search":{"backend":"builtin"}}"#)
            .expect_err("builtin backend must be rejected");
        assert!(error
            .to_string()
            .contains("managed or explicit eggsearch sidecar"));
        assert!(error.to_string().contains("search.backend = \"disabled\""));
    }

    #[test]
    fn removed_search_fallback_setting_fails_with_migration_guidance() {
        let error = crate::paths::parse_config(
            r#"{"search":{"fallback_to_builtin":true}}"#,
            std::path::Path::new("settings.json"),
        )
        .expect_err("removed fallback setting must be rejected");
        assert!(error
            .to_string()
            .contains("search.fallback_to_builtin was removed"));
        assert!(error
            .to_string()
            .contains("search failures no longer switch providers"));
    }

    #[test]
    fn search_section_omitted_uses_defaults() {
        let json = "{}";
        let cfg: Config = serde_json::from_str(json).expect("parse");
        assert!(cfg.search.is_none());
        let s = cfg.search.unwrap_or_default();
        assert_eq!(s.backend(), SearchBackendConfig::Eggsearch);
    }

    #[test]
    fn explicit_mcp_eggsearch_does_not_force_search_section() {
        let json = r#"{
            "mcp": {
                "eggsearch": {
                    "type": "local",
                    "command": "eggsearch",
                    "args": ["mcp", "stdio"]
                }
            }
        }"#;
        let cfg: Config = serde_json::from_str(json).expect("parse");
        assert!(cfg.search.is_none());
        let mcp = cfg.mcp.expect("mcp");
        assert!(mcp.contains_key("eggsearch"));
    }

    #[test]
    fn tool_backends_section_defaults_to_native() {
        let cfg = Config::default();
        assert!(cfg.tool_backends.is_none());
        let resolved = cfg.tool_backends.unwrap_or_default();
        assert_eq!(
            resolved.backend_for("lsp"),
            None,
            "explicit None means 'no override' and resolves to the default Native"
        );
    }

    #[test]
    fn tool_backends_section_parses_lsp_section() {
        let json = r#"{
            "tool_backends": {
                "lsp": {
                    "backend": "native",
                    "expose_raw_mcp_tools": false,
                    "fallback_to_native": true
                },
                "security": {
                    "backend": "native"
                },
                "context": {
                    "backend": "mcp",
                    "server_name": "eggcontext",
                    "command": "eggcontext",
                    "args": ["mcp", "stdio"],
                    "timeout_ms": 30000
                }
            }
        }"#;
        let cfg: Config = serde_json::from_str(json).expect("parse");
        let tb = cfg.tool_backends.expect("tool_backends section");
        let lsp = tb.lsp.expect("lsp");
        assert_eq!(lsp.backend, Some(ToolImplementationBackendSchema::Native));
        assert_eq!(lsp.expose_raw_mcp_tools, Some(false));
        assert_eq!(lsp.fallback_to_native, Some(true));
        let security = tb.security.expect("security");
        assert_eq!(
            security.backend,
            Some(ToolImplementationBackendSchema::Native)
        );
        let context = tb.context.expect("context");
        assert_eq!(context.backend, Some(ToolImplementationBackendSchema::Mcp));
        assert_eq!(context.server_name.as_deref(), Some("eggcontext"));
        assert_eq!(context.timeout_ms, Some(30_000));
    }

    #[test]
    fn tool_backends_omitted_uses_defaults() {
        let json = "{}";
        let cfg: Config = serde_json::from_str(json).expect("parse");
        assert!(cfg.tool_backends.is_none());
        let resolved = cfg.tool_backends.unwrap_or_default();
        assert_eq!(resolved.backend_for("lsp"), None);
        assert_eq!(resolved.backend_for("security"), None);
        assert_eq!(resolved.backend_for("context"), None);
    }

    #[test]
    fn human_shell_config_valid_defaults() {
        let cfg = HumanShellConfig::default();
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn human_shell_config_rejects_zero_timeout() {
        let cfg = HumanShellConfig {
            default_timeout_secs: Some(0),
            ..Default::default()
        };
        let errs = cfg.validate().unwrap_err();
        assert!(errs.iter().any(|e| e.contains("default_timeout_secs")));
    }

    #[test]
    fn human_shell_config_rejects_zero_history() {
        let cfg = HumanShellConfig {
            max_history_entries: Some(0),
            ..Default::default()
        };
        let errs = cfg.validate().unwrap_err();
        assert!(errs.iter().any(|e| e.contains("max_history_entries")));
    }

    #[test]
    fn human_shell_config_rejects_zero_bytes_per_command() {
        let cfg = HumanShellConfig {
            max_bytes_per_command: Some(0),
            ..Default::default()
        };
        let errs = cfg.validate().unwrap_err();
        assert!(errs.iter().any(|e| e.contains("max_bytes_per_command")));
    }

    #[test]
    fn human_shell_config_rejects_zero_total_bytes() {
        let cfg = HumanShellConfig {
            max_total_bytes: Some(0),
            ..Default::default()
        };
        let errs = cfg.validate().unwrap_err();
        assert!(errs.iter().any(|e| e.contains("max_total_bytes")));
    }

    #[test]
    fn human_shell_config_rejects_unreasonable_values() {
        let cfg = HumanShellConfig {
            default_timeout_secs: Some(7200),
            max_history_entries: Some(100_000),
            max_bytes_per_command: Some(200_000_000),
            max_total_bytes: Some(2_000_000_000),
            ..Default::default()
        };
        let errs = cfg.validate().unwrap_err();
        assert!(errs.len() >= 4);
    }

    #[test]
    fn command_config_process_without_command_fails_validation() {
        let mut commands = std::collections::HashMap::new();
        commands.insert(
            "bad-cmd".to_string(),
            CommandConfig {
                template: String::new(),
                runtime: Some(CommandRuntimeKind::Process),
                command: None,
                ..Default::default()
            },
        );
        let cfg = Config {
            commands: Some(commands),
            ..Default::default()
        };
        let errs = cfg.validate().unwrap_err();
        assert!(errs.iter().any(|e| e.contains("no 'command' field")));
    }

    #[test]
    fn command_config_process_with_command_passes_validation() {
        let mut commands = std::collections::HashMap::new();
        commands.insert(
            "quota".to_string(),
            CommandConfig {
                template: String::new(),
                runtime: Some(CommandRuntimeKind::Process),
                command: Some("python3".to_string()),
                ..Default::default()
            },
        );
        let cfg = Config {
            commands: Some(commands),
            ..Default::default()
        };
        let result = cfg.validate();
        if let Err(errs) = result {
            assert!(
                !errs
                    .iter()
                    .any(|e| e.contains("quota") && e.contains("command")),
                "process command with command field should pass: {errs:?}"
            );
        }
    }

    #[test]
    fn command_config_template_empty_fails_validation() {
        let mut commands = std::collections::HashMap::new();
        commands.insert(
            "empty".to_string(),
            CommandConfig {
                template: String::new(),
                ..Default::default()
            },
        );
        let cfg = Config {
            commands: Some(commands),
            ..Default::default()
        };
        let errs = cfg.validate().unwrap_err();
        assert!(errs.iter().any(|e| e.contains("empty template")));
    }

    #[test]
    fn command_config_runtime_defaults_to_template() {
        let cfg = CommandConfig::default();
        assert_eq!(cfg.runtime, None);
        assert_eq!(cfg.command, None);
    }

    #[test]
    fn shell_output_config_defaults_to_safe() {
        let cfg = ShellOutputConfig::default();
        assert_eq!(cfg.projection_kind(), ProjectionPolicyKind::Safe);
        assert!(cfg.retain_raw());
        assert_eq!(cfg.redact_policy(), ProjectionRedactPolicy::ModelOnly);
        assert_eq!(cfg.max_model_output_tokens(), 4000);
        assert_eq!(cfg.max_tui_output_bytes(), 200_000);
        assert!(cfg.show_projection_metadata());
        assert!(cfg.prefer_native_projectors());
    }

    #[test]
    fn windows_shell_kind_accepts_only_documented_names() {
        assert_eq!(
            serde_json::from_str::<WindowsShellKind>("\"powershell\"").unwrap(),
            WindowsShellKind::PowerShell
        );
        assert_eq!(
            serde_json::from_str::<WindowsShellKind>("\"cmd\"").unwrap(),
            WindowsShellKind::Cmd
        );
        assert_eq!(
            serde_json::from_str::<WindowsShellKind>("\"git-bash\"").unwrap(),
            WindowsShellKind::GitBash
        );
        assert_eq!(
            serde_json::from_str::<WindowsShellKind>("\"wsl\"").unwrap(),
            WindowsShellKind::Wsl
        );
        assert!(serde_json::from_str::<WindowsShellKind>("\"bash\"").is_err());
    }

    #[test]
    fn shell_output_config_deserializes_all_policies() {
        for (json, expected) in [
            (r#"{"projection": "off"}"#, ProjectionPolicyKind::Off),
            (r#"{"projection": "safe"}"#, ProjectionPolicyKind::Safe),
            (r#"{"projection": "rtk"}"#, ProjectionPolicyKind::Rtk),
            (
                r#"{"projection": "aggressive"}"#,
                ProjectionPolicyKind::Aggressive,
            ),
        ] {
            let cfg: ShellOutputConfig = serde_json::from_str(json).unwrap();
            assert_eq!(cfg.projection_kind(), expected);
        }
    }

    #[test]
    fn shell_output_config_invalid_projection_falls_back_to_default() {
        let json = r#"{"projection": "invalid"}"#;
        let result = serde_json::from_str::<ShellOutputConfig>(json);
        assert!(result.is_err());
    }

    #[test]
    fn shell_output_config_validation_rejects_zero_tokens() {
        let cfg = ShellOutputConfig {
            max_model_output_tokens: Some(0),
            ..Default::default()
        };
        let errs = cfg.validate().unwrap_err();
        assert!(errs.iter().any(|e| e.contains("max_model_output_tokens")));
    }

    #[test]
    fn shell_output_config_validation_rejects_zero_bytes() {
        let cfg = ShellOutputConfig {
            max_tui_output_bytes: Some(0),
            ..Default::default()
        };
        let errs = cfg.validate().unwrap_err();
        assert!(errs.iter().any(|e| e.contains("max_tui_output_bytes")));
    }

    #[test]
    fn shell_output_config_validation_rejects_off_with_no_retain_raw() {
        let cfg = ShellOutputConfig {
            projection: Some(ProjectionPolicyKind::Off),
            retain_raw: Some(false),
            ..Default::default()
        };
        let errs = cfg.validate().unwrap_err();
        assert!(errs.iter().any(|e| e.contains("retain_raw=false")));
    }

    #[test]
    fn shell_output_config_validation_rejects_zero_rtk_timeout() {
        let cfg = ShellOutputConfig {
            rtk: Some(ShellOutputRtkConfig {
                timeout_ms: Some(0),
                ..Default::default()
            }),
            ..Default::default()
        };
        let errs = cfg.validate().unwrap_err();
        assert!(errs.iter().any(|e| e.contains("rtk.timeout_ms")));
    }

    #[test]
    fn shell_output_config_validation_rejects_empty_rtk_path() {
        let cfg = ShellOutputConfig {
            rtk: Some(ShellOutputRtkConfig {
                path: Some(String::new()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let errs = cfg.validate().unwrap_err();
        assert!(errs.iter().any(|e| e.contains("rtk.path")));
    }

    #[test]
    fn shell_output_config_passes_validation_with_valid_values() {
        let cfg = ShellOutputConfig {
            projection: Some(ProjectionPolicyKind::Safe),
            max_model_output_tokens: Some(8000),
            max_tui_output_bytes: Some(500_000),
            rtk: Some(ShellOutputRtkConfig {
                timeout_ms: Some(5000),
                path: Some("rtk".to_string()),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn shell_config_top_level_deserialization() {
        let json = r#"{
            "shell": {
                "output": {
                    "projection": "aggressive",
                    "max_model_output_tokens": 2000
                }
            }
        }"#;
        let cfg: Config = serde_json::from_str(json).unwrap();
        let shell = cfg.shell.unwrap();
        let output = shell.output.unwrap();
        assert_eq!(output.projection_kind(), ProjectionPolicyKind::Aggressive);
        assert_eq!(output.max_model_output_tokens(), 2000);
    }

    fn eggwork_profile(endpoint: &str) -> EggworkNodeProfile {
        EggworkNodeProfile {
            node_id: Some("node-1".to_string()),
            endpoint: Some(endpoint.to_string()),
            ca_cert_path: Some("/etc/eggwork/ca.pem".to_string()),
            client_cert_path: Some("/etc/eggwork/client.pem".to_string()),
            client_key_path: Some("/etc/eggwork/client.key".to_string()),
            required_capabilities: Some(vec!["exec.argv.v1".to_string()]),
            isolation_policy: Some(EggworkIsolationPolicy::None),
            network_policy: Some(EggworkNetworkPolicy::Unrestricted),
            resource_limits: None,
            max_concurrent_executions: None,
        }
    }

    #[test]
    fn eggwork_nodes_deserialize_additively() {
        let cfg: Config = serde_json::from_str(
            r#"{"eggwork": {"nodes": {"node-1": {"endpoint": "https://node-1:8443"}}}}"#,
        )
        .unwrap();
        let nodes = cfg.eggwork.clone().unwrap().nodes.unwrap();
        assert_eq!(
            nodes["node-1"].endpoint.as_deref(),
            Some("https://node-1:8443")
        );
        assert!(cfg.validate().is_ok());
        let defaults = cfg.eggwork.as_ref().unwrap().node("node-1").unwrap();
        assert_eq!(defaults.isolation_policy, None);
        assert_eq!(defaults.network_policy, None);
        let policy: Config = serde_json::from_str(
            r#"{"eggwork":{"nodes":{"node-1":{"isolation_policy":"required","network_policy":"disabled"}}}}"#,
        ).unwrap();
        let profile = policy.eggwork.unwrap().node("node-1").unwrap().clone();
        assert_eq!(
            profile.isolation_policy,
            Some(EggworkIsolationPolicy::Required)
        );
        assert_eq!(profile.network_policy, Some(EggworkNetworkPolicy::Disabled));
    }

    #[test]
    fn eggwork_validation_rejects_plain_http_and_embedded_secrets() {
        let mut nodes = std::collections::HashMap::new();
        nodes.insert("bad".to_string(), eggwork_profile("http://node-1:8443"));
        let cfg = Config {
            eggwork: Some(EggworkConfig {
                nodes: Some(nodes),
                ..Default::default()
            }),
            ..Default::default()
        };
        let errs = cfg.validate().unwrap_err();
        assert!(errs.iter().any(|e| e.contains("https scheme")), "{errs:?}");

        let mut nodes = std::collections::HashMap::new();
        nodes.insert(
            "creds".to_string(),
            eggwork_profile("https://user:pass@node-1:8443/x?y=1#z"),
        );
        let cfg = Config {
            eggwork: Some(EggworkConfig {
                nodes: Some(nodes),
                ..Default::default()
            }),
            ..Default::default()
        };
        let errs = cfg.validate().unwrap_err();
        assert!(errs.iter().any(|e| e.contains("credentials")), "{errs:?}");
        assert!(
            errs.iter().any(|e| e.contains("query or fragment")),
            "{errs:?}"
        );
    }

    #[test]
    fn eggwork_debug_redacts_private_key_reference() {
        let profile = eggwork_profile("https://node-1:8443");
        let rendered = format!("{profile:?}");
        assert!(rendered.contains("https://node-1:8443"));
        assert!(rendered.contains("[redacted]"));
        assert!(!rendered.contains("client.key"));
    }

    #[test]
    fn eggwork_effective_node_id_prefers_explicit_field() {
        let profile = eggwork_profile("https://node-1:8443");
        assert_eq!(profile.effective_node_id("table-key"), "node-1");
        let fallback = EggworkNodeProfile::default();
        assert_eq!(fallback.effective_node_id("table-key"), "table-key");
    }

    #[test]
    fn eggwork_merge_composes_layered_profiles_per_key() {
        let mut base_nodes = std::collections::HashMap::new();
        base_nodes.insert("node-1".to_string(), eggwork_profile("https://node-1:8443"));
        let mut base = Config {
            eggwork: Some(EggworkConfig {
                nodes: Some(base_nodes),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut overlay_nodes = std::collections::HashMap::new();
        overlay_nodes.insert(
            "node-1".to_string(),
            EggworkNodeProfile {
                endpoint: Some("https://node-1:9443".to_string()),
                ..Default::default()
            },
        );
        overlay_nodes.insert("node-2".to_string(), eggwork_profile("https://node-2:8443"));
        let overlay = Config {
            eggwork: Some(EggworkConfig {
                nodes: Some(overlay_nodes),
                ..Default::default()
            }),
            ..Default::default()
        };
        let merged = crate::paths::merge_configs(&[base.clone(), overlay]);
        let nodes = merged.eggwork.clone().unwrap().nodes.unwrap();
        assert_eq!(
            nodes["node-1"].endpoint.as_deref(),
            Some("https://node-1:9443")
        );
        // Untouched fields survive the per-key merge.
        assert_eq!(
            nodes["node-1"].ca_cert_path.as_deref(),
            Some("/etc/eggwork/ca.pem")
        );
        assert_eq!(
            nodes["node-1"].isolation_policy,
            Some(EggworkIsolationPolicy::None)
        );
        assert!(nodes.contains_key("node-2"));
        // Base is unchanged (merge clones).
        assert_eq!(
            base.eggwork
                .as_mut()
                .unwrap()
                .node("node-1")
                .unwrap()
                .endpoint
                .as_deref(),
            Some("https://node-1:8443")
        );
    }

    /// An absent allowlist approves no node. This is the
    /// fail-closed default for client-driven remote targeting.
    #[test]
    fn eggwork_target_allowlist_is_empty_by_default() {
        let cfg = EggworkConfig::default();
        assert!(!cfg.allows_targeting("node-1"));
        assert!(cfg.allowed_target_nodes.is_none());
    }

    /// An allowlist entry that names no configured node is a
    /// configuration error, not a silently ignored line.
    #[test]
    fn eggwork_validation_rejects_unknown_allowed_target_node() {
        let mut nodes = std::collections::HashMap::new();
        nodes.insert("node-1".to_string(), eggwork_profile("https://node-1:8443"));
        let cfg = Config {
            eggwork: Some(EggworkConfig {
                nodes: Some(nodes),
                allowed_target_nodes: Some(vec!["ghost".to_string()]),
                ..Default::default()
            }),
            ..Default::default()
        };
        let errs = cfg.validate().unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.contains("ghost") && e.contains("eggwork.nodes")),
            "{errs:?}"
        );
    }

    /// An allowlist entry that names a configured node validates.
    #[test]
    fn eggwork_validation_accepts_known_allowed_target_node() {
        let mut nodes = std::collections::HashMap::new();
        nodes.insert("node-1".to_string(), eggwork_profile("https://node-1:8443"));
        let cfg = Config {
            eggwork: Some(EggworkConfig {
                nodes: Some(nodes),
                allowed_target_nodes: Some(vec!["node-1".to_string()]),
                ..Default::default()
            }),
            ..Default::default()
        };
        cfg.validate().expect("known node validates");
    }

    /// The targeting keys merge by whole-value replacement, so a
    /// later layer can narrow the allowlist without touching the node
    /// table.
    #[test]
    fn eggwork_target_keys_merge_by_replacement() {
        let mut nodes = std::collections::HashMap::new();
        nodes.insert("node-1".to_string(), eggwork_profile("https://node-1:8443"));
        nodes.insert("node-2".to_string(), eggwork_profile("https://node-2:8443"));
        let base = Config {
            eggwork: Some(EggworkConfig {
                nodes: Some(nodes),
                allowed_target_nodes: Some(vec!["node-1".to_string(), "node-2".to_string()]),
                required_isolation_policy: Some(EggworkIsolationPolicy::None),
                ..Default::default()
            }),
            ..Default::default()
        };
        let overlay = Config {
            eggwork: Some(EggworkConfig {
                nodes: None,
                allowed_target_nodes: Some(vec!["node-1".to_string()]),
                required_isolation_policy: Some(EggworkIsolationPolicy::Required),
                ..Default::default()
            }),
            ..Default::default()
        };
        let merged = crate::paths::merge_configs(&[base, overlay]);
        let eggwork = merged.eggwork.clone().unwrap();
        assert_eq!(
            eggwork.allowed_target_nodes,
            Some(vec!["node-1".to_string()]),
            "the later layer replaces the allowlist"
        );
        assert_eq!(
            eggwork.required_isolation_policy,
            Some(EggworkIsolationPolicy::Required)
        );
        assert!(eggwork.node("node-2").is_some(), "nodes survive");
    }

    // ── Remote resource limits ──────────────────────────────────────────

    fn limit(value: u64, enforcement: RemoteLimitEnforcement) -> RemoteResourceLimit {
        RemoteResourceLimit { value, enforcement }
    }

    #[test]
    fn remote_limits_are_absent_by_default_so_prior_behavior_is_preserved() {
        let profile = eggwork_profile("https://node-1:8443");
        assert!(profile.resource_limits.is_none());
        assert!(profile.max_concurrent_executions.is_none());
        let empty = RemoteResourceLimits::default();
        assert!(empty.is_empty());
    }

    #[test]
    fn remote_limits_deserialize_additively() {
        let cfg: Config = serde_json::from_str(
            r#"{"eggwork": {"nodes": {"node-1": {
                "endpoint": "https://node-1:8443",
                "resource_limits": {
                    "memory_bytes": {"value": 536870912, "enforcement": "required"},
                    "cpu_quota_milli_percent": {"value": 1000, "enforcement": "best_effort"},
                    "pids": {"value": 64}
                },
                "max_concurrent_executions": 3
            }}}}"#,
        )
        .unwrap();
        let profile = cfg.eggwork.clone().unwrap().node("node-1").unwrap().clone();
        let limits = profile.resource_limits.clone().unwrap();
        assert_eq!(
            limits.memory_bytes,
            Some(limit(536870912, RemoteLimitEnforcement::Required))
        );
        assert_eq!(
            limits.cpu_quota_milli_percent,
            Some(limit(1000, RemoteLimitEnforcement::BestEffort))
        );
        // The enforcement kind defaults to `required` — the stricter
        // reading — when the key is absent.
        assert_eq!(
            limits.pids,
            Some(limit(64, RemoteLimitEnforcement::Required))
        );
        assert_eq!(profile.max_concurrent_executions, Some(3));
    }

    #[test]
    fn a_zero_limit_is_a_configuration_error_not_unlimited() {
        let mut nodes = HashMap::new();
        let mut profile = eggwork_profile("https://node-1:8443");
        profile.resource_limits = Some(RemoteResourceLimits {
            memory_bytes: Some(limit(0, RemoteLimitEnforcement::Required)),
            ..Default::default()
        });
        nodes.insert("node-1".to_string(), profile);
        let cfg = EggworkConfig {
            nodes: Some(nodes),
            ..Default::default()
        };
        let errors = cfg.validate().expect_err("zero must be refused");
        assert!(errors
            .iter()
            .any(|e| e.contains("memory_bytes") && e.contains("zero")));
    }

    #[test]
    fn a_limit_beyond_the_node_bound_is_a_configuration_error() {
        let mut nodes = HashMap::new();
        let mut profile = eggwork_profile("https://node-1:8443");
        profile.resource_limits = Some(RemoteResourceLimits {
            cpu_quota_milli_percent: Some(limit(
                MAX_REMOTE_CPU_QUOTA_MILLI_PERCENT + 1,
                RemoteLimitEnforcement::Required,
            )),
            ..Default::default()
        });
        nodes.insert("node-1".to_string(), profile);
        let cfg = EggworkConfig {
            nodes: Some(nodes),
            ..Default::default()
        };
        let errors = cfg.validate().expect_err("overflow must be refused");
        assert!(errors
            .iter()
            .any(|e| e.contains("cpu_quota_milli_percent") && e.contains("maximum")));
    }

    #[test]
    fn remote_limits_merge_per_dimension() {
        let mut base = RemoteResourceLimits {
            memory_bytes: Some(limit(1024, RemoteLimitEnforcement::Required)),
            cpu_quota_milli_percent: Some(limit(500, RemoteLimitEnforcement::BestEffort)),
            ..Default::default()
        };
        let overlay = RemoteResourceLimits {
            memory_bytes: Some(limit(512, RemoteLimitEnforcement::Required)),
            ..Default::default()
        };
        base.merge(&overlay);
        assert_eq!(
            base.memory_bytes,
            Some(limit(512, RemoteLimitEnforcement::Required)),
            "the overlay replaces the dimension it names"
        );
        assert_eq!(
            base.cpu_quota_milli_percent,
            Some(limit(500, RemoteLimitEnforcement::BestEffort)),
            "a dimension the overlay does not name survives"
        );
    }

    #[test]
    fn node_resource_limits_survive_a_layered_merge() {
        let mut base_nodes = HashMap::new();
        let mut base_profile = eggwork_profile("https://node-1:8443");
        base_profile.resource_limits = Some(RemoteResourceLimits {
            memory_bytes: Some(limit(1024, RemoteLimitEnforcement::Required)),
            ..Default::default()
        });
        base_nodes.insert("node-1".to_string(), base_profile);
        let base = Config {
            eggwork: Some(EggworkConfig {
                nodes: Some(base_nodes),
                ..Default::default()
            }),
            ..Default::default()
        };

        let mut overlay_nodes = HashMap::new();
        let mut overlay_profile = eggwork_profile("https://node-1:8443");
        overlay_profile.max_concurrent_executions = Some(2);
        overlay_nodes.insert("node-1".to_string(), overlay_profile);
        let overlay = Config {
            eggwork: Some(EggworkConfig {
                nodes: Some(overlay_nodes),
                ..Default::default()
            }),
            ..Default::default()
        };

        let merged = crate::paths::merge_configs(&[base, overlay]);
        let profile = merged
            .eggwork
            .clone()
            .unwrap()
            .node("node-1")
            .unwrap()
            .clone();
        assert_eq!(
            profile.resource_limits.unwrap().memory_bytes.unwrap().value,
            1024
        );
        assert_eq!(profile.max_concurrent_executions, Some(2));
    }

    #[test]
    fn a_zero_max_concurrent_executions_is_refused() {
        let mut nodes = HashMap::new();
        let mut profile = eggwork_profile("https://node-1:8443");
        profile.max_concurrent_executions = Some(0);
        nodes.insert("node-1".to_string(), profile);
        let cfg = EggworkConfig {
            nodes: Some(nodes),
            ..Default::default()
        };
        let errors = cfg.validate().expect_err("zero must be refused");
        assert!(errors
            .iter()
            .any(|e| e.contains("max_concurrent_executions")));
    }

    #[test]
    fn the_remote_retry_budget_resolves_to_bounded_defaults() {
        let resolved = EggworkRemoteRetryPolicy::default().resolve();
        assert_eq!(resolved.max_waits, DEFAULT_REMOTE_MAX_WAITS);
        assert_eq!(
            resolved.initial_backoff_ms,
            DEFAULT_REMOTE_INITIAL_BACKOFF_MS
        );
        assert_eq!(resolved.max_backoff_ms, DEFAULT_REMOTE_MAX_BACKOFF_MS);
        assert_eq!(resolved.deadline_ms, DEFAULT_REMOTE_RETRY_DEADLINE_MS);
        assert!(resolved.max_waits <= 16);
        assert!(resolved.deadline_ms <= DEFAULT_REMOTE_MAX_DEADLINE_MS);
    }

    #[test]
    fn an_oversized_remote_retry_budget_is_clamped_to_a_bound() {
        let resolved = EggworkRemoteRetryPolicy {
            max_waits: Some(1000),
            initial_backoff_ms: Some(10_000_000),
            max_backoff_ms: Some(10_000_000),
            deadline_ms: Some(10_000_000),
        }
        .resolve();
        assert!(resolved.max_waits <= 16);
        assert!(resolved.initial_backoff_ms <= DEFAULT_REMOTE_MAX_BACKOFF_MS);
        assert!(resolved.max_backoff_ms <= DEFAULT_REMOTE_MAX_BACKOFF_MS);
        assert!(resolved.deadline_ms <= DEFAULT_REMOTE_MAX_DEADLINE_MS);
    }

    #[test]
    fn a_backoff_above_its_ceiling_is_a_configuration_error() {
        let cfg = EggworkConfig {
            remote_retry: Some(EggworkRemoteRetryPolicy {
                initial_backoff_ms: Some(5_000),
                max_backoff_ms: Some(1_000),
                ..Default::default()
            }),
            ..Default::default()
        };
        let errors = cfg
            .validate()
            .expect_err("inverted backoff must be refused");
        assert!(errors
            .iter()
            .any(|e| e.contains("initial_backoff_ms") && e.contains("max_backoff_ms")));
    }

    /// The retention section's defaults are the specified ones: 14 days,
    /// every six hours, and a 24-hour orphan grace period.
    #[test]
    fn the_scratch_retention_defaults_are_the_specified_ones() {
        let resolved = ScratchConfig::default().effective();
        assert!(resolved.enabled);
        assert_eq!(resolved.retention_days, 14);
        assert_eq!(resolved.sweep_interval_minutes, 360);
        assert_eq!(resolved.orphan_grace_hours, 24);
    }

    /// A later layer's value wins, and a field the later layer omits is
    /// inherited from the layer beneath it.
    #[test]
    fn the_scratch_retention_merge_lets_a_later_layer_win_and_inherits_the_rest() {
        let mut lower = ScratchConfig {
            enabled: Some(true),
            retention_days: Some(30),
            sweep_interval_minutes: Some(120),
            orphan_grace_hours: Some(48),
        };
        let upper = ScratchConfig {
            retention_days: Some(7),
            ..Default::default()
        };
        lower.merge(&upper);

        assert_eq!(lower.retention_days, Some(7), "the later layer wins");
        assert_eq!(
            lower.sweep_interval_minutes,
            Some(120),
            "an absent field inherits the layer beneath it"
        );
        assert_eq!(
            lower.orphan_grace_hours,
            Some(48),
            "an absent field inherits the layer beneath it"
        );
        assert_eq!(lower.enabled, Some(true));

        let resolved = lower.effective();
        assert_eq!(resolved.retention_days, 7);
        assert_eq!(resolved.sweep_interval_minutes, 120);
        assert_eq!(resolved.orphan_grace_hours, 48);
    }

    /// A value below a floor is clamped rather than silently accepted.
    #[test]
    fn the_scratch_retention_floors_are_enforced() {
        let resolved = ScratchConfig {
            enabled: Some(true),
            retention_days: Some(0),
            sweep_interval_minutes: Some(0),
            orphan_grace_hours: Some(0),
        }
        .effective();
        assert_eq!(resolved.retention_days, SCRATCH_RETENTION_DAYS_FLOOR);
        assert_eq!(
            resolved.sweep_interval_minutes,
            SCRATCH_SWEEP_INTERVAL_MINUTES_FLOOR
        );
        assert_eq!(
            resolved.orphan_grace_hours,
            SCRATCH_ORPHAN_GRACE_HOURS_FLOOR
        );
    }

    /// The section deserializes additively: an absent key is unset, not
    /// zero.
    #[test]
    fn the_scratch_retention_section_deserializes_additively() {
        let config: ScratchConfig = serde_json::from_str(r#"{"retention_days": 21}"#).unwrap();
        assert_eq!(config.retention_days, Some(21));
        assert_eq!(config.sweep_interval_minutes, None);
        assert_eq!(config.orphan_grace_hours, None);
        assert_eq!(config.enabled, None);
    }

    #[test]
    fn a_save_replaces_the_file_and_leaves_no_staging_sibling() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("codegg.jsonc");
        std::fs::write(&path, "{\"version\":\"old\"}").expect("seed");

        Config::default().save_to(&path).expect("save");

        let text = std::fs::read_to_string(&path).expect("read");
        assert!(
            text.trim_start().starts_with('{') && text.trim_end().ends_with('}'),
            "the file is one complete document: {text:?}"
        );
        let staging: Vec<String> = std::fs::read_dir(dir.path())
            .expect("read dir")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".tmp-"))
            .collect();
        assert!(staging.is_empty(), "a staging file survived: {staging:?}");
    }

    /// Concurrent saves leave one parseable document — the defect the
    /// staging rename exists for.
    #[test]
    fn concurrent_saves_never_leave_a_half_written_document() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = std::sync::Arc::new(dir.path().join("codegg.jsonc"));
        let config = Config::default();
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let path = std::sync::Arc::clone(&path);
                let config = config.clone();
                std::thread::spawn(move || {
                    for _ in 0..20 {
                        config.save_to(path.as_path()).expect("save");
                    }
                })
            })
            .collect();
        for handle in handles {
            handle.join().expect("writer thread");
        }

        let text = std::fs::read_to_string(path.as_path()).expect("read");
        serde_json::from_str::<Config>(&text).expect("one parseable document");
    }
}

#[cfg(test)]
mod media_capability_config_tests {
    use super::*;

    #[test]
    fn model_capability_override_preserves_absent_and_false_axes() {
        let config: Config = serde_json::from_str(
            r#"{"provider":{"openai":{"models":{"gpt-4o":{"capabilities":{"image":false,"audio":true}}}}}}"#,
        )
        .expect("media capability config parses");
        let capabilities = config
            .provider
            .as_ref()
            .and_then(|providers| providers.get("openai"))
            .and_then(|provider| provider.models.as_ref())
            .and_then(|models| models.get("gpt-4o"))
            .and_then(|model| model.capabilities.as_ref())
            .expect("model override is present");
        assert_eq!(capabilities.image, Some(false));
        assert_eq!(capabilities.audio, Some(true));
        assert_eq!(capabilities.video, None);
        assert_eq!(capabilities.document, None);
    }

    #[test]
    fn older_model_schema_ignores_the_additive_capabilities_field() {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct OlderConfig {
            provider: HashMap<String, OlderProviderConfig>,
        }
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct OlderProviderConfig {
            models: HashMap<String, OlderModelConfig>,
        }
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct OlderModelConfig {
            name: Option<String>,
            variants: Option<HashMap<String, serde_json::Value>>,
        }

        let older: OlderConfig = serde_json::from_str(
            r#"{"provider":{"openai":{"models":{"gpt-4o":{"name":"GPT-4o","capabilities":{"image":true}}}}}}"#,
        )
        .expect("unknown additive field is ignored by the older shape");
        let model = &older.provider["openai"].models["gpt-4o"];
        assert_eq!(model.name.as_deref(), Some("GPT-4o"));
        assert_eq!(model.variants, None);
    }
}

#[cfg(test)]
mod provider_timeout_config_tests {
    use super::*;

    fn timeout_for(json: &str) -> ProviderTimeout {
        let config: Config = serde_json::from_str(&format!(
            r#"{{"provider":{{"demo":{{"timeout":{json}}}}}}}"#
        ))
        .expect("provider timeout config parses");
        config
            .provider
            .expect("provider map")
            .get("demo")
            .expect("demo provider")
            .timeout
            .clone()
            .expect("timeout is present")
    }

    #[test]
    fn phase_bounds_apply_long_defaults_and_legacy_shapes_remain_valid() {
        let defaults = ProviderTimeout::default().resolve();
        assert_eq!(
            defaults.setup,
            Some(Duration::from_millis(DEFAULT_PROVIDER_SETUP_TIMEOUT_MS))
        );
        assert_eq!(
            defaults.first_event,
            Some(Duration::from_millis(
                DEFAULT_PROVIDER_FIRST_EVENT_TIMEOUT_MS
            ))
        );
        assert_eq!(
            defaults.idle,
            Some(Duration::from_millis(DEFAULT_PROVIDER_IDLE_TIMEOUT_MS))
        );
        assert_eq!(defaults.retry_attempts, DEFAULT_PROVIDER_RETRY_ATTEMPTS);
        assert_eq!(defaults.setup, Some(Duration::from_secs(1800)));
        assert_eq!(defaults.first_event, Some(Duration::from_secs(1800)));
        assert_eq!(defaults.idle, Some(Duration::from_secs(1800)));
        assert_eq!(defaults.retry_attempts, 3);

        let partial = timeout_for(r#"{"idle_ms":2500}"#).resolve();
        assert_eq!(partial.setup, defaults.setup);
        assert_eq!(partial.first_event, defaults.first_event);
        assert_eq!(partial.idle, Some(Duration::from_millis(2500)));
        assert_eq!(partial.retry_attempts, 3);

        let legacy_ms = timeout_for("5000").resolve();
        assert_eq!(legacy_ms.setup, Some(Duration::from_millis(5000)));
        assert_eq!(legacy_ms.first_event, Some(Duration::from_millis(5000)));
        assert_eq!(legacy_ms.idle, Some(Duration::from_millis(5000)));

        let disabled = timeout_for("true").resolve();
        assert_eq!(disabled.setup, None);
        assert_eq!(disabled.first_event, None);
        assert_eq!(disabled.idle, None);
        assert_eq!(disabled.retry_attempts, 3);

        let enabled_defaults = timeout_for("false").resolve();
        assert_eq!(enabled_defaults, defaults);
    }

    #[test]
    fn phase_configuration_rejects_total_deadline_fields_and_non_positive_bounds() {
        let total_deadline: Result<Config, _> =
            serde_json::from_str(r#"{"provider":{"demo":{"timeout":{"total_ms":60000}}}}"#);
        assert!(
            total_deadline.is_err(),
            "a total deadline key must be rejected, not silently ignored"
        );
        let unknown_phase: Result<Config, _> = serde_json::from_str(
            r#"{"provider":{"demo":{"timeout":{"setup_ms":1000,"deadline_ms":60000}}}}"#,
        );
        assert!(unknown_phase.is_err());

        for invalid in [
            ProviderTimeout::Ms(0),
            ProviderTimeout::Phases(ProviderTimeoutPhases {
                setup_ms: Some(0),
                ..Default::default()
            }),
            ProviderTimeout::Phases(ProviderTimeoutPhases {
                first_event_ms: Some(0),
                ..Default::default()
            }),
            ProviderTimeout::Phases(ProviderTimeoutPhases {
                idle_ms: Some(0),
                ..Default::default()
            }),
            ProviderTimeout::Phases(ProviderTimeoutPhases {
                retry_attempts: Some(0),
                ..Default::default()
            }),
            ProviderTimeout::Phases(ProviderTimeoutPhases {
                retry_attempts: Some(MAX_PROVIDER_RETRY_ATTEMPTS + 1),
                ..Default::default()
            }),
        ] {
            assert!(
                !invalid.validate().is_empty(),
                "invalid timeout must fail validation: {invalid:?}"
            );
        }

        let config: Config = serde_json::from_str(
            r#"{"provider":{"demo":{"timeout":{"setup_ms":0,"idle_ms":1000}}}}"#,
        )
        .expect("zero bound parses so validation can report it");
        let errors = config.validate().expect_err("zero bound is rejected");
        assert!(errors
            .iter()
            .any(|error| error.contains("provider.demo.timeout") && error.contains("setup_ms")));
    }
}

#[cfg(test)]
mod session_panel_config_tests {
    use super::*;

    #[test]
    fn session_panel_config_is_optional_and_preserves_order() {
        let absent: Config = serde_json::from_str("{}").expect("empty config parses");
        assert!(absent.session_panel.is_none());

        let config: Config =
            serde_json::from_str(r#"{"session_panel":{"sections":["vitals","session","todos"]}}"#)
                .expect("session panel config parses");
        assert_eq!(
            config.session_panel.and_then(|panel| panel.sections),
            Some(vec![
                "vitals".to_string(),
                "session".to_string(),
                "todos".to_string()
            ])
        );
    }

    #[test]
    fn repos_config_defaults_and_fallbacks_are_stable() {
        let absent: Config = serde_json::from_str(r#"{}"#).expect("empty config parses");
        assert!(absent.repos.is_none());
        let defaults = ReposConfig::default();
        assert_eq!(defaults.new_session_worktree_kind(), "new");
        assert_eq!(defaults.new_session_branch_name(), "main");
        assert_eq!(defaults.default_repository_selector(), None);

        let configured: Config = serde_json::from_str(
            r#"{"repos":{"new_session_worktree":"local","new_session_branch":" develop ","default_repository":"my-repo"}}"#,
        )
        .expect("repos block parses");
        let repos = configured.repos.expect("repos block present");
        assert_eq!(repos.new_session_worktree_kind(), "local");
        assert_eq!(repos.new_session_branch_name(), "develop");
        assert_eq!(repos.default_repository_selector(), Some("my-repo"));

        let invalid: Config = serde_json::from_str(
            r#"{"repos":{"new_session_worktree":"sideways","new_session_branch":"   ","default_repository":"  "}}"#,
        )
        .expect("invalid values are accepted and fall back");
        let repos = invalid.repos.expect("repos block present");
        assert_eq!(repos.new_session_worktree_kind(), "new");
        assert_eq!(repos.new_session_branch_name(), "main");
        assert_eq!(repos.default_repository_selector(), None);
    }

    #[test]
    fn older_top_level_config_shape_ignores_session_panel() {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct OlderConfig {
            version: Option<String>,
        }

        let older: OlderConfig = serde_json::from_str(
            r#"{"version":"1","session_panel":{"sections":["vitals","todos"]}}"#,
        )
        .expect("older defaulting config shape accepts the unknown top-level key");
        assert_eq!(older.version.as_deref(), Some("1"));
    }
}
