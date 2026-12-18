#![cfg(test)]
use super::*;
use clap::{CommandFactory, Parser};

fn root_long_help() -> String {
    Cli::command()
        .after_help(root_after_help())
        .render_long_help()
        .to_string()
}

fn doctor_long_help() -> String {
    Cli::command()
        .find_subcommand("doctor")
        .expect("doctor subcommand exists")
        .clone()
        .render_long_help()
        .to_string()
}

fn doctor_possible_values() -> Vec<String> {
    let cmd = Cli::command();
    let doctor = cmd
        .find_subcommand("doctor")
        .expect("doctor subcommand exists");
    let arg = doctor
        .get_arguments()
        .find(|a| a.get_id() == "subsystem")
        .expect("doctor positional subsystem exists");
    let mut values: Vec<String> = arg
        .get_possible_values()
        .iter()
        .map(|v| v.get_name().to_string())
        .collect();
    values.sort();
    values
}

#[test]
fn verbosity_mapping_matches_help() {
    assert_eq!(verbosity_log_level(0), "warn");
    assert_eq!(verbosity_log_level(1), "info");
    assert_eq!(verbosity_log_level(2), "debug");
    assert_eq!(verbosity_log_level(3), "trace");
    assert_eq!(verbosity_log_level(255), "trace");

    let help = root_long_help();
    assert!(
        help.contains("-vvv"),
        "verbose help must document the trace level"
    );
    assert!(help.contains("trace"), "verbose help must name trace");
}

#[test]
fn doctor_positional_and_compat_flag_parse() {
    let cli = Cli::try_parse_from(["codegg", "doctor", "search"]).expect("positional parses");
    match cli.command {
        Some(Commands::Doctor {
            subsystem,
            subsystem_flag,
        }) => {
            assert_eq!(subsystem, Some(DoctorSubsystem::Search));
            assert_eq!(subsystem_flag, None);
            assert_eq!(
                resolve_doctor_subsystem(subsystem, subsystem_flag).expect("resolves"),
                DoctorSubsystem::Search
            );
        }
        other => panic!("unexpected command: {other:?}"),
    }

    let cli = Cli::try_parse_from(["codegg", "doctor", "--subsystem", "search"])
        .expect("compat flag parses");
    match cli.command {
        Some(Commands::Doctor {
            subsystem,
            subsystem_flag,
        }) => {
            assert_eq!(subsystem, None);
            assert_eq!(subsystem_flag, Some(DoctorSubsystem::Search));
            assert_eq!(
                resolve_doctor_subsystem(subsystem, subsystem_flag).expect("resolves"),
                DoctorSubsystem::Search
            );
        }
        other => panic!("unexpected command: {other:?}"),
    }

    assert!(resolve_doctor_subsystem(None, None).expect("default") == DoctorSubsystem::All);
    assert!(
        resolve_doctor_subsystem(Some(DoctorSubsystem::Search), Some(DoctorSubsystem::Lsp))
            .is_err(),
        "differing positional and flag spellings must be rejected"
    );
}

#[test]
fn doctor_advertised_subsystems_match_enum() {
    assert_eq!(
        doctor_possible_values(),
        vec![
            "all",
            "credentials",
            "deterministic-tools",
            "installation",
            "lsp",
            "mcp",
            "providers",
            "search",
            "session",
        ]
        .into_iter()
        .map(String::from)
        .collect::<Vec<_>>(),
    );

    let help = doctor_long_help();
    assert!(
        !help.contains("--subsystem"),
        "deprecated flag must stay hidden from normal doctor help"
    );
    assert!(
        !help.contains("storage"),
        "doctor help must not claim unimplemented storage diagnostics"
    );
}

#[test]
fn default_help_excludes_feature_gated_commands() {
    let cmd = Cli::command();
    assert!(
        cmd.find_subcommand("plugin").is_none(),
        "orphan plugin CLI must stay unwired (removal disposition)"
    );
    #[cfg(not(feature = "server"))]
    {
        assert!(cmd.find_subcommand("server").is_none());
        assert!(cmd.find_subcommand("attach").is_none());
        assert!(
            !root_after_help().contains("codegg attach"),
            "default examples must not advertise remote attach"
        );
        assert!(
            !root_after_help().contains("codegg server"),
            "default examples must not advertise the gated server"
        );
    }
}

#[test]
fn tool_advisor_help_contains_only_supported_operator_commands() {
    let command = Cli::command();
    let advisor = command
        .find_subcommand("tool-advisor")
        .expect("tool-advisor command exists");
    let mut subcommands: Vec<_> = advisor
        .get_subcommands()
        .map(|subcommand| subcommand.get_name().to_owned())
        .collect();
    subcommands.sort();
    assert_eq!(
        subcommands,
        vec!["bench", "data", "inspect", "lint", "status"]
            .into_iter()
            .map(String::from)
            .collect::<Vec<_>>()
    );
    let help = advisor.clone().render_long_help().to_string();
    assert!(help.contains("inspect"));
    assert!(!help.contains("sequence-encoder"));
    assert!(!help.contains("requalify"));
}

#[test]
#[cfg(feature = "server")]
fn all_feature_help_includes_gated_commands() {
    let cmd = Cli::command();
    assert!(cmd.find_subcommand("server").is_some());
    assert!(cmd.find_subcommand("attach").is_some());
    assert!(root_after_help().contains("codegg attach"));
    assert!(root_after_help().contains("codegg server"));
}

#[test]
fn session_launch_conflicts_fail_at_parse_time() {
    for args in [
        vec!["codegg", "-c", "-s", "abc"],
        vec!["codegg", "-c", "--fork", "abc"],
        vec!["codegg", "-c", "--no-session"],
        vec!["codegg", "-s", "abc", "--fork", "def"],
        vec!["codegg", "-s", "abc", "--no-session"],
        vec!["codegg", "--fork", "abc", "--no-session"],
    ] {
        assert!(
            Cli::try_parse_from(args.clone()).is_err(),
            "conflicting launch flags must fail: {args:?}"
        );
    }

    for args in [
        vec!["codegg", "-c"],
        vec!["codegg", "-s", "abc"],
        vec!["codegg", "--fork", "abc"],
        vec!["codegg", "--no-session"],
        vec!["codegg"],
    ] {
        assert!(
            Cli::try_parse_from(args.clone()).is_ok(),
            "single launch mode must parse: {args:?}"
        );
    }
}

#[test]
fn execution_policy_uses_one_shared_authority() {
    // `--yolo` with a different explicit mode parses (alias surface)
    // but is rejected by the single validation authority at
    // resolution time, identically on both spellings.
    let root = Cli::try_parse_from(["codegg", "--yolo", "--approval-mode", "interactive"])
        .expect("root policy flags parse");
    assert!(root.policy.resolve().is_err());

    let exec = Cli::try_parse_from(["codegg", "exec", "--yolo", "--approval-mode", "interactive"])
        .expect("exec policy flags parse");
    match exec.command {
        Some(Commands::Exec { policy, .. }) => {
            assert_eq!(
                policy.resolve(),
                root.policy.resolve(),
                "root and exec must share one resolution outcome"
            );
            assert!(policy.resolve().is_err());
        }
        other => panic!("unexpected command: {other:?}"),
    }

    let root_ok = Cli::try_parse_from(["codegg", "--yolo", "--sandbox", "workspace-write"])
        .expect("root policy parses");
    let exec_ok = Cli::try_parse_from(["codegg", "exec", "--yolo", "--sandbox", "workspace-write"])
        .expect("exec policy parses");
    match exec_ok.command {
        Some(Commands::Exec { policy, .. }) => {
            assert_eq!(policy.resolve(), root_ok.policy.resolve());
            assert!(policy.resolve().is_ok());
        }
        other => panic!("unexpected command: {other:?}"),
    }
}

#[test]
fn acp_policy_flags_share_resolution_and_reject_conflicts() {
    let command = Cli::try_parse_from([
        "codegg",
        "acp",
        "--approval-mode",
        "yolo",
        "--sandbox",
        "full-host",
    ])
    .expect("ACP policy flags parse");
    let Some(Commands::Acp { policy }) = command.command else {
        panic!("expected ACP command");
    };
    assert_eq!(
        policy.resolve().unwrap(),
        codegg::policy_surface::resolve_cli_policy(Some("yolo"), Some("full-host"), false).unwrap()
    );

    let conflict = Cli::try_parse_from([
        "codegg",
        "--approval-mode",
        "interactive",
        "acp",
        "--approval-mode",
        "yolo",
    ])
    .expect("each policy spelling parses before merged validation");
    let Some(Commands::Acp { policy }) = conflict.command else {
        panic!("expected ACP command");
    };
    assert!(merge_cli_policy_overrides(
        conflict.policy.resolve().unwrap(),
        policy.resolve().unwrap()
    )
    .is_err());
}

#[test]
fn output_format_compat_aliases() {
    let cli = Cli::try_parse_from(["codegg", "--output-format", "json"])
        .expect("legacy root spelling parses");
    assert!(matches!(cli.output_format, OutputFormat::Json));

    let cli =
        Cli::try_parse_from(["codegg", "--format", "json"]).expect("canonical spelling parses");
    assert!(matches!(cli.output_format, OutputFormat::Json));

    let cli = Cli::try_parse_from(["codegg", "exec", "--json-output"])
        .expect("legacy exec spelling parses");
    match cli.command {
        Some(Commands::Exec {
            format,
            json_output,
            ..
        }) => {
            assert_eq!(format, None);
            assert!(json_output);
            assert!(matches!(
                resolve_output_format(format.unwrap_or(OutputFormat::Text), json_output),
                OutputFormat::Json
            ));
        }
        other => panic!("unexpected command: {other:?}"),
    }

    let cli = Cli::try_parse_from(["codegg", "exec", "--format", "json"])
        .expect("canonical exec spelling parses");
    match cli.command {
        Some(Commands::Exec {
            format,
            json_output,
            ..
        }) => {
            assert_eq!(format, Some(OutputFormat::Json));
            assert!(!json_output);
            assert!(matches!(
                resolve_output_format(format.unwrap_or(OutputFormat::Text), json_output),
                OutputFormat::Json
            ));
        }
        other => panic!("unexpected command: {other:?}"),
    }

    assert!(matches!(
        resolve_output_format(OutputFormat::Text, false),
        OutputFormat::Text
    ));
}

#[test]
fn daemon_attach_canonical_and_compat_alias() {
    Cli::try_parse_from(["codegg", "daemon", "attach", "--new"])
        .expect("canonical daemon attach parses");
    Cli::try_parse_from(["codegg", "attach-daemon", "--new"])
        .expect("hidden compat alias still parses");

    let cmd = Cli::command();
    let compat = cmd
        .find_subcommand("attach-daemon")
        .expect("compat alias exists");
    assert!(
        compat.is_hide_set(),
        "attach-daemon must stay hidden from normal help"
    );
}

#[test]
fn host_stdio_parses_without_project_or_tui_state() {
    let cli = Cli::try_parse_from(["codegg", "host", "--stdio"]).expect("host parses");
    assert!(matches!(cli.command, Some(Commands::Host { stdio: true })));

    let cli = Cli::try_parse_from(["codegg", "host"]).expect("bare host parses");
    assert!(matches!(cli.command, Some(Commands::Host { stdio: false })));
}

#[test]
fn node_cli_requires_one_mode_and_parses_proxy_flags() {
    assert!(Cli::try_parse_from(["codegg", "node"]).is_err());
    assert!(Cli::try_parse_from(["codegg", "node", "--run", "--proxy"]).is_err());
    assert!(Cli::try_parse_from(["codegg", "node", "--run", "--no-start"]).is_err());

    let cli = Cli::try_parse_from([
        "codegg",
        "node",
        "--proxy",
        "--socket",
        "/tmp/codegg-node.sock",
        "--no-start",
    ])
    .expect("proxy flags parse");
    assert!(matches!(
        cli.command,
        Some(Commands::Node {
            run: false,
            proxy: true,
            socket: Some(path),
            no_start: true,
        }) if path == std::path::Path::new("/tmp/codegg-node.sock")
    ));
}

#[test]
fn internal_transports_stay_parseable_but_hidden() {
    for args in [
        vec!["codegg", "--core-transport", "stdio"],
        vec!["codegg", "--stdio"],
        vec!["codegg", "--core-endpoint", "unix:///tmp/codegg-core.sock"],
        vec!["codegg", "--standalone"],
    ] {
        assert!(
            Cli::try_parse_from(args.clone()).is_ok(),
            "transport spelling must still parse: {args:?}"
        );
    }

    let cmd = Cli::command();
    for hidden in ["core_transport", "stdio", "core_endpoint"] {
        let arg = cmd
            .get_arguments()
            .find(|a| a.get_id().as_str() == hidden)
            .unwrap_or_else(|| panic!("{hidden} flag still exists"));
        assert!(
            arg.is_hide_set(),
            "{hidden} must stay hidden from normal help"
        );
    }
}

#[test]
fn documented_examples_parse_as_written() {
    for args in [
        vec!["codegg"],
        vec!["codegg", "-c"],
        vec!["codegg", "-s", "abc"],
        vec!["codegg", "-m", "anthropic/model"],
        vec!["codegg", "--run", "Hello, write a hello world program"],
        vec!["codegg", "models"],
        vec!["codegg", "models", "-p", "anthropic"],
        vec!["codegg", "doctor", "search"],
        vec!["codegg", "doctor", "providers"],
        vec!["codegg", "doctor", "credentials"],
        vec!["codegg", "daemon", "status"],
    ] {
        assert!(
            Cli::try_parse_from(args.clone()).is_ok(),
            "documented example must parse: {args:?}"
        );
    }
}

#[test]
#[cfg(feature = "server")]
fn server_examples_parse_as_written() {
    for args in [
        vec!["codegg", "attach", "http://localhost:3000"],
        vec!["codegg", "server", "--host", "0.0.0.0", "--port", "8080"],
    ] {
        assert!(
            Cli::try_parse_from(args.clone()).is_ok(),
            "server example must parse: {args:?}"
        );
    }
}

#[test]
fn config_show_is_registered_with_both_operator_flags() {
    let command = Cli::command();
    let config = command
        .find_subcommand("config")
        .expect("config subcommand exists");
    let mut subcommands: Vec<_> = config
        .get_subcommands()
        .map(|subcommand| subcommand.get_name().to_owned())
        .collect();
    subcommands.sort();
    assert_eq!(
        subcommands,
        vec!["show"]
            .into_iter()
            .map(String::from)
            .collect::<Vec<_>>(),
        "`config` exposes exactly the `show` subcommand"
    );

    let bare = Cli::try_parse_from(["codegg", "config", "show"]).expect("bare show parses");
    let Some(Commands::Config { command }) = bare.command else {
        panic!("expected the config command");
    };
    match command {
        ConfigSubcommand::Show { provenance, format } => {
            assert!(!provenance, "provenance is opt-in");
            assert_eq!(format, OutputFormat::Text, "text is the default format");
        }
    }

    let flagged = Cli::try_parse_from([
        "codegg",
        "config",
        "show",
        "--provenance",
        "--format",
        "json",
    ])
    .expect("both operator flags parse");
    let Some(Commands::Config { command }) = flagged.command else {
        panic!("expected the config command");
    };
    match command {
        ConfigSubcommand::Show { provenance, format } => {
            assert!(provenance, "--provenance must be recorded");
            assert_eq!(format, OutputFormat::Json, "--format json must be recorded");
        }
    }
}

#[test]
fn config_show_reports_a_broken_layer_and_fails_the_run() {
    let broken = std::path::PathBuf::from("/fixture/broken-global.jsonc");
    let good = std::path::PathBuf::from("/fixture/project.jsonc");
    let layers = codegg::config::provenance::layers_from_sources(&[
        (
            paths::ConfigLayerKind::Global,
            broken,
            "{ this is not a configuration document",
        ),
        (
            paths::ConfigLayerKind::Project,
            good,
            r#"{"model": "fixture-model"}"#,
        ),
    ]);

    let show = config_show(&layers, true, OutputFormat::Text).expect("the dump is produced");

    assert_eq!(
        show.failures.len(),
        1,
        "exactly one layer failed: {:?}",
        show.failures
    );
    assert!(
        show.failures[0].contains("broken-global.jsonc"),
        "the failure must name the layer's path: {:?}",
        show.failures
    );
    assert!(
        show.body.contains("broken-global.jsonc"),
        "the dump must name the broken layer: {}",
        show.body
    );
    assert!(
        show.body.contains("project.jsonc") && show.body.contains("fixture-model"),
        "the layers that parsed must still print: {}",
        show.body
    );
    assert!(
        config_show_exit(&show).is_err(),
        "a partially-parsed layer set must never exit successfully"
    );

    let clean = config_show(&layers[1..], true, OutputFormat::Text).expect("the dump is produced");
    assert!(
        clean.failures.is_empty(),
        "a layer set that parsed carries no failure: {:?}",
        clean.failures
    );
    assert!(
        config_show_exit(&clean).is_ok(),
        "a complete dump must exit successfully"
    );
}

#[test]
fn config_show_default_text_keeps_credential_values_redacted() {
    let layers = codegg::config::provenance::layers_from_sources(&[(
        paths::ConfigLayerKind::Project,
        std::path::PathBuf::from("/fixture/project.jsonc"),
        r#"{"model": "fixture-model", "server": {"token": "sk-do-not-print"}}"#,
    )]);

    let text = config_show(&layers, false, OutputFormat::Text).expect("the dump is produced");
    let json = config_show(&layers, false, OutputFormat::Json).expect("the dump is produced");

    for body in [&text.body, &json.body] {
        assert!(
            !body.contains("sk-do-not-print"),
            "a credential value must never be printed: {body}"
        );
        assert!(
            body.contains("server.token") && body.contains("(set)"),
            "the credential key must print (set): {body}"
        );
    }
    assert!(
        text.body.contains("fixture-model"),
        "a non-credential value still prints: {}",
        text.body
    );
}
