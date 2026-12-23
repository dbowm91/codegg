//! One-shot SSH askpass helper (ADR-0104, R003).
//!
//! The daemon writes the password to a private 0600 handoff file and invokes
//! OpenSSH with SSH_ASKPASS pointing at the CodeGG binary. OpenSSH executes
//! that binary with the prompt as argv[0]/first argument and the handoff path
//! in CODEGG_REMOTE_ASKPASS_FILE. This helper reads the file, prints the
//! password to stdout once, and unlinks the file on every path.

use std::fs;
use std::io::{self, Write};
use std::path::Path;

use super::{RemoteFailure, RemoteFailureCode};

/// Environment variable naming the one-shot handoff file. It carries a path,
/// never the secret itself.
pub const ASKPASS_FILE_ENV: &str = "CODEGG_REMOTE_ASKPASS_FILE";

/// Read the one-shot handoff file and unlink it on every path, including a
/// refused or insecure file. The secret is never included in an error.
pub(crate) fn take_askpass_secret(path: &Path) -> Result<Vec<u8>, RemoteFailure> {
    let read_result = (|| -> Result<Vec<u8>, RemoteFailure> {
        let metadata = fs::symlink_metadata(path)
            .map_err(|_| RemoteFailure::new(RemoteFailureCode::AuthFailed))?;
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            return Err(RemoteFailure::new(RemoteFailureCode::AuthFailed));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if metadata.permissions().mode() & 0o077 != 0 {
                return Err(RemoteFailure::new(RemoteFailureCode::AuthFailed));
            }
        }
        let bytes =
            fs::read(path).map_err(|_| RemoteFailure::new(RemoteFailureCode::AuthFailed))?;
        if bytes.is_empty() || bytes.contains(&0) {
            return Err(RemoteFailure::new(RemoteFailureCode::AuthFailed));
        }
        Ok(bytes)
    })();
    // Unlink on every path, including a refused/insecure file.
    let _ = fs::remove_file(path);
    read_result
}

/// Read, print and unlink the handoff file. The secret is never included in an
/// error or log line.
pub fn run_askpass_from_path(path: &Path) -> Result<(), RemoteFailure> {
    let bytes = take_askpass_secret(path)?;
    let stdout = io::stdout();
    let mut handle = stdout.lock();
    handle
        .write_all(&bytes)
        .map_err(|_| RemoteFailure::new(RemoteFailureCode::TransportFailure))?;
    if !bytes.ends_with(b"\n") {
        handle
            .write_all(b"\n")
            .map_err(|_| RemoteFailure::new(RemoteFailureCode::TransportFailure))?;
    }
    handle
        .flush()
        .map_err(|_| RemoteFailure::new(RemoteFailureCode::TransportFailure))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn handoff_is_read_and_unlinked_on_success() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("handoff");
        fs::write(&path, b"unit-test-secret").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let secret = take_askpass_secret(&path).unwrap();
        assert_eq!(secret, b"unit-test-secret");
        assert!(!path.exists(), "handoff file must be unlinked");
    }

    #[test]
    fn helper_refuses_world_readable_file_and_still_unlinks_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("handoff");
        fs::write(&path, b"unit-test-secret").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let error = run_askpass_from_path(&path).unwrap_err();
        assert_eq!(error.code, RemoteFailureCode::AuthFailed);
        assert!(!path.exists());
        assert!(!error.to_string().contains("unit-test-secret"));
    }

    #[test]
    fn helper_refuses_missing_empty_and_symlink_handoffs() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing");
        assert_eq!(
            take_askpass_secret(&missing).unwrap_err().code,
            RemoteFailureCode::AuthFailed
        );

        let empty = dir.path().join("empty");
        fs::write(&empty, b"").unwrap();
        fs::set_permissions(&empty, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(
            take_askpass_secret(&empty).unwrap_err().code,
            RemoteFailureCode::AuthFailed
        );
        assert!(!empty.exists());

        let target = dir.path().join("target");
        fs::write(&target, b"unit-test-secret").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert_eq!(
            take_askpass_secret(&link).unwrap_err().code,
            RemoteFailureCode::AuthFailed
        );
        assert!(!link.exists(), "symlink itself is unlinked");
        assert!(target.exists(), "symlink target must not be removed");
    }
}
