#[cfg(test)]
mod config_catalog;
pub mod config_write;
pub mod document;
pub mod editor;
pub mod encryption;
pub mod error;
pub mod languages;
pub mod paths;
pub mod provenance;
pub mod schema;
pub mod watcher;

pub use document::{
    parse_yaml, DocumentErrorClass, DocumentFormat, DocumentParseError, StructuredValue,
};
pub use editor::{
    find_project_editor_config_from, global_editor_config_path, load_editor_config,
    parse_editor_config, EditorConfigFile, EditorSettings, KeyBinding, KeymapFocus,
    LoadedEditorConfig, MenuConfig, ScopedKeyBinding,
};
pub use error::{AppError, ConfigError};
pub use languages::{
    find_project_languages_config_from, global_languages_config_path, load_languages_config,
    parse_languages_config, LanguageDeclaration, LanguageFileType, LanguageServerBinding,
    LanguageServerDeclaration, LanguageValueSource, LanguagesConfigLayer, LoadedLanguagesConfig,
    ACCEPTED_UNUSED_LANGUAGE_KEYS,
};
pub use paths::{
    find_project_config, find_project_config_from, global_config_path, interpolate_env_vars,
    load_config, load_config_document, merge_configs, parse_config, parse_config_document,
    resolve_config_layer_paths, resolve_config_paths, system_config_path, ConfigLayerKind,
};
pub use provenance::{
    analyze, analyze_with, is_credential_path, load_layers, render_json, render_text, strategy_for,
    AttributionRule, Entry, Layer, LayerContents, LayerStatus, MergeShape, ProvenanceError, Report,
    ShadowedValue, StrategyEntry, CREDENTIAL_CONTAINERS, CREDENTIAL_FIELDS, CREDENTIAL_NAMES,
    STRATEGY_TABLE,
};
pub use schema::{
    AuthConfig, Config, DiscoveryConfig, DiscoveryMode, DiscoveryRootConfig, EggworkConfig,
    EggworkIsolationPolicy, EggworkNetworkPolicy, EggworkNodeProfile, ModelProfileConfig,
    ModelRouteConfig, ModelRouterConfig, OrchestrationConfig, OrchestrationTier, ProviderTimeout,
    ProviderTimeoutPhases, ReasoningCapabilityRecord, ReasoningCapabilityStatus, ReposConfig,
    ResolvedProviderTimeout, SchedulerConfig, SchedulerFairnessConfig, SchedulerQueueConfig,
    SchedulerQuotaConfig, SchedulerResourceConfig, SchedulerRolloutConfig, ScratchConfig,
    ScratchRetentionSettings, SymlinkPolicy, ToolAdvisorConfig, ToolAdvisorRemoteConfig,
    ToolAdvisorTrainingDataConfig, DEFAULT_PROVIDER_FIRST_EVENT_TIMEOUT_MS,
    DEFAULT_PROVIDER_IDLE_TIMEOUT_MS, DEFAULT_PROVIDER_RETRY_ATTEMPTS,
    DEFAULT_PROVIDER_SETUP_TIMEOUT_MS, MAX_PROVIDER_RETRY_ATTEMPTS,
    MAX_REASONING_CAPABILITY_LABELS, MAX_REASONING_CAPABILITY_LABEL_BYTES,
    SCRATCH_ORPHAN_GRACE_HOURS_DEFAULT, SCRATCH_ORPHAN_GRACE_HOURS_FLOOR,
    SCRATCH_RETENTION_DAYS_DEFAULT, SCRATCH_RETENTION_DAYS_FLOOR,
    SCRATCH_SWEEP_INTERVAL_MINUTES_DEFAULT, SCRATCH_SWEEP_INTERVAL_MINUTES_FLOOR,
    VIRTUAL_MODEL_PREFIX,
};
pub use watcher::ConfigWatcher;

/// Process-wide lock for the tests that mutate the environment.
///
/// The environment is process-global, so two tests that set or remove a
/// variable must not overlap — not even when they set different variables,
/// because the environment block is shared. Every env-mutating test in this
/// crate takes this lock.
#[cfg(test)]
pub(crate) static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
