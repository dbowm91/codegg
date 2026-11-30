use std::{
    fs::{self, OpenOptions},
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
};

use super::launcher::RemoteLauncher;
use super::{HostDescriptor, RemoteFailure, RemoteFailureCode};

const MAX_TRUST_FILE: u64 = 1024 * 1024;

pub(crate) fn known_hosts_path(data_dir: &Path) -> PathBuf {
    data_dir.join("remote").join("known_hosts")
}

pub(crate) fn ensure_remote_directory(data_dir: &Path) -> Result<PathBuf, RemoteFailure> {
    let remote = data_dir.join("remote");
    fs::create_dir_all(&remote)
        .map_err(|_| RemoteFailure::new(RemoteFailureCode::TrustStoreInvalid))?;
    let metadata = fs::symlink_metadata(&remote)
        .map_err(|_| RemoteFailure::new(RemoteFailureCode::TrustStoreInvalid))?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(RemoteFailure::new(RemoteFailureCode::TrustStoreInvalid));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        fs::set_permissions(&remote, fs::Permissions::from_mode(0o700))
            .map_err(|_| RemoteFailure::new(RemoteFailureCode::TrustStoreInvalid))?;
        let metadata = fs::symlink_metadata(&remote)
            .map_err(|_| RemoteFailure::new(RemoteFailureCode::TrustStoreInvalid))?;
        if metadata.mode() & 0o077 != 0 {
            return Err(RemoteFailure::new(RemoteFailureCode::TrustStoreInvalid));
        }
    }
    Ok(remote)
}

pub(crate) fn validate_store(path: &Path) -> Result<(), RemoteFailure> {
    validate_store_with_policy(path, true, true)
}

fn validate_system_store(path: &Path) -> Result<(), RemoteFailure> {
    validate_store_with_policy(path, false, false)
}

fn validate_store_with_policy(
    path: &Path,
    require_owner_only: bool,
    require_final_newline: bool,
) -> Result<(), RemoteFailure> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(RemoteFailure::new(RemoteFailureCode::TrustStoreInvalid)),
    };
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > MAX_TRUST_FILE {
        return Err(RemoteFailure::new(RemoteFailureCode::TrustStoreInvalid));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if require_owner_only && metadata.mode() & 0o077 != 0 {
            return Err(RemoteFailure::new(RemoteFailureCode::TrustStoreInvalid));
        }
    }
    #[cfg(not(unix))]
    let _ = require_owner_only;
    let text = fs::read_to_string(path)
        .map_err(|_| RemoteFailure::new(RemoteFailureCode::TrustStoreInvalid))?;
    if require_final_newline && !text.is_empty() && !text.ends_with('\n') {
        return Err(RemoteFailure::new(RemoteFailureCode::TrustStoreInvalid));
    }
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if !valid_known_hosts_line(line) {
            return Err(RemoteFailure::new(RemoteFailureCode::TrustStoreInvalid));
        }
    }
    Ok(())
}

fn valid_known_hosts_line(line: &str) -> bool {
    use base64::Engine as _;
    let fields = line.split_whitespace().collect::<Vec<_>>();
    let offset = usize::from(fields.first().is_some_and(|field| field.starts_with('@')));
    if fields.len() < offset + 3 {
        return false;
    }
    if offset == 1 && !matches!(fields[0], "@revoked" | "@cert-authority") {
        return false;
    }
    let hosts = fields[offset];
    let key_type = fields[offset + 1];
    let encoded = fields[offset + 2];
    if hosts.is_empty() || hosts.contains('\0') || !valid_host_field(hosts) {
        return false;
    }
    if !(key_type.starts_with("ssh-")
        || key_type.starts_with("ecdsa-")
        || key_type.starts_with("sk-"))
    {
        return false;
    }
    let Ok(key) = base64::engine::general_purpose::STANDARD.decode(encoded) else {
        return false;
    };
    if key.len() < 5 {
        return false;
    }
    let name_length = u32::from_be_bytes([key[0], key[1], key[2], key[3]]) as usize;
    name_length == key_type.len()
        && key.get(4..4 + name_length) == Some(key_type.as_bytes())
        && key.len() > 4 + name_length
}

fn valid_host_field(hosts: &str) -> bool {
    hosts.split(',').all(|pattern| {
        if pattern.is_empty() {
            return false;
        }
        let Some(hash) = pattern.strip_prefix('|') else {
            return true;
        };
        let fields = hash.split('|').collect::<Vec<_>>();
        if fields.len() != 3 || fields[0] != "1" {
            return false;
        }
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD
            .decode(fields[1])
            .is_ok_and(|salt| !salt.is_empty())
            && base64::engine::general_purpose::STANDARD
                .decode(fields[2])
                .is_ok_and(|digest| !digest.is_empty())
    })
}

fn ensure_store_file(path: &Path) -> Result<(), RemoteFailure> {
    if let Some(parent) = path.parent() {
        ensure_remote_directory(parent.parent().unwrap_or(parent))?;
    }
    validate_store(path)?;
    if path.exists() {
        return Ok(());
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options
        .open(path)
        .map_err(|_| RemoteFailure::new(RemoteFailureCode::TrustStoreInvalid))?;
    set_owner_only(&file)?;
    Ok(())
}

#[cfg(unix)]
fn set_owner_only(file: &fs::File) -> Result<(), RemoteFailure> {
    use std::os::unix::fs::PermissionsExt;
    file.set_permissions(fs::Permissions::from_mode(0o600))
        .map_err(|_| RemoteFailure::new(RemoteFailureCode::TrustStoreInvalid))
}
#[cfg(not(unix))]
fn set_owner_only(_file: &fs::File) -> Result<(), RemoteFailure> {
    Ok(())
}

pub(crate) async fn trust_interactively(
    launcher: &RemoteLauncher,
    host: &HostDescriptor,
) -> Result<(), RemoteFailure> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(RemoteFailure::new(
            RemoteFailureCode::CannotTrustWithoutTerminal,
        ));
    }
    trust_after_terminal_confirmation(launcher, host).await
}

async fn trust_after_terminal_confirmation(
    launcher: &RemoteLauncher,
    host: &HostDescriptor,
) -> Result<(), RemoteFailure> {
    let keys = launcher.scan_host_keys(host).await?;
    println!(
        "Unauthenticated SSH host-key fingerprints for {}:{}:",
        host.host, host.port
    );
    for key in &keys {
        println!("  UNAUTHENTICATED {}", key.fingerprint);
    }
    println!("Compare these fingerprints with the host operator over a trusted channel.");
    print!("Type yes to trust this host key: ");
    io::stdout()
        .flush()
        .map_err(|_| RemoteFailure::new(RemoteFailureCode::TransportFailure))?;
    let mut answer = String::new();
    io::stdin()
        .read_line(&mut answer)
        .map_err(|_| RemoteFailure::new(RemoteFailureCode::TrustDeclined))?;
    trust_after_confirmation(launcher, host, &answer).await
}

async fn trust_after_confirmation(
    launcher: &RemoteLauncher,
    host: &HostDescriptor,
    answer: &str,
) -> Result<(), RemoteFailure> {
    if answer.trim() != "yes" {
        return Err(RemoteFailure::new(RemoteFailureCode::TrustDeclined));
    }

    let known_hosts = launcher.known_hosts_path(host.config_source)?;
    if host.config_source == super::ConfigSource::Codegg {
        ensure_store_file(&known_hosts)?;
    } else {
        validate_system_store(&known_hosts)?;
    }
    launcher.trust_connection(host).await?;
    if host.config_source == super::ConfigSource::Codegg {
        validate_store(&known_hosts)?;
    } else {
        validate_system_store(&known_hosts)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ed25519_blob() -> String {
        use base64::Engine as _;
        let algorithm = b"ssh-ed25519";
        let mut blob = Vec::with_capacity(4 + algorithm.len() + 32);
        blob.extend_from_slice(&(algorithm.len() as u32).to_be_bytes());
        blob.extend_from_slice(algorithm);
        blob.extend([0x5a; 32]);
        base64::engine::general_purpose::STANDARD.encode(blob)
    }

    fn known_hosts_entry(host: &str) -> String {
        format!("{host} ssh-ed25519 {}\n", ed25519_blob())
    }

    #[test]
    fn malformed_store_is_refused_without_repair() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("known_hosts");
        fs::write(&path, "this is not a known_hosts entry\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        }
        assert_eq!(
            validate_store(&path).unwrap_err().code,
            RemoteFailureCode::TrustStoreInvalid
        );
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            "this is not a known_hosts entry\n"
        );
    }

    #[test]
    fn a_valid_entry_is_accepted_and_world_readable_store_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("known_hosts");
        fs::write(&path, known_hosts_entry("example.invalid")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        }
        assert!(validate_store(&path).is_ok());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            assert_eq!(
                validate_store(&path).unwrap_err().code,
                RemoteFailureCode::TrustStoreInvalid
            );
            assert!(
                validate_system_store(&path).is_ok(),
                "system mode must preserve ordinary user known_hosts permissions"
            );
        }
    }

    #[test]
    fn invalid_store_lines_do_not_pass_as_known_hosts() {
        let encoded = ed25519_blob();
        assert!(!valid_known_hosts_line("host ssh-ed25519 not-base64!"));
        assert!(!valid_known_hosts_line("host bogus AQIDBA=="));
        assert!(!valid_known_hosts_line("host ssh-ed25519 AQIDBA=="));
        assert!(valid_known_hosts_line(&format!(
            "|1|aGVsbG8=|d29ybGQ= ssh-ed25519 {encoded}"
        )));
        assert!(valid_known_hosts_line(&format!(
            "@revoked host ssh-ed25519 {encoded}"
        )));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn explicit_confirmation_is_the_only_store_writer_and_repeats_are_idempotent() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let fake = tmp.path().join("ssh-fake");
        let script = r#"#!/bin/sh
known_hosts=
for arg in "$@"; do
  case "$arg" in UserKnownHostsFile=*) known_hosts=$(printf '%s' "$arg" | cut -d= -f2- | tr -d '"') ;; esac
done
case "$*" in *StrictHostKeyChecking=accept-new*) ;; *) exit 44 ;; esac
[ -n "$known_hosts" ] || exit 45
if [ ! -s "$known_hosts" ]; then
  printf '%s\n' 'example.invalid ssh-ed25519 @KEY@' >> "$known_hosts"
fi
"#.replace("@KEY@", &ed25519_blob());
        fs::write(&fake, script).unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();
        let launcher = RemoteLauncher::with_programs(
            tmp.path().to_path_buf(),
            fake,
            PathBuf::from("/usr/bin/ssh-keyscan"),
        );
        let host = HostDescriptor::new("example.invalid");

        assert_eq!(
            trust_after_confirmation(&launcher, &host, "Yes")
                .await
                .unwrap_err()
                .code,
            RemoteFailureCode::TrustDeclined
        );
        assert!(
            !tmp.path().join("remote").exists(),
            "decline must not create or modify trust state"
        );
        trust_after_confirmation(&launcher, &host, "yes")
            .await
            .unwrap();
        let store = known_hosts_path(tmp.path());
        let first = fs::read_to_string(&store).unwrap();
        assert_eq!(first, known_hosts_entry("example.invalid"));
        RemoteLauncher::new(tmp.path().to_path_buf())
            .validate_trust_store(super::super::ConfigSource::Codegg)
            .unwrap();

        trust_after_confirmation(&launcher, &host, "yes")
            .await
            .unwrap();
        assert_eq!(fs::read_to_string(&store).unwrap(), first);
        assert_eq!(first.lines().count(), 1);
    }

    #[test]
    fn non_directory_trust_root_refuses_without_replacing_it() {
        let tmp = tempfile::tempdir().unwrap();
        let remote = tmp.path().join("remote");
        fs::write(&remote, "keep this file").unwrap();
        assert_eq!(
            ensure_remote_directory(tmp.path()).unwrap_err().code,
            RemoteFailureCode::TrustStoreInvalid
        );
        assert_eq!(fs::read_to_string(remote).unwrap(), "keep this file");
    }

    #[test]
    fn incomplete_trust_store_entry_refuses_without_repair() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("known_hosts");
        fs::write(&path, known_hosts_entry("example.invalid").trim_end()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        }
        assert_eq!(
            validate_store(&path).unwrap_err().code,
            RemoteFailureCode::TrustStoreInvalid
        );
    }

    #[tokio::test]
    async fn non_terminal_trust_refuses_before_scanning() {
        // Unit-test stdin/stdout are not terminals in the verification harness.
        if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
            let tmp = tempfile::tempdir().unwrap();
            let launcher = RemoteLauncher::new(tmp.path().to_path_buf());
            assert_eq!(
                trust_interactively(&launcher, &HostDescriptor::new("host.invalid"))
                    .await
                    .unwrap_err()
                    .code,
                RemoteFailureCode::CannotTrustWithoutTerminal
            );
        }
    }
}
