use crate::*;

pub(crate) fn resolve_endpoint(endpoint: Option<String>) -> String {
    codegg::core::instance::DaemonPaths::resolve_for_endpoint(endpoint.as_deref()).endpoint_uri()
}

/// The bounded wait for a daemon scratch report.
///
/// The socket client applies no timeout of its own, so the CLI applies one.
/// A report is a bounded measurement; a daemon that cannot answer inside the
/// bound is reported as unavailable rather than hanging the command.
pub(crate) const SCRATCH_REPORT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// How many trees the human-readable scratch report prints.
pub(crate) const SCRATCH_REPORT_TREE_ROWS: usize = 50;

/// Fetch the daemon's scratch usage report over the local socket.
///
/// The daemon answers from its own snapshot unless a fresh measurement is
/// asked for. The request names nothing: the daemon reports the trees it
/// owns.
pub(crate) async fn fetch_scratch_usage_report(
    client: &codegg::core::transport::SocketCoreClient,
    refresh: bool,
) -> Result<codegg::protocol::scratch::ScratchUsageReportDto, String> {
    let request = codegg::core::new_request(
        "scratch-usage-1".into(),
        CoreRequest::ScratchUsage {
            request: codegg::protocol::scratch::ScratchUsageRequestDto { refresh },
        },
    );
    let response = client
        .request_bounded(request, SCRATCH_REPORT_TIMEOUT)
        .await
        .map_err(|error| {
            // The socket server drops a frame it cannot decode, so a daemon that
            // predates this request answers nothing at all. Hanging is not an
            // acceptable degradation, so the bound turns that silence into a
            // typed error.
            format!(
                "the running daemon does not support scratch usage ({error}); restart it to \
                 upgrade"
            )
        })?;
    match response {
        CoreResponse::ScratchUsage { report } => Ok(report),
        CoreResponse::Error { code, message } => Err(format!("{code}: {message}")),
        other => Err(format!("unexpected response: {other:?}")),
    }
}

/// Fetch the daemon's verdict on one scratch tree.
///
/// The tree is named by its opaque digest, never by a path.
pub(crate) async fn fetch_scratch_reclaim_result(
    client: &codegg::core::transport::SocketCoreClient,
    tree: &str,
    apply: bool,
) -> Result<codegg::protocol::scratch::ScratchReclaimResultDto, String> {
    let request = codegg::core::new_request(
        "scratch-reclaim-1".into(),
        CoreRequest::ScratchReclaim {
            request: codegg::protocol::scratch::ScratchReclaimRequestDto {
                tree: tree.to_string(),
                apply,
            },
        },
    );
    let response = client
        .request_bounded(request, SCRATCH_REPORT_TIMEOUT)
        .await
        .map_err(|error| {
            format!(
                "the running daemon does not support scratch reclaim ({error}); restart it to \
                 upgrade"
            )
        })?;
    match response {
        CoreResponse::ScratchReclaim { result } => Ok(result),
        CoreResponse::Error { code, message } => Err(format!("{code}: {message}")),
        other => Err(format!("unexpected response: {other:?}")),
    }
}

/// Print the daemon's verdict on one scratch tree.
pub(crate) fn print_scratch_reclaim_result(
    result: &codegg::protocol::scratch::ScratchReclaimResultDto,
) {
    println!(
        "Scratch reclaim {}",
        &result.digest[..12.min(result.digest.len())]
    );
    println!("  Verdict: {}", scratch_verdict_name(result.verdict));
    println!("  Entries: {}", result.entry_count);
    println!("  Size: {}", format_bytes(result.byte_count));
    if result.quarantined {
        println!("  Quarantined: the automatic path already refused this tree");
    }
    if let Some(refusal) = result.refusal {
        println!(
            "  Automatic-path refusal: {}",
            scratch_refusal_name(refusal)
        );
    }
    if result.dry_run {
        println!("  Dry run: nothing was removed. Re-run with --apply to remove it.");
    } else if result.removed {
        println!("  Removed.");
    }
}

/// The stable name of a reclaim verdict.
pub(crate) fn scratch_verdict_name(
    verdict: codegg::protocol::scratch::ScratchReclaimVerdictDto,
) -> &'static str {
    use codegg::protocol::scratch::ScratchReclaimVerdictDto;
    match verdict {
        ScratchReclaimVerdictDto::Reclaimable => "reclaimable",
        ScratchReclaimVerdictDto::Refused => "refused",
        ScratchReclaimVerdictDto::Leased => "leased (the tree is still in use)",
        ScratchReclaimVerdictDto::Removed => "removed",
        ScratchReclaimVerdictDto::Absent => "absent",
    }
}

/// The stable name of a refusal reason.
pub(crate) fn scratch_refusal_name(
    refusal: codegg::protocol::scratch::ScratchReclaimRefusalDto,
) -> &'static str {
    use codegg::protocol::scratch::ScratchReclaimRefusalDto;
    match refusal {
        ScratchReclaimRefusalDto::SymbolicLink => "symbolic_link",
        ScratchReclaimRefusalDto::NonRegularEntry => "non_regular_entry",
        ScratchReclaimRefusalDto::OwnershipUnverifiable => "ownership_unverifiable",
    }
}

pub(crate) fn print_scratch_usage_report(
    report: &codegg::protocol::scratch::ScratchUsageReportDto,
) {
    println!(
        "Scratch usage (measured {})",
        format_epoch_millis(report.generated_at_ms)
    );
    println!("  Trees: {}", report.tree_count);
    if report.unreported_trees > 0 {
        println!("  Unreported trees: {}", report.unreported_trees);
    }
    println!("  Total size: {}", format_bytes(report.total_bytes));
    let quarantined = report.trees.iter().filter(|tree| tree.quarantined).count();
    let refused = report
        .trees
        .iter()
        .filter(|tree| tree.reclaimable == Some(false))
        .count();
    let unknown = report
        .trees
        .iter()
        .filter(|tree| tree.reclaimable.is_none())
        .count();
    println!("  Quarantined trees: {quarantined}");
    println!("  Trees the reclaim path would refuse: {refused}");
    if unknown > 0 {
        println!("  Trees with no verdict (the walk did not finish reading them): {unknown}");
    }
    if report.truncated {
        println!("  Note: the measurement hit a bound; the totals are partial");
    }
    if report.trees.is_empty() {
        return;
    }
    println!();
    println!(
        "  {:<14}  {:>10}  {:>5}  {:>8}  RECLAIMABLE",
        "DIGEST", "SIZE", "FILES", "AGE"
    );
    for tree in report.trees.iter().take(SCRATCH_REPORT_TREE_ROWS) {
        println!(
            "  {:<14}  {:>10}  {:>5}  {:>8}  {}",
            &tree.digest[..12.min(tree.digest.len())],
            format_bytes(tree.total_bytes),
            tree.file_count,
            format_age(tree.newest_modified_ms),
            match tree.reclaimable {
                Some(true) => "yes".to_string(),
                Some(false) => match tree.refusal {
                    // The reason is the operator's only clue to which rule
                    // refused the tree, and it is what distinguishes a tree
                    // the daemon cannot prove it owns from one holding a
                    // planted link.
                    Some(refusal) => format!("no ({})", scratch_refusal_name(refusal)),
                    None => "no".to_string(),
                },
                None => "unknown".to_string(),
            },
        );
    }
    if report.trees.len() > SCRATCH_REPORT_TREE_ROWS {
        println!(
            "  ... and {} more tree(s)",
            report.trees.len() - SCRATCH_REPORT_TREE_ROWS
        );
    }
}

/// Format a byte count for the operator report.
pub(crate) fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Format the age of a timestamp for the operator report.
pub(crate) fn format_age(millis: Option<i64>) -> String {
    let Some(millis) = millis else {
        return "unknown".to_string();
    };
    let now = chrono::Utc::now().timestamp_millis();
    let seconds = ((now - millis).max(0)) / 1000;
    if seconds < 60 {
        format!("{seconds}s")
    } else if seconds < 3_600 {
        format!("{}m", seconds / 60)
    } else if seconds < 86_400 {
        format!("{}h", seconds / 3_600)
    } else {
        format!("{}d", seconds / 86_400)
    }
}

/// Format a measurement timestamp for the operator report.
pub(crate) fn format_epoch_millis(millis: i64) -> String {
    chrono::DateTime::from_timestamp_millis(millis)
        .map(|value| value.to_rfc3339())
        .unwrap_or_else(|| "unknown".to_string())
}

/// Attach the TUI to a running daemon over the local Unix socket.
pub(crate) async fn cmd_daemon_attach(
    endpoint: Option<String>,
    session: Option<String>,
    new: bool,
    cli: &Cli,
) -> Result<(), AppError> {
    let ep = resolve_endpoint(endpoint);
    let mut cli_copy = cli.clone();
    cli_copy.core_transport = Some(CoreTransport::Socket);
    cli_copy.core_endpoint = Some(format!("unix://{}", ep));
    if new {
        cli_copy.continue_session = false;
        cli_copy.session = None;
    } else if let Some(sid) = session {
        cli_copy.session = Some(sid);
    }
    launch_tui(&cli_copy).await
}

pub(crate) async fn run_daemon(endpoint: Option<String>, force_take_lock: bool) {
    use codegg::core::instance::{current_process_metadata, DaemonInstanceGuard, DaemonPaths};
    use tokio_util::sync::CancellationToken;

    let config = Config::load_or_default();
    let project_dir = match config
        .daemon
        .as_ref()
        .and_then(|d| d.project_scope.as_deref())
    {
        Some("user") => dirs::home_dir()
            .unwrap_or_else(|| std::path::PathBuf::from("."))
            .to_string_lossy()
            .to_string(),
        _ => env::current_dir()
            .ok()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default(),
    };

    // Resolve paths. Honor explicit --endpoint or CODEGG_CORE_ENDPOINT only
    // when an alternate endpoint is genuinely requested; the default
    // resolves to the user-scoped singleton location.
    let paths = DaemonPaths::resolve_for_endpoint(endpoint.as_deref());

    // Step 1: acquire the singleton lock first, BEFORE binding the socket.
    paths.ensure_root().unwrap_or_else(|e| {
        eprintln!("Failed to prepare daemon home: {}", e);
        std::process::exit(1);
    });
    let mut guard = match DaemonInstanceGuard::try_acquire(&paths) {
        Ok(Some(g)) => g,
        Ok(None) => {
            // A healthy daemon is already running. Connect to it and exit 0.
            match codegg::core::transport::SocketCoreClient::connect(&paths.endpoint_uri()).await {
                Ok(_client) => {
                    eprintln!(
                        "Daemon already running (lock held at {}); not starting a second instance.",
                        paths.lock_path.display()
                    );
                    std::process::exit(0);
                }
                Err(e) => {
                    if force_take_lock {
                        tracing::warn!(
                            "Daemon lock is held but socket is unreachable: {}; --force-take-lock cannot override the authoritative lock",
                            e
                        );
                        let pid_note = DaemonInstanceGuard::read_metadata(&paths.metadata_path)
                            .map(|metadata| match pid_is_alive(metadata.pid) {
                                Ok(true) => format!("metadata PID {} is alive", metadata.pid),
                                Ok(false) => {
                                    format!("metadata PID {} is not alive", metadata.pid)
                                }
                                Err(error) => format!(
                                    "metadata PID {} could not be checked: {}",
                                    metadata.pid, error
                                ),
                            })
                            .unwrap_or_else(|| "metadata is missing".to_owned());
                        eprintln!(
                            "Cannot recover daemon endpoint while its advisory lock is held ({pid_note}); refusing to unlink the authoritative lock."
                        );
                        std::process::exit(1);
                    }
                    eprintln!(
                        "Daemon lock is held but socket is unreachable: {}. \
                         Refusing to remove the lock. Use 'codegg daemon status' for diagnostics.",
                        e
                    );
                    std::process::exit(1);
                }
            }
        }
        Err(e) => {
            eprintln!("Failed to acquire daemon lock: {}", e);
            std::process::exit(1);
        }
    };

    // Step 2: inspect any existing socket path before binding.
    // The flock is authoritative for singleton ownership; this probe only
    // avoids unlinking a live listener. No existence pre-check is relied
    // upon for correctness — bind failures below are handled explicitly.
    match codegg::core::transport::SocketCoreClient::connect(&paths.endpoint_uri()).await {
        Ok(_client) => {
            eprintln!(
                "Existing socket {} responds to connection; refusing to unlink.",
                paths.socket_path.display()
            );
            std::process::exit(1);
        }
        Err(_) => {
            // Unix filesystem sockets can leave stale path entries. Named
            // pipe objects are released by the OS when their handles close.
            #[cfg(unix)]
            match std::fs::remove_file(&paths.socket_path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    tracing::warn!(
                        "failed to remove stale socket {}: {}",
                        paths.socket_path.display(),
                        e
                    );
                }
            }
        }
    }

    // Step 3: build the runtime stack.
    let catalog_paths = storage::DaemonPaths::default();
    let pool = match storage::init_migrated_daemon_catalog(&catalog_paths).await {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Failed to initialize storage: {}", e);
            std::process::exit(1);
        }
    };
    let session_store = Arc::new(SessionStore::new(pool.clone()));
    let memory_store = initialize_memory_store();
    let agents = match agent::resolve_agents_with_context(&config, Some(Path::new(&project_dir))) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("Failed to resolve agents: {}", e);
            std::process::exit(1);
        }
    };

    let mut subagent_registry = ProviderRegistry::new();
    // A sub-agent pool resolves providers with the same authority every other
    // daemon path uses. Built without it, any provider a rotation left an
    // orphan record for resolves to nothing here, and the daemon reports a
    // "several credentials are stored" ambiguity at startup for a connection
    // it is about to serve perfectly well.
    let subagent_locators =
        codegg::core::session_selection::pool_connection_credential_locators(&pool).await;
    provider::register_builtin_with_config_connections(
        &mut subagent_registry,
        &config,
        &subagent_locators,
        None,
    );
    let subagent_pool = crate::agent::worker::SubAgentPool::new(
        &config,
        agents,
        subagent_registry,
        session_store,
        Some(pool.clone()),
    )
    .await;
    let subagent_pool = Arc::new(subagent_pool);
    let (daemon_search_runtime, _search_report) =
        codegg::search_backend::bootstrap::bootstrap_search_runtime(&config).await;
    let daemon_id = format!("codegg-{}", &uuid::Uuid::new_v4().to_string()[..8]);
    let daemon = Arc::new(codegg::core::daemon::CoreDaemon::with_deps_and_identity(
        codegg::core::runtime_deps::CoreRuntimeDeps::with_jobs(
            pool,
            Some(subagent_pool),
            memory_store,
        )
        .with_search_runtime(daemon_search_runtime)
        .with_lsp_service(
            codegg::lsp::configured_service_at_root(&config, Path::new(&project_dir))
                .unwrap_or_else(|error| {
                    eprintln!("Invalid LSP process admission configuration: {error}");
                    std::process::exit(1);
                }),
        )
        .with_memory_auto_consolidate(
            config
                .experimental
                .as_ref()
                .and_then(|experimental| experimental.memory_auto_consolidate)
                .unwrap_or(false),
        ),
        daemon_id.clone(),
        guard.generation.clone(),
    ));
    // The serving daemon owns its delegated idle wake.
    daemon.attach_idle_wake();
    // The serving daemon owns the LSP diagnostics cadence. Without it
    // nothing ever calls the publisher, so the push stream stays permanently
    // cold and every client reads that as "no diagnostics yet".
    daemon.start_lsp_diagnostics_driver();

    daemon.start_event_bridge();
    daemon.start_remote_host_supervisor();
    daemon.recover_state().await;
    if daemon.recover_jobs().await.is_none() {
        tracing::error!(
            "durable job recovery produced no report; previously scheduled work may not be recovered"
        );
    }
    // Resolve any private Git index publication a prior daemon
    // generation left in flight.
    daemon.reconcile_git_index_publications().await;

    // Step 4: bind the socket (now that we own the lock).
    let listener = match codegg::core::transport::daemon_socket::bind_listener(&paths.socket_path) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("Failed to bind daemon socket: {}", e);
            std::process::exit(1);
        }
    };

    // Step 5: write metadata atomically.
    let metadata = current_process_metadata(
        daemon.daemon_id.clone(),
        guard.generation.clone(),
        paths.socket_path.clone(),
    );
    if let Err(e) = guard.write_metadata(&metadata) {
        tracing::warn!("Failed to write daemon metadata: {}", e);
    }

    // Backward-compat: also write the legacy PID file at <socket>.pid.
    // New tooling should read daemon.json, but external scripts may rely
    // on the pid file for `kill`. Deprecated: authoritative identity is the
    // lock + metadata record.
    let pid_file = paths.pid_file_path();
    if let Err(error) = tokio::fs::write(&pid_file, std::process::id().to_string()).await {
        tracing::warn!(pid_file = %pid_file.display(), %error, "failed to write legacy PID file");
    }

    tracing::info!(
        "Starting core daemon (id={}, generation={}) on {}",
        daemon.daemon_id,
        guard.generation,
        paths.socket_path.display()
    );
    println!(
        "Core daemon listening on {} (id={})",
        paths.socket_path.display(),
        daemon.daemon_id
    );

    // Step 6: signal handling — graceful shutdown via CancellationToken.
    let shutdown = CancellationToken::new();
    let shutdown_signal = shutdown.clone();
    tokio::spawn(async move {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{signal, SignalKind};
            let Ok(mut sigint) = signal(SignalKind::interrupt()) else {
                return;
            };
            let Ok(mut sigterm) = signal(SignalKind::terminate()) else {
                return;
            };
            tokio::select! {
                _ = sigint.recv() => {}
                _ = sigterm.recv() => {}
            }
        }
        #[cfg(not(unix))]
        if let Err(error) = tokio::signal::ctrl_c().await {
            tracing::warn!(%error, "shutdown signal registration failed; graceful shutdown unavailable on this path");
        }
        tracing::info!("Received SIGINT/SIGTERM; shutting down daemon");
        shutdown_signal.cancel();
    });

    let shutdown_timeout = std::time::Duration::from_millis(
        config
            .daemon
            .as_ref()
            .and_then(|daemon| daemon.shutdown_timeout_ms)
            .unwrap_or(10_000),
    );
    let serve_result =
        codegg::core::transport::daemon_socket::run_core_socket_with_listener_with_timeout(
            Arc::clone(&daemon),
            listener,
            &paths.socket_path,
            shutdown.clone(),
            shutdown_timeout,
        )
        .await;

    daemon.shutdown_jobs().await;
    drop(daemon);

    // Cleanup: drop pid, Unix socket, and metadata (in that order so observers
    // never see socket-gone + PID-present). Windows pipe names are not files;
    // dropping the listener closes the kernel object. Guard removes metadata.
    let _ = std::fs::remove_file(&pid_file);
    #[cfg(unix)]
    let _ = std::fs::remove_file(&paths.socket_path);
    drop(guard);
    if let Err(e) = serve_result {
        eprintln!("Daemon error: {}", e);
        std::process::exit(1);
    }
}

pub(crate) async fn run_core_stdio() -> Result<(), AppError> {
    let project_dir = env::current_dir()
        .ok()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let catalog_paths = std::env::var_os("CODEGG_CORE_STDIO_CATALOG")
        .map(std::path::PathBuf::from)
        .map(|data_root| storage::DaemonPaths::with_overrides(Some(data_root), None))
        .unwrap_or_default();
    let pool = storage::init_migrated_daemon_catalog(&catalog_paths).await?;
    let session_store = Arc::new(SessionStore::new(pool.clone()));
    let memory_store = initialize_memory_store();
    let mut config = Config::load_or_default();
    if std::env::var_os("CODEGG_CORE_STDIO_CATALOG").is_some() {
        // The isolated harness must not inherit an operator's rollout toggle;
        // it is explicitly testing the production scheduler/executor path.
        config.scheduler = Some(codegg::config::schema::SchedulerConfig {
            enabled: Some(true),
            rollout: Some(codegg::config::schema::SchedulerRolloutConfig::Mandatory),
            ..Default::default()
        });
    }
    let agents = agent::resolve_agents_with_context(&config, Some(Path::new(&project_dir)))?;

    let mut subagent_registry = ProviderRegistry::new();
    // A sub-agent pool resolves providers with the same authority every other
    // daemon path uses. Built without it, any provider a rotation left an
    // orphan record for resolves to nothing here, and the daemon reports a
    // "several credentials are stored" ambiguity at startup for a connection
    // it is about to serve perfectly well.
    let subagent_locators =
        codegg::core::session_selection::pool_connection_credential_locators(&pool).await;
    provider::register_builtin_with_config_connections(
        &mut subagent_registry,
        &config,
        &subagent_locators,
        None,
    );
    let subagent_pool = crate::agent::worker::SubAgentPool::new(
        &config,
        agents,
        subagent_registry,
        session_store,
        Some(pool.clone()),
    )
    .await;
    let subagent_pool = Arc::new(subagent_pool);
    let (daemon_search_runtime, _search_report) =
        codegg::search_backend::bootstrap::bootstrap_search_runtime(&config).await;
    let deps = codegg::core::runtime_deps::CoreRuntimeDeps::with_jobs(
        pool.clone(),
        Some(subagent_pool),
        memory_store,
    )
    .with_search_runtime(daemon_search_runtime)
    .with_lsp_service(
        codegg::lsp::configured_service_at_root(&config, Path::new(&project_dir)).map_err(
            |error| {
                AppError::Other(anyhow::anyhow!(
                    "invalid LSP process admission configuration: {error}"
                ))
            },
        )?,
    );
    let core = codegg::core::InprocCoreClient::with_deps(deps, config);
    core.initialize_recovery().await?;

    let stdin = BufReader::new(tokio::io::stdin());
    let mut lines = stdin.lines();
    let mut stdout = tokio::io::stdout();
    while let Some(line) = lines.next_line().await.map_err(AppError::Io)? {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<RequestEnvelope<CoreRequest>>(trimmed) {
            Ok(req) => core.request(req).await.unwrap_or(CoreResponse::Error {
                code: "request_failed".to_string(),
                message: "core request execution failed".to_string(),
            }),
            Err(e) => CoreResponse::Error {
                code: "invalid_request".to_string(),
                message: e.to_string(),
            },
        };
        let out = serde_json::to_string(&response).map_err(AppError::Json)?;
        stdout
            .write_all(out.as_bytes())
            .await
            .map_err(AppError::Io)?;
        stdout.write_all(b"\n").await.map_err(AppError::Io)?;
        stdout.flush().await.map_err(AppError::Io)?;
    }
    core.shutdown_jobs().await;
    Ok(())
}

#[cfg(feature = "server")]
pub(crate) async fn cmd_server(
    host: &str,
    port: u16,
    standalone_core: bool,
) -> Result<(), AppError> {
    if !standalone_core {
        // Phase 1 invariant: the HTTP server must not silently construct a
        // second production core. Proxying to the singleton daemon is the
        // preferred default, but the full ServerState/CoreClient adapter
        // lands in a later phase; until then we refuse to start the server
        // without an explicit standalone opt-in.
        eprintln!("Server mode requires an explicit --standalone-core flag in Phase 1.");
        eprintln!(
            "  --standalone-core : construct an independent server-side core (development only)."
        );
        eprintln!(
            "  Daemon-proxying server mode will land in a later phase; tracked by the \
             single-daemon roadmap."
        );
        std::process::exit(2);
    }

    eprintln!(
        "warning: --standalone-core constructs an independent server-side core; \
         this defeats the single-daemon invariant and is for development use only."
    );

    let project_dir = std::env::current_dir()
        .ok()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();

    let pool = match storage::init_migrated_legacy_project_store(Path::new(&project_dir)).await {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!("Failed to initialize storage for daemon: {}", e);
            return codegg::server::run_server(host, port, None)
                .await
                .map_err(|e| AppError::Other(anyhow::anyhow!("Server error: {}", e)));
        }
    };
    let session_store = Arc::new(SessionStore::new(pool.clone()));
    let memory_store = initialize_memory_store();
    let config = Config::load_or_default();
    let agents = match agent::resolve_agents_with_context(&config, Some(Path::new(&project_dir))) {
        Ok(a) => a,
        Err(e) => {
            tracing::warn!("Failed to resolve agents: {}, continuing without daemon", e);
            return codegg::server::run_server(host, port, None)
                .await
                .map_err(|e| AppError::Other(anyhow::anyhow!("Server error: {}", e)));
        }
    };

    let mut subagent_registry = ProviderRegistry::new();
    // A sub-agent pool resolves providers with the same authority every other
    // daemon path uses. Built without it, any provider a rotation left an
    // orphan record for resolves to nothing here, and the daemon reports a
    // "several credentials are stored" ambiguity at startup for a connection
    // it is about to serve perfectly well.
    let subagent_locators =
        codegg::core::session_selection::pool_connection_credential_locators(&pool).await;
    provider::register_builtin_with_config_connections(
        &mut subagent_registry,
        &config,
        &subagent_locators,
        None,
    );
    let subagent_pool = crate::agent::worker::SubAgentPool::new(
        &config,
        agents,
        subagent_registry,
        session_store,
        Some(pool.clone()),
    )
    .await;
    let subagent_pool = Arc::new(subagent_pool);
    let (daemon_search_runtime, _search_report) =
        codegg::search_backend::bootstrap::bootstrap_search_runtime(&config).await;
    let daemon = Arc::new(codegg::core::daemon::CoreDaemon::with_deps(
        codegg::core::runtime_deps::CoreRuntimeDeps::with_jobs(
            pool,
            Some(subagent_pool),
            memory_store,
        )
        .with_search_runtime(daemon_search_runtime)
        .with_lsp_service(
            codegg::lsp::configured_service_at_root(&config, Path::new(&project_dir)).map_err(
                |error| {
                    AppError::Other(anyhow::anyhow!(
                        "invalid LSP process admission configuration: {error}"
                    ))
                },
            )?,
        )
        .with_memory_auto_consolidate(
            config
                .experimental
                .as_ref()
                .and_then(|experimental| experimental.memory_auto_consolidate)
                .unwrap_or(false),
        ),
    ));
    // The serving daemon owns its delegated idle wake.
    daemon.attach_idle_wake();
    // The serving daemon owns the LSP diagnostics cadence. Without it
    // nothing ever calls the publisher, so the push stream stays permanently
    // cold and every client reads that as "no diagnostics yet".
    daemon.start_lsp_diagnostics_driver();

    daemon.start_event_bridge();
    daemon.start_remote_host_supervisor();
    daemon.recover_state().await;
    if daemon.recover_jobs().await.is_none() {
        tracing::error!(
            "durable job recovery produced no report; previously scheduled work may not be recovered"
        );
    }
    // Resolve any private Git index publication a prior daemon
    // generation left in flight.
    daemon.reconcile_git_index_publications().await;

    let serve_result = codegg::server::run_server(host, port, Some(Arc::clone(&daemon))).await;
    daemon.shutdown_jobs().await;
    drop(daemon);
    serve_result.map_err(|e| AppError::Other(anyhow::anyhow!("Server error: {}", e)))
}

#[cfg(feature = "server")]
pub(crate) async fn cmd_attach(url: &str, token: Option<&str>) -> Result<(), AppError> {
    crate::client::attach::run_attach(url, token)
        .await
        .map_err(|e| AppError::Other(anyhow::anyhow!("Client error: {}", e)))
}

#[cfg(unix)]
#[allow(unsafe_code)]
pub(crate) fn signal_pid(pid: libc::pid_t, signal: libc::c_int) -> libc::c_int {
    unsafe { libc::kill(pid, signal) }
}

#[cfg(unix)]
pub(crate) fn pid_is_alive(pid: u32) -> Result<bool, std::io::Error> {
    let pid_i32 = match i32::try_from(pid) {
        Ok(p) => p,
        Err(_) => return Ok(false),
    };
    // Signal 0 checks liveness without sending a signal.
    if signal_pid(pid_i32, 0) == 0 {
        return Ok(true);
    }
    match std::io::Error::last_os_error().raw_os_error() {
        Some(libc::ESRCH) => Ok(false),
        Some(libc::EPERM) => Ok(true),
        _ => Err(std::io::Error::last_os_error()),
    }
}

#[cfg(windows)]
pub(crate) fn pid_is_alive(pid: u32) -> Result<bool, std::io::Error> {
    codegg_client::windows_is_process_alive(pid)
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn pid_is_alive(_pid: u32) -> Result<bool, std::io::Error> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "process liveness is unavailable on this platform",
    ))
}
