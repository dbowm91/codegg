use crate::*;

/// The bounded wait for one connection import.
///
/// The import reads every connection row and writes the configuration file
/// once, so it is slower than a status read and still bounded: a daemon that
/// cannot answer is reported as unavailable rather than hanging the command.
pub(crate) const CONNECTION_IMPORT_TIMEOUT: std::time::Duration =
    std::time::Duration::from_secs(60);

/// Import the provider connections that predate the configuration file.
///
/// The daemon owns both the rows and the file, so the command asks the daemon
/// to do the import and reports what it took. A dry run asks the same
/// question and writes nothing.
pub(crate) async fn cmd_connections_import(dry_run: bool) -> Result<(), AppError> {
    use codegg::core::instance::DaemonPaths;
    let paths = DaemonPaths::resolve();
    let client = codegg::core::transport::SocketCoreClient::connect(&paths.endpoint_uri())
        .await
        .map_err(|error| {
            AppError::Other(anyhow::anyhow!(
                "daemon is not running or unreachable: {error}"
            ))
        })?;
    let request = codegg::core::new_request(
        "connection-import-1".into(),
        CoreRequest::ProviderConnectionImport { dry_run },
    );
    let response = client
        .request_bounded(request, CONNECTION_IMPORT_TIMEOUT)
        .await
        .map_err(|error| {
            AppError::Other(anyhow::anyhow!(
                "the daemon did not answer the connection import: {error}"
            ))
        })?;
    match response {
        CoreResponse::ProviderConnectionImported { report } => {
            print_connection_import_report(&report);
            Ok(())
        }
        CoreResponse::Error { code, message } => {
            Err(AppError::Other(anyhow::anyhow!("{code}: {message}")))
        }
        other => Err(AppError::Other(anyhow::anyhow!(
            "unexpected response: {other:?}"
        ))),
    }
}

/// Print what one import run took, or would have taken.
pub(crate) fn print_connection_import_report(
    report: &codegg::protocol::provider::ProviderConnectionImportReportDto,
) {
    if report.dry_run {
        println!("Connection import (dry run): nothing was written");
    } else {
        println!("Connection import {}", report.run_id);
    }
    println!("  File: {}", report.file);
    println!(
        "  Declarations written: {}",
        report.declarations_written.len()
    );
    for id in &report.declarations_written {
        println!("    {id}");
    }
    println!("  Adopted: {}", report.adopted.len());
    for id in &report.adopted {
        println!("    {id}");
    }
    if !report.skipped.is_empty() {
        println!("  Skipped: {}", report.skipped.len());
        for skip in &report.skipped {
            println!("    {}: {}", skip.id, skip.reason);
        }
    }
}

pub(crate) async fn cmd_providers() -> Result<(), AppError> {
    // Load config so the same config-aware path used by `cmd_models` and
    // the TUI (`register_builtin_with_config`) takes effect here. This
    // ensures `codegg providers` and `codegg models` agree on which
    // providers are visible, including those sourced from the user
    // credential store.
    let config = Config::load_or_default();
    let mut registry = ProviderRegistry::new();
    let locators = codegg::core::session_selection::user_connection_credential_locators().await;
    provider::register_builtin_with_config_connections(&mut registry, &config, &locators, None);

    if registry.list().is_empty() {
        println!(
            "No providers configured. Set API keys, configure provider auth, or store a key with `codegg auth set-key <provider>`."
        );
        return Ok(());
    }

    println!("Available providers:\n");
    for p in registry.list() {
        println!("  {} - {}", p.id(), p.name());
    }

    Ok(())
}

pub(crate) fn model_provider_entries(
    registry: &ProviderRegistry,
    connection_keys: impl IntoIterator<Item = String>,
) -> Vec<(String, &dyn provider::Provider)> {
    let mut keys = connection_keys.into_iter().collect::<Vec<_>>();
    keys.extend(registry.list().into_iter().map(|p| p.id().to_string()));
    keys.sort();
    keys.dedup();
    keys.into_iter()
        .filter_map(|key| registry.get(&key).map(|provider| (key, provider)))
        .collect()
}

pub(crate) fn model_provider_heading(
    registration_key: &str,
    provider: &dyn provider::Provider,
) -> String {
    if registration_key == provider.id() {
        format!("{}:", provider.name())
    } else {
        format!("{} [{}]:", provider.name(), registration_key)
    }
}

pub(crate) async fn cmd_models(provider_filter: Option<String>) -> Result<(), AppError> {
    let config = Config::load_or_default();
    let mut registry = ProviderRegistry::new();
    let locators = codegg::core::session_selection::user_connection_credential_locators().await;
    provider::register_builtin_with_config_connections(&mut registry, &config, &locators, None);

    let providers = model_provider_entries(&registry, locators.iter().map(|(key, _)| key.clone()));
    let providers = match &provider_filter {
        Some(filter) => providers
            .into_iter()
            .filter(|(key, provider)| key == filter || provider.id() == filter)
            .collect(),
        None => providers,
    };

    if providers.is_empty() {
        if let Some(f) = &provider_filter {
            println!("Provider not found: {}", f);
            return Ok(());
        }
        println!(
            "No providers configured. Set API keys, configure provider auth, or store a key with `codegg auth set-key <provider>`."
        );
        return Ok(());
    }

    for (registration_key, provider) in providers {
        println!("{}", model_provider_heading(&registration_key, provider));
        match provider.models().await {
            Ok(models) => {
                for m in models {
                    println!("  {} ({})", m.id, m.name);
                }
            }
            Err(e) => {
                println!("  Error: {}", e);
            }
        }
    }

    Ok(())
}
