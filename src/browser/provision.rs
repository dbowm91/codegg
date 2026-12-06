use std::fs::{self, File};
use std::io::Read;

#[cfg(test)]
std::thread_local! {
    static MANAGED_ROOT_OVERRIDE: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
    static INSTALL_CALL_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) struct ManagedRootOverride(Option<PathBuf>);

#[cfg(test)]
impl ManagedRootOverride {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self(MANAGED_ROOT_OVERRIDE.with(|current| current.replace(Some(root))))
    }
}

#[cfg(test)]
impl Drop for ManagedRootOverride {
    fn drop(&mut self) {
        MANAGED_ROOT_OVERRIDE.with(|current| {
            current.replace(self.0.take());
        });
    }
}

#[cfg(test)]
pub(crate) fn install_call_count() -> usize {
    INSTALL_CALL_COUNT.with(std::cell::Cell::get)
}
use std::path::{Path, PathBuf};
use std::process::Command;

use codegg_config::schema::BrowserConfig;
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinarySource {
    Configured,
    SystemChrome,
    Managed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedBrowser {
    pub path: PathBuf,
    pub source: BinarySource,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserResolutionStatus {
    pub configured: Option<PathBuf>,
    pub system_chrome: Vec<PathBuf>,
    pub managed: PathBuf,
    pub resolved: Option<ResolvedBrowser>,
}

#[derive(Debug, Clone, Copy)]
pub struct PinnedShell {
    pub version: Option<&'static str>,
    pub platform_urls: &'static [(&'static str, &'static str)],
    pub digests: &'static [(&'static str, &'static str)],
}

pub const PINNED_SHELL: PinnedShell = PinnedShell {
    version: Some("158.0.8127.107"),
    platform_urls: &[(
        "mac-arm64",
        "https://storage.googleapis.com/chrome-for-testing-public/158.0.8127.107/mac-arm64/chrome-headless-shell-mac-arm64.zip",
    )],
    digests: &[(
        "mac-arm64",
        "9ab7c86e4bee7ad5d0d6ae4eb7f23ebf82392cb404ed1e92664095bd152265e7",
    )],
};

impl PinnedShell {
    fn url_for_platform(&self, platform: &str) -> Option<&'static str> {
        self.platform_urls
            .iter()
            .find(|(candidate, _)| *candidate == platform)
            .map(|(_, url)| *url)
    }

    fn digest_for_platform(&self, platform: &str) -> Option<&'static str> {
        self.digests
            .iter()
            .find(|(candidate, _)| *candidate == platform)
            .map(|(_, digest)| *digest)
    }
}

impl BrowserResolutionStatus {
    pub fn report(&self) -> String {
        let configured = self
            .configured
            .as_ref()
            .map(|path| format!("{} ({})", display(path), exists(path)))
            .unwrap_or_else(|| "not configured".to_owned());
        let system = self
            .system_chrome
            .iter()
            .map(|path| format!("{} ({})", display(path), exists(path)))
            .collect::<Vec<_>>()
            .join(", ");
        let chosen = self
            .resolved
            .as_ref()
            .map(|resolved| format!("{:?}: {}", resolved.source, display(&resolved.path)))
            .unwrap_or_else(|| {
                "none; no verified managed shell; run codegg browser install".to_owned()
            });
        let pin = current_platform()
            .and_then(|platform| {
                PINNED_SHELL
                    .digest_for_platform(platform)
                    .map(|digest| format!("{platform} SHA-256 {digest}"))
            })
            .unwrap_or_else(|| "not available for this platform".to_owned());
        format!(
            "Browser candidates (availability does not imply a verified pin):\nConfigured: {configured}\nSystem Chrome: {system}\nManaged: {} ({})\nResolved: {chosen}\nPinned archive SHA-256: {pin}",
            display(&self.managed),
            exists(&self.managed)
        )
    }
}

pub fn status(config: Option<&BrowserConfig>) -> BrowserResolutionStatus {
    let configured = config
        .and_then(|config| config.executable.as_deref())
        .map(PathBuf::from);
    let system_chrome = system_chrome_candidates();
    let managed = managed_shell_path();
    // Configured/system paths remain untrusted candidates. The managed shell
    // is eligible only when its retained archive still matches the pinned hash.
    let resolved = current_platform().and_then(|platform| {
        let digest = PINNED_SHELL.digest_for_platform(platform)?;
        let path = managed_shell_path();
        let archive = managed_shell_archive_path(platform);
        (is_file(&path) && sha256_matches(&archive, digest)).then_some(ResolvedBrowser {
            path,
            source: BinarySource::Managed,
        })
    });
    BrowserResolutionStatus {
        configured,
        system_chrome,
        managed,
        resolved,
    }
}

pub fn resolve(config: Option<&BrowserConfig>) -> Result<ResolvedBrowser, String> {
    status(config).resolved.ok_or_else(|| {
        "browser launch is unavailable: no verified managed shell is installed; run codegg browser install".to_owned()
    })
}

pub fn install() -> Result<PathBuf, String> {
    #[cfg(test)]
    INSTALL_CALL_COUNT.with(|count| count.set(count.get() + 1));
    let platform = current_platform().ok_or_else(|| {
        "codegg browser install has no pinned Chrome-for-Testing shell for this platform (currently mac-arm64)".to_owned()
    })?;
    let url = PINNED_SHELL
        .url_for_platform(platform)
        .ok_or_else(|| format!("no pinned Chrome-for-Testing URL for {platform}"))?;
    let expected_digest = PINNED_SHELL
        .digest_for_platform(platform)
        .ok_or_else(|| format!("no pinned Chrome-for-Testing digest for {platform}"))?;
    if let Some(resolved) = status(None).resolved {
        return Ok(resolved.path);
    }

    let root = managed_browser_root();
    fs::create_dir_all(&root).map_err(|error| {
        format!(
            "create managed browser directory {}: {error}",
            root.display()
        )
    })?;
    let staging = tempfile::Builder::new()
        .prefix(".codegg-browser-install-")
        .tempdir_in(&root)
        .map_err(|error| format!("create browser install staging directory: {error}"))?;
    let archive_path = staging.path().join("chrome-headless-shell.zip");
    let download = Command::new("curl")
        .args([
            "--fail",
            "--location",
            "--silent",
            "--show-error",
            "--max-filesize",
            "268435456",
            "--output",
        ])
        .arg(&archive_path)
        .arg(url)
        .output()
        .map_err(|error| format!("start Chrome-for-Testing download with curl: {error}"))?;
    if !download.status.success() {
        return Err(format!(
            "download pinned Chrome-for-Testing shell failed (curl exit {:?}): {}",
            download.status.code(),
            String::from_utf8_lossy(&download.stderr).trim()
        ));
    }
    let actual_digest = sha256_file(&archive_path)?;
    if actual_digest != expected_digest {
        return Err(format!(
            "downloaded Chrome-for-Testing shell SHA-256 mismatch: expected {expected_digest}, got {actual_digest}"
        ));
    }

    let unpacked = staging.path().join("unpacked");
    fs::create_dir(&unpacked)
        .map_err(|error| format!("create browser extraction directory: {error}"))?;
    let extract = Command::new("ditto")
        .args(["-x", "-k"])
        .arg(&archive_path)
        .arg(&unpacked)
        .output()
        .map_err(|error| format!("start macOS ditto for browser extraction: {error}"))?;
    if !extract.status.success() {
        return Err(format!(
            "extract pinned Chrome-for-Testing shell failed (ditto exit {:?}): {}",
            extract.status.code(),
            String::from_utf8_lossy(&extract.stderr).trim()
        ));
    }

    let extracted_dir = unpacked.join(format!("chrome-headless-shell-{platform}"));
    let extracted_binary = extracted_dir.join("chrome-headless-shell");
    if !is_file(&extracted_binary) {
        return Err(format!(
            "pinned Chrome-for-Testing archive did not contain {}",
            extracted_binary.display()
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(&extracted_binary)
            .map_err(|error| format!("inspect extracted browser executable: {error}"))?
            .permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&extracted_binary, permissions)
            .map_err(|error| format!("set browser executable permissions: {error}"))?;
    }

    let installed_dir = managed_shell_path()
        .parent()
        .ok_or_else(|| "managed browser executable has no parent directory".to_owned())?
        .to_path_buf();
    if installed_dir.exists() {
        fs::remove_dir_all(&installed_dir)
            .map_err(|error| format!("replace managed browser directory: {error}"))?;
    }
    let installed_archive = managed_shell_archive_path(platform);
    if installed_archive.exists() {
        fs::remove_file(&installed_archive)
            .map_err(|error| format!("replace managed browser archive: {error}"))?;
    }
    fs::rename(&extracted_dir, &installed_dir)
        .map_err(|error| format!("install extracted browser directory: {error}"))?;
    fs::rename(&archive_path, &installed_archive)
        .map_err(|error| format!("retain verified browser archive: {error}"))?;
    let installed = managed_shell_path();
    if !is_file(&installed) || !sha256_matches(&installed_archive, expected_digest) {
        return Err("installed managed browser failed its post-install verification".to_owned());
    }
    Ok(installed)
}

fn managed_browser_root() -> PathBuf {
    #[cfg(test)]
    if let Some(root) = MANAGED_ROOT_OVERRIDE.with(|current| current.borrow().clone()) {
        return root;
    }
    let base = dirs::data_dir().unwrap_or_else(std::env::temp_dir);
    base.join("codegg").join("browser")
}

fn managed_shell_path() -> PathBuf {
    let executable = if cfg!(windows) {
        "chrome-headless-shell.exe"
    } else {
        "chrome-headless-shell"
    };
    let Some(platform) = current_platform() else {
        return managed_browser_root().join(executable);
    };
    managed_browser_root()
        .join(format!("chrome-headless-shell-{platform}"))
        .join(executable)
}

fn managed_shell_archive_path(platform: &str) -> PathBuf {
    managed_browser_root().join(format!("chrome-headless-shell-{platform}.zip"))
}

fn current_platform() -> Option<&'static str> {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        Some("mac-arm64")
    }
    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    {
        None
    }
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path)
        .map_err(|error| format!("read browser archive {}: {error}", path.display()))?;
    let mut digest = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let count = file
            .read(&mut buffer)
            .map_err(|error| format!("hash browser archive {}: {error}", path.display()))?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    Ok(format!("{:x}", digest.finalize()))
}

fn sha256_matches(path: &Path, expected: &str) -> bool {
    sha256_file(path).is_ok_and(|actual| actual == expected)
}

fn system_chrome_candidates() -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        vec![PathBuf::from(
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        )]
    }
    #[cfg(target_os = "windows")]
    {
        Vec::new()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        vec![
            PathBuf::from("/usr/bin/google-chrome"),
            PathBuf::from("/usr/bin/chromium"),
            PathBuf::from("/usr/bin/chromium-browser"),
        ]
    }
}

fn display(path: &Path) -> String {
    path.display().to_string()
}

fn is_file(path: &Path) -> bool {
    path.is_file()
}

fn exists(path: &Path) -> &'static str {
    if is_file(path) {
        "present"
    } else {
        "missing"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_manifest_records_the_downloaded_cft_mac_arm64_archive() {
        assert_eq!(PINNED_SHELL.version, Some("158.0.8127.107"));
        assert_eq!(
            PINNED_SHELL.url_for_platform("mac-arm64"),
            Some("https://storage.googleapis.com/chrome-for-testing-public/158.0.8127.107/mac-arm64/chrome-headless-shell-mac-arm64.zip")
        );
        assert_eq!(
            PINNED_SHELL.digest_for_platform("mac-arm64"),
            Some("9ab7c86e4bee7ad5d0d6ae4eb7f23ebf82392cb404ed1e92664095bd152265e7")
        );
        assert_eq!(PINNED_SHELL.platform_urls.len(), PINNED_SHELL.digests.len());
    }

    #[test]
    fn an_existing_configured_chrome_is_not_a_verified_pin() {
        let directory = tempfile::tempdir().expect("candidate directory");
        let candidate = directory.path().join("chrome");
        std::fs::write(&candidate, b"local candidate").expect("candidate file");
        let config = BrowserConfig {
            executable: Some(candidate.to_string_lossy().into_owned()),
            ..BrowserConfig::default()
        };
        let status = status(Some(&config));
        assert_eq!(status.configured.as_deref(), Some(candidate.as_path()));
        assert!(status.report().contains("does not imply a verified pin"));
        if let Some(resolved) = status.resolved.as_ref() {
            assert_eq!(resolved.source, BinarySource::Managed);
            assert_ne!(resolved.path, candidate);
        }
        match resolve(Some(&config)) {
            Ok(resolved) => {
                assert_eq!(resolved.source, BinarySource::Managed);
                assert_ne!(resolved.path, candidate);
            }
            Err(error) => assert!(error.contains("codegg browser install")),
        }
    }
}
