use crate::*;

pub(crate) async fn cmd_exec(
    json_input: Option<&str>,
    file_input: Option<&str>,
    format: OutputFormat,
    quiet: bool,
    session: Option<&str>,
    policy: Option<codegg::policy_surface::CliPolicyOverride>,
) -> Result<(), AppError> {
    let input_json = if let Some(path) = file_input {
        tokio::fs::read_to_string(path).await?
    } else if let Some(json_str) = json_input {
        json_str.to_string()
    } else {
        let mut buffer = String::new();
        std::io::stdin().read_to_string(&mut buffer)?;
        buffer
    };

    let input: ExecInput = serde_json::from_str(&input_json)
        .map_err(|e| AppError::Other(anyhow::anyhow!("Failed to parse exec input JSON: {}", e)))?;

    // Explicit headless flags map to the same daemon policy contract as
    // the TUI selector. Absent flags keep the legacy permissive exec
    // behavior (documented compatibility alias for autonomous workspace
    // execution).
    let mut exec_mode = ExecMode::new(
        quiet,
        matches!(format, OutputFormat::Json),
        session.map(String::from),
    );
    if let Some(policy) = policy {
        exec_mode = exec_mode.with_policy(policy);
    }
    let output = exec_mode.run(input).await?;
    exec_mode.print_output(&output);
    std::process::exit(ExecMode::exit_code(&output));
}

pub(crate) async fn run_single_shot(prompt: &str, cli: &Cli) -> Result<(), AppError> {
    let config = Config::load_or_default();
    let mut registry = ProviderRegistry::new();
    let locators = codegg::core::session_selection::user_connection_credential_locators().await;
    provider::register_builtin_with_config_connections(&mut registry, &config, &locators, None);

    let default_model = config.model.clone().unwrap_or_default();
    let model = cli.model.as_ref().unwrap_or(&default_model);
    let (provider_id, model_name) = codegg::exec::ExecMode::parse_model(model);

    let provider = registry
        .get(&provider_id)
        .ok_or_else(|| AppError::Other(anyhow::anyhow!("Provider not found: {}", provider_id)))?
        .clone_box();

    let cli_workspace_root = env::current_dir().map_err(|error| {
        AppError::Other(anyhow::anyhow!(
            "run mode requires a workspace root: {error}"
        ))
    })?;
    let project_dir = cli_workspace_root.to_string_lossy().to_string();
    let agents = agent::resolve_agents_with_context(&config, Some(Path::new(&project_dir)))?;
    let target_agent = cli
        .agent
        .as_deref()
        .unwrap_or(config.default_agent.as_deref().unwrap_or("build"));
    let selected_agent = agents
        .iter()
        .find(|a| a.name == target_agent)
        .cloned()
        .ok_or_else(|| AppError::Other(anyhow::anyhow!("Agent not found: {}", target_agent)))?;

    // Phase 3: Apply safety envelope to prevent custom files from escalating
    // permissions beyond session/config/hard policy bounds.
    let session_rules = codegg::permission::PermissionRuleset::default();
    // Operator-written levels only. The built-in `default_ruleset()` Ask list
    // is a fallback for an unclaimed tool, not a decision the operator made,
    // and clamping against it would discard the selected agent's own
    // declarations.
    let config_rules = codegg::permission::explicit_config_ruleset(Some(&config));
    let hard_deny = vec![
        "commit".to_string(),
        "todowrite".to_string(),
        "todoread".to_string(),
    ];
    let safe_agent =
        selected_agent.apply_safety_envelope(&session_rules, &config_rules, &hard_deny);

    let permission_checker = codegg::permission::PermissionChecker::new(
        Some(&config),
        codegg::permission::approval::canonical_permission_store_path(),
    )
    // The selected agent's own declarations are live on the main loop. Wired
    // before `with_active_mode` so an active built-in mode still narrows the
    // same tool (`merge_rulesets` lets the later ruleset win a tie).
    .with_agent_rules(safe_agent.permission_ruleset())
    .with_active_mode(&config);
    // Bootstraps the search backend (eggsearch by default) before the agent
    // loop starts. Idempotent if already bootstrapped. The explicit
    // runtime context flows into the registry so wrappers never
    // consult the deprecated process-global slots at execution time.
    let (search_runtime, _report) =
        codegg::search_backend::bootstrap::bootstrap_search_runtime(&config).await;
    let mcp_service = search_runtime.mcp();
    let tool_registry = codegg::tool::ToolRegistry::with_config_and_search_runtime_for_workspace(
        &config,
        search_runtime,
        Some(cli_workspace_root.clone()),
    );
    let mut available_tools: Vec<String> = tool_registry
        .list()
        .iter()
        .map(|tool| tool.name().to_string())
        .collect();
    available_tools.sort();
    // The CLI holds no managed checkout, so the fence contains
    // native writers inside the project directory and mints no permit.
    let writer_fence: Option<codegg::tool::writer_fence::SharedWriterFence> =
        Some(std::sync::Arc::new(
            codegg::tool::writer_fence::WorkspaceWriterFence::new(cli_workspace_root.clone()),
        ));
    let ledger_pool =
        match storage::init_migrated_daemon_catalog(&storage::DaemonPaths::default()).await {
            Ok(pool) => Some(pool),
            Err(error) => {
                tracing::warn!(
                    error = %error,
                    "request ledger store unavailable; this run records no ledger row"
                );
                None
            }
        };
    let session_id = match &ledger_pool {
        Some(pool) => {
            match create_cli_turn_session(pool, &cli_workspace_root, &safe_agent.name, &model_name)
                .await
            {
                Ok(session) => session.id,
                Err(error) => {
                    tracing::warn!(
                        error = %error,
                        "ephemeral session unavailable; this run's pool-backed stores degrade"
                    );
                    uuid::Uuid::new_v4().to_string()
                }
            }
        }
        None => uuid::Uuid::new_v4().to_string(),
    };
    let mut agent_loop = codegg::agent::r#loop::AgentLoop::new(
        agents.clone(),
        provider,
        permission_checker,
        tool_registry,
        config.clone(),
        mcp_service,
        ledger_pool,
        std::sync::Arc::new(codegg::context::InMemoryArtifactStore::new()),
        cli_workspace_root.clone(),
        session_id,
        writer_fence,
        // The CLI holds no daemon scope, so there is no reservation to
        // violate and processes stay unrestricted.
        None,
    );
    agent_loop.set_workspace_id(codegg_core::workspace::WorkspaceId::new());
    agent_loop.set_workspace_path_policy(
        codegg_core::workspace_services::WorkspacePathPolicy::for_root(cli_workspace_root.clone()),
    );
    agent_loop.set_agent(&safe_agent.name)?;

    // Top-level --approval-mode/--sandbox/--yolo map to the same
    // daemon policy contract as the TUI selector through the single
    // shared `ExecutionPolicyArgs` validation authority. Absent flags
    // leave the built-in Interactive/WorkspaceWrite snapshot untouched.
    match cli.policy.resolve() {
        Ok(Some(policy)) => {
            if let Some(mode) = policy.approval_mode {
                agent_loop.set_approval_mode(mode);
            }
            if let Some(profile) = policy.sandbox_profile {
                if profile.is_full_host() {
                    eprintln!(
                        "WARNING: --sandbox full-host disables CodeGG filesystem containment; the process has the OS user's host authority"
                    );
                }
                agent_loop.set_sandbox_profile(profile);
            }
        }
        Ok(None) => {}
        Err(e) => {
            return Err(AppError::Other(anyhow::anyhow!(
                "invalid execution policy flags: {}",
                e
            )));
        }
    }

    let resolved_profile = codegg::model_profile::ModelProfileResolver::new(&config)
        .resolve_for_provider(Some(&provider_id), &model_name);
    let adapter = codegg::model_profile::resolve_adapter(Some(&provider_id), &model_name);
    let ctx = codegg::agent::asset_context::AssetContextBuilder::new()
        .with_synthetic_project_id(codegg::agent::asset_context::ProjectId::new())
        .with_workspace_root(std::path::Path::new(&project_dir))
        .build()?;
    let mut runtime_blocks = Vec::new();
    let instruction_resolution =
        codegg::agent::instructions::ProjectInstructionResolver::with_defaults().resolve(&ctx);
    if !instruction_resolution.merged.is_empty() {
        runtime_blocks.push(codegg::agent::prompt::PromptBlock::optional(
            codegg::agent::prompt::PromptBlockKind::ProjectInstructions,
            "assets:instructions",
            &instruction_resolution.merged,
        ));
    }
    let compiled_prompt = codegg::agent::prompt::PromptCompiler::compile(
        codegg::agent::prompt::PromptCompilerInput {
            subject: codegg::agent::prompt::PromptSubject::Primary,
            agent: &safe_agent,
            model_profile: &resolved_profile,
            config: &config,
            tools: &available_tools,
            skills: &[],
            agents: &agents,
            is_plan_mode: false,
            snapshot: None,
            pin: None,
            execution: None,
            adapter_fingerprint: Some(&adapter.fingerprint),
            runtime_blocks: &runtime_blocks,
        },
    );
    agent_loop.set_prompt_compiler_fingerprint(compiled_prompt.fingerprint.clone());
    agent_loop.set_prompt_section_digests(codegg::agent::prompt::section_digests(
        &compiled_prompt.blocks,
    ));

    let request = provider::ChatRequest {
        messages: vec![provider::Message::User {
            content: vec![provider::ContentPart::Text {
                text: prompt.to_string().into(),
            }],
        }],
        model: model_name.to_string(),
        tools: None,
        system: Some(compiled_prompt.text),
        temperature: safe_agent.temperature,
        top_p: safe_agent.top_p,
        max_tokens: None,
        response_format: None,
        thinking_budget: safe_agent.thinking_budget,
        reasoning_effort: safe_agent.reasoning_effort,
        context: provider::ProviderRequestContext::default(),
    };

    let events = agent_loop.run(request).await?;
    let mut processor = codegg::agent::processor::EventProcessor::new();
    let mut final_usage = None;
    for event in events {
        if let provider::ChatEvent::Finish { usage, .. } = &event {
            final_usage = Some((usage.input_tokens, usage.output_tokens));
        }
        processor.process(&event);
    }
    print!("{}", cli.output_format.format(processor.text()));
    println!();
    if !cli.quiet {
        if let Some((input, output)) = final_usage {
            eprintln!("\nTokens: {} input, {} output", input, output);
        }
    }

    Ok(())
}

pub(crate) fn cli_project_id(workspace_root: &Path) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(workspace_root.to_string_lossy().as_bytes());
    format!("cli-{:x}", hasher.finalize())
}

pub(crate) async fn create_cli_turn_session(
    pool: &sqlx::SqlitePool,
    workspace_root: &Path,
    agent: &str,
    model: &str,
) -> Result<Session, StorageError> {
    SessionStore::new(pool.clone())
        .create(codegg::session::CreateSession {
            project_id: cli_project_id(workspace_root),
            directory: workspace_root.to_string_lossy().into_owned(),
            title: Some("CLI run".to_string()),
            parent_id: None,
            workspace_id: None,
            agent: Some(agent.to_string()),
            model: Some(model.to_string()),
            tags: None,
            provider_connection_id: None,
            provider_connection_revision: None,
            model_catalog_revision: None,
            selected_model_id: None,
        })
        .await
}
