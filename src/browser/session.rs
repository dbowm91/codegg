//! Session-keyed Chromium sessions. Browser processes are always started and
//! terminated through ManagedProcessService; this module owns only the CDP
//! connection and browser-specific state.

use std::collections::HashMap;
use std::ffi::OsString;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chromiumoxide::browser::Browser;
use chromiumoxide::page::Page;
use futures_util::StreamExt;
use once_cell::sync::Lazy;
use tokio::sync::Mutex;

use codegg_config::schema::{BrowserConfig, BrowserEgressConfig};

use super::policy::{EgressMode, EgressPolicy};
use super::provision;
use crate::managed_process::{
    EnvironmentPolicy, ManagedProcessChild, ManagedProcessRequest, ManagedProcessService,
    ProcessProvenance,
};

const DEFAULT_IDLE_TIMEOUT_SECS: u64 = 300;
const MAX_IDLE_TIMEOUT_SECS: u64 = 3_600;
const BROWSER_START_TIMEOUT: Duration = Duration::from_secs(15);
const DEVTOOLS_ACTIVE_PORT: &str = "DevToolsActivePort";

static SESSIONS: Lazy<Mutex<HashMap<String, Arc<Mutex<BrowserSession>>>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

/// Browser state associated with one host-issued session identity.
pub(crate) struct BrowserSession {
    config: Option<BrowserConfig>,
    last_used: Instant,
    browser: Option<Browser>,
    handler: Option<tokio::task::JoinHandle<()>>,
    child: Option<ManagedProcessChild>,
    control_port: Option<u16>,
    page: Option<Page>,
    profile: Option<tempfile::TempDir>,
}

impl BrowserSession {
    fn new(config: Option<BrowserConfig>) -> Self {
        Self {
            config,
            last_used: Instant::now(),
            browser: None,
            handler: None,
            child: None,
            control_port: None,
            page: None,
            profile: None,
        }
    }

    pub(crate) fn touch(&mut self) {
        self.last_used = Instant::now();
    }

    pub(crate) async fn page(
        &mut self,
        ctx: &crate::tool::backend::ToolExecutionContext,
    ) -> Result<&Page, String> {
        self.touch();
        if self.browser.is_none() {
            self.start(ctx).await?;
        }
        if self.page.is_none() {
            let page = self
                .browser
                .as_ref()
                .ok_or_else(|| "browser connection is unavailable".to_owned())?
                .new_page("about:blank")
                .await
                .map_err(|error| format!("create browser page: {error}"))?;
            page.add_init_script(CONSOLE_AND_NETWORK_INIT.to_owned())
                .await
                .map_err(|error| format!("install bounded page diagnostics: {error}"))?;
            self.page = Some(page);
        }
        self.page
            .as_ref()
            .ok_or_else(|| "browser page is unavailable".to_owned())
    }

    /// The page this session already opened, without creating one.
    pub(crate) fn open_page(&mut self) -> Option<&Page> {
        self.touch();
        self.page.as_ref()
    }

    async fn start(
        &mut self,
        ctx: &crate::tool::backend::ToolExecutionContext,
    ) -> Result<(), String> {
        let headless_arg = headless_argument(self.config.as_ref())?;
        let resolved = provision::resolve(self.config.as_ref())?;
        let profile = browser_profile_dir()?;
        let profile_path = profile.path().to_path_buf();
        let mut argv = vec![
            resolved.path.as_os_str().to_owned(),
            OsString::from("--remote-debugging-address=127.0.0.1"),
            OsString::from("--remote-debugging-port=0"),
            OsString::from(format!("--user-data-dir={}", profile_path.display())),
            OsString::from("--no-first-run"),
            OsString::from("--no-default-browser-check"),
            OsString::from("--disable-background-networking"),
        ];
        if let Some(headless) = headless_arg {
            argv.push(OsString::from(headless));
        }
        let mut request = ManagedProcessRequest::new(
            argv,
            profile_path.clone(),
            ProcessProvenance::new("browser-session", "managed-chromium"),
        );
        request.process_kind = codegg_core::process_admission::ProcessKind::ManagedProcess;
        request.environment_policy =
            EnvironmentPolicy::sanitized().with_var("HOME", profile_path.as_os_str().to_owned());
        request.process_admission = ctx.process_admission.clone();
        request.execution_authorization = ctx.execution_authorization.clone();
        request.cancellation = ctx.cancellation.clone().unwrap_or_default();

        let child = ManagedProcessService::spawn_persistent(request)
            .await
            .map_err(|error| format!("launch browser through ManagedProcessService: {error}"))?;
        let active_port = profile_path.join(DEVTOOLS_ACTIVE_PORT);
        let deadline = tokio::time::Instant::now() + BROWSER_START_TIMEOUT;
        let endpoint = loop {
            if let Ok(contents) = tokio::fs::read_to_string(&active_port).await {
                if let Some(endpoint) = parse_devtools_active_port(&contents) {
                    break endpoint;
                }
            }
            if child.id().is_none() {
                return Err(
                    "managed browser exited before creating its private DevTools endpoint"
                        .to_owned(),
                );
            }
            if tokio::time::Instant::now() >= deadline {
                return Err("managed browser did not create its private DevTools endpoint within 15 seconds".to_owned());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        let control_port = devtools_port(&endpoint).ok_or_else(|| {
            "managed browser created an invalid private DevTools endpoint".to_owned()
        })?;
        let (browser, mut handler) = Browser::connect(endpoint)
            .await
            .map_err(|_| "connect to private browser DevTools endpoint failed".to_owned())?;
        let handler_task = tokio::spawn(async move {
            while let Some(message) = handler.next().await {
                if message.is_err() {
                    break;
                }
            }
        });
        self.child = Some(child);
        self.control_port = Some(control_port);
        self.profile = Some(profile);
        self.browser = Some(browser);
        self.handler = Some(handler_task);
        Ok(())
    }

    pub(crate) async fn shutdown(&mut self) {
        self.page.take();
        if let Some(browser) = self.browser.as_mut() {
            let _ = browser.close().await;
        }
        self.browser.take();
        self.control_port = None;
        if let Some(handler) = self.handler.take() {
            handler.abort();
        }
        if let Some(mut child) = self.child.take() {
            let _ = child.terminate().await;
        }
        self.profile.take();
    }
}

fn headless_argument(config: Option<&BrowserConfig>) -> Result<Option<&'static str>, String> {
    match config.and_then(|config| config.headless.as_deref()) {
        None | Some("true") | Some("new") => Ok(Some("--headless=new")),
        Some("legacy") => Ok(Some("--headless")),
        Some("false") => Ok(None),
        Some(other) => Err(format!(
            "unknown browser headless value {other}; use true, new, legacy, or false"
        )),
    }
}

const CONSOLE_AND_NETWORK_INIT: &str = r#"(() => {
  if (window.__codeggBrowserLog) return;
  const state = window.__codeggBrowserLog = { console: [], network: [] };
  const cap = (list, value) => { list.push(value); if (list.length > 100) list.shift(); };
  for (const level of ['log', 'info', 'warn', 'error', 'debug']) {
    const original = console[level].bind(console);
    console[level] = (...args) => {
      try { cap(state.console, { level, message: args.map(String).join(' ').slice(0, 500) }); } catch (_) {}
      return original(...args);
    };
  }
  const originalFetch = window.fetch;
  window.fetch = async (...args) => {
    const url = String(args[0] && args[0].url ? args[0].url : args[0]);
    try {
      const response = await originalFetch(...args);
      cap(state.network, { method: 'fetch', url: url.slice(0, 1000), status: response.status });
      return response;
    } catch (error) {
      cap(state.network, { method: 'fetch', url: url.slice(0, 1000), error: String(error).slice(0, 300) });
      throw error;
    }
  };
})()"#;

/// Return the per-session browser state, creating only the private state
/// holder. Chromium itself is still started lazily on first browser action.
pub(crate) async fn get_session(
    session_id: &str,
    config: Option<&BrowserConfig>,
) -> Result<Arc<Mutex<BrowserSession>>, String> {
    if session_id.is_empty() {
        return Err("browser tools require a host-provided session id".to_owned());
    }
    let idle_secs = config
        .and_then(|config| config.idle_timeout_secs)
        .unwrap_or(DEFAULT_IDLE_TIMEOUT_SECS)
        .clamp(1, MAX_IDLE_TIMEOUT_SECS);
    let timeout = Duration::from_secs(idle_secs);
    let (session, inserted) = {
        let mut sessions = SESSIONS.lock().await;
        if let Some(session) = sessions.get(session_id) {
            (Arc::clone(session), false)
        } else {
            let session = Arc::new(Mutex::new(BrowserSession::new(config.cloned())));
            sessions.insert(session_id.to_owned(), Arc::clone(&session));
            (session, true)
        }
    };
    if inserted {
        spawn_idle_reaper(session_id.to_owned(), Arc::clone(&session), timeout);
    }
    Ok(session)
}

pub(crate) async fn close_session(session_id: &str) {
    let session = SESSIONS.lock().await.remove(session_id);
    if let Some(session) = session {
        session.lock().await.shutdown().await;
    }
}

pub(crate) async fn control_port(session_id: &str) -> Option<u16> {
    let session = { SESSIONS.lock().await.get(session_id).cloned() }?;
    let port = session.lock().await.control_port;
    port
}

#[cfg(all(test, feature = "browser-real-chrome-tests"))]
#[derive(Debug, Clone)]
pub(crate) struct TestSessionState {
    pub profile_path: Option<std::path::PathBuf>,
    pub process_id: Option<u32>,
    pub control_port: Option<u16>,
}

#[cfg(all(test, feature = "browser-real-chrome-tests"))]
pub(crate) async fn inspect_test_session(session_id: &str) -> Option<TestSessionState> {
    let session = { SESSIONS.lock().await.get(session_id).cloned() }?;
    let state = session.lock().await;
    Some(TestSessionState {
        profile_path: state
            .profile
            .as_ref()
            .map(|profile| profile.path().to_path_buf()),
        process_id: state.child.as_ref().and_then(ManagedProcessChild::id),
        control_port: state.control_port,
    })
}

fn spawn_idle_reaper(session_id: String, session: Arc<Mutex<BrowserSession>>, timeout: Duration) {
    let interval = (timeout / 4).max(Duration::from_secs(1));
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(interval).await;
            let mut state = session.lock().await;
            if state.last_used.elapsed() < timeout {
                continue;
            }
            state.shutdown().await;
            drop(state);
            let mut sessions = SESSIONS.lock().await;
            if sessions
                .get(&session_id)
                .is_some_and(|current| Arc::ptr_eq(current, &session))
            {
                sessions.remove(&session_id);
            }
            break;
        }
    });
}

fn browser_profile_dir() -> Result<tempfile::TempDir, String> {
    let base = dirs::data_local_dir()
        .or_else(dirs::data_dir)
        .ok_or_else(|| "cannot resolve the CodeGG browser profile directory".to_owned())?
        .join("codegg")
        .join("browser-profiles");
    std::fs::create_dir_all(&base)
        .map_err(|error| format!("create private browser profile root: {error}"))?;
    tempfile::Builder::new()
        .prefix("session-")
        .tempdir_in(base)
        .map_err(|error| format!("create private browser profile: {error}"))
}

fn parse_devtools_active_port(contents: &str) -> Option<String> {
    let mut lines = contents.lines();
    let port: u16 = lines.next()?.parse().ok()?;
    let path = lines.next()?;
    if !path.starts_with("/devtools/browser/") || path.contains('\r') || path.contains('\n') {
        return None;
    }
    Some(format!("ws://127.0.0.1:{port}{path}"))
}

fn devtools_port(endpoint: &str) -> Option<u16> {
    endpoint
        .strip_prefix("ws://127.0.0.1:")?
        .split_once('/')?
        .0
        .parse()
        .ok()
}

/// Resolve the typed egress settings currently supported by browser tools.
pub(crate) fn egress_policy(config: Option<&BrowserConfig>) -> EgressPolicy {
    let mode = match config.and_then(|config| config.egress) {
        Some(BrowserEgressConfig::LocalOnly) => EgressMode::LocalOnly,
        Some(BrowserEgressConfig::Public) | None => EgressMode::Public,
    };
    EgressPolicy::new(
        mode,
        config
            .and_then(|config| config.allow_hosts.clone())
            .unwrap_or_default(),
    )
}

/// Parse a configured viewport such as 1280x800 with bounded dimensions.
pub(crate) fn parse_viewport(value: Option<&str>) -> Result<(u32, u32), String> {
    let value = value.unwrap_or("1280x800");
    let (width, height) = value
        .split_once('x')
        .ok_or_else(|| format!("invalid browser viewport {value}; expected WIDTHxHEIGHT"))?;
    let width = width
        .parse::<u32>()
        .map_err(|_| format!("invalid browser viewport width {width}"))?;
    let height = height
        .parse::<u32>()
        .map_err(|_| format!("invalid browser viewport height {height}"))?;
    if !(100..=4_000).contains(&width) || !(100..=4_000).contains(&height) {
        return Err("browser viewport dimensions must be between 100 and 4000 pixels".to_owned());
    }
    Ok((width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devtools_endpoint_is_built_from_the_private_port_file() {
        assert_eq!(
            parse_devtools_active_port("9222\n/devtools/browser/test-id\n").as_deref(),
            Some("ws://127.0.0.1:9222/devtools/browser/test-id")
        );
        assert!(parse_devtools_active_port("9222\nhttp://bad").is_none());
        assert!(parse_devtools_active_port("not-a-port\n/devtools/browser/id").is_none());
    }

    #[test]
    fn viewport_parsing_is_bounded_and_named() {
        assert_eq!(parse_viewport(Some("1280x800")), Ok((1280, 800)));
        assert!(parse_viewport(Some("9000x800")).is_err());
        assert!(parse_viewport(Some("bad")).unwrap_err().contains("bad"));
    }

    #[test]
    fn config_selects_public_or_exact_allowlisted_browser_egress() {
        let public = BrowserConfig {
            egress: Some(BrowserEgressConfig::Public),
            ..BrowserConfig::default()
        };
        let local = BrowserConfig {
            egress: Some(BrowserEgressConfig::LocalOnly),
            allow_hosts: Some(vec!["allowed.example".to_owned()]),
            ..BrowserConfig::default()
        };
        let public_policy = egress_policy(Some(&public));
        let local_policy = egress_policy(Some(&local));
        assert!(public_policy
            .check(&url::Url::parse("https://other.example").expect("URL"))
            .is_ok());
        assert!(local_policy
            .check(&url::Url::parse("https://allowed.example").expect("URL"))
            .is_ok());
        assert!(local_policy
            .check(&url::Url::parse("https://other.example").expect("URL"))
            .is_err());
    }

    #[test]
    fn unknown_headless_value_is_refused_by_name() {
        let config = BrowserConfig {
            headless: Some("surprise".to_owned()),
            ..BrowserConfig::default()
        };
        let error = headless_argument(Some(&config)).expect_err("unknown mode refused");
        assert!(error.contains("surprise"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn browser_session_holders_are_per_session_and_lazy() {
        let first = get_session("surface-test-session-one", None)
            .await
            .expect("first session");
        let first_again = get_session("surface-test-session-one", None)
            .await
            .expect("same session");
        let second = get_session("surface-test-session-two", None)
            .await
            .expect("second session");
        assert!(Arc::ptr_eq(&first, &first_again));
        assert!(!Arc::ptr_eq(&first, &second));
        assert!(first.lock().await.browser.is_none());
        assert!(first.lock().await.child.is_none());
        close_session("surface-test-session-one").await;
        close_session("surface-test-session-two").await;
    }

    #[test]
    fn each_browser_profile_is_unique() {
        let one = browser_profile_dir().expect("first profile");
        let two = browser_profile_dir().expect("second profile");
        assert_ne!(one.path(), two.path());
        assert_eq!(one.path().parent(), two.path().parent());
    }
}
