use crate::*;

pub(crate) async fn launch_tui(cli: &Cli) -> Result<(), AppError> {
    use codegg::core::instance::{
        connect_or_start_daemon_with_descriptor, ConnectOrStartOptions, CoreRuntimeMode,
    };

    let project_dir = env::current_dir()
        .ok()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();

    let config = Config::load_or_default();

    // Resolve the runtime mode with explicit overrides winning over
    // config, and the daemon-client mode being the default for plain
    // `codegg` invocations.
    let legacy_transport = cli.core_transport.map(|m| match m {
        CoreTransport::Inproc => "inproc".to_string(),
        CoreTransport::Stdio => "stdio".to_string(),
        CoreTransport::Socket => "socket".to_string(),
    });
    let env_transport = std::env::var("CODEGG_CORE_TRANSPORT").ok();
    let config_mode = config
        .daemon
        .as_ref()
        .and_then(|d| d.mode)
        .map(|m| match m {
            codegg::config::schema::DaemonModeConfig::DaemonClient => CoreRuntimeMode::DaemonClient,
            codegg::config::schema::DaemonModeConfig::StandaloneInproc => {
                CoreRuntimeMode::StandaloneInproc
            }
            codegg::config::schema::DaemonModeConfig::StandaloneStdio => {
                CoreRuntimeMode::StandaloneStdio
            }
        });

    let runtime_mode: CoreRuntimeMode = if cli.standalone {
        if legacy_transport.is_some() || cli.stdio {
            eprintln!("--standalone conflicts with --core-transport or --stdio; ignoring transport override");
        }
        CoreRuntimeMode::StandaloneInproc
    } else if cli.stdio {
        CoreRuntimeMode::StandaloneStdio
    } else if let Some(t) = legacy_transport.as_deref().or(env_transport.as_deref()) {
        match t.to_lowercase().as_str() {
            "inproc" => {
                eprintln!(
                    "warning: --core-transport inproc is deprecated; use --standalone instead"
                );
                CoreRuntimeMode::StandaloneInproc
            }
            "stdio" => {
                eprintln!("warning: --core-transport stdio is deprecated; use --stdio instead");
                CoreRuntimeMode::StandaloneStdio
            }
            "socket" => CoreRuntimeMode::DaemonClient,
            _ => CoreRuntimeMode::DaemonClient,
        }
    } else {
        config_mode.unwrap_or(CoreRuntimeMode::DaemonClient)
    };

    // Legacy `is_socket_mode` boolean preserved for downstream branches.
    let is_socket_mode = runtime_mode.is_daemon_client();
    let is_stdio_mode = runtime_mode.is_stdio();

    let notification_mgr = codegg_tui::components::notification::NotificationManager::new(
        config.notifications.clone().unwrap_or_default(),
    );

    // Boot the search backend (eggsearch by default) early so the
    // McpService is available to any in-process agent loop. This call
    // is idempotent: the daemon's TurnSubmit handler will reuse the
    // same Arc<RwLock<McpService>> rather than spawning a second
    // eggsearch process.
    //
    // `bootstrap_search_runtime` also hands back the owned context that
    // `/research` needs to derive its network authorization from
    // `[search].backend`. In socket mode the daemon owns the transport, so
    // the CLI must not spawn a second eggsearch process.
    let search_runtime = if is_socket_mode {
        Some(codegg::search_backend::SearchRuntimeContext::from_config(
            &config.search.clone().unwrap_or_default(),
        ))
    } else {
        let (ctx, _report) =
            codegg::search_backend::bootstrap::bootstrap_search_runtime(&config).await;
        Some(ctx)
    };

    // Only initialize heavy local resources for inproc/stdio modes.
    // In socket mode the daemon owns the DB, providers, scheduler, etc.
    let (pool, session_store, message_store, memory_store, user_prefs, model_ids, agents, snapshot) =
        if is_socket_mode {
            (None, None, None, None, None, Vec::new(), Vec::new(), None)
        } else {
            let pool = storage::init_migrated_legacy_project_store(Path::new(&project_dir)).await?;
            let session_store = Arc::new(SessionStore::new(pool.clone()));
            let message_store = Arc::new(MessageStore::new(pool.clone()));
            let user_prefs = storage::UserPreferences::new(pool.clone());
            let memory_store = initialize_memory_store();

            let mut registry = ProviderRegistry::new();
            let locators =
                codegg::core::session_selection::pool_connection_credential_locators(&pool).await;
            provider::register_builtin_with_config_connections(
                &mut registry,
                &config,
                &locators,
                None,
            );

            let discovery = provider::discovery::ModelDiscoveryService::new(PathBuf::new())
                .with_pool(pool.clone());
            discovery.initialize().await;
            let model_ids = if discovery.needs_refresh().await {
                let models = discovery.refresh(&registry).await;
                models
                    .iter()
                    .map(|m| format!("{}/{}", m.provider, m.id))
                    .collect()
            } else {
                discovery.get_model_ids().await
            };

            // Build the explicit asset context once and use it for
            // both the snapshot and the legacy agent list. The
            // snapshot is the canonical type; the agent list is
            // retained for legacy consumers that have not yet
            // migrated.
            let asset_ctx = codegg::agent::asset_context::AssetContextBuilder::new()
                .with_synthetic_project_id(codegg::agent::asset_context::ProjectId::new())
                .with_workspace_root(PathBuf::from(&project_dir))
                .build()?;
            let snapshot = codegg::agent::asset_snapshot_builder::ProjectAssetSnapshotBuilder::new(
                Arc::new(config.clone()),
            )
            .build(&asset_ctx)
            .map_err(|e| AppError::Other(anyhow::anyhow!("snapshot build failed: {e}")))?;
            let agents: Vec<codegg::agent::Agent> =
                snapshot.agents().map(|(_, ra)| ra.agent.clone()).collect();
            (
                Some(pool),
                Some(session_store),
                Some(message_store),
                memory_store,
                Some(user_prefs),
                model_ids,
                agents,
                Some(Arc::new(snapshot)),
            )
        };

    // The config must be threaded in, not re-derived: `App::with_config(.., None)`
    // leaves `cfg` empty, and every field it seeds from `cfg` — most visibly
    // `theme.name` — falls back to a hardcoded default, so a UI theme change came
    // back as `cyber-red` on the next launch despite `persist_theme_selection`
    // writing `theme.name` correctly. `vim_mode`, `keybinds`, `watcher` and the
    // shell settings likewise honour the config instead of their defaults.
    let mut app = tui::App::with_config(project_dir.clone(), Some(&config));
    if let Some(ref ss) = session_store {
        app.set_session_store(Arc::clone(ss));
    }
    if let Some(ref ms) = message_store {
        app.set_message_store(Arc::clone(ms));
    }
    if let Some(ref up) = user_prefs {
        app.set_preferences(up.clone());
    }
    // A model named by config or `-m` is the model to run: `set_models` adopts
    // the catalog's first entry when nothing is selected, so without this seed
    // provider iteration order decides and the configured model is ignored.
    if let Some(model) = cli.model.as_ref().or(config.model.as_ref()) {
        app.agent_state.current_model = model.clone();
    }
    app.set_models(model_ids.clone());
    // Lets the `/research` command reach the network under the same
    // `[search].backend` authority as `websearch`.
    if let Some(rt) = search_runtime {
        app.set_search_runtime(rt);
    }
    // Daemon-client mode deliberately does not resolve project agents in the
    // CLI process. Keep App's compiled-in agents as the rendering and input
    // fallback until a daemon-owned asset snapshot is available; replacing
    // them with the empty sentinel makes the header's active-agent lookup
    // panic on the first frame.
    app.set_agents(agents.clone());
    app.agent_state.snapshot = snapshot.clone();
    app.notification_manager = Some(notification_mgr);

    if is_socket_mode {
        // Pull theme from config only (no SQLite-backed preferences in socket mode)
        // apply_persisted_preferences is skipped since there's no pool.
    } else {
        // Pull the user's saved theme and last-used model out of SQLite and
        // apply them on top of the config-file defaults. Called once at
        // startup; live changes go through the dedicated persist_* helpers.
        app.apply_persisted_preferences();
    }

    // Build the subagent pool only for local modes. Scheduled work is owned
    // by the durable scheduler attached to the core daemon.
    if !is_socket_mode {
        let mut subagent_registry = ProviderRegistry::new();
        provider::register_builtin_with_config(&mut subagent_registry, &config);

        let subagent_pool = crate::agent::worker::SubAgentPool::new(
            &config,
            agents,
            subagent_registry,
            session_store
                .as_ref()
                .ok_or_else(|| {
                    AppError::Other(anyhow::anyhow!(
                        "session_store missing in non-socket mode (is_socket_mode=false must initialize it)"
                    ))
                })?
                .clone(),
            pool.clone(),
        )
        .await;
        app.subagent_pool = Some(Arc::new(subagent_pool));
    }

    // Create the shared LSP service early so it can be passed to both the
    // TUI (for security review) and the daemon (for agent prompt context).
    let lsp_service: Option<Arc<codegg::lsp::service::LspService>> = if !is_socket_mode {
        Some(
            codegg::lsp::configured_service_at_root(&config, Path::new(&project_dir)).map_err(
                |error| {
                    AppError::Other(anyhow::anyhow!(
                        "invalid LSP process admission configuration: {error}"
                    ))
                },
            )?,
        )
    } else {
        None
    };

    let core_client: Arc<dyn CoreClient> = if is_stdio_mode {
        let exe = std::env::current_exe()
            .map_err(|e| AppError::Other(anyhow::anyhow!("cannot resolve current exe: {}", e)))?;
        let args = vec!["core-stdio".to_string()];
        match codegg::core::transport::StdioCoreClient::spawn(
            exe.to_string_lossy().as_ref(),
            &args,
            Some(std::path::Path::new(&project_dir)),
        )
        .await
        {
            Ok(client) => Arc::new(client),
            Err(e) => {
                eprintln!("failed to initialize stdio core transport: {}", e);
                eprintln!("stdio mode is standalone: it does not connect to the singleton daemon.");
                std::process::exit(1);
            }
        }
    } else if is_socket_mode {
        // DaemonClient mode. Try to connect to an existing daemon; if
        // `auto_start` is enabled (default true), spawn one and wait.
        let paths =
            codegg::core::instance::DaemonPaths::resolve_for_endpoint(cli.core_endpoint.as_deref());
        let auto_start = config
            .daemon
            .as_ref()
            .and_then(|d| d.auto_start)
            .unwrap_or(true);
        let startup_timeout = std::time::Duration::from_millis(
            config
                .daemon
                .as_ref()
                .and_then(|d| d.startup_timeout_ms)
                .unwrap_or(10_000),
        );
        let outcome = connect_or_start_daemon_with_descriptor(
            ConnectOrStartOptions {
                paths,
                autostart: auto_start,
                startup_timeout,
                poll_interval: std::time::Duration::from_millis(100),
                executable: None,
            },
            codegg_client::FrontendDescriptor::new(
                "codegg-tui",
                codegg::protocol::frames::ClientKind::Tui,
                codegg::core::transport::SocketCoreClient::tui_client_capabilities(),
            ),
        )
        .await;
        match outcome {
            Ok(out) => {
                app.ui_state.mode = codegg_tui::app::state::AppMode::RemoteCore {
                    endpoint: out.endpoint.clone(),
                };
                Arc::new(out.client)
            }
            Err(e) => {
                eprintln!("Daemon not available: {}", e);
                eprintln!(
                    "Start it manually with `codegg daemon start`, set [daemon].auto_start = true, \
                     or pass --standalone for an in-process core."
                );
                std::process::exit(1);
            }
        }
    } else {
        // StandaloneInproc mode (explicit --standalone). Build a local core
        // backed by the SQLite pool and stores we initialized above. The
        // singleton daemon is not involved.
        let (daemon_search_runtime, _search_report) =
            codegg::search_backend::bootstrap::bootstrap_search_runtime(&config).await;
        let mut deps = codegg::core::runtime_deps::CoreRuntimeDeps::new(
            pool.clone(),
            app.subagent_pool.clone(),
            memory_store.as_ref().cloned(),
        );
        if let Some(service) = lsp_service.clone() {
            deps = deps.with_lsp_service(service);
        }
        Arc::new(codegg::core::InprocCoreClient::with_deps(
            deps.with_search_runtime(daemon_search_runtime),
            config.clone(),
        ))
    };
    // as one unit so the subscription can never be skipped. In
    // socket mode the agent loop runs inside the daemon, so streaming text,
    // turn completion, and turn failure only ever reach this process over
    // this subscription. Without it the TUI optimistically showed "working"
    // forever, even when the turn had already failed.
    app.attach_core_client(core_client);

    // The daemon is the single authority for the plugin
    // catalogue, so the TUI builds a plugin manager only when no daemon is
    // attached. This runs after `attach_core_client` so it sees the daemon.
    app.init_plugin_manager().await;

    // Top-level --approval-mode/--sandbox/--yolo seed the
    // daemon-owned preference once at startup through the single shared
    // `ExecutionPolicyArgs` validation authority (no expected revision: an
    // explicit invocation wins over the stored preference). The flag
    // itself is the deliberate act, so no blocking confirmation is
    // collected here; FullHost is strongly warned on stderr and the
    // startup restore notice below shows the daemon-resolved effective
    // state inside the TUI.
    match cli.policy.resolve() {
        Ok(Some(policy)) => {
            if policy.sandbox_profile.is_some_and(|p| p.is_full_host()) {
                eprintln!(
                    "WARNING: --sandbox full-host disables CodeGG filesystem containment; the process has the OS user's host authority and network is unrestricted"
                );
            }
            if policy.approval_mode.is_some_and(|m| m.as_str() == "yolo") {
                eprintln!(
                    "note: yolo mode skips approval prompts for escalations; explicit denies and the configured sandbox remain enforced"
                );
            }
            if let Some(client) = app.core_client.clone() {
                let request = codegg::core::new_request(
                    format!("cli-policy-override-{}", uuid::Uuid::new_v4()),
                    CoreRequest::RuntimePolicySet {
                        approval_mode: policy.approval_mode.map(|m| m.as_str().to_string()),
                        sandbox_profile: policy.sandbox_profile.map(|p| p.as_str().to_string()),
                        expected_revision: None,
                    },
                );
                match client.request(request).await {
                    Ok(CoreResponse::ApprovalPreference { preference }) => {
                        eprintln!(
                            "runtime policy: approval={} sandbox={} (revision {})",
                            preference.approval_mode.as_str(),
                            preference.sandbox_profile.as_str(),
                            preference.revision
                        );
                    }
                    Ok(CoreResponse::Error { code, message }) => {
                        eprintln!(
                            "warning: CLI policy override not applied ({}): {}",
                            code, message
                        );
                    }
                    Ok(other) => {
                        eprintln!(
                            "warning: CLI policy override got an unexpected response: {:?}",
                            other
                        );
                    }
                    Err(e) => {
                        eprintln!("warning: CLI policy override request failed: {}", e);
                    }
                }
            }
        }
        Ok(None) => {}
        Err(e) => {
            eprintln!("invalid policy flags: {}", e);
            std::process::exit(2);
        }
    }

    // Create a shared LspTool for security-review enrichment and other
    // LSP-backed TUI operations.  Only in local (non-socket) mode —
    // socket mode has no LspTool on the client side.
    if !is_socket_mode {
        if let Some(svc) = lsp_service {
            app.lsp_tool = Some(std::sync::Arc::new(
                codegg::tool::lsp::LspTool::with_cache_config(
                    svc,
                    codegg::tool::convert_lsp_cache_config(&config.lsp_semantic_cache),
                )
                .with_allowed_root(std::path::PathBuf::from(&project_dir)),
            ));
        }
    }

    if is_socket_mode {
        let n = app.init_remote_core().await;
        tracing::debug!("RemoteCore init: loaded {} models", n);
    }

    if let Some(agent_name) = &cli.agent {
        if let Some(idx) = app
            .agent_state
            .agents
            .iter()
            .position(|a| a.name == *agent_name)
        {
            app.agent_state.current_agent = idx;
        }
    }

    // Resolve the launch directory into typed project/workspace identities
    // before anything session-scoped runs. The TUI opens in a compatibility
    // tab that only carries the directory; `ensure_bound_project_context`
    // registers the canonical workspace and project, creating each on a miss.
    // Both registrations are idempotent, so a known directory returns the same
    // ids. Failures are non-fatal: the TUI still renders and reports the
    // specific error.
    if app.core_client.is_some() && app.active_project_id().is_none() {
        match app
            .bootstrap_launch_project_context(std::path::Path::new(&project_dir))
            .await
        {
            Ok(context) => {
                tracing::debug!(
                    project_id = %context.project_id,
                    workspace_id = %context.workspace_id,
                    "launch project context resolved"
                );
            }
            Err(e) => {
                eprintln!(
                    "warning: could not register {} as a project: {e}",
                    project_dir
                );
            }
        }
    }

    // Deterministic integration seam: exercise ordinary daemon-client and
    // TUI initialization without entering the terminal event loop. This is
    // intentionally opt-in and test-only; normal invocations continue into
    // the real event loop below. It sits after the launch-directory bootstrap
    // so the probe observes the same catalog registration a real launch does.
    if std::env::var_os("CODEGG_TUI_STARTUP_PROBE").is_some() {
        println!("TUI startup probe reached event-loop boundary");
        return Ok(());
    }

    if let Some(model) = &cli.model {
        app.agent_state.current_model = model.clone();
    }

    let mut skills = SkillIndex::new();
    skills.load(&project_dir).await?;

    if let Some(skill_prompt) = cli.session.as_ref() {
        if let Some(skill_body) = skills.activate(skill_prompt.trim_start_matches("skill:")) {
            app.prompt_state.prompt.set_text(skill_body);
        }
    }

    // The frontend command channel must exist before anything is enqueued
    // on it. `run_event_loop` only installed one once it was already
    // running, so the catalog refresh, manifest restore, and the git sidebar
    // probe used to find a `None` sender and drop their work without a
    // diagnostic. It has to be installed *before* session loading too:
    // `set_session` ends with `start_refresh_git_sidebar`, which spawns
    // through this channel. Binding the session first meant the startup
    // probe was silently discarded, leaving `GitSidebarState::branch` at
    // `None` forever and the sidebar permanently reading "not a git repo".
    app.ensure_tui_cmd_channel();

    if cli.no_session {
        app.prepare_startup_panels();
        tui::run_event_loop(&mut app).await?;
        return Ok(());
    }

    // The in-process store resolves the requested session id or creates a
    // fork; attachment in every mode goes back through SessionLoad so the
    // active tab adopts the daemon/core's canonical workspace binding.
    use codegg_tui::app::InitialSessionRequest;
    if let Some(ss) = &session_store {
        if let Some(fork_id) = &cli.fork {
            match ss.fork(fork_id).await {
                Ok(forked) => {
                    app.load_initial_session_via_core(InitialSessionRequest::Attach {
                        session_id: forked.id,
                    })
                    .await;
                }
                Err(e) => {
                    eprintln!("Failed to fork session: {}", e);
                }
            }
        } else if let Some(session_id) = &cli.session {
            match ss.get(session_id).await {
                Ok(Some(session)) => {
                    app.load_initial_session_via_core(InitialSessionRequest::Attach {
                        session_id: session.id,
                    })
                    .await;
                }
                Ok(None) => {
                    eprintln!("Session not found: {}", session_id);
                }
                Err(e) => {
                    eprintln!("Failed to load session: {}", e);
                }
            }
        } else if cli.continue_session {
            match ss.list(&project_dir, 1).await {
                Ok(sessions) if !sessions.is_empty() => {
                    app.load_initial_session_via_core(InitialSessionRequest::Attach {
                        session_id: sessions[0].id.clone(),
                    })
                    .await;
                }
                _ => {}
            }
        }
    } else {
        let request = if let Some(fork_id) = &cli.fork {
            InitialSessionRequest::Fork {
                session_id: fork_id.clone(),
            }
        } else if let Some(session_id) = &cli.session {
            InitialSessionRequest::Attach {
                session_id: session_id.clone(),
            }
        } else if cli.continue_session {
            InitialSessionRequest::Continue {
                project_dir: project_dir.clone(),
            }
        } else {
            // A plain launch opens a draft tab, not a durable session.
            // The first prompt creates the row; see App::ensure_launch_session.
            InitialSessionRequest::None
        };
        app.load_initial_session_via_core(request).await;
    }

    // The launch directory owns the session. Every session-scoped surface
    // (chat, files, agents, models) resolves its binding through the active
    // session, so opening CodeGG in a folder and having to press Ctrl+N before
    // any of them respond reads as a broken install rather than a missing
    // keystroke. The inproc branch had no plain-launch case — it only acted for
    // an explicit `--fork`/`--session`/`--continue` — so `--standalone` reached
    // the event loop with no session at all; this is a no-op whenever one is
    // already bound, which keeps the explicit-id paths exactly as they were.
    if !cli.no_session {
        app.ensure_launch_session();
    }

    // Kick off an async project catalog refresh so the eventual
    // picker UI has bounded summaries available without blocking the
    // event loop. The completion lands as a `ProjectCatalogRefreshed`
    // TuiCommand and is ignored on older daemons (capability not
    // advertised).
    if let (Some(_), true) = (app.core_client.as_ref(), !cli.no_session) {
        app.refresh_project_catalog();
    }

    // Milestone 4: kick off the manifest restore pipeline. This is
    // a non-blocking enqueue; the actual restore happens on the
    // TUI command channel.
    if !cli.no_session {
        #[allow(clippy::result_large_err)]
        let send_result = app
            .tui_cmd_tx
            .as_ref()
            .map(|tx| tx.try_send(codegg_tui::TuiCommand::ManifestRestoreRequested));
        if let Some(Err(e)) = send_result {
            tracing::warn!("failed to enqueue manifest restore request: {e}");
        }
    }

    // Kick off the runtime-policy restore snapshot. The completion
    // announces the daemon-restored approval/sandbox preference (and any
    // ceiling narrowing) once; the TUI manifest model hint stays
    // display-only and the daemon selection remains authoritative.
    if !cli.no_session {
        let request_id = app.policy_ui.request.begin();
        #[allow(clippy::result_large_err)]
        let send_result = app.tui_cmd_tx.as_ref().map(|tx| {
            tx.try_send(codegg_tui::TuiCommand::PolicySnapshotRequested {
                request_id,
                reason: codegg_tui::commands::policy::PolicySnapshotReason::StartupRestore,
            })
        });
        if let Some(Err(e)) = send_result {
            tracing::warn!("failed to enqueue policy restore request: {e}");
        }
    }

    // Prepare panels only after the active project/workspace binding and any
    // launch session have settled. The command channel above is already
    // installed, so a visible Terminal panel's create can be queued before the
    // event loop's first render.
    app.prepare_startup_panels();
    tui::run_event_loop(&mut app).await
}
