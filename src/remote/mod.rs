//! Local SSH transport foundation. This module reaches a host only through OpenSSH;
//! it does not start a remote CodeGG process or register a workspace.
mod askpass;
mod credentials;
mod launcher;
mod probe;
mod trust;

pub use askpass::{run_askpass_from_path, ASKPASS_FILE_ENV};
pub use credentials::{RemoteCredentialError, RemoteCredentialStore};
pub use probe::{parse_facts, ProbeFacts};
use std::{fmt, path::PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConfigSource {
    #[default]
    Codegg,
    System,
}

/// Credential references only; OpenSSH owns all key material.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IdentityReference {
    File(PathBuf),
    AgentSocket(PathBuf),
}

/// Non-durable transport description for one SSH invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostDescriptor {
    pub host: String,
    pub port: u16,
    pub user: Option<String>,
    pub identity: Option<IdentityReference>,
    pub config_source: ConfigSource,
}

impl HostDescriptor {
    pub fn new(host: impl Into<String>) -> Self {
        Self {
            host: host.into(),
            port: 22,
            user: None,
            identity: None,
            config_source: ConfigSource::Codegg,
        }
    }

    fn validate(&self) -> Result<(), RemoteFailure> {
        let host_ok = !self.host.is_empty()
            && !self.host.starts_with('-')
            && self
                .host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b':'));
        let user_ok = self.user.as_deref().is_none_or(|user| {
            !user.is_empty()
                && user
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        });
        let identity_ok = self.identity.as_ref().is_none_or(|identity| {
            let path = match identity {
                IdentityReference::File(path) | IdentityReference::AgentSocket(path) => path,
            };
            !path.as_os_str().is_empty()
                && !path
                    .to_string_lossy()
                    .chars()
                    .any(|c| matches!(c, '\n' | '\r' | '\0'))
        });
        if !host_ok || !user_ok || !identity_ok || self.port == 0 {
            return Err(RemoteFailure::new(RemoteFailureCode::InvalidHost));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteFailureCode {
    Unreachable,
    Dns,
    Tcp,
    UnknownHostKey,
    ChangedHostKey,
    AuthFailed,
    AuthRequiresInteraction,
    AuthNotConfigured,
    Timeout,
    NoPosixShell,
    ProbeIncomplete,
    TargetNotDirectory,
    CannotTrustWithoutTerminal,
    SystemConfigConsentRequired,
    TrustDeclined,
    TrustStoreInvalid,
    InvalidHost,
    NodeMissing,
    NodeProtocolMismatch,
    SandboxUnavailable,
    RemoteNodeLost,
    TransportFailure,
}

impl RemoteFailureCode {
    /// ADR-0104 D2: only an authentication failure may trigger the single
    /// password-fallback attempt. Host-key, transport and protocol failures
    /// never invoke askpass.
    pub fn allows_password_fallback(self) -> bool {
        matches!(self, Self::AuthFailed | Self::AuthRequiresInteraction)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unreachable => "unreachable",
            Self::Dns => "dns",
            Self::Tcp => "tcp",
            Self::UnknownHostKey => "unknown_host_key",
            Self::ChangedHostKey => "host_key_mismatch",
            Self::AuthFailed => "auth_failed",
            Self::AuthRequiresInteraction => "auth_requires_interaction",
            Self::AuthNotConfigured => "auth_not_configured",
            Self::Timeout => "timeout",
            Self::NoPosixShell => "no_posix_shell",
            Self::ProbeIncomplete => "probe_incomplete",
            Self::TargetNotDirectory => "target_not_directory",
            Self::CannotTrustWithoutTerminal => "cannot_trust_without_terminal",
            Self::SystemConfigConsentRequired => "system_config_consent_required",
            Self::TrustDeclined => "trust_declined",
            Self::TrustStoreInvalid => "trust_store_invalid",
            Self::InvalidHost => "invalid_host",
            Self::NodeMissing => "node_missing",
            Self::NodeProtocolMismatch => "node_protocol_mismatch",
            Self::SandboxUnavailable => "sandbox_unavailable",
            Self::RemoteNodeLost => "remote_lost",
            Self::TransportFailure => "transport_failure",
        }
    }

    fn message(self) -> &'static str {
        match self {
            Self::Unreachable => "The host is unreachable; check its address and network route.",
            Self::Dns => "The host name could not be resolved; check the spelling and DNS.",
            Self::Tcp => "The SSH port refused the connection; check the port and server status.",
            Self::UnknownHostKey => "The host key is not trusted here; compare the unauthenticated fingerprint below and run codegg remote trust <host>.",
            Self::ChangedHostKey => "The host key changed; connection refused with no override. Verify the rotation out of band and deliberately remove the old trust entry.",
            Self::AuthFailed => "Public-key authentication failed; check the selected identity and server access.",
            Self::AuthRequiresInteraction => "This host requires interactive authentication; configure a key or agent reference.",
            Self::AuthNotConfigured => "No identity reference is configured; provide --identity-file or --identity-agent.",
            Self::Timeout => "The SSH operation exceeded its deadline and was terminated.",
            Self::NoPosixShell => "The host has no usable /bin/sh POSIX shell.",
            Self::ProbeIncomplete => "The host probe returned incomplete or invalid facts.",
            Self::TargetNotDirectory => "The requested remote target is not a directory.",
            Self::CannotTrustWithoutTerminal => "Host trust requires a terminal for fingerprint review and confirmation.",
            Self::SystemConfigConsentRequired => "System SSH config can execute local commands; repeat with --confirm-system-config-risk to opt in for this invocation.",
            Self::TrustDeclined => "Host trust was not confirmed; no SSH trust operation was requested.",
            Self::TrustStoreInvalid => "The CodeGG known-hosts file is malformed or unreadable; it was not changed.",
            Self::InvalidHost => "The host descriptor contains an invalid host, user, port, or identity reference.",
            Self::NodeMissing => "The remote host has no CodeGG node executable at the configured path.",
            Self::NodeProtocolMismatch => "The remote node protocol or build does not match this coordinator.",
            Self::SandboxUnavailable => "The remote host could not obtain a supported sandbox isolation profile.",
            Self::RemoteNodeLost => "The remote node connection was lost; the operation was not silently retried.",
            Self::TransportFailure => "The SSH transport failed; raw diagnostics and credentials were withheld.",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteFailure {
    pub code: RemoteFailureCode,
    unauthenticated_fingerprints: Vec<String>,
}

impl RemoteFailure {
    pub const fn new(code: RemoteFailureCode) -> Self {
        Self {
            code,
            unauthenticated_fingerprints: Vec::new(),
        }
    }

    pub(crate) fn with_fingerprints(mut self, fingerprints: Vec<String>) -> Self {
        self.unauthenticated_fingerprints = fingerprints.into_iter().take(8).collect();
        self
    }
}

impl fmt::Display for RemoteFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.code.message())?;
        for fingerprint in &self.unauthenticated_fingerprints {
            write!(f, "\n  UNAUTHENTICATED {fingerprint}")?;
        }
        Ok(())
    }
}
impl std::error::Error for RemoteFailure {}

/// Map only the first bounded stderr sample; unknown text remains generic.
pub fn classify_stderr(stderr: &[u8]) -> RemoteFailureCode {
    const MAX_SAMPLE: usize = 8192;
    let sample =
        String::from_utf8_lossy(&stderr[..stderr.len().min(MAX_SAMPLE)]).to_ascii_lowercase();
    let table: &[(&[&str], RemoteFailureCode)] = &[
        (
            &["remote host identification has changed"],
            RemoteFailureCode::ChangedHostKey,
        ),
        (
            &[
                "host key verification failed",
                "no ed25519 host key is known",
                "no ecdsa host key is known",
                "no rsa host key is known",
            ],
            RemoteFailureCode::UnknownHostKey,
        ),
        (
            &[
                "could not resolve hostname",
                "name or service not known",
                "nodename nor servname",
            ],
            RemoteFailureCode::Dns,
        ),
        (
            &["no route to host", "network is unreachable", "host is down"],
            RemoteFailureCode::Unreachable,
        ),
        (
            &["connection refused", "connect failed: refused"],
            RemoteFailureCode::Tcp,
        ),
        (
            &[
                "operation timed out",
                "connection timed out",
                "connection timeout",
            ],
            RemoteFailureCode::Timeout,
        ),
        (
            &[
                "keyboard-interactive",
                "password authentication",
                "permission denied (publickey,password",
                "permission denied (publickey,keyboard-interactive",
            ],
            RemoteFailureCode::AuthRequiresInteraction,
        ),
        (
            &["permission denied (publickey"],
            RemoteFailureCode::AuthFailed,
        ),
        (
            &["codegg-probe: target_not_directory"],
            RemoteFailureCode::TargetNotDirectory,
        ),
        (
            &[
                "/bin/sh: not found",
                "sh: not found",
                "no such file or directory: /bin/sh",
                "exec request failed on channel 0",
            ],
            RemoteFailureCode::NoPosixShell,
        ),
        (
            &["codegg-probe: incomplete"],
            RemoteFailureCode::ProbeIncomplete,
        ),
        (
            &[
                "codegg: command not found",
                "codegg: not found",
                "sh: 1: codegg: not found",
                "node: command not found",
            ],
            RemoteFailureCode::NodeMissing,
        ),
        (
            &[
                "connection reset by peer",
                "broken pipe",
                "connection closed by",
            ],
            RemoteFailureCode::Unreachable,
        ),
    ];
    for (needles, code) in table {
        if needles.iter().any(|needle| sample.contains(needle)) {
            return *code;
        }
    }
    RemoteFailureCode::TransportFailure
}

pub struct RemoteConnectionManager {
    launcher: launcher::RemoteLauncher,
}
impl RemoteConnectionManager {
    /// The trust and control-socket root is passed explicitly by the caller.
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            launcher: launcher::RemoteLauncher::new(data_dir),
        }
    }

    pub async fn probe(
        &self,
        host: &HostDescriptor,
        target: &str,
        system_config_consent: bool,
    ) -> Result<ProbeFacts, RemoteFailure> {
        host.validate()?;
        if host.config_source == ConfigSource::Codegg && host.identity.is_none() {
            return Err(RemoteFailure::new(RemoteFailureCode::AuthNotConfigured));
        }
        if host.config_source == ConfigSource::System && !system_config_consent {
            return Err(RemoteFailure::new(
                RemoteFailureCode::SystemConfigConsentRequired,
            ));
        }
        probe::run(&self.launcher, host, target).await
    }

    pub async fn trust_interactively(
        &self,
        host: &HostDescriptor,
        system_config_consent: bool,
    ) -> Result<(), RemoteFailure> {
        host.validate()?;
        if host.config_source == ConfigSource::Codegg && host.identity.is_none() {
            return Err(RemoteFailure::new(RemoteFailureCode::AuthNotConfigured));
        }
        if host.config_source == ConfigSource::System && !system_config_consent {
            return Err(RemoteFailure::new(
                RemoteFailureCode::SystemConfigConsentRequired,
            ));
        }
        trust::trust_interactively(&self.launcher, host).await
    }
}

#[cfg(test)]
mod taxonomy_tests {
    use super::*;

    #[test]
    fn bounded_stderr_samples_map_to_typed_codes_without_echoing_source_text() {
        let samples = [
            ("No route to host", RemoteFailureCode::Unreachable),
            (
                "Could not resolve hostname host.invalid: nodename nor servname provided",
                RemoteFailureCode::Dns,
            ),
            (
                "connect to host test port 22: Connection refused",
                RemoteFailureCode::Tcp,
            ),
            (
                "No ED25519 host key is known for host. Host key verification failed.",
                RemoteFailureCode::UnknownHostKey,
            ),
            (
                "REMOTE HOST IDENTIFICATION HAS CHANGED!",
                RemoteFailureCode::ChangedHostKey,
            ),
            (
                "Permission denied (publickey).",
                RemoteFailureCode::AuthFailed,
            ),
            (
                "Permission denied (publickey,password,keyboard-interactive).",
                RemoteFailureCode::AuthRequiresInteraction,
            ),
            (
                "connect to host test port 22: Operation timed out",
                RemoteFailureCode::Timeout,
            ),
            ("/bin/sh: not found", RemoteFailureCode::NoPosixShell),
            (
                "codegg-probe: incomplete",
                RemoteFailureCode::ProbeIncomplete,
            ),
            (
                "codegg-probe: target_not_directory",
                RemoteFailureCode::TargetNotDirectory,
            ),
        ];
        for (sample, expected) in samples {
            let code = classify_stderr(sample.as_bytes());
            assert_eq!(code, expected);
            assert!(!RemoteFailure::new(code).to_string().contains(sample));
        }
    }

    #[test]
    fn unknown_or_oversized_stderr_stays_generic_and_fingerprints_are_labeled() {
        let sample = b"unrecognised path=/private/fingerprint SHA256:secret";
        assert_eq!(classify_stderr(sample), RemoteFailureCode::TransportFailure);
        assert!(!RemoteFailure::new(classify_stderr(sample))
            .to_string()
            .contains("SHA256:secret"));
        assert_eq!(
            classify_stderr(&vec![b'x'; 8193]),
            RemoteFailureCode::TransportFailure
        );
        let error = RemoteFailure::new(RemoteFailureCode::UnknownHostKey)
            .with_fingerprints(vec!["SHA256:public-fingerprint".into()]);
        assert!(error
            .to_string()
            .contains("UNAUTHENTICATED SHA256:public-fingerprint"));
    }

    #[test]
    fn host_descriptor_rejects_option_injection_and_invalid_ports() {
        for (host, port) in [("-oProxyCommand=evil", 22), ("host name", 22), ("host", 0)] {
            let mut descriptor = HostDescriptor::new(host);
            descriptor.port = port;
            assert_eq!(
                descriptor.validate().unwrap_err().code,
                RemoteFailureCode::InvalidHost
            );
        }
    }

    #[test]
    fn only_auth_failures_allow_password_fallback() {
        assert!(RemoteFailureCode::AuthFailed.allows_password_fallback());
        assert!(RemoteFailureCode::AuthRequiresInteraction.allows_password_fallback());
        for code in [
            RemoteFailureCode::UnknownHostKey,
            RemoteFailureCode::ChangedHostKey,
            RemoteFailureCode::Unreachable,
            RemoteFailureCode::Timeout,
            RemoteFailureCode::NodeMissing,
            RemoteFailureCode::NodeProtocolMismatch,
            RemoteFailureCode::TransportFailure,
            RemoteFailureCode::InvalidHost,
        ] {
            assert!(!code.allows_password_fallback(), "{code:?}");
        }
        assert!(classify_stderr(b"Permission denied (publickey).").allows_password_fallback());
        assert!(
            classify_stderr(b"Permission denied (publickey,password).").allows_password_fallback()
        );
        assert!(!classify_stderr(b"Host key verification failed.").allows_password_fallback());
        assert!(
            !classify_stderr(b"REMOTE HOST IDENTIFICATION HAS CHANGED!").allows_password_fallback()
        );
    }

    #[tokio::test]
    async fn system_source_requires_invocation_consent() {
        let mut host = HostDescriptor::new("host.invalid");
        host.config_source = ConfigSource::System;
        let tmp = tempfile::tempdir().unwrap();
        let error = RemoteConnectionManager::new(tmp.path().to_path_buf())
            .probe(&host, ".", false)
            .await
            .unwrap_err();
        assert_eq!(error.code, RemoteFailureCode::SystemConfigConsentRequired);
    }

    #[tokio::test]
    async fn codegg_source_requires_an_explicit_identity_reference() {
        let tmp = tempfile::tempdir().unwrap();
        let manager = RemoteConnectionManager::new(tmp.path().to_path_buf());
        let host = HostDescriptor::new("host.invalid");
        assert_eq!(
            manager.probe(&host, ".", false).await.unwrap_err().code,
            RemoteFailureCode::AuthNotConfigured
        );
        assert_eq!(
            manager
                .trust_interactively(&host, false)
                .await
                .unwrap_err()
                .code,
            RemoteFailureCode::AuthNotConfigured
        );
        assert!(
            !tmp.path().join("remote").exists(),
            "missing identity must not create SSH state"
        );
    }
}
