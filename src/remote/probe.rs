use std::collections::BTreeMap;

use super::launcher::RemoteLauncher;
use super::{classify_stderr, ConfigSource, HostDescriptor, RemoteFailure, RemoteFailureCode};

pub const PROBE_SCRIPT: &str = r#"IFS= read -r target || { echo 'codegg-probe: incomplete' >&2; exit 64; }
case "$target" in -*) target=./$target ;; esac
if [ ! -d "$target" ]; then echo 'codegg-probe: target_not_directory' >&2; exit 42; fi
canonical=$(CDPATH= cd -P "$target" 2>/dev/null && pwd -P) || { echo 'codegg-probe: incomplete' >&2; exit 64; }
if [ -z "$canonical" ]; then echo 'codegg-probe: incomplete' >&2; exit 64; fi
os=$(uname -s 2>/dev/null || echo unknown)
arch=$(uname -m 2>/dev/null || echo unknown)
libc=$(getconf GNU_LIBC_VERSION 2>/dev/null || echo unknown)
[ -n "$libc" ] || libc=unknown
home=$HOME
[ -n "$home" ] || home=unknown
if [ -n "$HOME" ] && [ -w "$HOME" ]; then home_writable=yes; else home_writable=no; fi
shell=$SHELL
[ -n "$shell" ] || shell=/bin/sh
if command -v codegg >/dev/null 2>&1; then codegg_present=yes; codegg_version=$(codegg --version 2>/dev/null | head -n 1); [ -n "$codegg_version" ] || codegg_version=unknown; else codegg_present=no; codegg_version=none; fi
if command -v bwrap >/dev/null 2>&1; then bubblewrap=yes; else bubblewrap=no; fi
if [ -e /sys/kernel/security/landlock ] || [ -e /sys/fs/landlock ]; then landlock=yes; else landlock=no; fi
disk=$(df -Pk "$canonical" 2>/dev/null | awk 'NR == 2 { print $2 "," $3 "," $4 }')
[ -n "$disk" ] || disk=unknown
exec_elf=unknown
tmp_root=$TMPDIR
[ -n "$tmp_root" ] || tmp_root=/tmp
tmpdir=$tmp_root/codegg-probe-$$
if mkdir "$tmpdir" 2>/dev/null; then
  trap 'rm -rf "$tmpdir"' 0 HUP INT TERM
  for candidate in /bin/true /usr/bin/true /bin/busybox /usr/bin/busybox; do
    if [ -r "$candidate" ]; then
      magic=$(od -An -N4 -tx1 "$candidate" 2>/dev/null | tr -d ' \n')
      if [ "$magic" = 7f454c46 ]; then
        if cp "$candidate" "$tmpdir/probe" 2>/dev/null && chmod 700 "$tmpdir/probe" 2>/dev/null; then
          if "$tmpdir/probe" >/dev/null 2>&1; then exec_elf=yes; else exec_elf=no; fi
        else exec_elf=no; fi
        break
      fi
    fi
  done
fi
printf 'os=%s\n' "$os"
printf 'arch=%s\n' "$arch"
printf 'libc=%s\n' "$libc"
printf 'home=%s\n' "$home"
printf 'home_writable=%s\n' "$home_writable"
printf 'exec_elf=%s\n' "$exec_elf"
printf 'disk=%s\n' "$disk"
printf 'shell=%s\n' "$shell"
printf 'codegg_present=%s\n' "$codegg_present"
printf 'codegg_version=%s\n' "$codegg_version"
printf 'landlock=%s\n' "$landlock"
printf 'bubblewrap=%s\n' "$bubblewrap"
printf 'target_directory=yes\n'
printf 'target_canonical=%s\n' "$canonical"
"#;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeFacts {
    pub os: String,
    pub arch: String,
    pub libc: String,
    pub home: String,
    pub home_writable: bool,
    pub exec_capable: Option<bool>,
    pub disk: String,
    pub shell: String,
    pub codegg_present: bool,
    pub codegg_version: Option<String>,
    pub landlock: bool,
    pub bubblewrap: bool,
    pub target_canonical: String,
}

const KEYS: &[&str] = &[
    "os",
    "arch",
    "libc",
    "home",
    "home_writable",
    "exec_elf",
    "disk",
    "shell",
    "codegg_present",
    "codegg_version",
    "landlock",
    "bubblewrap",
    "target_directory",
    "target_canonical",
];

pub fn parse_facts(output: &[u8]) -> Result<ProbeFacts, RemoteFailure> {
    let text = std::str::from_utf8(output)
        .map_err(|_| RemoteFailure::new(RemoteFailureCode::ProbeIncomplete))?;
    let mut fields = BTreeMap::new();
    for line in text.lines() {
        let (key, value) = line
            .split_once('=')
            .ok_or_else(|| RemoteFailure::new(RemoteFailureCode::ProbeIncomplete))?;
        if !KEYS.contains(&key) || fields.insert(key, value).is_some() {
            return Err(RemoteFailure::new(RemoteFailureCode::ProbeIncomplete));
        }
    }
    if fields.len() != KEYS.len() {
        return Err(RemoteFailure::new(RemoteFailureCode::ProbeIncomplete));
    }
    let required = |key: &str| {
        fields
            .get(key)
            .copied()
            .ok_or_else(|| RemoteFailure::new(RemoteFailureCode::ProbeIncomplete))
    };
    let bool_value = |key: &str| -> Result<bool, RemoteFailure> {
        match required(key)? {
            "yes" => Ok(true),
            "no" => Ok(false),
            _ => Err(RemoteFailure::new(RemoteFailureCode::ProbeIncomplete)),
        }
    };
    let home_writable = bool_value("home_writable")?;
    let exec_capable = match required("exec_elf")? {
        "yes" => Some(true),
        "no" => Some(false),
        "unknown" => None,
        _ => return Err(RemoteFailure::new(RemoteFailureCode::ProbeIncomplete)),
    };
    let codegg_present = bool_value("codegg_present")?;
    let landlock = bool_value("landlock")?;
    let bubblewrap = bool_value("bubblewrap")?;
    if !bool_value("target_directory")? {
        return Err(RemoteFailure::new(RemoteFailureCode::TargetNotDirectory));
    }
    let os = nonempty(required("os")?)?;
    let arch = nonempty(required("arch")?)?;
    let home = nonempty(required("home")?)?;
    let shell = nonempty(required("shell")?)?;
    let target_canonical = nonempty(required("target_canonical")?)?;
    let libc = required("libc")?.to_owned();
    let disk = required("disk")?.to_owned();
    let version = required("codegg_version")?;
    let codegg_version = if codegg_present && !version.is_empty() && version != "none" {
        Some(version.to_owned())
    } else if codegg_present {
        return Err(RemoteFailure::new(RemoteFailureCode::ProbeIncomplete));
    } else {
        None
    };
    Ok(ProbeFacts {
        os,
        arch,
        libc,
        home,
        home_writable,
        exec_capable,
        disk,
        shell,
        codegg_present,
        codegg_version,
        landlock,
        bubblewrap,
        target_canonical,
    })
}

fn nonempty(value: &str) -> Result<String, RemoteFailure> {
    if value.is_empty() {
        Err(RemoteFailure::new(RemoteFailureCode::ProbeIncomplete))
    } else {
        Ok(value.to_owned())
    }
}

pub(crate) async fn run(
    launcher: &RemoteLauncher,
    host: &HostDescriptor,
    target: &str,
) -> Result<ProbeFacts, RemoteFailure> {
    let output =
        match launcher
            .run_probe(host, target, PROBE_SCRIPT.as_bytes())
            .await
        {
            Ok(output) => output,
            Err(error) if error.code == RemoteFailureCode::UnknownHostKey => {
                return match launcher.scan_host_keys(host).await {
                    Ok(keys) => Err(error
                        .with_fingerprints(keys.into_iter().map(|key| key.fingerprint).collect())),
                    Err(_) => Err(error),
                };
            }
            Err(error) => return Err(error),
        };
    if !output.status.success() {
        let code = classify_stderr(&output.stderr);
        if code == RemoteFailureCode::UnknownHostKey {
            return match launcher.scan_host_keys(host).await {
                Ok(keys) => Err(RemoteFailure::new(code)
                    .with_fingerprints(keys.into_iter().map(|key| key.fingerprint).collect())),
                Err(_) => Err(RemoteFailure::new(code)),
            };
        }
        return Err(RemoteFailure::new(code));
    }
    if host.config_source == ConfigSource::System && output.stdout.is_empty() {
        return Err(RemoteFailure::new(RemoteFailureCode::ProbeIncomplete));
    }
    parse_facts(&output.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn complete_facts() -> &'static [u8] {
        b"os=Linux\narch=x86_64\nlibc=glibc 2.40\nhome=/home/user\nhome_writable=yes\nexec_elf=yes\ndisk=1000,50,950\nshell=/bin/bash\ncodegg_present=yes\ncodegg_version=codegg 0.1\nlandlock=yes\nbubblewrap=no\ntarget_directory=yes\ntarget_canonical=/home/user/project\n"
    }
    #[test]
    fn parses_complete_probe_facts() {
        let facts = parse_facts(complete_facts()).unwrap();
        assert_eq!(facts.os, "Linux");
        assert_eq!(facts.arch, "x86_64");
        assert_eq!(facts.exec_capable, Some(true));
        assert!(facts.home_writable);
        assert_eq!(facts.codegg_version.as_deref(), Some("codegg 0.1"));
        assert_eq!(facts.target_canonical, "/home/user/project");
    }
    #[test]
    fn parser_rejects_missing_duplicate_and_unexpected_keys() {
        let complete = std::str::from_utf8(complete_facts()).unwrap();
        let missing = complete.replace("os=Linux\n", "");
        assert_eq!(
            parse_facts(missing.as_bytes()).unwrap_err().code,
            RemoteFailureCode::ProbeIncomplete
        );
        let duplicate = format!("{complete}os=Linux\n");
        assert_eq!(
            parse_facts(duplicate.as_bytes()).unwrap_err().code,
            RemoteFailureCode::ProbeIncomplete
        );
        let unexpected = format!("{complete}fingerprint=secret\n");
        assert_eq!(
            parse_facts(unexpected.as_bytes()).unwrap_err().code,
            RemoteFailureCode::ProbeIncomplete
        );
    }
    #[test]
    fn target_non_directory_has_distinct_failure() {
        let output = std::str::from_utf8(complete_facts())
            .unwrap()
            .replace("target_directory=yes", "target_directory=no");
        assert_eq!(
            parse_facts(output.as_bytes()).unwrap_err().code,
            RemoteFailureCode::TargetNotDirectory
        );
    }
    #[test]
    fn a_stub_file_is_not_accepted_as_exec_evidence() {
        assert!(PROBE_SCRIPT.contains("od -An -N4 -tx1"));
        assert!(PROBE_SCRIPT.contains("7f454c46"));
        assert!(PROBE_SCRIPT.contains("cp \"$candidate\" \"$tmpdir/probe\""));
        let output = std::str::from_utf8(complete_facts())
            .unwrap()
            .replace("exec_elf=yes", "exec=yes");
        assert_eq!(
            parse_facts(output.as_bytes()).unwrap_err().code,
            RemoteFailureCode::ProbeIncomplete
        );
    }
    #[test]
    fn target_is_read_as_data_not_interpolated_into_script() {
        assert!(PROBE_SCRIPT.starts_with("IFS= read -r target"));
        assert!(PROBE_SCRIPT.contains("cd -P \"$target\""));
        assert!(!PROBE_SCRIPT.contains("$1"));
    }

    #[cfg(unix)]
    fn write_fake_executable(path: &std::path::Path, script: &str) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(path, script).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn unknown_host_key_returns_only_an_unauthenticated_fingerprint() {
        let tmp = tempfile::tempdir().unwrap();
        let ssh = tmp.path().join("ssh-fake");
        let keyscan = tmp.path().join("keyscan-fake");
        write_fake_executable(
            &ssh,
            r#"#!/bin/sh
cat >/dev/null
printf '%s\n' 'No ED25519 host key is known for example.invalid. Host key verification failed.' >&2
exit 255
"#,
        );
        write_fake_executable(
            &keyscan,
            r#"#!/bin/sh
printf '%s\n' 'example.invalid ssh-ed25519 AQIDBA=='
"#,
        );
        let launcher = super::super::launcher::RemoteLauncher::with_programs(
            tmp.path().to_path_buf(),
            ssh,
            keyscan,
        );
        let error = run(&launcher, &HostDescriptor::new("example.invalid"), ".")
            .await
            .unwrap_err();
        assert_eq!(error.code, RemoteFailureCode::UnknownHostKey);
        assert!(error.to_string().contains("UNAUTHENTICATED SHA256:"));
        assert!(!error.to_string().contains("AQIDBA=="));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn non_directory_probe_refuses_with_its_specific_code() {
        let tmp = tempfile::tempdir().unwrap();
        let ssh = tmp.path().join("ssh-fake");
        write_fake_executable(
            &ssh,
            r#"#!/bin/sh
cat >/dev/null
printf '%s\n' 'codegg-probe: target_not_directory' >&2
exit 42
"#,
        );
        let launcher = super::super::launcher::RemoteLauncher::with_programs(
            tmp.path().to_path_buf(),
            ssh,
            tmp.path().join("unused-keyscan"),
        );
        let error = run(&launcher, &HostDescriptor::new("example.invalid"), ".")
            .await
            .unwrap_err();
        assert_eq!(error.code, RemoteFailureCode::TargetNotDirectory);
    }
}
