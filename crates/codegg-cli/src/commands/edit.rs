use crate::*;

/// Editors probed on `PATH`, in preference order, when neither `$VISUAL` nor
/// `$EDITOR` is set. This mirrors eggpool's `edit` command so the two tools
/// resolve the same way on the same machine. `hx` leads because it is the
/// editor CodeGG's own docs name first; `vi` stays ahead of `nano` because it
/// is present on effectively every POSIX system, which makes it a more
/// reliable default than the optional `nano`.
pub(crate) const EDITOR_FALLBACKS: [&str; 4] = ["hx", "vim", "vi", "nano"];

/// YAML starter written for a new configuration layer.
pub(crate) const NEW_CONFIG_TEMPLATE: &str = r##"# CodeGG configuration (YAML). Validate with codegg validate.
# Environment variable references are interpolated from the environment.
"$schema": "https://opencode.ai/schema/config.json"
version: "1"
log_level: info

# Common options you may want to set:
# model: anthropic/claude-sonnet-4-20250514
# small_model: anthropic/claude-haiku-4-5-20251001
# medium_model: anthropic/claude-sonnet-4-20250514
# theme:
#   name: auto
# permission:
#   default: ask
# provider:
#   openai:
#     base_url: https://api.openai.com/v1

# Uncomment a connection below. auth.value is accepted plaintext; auth.env
# or the credential store keeps the key out of this checkout. display_name is
# optional and defaults to the connection id; an explicit one may use only
# letters, digits, ".", "_" and "-".
# connections:
#   work-anthropic:
#     provider_kind: anthropic
#     endpoint: https://api.anthropic.com
#     tls_policy: required
#     scope: { kind: personal, owner: local-user }
#     auth:
#       type: api_key
#       value: REPLACE_WITH_YOUR_KEY
#     enabled: true
#   local-openai-compatible:
#     provider_kind: openai-compatible
#     endpoint: http://127.0.0.1:11434/v1
#     tls_policy: optional
#     scope: { kind: personal, owner: local-user }
#     auth:
#       type: api_key
#       env: LOCAL_PROVIDER_KEY
#     enabled: false
"##;

/// Original JSONC starter for an explicitly selected JSON/JSONC target.
pub(crate) const NEW_JSON_CONFIG_TEMPLATE: &str = "\
// codegg configuration.
//
// JSONC: `//` and `/* */` comments are allowed. `${VAR}` is interpolated from
// the environment. Validate after editing with `codegg validate`.
{}
";

pub(crate) fn config_template_for_path(path: &Path) -> &'static str {
    if path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("json") || extension.eq_ignore_ascii_case("jsonc")
        })
    {
        NEW_JSON_CONFIG_TEMPLATE
    } else {
        NEW_CONFIG_TEMPLATE
    }
}

/// Split an `$EDITOR`-style value into argv.
///
/// `$EDITOR` is routinely multi-word (`code --wait`) and sometimes quoted
/// (`"/opt/My Editor/hx"`), so a plain `split_whitespace` would look for a
/// binary literally named `code --wait` and fail. This honours single and
/// double quotes and treats an unquoted run of whitespace as an argument
/// separator. Returns `None` when the value contains no usable command.
pub(crate) fn split_editor_command(raw: &str) -> Option<Vec<String>> {
    let mut argv: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut has_current = false;
    let mut chars = raw.chars().peekable();
    let mut quote: Option<char> = None;

    for c in chars.by_ref() {
        match quote {
            Some(q) if c == q => {
                quote = None;
            }
            Some(_) => current.push(c),
            None if c == '\'' || c == '"' => {
                quote = Some(c);
                has_current = true;
            }
            None if c.is_whitespace() => {
                if has_current {
                    argv.push(std::mem::take(&mut current));
                    has_current = false;
                }
            }
            None => {
                current.push(c);
                has_current = true;
            }
        }
    }
    if quote.is_some() {
        // Unbalanced quote: fall back to the whole value as one command so a
        // typo surfaces as "no such file" instead of a silently mangled argv.
        // The stray delimiter is dropped first — leaving it in would put a
        // literal `"` in the program name and never resolve.
        let unquoted = raw
            .trim()
            .trim_start_matches(['\'', '"'])
            .trim_end_matches(['\'', '"'])
            .trim();
        return (!unquoted.is_empty()).then(|| vec![unquoted.to_string()]);
    }
    if has_current {
        argv.push(current);
    }
    (!argv.is_empty()).then_some(argv)
}

#[cfg(unix)]
pub(crate) fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
pub(crate) fn is_executable_file(path: &Path) -> bool {
    path.is_file()
}

/// Resolve `name` against an explicit `PATH` string.
///
/// `path_var` is a parameter rather than a direct `env::var("PATH")` read so
/// the resolution logic stays testable without mutating process-global
/// environment state.
pub(crate) fn find_on_path(name: &str, path_var: Option<&str>) -> Option<PathBuf> {
    let path_var = path_var?;
    // A bare absolute or relative path is used as-is; only a bare command
    // name is resolved through PATH.
    let candidate = Path::new(name);
    if candidate.components().count() > 1 || name.starts_with('/') {
        return is_executable_file(candidate).then(|| candidate.to_path_buf());
    }
    path_var
        .split(':')
        .filter(|d| !d.is_empty())
        .find_map(|dir| {
            let candidate = Path::new(dir).join(name);
            is_executable_file(&candidate).then_some(candidate)
        })
}

/// Decide which editor to launch.
///
/// Precedence: explicit `--editor`, then `$VISUAL`, then `$EDITOR`, then the
/// first available binary in [`EDITOR_FALLBACKS`]. `$VISUAL` outranks
/// `$EDITOR` per the usual Unix convention (git, sudo, crontab) because
/// `$VISUAL` marks the full-screen editor the user prefers for interactive
/// editing, while `$EDITOR` is often set to a line-oriented default.
pub(crate) fn resolve_editor(
    explicit: Option<&str>,
    visual: Option<&str>,
    editor_env: Option<&str>,
    path_var: Option<&str>,
) -> Option<Vec<String>> {
    for candidate in [explicit, visual, editor_env].into_iter().flatten() {
        if let Some(argv) = split_editor_command(candidate) {
            return Some(argv);
        }
    }
    EDITOR_FALLBACKS.iter().find_map(|name| {
        find_on_path(name, path_var).map(|p| vec![p.to_string_lossy().into_owned()])
    })
}

/// Decide which config file `edit` should open.
///
/// An explicit `--config` wins outright. Otherwise the project-local file is
/// used when `--project` is passed or when one is discoverable from the
/// working directory; the global config is the default target.
pub(crate) fn edit_target_path(config: Option<&str>, project: bool) -> Result<PathBuf, AppError> {
    if let Some(path) = config {
        return Ok(PathBuf::from(path));
    }
    if project {
        let cwd = std::env::current_dir().map_err(|_| {
            AppError::Config(ConfigError::NotFound(
                "no project config found and the working directory is unavailable".to_string(),
            ))
        })?;
        return Ok(project_editor_target_from(&cwd));
    }
    // A project config already present is the file the user's current work is
    // actually driven by, so it is the more useful default than the global
    // one. `edit` still creates whatever it opens.
    if let Some(found) = paths::find_project_config() {
        return Ok(found);
    }
    paths::global_config_path().ok_or_else(|| {
        AppError::Config(ConfigError::NotFound(
            "could not determine the config directory".to_string(),
        ))
    })
}

pub(crate) fn project_editor_target_from(start: &Path) -> PathBuf {
    paths::find_project_config_from(start)
        .unwrap_or_else(|| start.join(".codegg").join("codegg.yaml"))
}

pub(crate) fn cmd_edit(
    config: Option<&str>,
    project: bool,
    editor: Option<&str>,
) -> Result<(), AppError> {
    let target = edit_target_path(config, project)?;

    // Create the file (and its directory) before launching so the editor gets
    // a real path to write, rather than failing on a missing file.
    let created = !target.exists();
    if created {
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                AppError::Config(ConfigError::NotFound(format!(
                    "{}: {}",
                    parent.display(),
                    e
                )))
            })?;
        }
        std::fs::write(&target, config_template_for_path(&target)).map_err(|e| {
            AppError::Config(ConfigError::NotFound(format!(
                "{}: {}",
                target.display(),
                e
            )))
        })?;
    }

    let argv = resolve_editor(
        editor,
        std::env::var("VISUAL").ok().as_deref(),
        std::env::var("EDITOR").ok().as_deref(),
        std::env::var("PATH").ok().as_deref(),
    )
    .ok_or_else(|| {
        AppError::Other(anyhow::anyhow!(
            "no editor found. Set $VISUAL or $EDITOR, pass --editor, or install one of: {}",
            EDITOR_FALLBACKS.join(", ")
        ))
    })?;

    let (program, args) = argv
        .split_first()
        .expect("resolve_editor yields a non-empty argv");
    let status = std::process::Command::new(program)
        .args(args)
        .arg(&target)
        .status();

    match status {
        Ok(status) => {
            if !status.success() {
                let detail = status
                    .code()
                    .map(|c| format!("exit code {}", c))
                    .unwrap_or_else(|| "a signal".to_string());
                eprintln!("warning: editor '{}' terminated with {}", program, detail);
            }
        }
        Err(e) => {
            return Err(AppError::Other(anyhow::anyhow!(
                "failed to launch editor '{}': {}. Fix $VISUAL/$EDITOR or pass --editor.",
                program,
                e
            )));
        }
    }

    println!(
        "{} {}",
        if created { "Created" } else { "Edited" },
        target.display()
    );

    // Re-read after the editor exits. A broken config is reported loudly but
    // does not fail the command: the edit itself succeeded, and the user may
    // well be mid-way through fixing it.
    let content = std::fs::read_to_string(&target).map_err(|e| {
        AppError::Config(ConfigError::NotFound(format!(
            "{}: {}",
            target.display(),
            e
        )))
    })?;
    let interpolated = paths::interpolate_env_vars(&content);
    match paths::parse_config(&interpolated, &target) {
        Ok(config) => {
            if let Err(errors) = config.validate() {
                eprintln!(
                    "Configuration parsed, but validation failed for {}:",
                    target.display()
                );
                for error in &errors {
                    eprintln!("  - {}", error);
                }
            } else {
                println!("Configuration is valid.");
            }
        }
        Err(e) => {
            eprintln!("Configuration no longer parses: {}", e);
            eprintln!("  fix it and re-run `codegg validate` to confirm.");
        }
    }

    Ok(())
}

pub(crate) fn discovered_layer_kind(path: &Path) -> Option<paths::ConfigLayerKind> {
    let target = std::fs::canonicalize(path).ok()?;
    paths::resolve_config_layer_paths()
        .into_iter()
        .find_map(|(kind, candidate)| {
            std::fs::canonicalize(candidate)
                .ok()
                .filter(|candidate| candidate == &target)
                .map(|_| kind)
        })
}

pub(crate) fn emit_plaintext_connection_warnings(
    kind: paths::ConfigLayerKind,
    path: &Path,
    content: &str,
) {
    let Ok(document) = paths::parse_config_document_value(content, path) else {
        return;
    };
    for warning in codegg::config::provenance::plaintext_connection_warnings(kind, path, &document)
    {
        eprintln!("warning: {warning}");
    }
}

pub(crate) fn warn_discovered_plaintext_connections() {
    for (kind, path) in paths::resolve_config_layer_paths() {
        if kind != paths::ConfigLayerKind::Project {
            continue;
        }
        if let Ok(content) = std::fs::read_to_string(&path) {
            emit_plaintext_connection_warnings(kind, &path, &content);
        }
    }
}

pub(crate) fn warn_explicit_plaintext_connection(path: &Path, content: &str) {
    if let Some(kind) = discovered_layer_kind(path) {
        emit_plaintext_connection_warnings(kind, path, content);
    }
}

pub(crate) async fn cmd_validate(config_path: Option<&str>) -> Result<(), AppError> {
    match config_path {
        Some(path) => {
            let content = std::fs::read_to_string(path)
                .map_err(|e| AppError::Config(ConfigError::NotFound(format!("{}: {}", path, e))))?;
            let interpolated = paths::interpolate_env_vars(&content);
            let config = paths::parse_config(&interpolated, std::path::Path::new(path))?;
            warn_explicit_plaintext_connection(std::path::Path::new(path), &content);
            match config.validate() {
                Ok(()) => {
                    println!("Configuration is valid: {}", path);
                    Ok(())
                }
                Err(errors) => {
                    eprintln!("Configuration validation failed for {}:", path);
                    for error in &errors {
                        eprintln!("  - {}", error);
                    }
                    Err(AppError::Config(ConfigError::Parse(errors.join("; "))))
                }
            }
        }
        None => {
            let config = Config::load()?;
            warn_discovered_plaintext_connections();
            match config.validate() {
                Ok(()) => {
                    println!("Configuration is valid.");
                    Ok(())
                }
                Err(errors) => {
                    eprintln!("Configuration validation failed:");
                    for error in &errors {
                        eprintln!("  - {}", error);
                    }
                    Err(AppError::Config(ConfigError::Parse(errors.join("; "))))
                }
            }
        }
    }
}
