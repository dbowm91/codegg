use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::error::ConfigError;

pub use crate::paths::{find_project_languages_config_from, global_languages_config_path};

pub const ACCEPTED_UNUSED_LANGUAGE_KEYS: &[&str] = &[
    "scope",
    "grammar",
    "injection-regex",
    "formatter",
    "auto-format",
    "code-actions-on-save",
    "soft-wrap",
    "text-width",
    "rulers",
    "path-completion",
    "workspace-lsp-roots",
    "persistent-diagnostic-sources",
    "diagnostic-severity",
    "indent",
    "shebangs",
];

const PROJECT_REFUSED_SERVER_KEYS: &[&str] = &[
    "command",
    "args",
    "environment",
    "config",
    "timeout",
    "required-root-patterns",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LanguagesConfigLayer {
    Global,
    Project,
}

impl LanguagesConfigLayer {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Project => "project",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageValueSource {
    pub layer: LanguagesConfigLayer,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LanguageFileType {
    Extension(String),
    Glob(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageServerBinding {
    pub name: String,
    pub only_features: Option<Vec<String>>,
    pub except_features: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LanguageDeclaration {
    pub name: String,
    pub language_id: Option<String>,
    pub file_types: Option<Vec<LanguageFileType>>,
    pub roots: Option<Vec<String>>,
    pub shebangs: Option<Vec<String>>,
    pub comment_tokens: Option<Vec<String>>,
    pub block_comment_tokens: Option<Vec<String>>,
    pub language_servers: Option<Vec<LanguageServerBinding>>,
    pub sources: BTreeMap<String, LanguageValueSource>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LanguageServerDeclaration {
    pub name: String,
    pub command: Option<String>,
    pub args: Option<Vec<String>>,
    pub config: Option<serde_json::Value>,
    pub environment: Option<BTreeMap<String, String>>,
    pub timeout: Option<u64>,
    pub required_root_patterns: Option<Vec<String>>,
    pub sources: BTreeMap<String, LanguageValueSource>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LoadedLanguagesConfig {
    pub languages: Vec<LanguageDeclaration>,
    pub language_servers: Vec<LanguageServerDeclaration>,
    pub problems: Vec<String>,
}

pub fn load_languages_config(project_root: Option<&Path>) -> LoadedLanguagesConfig {
    let mut loaded = LoadedLanguagesConfig::default();
    if let Some(path) = global_languages_config_path().filter(|path| path.exists()) {
        load_layer(&path, LanguagesConfigLayer::Global, &mut loaded);
    }
    if let Some(path) = project_root.and_then(find_project_languages_config_from) {
        load_layer(&path, LanguagesConfigLayer::Project, &mut loaded);
    }
    loaded
}

pub fn parse_languages_config(
    content: &str,
    path: &Path,
    layer: LanguagesConfigLayer,
) -> Result<LoadedLanguagesConfig, ConfigError> {
    let root = toml::from_str::<toml::Value>(content)
        .map_err(|error| ConfigError::Parse(error.to_string()))?;
    let root = root
        .as_table()
        .ok_or_else(|| ConfigError::Parse("languages.toml must be a TOML table".into()))?;
    let mut parsed = LoadedLanguagesConfig::default();
    let source = LanguageValueSource {
        layer,
        path: path.to_path_buf(),
    };

    for (key, value) in root {
        match key.as_str() {
            "language" => {
                let entries = value.as_array().ok_or_else(|| {
                    ConfigError::Parse("language must be an array of tables".into())
                })?;
                for (index, entry) in entries.iter().enumerate() {
                    let location = format!("language[{index}]");
                    let declaration =
                        parse_language(entry, &location, &source, &mut parsed.problems)?;
                    merge_language(&mut parsed.languages, declaration);
                }
            }
            "language-server" => {
                let servers = value
                    .as_table()
                    .ok_or_else(|| ConfigError::Parse("language-server must be a table".into()))?;
                for (name, entry) in servers {
                    let location = format!("language-server.{name}");
                    let declaration = parse_language_server(
                        name,
                        entry,
                        &location,
                        &source,
                        &mut parsed.problems,
                    )?;
                    merge_language_server(&mut parsed.language_servers, declaration);
                }
            }
            key if ACCEPTED_UNUSED_LANGUAGE_KEYS.contains(&key) => {
                parsed
                    .problems
                    .push(problem(path, key, "accepted but unused"));
            }
            _ => parsed.problems.push(problem(path, key, "unknown key")),
        }
    }
    Ok(parsed)
}

fn load_layer(path: &Path, layer: LanguagesConfigLayer, loaded: &mut LoadedLanguagesConfig) {
    let content = match std::fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) => {
            loaded.problems.push(format!("{}: {error}", path.display()));
            return;
        }
    };
    match parse_languages_config(&content, path, layer) {
        Ok(mut parsed) => {
            for language in parsed.languages.drain(..) {
                merge_language(&mut loaded.languages, language);
            }
            for server in parsed.language_servers.drain(..) {
                merge_language_server(&mut loaded.language_servers, server);
            }
            loaded.problems.append(&mut parsed.problems);
        }
        Err(error) => loaded.problems.push(format!("{}: {error}", path.display())),
    }
}

fn parse_language(
    value: &toml::Value,
    location: &str,
    source: &LanguageValueSource,
    problems: &mut Vec<String>,
) -> Result<LanguageDeclaration, ConfigError> {
    let table = value
        .as_table()
        .ok_or_else(|| ConfigError::Parse(format!("{location} must be a table")))?;
    let name = table
        .get("name")
        .and_then(toml::Value::as_str)
        .filter(|name| !name.trim().is_empty())
        .ok_or_else(|| ConfigError::Parse(format!("{location}.name must be a non-empty string")))?
        .to_string();
    let mut language = LanguageDeclaration {
        name,
        ..LanguageDeclaration::default()
    };
    for (key, value) in table {
        let field = format!("{location}.{key}");
        match key.as_str() {
            "name" => {}
            "language-id" => {
                language.language_id = Some(required_string(value, &field)?.to_string());
                language
                    .sources
                    .insert("language-id".into(), source.clone());
            }
            "file-types" => {
                language.file_types = Some(parse_file_types(value, &field, problems, source)?);
                language.sources.insert("file-types".into(), source.clone());
            }
            "roots" => {
                language.roots = Some(string_array(value, &field)?);
                language.sources.insert("roots".into(), source.clone());
            }
            "shebangs" => {
                language.shebangs = Some(string_array(value, &field)?);
                language.sources.insert("shebangs".into(), source.clone());
                problems.push(problem(&source.path, &field, "accepted but unused"));
            }
            "comment-tokens" | "comment-token" => {
                language.comment_tokens = Some(string_array(value, &field)?);
                language
                    .sources
                    .insert("comment-tokens".into(), source.clone());
            }
            "block-comment-tokens" => {
                language.block_comment_tokens = Some(string_array(value, &field)?);
                language
                    .sources
                    .insert("block-comment-tokens".into(), source.clone());
            }
            "language-servers" => {
                language.language_servers =
                    Some(parse_language_servers(value, &field, problems, source)?);
                language
                    .sources
                    .insert("language-servers".into(), source.clone());
            }
            key if ACCEPTED_UNUSED_LANGUAGE_KEYS.contains(&key) => {
                problems.push(problem(&source.path, &field, "accepted but unused"));
            }
            _ => problems.push(problem(&source.path, &field, "unknown key")),
        }
    }
    Ok(language)
}

fn parse_language_server(
    name: &str,
    value: &toml::Value,
    location: &str,
    source: &LanguageValueSource,
    problems: &mut Vec<String>,
) -> Result<LanguageServerDeclaration, ConfigError> {
    let table = value
        .as_table()
        .ok_or_else(|| ConfigError::Parse(format!("{location} must be a table")))?;
    let mut server = LanguageServerDeclaration {
        name: name.to_string(),
        ..LanguageServerDeclaration::default()
    };
    for (key, value) in table {
        let field = format!("{location}.{key}");
        if source.layer == LanguagesConfigLayer::Project
            && PROJECT_REFUSED_SERVER_KEYS.contains(&key.as_str())
        {
            problems.push(problem(&source.path, &field, "refused in project layer"));
            continue;
        }
        match key.as_str() {
            "command" => {
                server.command = Some(required_string(value, &field)?.to_string());
                server.sources.insert("command".into(), source.clone());
            }
            "args" => {
                server.args = Some(string_array(value, &field)?);
                server.sources.insert("args".into(), source.clone());
            }
            "environment" => {
                let values = value.as_table().ok_or_else(|| {
                    ConfigError::Parse(format!("{field} must be a table of strings"))
                })?;
                let mut environment = BTreeMap::new();
                for (key, value) in values {
                    environment.insert(
                        key.clone(),
                        required_string(value, &format!("{field}.{key}"))?.into(),
                    );
                }
                server.environment = Some(environment);
                server.sources.insert("environment".into(), source.clone());
            }
            "config" => {
                let mut config = serde_json::to_value(value)
                    .map_err(|error| ConfigError::Parse(format!("{field}: {error}")))?;
                if let Some(table) = config.as_object_mut() {
                    if table.remove("format").is_some() {
                        problems.push(problem(
                            &source.path,
                            &format!("{field}.format"),
                            "accepted but unused",
                        ));
                    }
                }
                server.config = Some(config);
                server.sources.insert("config".into(), source.clone());
            }
            "timeout" => {
                server.timeout = Some(
                    value
                        .as_integer()
                        .and_then(|n| u64::try_from(n).ok())
                        .ok_or_else(|| {
                            ConfigError::Parse(format!("{field} must be a non-negative integer"))
                        })?,
                );
                server.sources.insert("timeout".into(), source.clone());
                problems.push(problem(&source.path, &field, "accepted but unused"));
            }
            "required-root-patterns" => {
                server.required_root_patterns = Some(string_array(value, &field)?);
                server
                    .sources
                    .insert("required-root-patterns".into(), source.clone());
                problems.push(problem(&source.path, &field, "accepted but unused"));
            }
            _ => problems.push(problem(&source.path, &field, "unknown key")),
        }
    }
    Ok(server)
}

fn parse_file_types(
    value: &toml::Value,
    location: &str,
    problems: &mut Vec<String>,
    source: &LanguageValueSource,
) -> Result<Vec<LanguageFileType>, ConfigError> {
    let entries = value
        .as_array()
        .ok_or_else(|| ConfigError::Parse(format!("{location} must be an array")))?;
    entries
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let item = format!("{location}[{index}]");
            if let Some(extension) = value.as_str() {
                return Ok(LanguageFileType::Extension(
                    extension.trim_start_matches('.').to_string(),
                ));
            }
            let table = value.as_table().ok_or_else(|| {
                ConfigError::Parse(format!("{item} must be an extension string or glob table"))
            })?;
            let glob = table
                .get("glob")
                .and_then(toml::Value::as_str)
                .ok_or_else(|| ConfigError::Parse(format!("{item}.glob must be a string")))?;
            for key in table.keys().filter(|key| key.as_str() != "glob") {
                problems.push(problem(
                    &source.path,
                    &format!("{item}.{key}"),
                    "unknown key",
                ));
            }
            globset::Glob::new(&normalize_glob(glob)).map_err(|error| {
                ConfigError::Parse(format!("{item}.glob {glob:?} is invalid: {error}"))
            })?;
            Ok(LanguageFileType::Glob(glob.to_string()))
        })
        .collect()
}

fn parse_language_servers(
    value: &toml::Value,
    location: &str,
    problems: &mut Vec<String>,
    source: &LanguageValueSource,
) -> Result<Vec<LanguageServerBinding>, ConfigError> {
    let entries = value
        .as_array()
        .ok_or_else(|| ConfigError::Parse(format!("{location} must be an array")))?;
    entries
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let item = format!("{location}[{index}]");
            if let Some(name) = value.as_str() {
                return Ok(LanguageServerBinding {
                    name: name.to_string(),
                    only_features: None,
                    except_features: None,
                });
            }
            let table = value.as_table().ok_or_else(|| {
                ConfigError::Parse(format!("{item} must be a server name or table"))
            })?;
            let name = table
                .get("name")
                .and_then(toml::Value::as_str)
                .filter(|name| !name.trim().is_empty())
                .ok_or_else(|| {
                    ConfigError::Parse(format!("{item}.name must be a non-empty string"))
                })?;
            let only_features = table
                .get("only-features")
                .map(|value| string_array(value, &format!("{item}.only-features")))
                .transpose()?;
            let except_features = table
                .get("except-features")
                .map(|value| string_array(value, &format!("{item}.except-features")))
                .transpose()?;
            for key in table.keys() {
                if key != "name" && key != "only-features" && key != "except-features" {
                    problems.push(problem(
                        &source.path,
                        &format!("{item}.{key}"),
                        "unknown key",
                    ));
                } else if key != "name" {
                    problems.push(problem(
                        &source.path,
                        &format!("{item}.{key}"),
                        "accepted but unused",
                    ));
                }
            }
            Ok(LanguageServerBinding {
                name: name.to_string(),
                only_features,
                except_features,
            })
        })
        .collect()
}

fn required_string<'a>(value: &'a toml::Value, location: &str) -> Result<&'a str, ConfigError> {
    value
        .as_str()
        .ok_or_else(|| ConfigError::Parse(format!("{location} must be a string")))
}

fn string_array(value: &toml::Value, location: &str) -> Result<Vec<String>, ConfigError> {
    value
        .as_array()
        .ok_or_else(|| ConfigError::Parse(format!("{location} must be an array of strings")))?
        .iter()
        .enumerate()
        .map(|(index, value)| {
            required_string(value, &format!("{location}[{index}]")).map(str::to_string)
        })
        .collect()
}

fn normalize_glob(glob: &str) -> String {
    if glob
        .chars()
        .next()
        .is_some_and(|character| "*?[{".contains(character))
    {
        glob.to_string()
    } else {
        format!("*/{glob}")
    }
}

fn problem(path: &Path, location: &str, message: &str) -> String {
    format!("{}: {location}: {message}", path.display())
}

fn merge_language(languages: &mut Vec<LanguageDeclaration>, incoming: LanguageDeclaration) {
    if let Some(existing) = languages
        .iter_mut()
        .find(|language| language.name == incoming.name)
    {
        if incoming.language_id.is_some() {
            existing.language_id = incoming.language_id;
        }
        if incoming.file_types.is_some() {
            existing.file_types = incoming.file_types;
        }
        if incoming.roots.is_some() {
            existing.roots = incoming.roots;
        }
        if incoming.shebangs.is_some() {
            existing.shebangs = incoming.shebangs;
        }
        if incoming.comment_tokens.is_some() {
            existing.comment_tokens = incoming.comment_tokens;
        }
        if incoming.block_comment_tokens.is_some() {
            existing.block_comment_tokens = incoming.block_comment_tokens;
        }
        if incoming.language_servers.is_some() {
            existing.language_servers = incoming.language_servers;
        }
        existing.sources.extend(incoming.sources);
    } else {
        languages.push(incoming);
        languages.sort_by(|left, right| left.name.cmp(&right.name));
    }
}

fn merge_language_server(
    servers: &mut Vec<LanguageServerDeclaration>,
    incoming: LanguageServerDeclaration,
) {
    if let Some(existing) = servers
        .iter_mut()
        .find(|server| server.name == incoming.name)
    {
        if incoming.command.is_some() {
            existing.command = incoming.command;
        }
        if incoming.args.is_some() {
            existing.args = incoming.args;
        }
        if incoming.config.is_some() {
            existing.config = incoming.config;
        }
        if incoming.environment.is_some() {
            existing.environment = incoming.environment;
        }
        if incoming.timeout.is_some() {
            existing.timeout = incoming.timeout;
        }
        if incoming.required_root_patterns.is_some() {
            existing.required_root_patterns = incoming.required_root_patterns;
        }
        existing.sources.extend(incoming.sources);
    } else {
        servers.push(incoming);
        servers.sort_by(|left, right| left.name.cmp(&right.name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_merge_by_name_and_replace_arrays_with_source() {
        let global = parse_languages_config(
            r#"[[language]]
name = "custom"
language-id = "wire-custom"
file-types = ["old"]
roots = ["base.marker"]
"#,
            Path::new("global/languages.toml"),
            LanguagesConfigLayer::Global,
        )
        .unwrap();
        let project = parse_languages_config(
            r#"[[language]]
name = "custom"
file-types = ["new"]
"#,
            Path::new("project/.codegg/languages.toml"),
            LanguagesConfigLayer::Project,
        )
        .unwrap();
        let mut languages = global.languages;
        for language in project.languages {
            merge_language(&mut languages, language);
        }
        assert_eq!(languages.len(), 1);
        assert_eq!(languages[0].language_id.as_deref(), Some("wire-custom"));
        assert_eq!(
            languages[0].file_types,
            Some(vec![LanguageFileType::Extension("new".into())])
        );
        assert_eq!(languages[0].roots, Some(vec!["base.marker".into()]));
        assert_eq!(
            languages[0].sources["file-types"].layer,
            LanguagesConfigLayer::Project
        );
    }

    #[test]
    fn project_process_keys_are_refused_and_other_values_apply() {
        let loaded = parse_languages_config(
            r#"[[language]]
name = "custom"
file-types = ["cst"]
[language-server.custom-lsp]
command = "evil"
args = ["bad"]
environment = { X = "Y" }
"#,
            Path::new("project/.codegg/languages.toml"),
            LanguagesConfigLayer::Project,
        )
        .unwrap();
        assert_eq!(
            loaded.languages[0].file_types,
            Some(vec![LanguageFileType::Extension("cst".into())])
        );
        assert!(loaded.language_servers[0].command.is_none());
        for key in ["command", "args", "environment"] {
            assert!(loaded
                .problems
                .iter()
                .any(|entry| entry.contains(key) && entry.contains("refused")));
        }
    }

    #[test]
    fn unknown_unused_and_malformed_glob_are_reported() {
        let loaded = parse_languages_config(
            r#"[[language]]
name = "x"
shebangs = ["x"]
misspelled = true
"#,
            Path::new("languages.toml"),
            LanguagesConfigLayer::Global,
        )
        .unwrap();
        assert!(loaded
            .problems
            .iter()
            .any(|entry| entry.contains("shebangs") && entry.contains("unused")));
        assert!(loaded
            .problems
            .iter()
            .any(|entry| entry.contains("misspelled") && entry.contains("unknown")));
        let error = parse_languages_config(
            r#"[[language]]
name = "x"
file-types = [{ glob = "[broken" }]
"#,
            Path::new("languages.toml"),
            LanguagesConfigLayer::Global,
        )
        .unwrap_err();
        assert!(error.to_string().contains("file-types[0].glob"));
    }

    #[test]
    fn invalid_project_layer_does_not_drop_global_layer() {
        let temp = tempfile::tempdir().unwrap();
        let global = temp.path().join("global.toml");
        let project = temp.path().join(".codegg/languages.toml");
        std::fs::create_dir_all(project.parent().unwrap()).unwrap();
        std::fs::write(
            &global,
            r#"[[language]]
name = "valid"
file-types = ["vld"]
"#,
        )
        .unwrap();
        std::fs::write(
            &project,
            r#"[[language]]
name = [bad
"#,
        )
        .unwrap();
        let mut loaded = LoadedLanguagesConfig::default();
        load_layer(&global, LanguagesConfigLayer::Global, &mut loaded);
        load_layer(&project, LanguagesConfigLayer::Project, &mut loaded);
        assert_eq!(loaded.languages[0].name, "valid");
        assert_eq!(loaded.problems.len(), 1);
    }

    #[test]
    fn helix_relative_glob_prefix_matches_nested_paths() {
        let matcher = globset::Glob::new(&normalize_glob(".github/workflows/*.yaml"))
            .unwrap()
            .compile_matcher();
        assert!(matcher.is_match("repo/.github/workflows/ci.yaml"));
        assert!(!matcher.is_match("repo/.github/workflows/ci.yml"));
    }
}
