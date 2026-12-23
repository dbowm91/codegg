use crate::*;

pub(crate) async fn cmd_remote(command: &RemoteCommand) -> Result<(), AppError> {
    let (host_args, path) = match command {
        RemoteCommand::Probe { host, path } => (host, Some(path.as_str())),
        RemoteCommand::Trust { host } => (host, None),
        RemoteCommand::Askpass { file } => {
            let handoff = file
                .clone()
                .or_else(|| {
                    std::env::var_os(codegg::remote::ASKPASS_FILE_ENV).map(std::path::PathBuf::from)
                })
                .ok_or_else(|| {
                    AppError::Other(anyhow::anyhow!(
                        "askpass requires --file or CODEGG_REMOTE_ASKPASS_FILE"
                    ))
                })?;
            return codegg::remote::run_askpass_from_path(&handoff)
                .map_err(|error| AppError::Other(anyhow::anyhow!(error)));
        }
    };
    let descriptor = host_args.descriptor();
    let data_dir = codegg::storage::paths::DaemonPaths::default_data_root();
    let manager = codegg::remote::RemoteConnectionManager::new(data_dir);
    if descriptor.config_source == codegg::remote::ConfigSource::System
        && host_args.confirm_system_config_risk
    {
        eprintln!("Risk acknowledged: resolving system SSH config may execute local commands on this machine.");
    }
    let result = match path {
        Some(path) => {
            let facts = manager
                .probe(&descriptor, path, host_args.confirm_system_config_risk)
                .await
                .map_err(|error| AppError::Other(anyhow::anyhow!(error)))?;
            println!("host: {}:{}", descriptor.host, descriptor.port);
            println!("os: {}", facts.os);
            println!("architecture: {}", facts.arch);
            println!("libc: {}", facts.libc);
            println!("home: {} (writable: {})", facts.home, facts.home_writable);
            println!(
                "exec-capable (real ELF copy): {}",
                facts
                    .exec_capable
                    .map_or("unknown", |value| if value { "yes" } else { "no" })
            );
            println!("disk (KiB total, used, available): {}", facts.disk);
            println!("shell: {}", facts.shell);
            println!(
                "CodeGG: {}",
                facts.codegg_version.as_deref().unwrap_or("not present")
            );
            println!(
                "Landlock: {}",
                if facts.landlock {
                    "present"
                } else {
                    "not detected"
                }
            );
            println!(
                "bubblewrap: {}",
                if facts.bubblewrap {
                    "present"
                } else {
                    "not detected"
                }
            );
            println!("target directory: {}", facts.target_canonical);
            Ok(())
        }
        None => manager
            .trust_interactively(&descriptor, host_args.confirm_system_config_risk)
            .await
            .map_err(|error| AppError::Other(anyhow::anyhow!(error))),
    };
    result
}

pub(crate) fn cmd_auth(command: AuthSubcommand) -> Result<(), AppError> {
    let cli = AuthCli::new();
    match command {
        AuthSubcommand::Status => cli.status(),
        AuthSubcommand::SetKey { provider, account } => {
            let key = codegg::auth::cli::read_key_from_stdin()?;
            if key.is_empty() {
                return Err(AppError::Config(ConfigError::Invalid(
                    "no key provided on stdin".to_string(),
                )));
            }
            cli.set_key(&provider, account.as_deref(), &key)
        }
        AuthSubcommand::Logout { provider, account } => cli.logout(&provider, account.as_deref()),
    }
}
