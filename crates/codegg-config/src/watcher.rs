use notify::{Config as NotifyConfig, Event, RecommendedWatcher, RecursiveMode, Watcher};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::sleep;

use crate::error::{AppError, ConfigError};
use crate::paths::resolve_config_paths;
use crate::schema::{Config, WatcherConfig};

pub struct ConfigWatcher {
    watcher: Option<RecommendedWatcher>,
    rx: mpsc::Receiver<()>,
    tx: mpsc::Sender<()>,
    watched_paths: Vec<PathBuf>,
    started: bool,
    debounce_duration: Duration,
    last_hash: Option<u64>,
    ignore_patterns: Vec<String>,
}

impl ConfigWatcher {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel(32);
        Self {
            watcher: None,
            rx,
            tx,
            watched_paths: Vec::new(),
            started: false,
            debounce_duration: Duration::from_millis(500),
            last_hash: None,
            ignore_patterns: Vec::new(),
        }
    }

    pub fn with_config(mut self, config: &WatcherConfig) -> Self {
        if let Some(ms) = config.debounce_duration_ms {
            self.debounce_duration = Duration::from_millis(ms);
        }
        if let Some(ignore) = &config.ignore {
            self.ignore_patterns = ignore.clone();
        }
        self
    }

    pub async fn start(&mut self) -> Result<(), AppError> {
        if self.started {
            return Ok(());
        }
        let paths = Self::collect_config_paths();
        if paths.is_empty() {
            return Err(AppError::Config(ConfigError::Watch(
                "no config files found to watch".to_string(),
            )));
        }

        let tx = self.tx.clone();
        let ignore_patterns = self.ignore_patterns.clone();
        let mut watcher = RecommendedWatcher::new(
            move |res: Result<Event, notify::Error>| {
                if let Ok(event) = res {
                    if event.kind.is_modify() || event.kind.is_create() {
                        let ignored = event.paths.iter().any(|path| {
                            let p = path.to_string_lossy();
                            ignore_patterns.iter().any(|pattern| p.contains(pattern))
                        });
                        if !ignored {
                            let _ = tx.blocking_send(());
                        }
                    }
                }
            },
            NotifyConfig::default(),
        )
        .map_err(|e| AppError::Config(ConfigError::Watch(e.to_string())))?;

        for path in &paths {
            let parent = path.parent().unwrap_or_else(|| Path::new("."));
            if parent.exists() {
                let _ = watcher.watch(parent, RecursiveMode::NonRecursive);
            }
        }

        self.watched_paths = paths;
        self.watcher = Some(watcher);
        self.started = true;
        Ok(())
    }

    pub async fn recv(&mut self) -> Option<Result<Config, AppError>> {
        while let Some(()) = self.rx.recv().await {
            sleep(self.debounce_duration).await;

            while let Ok(()) = self.rx.try_recv() {}

            let first_hash = Self::compute_config_hash();
            sleep(Duration::from_millis(100)).await;
            let second_hash = Self::compute_config_hash();

            if first_hash != second_hash {
                continue;
            }

            if let Some(new_hash) = first_hash {
                if self.last_hash != Some(new_hash) {
                    self.last_hash = Some(new_hash);
                    return Some(Self::reload_config());
                }
            }
        }
        None
    }

    pub fn reload_now(&self) -> Result<Config, AppError> {
        Self::reload_config()
    }

    fn collect_config_paths() -> Vec<PathBuf> {
        resolve_config_paths()
    }

    fn compute_config_hash() -> Option<u64> {
        let paths = Self::collect_config_paths();
        if paths.is_empty() {
            return None;
        }

        let mut hasher = std::hash::DefaultHasher::new();
        for path in &paths {
            if let Ok(content) = std::fs::read(path) {
                content.hash(&mut hasher);
            }
        }
        Some(hasher.finish())
    }

    fn reload_config() -> Result<Config, AppError> {
        let paths = Self::collect_config_paths();
        if paths.is_empty() {
            return Ok(Config::default());
        }

        let configs: Result<Vec<_>, _> = paths
            .iter()
            .map(|p| {
                crate::paths::load_config(p)
                    .map_err(|e| AppError::Config(ConfigError::Watch(e.to_string())))
            })
            .collect();

        let configs = configs?;
        let mut config = crate::paths::merge_configs(&configs);

        config.migrate();

        if let Err(errors) = config.validate() {
            // Keep last-known-good behavior: refuse to hand out an
            // invalid config so consumers retain their previous one.
            tracing::warn!("config validation errors: {:?}", errors);
            return Err(AppError::Config(ConfigError::Watch(format!(
                "config validation failed: {errors:?}"
            ))));
        }

        crate::encryption::decrypt_provider_keys(&mut config)
            .map_err(|e| AppError::Config(ConfigError::Watch(e.to_string())))?;

        Ok(config)
    }
}

impl Default for ConfigWatcher {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_new_config_watcher() {
        let watcher = ConfigWatcher::new();
        assert!(!watcher.started);
        assert_eq!(watcher.debounce_duration, Duration::from_millis(500));
        assert!(watcher.ignore_patterns.is_empty());
    }

    #[test]
    fn test_with_config_debounce() {
        let watcher_config = WatcherConfig {
            ignore: Some(vec!["node_modules".to_string()]),
            debounce_duration_ms: Some(1000),
        };
        let watcher = ConfigWatcher::new().with_config(&watcher_config);
        assert_eq!(watcher.debounce_duration, Duration::from_millis(1000));
        assert_eq!(watcher.ignore_patterns, vec!["node_modules".to_string()]);
    }

    #[test]
    fn test_with_config_ignore_patterns() {
        let watcher_config = WatcherConfig {
            ignore: Some(vec![".git".to_string(), "target".to_string()]),
            debounce_duration_ms: None,
        };
        let watcher = ConfigWatcher::new().with_config(&watcher_config);
        assert_eq!(
            watcher.ignore_patterns,
            vec![".git".to_string(), "target".to_string()]
        );
    }

    #[test]
    fn test_default_debounce_is_500ms() {
        let watcher = ConfigWatcher::new();
        assert_eq!(watcher.debounce_duration, Duration::from_millis(500));
    }

    #[test]
    fn test_started_initially_false() {
        let watcher = ConfigWatcher::new();
        assert!(!watcher.started);
    }

    #[test]
    fn test_watched_paths_initially_empty() {
        let watcher = ConfigWatcher::new();
        assert!(watcher.watched_paths.is_empty());
    }

    /// The configuration watcher must reload a file that still carries
    /// the retired `chunk_timeout` key without error, and the key's presence
    /// must not change the effective configuration. The key is inert, not
    /// merely ignored on the first load.
    #[test]
    fn watcher_reloads_yaml_and_ignores_retired_config_keys() {
        const WITH_KEY: &str = r#"{
            "provider": {
                "retirement_demo": {
                    "base_url": "https://example.invalid/v1",
                    "chunk_timeout": 30
                }
            }
        }"#;
        const WITHOUT_KEY: &str = r#"{
            "provider": {
                "retirement_demo": {
                    "base_url": "https://example.invalid/v1"
                }
            }
        }"#;

        let dir = tempfile::tempdir().expect("temp config dir");
        let with_key = dir.path().join("with-key.jsonc");
        let without_key = dir.path().join("without-key.jsonc");
        std::fs::write(&with_key, WITH_KEY).expect("write key-bearing config");
        std::fs::write(&without_key, WITHOUT_KEY).expect("write key-free config");

        let _env = ConfigEnvGuard::new();
        let watcher = ConfigWatcher::new();
        _env.point_at(&with_key);
        let reloaded_with = watcher
            .reload_now()
            .expect("watcher reloads a key-bearing config file");
        _env.point_at(&without_key);
        let reloaded_without = watcher
            .reload_now()
            .expect("watcher reloads a key-free config file");

        // `assert!` rather than `assert_eq!`: the reloaded configuration also
        // carries whatever other config layers the host resolves, and a failed
        // comparison must not print them.
        assert!(
            reloaded_with == reloaded_without,
            "the retired `chunk_timeout` key must not change the effective configuration on reload"
        );

        let provider_with = reloaded_with
            .provider
            .as_ref()
            .and_then(|providers| providers.get("retirement_demo"))
            .expect("the key-bearing reload must keep the provider section");
        let provider_without = reloaded_without
            .provider
            .as_ref()
            .and_then(|providers| providers.get("retirement_demo"))
            .expect("the key-free reload must keep the provider section");
        assert_eq!(
            provider_with, provider_without,
            "the retired `chunk_timeout` key must be inert on reload, not carried into the schema"
        );
        {
            let dir = tempfile::tempdir().expect("temporary config directory");
            let path = dir.path().join("watcher.yml");
            std::fs::write(
                &path,
                r#"version: "1"
connections:
  watcher-local:
    provider_kind: local
    display_name: Watcher local
    endpoint: http://127.0.0.1:11434/v1
    tls_policy: optional
    scope: { kind: personal, owner: local-user }
"#,
            )
            .expect("write YAML config");

            _env.point_at(&path);
            let reloaded_yaml = watcher
                .reload_now()
                .expect("watcher reloads YAML through config discovery");
            assert!(
                reloaded_yaml
                    .connections
                    .as_ref()
                    .is_some_and(|connections| connections.contains_key("watcher-local")),
                "YAML declaration is present in the reloaded config"
            );
        }
    }

    /// The environment is process-global, so the tests that point
    /// `CODEGG_TUI_CONFIG` at a temporary file must not overlap -- not even
    /// with the other env-mutating tests in this crate, which take the same
    /// crate-wide lock.
    struct ConfigEnvGuard {
        _lock: std::sync::MutexGuard<'static, ()>,
        previous: Option<String>,
    }

    impl ConfigEnvGuard {
        fn new() -> Self {
            let lock = crate::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let previous = std::env::var("CODEGG_TUI_CONFIG").ok();
            Self {
                _lock: lock,
                previous,
            }
        }

        fn point_at(&self, path: &Path) {
            std::env::set_var("CODEGG_TUI_CONFIG", path);
        }
    }

    impl Drop for ConfigEnvGuard {
        fn drop(&mut self) {
            match self.previous.take() {
                Some(value) => std::env::set_var("CODEGG_TUI_CONFIG", value),
                None => std::env::remove_var("CODEGG_TUI_CONFIG"),
            }
        }
    }
}
