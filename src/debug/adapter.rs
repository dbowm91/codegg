use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::process::{Child, Command};

use super::DebugError;
use crate::protocol::debug::DebugAdapterDto;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DebugAdapterDef {
    pub id: &'static str,
    pub languages: &'static [&'static str],
    pub command: &'static str,
    pub args: &'static [&'static str],
}

const ADAPTERS: &[DebugAdapterDef] = &[
    DebugAdapterDef {
        id: "lldb-dap",
        languages: &["c", "cpp", "rust", "swift", "objective-c"],
        command: "lldb-dap",
        args: &[],
    },
    DebugAdapterDef {
        id: "debugpy",
        languages: &["python"],
        command: "python3",
        args: &["-m", "debugpy.adapter"],
    },
    DebugAdapterDef {
        id: "dlv",
        languages: &["go"],
        command: "dlv",
        args: &["dap"],
    },
];

pub fn debug_adapter_definitions() -> &'static [DebugAdapterDef] {
    ADAPTERS
}

pub fn resolve_adapter(id: &str) -> Option<&'static DebugAdapterDef> {
    ADAPTERS.iter().find(|adapter| adapter.id == id)
}

pub fn adapter_availability(def: &DebugAdapterDef) -> DebugAdapterDto {
    let available = resolve_configured_command(def.command).is_some();
    DebugAdapterDto {
        id: def.id.to_owned(),
        languages: def
            .languages
            .iter()
            .map(|language| (*language).to_owned())
            .collect(),
        available,
        detail: (!available).then(|| "adapter executable is not available".to_owned()),
    }
}

fn executable_file(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

pub(crate) fn resolve_configured_command(command: &str) -> Option<PathBuf> {
    let path = Path::new(command);
    if path.is_absolute() {
        return executable_file(path).then(|| path.to_path_buf());
    }
    if path.components().count() != 1 {
        return None;
    }
    let search = std::env::var_os("PATH")?;
    std::env::split_paths(&search)
        .map(|directory| directory.join(path))
        .find(|candidate| executable_file(candidate))
}

pub(crate) struct DapChild {
    pub child: Child,
    pub stdin: tokio::process::ChildStdin,
    pub stdout: tokio::process::ChildStdout,
}

pub(crate) fn spawn_adapter(
    def: &DebugAdapterDef,
    workspace_root: &Path,
) -> Result<DapChild, DebugError> {
    let command = resolve_configured_command(def.command).ok_or_else(|| {
        DebugError::new(
            "debug_adapter_unavailable",
            "adapter executable is not available",
        )
    })?;
    let mut process = Command::new(command);
    process
        .args(def.args)
        .current_dir(workspace_root)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(path) = std::env::var_os("PATH") {
        process.env("PATH", path);
    }
    let mut child = process.spawn().map_err(|_| {
        DebugError::new(
            "debug_adapter_unavailable",
            "adapter process could not be started",
        )
    })?;
    let stdin = child.stdin.take().ok_or_else(|| {
        DebugError::new("debug_adapter_unavailable", "adapter input is unavailable")
    })?;
    let stdout = child.stdout.take().ok_or_else(|| {
        DebugError::new("debug_adapter_unavailable", "adapter output is unavailable")
    })?;
    Ok(DapChild {
        child,
        stdin,
        stdout,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_is_compiled_and_unknown_adapters_refuse() {
        assert_eq!(debug_adapter_definitions().len(), 3);
        for id in ["lldb-dap", "debugpy", "dlv"] {
            assert!(resolve_adapter(id).is_some());
        }
        assert!(resolve_adapter("workspace-command").is_none());
    }

    #[test]
    fn missing_adapter_availability_is_bounded() {
        let def = DebugAdapterDef {
            id: "missing",
            languages: &["test"],
            command: "no-such-debug-adapter-codegg",
            args: &[],
        };
        let status = adapter_availability(&def);
        assert!(!status.available);
        assert_eq!(
            status.detail.as_deref(),
            Some("adapter executable is not available")
        );
    }
}
