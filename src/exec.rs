use crate::agent::r#loop::AgentLoop;
use crate::agent::{self, processor::EventProcessor, EMERGENCY_DEFAULT_MODEL};
use crate::config::schema::Config;
use crate::error::{AppError, ProviderError, ToolError};
use crate::permission::PermissionChecker;
use crate::provider::inline::{register_inline_provider, InlineProviderDescriptor};
use crate::provider::{ChatEvent, ChatRequest, ContentPart, Message, ProviderRequestContext};
use codegg_core::session::qualified_model::ModelAddress;
use serde::{Deserialize, Serialize};
use std::time::Instant;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecInput {
    pub prompt: String,
    pub model: Option<String>,
    pub agent: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecOutput {
    pub success: bool,
    pub result: Option<String>,
    pub tools_used: Vec<String>,
    pub tokens_used: Option<usize>,
    pub duration_ms: Option<u64>,
    pub error: Option<String>,
    pub code: Option<String>,
}

impl ExecOutput {
    pub fn success(
        result: String,
        tools_used: Vec<String>,
        tokens_used: usize,
        duration_ms: u64,
    ) -> Self {
        Self {
            success: true,
            result: Some(result),
            tools_used,
            tokens_used: Some(tokens_used),
            duration_ms: Some(duration_ms),
            error: None,
            code: None,
        }
    }

    pub fn error(error: String, code: String) -> Self {
        Self {
            success: false,
            result: None,
            tools_used: Vec::new(),
            tokens_used: None,
            duration_ms: None,
            error: Some(error),
            code: Some(code),
        }
    }
}

pub struct ExecMode {
    quiet: bool,
    json_output: bool,
    session_id: Option<String>,
    /// Explicit headless policy. `None` keeps the legacy permissive
    /// exec behavior (documented compatibility alias for autonomous
    /// workspace execution); `Some` selects the same daemon
    /// `ApprovalMode`/`SandboxProfile` contract the TUI selector uses.
    policy: Option<crate::policy_surface::CliPolicyOverride>,
    provider_descriptor: Option<InlineProviderDescriptor>,
}

impl ExecMode {
    pub fn new(quiet: bool, json_output: bool, session_id: Option<String>) -> Self {
        Self {
            quiet,
            json_output,
            session_id,
            policy: None,
            provider_descriptor: None,
        }
    }

    pub fn with_provider_descriptor(mut self, descriptor: InlineProviderDescriptor) -> Self {
        self.provider_descriptor = Some(descriptor);
        self
    }

    /// Select an explicit approval/sandbox contract instead of the legacy
    /// permissive default.
    pub fn with_policy(mut self, policy: crate::policy_surface::CliPolicyOverride) -> Self {
        self.policy = Some(policy);
        self
    }

    pub async fn run(&self, input: ExecInput) -> Result<ExecOutput, AppError> {
        let start = Instant::now();

        if !self.quiet {
            eprintln!("Starting exec mode...");
        }

        let mut config = match Config::load() {
            Ok(config) => config,
            Err(error) => {
                if self.provider_descriptor.is_none() {
                    return Err(AppError::Config(error.into()));
                }
                tracing::warn!(
                    error = %error,
                    "provider descriptor session continues without a config file"
                );
                Config::default()
            }
        };
        let mut registry = crate::provider::ProviderRegistry::new();
        if let Some(descriptor) = &self.provider_descriptor {
            register_inline_provider(&mut registry, descriptor).map_err(|error| {
                AppError::Other(anyhow::anyhow!("Invalid provider descriptor: {error}"))
            })?;
        } else {
            // A resolved provider connection is the authority for its own provider,
            // here as in a turn. Without this the registry falls back to counting
            // credential-store records, and any provider whose rotation left an
            // orphan behind has two — so the provider simply vanishes with
            // `Provider not found` even though a healthy connection holds its key.
            let locators =
                crate::core::session_selection::user_connection_credential_locators().await;
            crate::provider::register_builtin_with_config_connections(
                &mut registry,
                &config,
                &locators,
                None,
            );
        }

        let default_model = config
            .model
            .clone()
            .unwrap_or_else(|| EMERGENCY_DEFAULT_MODEL.to_string());
        let model = match (input.model, &self.provider_descriptor) {
            (Some(model), _) => model,
            (None, Some(descriptor)) => descriptor
                .models
                .first()
                .map(|declared| format!("{}/{}", descriptor.id, declared.id))
                .unwrap_or(default_model),
            (None, None) => default_model,
        };
        let (provider_id, model_name) = match &self.provider_descriptor {
            Some(descriptor) => match model.find('/') {
                Some(position) => (descriptor.id.clone(), model[position + 1..].to_string()),
                None => (descriptor.id.clone(), model.clone()),
            },
            None => Self::parse_model(&model),
        };
        if let Some(descriptor) = &self.provider_descriptor {
            if let Some(declared) = descriptor
                .models
                .iter()
                .find(|declared| declared.id == model_name)
            {
                crate::model_profile::InlineModelProfile::from_inline_model(declared)
                    .apply_to_config(&mut config);
            }
        }

        // The key a string names is not always the key it wrote: a kind with one
        // active connection registers under the bare kind. A descriptor session has one provider, so
        // it keeps the descriptor's own id.
        let provider_id = match &self.provider_descriptor {
            Some(_) => provider_id,
            None => crate::core::session_selection::user_resolved_provider_key(&model).await,
        };
        let provider = registry.get(&provider_id).ok_or_else(|| {
            AppError::Other(anyhow::anyhow!("Provider not found: {}", provider_id))
        })?;

        let project_root = std::env::current_dir().ok();
        let all_agents = agent::resolve_agents_with_context(&config, project_root.as_deref())?;
        let agent_name = if let Some(name) = input.agent {
            let candidate = all_agents
                .iter()
                .find(|candidate| candidate.name == name)
                .ok_or_else(|| AppError::Other(anyhow::anyhow!("Agent not found: {name}")))?;
            if !candidate.resolved_axes().0 {
                return Err(AppError::Other(anyhow::anyhow!(
                    "Agent '{name}' is not selectable as the active agent"
                )));
            }
            name
        } else {
            crate::agent::file_agents::find_default_agent(&all_agents)
                .map(|agent| agent.name.clone())
                .ok_or_else(|| AppError::Other(anyhow::anyhow!("No default agent is available")))?
        };

        let permission_checker = PermissionChecker::new(
            Some(&config),
            crate::permission::approval::canonical_permission_store_path(),
        )
        .with_exec_mode();
        if let Some(policy) = &self.policy {
            // Explicit headless contract. The legacy permissive
            // ruleset above stays (ordinary tools must not block headless
            // runs), but the execution snapshot carries the requested
            // mode/profile so security/sensitive escalations, receipts,
            // and sandbox enforcement follow the same contract as the TUI.
            if let Some(mode) = policy.approval_mode {
                eprintln!("exec approval mode: {}", mode.as_str());
            }
            if let Some(profile) = policy.sandbox_profile {
                eprintln!("exec sandbox profile: {}", profile.as_str());
                if profile.is_full_host() {
                    eprintln!(
                        "WARNING: exec requested full-host access: CodeGG filesystem containment is disabled and the process has the OS user's host authority"
                    );
                }
            }
        }
        // Bootstraps the search backend (eggsearch by default) before the agent
        // loop starts. Idempotent if already bootstrapped. The explicit
        // runtime context flows into the registry so wrappers never
        // consult the deprecated process-global slots at execution time.
        let exec_workspace_root = project_root.clone().ok_or_else(|| {
            AppError::Other(anyhow::anyhow!("exec mode requires a workspace root"))
        })?;
        let (search_runtime, _report) =
            crate::search_backend::bootstrap::bootstrap_search_runtime(&config).await;
        let mcp_service = search_runtime.mcp();
        let tool_registry = crate::tool::ToolRegistry::with_config_and_search_runtime_for_workspace(
            &config,
            search_runtime,
            Some(exec_workspace_root.clone()),
        );

        let invocation_session_id = self
            .session_id
            .clone()
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let invocation_session_id = codegg_core::context::SessionId::parse(&invocation_session_id)
            .map_err(|error| AppError::Other(anyhow::anyhow!(error.to_string())))?
            .as_str()
            .to_owned();
        // Exec mode has no managed checkout, so the fence
        // contains native writers inside the project root and mints no
        // permit.
        let writer_fence: Option<crate::tool::writer_fence::SharedWriterFence> =
            Some(std::sync::Arc::new(
                crate::tool::writer_fence::WorkspaceWriterFence::new(exec_workspace_root.clone()),
            ));
        let mut loop_instance = AgentLoop::new(
            all_agents,
            provider.clone_box(),
            permission_checker,
            tool_registry,
            config,
            mcp_service,
            None,
            std::sync::Arc::new(crate::context::InMemoryArtifactStore::new()),
            exec_workspace_root.clone(),
            invocation_session_id.clone(),
            writer_fence,
            // The standalone exec path owns no daemon scope, so there is no
            // reservation to violate and processes stay unrestricted.
            None,
        );
        loop_instance.set_agent(&agent_name)?;
        loop_instance.set_workspace_id(codegg_core::workspace::WorkspaceId::new());
        loop_instance.set_workspace_path_policy(
            codegg_core::workspace_services::WorkspacePathPolicy::for_root(
                exec_workspace_root.clone(),
            ),
        );
        loop_instance.setup_question_channel_for_exec();
        if let Some(policy) = &self.policy {
            if let Some(mode) = policy.approval_mode {
                loop_instance.set_approval_mode(mode);
            }
            if let Some(profile) = policy.sandbox_profile {
                loop_instance.set_sandbox_profile(profile);
            }
        }

        let messages = vec![Message::User {
            content: vec![ContentPart::Text {
                text: input.prompt.into(),
            }],
        }];

        let request = ChatRequest {
            messages,
            model: model_name,
            tools: None,
            system: None,
            temperature: None,
            top_p: None,
            max_tokens: None,
            response_format: None,
            thinking_budget: None,
            reasoning_effort: None,
            context: ProviderRequestContext {
                session_id: Some(invocation_session_id.into()),
                ..Default::default()
            },
        };

        match loop_instance.run(request).await {
            Ok(events) => {
                let mut processor = EventProcessor::new();
                let mut tools_used = Vec::new();
                let mut total_tokens = 0;

                for event in &events {
                    processor.process(event);
                    if let ChatEvent::ToolCall(tc) = event {
                        let tool_name = tc.name.to_string();
                        if !tools_used.contains(&tool_name) {
                            tools_used.push(tool_name);
                        }
                    }
                    if let ChatEvent::Finish { usage, .. } = event {
                        total_tokens = usage.input_tokens + usage.output_tokens;
                    }
                }

                let duration_ms = start.elapsed().as_millis() as u64;
                let result = processor.text().to_string();

                if !self.quiet {
                    eprintln!("Completed in {}ms, {} tokens", duration_ms, total_tokens);
                }

                Ok(ExecOutput::success(
                    result,
                    tools_used,
                    total_tokens,
                    duration_ms,
                ))
            }
            Err(e) => {
                let duration_ms = start.elapsed().as_millis() as u64;
                let (code, msg) = Self::classify_error(&e);
                Ok(ExecOutput::error(
                    format!("{}: {} ({}ms)", msg, e, duration_ms),
                    code,
                ))
            }
        }
    }

    /// Split a model selection string into the provider registration key and
    /// the model id. Shared by `exec` and the root one-shot path so both
    /// spellings resolve models identically.
    ///
    /// `KIND:NAME/MODEL` names one connection, `KIND/MODEL` keeps its legacy
    /// meaning, and a bare model id still defaults to `openai`. The split is
    /// the shared grammar rather than a second one, so this surface cannot
    /// drift from what `/models` resolves. Invalid qualified input returns an
    /// empty key so the existing exact registry lookup refuses it.
    pub fn parse_model(model: &str) -> (String, String) {
        let parsed = ModelAddress::parse(model);
        if !model.contains('/') {
            if parsed.is_err() && model.contains(':') {
                return (String::new(), String::new());
            }
            return ("openai".to_string(), model.to_string());
        }
        match parsed {
            Ok(address) => (
                address.provider_key().to_string(),
                address.model().to_string(),
            ),
            Err(_) => (String::new(), String::new()),
        }
    }

    fn classify_error(error: &AppError) -> (String, String) {
        match error {
            AppError::Permission(_) => (
                "PERMISSION_ERROR".to_string(),
                "Permission denied".to_string(),
            ),
            AppError::Provider(ProviderError::Auth(_)) => (
                "AUTH_ERROR".to_string(),
                "Authentication failed".to_string(),
            ),
            AppError::Provider(ProviderError::RateLimit)
            | AppError::Provider(ProviderError::RateLimited { .. }) => {
                ("RATE_LIMIT".to_string(), "Rate limit exceeded".to_string())
            }
            AppError::Provider(ProviderError::Timeout(_)) => {
                ("TIMEOUT".to_string(), "Request timed out".to_string())
            }
            AppError::Provider(ProviderError::ModelNotFound(_)) => {
                ("MODEL_NOT_FOUND".to_string(), "Model not found".to_string())
            }
            AppError::Provider(ProviderError::CircuitOpen(name)) => (
                "CIRCUIT_OPEN".to_string(),
                format!("Provider circuit open: {}", name),
            ),
            AppError::Provider(ProviderError::Api { code, message, .. }) => (
                "API_ERROR".to_string(),
                format!("API error [{}]: {}", code, message),
            ),
            AppError::Provider(ProviderError::Stream(_))
            | AppError::Provider(ProviderError::Transport { .. }) => {
                ("STREAM_ERROR".to_string(), "Stream error".to_string())
            }
            AppError::Provider(ProviderError::NotFound(_)) => (
                "PROVIDER_NOT_FOUND".to_string(),
                "Provider not found".to_string(),
            ),
            AppError::Io(_) => ("IO_ERROR".to_string(), "I/O error".to_string()),
            AppError::Config(_) => (
                "CONFIG_ERROR".to_string(),
                "Configuration error".to_string(),
            ),
            AppError::Storage(_) => ("STORAGE_ERROR".to_string(), "Storage error".to_string()),
            AppError::Tool(ToolError::NotFound(_)) => {
                ("TOOL_NOT_FOUND".to_string(), "Tool not found".to_string())
            }
            AppError::Tool(ToolError::Timeout(_)) => {
                ("TOOL_TIMEOUT".to_string(), "Tool timeout".to_string())
            }
            AppError::Tool(ToolError::Permission(_)) => (
                "TOOL_PERMISSION".to_string(),
                "Tool permission denied".to_string(),
            ),
            AppError::Tool(ToolError::Disabled(_)) => {
                ("TOOL_DISABLED".to_string(), "Tool disabled".to_string())
            }
            AppError::Tool(ToolError::BackendUnavailable(_)) => (
                "TOOL_BACKEND_UNAVAILABLE".to_string(),
                "Tool execution backend unavailable".to_string(),
            ),
            AppError::Tool(_) => ("TOOL_ERROR".to_string(), "Tool execution error".to_string()),
            AppError::Mcp(_) => ("MCP_ERROR".to_string(), "MCP error".to_string()),
            AppError::Lsp(_) => ("LSP_ERROR".to_string(), "LSP error".to_string()),
            AppError::Plugin(_) => ("PLUGIN_ERROR".to_string(), "Plugin error".to_string()),
            AppError::Agent(_) => ("AGENT_ERROR".to_string(), "Agent error".to_string()),
            AppError::Json(_) => ("JSON_ERROR".to_string(), "JSON error".to_string()),
            AppError::Http(_) => ("HTTP_ERROR".to_string(), "HTTP error".to_string()),
            AppError::Other(_) => ("EXECUTION_ERROR".to_string(), "Execution error".to_string()),
            // A cancelled turn was previously reported as `Other`, so it
            // keeps the same classification it always had.
            AppError::Cancelled => ("EXECUTION_ERROR".to_string(), "Execution error".to_string()),
            AppError::Worktree(_) => ("WORKTREE_ERROR".to_string(), "Worktree error".to_string()),
            AppError::Upgrade(_) => ("UPGRADE_ERROR".to_string(), "Upgrade error".to_string()),
            AppError::Clipboard(_) => {
                ("CLIPBOARD_ERROR".to_string(), "Clipboard error".to_string())
            }
            AppError::Tui(_) => ("TUI_ERROR".to_string(), "TUI error".to_string()),
            AppError::RunStore(_) => ("RUN_STORE_ERROR".to_string(), "Run store error".to_string()),
        }
    }

    pub fn print_output(&self, output: &ExecOutput) {
        if self.json_output {
            println!("{}", serde_json::to_string(output).unwrap_or_else(|_| r#"{"success":false,"error":"json serialization failed","code":"INTERNAL_ERROR"}"#.to_string()));
        } else if output.success {
            if let Some(ref result) = output.result {
                println!("{}", result);
            }
        } else if let (Some(ref error), Some(ref code)) = (&output.error, &output.code) {
            eprintln!("Error [{}]: {}", code, error);
        } else if let Some(ref error) = output.error {
            eprintln!("Error: {}", error);
        }
    }

    pub fn exit_code(output: &ExecOutput) -> i32 {
        if output.success {
            0
        } else {
            1
        }
    }
}

#[cfg(test)]
mod model_selection_grammar {
    use super::ExecMode;

    #[test]
    fn a_named_connection_is_carried_as_the_provider_key() {
        assert_eq!(
            ExecMode::parse_model("openai:alpha/gpt-4o"),
            ("openai:alpha".to_string(), "gpt-4o".to_string())
        );
    }

    #[test]
    fn a_legacy_pair_and_a_bare_model_keep_their_meaning() {
        assert_eq!(
            ExecMode::parse_model("openai/gpt-4o"),
            ("openai".to_string(), "gpt-4o".to_string())
        );
        assert_eq!(
            ExecMode::parse_model("gpt-4o"),
            ("openai".to_string(), "gpt-4o".to_string())
        );
    }

    #[test]
    fn the_other_storage_form_loses_only_its_prefix() {
        assert_eq!(
            ExecMode::parse_model("other:opencode_go/gpt-5"),
            ("opencode_go".to_string(), "gpt-5".to_string())
        );
    }

    #[test]
    fn a_named_connection_without_a_model_is_refused() {
        assert_eq!(
            ExecMode::parse_model("openai:alpha"),
            (String::new(), String::new())
        );
    }
}
