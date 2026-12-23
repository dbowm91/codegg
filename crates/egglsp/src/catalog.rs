use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::OnceLock;

use globset::{GlobBuilder, GlobMatcher};
use serde_json::Value;

use crate::server::{server_definitions, LspServerDef};

const BUILTIN_EXTENSIONS: &[(&str, &str)] = &[
    ("rs", "rust"),
    ("go", "go"),
    ("py", "python"),
    ("pyw", "python"),
    ("pyx", "python"),
    ("js", "javascript"),
    ("jsx", "javascriptreact"),
    ("ts", "typescript"),
    ("tsx", "typescriptreact"),
    ("java", "java"),
    ("kt", "kotlin"),
    ("kts", "kotlin"),
    ("c", "c"),
    ("h", "c"),
    ("cpp", "cpp"),
    ("cc", "cpp"),
    ("cxx", "cpp"),
    ("hpp", "cpp"),
    ("hxx", "cpp"),
    ("cs", "csharp"),
    ("php", "php"),
    ("rb", "ruby"),
    ("swift", "swift"),
    ("m", "objective-c"),
    ("mm", "objective-cpp"),
    ("lua", "lua"),
    ("pl", "perl"),
    ("pm", "perl"),
    ("raku", "raku"),
    ("hs", "haskell"),
    ("lhs", "haskell"),
    ("scala", "scala"),
    ("sc", "scala"),
    ("dart", "dart"),
    ("ex", "elixir"),
    ("exs", "elixir"),
    ("erl", "erlang"),
    ("hrl", "erlang"),
    ("clj", "clojure"),
    ("cljs", "clojure"),
    ("cljc", "clojure"),
    ("vue", "vue"),
    ("svelte", "svelte"),
    ("html", "html"),
    ("htm", "html"),
    ("css", "css"),
    ("scss", "scss"),
    ("sass", "sass"),
    ("less", "less"),
    ("json", "json"),
    ("jsonc", "jsonc"),
    ("yaml", "yaml"),
    ("yml", "yaml"),
    ("toml", "toml"),
    ("xml", "xml"),
    ("sh", "shellscript"),
    ("bash", "shellscript"),
    ("zsh", "shellscript"),
    ("fish", "shellscript"),
    ("ps1", "powershell"),
    ("psm1", "powershell"),
    ("psd1", "powershell"),
    ("sql", "sql"),
    ("graphql", "graphql"),
    ("gql", "graphql"),
    ("proto", "proto"),
    ("tf", "terraform"),
    ("tfvars", "terraform"),
    ("dockerfile", "dockerfile"),
    ("md", "markdown"),
    ("r", "r"),
    ("zig", "zig"),
    ("nim", "nim"),
    ("v", "v"),
    ("sol", "solidity"),
    ("makefile", "makefile"),
    ("cmake", "cmake"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogValueSource {
    pub layer: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogFileTypeInput {
    Extension(String),
    Glob(String),
}

#[derive(Debug, Clone)]
pub struct CatalogFileType {
    pub kind: CatalogFileTypeKind,
    pub value: String,
    matcher: Option<GlobMatcher>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogFileTypeKind {
    Extension,
    Glob,
}

impl CatalogFileType {
    pub fn extension(value: impl Into<String>) -> Self {
        Self {
            kind: CatalogFileTypeKind::Extension,
            value: value.into().trim_start_matches('.').to_ascii_lowercase(),
            matcher: None,
        }
    }

    pub fn glob(value: impl Into<String>, case_insensitive: bool) -> Result<Self, String> {
        let value = value.into();
        let pattern = normalize_glob(&value);
        let matcher = GlobBuilder::new(&pattern)
            .case_insensitive(case_insensitive)
            .build()
            .map_err(|error| error.to_string())?
            .compile_matcher();
        Ok(Self {
            kind: CatalogFileTypeKind::Glob,
            value,
            matcher: Some(matcher),
        })
    }

    pub fn matches_path(&self, path: &str) -> bool {
        self.matcher
            .as_ref()
            .is_some_and(|matcher| matcher.is_match(path))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogLanguageServerBinding {
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct CatalogLanguage {
    pub name: String,
    pub language_id: String,
    pub file_types: Vec<CatalogFileType>,
    pub roots: Vec<String>,
    pub comment_tokens: Vec<String>,
    pub block_comment_tokens: Vec<String>,
    pub language_servers: Vec<CatalogLanguageServerBinding>,
    pub sources: BTreeMap<String, CatalogValueSource>,
}

#[derive(Debug, Clone, Default)]
pub struct CatalogLanguageDeclaration {
    pub name: String,
    pub language_id: Option<String>,
    pub file_types: Option<Vec<CatalogFileTypeInput>>,
    pub roots: Option<Vec<String>>,
    pub comment_tokens: Option<Vec<String>>,
    pub block_comment_tokens: Option<Vec<String>>,
    pub language_servers: Option<Vec<String>>,
    pub sources: BTreeMap<String, CatalogValueSource>,
}

#[derive(Debug, Clone)]
pub struct CatalogServer {
    pub name: String,
    pub command: Option<String>,
    pub args: Option<Vec<String>>,
    pub environment: Option<BTreeMap<String, String>>,
    pub config: Option<Value>,
    pub sources: BTreeMap<String, CatalogValueSource>,
    pub languages: Vec<String>,
    pub extensions: Vec<String>,
    pub language_id_rules: Vec<(CatalogFileType, String)>,
    builtin: Option<&'static LspServerDef>,
}

#[derive(Debug, Clone, Default)]
pub struct CatalogServerDeclaration {
    pub name: String,
    pub command: Option<String>,
    pub args: Option<Vec<String>>,
    pub environment: Option<BTreeMap<String, String>>,
    pub config: Option<Value>,
    pub sources: BTreeMap<String, CatalogValueSource>,
}

#[derive(Debug, Clone, Default)]
pub struct LanguageCatalog {
    languages: Vec<CatalogLanguage>,
    servers: Vec<CatalogServer>,
    problems: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct DetectedLanguage<'a> {
    pub language: &'a CatalogLanguage,
    pub file_type: &'a CatalogFileType,
}

impl LanguageCatalog {
    pub fn built_in() -> &'static Self {
        static CATALOG: OnceLock<LanguageCatalog> = OnceLock::new();
        CATALOG.get_or_init(Self::build_base)
    }

    pub fn from_declarations(
        languages: impl IntoIterator<Item = CatalogLanguageDeclaration>,
        servers: impl IntoIterator<Item = CatalogServerDeclaration>,
        mut problems: Vec<String>,
    ) -> Self {
        let mut catalog = Self::built_in().clone();
        for declaration in servers {
            catalog.merge_server(declaration);
        }
        for declaration in languages {
            catalog.merge_language(declaration);
        }
        for language in &catalog.languages {
            for (index, binding) in language.language_servers.iter().enumerate() {
                if !catalog
                    .servers
                    .iter()
                    .any(|server| server.name == binding.name)
                {
                    problems.push(format!(
                        "language {}: server {} is not declared",
                        language.name, binding.name
                    ));
                } else if index > 0 {
                    problems.push(format!(
                        "language {}: language-servers[{}] ({}) is accepted but unused until M002",
                        language.name, index, binding.name
                    ));
                }
            }
        }
        catalog.refresh_server_language_metadata();
        catalog.problems.extend(problems);
        catalog
    }

    fn build_base() -> Self {
        let base_source = CatalogValueSource {
            layer: "compiled".into(),
            path: PathBuf::from("crates/egglsp/src/server.rs and language.rs"),
        };
        let mut catalog = Self::default();
        for definition in server_definitions() {
            let mut sources = BTreeMap::new();
            for key in ["command", "args"] {
                sources.insert(key.to_string(), base_source.clone());
            }
            catalog.servers.push(CatalogServer {
                name: definition.id.to_string(),
                command: Some(definition.command.to_string()),
                args: Some(
                    definition
                        .args
                        .iter()
                        .map(|arg| (*arg).to_string())
                        .collect(),
                ),
                environment: None,
                config: None,
                sources,
                languages: Vec::new(),
                extensions: Vec::new(),
                language_id_rules: Vec::new(),
                builtin: Some(definition),
            });
            for language_name in definition.languages {
                let language = catalog.ensure_language(language_name);
                if language.language_servers.is_empty() {
                    language
                        .language_servers
                        .push(CatalogLanguageServerBinding {
                            name: definition.id.to_string(),
                        });
                    language
                        .sources
                        .insert("language-servers".into(), base_source.clone());
                }
            }
        }
        for (extension, language_name) in BUILTIN_EXTENSIONS {
            let language = catalog.ensure_language(language_name);
            if !language.file_types.iter().any(|file_type| {
                file_type.kind == CatalogFileTypeKind::Extension && file_type.value == *extension
            }) {
                language
                    .file_types
                    .push(CatalogFileType::extension(*extension));
            }
            language
                .sources
                .insert("file-types".into(), base_source.clone());
        }
        for filename in ["Dockerfile", "Makefile"] {
            let name = if filename == "Dockerfile" {
                "dockerfile"
            } else {
                "makefile"
            };
            if let Ok(file_type) = CatalogFileType::glob(filename, true) {
                catalog.ensure_language(name).file_types.push(file_type);
            }
        }
        catalog
            .languages
            .sort_by(|left, right| left.name.cmp(&right.name));
        catalog
            .servers
            .sort_by(|left, right| left.name.cmp(&right.name));
        catalog.refresh_server_language_metadata();
        catalog
    }

    fn refresh_server_language_metadata(&mut self) {
        for server in &mut self.servers {
            let languages = self
                .languages
                .iter()
                .filter(|language| {
                    language
                        .language_servers
                        .first()
                        .is_some_and(|binding| binding.name == server.name)
                })
                .collect::<Vec<_>>();
            server.languages = languages
                .iter()
                .map(|language| language.name.clone())
                .collect();
            server.extensions = languages
                .iter()
                .flat_map(|language| {
                    language
                        .file_types
                        .iter()
                        .filter(|file_type| file_type.kind == CatalogFileTypeKind::Extension)
                        .map(|file_type| file_type.value.clone())
                })
                .collect();
            server.extensions.sort();
            server.extensions.dedup();
            server.language_id_rules = languages
                .iter()
                .flat_map(|language| {
                    language
                        .file_types
                        .iter()
                        .cloned()
                        .map(|file_type| (file_type, language.language_id.clone()))
                })
                .collect();
        }
    }

    fn ensure_language(&mut self, name: &str) -> &mut CatalogLanguage {
        if let Some(index) = self
            .languages
            .iter()
            .position(|language| language.name == name)
        {
            return &mut self.languages[index];
        }
        self.languages.push(CatalogLanguage {
            name: name.to_string(),
            language_id: name.to_string(),
            file_types: Vec::new(),
            roots: Vec::new(),
            comment_tokens: Vec::new(),
            block_comment_tokens: Vec::new(),
            language_servers: Vec::new(),
            sources: BTreeMap::new(),
        });
        self.languages
            .sort_by(|left, right| left.name.cmp(&right.name));
        let index = self
            .languages
            .iter()
            .position(|language| language.name == name)
            .unwrap();
        &mut self.languages[index]
    }

    fn merge_language(&mut self, declaration: CatalogLanguageDeclaration) {
        let mut file_type_problems = Vec::new();
        let compiled_file_types = declaration.file_types.map(|file_types| {
            file_types
                .into_iter()
                .filter_map(|file_type| match file_type {
                    CatalogFileTypeInput::Extension(extension) => {
                        Some(CatalogFileType::extension(extension))
                    }
                    CatalogFileTypeInput::Glob(glob) => match CatalogFileType::glob(glob, false) {
                        Ok(file_type) => Some(file_type),
                        Err(error) => {
                            file_type_problems.push(format!(
                                "language {}: invalid glob: {error}",
                                declaration.name
                            ));
                            None
                        }
                    },
                })
                .collect::<Vec<_>>()
        });
        self.problems.extend(file_type_problems);
        let language = self.ensure_language(&declaration.name);
        if let Some(language_id) = declaration.language_id {
            language.language_id = language_id;
        }
        if let Some(file_types) = compiled_file_types {
            language.file_types = file_types;
        }
        if let Some(roots) = declaration.roots {
            language.roots = roots;
        }
        if let Some(comment_tokens) = declaration.comment_tokens {
            language.comment_tokens = comment_tokens;
        }
        if let Some(block_comment_tokens) = declaration.block_comment_tokens {
            language.block_comment_tokens = block_comment_tokens;
        }
        if let Some(language_servers) = declaration.language_servers {
            language.language_servers = language_servers
                .into_iter()
                .map(|name| CatalogLanguageServerBinding { name })
                .collect();
        }
        language.sources.extend(declaration.sources);
    }

    fn merge_server(&mut self, declaration: CatalogServerDeclaration) {
        if let Some(server) = self
            .servers
            .iter_mut()
            .find(|server| server.name == declaration.name)
        {
            if declaration.command.is_some() {
                server.command = declaration.command;
            }
            if declaration.args.is_some() {
                server.args = declaration.args;
            }
            if declaration.environment.is_some() {
                server.environment = declaration.environment;
            }
            if declaration.config.is_some() {
                server.config = declaration.config;
            }
            server.sources.extend(declaration.sources);
        } else {
            self.servers.push(CatalogServer {
                name: declaration.name,
                command: declaration.command,
                args: declaration.args,
                environment: declaration.environment,
                config: declaration.config,
                sources: declaration.sources,
                languages: Vec::new(),
                extensions: Vec::new(),
                language_id_rules: Vec::new(),
                builtin: None,
            });
            self.servers
                .sort_by(|left, right| left.name.cmp(&right.name));
        }
    }

    pub fn languages(&self) -> &[CatalogLanguage] {
        &self.languages
    }

    pub fn servers(&self) -> &[CatalogServer] {
        &self.servers
    }

    pub fn problems(&self) -> &[String] {
        &self.problems
    }

    pub fn language(&self, name: &str) -> Option<&CatalogLanguage> {
        self.languages.iter().find(|language| language.name == name)
    }

    pub fn server(&self, name: &str) -> Option<&CatalogServer> {
        self.servers.iter().find(|server| server.name == name)
    }

    pub fn server_for_language(&self, name: &str) -> Option<&CatalogServer> {
        let language = self.language(name)?;
        language
            .language_servers
            .iter()
            .find_map(|binding| self.server(&binding.name))
    }

    pub fn enabled_server_for_language<F>(
        &self,
        name: &str,
        mut is_disabled: F,
    ) -> Option<&CatalogServer>
    where
        F: FnMut(&str) -> bool,
    {
        let language = self.language(name)?;
        language.language_servers.iter().find_map(|binding| {
            (!is_disabled(&binding.name))
                .then(|| self.server(&binding.name))
                .flatten()
        })
    }

    pub fn detect(&self, path: &str) -> Option<DetectedLanguage<'_>> {
        let path = path.replace('\\', "/");
        for language in &self.languages {
            for file_type in &language.file_types {
                if file_type.kind == CatalogFileTypeKind::Glob && file_type.matches_path(&path) {
                    return Some(DetectedLanguage {
                        language,
                        file_type,
                    });
                }
            }
        }
        let filename = path.rsplit('/').next().unwrap_or(&path);
        let extension = filename.rsplit_once('.')?.1.to_ascii_lowercase();
        self.languages.iter().find_map(|language| {
            language
                .file_types
                .iter()
                .find(|file_type| {
                    file_type.kind == CatalogFileTypeKind::Extension
                        && file_type.value.eq_ignore_ascii_case(&extension)
                })
                .map(|file_type| DetectedLanguage {
                    language,
                    file_type,
                })
        })
    }

    pub fn language_id_for_path(&self, path: &str) -> Option<&str> {
        self.detect(path)
            .map(|detected| detected.language.language_id.as_str())
    }

    pub fn server_id_for_language_id(&self, language_id: &str) -> Option<&str> {
        let language = self
            .languages
            .iter()
            .find(|language| language.language_id == language_id || language.name == language_id)?;
        self.server_for_language(&language.name)
            .map(|server| server.name.as_str())
    }

    pub fn builtin_server(&self, name: &str) -> Option<&'static LspServerDef> {
        self.server(name)?.builtin
    }
}

impl CatalogServer {
    pub fn builtin_definition(&self) -> Option<&'static LspServerDef> {
        self.builtin
    }
}

pub fn builtin_language_for_extension(extension: &str) -> Option<&'static str> {
    let extension = extension.trim_start_matches('.');
    BUILTIN_EXTENSIONS
        .iter()
        .find(|(candidate, _)| candidate.eq_ignore_ascii_case(extension))
        .map(|(_, name)| *name)
}

fn normalize_glob(glob: &str) -> String {
    if glob
        .chars()
        .next()
        .is_some_and(|character| "*?[{".contains(character))
    {
        glob.to_string()
    } else {
        format!("**/{glob}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn language(name: &str, file_types: Vec<CatalogFileTypeInput>) -> CatalogLanguageDeclaration {
        CatalogLanguageDeclaration {
            name: name.into(),
            file_types: Some(file_types),
            ..CatalogLanguageDeclaration::default()
        }
    }

    #[test]
    fn globs_precede_case_insensitive_extensions_and_relative_globs_match_nested_paths() {
        let catalog = LanguageCatalog::from_declarations(
            [language(
                "custom",
                vec![
                    CatalogFileTypeInput::Extension("yaml".into()),
                    CatalogFileTypeInput::Glob(".github/workflows/*.yaml".into()),
                ],
            )],
            [],
            Vec::new(),
        );
        assert_eq!(
            catalog
                .detect("repo/.github/workflows/ci.yaml")
                .unwrap()
                .language
                .name,
            "custom"
        );
        assert_eq!(
            catalog.detect("repo/ordinary.YAML").unwrap().language.name,
            "custom"
        );
        assert_eq!(
            catalog
                .detect("repo/.github/workflows/ci.yml")
                .unwrap()
                .language
                .name,
            "yaml"
        );
    }

    #[test]
    fn helix_glob_forms_match_makefile_git_config_and_nested_workflow_paths() {
        let catalog = LanguageCatalog::from_declarations(
            [language(
                "custom-globs",
                vec![
                    CatalogFileTypeInput::Glob("Makefile".into()),
                    CatalogFileTypeInput::Glob(".git/config".into()),
                    CatalogFileTypeInput::Glob(".github/workflows/*.yaml".into()),
                ],
            )],
            [],
            Vec::new(),
        );
        for path in [
            "Makefile",
            "repo/.git/config",
            "repo/.github/workflows/ci.yaml",
        ] {
            assert_eq!(
                catalog.detect(path).unwrap().language.name,
                "custom-globs",
                "{path}"
            );
        }
    }

    #[test]
    fn language_name_and_wire_id_are_distinct_and_unlisted_languages_are_absent() {
        let catalog = LanguageCatalog::from_declarations(
            [CatalogLanguageDeclaration {
                name: "custom-name".into(),
                language_id: Some("wire-id".into()),
                file_types: Some(vec![CatalogFileTypeInput::Extension("cst".into())]),
                ..CatalogLanguageDeclaration::default()
            }],
            [],
            Vec::new(),
        );
        let detected = catalog.detect("src/file.CST").unwrap();
        assert_eq!(detected.language.name, "custom-name");
        assert_eq!(detected.language.language_id, "wire-id");
        assert!(catalog.detect("src/file.unlisted").is_none());
    }

    #[test]
    fn built_in_special_filenames_remain_authoritative_and_case_insensitive() {
        let catalog = LanguageCatalog::built_in();
        assert_eq!(
            catalog.detect("repo/mAkEfIlE").unwrap().language.name,
            "makefile"
        );
        assert_eq!(
            catalog.detect("repo/Makefile.rs").unwrap().language.name,
            "rust"
        );
        assert_eq!(
            catalog.detect("repo/source.RS").unwrap().language.name,
            "rust"
        );
    }

    #[test]
    fn configured_fields_replace_base_values_and_server_bindings_resolve_by_name() {
        let catalog = LanguageCatalog::from_declarations(
            [CatalogLanguageDeclaration {
                name: "rust".into(),
                file_types: Some(vec![CatalogFileTypeInput::Extension("rsx".into())]),
                language_servers: Some(vec!["rust-analyzer".into()]),
                ..CatalogLanguageDeclaration::default()
            }],
            [],
            Vec::new(),
        );
        assert_eq!(
            catalog.detect("src/main.rsx").unwrap().language.name,
            "rust"
        );
        assert!(catalog.detect("src/main.rs").is_none());
        assert_eq!(
            catalog.server_for_language("rust").unwrap().name,
            "rust-analyzer"
        );
    }

    #[test]
    fn custom_language_id_is_carried_in_server_file_type_rules() {
        let catalog = LanguageCatalog::from_declarations(
            [CatalogLanguageDeclaration {
                name: "custom".into(),
                language_id: Some("custom-wire-id".into()),
                file_types: Some(vec![CatalogFileTypeInput::Extension("cstm".into())]),
                language_servers: Some(vec!["custom-server".into()]),
                ..CatalogLanguageDeclaration::default()
            }],
            [CatalogServerDeclaration {
                name: "custom-server".into(),
                command: Some("custom-lsp".into()),
                ..CatalogServerDeclaration::default()
            }],
            Vec::new(),
        );
        let server = catalog.server_for_language("custom").expect("bound server");
        assert_eq!(server.language_id_rules.len(), 1);
        assert_eq!(server.language_id_rules[0].0.value, "cstm");
        assert_eq!(server.language_id_rules[0].1, "custom-wire-id");
    }
}
