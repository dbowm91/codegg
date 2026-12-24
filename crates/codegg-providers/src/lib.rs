macro_rules! debug_log {
    ($($arg:tt)*) => {
        tracing::debug!($($arg)*);
    };
}

pub mod additional;
pub mod anthropic;
pub mod auth_types;
pub mod azure;
pub mod bedrock;
pub mod cache;
pub mod capability;
pub mod chatgpt;
pub mod circuit;
pub mod cloudflare;
pub mod connection;
pub mod copilot;
pub mod crypto;
pub mod discovery;
pub mod eggpool;
pub mod error;
pub mod fallback;
pub mod gitlab;
pub mod google;
pub mod inline;
pub mod media_bounds;
pub mod media_capability;
pub mod oauth;
pub mod openai;
pub mod openai_compatible;
pub mod opencode_go;
pub mod opencode_zen;
pub mod openrouter;
pub mod provider_profile;
pub mod qualification;
mod request_budget;
pub mod responses_api;
pub mod retry;
pub mod setup_catalog;
pub mod text_tool_parser;
pub mod vertex;
pub mod wire;

pub use auth_types::{
    credential_tail_hint, incompatible_credential_message, mask_secret, AuthConfig, AuthError,
    AuthResolver, Credential, CredentialCapability, CredentialKind, CredentialStore,
    ExternalCommandProvider, ExternalCredential, ResolvedAuth, ResolvedAuthSource, ResolverContext,
    StoredCredentialRecord, CREDENTIAL_HINT_TAIL_LEN,
};
pub use chatgpt::ChatGptProvider;
pub use circuit::{CircuitBreaker, CircuitError, CircuitState};
pub use connection::{
    capability_for_provider_kind, validate_rotation_kind, ConnectionDescriptor, ConnectionError,
    ConnectionKind, CredentialResolver, CredentialStoreAdapter, CredentialStoreSecretResolver,
    ProviderConnection, ProviderConnectionDescriptor, ProviderConnectionFactory, ProviderFactory,
    ProviderKind, SecretRef, SecretReference, SecretResolutionError, SecretResolver,
};
pub use eggpool::{
    normalize_compatible_base_url, normalize_eggpool_base_url, parse_compatible_models_response,
    CompatibleCredentialProbe, CompatibleProbe, CredentialProbeOptions,
    CredentialVerificationOutcome, EggpoolApiKey, EggpoolCancellationToken, EggpoolModelSummary,
    EggpoolProbe, EggpoolProbeError, EggpoolProbeOptions, EggpoolProbeReasonCode,
    EggpoolProbeSummary, CREDENTIAL_PROBE_MAX_TOKENS, EGGPOOL_DEFAULT_PORT,
};
pub use error::{
    ProviderError, ProviderErrorClass, RetryDisposition, StorageError, MAX_RETRY_AFTER_HINT,
};
pub use inline::{
    register_inline_provider, InlineCredential, InlineModel, InlineProviderDescriptor,
    InlineProviderError, ProviderHeader, ProviderHeaders,
};
pub use media_capability::{
    CatalogEntry, MediaCapabilities, MediaKind, MediaSupport, CATALOG, MEDIA_WITHHELD_NOTICE,
};
pub use oauth::{
    OAuthBinding, OAuthProviderKind, CHATGPT_OAUTH_PROVIDER_ID, XAI_OAUTH_PROVIDER_ID,
};
pub use opencode_go::{qualify_models, unresolved_models, OpenCodeGoProvider};
// Capture seam. Only compiled under `cfg(test)` or the opt-in
// `capture-test-support` feature; absent from the shipped binary.
#[cfg(any(test, feature = "capture-test-support"))]
pub use opencode_go::PROVIDER_ID as OPENCODE_GO_PROVIDER_ID;
pub use provider_core::{
    assistant_text_content_value, builtin_registration_order, create_http_client,
    credential_capability_for, openai_tool_arguments_value, project_tool_call_history,
    register_builtin, register_builtin_with_config, register_builtin_with_config_connections,
    register_builtin_with_config_for_turn, ChatEvent, ChatRequest, ContentPart, EventStream,
    ImageUrl, Message, ModelInfo, ModelVariant, PromptCacheMode, Provider, ProviderCapabilities,
    ProviderCredentialCapability, ProviderPromptCacheHints, ProviderRegistry,
    ProviderRequestContext, ProviderWirePolicy, ReasoningVisibility, ResponseFormat, TokenUsage,
    ToolCall, ToolDefinition, TurnConnectionRoute, TurnCredentialError, TurnCredentialLocator,
    MAX_BUFFER_SIZE, MAX_REASONING_BYTES,
};
pub use provider_profile::{
    adapted_provider_ids, is_wire_resolved, resolve_route, shared_base_url, shared_provider_id,
    wire_resolved_models, ProfileError, RouteAuth, SurfaceRoute,
};
pub use qualification::{
    catalog_outcome_for_error, CatalogOutcome, CatalogRejected, CatalogUnavailable,
    CredentialEvidence, CredentialVerification, ProbeQualification,
};
pub use responses_api::{
    filter_artifacts_for_provider, validate_arguments, validate_call_count, validate_result_size,
    ArtifactRef, CompletedHostedCall, ContinuationState, HostedBackendPolicy, HostedCallIdentity,
    HostedProgramAdapter, HostedProgramEvent, HostedProgramMetadata, HostedUsage, InputValidation,
    ReservedCall, ResolvedBackend, ResponseItem, ResponseObject, ResponsesRequest,
    ResponsesStreamEvent, ResponsesTool, ResponsesTransport, ResponsesTransportConfig,
    ResponsesUsage, DEFAULT_REQUEST_TIMEOUT, DEFAULT_STREAM_IDLE_TIMEOUT, MAX_ARGUMENT_SIZE,
    MAX_INPUT_BODY_SIZE, MAX_NESTED_CALLS, MAX_RESPONSE_ITEMS, MAX_RESULT_SIZE,
    MAX_SSE_BUFFER_SIZE,
};
pub use retry::{
    AckState, ReconciliationOutcome, RetryChainId, RetryContext, RetryContextDto,
    UncertainSideEffect, UnifiedRetryDisposition, MAX_CHAIN_ATTEMPTS, MAX_CHAIN_DURATION,
    MAX_UNCERTAIN_DETAIL_CHARS,
};
pub use setup_catalog::{
    build_durable_provider, fixed_base_url, provider_setup_catalog, setup_definition,
    ProviderDefinition, SetupAuthFlow, SetupConstruction, SetupEndpointPolicy, SetupProbeStrategy,
    ANTHROPIC_BASE_URL, AZURE_ID, CEREBRAS_BASE_URL, CHATGPT_OAUTH_ID, COHERE_BASE_URL,
    CUSTOM_COMPATIBLE_ID, DEEPINFRA_BASE_URL, EGGPOOL_PRESET_DEFAULT_PORT, EGGPOOL_PRESET_ID,
    FIREWORKS_BASE_URL, GENERALCOMPUTE_BASE_URL, GOOGLE_ENDPOINT, GROQ_BASE_URL,
    LM_STUDIO_BASE_URL, MINIMAX_BASE_URL, MISTRAL_BASE_URL, NEURALWATT_BASE_URL, OLLAMA_BASE_URL,
    OPENAI_BASE_URL, OPENCODE_GO_BASE_URL, OPENCODE_ZEN_BASE_URL, OPENROUTER_ENDPOINT,
    OPENSCALE_BASE_URL, ORCAROUTER_BASE_URL, PERPLEXITY_BASE_URL, TOGETHER_BASE_URL,
    VENICE_BASE_URL, XAI_BASE_URL, XAI_OAUTH_ID,
};
// OAuth origin override for tests only; absent from shipped builds.
#[cfg(any(test, feature = "capture-test-support"))]
pub use setup_catalog::{set_oauth_test_base, OAuthTestBaseGuard};

// The core provider types and registration logic
mod provider_core;
