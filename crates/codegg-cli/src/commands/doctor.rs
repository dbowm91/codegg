use crate::*;

pub(crate) async fn cmd_doctor(subsystem: DoctorSubsystem) -> Result<(), AppError> {
    use codegg::search_backend::bootstrap;

    let config = Config::load()?;
    println!("== Codegg doctor ==");
    println!("config: loaded");

    // Single-dispatch per subsystem; `All` runs every section below.
    if matches!(subsystem, DoctorSubsystem::Installation) {
        println!("\n== Installation ==");
        print_installation_report();
        return Ok(());
    }

    if matches!(subsystem, DoctorSubsystem::Providers) {
        println!("\n== Providers ==");
        print_providers_report(&config);
        return Ok(());
    }

    if matches!(subsystem, DoctorSubsystem::Credentials) {
        println!("\n== Credentials ==");
        print_credentials_report();
        return Ok(());
    }

    if matches!(subsystem, DoctorSubsystem::Mcp) {
        println!("\n== MCP ==");
        list_mcp_servers(&config);
        return Ok(());
    }

    if matches!(subsystem, DoctorSubsystem::Lsp) {
        println!("\n== LSP ==");
        list_lsp_diagnostics(&config);
        return Ok(());
    }

    if matches!(subsystem, DoctorSubsystem::DeterministicTools) {
        println!("\n== Deterministic tools (eggsact) ==");
        print_deterministic_tools_report(&config);
        return Ok(());
    }

    if matches!(subsystem, DoctorSubsystem::All | DoctorSubsystem::Search) {
        println!("\n== Search backend ==");
        let (_svc, report) = bootstrap::bootstrap_search_backend(&config).await;
        for line in report.summary_lines() {
            println!("{line}");
        }
    }

    if matches!(
        subsystem,
        DoctorSubsystem::All | DoctorSubsystem::Installation
    ) {
        println!("\n== Installation ==");
        print_installation_report();
    }

    if matches!(subsystem, DoctorSubsystem::All | DoctorSubsystem::Mcp) {
        println!("\n== MCP ==");
        list_mcp_servers(&config);
    }

    if matches!(subsystem, DoctorSubsystem::All | DoctorSubsystem::Lsp) {
        println!("\n== LSP ==");
        list_lsp_diagnostics(&config);
    }

    if matches!(
        subsystem,
        DoctorSubsystem::All | DoctorSubsystem::DeterministicTools
    ) {
        println!("\n== Deterministic tools (eggsact) ==");
        print_deterministic_tools_report(&config);
    }

    if matches!(subsystem, DoctorSubsystem::All | DoctorSubsystem::Providers) {
        println!("\n== Providers ==");
        print_providers_report(&config);
    }

    if matches!(
        subsystem,
        DoctorSubsystem::All | DoctorSubsystem::Credentials
    ) {
        println!("\n== Credentials ==");
        print_credentials_report();
    }

    if matches!(subsystem, DoctorSubsystem::All | DoctorSubsystem::Session) {
        println!("\n== Session ledger ==");
        print_session_ledger_report().await?;
    }

    Ok(())
}

/// Read-only provider listing for `doctor providers`.
pub(crate) fn print_providers_report(config: &Config) {
    let mut registry = ProviderRegistry::new();
    provider::register_builtin_with_config(&mut registry, config);

    let listed = registry.list();
    if listed.is_empty() {
        println!(
            "No providers configured. Set API keys, configure provider auth, or store a key with `codegg auth set-key <provider>`."
        );
        return;
    }

    println!("Configured providers ({}):", listed.len());
    for p in listed {
        println!("  - {} ({})", p.id(), p.name());
    }
}

/// Metadata-only credential listing for `doctor credentials`.
///
/// Reuses the user-level [`codegg::auth::CredentialStore`] read path also
/// used by `codegg auth status`. Never prints secrets: only provider id,
/// credential kind, account label, expiry, and scopes.
pub(crate) fn print_credentials_report() {
    let store = match codegg::auth::CredentialStore::at_default_location() {
        Ok(store) => store,
        Err(e) => {
            println!("credential store unavailable: {e}");
            return;
        }
    };
    let records = store.list();
    if records.is_empty() {
        println!("No credentials stored.");
        return;
    }
    println!("Stored credentials ({}):", records.len());
    for rec in &records {
        let account = rec.account_id.as_deref().unwrap_or("(default)");
        let kind = match rec.kind {
            codegg::auth::CredentialKind::ApiKey => "api_key",
            codegg::auth::CredentialKind::BearerToken => "bearer",
        };
        let expires = rec
            .expires_at
            .map(|t| t.to_rfc3339())
            .unwrap_or_else(|| "never".to_string());
        println!(
            "  - {} [{}] account={} expires={} scopes={:?}",
            rec.provider_id, kind, account, expires, rec.scopes
        );
    }
}

pub(crate) async fn print_session_ledger_report() -> Result<(), AppError> {
    let paths = storage::DaemonPaths::default();
    if !paths.catalog_db_path().exists() {
        println!("ledger: no ledger rows");
        return Ok(());
    }
    let pool = storage::init_daemon_catalog(&paths).await?;
    let store = codegg::session::request_ledger::TurnRequestLedgerStore::new(pool.clone());
    let health = match store.ledger_health().await {
        Ok(health) => health,
        Err(error) if codegg::session::request_ledger::is_missing_table(&error) => {
            pool.close().await;
            println!("ledger: no ledger rows");
            return Ok(());
        }
        Err(error) => {
            pool.close().await;
            return Err(AppError::Other(anyhow::anyhow!(error.to_string())));
        }
    };
    pool.close().await;
    for line in session_ledger_report_lines(&health) {
        println!("{line}");
    }
    Ok(())
}

pub(crate) fn session_ledger_report_lines(
    health: &codegg::session::request_ledger::RequestLedgerHealth,
) -> Vec<String> {
    let Some(last) = health.last.as_ref() else {
        return vec!["ledger: no ledger rows".to_string()];
    };
    vec![
        format!("ledger: {} row(s) retained", health.total_rows),
        format!(
            "last attempt: session={} turn={} attempt={} id={} outcome={}",
            last.session_id,
            last.turn_index,
            last.attempt_index,
            last.attempt_id,
            last.outcome.as_str()
        ),
        format!(
            "last attempt selection: model={} effort={}",
            last.model,
            last.effort.as_deref().unwrap_or("none")
        ),
        format!(
            "last attempt digests: system={} tools={} message={} messages={}",
            last.system_digest, last.tools_digest, last.message_digest, last.message_count
        ),
        format!(
            "last attempt body: {}",
            if last.body.is_some() {
                "present"
            } else {
                "absent"
            }
        ),
    ]
}

pub(crate) fn list_mcp_servers(config: &Config) {
    let Some(mcp) = config.mcp.as_ref() else {
        println!("No MCP servers configured");
        return;
    };
    if mcp.is_empty() {
        println!("No MCP servers configured");
        return;
    }
    for (name, entry) in mcp {
        let enabled = entry.enabled.unwrap_or(true);
        let server_type = entry
            .inner
            .as_ref()
            .and_then(|c| c.server_type.clone())
            .unwrap_or_else(|| "local".to_string());
        let cmd = entry
            .inner
            .as_ref()
            .and_then(|c| c.command.clone())
            .unwrap_or_default();
        let url = entry
            .inner
            .as_ref()
            .and_then(|c| c.url.clone())
            .unwrap_or_default();
        let detail = if !url.is_empty() { url } else { cmd };
        println!(
            "  - {} [{}] enabled={} {}",
            name, server_type, enabled, detail
        );
    }
}

pub(crate) fn list_lsp_diagnostics(config: &Config) {
    use codegg::tool::RegistryBackendStatusKind;
    use codegg::tool::ToolRegistry;

    let registry = ToolRegistry::with_config(config);

    // --- registry/backend state ---
    let lsp_status = registry
        .backend_report(None)
        .into_iter()
        .find(|r| r.domain == "lsp");

    match &lsp_status {
        Some(status) => {
            let kind_label = match status.status {
                RegistryBackendStatusKind::Active => "active",
                RegistryBackendStatusKind::Disabled => "disabled",
                RegistryBackendStatusKind::ConfiguredButUnavailable => "unavailable",
                RegistryBackendStatusKind::FallbackToNative => "fallback-native",
            };
            println!(
                "registry: {} (backend={}, kind={})",
                status.tool, status.backend, kind_label
            );
        }
        None => {
            println!("registry: lsp not registered");
        }
    }

    // --- agent exposure gate ---
    let expose_lsp_tool = config
        .experimental
        .as_ref()
        .and_then(|e| e.lsp_tool)
        .unwrap_or(false);
    println!("agent exposure gate: experimental.lsp_tool = {expose_lsp_tool}");

    // --- model tool: visible only when registry-visible and gate allows ---
    let lsp_in_definitions = registry.definitions().iter().any(|d| d.name == "lsp");
    if lsp_in_definitions && expose_lsp_tool {
        println!("model tool: exposed (native lsp)");
    } else if lsp_in_definitions && !expose_lsp_tool {
        println!("model tool: hidden (registry-visible but agent exposure gate is false)");
    } else {
        println!("model tool: hidden (lsp not in registry definitions)");
    }
    match std::env::current_dir().and_then(|root| {
        codegg::lsp::configured_service_at_root(config, &root)
            .map_err(|error| std::io::Error::other(error.to_string()))
    }) {
        Ok(service) => {
            let catalog = service.language_catalog();
            println!(
                "language catalog: {} languages, {} servers",
                catalog.languages().len(),
                catalog.servers().len()
            );
            for language in catalog.languages() {
                let file_types = language
                    .file_types
                    .iter()
                    .map(|file_type| {
                        let kind = match file_type.kind {
                            codegg::lsp::catalog::CatalogFileTypeKind::Extension => "extension",
                            codegg::lsp::catalog::CatalogFileTypeKind::Glob => "glob",
                        };
                        format!("{kind}:{}", file_type.value)
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                let server = catalog
                    .server_for_language(&language.name)
                    .map(|server| server.name.as_str())
                    .unwrap_or("(none)");
                println!(
                    "  language {} (language-id={}): file-types=[{}], server={}",
                    language.name, language.language_id, file_types, server
                );
                for (key, source) in &language.sources {
                    println!("    {key}: {} ({})", source.layer, source.path.display());
                }
                if let Some(server) = catalog.server_for_language(&language.name) {
                    for (key, source) in &server.sources {
                        println!(
                            "    server {} {key}: {} ({})",
                            server.name,
                            source.layer,
                            source.path.display()
                        );
                    }
                }
            }
            for problem in catalog.problems() {
                println!("  language catalog: {problem}");
            }
        }
        Err(error) => println!("language catalog unavailable: {error}"),
    }
}

pub(crate) fn print_deterministic_tools_report(config: &Config) {
    use codegg::tool::integrated_config::resolve_integrated_config;

    let integrated = resolve_integrated_config(config);
    let det = match &integrated.deterministic {
        Some(d) => d,
        None => {
            println!("deterministic tools: not configured");
            return;
        }
    };

    println!("enabled: {}", det.enabled);
    println!("backend: {}", det.backend);
    println!("profile: {}", det.profile);
    println!("expose_expert_tools: {}", det.expose_expert_tools);
    println!("max_output_chars: {}", det.max_output_chars);

    if !det.enabled {
        println!("\nNote: deterministic tools are disabled. Enable with [deterministic_tools].enabled = true");
        return;
    }

    // Try to create a runtime and probe tool count
    let eggsact_config = codegg::eggsact::adapter::EggsactConfig {
        profile: det.profile.clone(),
        audience: det.model_audience.clone(),
        max_output_chars: det.max_output_chars,
    };
    match codegg::eggsact::adapter::EggsactRuntime::new(eggsact_config) {
        Ok(runtime) => {
            let runtime = std::sync::Arc::new(runtime);
            let (always_visible, deferred) =
                codegg::tool::deterministic::build_eggsact_tools(runtime);
            println!(
                "model tools: {} always-visible, {} deferred",
                always_visible.len(),
                deferred.len()
            );
        }
        Err(e) => {
            println!("runtime: FAILED to initialize ({e})");
        }
    }

    // Preflight status
    if let Some(pf) = &integrated.preflight {
        println!("\npreflight mode: {}", pf.mode);
        println!("preflight enabled: {}", pf.enabled);
    } else {
        println!("\npreflight: not configured");
    }
}

/// Secret-free installation/runfile report.
///
/// Covers the CodeGG executable location/version, expected sibling names
/// and present/missing/invalid state, managed eggsearch version probe,
/// sandbox helper resolvability plus the Landlock kernel probe, and the
/// in-process eggsact contract line. Tool coverage itself stays in
/// `doctor search`; this section owns the runfile data. Never prints
/// credentials, keys, auth headers, or secret-bearing config.
pub(crate) fn print_installation_report() {
    let report = codegg::install::InstallationReport::describe();
    for line in report.summary_lines() {
        println!("{line}");
    }
    println!("Tool coverage: see `codegg doctor search` (MCP discovery is authoritative)");
}
