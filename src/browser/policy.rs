//! Browser navigation policy, separate from server fetch: public permits loopback/private hosts;
//! link-local metadata literals are always refused; DNS and subresources are not filtered.

use std::net::{IpAddr, Ipv4Addr};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;

/// The browser's complete egress policy set. There is no inferred middle mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EgressMode {
    /// Open HTTP(S) targets, including local and private-network hosts.
    Public,
    /// Permit loopback and only the exact hosts listed in `allow_hosts`.
    LocalOnly,
}

/// Policy for browser navigation targets.
///
/// Allowlist entries are host names or IP literals only, without a scheme or
/// port. Matching is case-insensitive and exact after removing a trailing
/// DNS root dot; wildcard and suffix matching are never inferred.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EgressPolicy {
    mode: EgressMode,
    allow_hosts: Vec<String>,
}

impl EgressPolicy {
    /// Create an explicit policy. Invalid/empty allowlist values cannot broaden
    /// access because entries are compared only as exact normalized hosts.
    pub fn new(mode: EgressMode, allow_hosts: impl IntoIterator<Item = String>) -> Self {
        let mut hosts: Vec<String> = allow_hosts
            .into_iter()
            .map(|host| normalize_host(&host))
            .filter(|host| !host.is_empty())
            .collect();
        hosts.sort();
        hosts.dedup();
        Self {
            mode,
            allow_hosts: hosts,
        }
    }

    pub fn mode(&self) -> EgressMode {
        self.mode
    }

    /// The canonical exact-match host allowlist.
    pub fn allow_hosts(&self) -> &[String] {
        &self.allow_hosts
    }

    /// Refuse unsupported schemes and metadata-address literals, then apply
    /// the selected mode to the URL's top-level host.
    pub fn check(&self, url: &Url) -> Result<(), EgressRefusal> {
        match url.scheme() {
            "http" | "https" => {}
            scheme => return Err(EgressRefusal::Scheme(scheme.to_owned())),
        }

        let raw_host = url
            .host_str()
            .ok_or_else(|| EgressRefusal::HostNotAllowed("<missing host>".to_owned()))?;
        let host = normalize_host(raw_host);

        if host_ip(&host).is_some_and(is_metadata_address) {
            return Err(EgressRefusal::MetadataAddress(host));
        }

        match self.mode {
            EgressMode::Public => Ok(()),
            EgressMode::LocalOnly
                if is_loopback_host(&host)
                    || self.allow_hosts.iter().any(|entry| entry == &host) =>
            {
                Ok(())
            }
            EgressMode::LocalOnly => Err(EgressRefusal::HostNotAllowed(host)),
        }
    }
}

impl Default for EgressPolicy {
    fn default() -> Self {
        Self::new(EgressMode::Public, Vec::new())
    }
}

/// A typed refusal to navigate to a URL.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum EgressRefusal {
    /// The URL scheme is not one of the supported browser schemes.
    #[error("browser URL scheme is not allowed: {0}")]
    Scheme(String),
    /// Local-only mode did not allow the URL host.
    #[error("browser host is not allowed by local_only policy: {0}")]
    HostNotAllowed(String),
    /// Link-local or cloud metadata address literals are always refused.
    #[error("browser metadata address is always refused: {0}")]
    MetadataAddress(String),
}

fn normalize_host(host: &str) -> String {
    let host = host.trim_end_matches('.');
    let host = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host);
    host.to_ascii_lowercase()
}

fn host_ip(host: &str) -> Option<IpAddr> {
    host.parse().ok()
}

fn is_loopback_host(host: &str) -> bool {
    if let Some(address) = host_ip(host) {
        return address.is_loopback();
    }
    host == "localhost" || host.ends_with(".localhost")
}

fn is_metadata_address(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => {
            let octets = address.octets();
            octets[0] == 169 && octets[1] == 254
        }
        IpAddr::V6(address) => {
            let octets = address.octets();
            if octets[..10].iter().all(|byte| *byte == 0)
                && octets[10] == 0xff
                && octets[11] == 0xff
            {
                let mapped = Ipv4Addr::new(octets[12], octets[13], octets[14], octets[15]);
                return is_metadata_address(IpAddr::V4(mapped));
            }
            address.segments()[0] & 0xffc0 == 0xfe80
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(value: &str) -> Url {
        Url::parse(value).expect("test URL must parse")
    }

    #[test]
    fn default_policy_is_public_and_does_not_block_private_lan_hosts() {
        let policy = EgressPolicy::default();
        assert_eq!(policy.mode(), EgressMode::Public);
        assert!(policy.check(&url("https://example.com")).is_ok());
        assert!(policy.check(&url("http://10.1.2.3")).is_ok());
        assert!(policy.check(&url("http://127.0.0.1:5173")).is_ok());
    }

    #[test]
    fn non_http_schemes_are_refused_by_name() {
        let policy = EgressPolicy::default();
        assert_eq!(
            policy.check(&url("file:///etc/passwd")),
            Err(EgressRefusal::Scheme("file".to_owned()))
        );
    }

    #[test]
    fn ipv4_link_local_metadata_is_refused_in_every_mode() {
        for policy in [
            EgressPolicy::default(),
            EgressPolicy::new(EgressMode::LocalOnly, Vec::new()),
        ] {
            assert!(matches!(
                policy.check(&url("http://169.254.169.254/latest/meta-data")),
                Err(EgressRefusal::MetadataAddress(host)) if host == "169.254.169.254"
            ));
        }
    }

    #[test]
    fn ipv6_link_local_and_mapped_metadata_are_refused() {
        let policy = EgressPolicy::default();
        assert!(matches!(
            policy.check(&url("http://[fe80::1]/")),
            Err(EgressRefusal::MetadataAddress(host)) if host == "fe80::1"
        ));
        assert!(matches!(
            policy.check(&url("http://[::ffff:169.254.169.254]/")),
            Err(EgressRefusal::MetadataAddress(_))
        ));
    }

    #[test]
    fn local_only_allows_loopback_addresses_and_localhost_names() {
        let policy = EgressPolicy::new(EgressMode::LocalOnly, Vec::new());
        assert!(policy.check(&url("http://127.0.0.1:5173")).is_ok());
        assert!(policy.check(&url("http://[::1]:5173")).is_ok());
        assert!(policy.check(&url("http://LOCALHOST.:5173")).is_ok());
        assert!(policy.check(&url("http://preview.localhost:5173")).is_ok());
    }

    #[test]
    fn local_only_requires_an_exact_allowlisted_host_match() {
        let policy = EgressPolicy::new(EgressMode::LocalOnly, vec!["Example.COM.".to_owned()]);
        assert!(policy.check(&url("https://example.com")).is_ok());
        assert_eq!(
            policy.check(&url("https://sub.example.com")),
            Err(EgressRefusal::HostNotAllowed("sub.example.com".to_owned()))
        );
        assert_eq!(
            policy.check(&url("https://not-allowlisted.invalid")),
            Err(EgressRefusal::HostNotAllowed(
                "not-allowlisted.invalid".to_owned()
            ))
        );
    }

    #[test]
    fn an_allowlisted_private_ip_is_explicitly_reachable_locally() {
        let policy = EgressPolicy::new(EgressMode::LocalOnly, vec!["192.168.1.5".to_owned()]);
        assert!(policy.check(&url("http://192.168.1.5:8080")).is_ok());
    }
}
