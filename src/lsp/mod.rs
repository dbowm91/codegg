//! LSP - Language Server Protocol integration.
//!
//! The actual client and service live in the `egglsp` crate. This
//! module is a **compatibility shim** that re-exports the entire
//! `egglsp` module tree so existing call sites that used
//! `crate::lsp::service::LspService` and
//! `crate::lsp::language::extension_to_language_id` continue to
//! work. New code should prefer direct `egglsp::...` imports. The
//! shim is intentionally narrow: a `From<egglsp::LspError>` for
//! `crate::error::LspError`, the legacy `Lsp` aggregator struct,
//! and the `crate::config::schema::LspConfig` → `egglsp::LspConfig`
//! `From` impl. See `architecture/lsp.md` for the shim's contract.

use std::path::Path;
use std::sync::Arc;

pub mod client {
    pub use egglsp::client::*;
}
pub mod catalog {
    pub use egglsp::catalog::*;
}
pub mod config {
    pub use egglsp::config::*;
}
pub mod diagnostics {
    pub use egglsp::diagnostics::*;
}
pub mod download {
    pub use egglsp::download::*;
}
pub mod edit {
    pub use egglsp::edit::*;
}
pub mod language {
    pub use egglsp::language::*;
}
pub mod launch {
    pub use egglsp::launch::*;
}
pub mod operations {
    pub use egglsp::operations::*;
}
pub mod root {
    pub use egglsp::root::*;
}
pub mod server {
    pub use egglsp::server::*;
}
pub mod overlay {
    pub use egglsp::overlay::*;
}
pub mod hunk_nav;
pub mod hunk_nav_collector;
pub mod hunk_nav_parser;
pub mod hunk_nav_policy;
pub mod hunk_nav_prompt;
pub mod hunk_nav_ranges;
pub(crate) mod m004;
pub mod mutation;
pub mod semantic_context;
pub mod service {
    pub use egglsp::service::*;
}

pub use egglsp::config::{LspConfig, LspRule};
pub use egglsp::diagnostics::DiagnosticsCollector;
pub use egglsp::error::LspError;
pub use egglsp::operations::LspOperations;
pub use egglsp::service::LspService;

pub use egglsp::lsp_types;

pub fn config_lsp_to_egglsp(c: crate::config::schema::LspConfig) -> egglsp::LspConfig {
    // The shapes are intentionally identical; serde round-trips both.
    // Log loudly on mismatch instead of silently returning a default
    // (which would look like "LSP just doesn't work").
    let value = match serde_json::to_value(&c) {
        Ok(value) => value,
        Err(error) => {
            tracing::error!(
                ?error,
                "LSP config serialize failed; falling back to default"
            );
            return egglsp::LspConfig::default();
        }
    };
    match serde_json::from_value(value) {
        Ok(config) => config,
        Err(error) => {
            tracing::error!(
                ?error,
                "LSP config conversion failed; falling back to default"
            );
            egglsp::LspConfig::default()
        }
    }
}

fn language_catalog(project_root: Option<&Path>) -> egglsp::catalog::LanguageCatalog {
    use crate::config::languages::{load_languages_config, LanguageFileType};
    use egglsp::catalog::{
        CatalogFileTypeInput, CatalogLanguageDeclaration, CatalogServerDeclaration,
        CatalogValueSource, LanguageCatalog,
    };

    let loaded = load_languages_config(project_root);
    let languages = loaded
        .languages
        .into_iter()
        .map(|language| CatalogLanguageDeclaration {
            name: language.name,
            language_id: language.language_id,
            file_types: language.file_types.map(|file_types| {
                file_types
                    .into_iter()
                    .map(|file_type| match file_type {
                        LanguageFileType::Extension(extension) => {
                            CatalogFileTypeInput::Extension(extension)
                        }
                        LanguageFileType::Glob(glob) => CatalogFileTypeInput::Glob(glob),
                    })
                    .collect()
            }),
            roots: language.roots,
            comment_tokens: language.comment_tokens,
            block_comment_tokens: language.block_comment_tokens,
            language_servers: language
                .language_servers
                .map(|servers| servers.into_iter().map(|server| server.name).collect()),
            sources: language
                .sources
                .into_iter()
                .map(|(key, source)| {
                    (
                        key,
                        CatalogValueSource {
                            layer: source.layer.as_str().to_string(),
                            path: source.path,
                        },
                    )
                })
                .collect(),
        })
        .collect::<Vec<_>>();
    let servers = loaded
        .language_servers
        .into_iter()
        .map(|server| CatalogServerDeclaration {
            name: server.name,
            command: server.command,
            args: server.args,
            environment: server.environment,
            config: server.config,
            sources: server
                .sources
                .into_iter()
                .map(|(key, source)| {
                    (
                        key,
                        CatalogValueSource {
                            layer: source.layer.as_str().to_string(),
                            path: source.path,
                        },
                    )
                })
                .collect(),
        })
        .collect::<Vec<_>>();
    LanguageCatalog::from_declarations(languages, servers, loaded.problems)
}

pub fn configured_service(
    config: &crate::config::schema::Config,
) -> Result<Arc<LspService>, egglsp::error::LspError> {
    let project_root = std::env::current_dir().unwrap_or_default();
    configured_service_at_root(config, &project_root)
}

pub fn configured_service_at_root(
    config: &crate::config::schema::Config,
    project_root: &Path,
) -> Result<Arc<LspService>, egglsp::error::LspError> {
    let lsp = config_lsp_to_egglsp(config.lsp.clone().unwrap_or_default());
    let admission = config.lsp_process_admission.as_ref();
    let budget = admission
        .and_then(|admission| admission.max_live_servers)
        .map(egglsp::launch::LspLiveProcessBudget::new)
        .transpose()?
        .map(Arc::new);
    let mut launcher: Arc<dyn egglsp::launch::LspProcessLauncher> =
        Arc::new(egglsp::launch::DirectLspProcessLauncher);
    if let Some(budget) = budget.as_ref() {
        launcher = Arc::new(egglsp::launch::BudgetedLspProcessLauncher::new(
            launcher,
            Arc::clone(budget),
        ));
    }
    if let Some(admission) = admission {
        launcher = Arc::new(egglsp::launch::BoundedStartLspProcessLauncher::new(
            launcher,
            admission.max_concurrent_starts,
            admission.max_admitted_starts,
        )?);
    }
    Ok(LspService::new_arc_with_catalog_and_process_authority(
        lsp,
        launcher,
        budget,
        Arc::new(language_catalog(Some(project_root))),
    ))
}
pub struct Lsp {
    pub service: Arc<LspService>,
    pub operations: Arc<LspOperations>,
    pub diagnostics: Arc<DiagnosticsCollector>,
}

impl Lsp {
    pub fn new(config: LspConfig) -> Self {
        let service = LspService::new_arc(config);
        let operations = Arc::new(LspOperations::new(service.clone()));
        let diagnostics = Arc::new(DiagnosticsCollector::new(service.clone()));

        Self {
            service,
            operations,
            diagnostics,
        }
    }

    pub async fn open_file(
        &self,
        path: &Path,
        content: &str,
    ) -> Result<(), crate::error::LspError> {
        self.service
            .open_file(path, content)
            .await
            .map_err(Into::into)
    }

    pub async fn update_file(
        &self,
        path: &Path,
        content: &str,
    ) -> Result<(), crate::error::LspError> {
        self.service
            .update_file(path, content)
            .await
            .map_err(Into::into)
    }

    pub async fn close_file(&self, path: &Path) -> Result<(), crate::error::LspError> {
        self.service.close_file(path).await.map_err(Into::into)
    }

    pub async fn save_file(
        &self,
        path: &Path,
        content: Option<&str>,
    ) -> Result<(), crate::error::LspError> {
        self.service
            .save_file(path, content)
            .await
            .map_err(Into::into)
    }

    pub async fn shutdown(&self) {
        self.service.shutdown_all().await
    }
}

#[cfg(test)]
mod tests {
    use super::{config_lsp_to_egglsp, configured_service, configured_service_at_root};

    #[test]
    fn lsp_config_conversion_round_trips_default() {
        let input = crate::config::schema::LspConfig::default();
        let expected = serde_json::to_value(&input).expect("default LspConfig serializes");
        let converted = config_lsp_to_egglsp(input);
        let actual = serde_json::to_value(&converted).expect("converted LspConfig serializes");
        assert_eq!(actual, expected);
    }

    #[test]
    fn configured_service_preserves_unlimited_default_and_validates_opt_in_limits() {
        let default = crate::config::schema::Config::default();
        assert!(configured_service(&default).is_ok());

        let mut bounded = crate::config::schema::Config {
            lsp_process_admission: Some(crate::config::schema::LspProcessAdmissionConfig::default()),
            ..crate::config::schema::Config::default()
        };
        assert!(configured_service(&bounded).is_ok());

        bounded.lsp_process_admission = Some(crate::config::schema::LspProcessAdmissionConfig {
            max_concurrent_starts: 3,
            max_admitted_starts: 2,
            max_live_servers: None,
        });
        assert!(configured_service(&bounded).is_err());
    }

    #[test]
    fn configured_service_loads_the_project_language_catalog_at_its_root() {
        let temp = tempfile::tempdir().expect("project tempdir");
        let project_root = temp.path();
        let config_dir = project_root.join(".codegg");
        std::fs::create_dir_all(&config_dir).expect("language config directory");
        std::fs::write(project_root.join("CUSTOM_ROOT"), "").expect("language root marker");
        std::fs::write(
            config_dir.join("languages.toml"),
            r#"[[language]]
name = "codegg-m001-custom-language"
language-id = "custom-wire-id"
file-types = ["m001custom"]
roots = ["CUSTOM_ROOT"]
language-servers = ["rust-analyzer"]
"#,
        )
        .expect("project language config");
        let source = project_root.join("src/example.m001custom");
        std::fs::create_dir_all(source.parent().unwrap()).expect("source directory");
        std::fs::write(&source, "").expect("source file");

        let service =
            configured_service_at_root(&crate::config::schema::Config::default(), project_root)
                .expect("configured service");
        let catalog = service.language_catalog();
        let path = source.to_string_lossy();
        let detected = catalog
            .detect(path.as_ref())
            .expect("custom language detection");
        assert_eq!(detected.language.language_id, "custom-wire-id");
        assert_eq!(
            catalog
                .server_for_language(&detected.language.name)
                .unwrap()
                .name,
            "rust-analyzer"
        );
        let selected_root = egglsp::root::find_project_root_with_catalog(&source, catalog)
            .expect("catalog root marker");
        assert_eq!(selected_root, project_root.canonicalize().unwrap());
    }
}
