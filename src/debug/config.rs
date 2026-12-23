use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use super::adapter::resolve_adapter;
use crate::protocol::debug::{
    DebugConfigurationDto, DebugLaunchKindDto, DebugProblemDto, MAX_DEBUG_CONFIGURATIONS,
};

const MAX_CONFIG_BYTES: usize = 256 * 1024;
const MAX_CONFIG_ENV: usize = 64;
const MAX_CONFIG_ARGS: usize = 128;
const MAX_CONFIG_STRING_BYTES: usize = 8192;

#[derive(Debug, Clone, Default)]
pub struct ProjectDebugConfig {
    pub configurations: Vec<DebugConfigurationDto>,
    pub problems: Vec<DebugProblemDto>,
}

pub fn load_project_configurations(workspace_root: &Path) -> ProjectDebugConfig {
    let root = match std::fs::canonicalize(workspace_root) {
        Ok(root) if root.is_dir() => root,
        _ => return with_problem(0, None, "workspace is unavailable"),
    };
    let path = root.join(".codegg").join("debug.json");
    let resolved = match std::fs::canonicalize(&path) {
        Ok(resolved) if resolved.starts_with(&root) && resolved.is_file() => resolved,
        Ok(_) => return with_problem(0, None, "debug configuration leaves the workspace"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return ProjectDebugConfig::default()
        }
        Err(_) => return with_problem(0, None, "debug configuration cannot be read"),
    };
    let file = match std::fs::File::open(resolved) {
        Ok(file) => file,
        Err(_) => return with_problem(0, None, "debug configuration cannot be read"),
    };
    let mut bytes = Vec::new();
    if file
        .take((MAX_CONFIG_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return with_problem(0, None, "debug configuration cannot be read");
    }
    if bytes.len() > MAX_CONFIG_BYTES {
        return with_problem(0, None, "debug configuration exceeds the size limit");
    }
    let value: Value = match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(_) => return with_problem(0, None, "debug configuration is not valid JSON"),
    };
    let Some(entries) = value.as_array() else {
        return with_problem(0, None, "debug configuration must be an array");
    };

    let mut result = ProjectDebugConfig::default();
    for (index, entry) in entries.iter().take(MAX_DEBUG_CONFIGURATIONS).enumerate() {
        let label = entry
            .get("label")
            .and_then(Value::as_str)
            .map(str::to_owned);
        match parse_entry(entry) {
            Ok(configuration) => result.configurations.push(configuration),
            Err(message) => result.problems.push(DebugProblemDto {
                index,
                label,
                message: message.into(),
            }),
        }
    }
    if entries.len() > MAX_DEBUG_CONFIGURATIONS {
        result.problems.push(DebugProblemDto {
            index: MAX_DEBUG_CONFIGURATIONS,
            label: None,
            message: "configuration count exceeds the limit".into(),
        });
    }
    result
}

fn with_problem(index: usize, label: Option<String>, message: &str) -> ProjectDebugConfig {
    ProjectDebugConfig {
        configurations: Vec::new(),
        problems: vec![DebugProblemDto {
            index,
            label,
            message: message.to_owned(),
        }],
    }
}

fn parse_entry(value: &Value) -> Result<DebugConfigurationDto, &'static str> {
    let Some(object) = value.as_object() else {
        return Err("configuration entry must be an object");
    };
    let allowed = [
        "label",
        "adapter",
        "request",
        "program",
        "args",
        "cwd",
        "env",
        "stopOnEntry",
        "port",
    ];
    for key in object.keys() {
        if key.to_ascii_lowercase().contains("command")
            || key.to_ascii_lowercase().contains("executable")
        {
            return Err("configuration cannot name an adapter command");
        }
        if !allowed.contains(&key.as_str()) {
            return Err("configuration contains an unsupported field");
        }
    }
    let mut configuration: DebugConfigurationDto = serde_json::from_value(value.clone())
        .map_err(|_| "configuration entry has invalid fields")?;
    configuration.label = configuration.label.trim().to_owned();
    if configuration.label.is_empty() || configuration.label.len() > 128 {
        return Err("configuration label is invalid");
    }
    if resolve_adapter(&configuration.adapter).is_none() {
        return Err("configuration adapter is not in the compiled registry");
    }
    if configuration.args.len() > MAX_CONFIG_ARGS
        || configuration
            .args
            .iter()
            .any(|arg| arg.len() > MAX_CONFIG_STRING_BYTES)
    {
        return Err("configuration arguments exceed the limit");
    }
    validate_environment(&configuration.env)?;
    if configuration.request == DebugLaunchKindDto::Launch {
        let program = configuration
            .program
            .as_deref()
            .ok_or("launch configuration needs a program")?;
        validate_relative_path(program).map_err(|_| "program must be workspace-relative")?;
    } else if configuration
        .program
        .as_deref()
        .is_some_and(|path| validate_relative_path(path).is_err())
    {
        return Err("program must be workspace-relative");
    }
    if configuration
        .cwd
        .as_deref()
        .is_some_and(|path| validate_relative_path(path).is_err())
    {
        return Err("cwd must be workspace-relative");
    }
    Ok(configuration)
}

pub(crate) fn validate_configuration(
    configuration: &DebugConfigurationDto,
) -> Result<(), &'static str> {
    let value = serde_json::to_value(configuration)
        .map_err(|_| "configuration entry has invalid fields")?;
    parse_entry(&value).map(|_| ())
}

pub(crate) fn validate_relative_path(raw: &str) -> Result<PathBuf, ()> {
    if raw.is_empty() || raw.len() > 4096 {
        return Err(());
    }
    let path = Path::new(raw);
    if path.is_absolute() {
        return Err(());
    }
    let mut has_normal = false;
    for component in path.components() {
        match component {
            Component::Normal(_) => has_normal = true,
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return Err(()),
        }
    }
    has_normal.then(|| path.to_path_buf()).ok_or(())
}

pub(crate) fn validate_environment(env: &BTreeMap<String, String>) -> Result<(), &'static str> {
    if env.len() > MAX_CONFIG_ENV
        || env.iter().any(|(key, value)| {
            key.is_empty()
                || key.len() > 128
                || value.len() > MAX_CONFIG_STRING_BYTES
                || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
    {
        Err("configuration environment exceeds the limit")
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> tempfile::TempDir {
        tempfile::tempdir().expect("temporary root")
    }

    #[test]
    fn absent_config_is_empty_and_malformed_entries_are_isolated() {
        let temp = root();
        assert!(load_project_configurations(temp.path())
            .configurations
            .is_empty());
        let path = temp.path().join(".codegg");
        std::fs::create_dir_all(&path).expect("config directory");
        std::fs::write(
            path.join("debug.json"),
            r#"[{"label":"bad","adapterCommand":"python"},{"label":"good","adapter":"dlv","request":"attach","port":1234}]"#,
        )
        .expect("write config");
        let parsed = load_project_configurations(temp.path());
        assert_eq!(parsed.configurations.len(), 1);
        assert_eq!(parsed.problems.len(), 1);
        assert!(parsed.problems[0].message.contains("command"));
    }

    #[test]
    fn launch_paths_and_unknown_adapter_are_refused() {
        let base =
            r#"{"label":"x","adapter":"lldb-dap","request":"launch","program":"../bin/app"}"#;
        assert!(parse_entry(&serde_json::from_str(base).unwrap()).is_err());
        let unknown = r#"{"label":"x","adapter":"user-command","request":"attach"}"#;
        assert!(parse_entry(&serde_json::from_str(unknown).unwrap()).is_err());
        assert!(validate_relative_path("../outside").is_err());
        assert!(validate_relative_path("src/main.rs").is_ok());
    }

    #[test]
    fn environment_limits_are_enforced() {
        let valid = BTreeMap::from([("RUST_LOG".to_owned(), "debug".to_owned())]);
        assert!(validate_environment(&valid).is_ok());

        let invalid_key = BTreeMap::from([("BAD-KEY".to_owned(), "value".to_owned())]);
        assert!(validate_environment(&invalid_key).is_err());

        let too_many = (0..=MAX_CONFIG_ENV)
            .map(|index| (format!("KEY_{index}"), String::new()))
            .collect::<BTreeMap<_, _>>();
        assert!(validate_environment(&too_many).is_err());
    }
}
