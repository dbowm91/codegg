#![cfg(test)]
use super::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;

/// Build a throwaway directory tree containing executables named after
/// `names`, and return it joined with the given subdirectory as a PATH.
fn path_with_executables(dir: &Path, names: &[&str]) -> String {
    for name in names {
        let file = dir.join(name);
        fs::write(&file, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    }
    dir.to_string_lossy().into_owned()
}

fn tmp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("codegg-edit-{}-{}", tag, std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn split_editor_command_handles_quotes_and_separators() {
    assert_eq!(split_editor_command("vim"), Some(vec!["vim".to_string()]));
    assert_eq!(
        split_editor_command("code --wait"),
        Some(vec!["code".to_string(), "--wait".to_string()])
    );
    assert_eq!(
        split_editor_command("  hx   -w  "),
        Some(vec!["hx".to_string(), "-w".to_string()])
    );
    assert_eq!(
        split_editor_command("\"/opt/My Editor/hx\""),
        Some(vec!["/opt/My Editor/hx".to_string()])
    );
    assert_eq!(
        split_editor_command("'/opt/My Editor/hx' --wait"),
        Some(vec!["/opt/My Editor/hx".to_string(), "--wait".to_string()])
    );
}

#[test]
fn split_editor_command_rejects_blank_values() {
    assert_eq!(split_editor_command(""), None);
    assert_eq!(split_editor_command("   \t\n "), None);
}

#[test]
fn split_editor_command_keeps_unbalanced_quotes_usable() {
    // An unbalanced quote must still yield one runnable command rather
    // than a mangled argv that fails as "no such file".
    assert_eq!(
        split_editor_command("\"/opt/My Editor/hx"),
        Some(vec!["/opt/My Editor/hx".to_string()])
    );
}

#[test]
fn find_on_path_resolves_only_executable_files() {
    let dir = tmp_dir("which");
    let sub = dir.join("bin");
    fs::create_dir_all(&sub).unwrap();
    let path_var = path_with_executables(&sub, &["hx", "vim"]);

    assert_eq!(
        find_on_path("hx", Some(&path_var)).map(|p| p.file_name().unwrap().to_owned()),
        Some("hx".into())
    );

    // Present but not executable must not resolve.
    fs::write(sub.join("nano"), "not executable").unwrap();
    assert_eq!(find_on_path("nano", Some(&path_var)), None);

    // Absent entirely.
    assert_eq!(find_on_path("emacs", Some(&path_var)), None);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn resolve_editor_prefers_visual_then_editor_then_flag() {
    let dir = tmp_dir("precedence");
    let path_var = path_with_executables(&dir, &["hx", "vim"]);

    // The explicit flag outranks both environment variables.
    assert_eq!(
        resolve_editor(Some("nano"), Some("emacs"), Some("ed"), Some(&path_var)),
        Some(vec!["nano".to_string()])
    );
    // $VISUAL outranks $EDITOR.
    assert_eq!(
        resolve_editor(None, Some("emacs"), Some("ed"), Some(&path_var)),
        Some(vec!["emacs".to_string()])
    );
    // $EDITOR is used when $VISUAL is absent or blank.
    assert_eq!(
        resolve_editor(None, None, Some("ed"), Some(&path_var)),
        Some(vec!["ed".to_string()])
    );
    assert_eq!(
        resolve_editor(None, Some("   "), Some("ed"), Some(&path_var)),
        Some(vec!["ed".to_string()])
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn resolve_editor_falls_back_in_declared_order() {
    let dir = tmp_dir("fallback");

    // With every candidate present, the first in EDITOR_FALLBACKS wins.
    let all = path_with_executables(&dir, &EDITOR_FALLBACKS);
    assert_eq!(
        resolve_editor(None, None, None, Some(&all)),
        Some(vec![dir.join("hx").to_string_lossy().into_owned()])
    );

    // With `hx` and `vim` absent, resolution skips to the next present
    // candidate rather than failing. A separate directory keeps the
    // executables from the case above out of PATH.
    let tail_dir = tmp_dir("fallback-tail");
    let tail = path_with_executables(&tail_dir, &["vi", "nano"]);
    assert_eq!(
        resolve_editor(None, None, None, Some(&tail)),
        Some(vec![tail_dir.join("vi").to_string_lossy().into_owned()])
    );

    // An empty PATH leaves nothing to find.
    assert_eq!(resolve_editor(None, None, None, None), None);
    assert_eq!(resolve_editor(None, None, None, Some("")), None);
    let empty_dir = tmp_dir("fallback-empty");
    let no_editors = empty_dir.to_string_lossy().into_owned();
    assert_eq!(
        resolve_editor(None, None, None, Some(&no_editors)),
        None,
        "a directory with no editor binaries must not resolve"
    );

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&tail_dir);
    let _ = fs::remove_dir_all(&empty_dir);
}

#[test]
fn resolve_editor_honours_an_environment_editor_that_is_missing() {
    // The user asked for this editor; substituting another one would edit
    // the file behind their back, so the missing binary must survive
    // resolution and fail at spawn time instead.
    assert_eq!(
        resolve_editor(None, None, Some("definitely-not-installed"), Some("")),
        Some(vec!["definitely-not-installed".to_string()])
    );
}

#[test]
fn edit_target_keeps_explicit_formats_and_uses_yaml_for_new_projects() {
    let target = edit_target_path(Some("/tmp/explicit.jsonc"), false).unwrap();
    assert_eq!(target, PathBuf::from("/tmp/explicit.jsonc"));
    assert_eq!(config_template_for_path(&target), NEW_JSON_CONFIG_TEMPLATE);
    {
        let directory = tempfile::tempdir().expect("temporary project directory");
        let fresh = project_editor_target_from(directory.path());
        assert_eq!(fresh, directory.path().join(".codegg/codegg.yaml"));

        let jsonc = directory.path().join(".codegg/codegg.jsonc");
        fs::create_dir_all(jsonc.parent().expect("config parent")).expect("create config dir");
        fs::write(&jsonc, "{}").expect("write existing JSONC config");
        assert_eq!(project_editor_target_from(directory.path()), jsonc);
    }
}

#[test]
fn browser_install_and_status_subcommands_parse() {
    use clap::Parser;

    let install =
        Cli::try_parse_from(["codegg", "browser", "install"]).expect("browser install parses");
    assert!(matches!(
        install.command,
        Some(Commands::Browser {
            command: BrowserCommand::Install
        })
    ));
    let status =
        Cli::try_parse_from(["codegg", "browser", "status"]).expect("browser status parses");
    assert!(matches!(
        status.command,
        Some(Commands::Browser {
            command: BrowserCommand::Status
        })
    ));
}

#[test]
fn edit_subcommand_parses_and_rejects_conflicting_targets() {
    use clap::Parser;
    let cli = Cli::try_parse_from(["codegg", "edit", "--editor", "hx"]).expect("edit parses");
    match cli.command {
        Some(Commands::Edit {
            config,
            project,
            editor,
        }) => {
            assert!(config.is_none());
            assert!(!project);
            assert_eq!(editor.as_deref(), Some("hx"));
        }
        other => panic!("unexpected command: {other:?}"),
    }

    // `--project` and `--config` name different files; accepting both
    // would make the target ambiguous.
    assert!(
        Cli::try_parse_from(["codegg", "edit", "--project", "--config", "/tmp/a.jsonc"]).is_err(),
        "--project must conflict with --config"
    );
}

#[test]
fn new_yaml_template_and_commented_connection_examples_validate() {
    let parsed = paths::parse_config(NEW_CONFIG_TEMPLATE, Path::new("codegg.yaml"));
    assert!(parsed.is_ok(), "YAML template must parse: {parsed:?}");
    assert!(
        parsed.unwrap().validate().is_ok(),
        "starter config validates"
    );
    {
        let commented = NEW_CONFIG_TEMPLATE
            .split_once("# connections:\n")
            .expect("template contains the connections example")
            .1;
        let example = commented
            .lines()
            .map(|line| line.strip_prefix("# ").unwrap_or(line))
            .collect::<Vec<_>>()
            .join("\n");
        let source = format!("version: \"1\"\nconnections:\n{example}\n");
        let config = paths::parse_config(&source, Path::new("codegg.yaml"))
            .expect("both commented auth examples are valid YAML declarations");
        assert!(
            config.validate().is_ok(),
            "uncommented examples validate: {:?}",
            config.validate()
        );
    }
}
