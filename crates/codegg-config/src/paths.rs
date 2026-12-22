use std::path::{Path, PathBuf};

use crate::document::{parse_yaml, StructuredValue};
use crate::error::ConfigError;
use crate::schema::Config;

const PROJECT_CONFIG_FILE_NAMES: [&str; 4] =
    ["codegg.jsonc", "codegg.json", "codegg.yaml", "codegg.yml"];
const LAYER_CONFIG_FILE_NAMES: [&str; 5] = [
    "codegg.jsonc",
    "codegg.json",
    "codegg.yaml",
    "codegg.yml",
    "config.json",
];

macro_rules! merge_option {
    ($merged:expr, $config:expr, $($field:ident),*) => {
        $(if $config.$field.is_some() { $merged.$field.clone_from(&$config.$field); })*
    };
}

/// Which configuration layer a path belongs to, in precedence order.
///
/// A later variant overrides an earlier one for every key it specifies. The
/// order is the discovery order `architecture/config.md` documents, and it is
/// defined once — here — because the provenance dump names the layer that won
/// a key and a second ordering would attribute keys to the wrong file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ConfigLayerKind {
    /// `CODEGG_TUI_CONFIG`, an explicit file override.
    EnvOverride,
    /// The machine-wide configuration file.
    System,
    /// The user-level configuration file.
    Global,
    /// The nearest project configuration file, found by walking upward.
    Project,
}

impl ConfigLayerKind {
    /// Every layer, in precedence order (lowest first).
    pub const ALL: [ConfigLayerKind; 4] = [
        ConfigLayerKind::EnvOverride,
        ConfigLayerKind::System,
        ConfigLayerKind::Global,
        ConfigLayerKind::Project,
    ];

    /// The stable name used in provenance output and in the generated catalog.
    pub fn as_str(self) -> &'static str {
        match self {
            ConfigLayerKind::EnvOverride => "env-override",
            ConfigLayerKind::System => "system",
            ConfigLayerKind::Global => "global",
            ConfigLayerKind::Project => "project",
        }
    }
}

impl std::fmt::Display for ConfigLayerKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The discovered config files, each with the layer it belongs to.
///
/// This is the only place the discovery order exists: `resolve_config_paths`
/// projects it, and the provenance engine reads it. Two independent orderings
/// would disagree the first time one of them changed.
pub fn resolve_config_layer_paths() -> Vec<(ConfigLayerKind, PathBuf)> {
    let mut layers = Vec::new();

    if let Ok(path) = std::env::var("CODEGG_TUI_CONFIG") {
        let p = PathBuf::from(path);
        if p.exists() {
            layers.push((ConfigLayerKind::EnvOverride, p));
        }
    }

    if let Some(system_config) = system_config_path() {
        if system_config.exists() {
            layers.push((ConfigLayerKind::System, system_config));
        }
    }

    if let Some(global_config) = global_config_path() {
        if global_config.exists() {
            layers.push((ConfigLayerKind::Global, global_config));
        }
    }

    if let Some(project_config) = find_project_config() {
        layers.push((ConfigLayerKind::Project, project_config));
    }

    layers
}

pub fn resolve_config_paths() -> Vec<PathBuf> {
    resolve_config_layer_paths()
        .into_iter()
        .map(|(_kind, path)| path)
        .collect()
}

pub fn find_project_config() -> Option<PathBuf> {
    let current = std::env::current_dir().ok()?;
    find_project_config_from(&current)
}

pub fn find_project_config_from(start: &Path) -> Option<PathBuf> {
    let mut current = start.to_path_buf();
    loop {
        let mut candidates = Vec::new();
        for dir_name in [".codegg", "codegg"] {
            for name in PROJECT_CONFIG_FILE_NAMES {
                candidates.push(current.join(dir_name).join(name));
            }
        }
        let (selected, ignored) = select_existing_config_candidate(candidates);
        if let Some(selected) = selected {
            warn_ignored_config_candidates(&selected, &ignored);
            return Some(selected);
        }
        if !current.pop() {
            break;
        }
    }
    None
}

pub fn global_config_path() -> Option<PathBuf> {
    let config_dir = dirs::config_dir()?.join("codegg");
    let candidates = LAYER_CONFIG_FILE_NAMES
        .into_iter()
        .map(|name| config_dir.join(name));
    let (selected, ignored) = select_existing_config_candidate(candidates);
    if let Some(selected) = selected {
        warn_ignored_config_candidates(&selected, &ignored);
        Some(selected)
    } else {
        Some(config_dir.join(LAYER_CONFIG_FILE_NAMES[0]))
    }
}

fn select_existing_config_candidate(
    candidates: impl IntoIterator<Item = PathBuf>,
) -> (Option<PathBuf>, Vec<PathBuf>) {
    let mut existing = candidates.into_iter().filter(|path| path.exists());
    let selected = existing.next();
    let ignored = existing.collect();
    (selected, ignored)
}

fn config_candidate_warning(selected: &Path, ignored: &Path) -> String {
    format!(
        "ignoring config candidate {} because {} has higher precedence",
        ignored.display(),
        selected.display()
    )
}

fn warn_ignored_config_candidates(selected: &Path, ignored: &[PathBuf]) {
    for path in ignored {
        tracing::warn!("{}", config_candidate_warning(selected, path));
    }
}

#[doc = "Returns the user-level editor config location without requiring a file to exist."]
pub fn global_editor_config_path() -> Option<PathBuf> {
    let config_dir = dirs::config_dir()?;
    Some(config_dir.join("codegg").join("editor.toml"))
}

#[doc = "Finds the nearest project keymap so nested workspaces inherit repository settings."]
pub fn find_project_editor_config_from(start: &Path) -> Option<PathBuf> {
    let mut current = start.to_path_buf();
    loop {
        let config_path = current.join(".codegg").join("editor.toml");
        if config_path.exists() {
            return Some(config_path);
        }
        if !current.pop() {
            break;
        }
    }
    None
}

#[doc = "Returns the user-level `languages.toml` location without requiring a file to exist."]
pub fn global_languages_config_path() -> Option<PathBuf> {
    let config_dir = dirs::config_dir()?;
    Some(config_dir.join("codegg").join("languages.toml"))
}

#[doc = "Finds the nearest project `languages.toml` so nested workspaces inherit language declarations."]
pub fn find_project_languages_config_from(start: &Path) -> Option<PathBuf> {
    let mut current = start.to_path_buf();
    loop {
        let config_path = current.join(".codegg").join("languages.toml");
        if config_path.exists() {
            return Some(config_path);
        }
        if !current.pop() {
            break;
        }
    }
    None
}

pub fn system_config_path() -> Option<PathBuf> {
    let config_dir = if cfg!(target_os = "macos") {
        PathBuf::from("/Library/Application Support/codegg")
    } else if cfg!(unix) {
        PathBuf::from("/etc/codegg")
    } else if cfg!(windows) {
        PathBuf::from(std::env::var("ProgramData").ok()?).join("codegg")
    } else {
        return None;
    };
    let candidates = LAYER_CONFIG_FILE_NAMES
        .into_iter()
        .map(|name| config_dir.join(name));
    let (selected, ignored) = select_existing_config_candidate(candidates);
    if let Some(selected) = selected {
        warn_ignored_config_candidates(&selected, &ignored);
        Some(selected)
    } else {
        Some(config_dir.join("codegg.json"))
    }
}

pub fn load_config(path: &Path) -> Result<Config, ConfigError> {
    load_config_document(path).map(|(config, _document)| config)
}

/// Load one config file, returning the parsed `Config` **and** the document it
/// was parsed from.
///
/// The document is the layer's own JSON5 or YAML value, so a caller can ask which
/// keys the file actually specified. The typed `Config` cannot answer that: it is
/// `#[serde(default)]` with `Option` fields, so a section a file never mentions
/// still deserializes to a fully-formed (mostly-`None`) value. Provenance needs
/// the presence fact, and this is the same format-specific parse that produced
/// the value — a second parser here would be a second source of truth.
pub fn load_config_document(path: &Path) -> Result<(Config, serde_json::Value), ConfigError> {
    let content = std::fs::read_to_string(path)
        .map_err(|e| ConfigError::NotFound(format!("{}: {}", path.display(), e)))?;
    let interpolated = interpolate_env_vars(&content);
    parse_config_document(&interpolated, path)
}

pub fn parse_config(content: &str, path: &Path) -> Result<Config, ConfigError> {
    parse_config_document(content, path).map(|(config, _document)| config)
}

/// Parse one config document, returning the `Config` and the document value.
pub fn parse_config_document(
    content: &str,
    path: &Path,
) -> Result<(Config, serde_json::Value), ConfigError> {
    let cleaned = clean_config_document(content, path);
    let value = parse_document_value(&cleaned, path)?;
    let config = parse_typed_config(&cleaned, path)?;
    Ok((config, value))
}

/// Parse a raw config value for diagnostics without environment interpolation.
pub fn parse_config_document_value(
    content: &str,
    path: &Path,
) -> Result<serde_json::Value, ConfigError> {
    let cleaned = clean_config_document(content, path);
    parse_document_value(&cleaned, path)
}

fn clean_config_document(content: &str, path: &Path) -> String {
    if is_yaml_config_path(path) {
        content.to_owned()
    } else {
        strip_jsonc_comments(content)
    }
}

fn is_yaml_config_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("yaml") || extension.eq_ignore_ascii_case("yml")
        })
}

/// The document-level parse: JSON5 or YAML plus the removed-key guard.
fn parse_document_value(cleaned: &str, path: &Path) -> Result<serde_json::Value, ConfigError> {
    let value: serde_json::Value = if is_yaml_config_path(path) {
        parse_yaml::<StructuredValue>(path.display().to_string(), cleaned.as_bytes())
            .map_err(|error| ConfigError::Parse(format!("{}: {}", path.display(), error)))?
    } else {
        json5::from_str(cleaned)
            .map_err(|error| ConfigError::Parse(format!("{}: {}", path.display(), error)))?
    };
    if value.pointer("/search/fallback_to_builtin").is_some() {
        return Err(ConfigError::Parse(format!(
            "{}: search.fallback_to_builtin was removed; delete this setting because search failures no longer switch providers",
            path.display()
        )));
    }
    Ok(value)
}

/// Keep typed parsing separate to preserve errors and retain the raw YAML document.
fn parse_typed_config(cleaned: &str, path: &Path) -> Result<Config, ConfigError> {
    if is_yaml_config_path(path) {
        parse_yaml::<Config>(path.display().to_string(), cleaned.as_bytes())
            .map_err(|error| ConfigError::Parse(format!("{}: {}", path.display(), error)))
    } else {
        json5::from_str(cleaned)
            .map_err(|error| ConfigError::Parse(format!("{}: {}", path.display(), error)))
    }
}

fn strip_jsonc_comments(input: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    let mut in_string = false;
    let mut escape_next = false;

    while let Some(c) = chars.next() {
        if escape_next {
            result.push(c);
            escape_next = false;
            continue;
        }

        if in_string {
            match c {
                '\\' => {
                    result.push(c);
                    escape_next = true;
                }
                '"' => {
                    result.push(c);
                    in_string = false;
                }
                _ => result.push(c),
            }
            continue;
        }

        match c {
            '"' => {
                result.push(c);
                in_string = true;
            }
            '/' => match chars.peek() {
                Some('/') => {
                    for nc in chars.by_ref() {
                        if nc == '\n' {
                            result.push(nc);
                            break;
                        }
                    }
                }
                Some('*') => {
                    chars.next();
                    let mut prev = '\0';
                    for nc in chars.by_ref() {
                        if prev == '*' && nc == '/' {
                            break;
                        }
                        prev = nc;
                    }
                }
                _ => result.push(c),
            },
            _ => result.push(c),
        }
    }

    result
}

pub fn merge_configs(configs: &[Config]) -> Config {
    let mut merged = Config::default();
    for config in configs {
        merge_option!(
            merged,
            config,
            schema,
            version,
            log_level,
            model,
            small_model,
            medium_model,
            auto_route_models,
            default_agent,
            username,
            share,
            autoupdate,
            disabled_providers,
            enabled_providers,
            permission,
            compaction,
            execution,
            subagent,
            skills,
            templates,
            layout,
            tools,
            formatter,
            lsp,
            browser,
            lsp_process_admission,
            lsp_semantic_cache,
            snapshot,
            snapshot_config,
            plugin,
            enterprise,
            experimental,
            keybinds,
            vim_mode,
            panel_hotkeys,
            panel_placement,
            panel_layout,
            hooks,
            notifications,
            catalog,
            context,
            context_packer,
            context_policy,
            tool_advisor,
            decision_engine,
            orchestration
        );
        if let Some(model_routers) = &config.model_routers {
            merged
                .model_routers
                .get_or_insert_with(Default::default)
                .extend(model_routers.clone());
        }
        if let Some(ref discovery) = config.discovery {
            match &mut merged.discovery {
                Some(ref mut existing) => existing.merge(discovery),
                None => merged.discovery = Some(discovery.clone()),
            }
        }
        if let Some(ref search) = config.search {
            match &mut merged.search {
                Some(ref mut existing) => {
                    if search.backend.is_some() {
                        existing.backend = search.backend;
                    }
                    if search.expose_raw_mcp_tools.is_some() {
                        existing.expose_raw_mcp_tools = search.expose_raw_mcp_tools;
                    }
                    if search.max_search_output_chars.is_some() {
                        existing.max_search_output_chars = search.max_search_output_chars;
                    }
                    if search.max_fetch_output_chars.is_some() {
                        existing.max_fetch_output_chars = search.max_fetch_output_chars;
                    }
                    if search.max_repo_output_chars.is_some() {
                        existing.max_repo_output_chars = search.max_repo_output_chars;
                    }
                    if search.max_security_output_chars.is_some() {
                        existing.max_security_output_chars = search.max_security_output_chars;
                    }
                    if search.max_research_output_chars.is_some() {
                        existing.max_research_output_chars = search.max_research_output_chars;
                    }
                    if search.max_batch_output_chars.is_some() {
                        existing.max_batch_output_chars = search.max_batch_output_chars;
                    }
                    if search.max_evidence_output_chars.is_some() {
                        existing.max_evidence_output_chars = search.max_evidence_output_chars;
                    }
                    if search.max_repo_search_output_chars.is_some() {
                        existing.max_repo_search_output_chars = search.max_repo_search_output_chars;
                    }
                    if search.max_repo_fetch_output_chars.is_some() {
                        existing.max_repo_fetch_output_chars = search.max_repo_fetch_output_chars;
                    }
                    if search.max_repo_map_output_chars.is_some() {
                        existing.max_repo_map_output_chars = search.max_repo_map_output_chars;
                    }
                    if search.eggsearch.is_some() {
                        existing.eggsearch = search.eggsearch.clone();
                    }
                }
                None => merged.search = Some(search.clone()),
            }
        }
        if let Some(ref server) = config.server {
            match &mut merged.server {
                Some(ref mut existing) => existing.merge(server),
                None => merged.server = Some(server.clone()),
            }
        }
        if let Some(ref watcher) = config.watcher {
            match &mut merged.watcher {
                Some(ref mut existing) => {
                    if watcher.ignore.is_some() {
                        existing.ignore.clone_from(&watcher.ignore);
                    }
                    if watcher.debounce_duration_ms.is_some() {
                        existing
                            .debounce_duration_ms
                            .clone_from(&watcher.debounce_duration_ms);
                    }
                }
                None => merged.watcher = Some(watcher.clone()),
            }
        }
        if let Some(ref providers) = config.provider {
            match &mut merged.provider {
                Some(ref mut existing) => {
                    for (k, v) in providers {
                        if let Some(existing) = existing.get_mut(k) {
                            existing.merge(v);
                        } else {
                            existing.insert(k.clone(), v.clone());
                        }
                    }
                }
                None => merged.provider = Some(providers.clone()),
            }
        }
        if let Some(ref connections) = config.connections {
            match &mut merged.connections {
                Some(ref mut existing) => {
                    for (id, declaration) in connections {
                        if let Some(existing) = existing.get_mut(id) {
                            existing.merge(declaration);
                        } else {
                            existing.insert(id.clone(), declaration.clone());
                        }
                    }
                }
                None => merged.connections = Some(connections.clone()),
            }
        }
        if let Some(ref eggwork) = config.eggwork {
            match &mut merged.eggwork {
                Some(ref mut existing) => existing.merge(eggwork),
                None => merged.eggwork = Some(eggwork.clone()),
            }
        }
        if let Some(ref agents) = config.agent {
            match &mut merged.agent {
                Some(ref mut existing) => {
                    for (k, v) in agents {
                        existing.insert(k.clone(), v.clone());
                    }
                }
                None => merged.agent = Some(agents.clone()),
            }
        }
        if let Some(ref profiles) = config.model_profile {
            match &mut merged.model_profile {
                Some(existing) => {
                    for (name, profile) in profiles {
                        existing.insert(name.clone(), profile.clone());
                    }
                }
                None => merged.model_profile = Some(profiles.clone()),
            }
        }
        if let Some(ref mcp) = config.mcp {
            match &mut merged.mcp {
                Some(ref mut existing) => {
                    for (k, v) in mcp {
                        existing.insert(k.clone(), v.clone());
                    }
                }
                None => merged.mcp = Some(mcp.clone()),
            }
        }
        if let Some(ref commands) = config.commands {
            match &mut merged.commands {
                Some(ref mut existing) => {
                    for (k, v) in commands {
                        existing.insert(k.clone(), v.clone());
                    }
                }
                None => merged.commands = Some(commands.clone()),
            }
        }
        if let Some(ref instr) = config.instructions {
            merged
                .instructions
                .get_or_insert_with(Vec::new)
                .extend(instr.clone());
        }
        if let Some(ref modes) = config.mode {
            match &mut merged.mode {
                Some(ref mut existing) => {
                    for (k, v) in modes {
                        existing.insert(k.clone(), v.clone());
                    }
                }
                None => merged.mode = Some(modes.clone()),
            }
        }
        if let Some(ref theme) = config.theme {
            merged.theme = Some(theme.clone());
        }
        if let Some(ref statusline) = config.statusline {
            merged.statusline = Some(statusline.clone());
        }
        if let Some(ref session_panel) = config.session_panel {
            merged.session_panel = Some(session_panel.clone());
        }
        if let Some(ref repos) = config.repos {
            merged.repos = Some(repos.clone());
        }

        // Every remaining `Config` field is merged here. A field with no arm
        // below is silently discarded for every layer, so `scripts/
        // check_config_merge_coverage.py` fails the build if one is added.
        //
        // Two precedence shapes are used:
        //   * `merge()` — the section's top-level fields combine, so a later
        //     layer can override one key without restating the rest.
        //   * whole-value replace — used for sections whose fields are all
        //     non-`Option`, and for atomic display selections that must not be
        //     combined across layers.
        if let Some(ref v) = config.approval_reviewer {
            match &mut merged.approval_reviewer {
                Some(existing) => existing.merge(v),
                None => merged.approval_reviewer = Some(v.clone()),
            }
        }
        if let Some(ref v) = config.advisor {
            match &mut merged.advisor {
                Some(existing) => existing.merge(v),
                None => merged.advisor = Some(v.clone()),
            }
        }
        if let Some(ref v) = config.daemon {
            match &mut merged.daemon {
                Some(existing) => existing.merge(v),
                None => merged.daemon = Some(v.clone()),
            }
        }
        if let Some(ref v) = config.scratch {
            match &mut merged.scratch {
                Some(existing) => existing.merge(v),
                None => merged.scratch = Some(v.clone()),
            }
        }
        if let Some(ref v) = config.scheduler {
            match &mut merged.scheduler {
                Some(existing) => existing.merge(v),
                None => merged.scheduler = Some(v.clone()),
            }
        }
        if let Some(ref v) = config.tool_deferral {
            match &mut merged.tool_deferral {
                Some(existing) => existing.merge(v),
                None => merged.tool_deferral = Some(v.clone()),
            }
        }
        if let Some(ref v) = config.research {
            match &mut merged.research {
                Some(existing) => existing.merge(v),
                None => merged.research = Some(v.clone()),
            }
        }
        if let Some(ref v) = config.tool_backends {
            match &mut merged.tool_backends {
                Some(existing) => existing.merge(v),
                None => merged.tool_backends = Some(v.clone()),
            }
        }
        if let Some(ref v) = config.human_shell {
            match &mut merged.human_shell {
                Some(existing) => existing.merge(v),
                None => merged.human_shell = Some(v.clone()),
            }
        }
        if let Some(ref v) = config.shell {
            match &mut merged.shell {
                Some(existing) => existing.merge(v),
                None => merged.shell = Some(v.clone()),
            }
        }
        if let Some(ref v) = config.preflight {
            match &mut merged.preflight {
                Some(existing) => existing.merge(v),
                None => merged.preflight = Some(v.clone()),
            }
        }
        if let Some(ref v) = config.command_intent {
            match &mut merged.command_intent {
                Some(existing) => existing.merge(v),
                None => merged.command_intent = Some(v.clone()),
            }
        }
        // Whole-value replace: all fields are non-`Option`.
        if let Some(ref v) = config.provider_connections {
            merged.provider_connections = Some(v.clone());
        }
        if let Some(ref v) = config.security {
            let mut next = v.clone();
            if next.gates.deny_critical_commands.is_none() {
                next.gates.deny_critical_commands = merged
                    .security
                    .as_ref()
                    .and_then(|current| current.gates.deny_critical_commands);
            }
            merged.security = Some(next);
        }
        if let Some(ref v) = config.deterministic_tools {
            merged.deterministic_tools = Some(v.clone());
        }
    }
    merged
}

pub fn interpolate_env_vars(content: &str) -> String {
    let mut result = String::with_capacity(content.len());
    let mut chars = content.chars().peekable();

    while let Some(c) = chars.next() {
        if c == '$' && chars.peek() == Some(&'{') {
            chars.next();
            let mut var_name = String::new();
            let mut terminated = false;
            while let Some(&nc) = chars.peek() {
                if nc == '}' {
                    chars.next();
                    terminated = true;
                    break;
                }
                var_name.push(nc);
                chars.next();
            }
            if !terminated {
                // Unterminated `${`: emit the literal text rather than
                // silently dropping the rest of the string.
                result.push_str("${");
                result.push_str(&var_name);
            } else if let Ok(val) = std::env::var(&var_name) {
                result.push_str(&val);
            }
        } else {
            result.push(c);
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn test_strip_jsonc_line_comments() {
        let input = r#"{
  // this is a comment
  "key": "value"
}"#;
        let output = strip_jsonc_comments(input);
        assert!(output.contains("\"key\": \"value\""));
        assert!(!output.contains("// this is a comment"));
    }

    #[test]
    fn test_strip_jsonc_block_comments() {
        let input = r#"{
  /* block comment */
  "key": "value"
}"#;
        let output = strip_jsonc_comments(input);
        assert!(output.contains("\"key\": \"value\""));
        assert!(!output.contains("block comment"));
    }

    #[test]
    fn test_strip_jsonc_preserves_strings_with_slashes() {
        let input = r#"{"url": "http://example.com"}"#;
        let output = strip_jsonc_comments(input);
        assert!(output.contains("http://example.com"));
    }

    #[test]
    fn test_interpolate_env_vars() {
        std::env::set_var("TEST_CONFIG_VAR", "test_value");
        let input = r#"{"key": "${TEST_CONFIG_VAR}"}"#;
        let output = interpolate_env_vars(input);
        assert!(output.contains("test_value"));
        std::env::remove_var("TEST_CONFIG_VAR");
    }

    #[test]
    fn test_interpolate_env_vars_missing_var() {
        let input = r#"{"key": "${NONEXISTENT_VAR_12345}"}"#;
        let output = interpolate_env_vars(input);
        assert!(output.contains(r#""key": """#));
    }

    #[test]
    fn test_interpolate_env_vars_unterminated_keeps_literal() {
        let input = "prefix ${UNCLOSED and more";
        let output = interpolate_env_vars(input);
        assert_eq!(output, "prefix ${UNCLOSED and more");
        assert_eq!(interpolate_env_vars("a ${b"), "a ${b");
    }

    #[test]
    fn test_merge_configs_later_overrides_earlier() {
        let c1 = Config {
            log_level: Some("warn".to_string()),
            model: Some("provider/model1".to_string()),
            ..Default::default()
        };
        let c2 = Config {
            log_level: Some("debug".to_string()),
            ..Default::default()
        };
        let merged = merge_configs(&[c1, c2]);
        assert_eq!(merged.log_level, Some("debug".to_string()));
        assert_eq!(merged.model, Some("provider/model1".to_string()));
    }

    #[test]
    fn test_merge_configs_merges_model_profiles_and_orchestration() {
        let first = Config {
            model_profile: Some(std::collections::HashMap::from([(
                "fixture/model".into(),
                crate::schema::ModelProfileConfig {
                    prompt_profile: Some(crate::schema::PromptProfileKind::Reviewer),
                    ..Default::default()
                },
            )])),
            orchestration: Some(crate::schema::OrchestrationConfig {
                auto_convergence: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        let second = Config {
            model_profile: Some(std::collections::HashMap::from([(
                "fixture/model".into(),
                crate::schema::ModelProfileConfig {
                    orchestration_tier: Some(crate::schema::OrchestrationTier::ConvergenceCapable),
                    ..Default::default()
                },
            )])),
            ..Default::default()
        };
        let merged = merge_configs(&[first, second]);
        assert_eq!(
            merged
                .model_profile
                .unwrap()
                .get("fixture/model")
                .unwrap()
                .orchestration_tier,
            Some(crate::schema::OrchestrationTier::ConvergenceCapable)
        );
        assert!(merged.orchestration.unwrap().auto_convergence);
    }

    #[test]
    fn test_merge_configs_merges_discovery_roots_by_id() {
        let first = Config {
            discovery: Some(crate::schema::DiscoveryConfig {
                enabled: Some(true),
                roots: Some(vec![crate::schema::DiscoveryRootConfig {
                    id: Some("work".to_string()),
                    path: Some("/workspaces".to_string()),
                    max_depth: Some(5),
                    ..Default::default()
                }]),
                ..Default::default()
            }),
            ..Default::default()
        };
        let second = Config {
            discovery: Some(crate::schema::DiscoveryConfig {
                max_concurrent_scans: Some(2),
                roots: Some(vec![crate::schema::DiscoveryRootConfig {
                    id: Some("work".to_string()),
                    path: Some("/renamed".to_string()),
                    max_candidates: Some(25),
                    ..Default::default()
                }]),
                ..Default::default()
            }),
            ..Default::default()
        };

        let merged = merge_configs(&[first, second]);
        let discovery = merged.discovery.expect("discovery config");
        assert_eq!(discovery.max_concurrent_scans(), 2);
        assert_eq!(discovery.roots().len(), 1);
        assert_eq!(discovery.roots()[0].path(), Some("/renamed"));
        assert_eq!(discovery.roots()[0].max_depth(), 5);
        assert_eq!(discovery.roots()[0].max_candidates(), 25);
    }

    #[test]
    fn test_merge_configs_merges_provider_maps() {
        let mut providers1 = HashMap::new();
        providers1.insert(
            "anthropic".to_string(),
            crate::schema::ProviderConfig {
                api_key: Some("key1".to_string()),
                ..Default::default()
            },
        );
        let c1 = Config {
            provider: Some(providers1),
            ..Default::default()
        };

        let mut providers2 = HashMap::new();
        providers2.insert(
            "openai".to_string(),
            crate::schema::ProviderConfig {
                api_key: Some("key2".to_string()),
                ..Default::default()
            },
        );
        let c2 = Config {
            provider: Some(providers2),
            ..Default::default()
        };

        let merged = merge_configs(&[c1, c2]);
        let providers = merged.provider.unwrap();
        assert!(providers.contains_key("anthropic"));
        assert!(providers.contains_key("openai"));
    }

    #[test]
    fn test_merge_configs_merges_agent_maps() {
        let mut agents1 = HashMap::new();
        agents1.insert(
            "build".to_string(),
            crate::schema::AgentConfig {
                model: Some("model1".to_string()),
                ..Default::default()
            },
        );
        let c1 = Config {
            agent: Some(agents1),
            ..Default::default()
        };

        let mut agents2 = HashMap::new();
        agents2.insert(
            "plan".to_string(),
            crate::schema::AgentConfig {
                model: Some("model2".to_string()),
                ..Default::default()
            },
        );
        let c2 = Config {
            agent: Some(agents2),
            ..Default::default()
        };

        let merged = merge_configs(&[c1, c2]);
        let agents = merged.agent.unwrap();
        assert!(agents.contains_key("build"));
        assert!(agents.contains_key("plan"));
    }

    #[test]
    fn test_parse_config_json5() {
        let input = r#"{
  log_level: "info",
  model: "anthropic/claude-sonnet-4-20250514",
}"#;
        let config = parse_config(input, Path::new("test.json")).unwrap();
        assert_eq!(config.log_level, Some("info".to_string()));
        assert_eq!(
            config.model,
            Some("anthropic/claude-sonnet-4-20250514".to_string())
        );
    }

    #[test]
    fn test_parse_config_with_comments() {
        let input = r#"{
  // log level comment
  "log_level": "debug",
  /* another comment */
  "model": "openai/gpt-4"
}"#;
        let config = parse_config(input, Path::new("test.json")).unwrap();
        assert_eq!(config.log_level, Some("debug".to_string()));
        assert_eq!(config.model, Some("openai/gpt-4".to_string()));
        {
            const YAML: &str = r#"$schema: https://opencode.ai/schema/config.json
version: "1"
provider_refresh:
  background_refresh: true
connections:
  work-anthropic:
    provider_kind: anthropic
    display_name: work-anthropic
    endpoint: https://api.anthropic.com
    tls_policy: required
    scope: { kind: personal, owner: local-user }
    auth:
      type: api_key
      value: secret-that-must-not-be-printed
    enabled: true
"#;
            const JSONC: &str = r#"{
            "$schema": "https://opencode.ai/schema/config.json",
            "version": "1",
            "provider_connections": { "background_refresh": true },
            "connections": { "work-anthropic": {
                "provider_kind": "anthropic",
                "display_name": "work-anthropic",
                "endpoint": "https://api.anthropic.com",
                "tls_policy": "required",
                "scope": { "kind": "personal", "owner": "local-user" },
                "auth": { "type": "api_key", "value": "secret-that-must-not-be-printed" },
                "enabled": true
            } }
        }"#;
            let yaml_path = Path::new("yaml-parity.yaml");
            let jsonc_path = Path::new("jsonc-parity.jsonc");
            let yaml = parse_config(YAML, yaml_path).expect("YAML declaration parses");
            let jsonc = parse_config(JSONC, jsonc_path).expect("legacy JSONC declaration parses");
            assert_eq!(yaml, jsonc, "YAML and JSONC produce the same typed config");
            assert!(yaml.validate().is_ok(), "the declaration is complete");
            let (parsed, document) =
                parse_config_document(YAML, yaml_path).expect("document and config parse");
            assert_eq!(parsed, yaml);
            assert_eq!(
                document["connections"]["work-anthropic"]["scope"]["kind"],
                "personal"
            );
        }
        {
            let path = Path::new("bounded.yaml");
            let oversized = " ".repeat(crate::document::MAX_YAML_DOCUMENT_BYTES + 1);
            let error = parse_config(&oversized, path).expect_err("oversized YAML is refused");
            assert!(error
                .to_string()
                .contains(&crate::document::MAX_YAML_DOCUMENT_BYTES.to_string()));
            assert!(error.to_string().contains("bounded.yaml"));

            let error = parse_config(
                "version: \"1\"\n---\nversion: \"1\"\n",
                Path::new("multi.yaml"),
            )
            .expect_err("multiple YAML documents are refused");
            assert!(error.to_string().contains("multi.yaml"));

            let invalid_boolean = "connections:\n  local:\n    enabled: no\n";
            assert!(
                parse_config(invalid_boolean, Path::new("strict-boolean.yaml")).is_err(),
                "YAML 1.2's `no` scalar must not be accepted as a boolean"
            );
        }
    }

    #[test]
    fn test_parse_config_with_env_interpolation() {
        std::env::set_var("MY_API_KEY", "secret123");
        let input = r#"{"provider": {"anthropic": {"api_key": "${MY_API_KEY}"}}}"#;
        let interpolated = interpolate_env_vars(input);
        let config = parse_config(&interpolated, Path::new("test.json")).unwrap();
        let providers = config.provider.unwrap();
        let anthropic = providers.get("anthropic").unwrap();
        assert_eq!(anthropic.api_key, Some("secret123".to_string()));
        std::env::remove_var("MY_API_KEY");
    }

    #[test]
    fn test_validate_log_level() {
        let config = Config {
            log_level: Some("invalid".to_string()),
            ..Default::default()
        };
        let errors = config.validate().unwrap_err();
        assert!(errors.iter().any(|e| e.contains("log_level")));
    }

    #[test]
    fn test_validate_share() {
        let config = Config {
            share: Some("invalid".to_string()),
            ..Default::default()
        };
        let errors = config.validate().unwrap_err();
        assert!(errors.iter().any(|e| e.contains("share")));
    }

    #[test]
    fn test_validate_model_format() {
        let config = Config {
            model: Some("just-model".to_string()),
            ..Default::default()
        };
        let errors = config.validate().unwrap_err();
        assert!(errors.iter().any(|e| e.contains("model")));
    }

    #[test]
    fn test_validate_model_format_valid() {
        let config = Config {
            model: Some("anthropic/claude-sonnet-4".to_string()),
            ..Default::default()
        };
        assert!(config.validate().is_ok());
    }

    #[test]
    fn test_validate_medium_model_format() {
        let config = Config {
            medium_model: Some("just-model".to_string()),
            ..Default::default()
        };
        let errors = config.validate().unwrap_err();
        assert!(errors.iter().any(|e| e.contains("medium_model")));
    }

    #[test]
    fn test_validate_medium_model_format_valid() {
        let config = Config {
            medium_model: Some("anthropic/claude-sonnet-4".to_string()),
            ..Default::default()
        };
        assert!(config.validate().is_ok());
    }

    #[test]
    fn test_validate_agent_mode() {
        let mut agents = HashMap::new();
        agents.insert(
            "test".to_string(),
            crate::schema::AgentConfig {
                mode: Some("invalid_mode".to_string()),
                ..Default::default()
            },
        );
        let config = Config {
            agent: Some(agents),
            ..Default::default()
        };
        let errors = config.validate().unwrap_err();
        assert!(errors.iter().any(|e| e.contains("mode")));
    }

    #[test]
    fn test_validate_agent_mode_valid() {
        let mut agents = HashMap::new();
        agents.insert(
            "test".to_string(),
            crate::schema::AgentConfig {
                mode: Some("primary".to_string()),
                ..Default::default()
            },
        );
        let config = Config {
            agent: Some(agents),
            ..Default::default()
        };
        assert!(config.validate().is_ok());
    }

    #[test]
    fn test_validate_empty_config() {
        let config = Config::default();
        assert!(config.validate().is_ok());
    }

    #[test]
    fn config_discovery_prefers_supported_candidates() {
        let project_dir = tempfile::tempdir().unwrap();
        let config_dir = project_dir.path().join(".codegg");
        std::fs::create_dir_all(&config_dir).unwrap();
        let config_file = config_dir.join("codegg.json");
        std::fs::write(&config_file, "{}").unwrap();

        let found = find_project_config_from(project_dir.path());
        assert_eq!(found, Some(config_file));
        {
            let directory = tempfile::tempdir().expect("temporary project directory");
            let preferred_dir = directory.path().join(".codegg");
            let secondary_dir = directory.path().join("codegg");
            std::fs::create_dir_all(&preferred_dir).expect("create preferred config directory");
            std::fs::create_dir_all(&secondary_dir).expect("create secondary config directory");
            let json = preferred_dir.join("codegg.json");
            let yaml = preferred_dir.join("codegg.yaml");
            let secondary_jsonc = secondary_dir.join("codegg.jsonc");
            std::fs::write(&json, "{}").expect("write JSON candidate");
            std::fs::write(&yaml, "{}").expect("write YAML candidate");
            std::fs::write(&secondary_jsonc, "{}").expect("write lower-priority candidate");

            let selected =
                find_project_config_from(directory.path()).expect("project config found");
            assert_eq!(
                selected, json,
                "existing JSON keeps precedence over newly supported YAML"
            );
            let warning = config_candidate_warning(&selected, &yaml);
            assert!(
                warning.contains("codegg.yaml"),
                "ignored sibling is named: {warning}"
            );

            let yaml_only = tempfile::tempdir().expect("create isolated YAML-only project");
            let yml = yaml_only.path().join(".codegg/codegg.yml");
            std::fs::create_dir_all(yml.parent().expect("YAML config parent"))
                .expect("create YAML config directory");
            std::fs::write(&yml, "version: \"1\"\n").expect("write .yml candidate");
            assert_eq!(find_project_config_from(yaml_only.path()), Some(yml));
        }
        {
            let directory = tempfile::tempdir().expect("temporary config directory");
            for name in LAYER_CONFIG_FILE_NAMES {
                std::fs::write(directory.path().join(name), "{}").expect("write candidate");
            }
            let candidates = LAYER_CONFIG_FILE_NAMES
                .into_iter()
                .map(|name| directory.path().join(name));
            let (selected, ignored) = select_existing_config_candidate(candidates);
            assert_eq!(selected, Some(directory.path().join("codegg.jsonc")));
            assert_eq!(
                ignored.len(),
                4,
                "remaining candidates are reported as ignored"
            );
        }
    }

    #[test]
    fn global_config_path_defaults_to_jsonc_and_preserves_existing_yaml() {
        let _lock = crate::ENV_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let sandbox = tempfile::tempdir().expect("temporary config sandbox");
        let home = sandbox.path().join("home");
        let config_home = sandbox.path().join("config");
        std::fs::create_dir_all(&home).expect("isolated home directory");
        let saved = [
            ("HOME", std::env::var_os("HOME")),
            ("XDG_CONFIG_HOME", std::env::var_os("XDG_CONFIG_HOME")),
            ("APPDATA", std::env::var_os("APPDATA")),
        ];
        std::env::set_var("HOME", &home);
        std::env::set_var("XDG_CONFIG_HOME", &config_home);
        std::env::set_var("APPDATA", &config_home);

        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let config_dir = dirs::config_dir()
                .expect("isolated config directory")
                .join("codegg");
            let fresh = config_dir.join("codegg.jsonc");
            assert_eq!(global_config_path(), Some(fresh.clone()));
            assert!(!fresh.exists(), "fresh profile has no existing candidate");

            std::fs::create_dir_all(&config_dir).expect("global config directory");
            let yaml = config_dir.join("codegg.yaml");
            std::fs::write(&yaml, "version: 1\n").expect("existing YAML config");
            assert_eq!(global_config_path(), Some(yaml));
        }));

        for (name, value) in saved {
            match value {
                Some(value) => std::env::set_var(name, value),
                None => std::env::remove_var(name),
            }
        }
        outcome.expect("global config selection stays isolated");
    }

    #[test]
    fn test_find_project_config_walks_up() {
        let project_dir = tempfile::tempdir().unwrap();
        let config_dir = project_dir.path().join(".codegg");
        let nested = project_dir.path().join("subdir").join("deep");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::create_dir_all(&config_dir).unwrap();
        let config_file = config_dir.join("codegg.json");
        std::fs::write(&config_file, "{}").unwrap();

        let found = find_project_config_from(&nested);
        assert_eq!(found, Some(config_file));
    }

    #[test]
    fn test_merge_configs_empty() {
        let merged = merge_configs(&[]);
        assert_eq!(merged, Config::default());
    }

    #[test]
    fn test_merge_configs_single() {
        let c = Config {
            log_level: Some("info".to_string()),
            model: Some("provider/model".to_string()),
            ..Default::default()
        };
        let merged = merge_configs(&[c]);
        assert_eq!(merged.log_level, Some("info".to_string()));
        assert_eq!(merged.model, Some("provider/model".to_string()));
    }

    #[test]
    fn test_merge_configs_instructions_concat() {
        let c1 = Config {
            instructions: Some(vec!["instr1".to_string()]),
            ..Default::default()
        };
        let c2 = Config {
            instructions: Some(vec!["instr2".to_string()]),
            ..Default::default()
        };
        let merged = merge_configs(&[c1, c2]);
        assert_eq!(
            merged.instructions,
            Some(vec!["instr1".to_string(), "instr2".to_string()])
        );
    }

    #[test]
    fn test_merge_configs_merges_newly_covered_fields() {
        let mut templates = HashMap::new();
        templates.insert(
            "default".to_string(),
            crate::schema::SessionTemplate {
                name: "Default".to_string(),
                ..Default::default()
            },
        );
        let mut keybinds = HashMap::new();
        keybinds.insert("send".to_string(), "enter".to_string());

        let c1 = Config {
            medium_model: Some("provider/medium".to_string()),
            auto_route_models: Some(true),
            execution: Some(crate::schema::ExecutionConfig {
                max_turns: Some(5),
                max_tokens: Some(200_000),
                ..Default::default()
            }),
            subagent: Some(crate::schema::SubagentConfig {
                max_concurrent: Some(7),
                max_depth: Some(3),
                ..Default::default()
            }),
            templates: Some(templates),
            snapshot_config: Some(crate::schema::SnapshotConfig {
                max_files: 123,
                max_file_bytes: 456,
                max_total_bytes: 789,
            }),
            lsp_process_admission: Some(crate::schema::LspProcessAdmissionConfig {
                max_concurrent_starts: 2,
                max_admitted_starts: 8,
                max_live_servers: None,
            }),
            keybinds: Some(keybinds),
            vim_mode: Some(true),
            hooks: Some(vec![crate::schema::HookConfigEntry::default()]),
            notifications: Some(crate::schema::NotificationConfig {
                enabled: Some(true),
                on_task_complete: Some(true),
                on_error: Some(false),
                audio: None,
                quiet_hours: None,
                cross_session: None,
            }),
            catalog: Some(crate::schema::CatalogConfig {
                enabled: Some(true),
                deferred_tools: Some(vec!["webfetch".to_string()]),
                search_max_results: Some(25),
            }),
            ..Default::default()
        };

        let merged = merge_configs(&[c1]);
        assert_eq!(merged.medium_model, Some("provider/medium".to_string()));
        assert_eq!(merged.auto_route_models, Some(true));
        assert_eq!(merged.execution.as_ref().and_then(|e| e.max_turns), Some(5));
        assert_eq!(
            merged.execution.as_ref().and_then(|e| e.max_tokens),
            Some(200_000)
        );
        assert_eq!(
            merged.subagent.as_ref().and_then(|s| s.max_concurrent),
            Some(7)
        );
        assert!(merged
            .templates
            .as_ref()
            .is_some_and(|templates| templates.contains_key("default")));
        assert_eq!(
            merged.snapshot_config.as_ref().map(|s| s.max_total_bytes),
            Some(789)
        );
        assert_eq!(
            merged.lsp_process_admission.as_ref().map(|admission| (
                admission.max_concurrent_starts,
                admission.max_admitted_starts
            )),
            Some((2, 8))
        );
        assert_eq!(
            merged
                .keybinds
                .as_ref()
                .and_then(|k| k.get("send"))
                .map(String::as_str),
            Some("enter")
        );
        assert_eq!(merged.vim_mode, Some(true));
        assert_eq!(merged.hooks.as_ref().map(Vec::len), Some(1));
        assert_eq!(
            merged.notifications.as_ref().and_then(|n| n.enabled),
            Some(true)
        );
        assert_eq!(
            merged.catalog.as_ref().and_then(|c| c.search_max_results),
            Some(25)
        );
    }

    #[test]
    fn test_merge_configs_merges_provider_configs_field_by_field() {
        let mut providers1 = HashMap::new();
        providers1.insert(
            "openai".to_string(),
            crate::schema::ProviderConfig {
                api_key: Some("key1".to_string()),
                base_url: Some("https://api.openai.com".to_string()),
                ..Default::default()
            },
        );
        let c1 = Config {
            provider: Some(providers1),
            ..Default::default()
        };

        let mut providers2 = HashMap::new();
        providers2.insert(
            "openai".to_string(),
            crate::schema::ProviderConfig {
                api_key: Some("key2".to_string()),
                timeout: Some(crate::schema::ProviderTimeout::Ms(5000)),
                ..Default::default()
            },
        );
        let c2 = Config {
            provider: Some(providers2),
            ..Default::default()
        };

        let merged = merge_configs(&[c1, c2]);
        let providers = merged.provider.unwrap();
        let openai = providers.get("openai").unwrap();
        assert_eq!(openai.api_key.as_deref(), Some("key2"));
        assert_eq!(openai.base_url.as_deref(), Some("https://api.openai.com"));
        assert!(matches!(
            openai.timeout,
            Some(crate::schema::ProviderTimeout::Ms(5000))
        ));
    }

    /// Every section a user can write must survive a merge. This used to need
    /// two layers to fail; `merge_configs` is the only path from file to
    /// `Config`, so a section with no arm is discarded even for a single
    /// layer and the setting silently does nothing.
    #[test]
    fn test_merge_configs_preserves_single_layer_sections() {
        let raw = r#"{
            "approval_reviewer": { "model": "fixture/reviewer" },
            "advisor": { "model": "fixture/advisor", "deadline_ms": 120000 },
            "daemon": { "enabled": true },
            "scheduler": { "enabled": true },
            "tool_deferral": { "defer_loading": true },
            "security": { "enabled": true },
            "research": { "search_provider": { "backend": "fixture" } },
            "tool_backends": { "lsp": { "backend": "native" } },
            "human_shell": { "enabled": true },
            "shell": {
                "output": { "retain_raw": false },
                "windows_shell": "cmd"
            },
            "deterministic_tools": { "enabled": true },
            "preflight": { "enabled": false },
            "command_intent": { "route_safe_commands": true },
            "provider_connections": { "background_refresh": true }
        }"#;
        let parsed = parse_config(raw, Path::new("fixture.jsonc")).expect("parses");

        let merged = merge_configs(&[parsed]);

        assert_eq!(
            merged
                .approval_reviewer
                .as_ref()
                .and_then(|c| c.model.as_deref()),
            Some("fixture/reviewer")
        );
        assert_eq!(
            merged.advisor.as_ref().and_then(|c| c.model.as_deref()),
            Some("fixture/advisor")
        );
        assert_eq!(merged.daemon.as_ref().and_then(|c| c.enabled), Some(true));
        assert_eq!(
            merged.scheduler.as_ref().and_then(|c| c.enabled),
            Some(true)
        );
        assert_eq!(
            merged.tool_deferral.as_ref().and_then(|c| c.defer_loading),
            Some(true)
        );
        assert!(merged.security.as_ref().expect("security survives").enabled);
        assert!(merged.research.is_some());
        assert!(merged.tool_backends.is_some());
        assert_eq!(
            merged.human_shell.as_ref().and_then(|c| c.enabled),
            Some(true)
        );
        assert_eq!(
            merged.shell.as_ref().and_then(|shell| shell.windows_shell),
            Some(crate::schema::WindowsShellKind::Cmd)
        );
        assert!(
            merged
                .deterministic_tools
                .as_ref()
                .expect("deterministic_tools survives")
                .enabled
        );
        assert_eq!(
            merged.preflight.as_ref().and_then(|c| c.enabled),
            Some(false)
        );
        assert_eq!(
            merged
                .command_intent
                .as_ref()
                .and_then(|c| c.route_safe_commands),
            Some(true)
        );
        assert!(
            merged
                .provider_connections
                .as_ref()
                .expect("provider_connections survives")
                .background_refresh
        );
    }

    /// All-`Option` sections combine key-by-key across layers, so a later
    /// layer can override one key without restating the rest of the block.
    #[test]
    fn test_merge_configs_combines_optional_sections_field_by_field() {
        let base = Config {
            daemon: Some(crate::schema::DaemonConfig {
                enabled: Some(true),
                startup_timeout_ms: Some(1_500),
                ..Default::default()
            }),
            human_shell: Some(crate::schema::HumanShellConfig {
                max_history_entries: Some(42),
                ..Default::default()
            }),
            shell: Some(crate::schema::ShellConfig {
                output: Some(crate::schema::ShellOutputConfig::default()),
                windows_shell: Some(crate::schema::WindowsShellKind::Cmd),
            }),
            ..Default::default()
        };
        let overlay = Config {
            daemon: Some(crate::schema::DaemonConfig {
                startup_timeout_ms: Some(9_000),
                ..Default::default()
            }),
            human_shell: Some(crate::schema::HumanShellConfig {
                enabled: Some(false),
                ..Default::default()
            }),
            shell: Some(crate::schema::ShellConfig {
                windows_shell: Some(crate::schema::WindowsShellKind::GitBash),
                ..Default::default()
            }),
            ..Default::default()
        };

        let merged = merge_configs(&[base, overlay]);

        let daemon = merged.daemon.expect("daemon section");
        assert_eq!(daemon.enabled, Some(true), "unset key survives from base");
        assert_eq!(daemon.startup_timeout_ms, Some(9_000), "later layer wins");

        let human_shell = merged.human_shell.expect("human_shell section");
        assert_eq!(human_shell.enabled, Some(false));
        assert_eq!(human_shell.max_history_entries, Some(42));

        let shell = merged.shell.expect("shell section");
        assert_eq!(
            shell.windows_shell,
            Some(crate::schema::WindowsShellKind::GitBash)
        );
        assert!(shell.output.is_some(), "unset output survives from base");
        {
            let lower: Config = serde_json::from_str(
            r#"{"connections":{"work":{"provider_kind":"anthropic","display_name":"Old name","endpoint":"https://example.invalid"}}}"#,
        )
        .expect("lower declaration parses");
            let higher: Config = serde_json::from_str(
            r#"{"connections":{"work":{"display_name":"New name"},"local":{"provider_kind":"local"}}}"#,
        )
        .expect("higher declarations parse");

            let merged = merge_configs(&[lower, higher]);
            let connections = merged
                .connections
                .expect("connection declarations survive merging");
            let work = connections.get("work").expect("same id is merged");
            assert_eq!(work.provider_kind.as_deref(), Some("anthropic"));
            assert_eq!(work.display_name.as_deref(), Some("New name"));
            assert_eq!(work.endpoint.as_deref(), Some("https://example.invalid"));
            assert!(
                connections.contains_key("local"),
                "later layer adds a connection id"
            );
        }
    }

    /// Default-backed sections replace wholesale, except the new presence-
    /// aware critical command denial gate, whose explicit value survives a
    /// higher-priority partial security section.
    #[test]
    fn test_merge_configs_replaces_default_backed_sections_whole() {
        let base = Config {
            security: Some(crate::schema::SecurityConfig {
                enabled: true,
                gates: crate::schema::SecurityGateConfig {
                    deny_critical_commands: Some(true),
                    ..Default::default()
                },
                ..Default::default()
            }),
            deterministic_tools: Some(crate::schema::DeterministicToolsConfig {
                enabled: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        let overlay = Config {
            security: Some(crate::schema::SecurityConfig {
                enabled: false,
                ..Default::default()
            }),
            deterministic_tools: Some(crate::schema::DeterministicToolsConfig {
                enabled: false,
                ..Default::default()
            }),
            ..Default::default()
        };

        let merged = merge_configs(&[base, overlay]);

        assert!(!merged.security.as_ref().expect("security section").enabled);
        assert_eq!(
            merged
                .security
                .as_ref()
                .expect("security section")
                .gates
                .deny_critical_commands,
            Some(true),
            "a partial higher-priority section must not erase explicit strict denial"
        );
        let explicit_override = Config {
            security: Some(crate::schema::SecurityConfig {
                gates: crate::schema::SecurityGateConfig {
                    deny_critical_commands: Some(false),
                    ..Default::default()
                },
                ..Default::default()
            }),
            ..Default::default()
        };
        let merged_with_explicit_override = merge_configs(&[
            Config {
                security: Some(crate::schema::SecurityConfig {
                    gates: crate::schema::SecurityGateConfig {
                        deny_critical_commands: Some(true),
                        ..Default::default()
                    },
                    ..Default::default()
                }),
                ..Default::default()
            },
            explicit_override,
        ]);
        assert_eq!(
            merged_with_explicit_override
                .security
                .unwrap()
                .gates
                .deny_critical_commands,
            Some(false),
            "an explicit higher-priority false must override the lower setting"
        );
        assert!(
            !merged
                .deterministic_tools
                .expect("deterministic_tools section")
                .enabled
        );
    }

    #[test]
    fn test_merge_configs_replaces_statusline_whole() {
        let lower = Config {
            statusline: Some(crate::schema::StatusLineConfig {
                segments: Some(vec!["agent".to_string(), "tokens".to_string()]),
            }),
            ..Default::default()
        };
        let higher = Config {
            statusline: Some(crate::schema::StatusLineConfig { segments: None }),
            ..Default::default()
        };

        let merged = merge_configs(&[lower, higher]);

        assert_eq!(
            merged.statusline.expect("statusline section").segments,
            None,
            "a present higher-priority statusline section replaces the selection wholesale"
        );
    }

    #[test]
    fn test_merge_configs_replaces_session_panel_sections_whole() {
        let lower = Config {
            session_panel: Some(crate::schema::SessionPanelConfig {
                sections: Some(vec!["vitals".to_string(), "session".to_string()]),
            }),
            ..Default::default()
        };
        let higher = Config {
            session_panel: Some(crate::schema::SessionPanelConfig {
                sections: Some(vec!["vitals".to_string(), "todos".to_string()]),
            }),
            ..Default::default()
        };

        let merged = merge_configs(&[lower, higher]);

        assert_eq!(
            merged
                .session_panel
                .expect("session_panel section")
                .sections,
            Some(vec!["vitals".to_string(), "todos".to_string()]),
            "a later layer replaces the ordered selection instead of extending it"
        );
    }

    /// A config file written before `ProviderConfig.chunk_timeout` was
    /// retired must keep working. The key becomes inert, not an error: the
    /// file still parses, and it produces the same effective configuration as
    /// a file that never carried the key.
    #[test]
    fn retired_chunk_timeout_key_is_inert_when_loaded() {
        const WITH_KEY: &str = r#"{
            "provider": {
                "retirement_demo": {
                    "base_url": "https://example.invalid/v1",
                    "chunk_timeout": 30
                }
            }
        }"#;
        const WITHOUT_KEY: &str = r#"{
            "provider": {
                "retirement_demo": {
                    "base_url": "https://example.invalid/v1"
                }
            }
        }"#;

        let dir = tempfile::tempdir().expect("temp config dir");
        let with_key = dir.path().join("with-key.jsonc");
        let without_key = dir.path().join("without-key.jsonc");
        std::fs::write(&with_key, WITH_KEY).expect("write key-bearing config");
        std::fs::write(&without_key, WITHOUT_KEY).expect("write key-free config");

        // The retired key must not be an error: the file still parses.
        let layer_with = load_config(&with_key).expect("key-bearing config file still parses");
        let layer_without = load_config(&without_key).expect("key-free config file still parses");

        // ...and it must not change anything: the effective configuration is
        // the one the file would have produced without the key.
        let effective_with = merge_configs(&[layer_with]);
        let effective_without = merge_configs(&[layer_without]);
        assert_eq!(
            effective_with, effective_without,
            "the retired `chunk_timeout` key must be ignored, not carried into the schema"
        );

        // The rest of the file must still load, so the equality above is a
        // real comparison and not two empty configurations.
        let provider = effective_with
            .provider
            .as_ref()
            .and_then(|providers| providers.get("retirement_demo"))
            .expect("the provider section must survive the load");
        assert_eq!(
            provider.base_url.as_deref(),
            Some("https://example.invalid/v1"),
            "the rest of the provider config must still load"
        );
    }
}
