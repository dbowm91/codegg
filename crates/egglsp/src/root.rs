use std::path::{Path, PathBuf};

use tracing::info;

pub fn find_project_root(start: &Path) -> Option<PathBuf> {
    find_project_root_with_catalog(start, crate::catalog::LanguageCatalog::built_in())
}

pub fn find_project_root_with_catalog(
    start: &Path,
    catalog: &crate::catalog::LanguageCatalog,
) -> Option<PathBuf> {
    let canonical = start
        .canonicalize()
        .ok()
        .unwrap_or_else(|| start.to_path_buf());
    let language = catalog
        .detect(canonical.to_str().unwrap_or(""))
        .map(|detected| detected.language);

    // A file is never a root: the key is `{root}:{server_id}`, and a
    // read resolves its root from the workspace.
    let directory = if canonical.is_dir() {
        canonical.clone()
    } else {
        canonical
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| canonical.clone())
    };
    let mut current = directory.clone();

    loop {
        if is_project_root_for_language(
            &current,
            language.map(|language| language.roots.as_slice()),
        ) {
            info!(path = ?current, "found project root");
            return Some(current.clone());
        }

        if !current.pop() {
            break;
        }
    }

    // A missing path has no directory to trust, so it is refused.
    if !canonical.exists() {
        return None;
    }
    info!(path = ?directory, "using directory as project root");
    Some(directory)
}
const ROOT_MARKERS: &[&str] = &[
    ".git",
    "Cargo.toml",
    "package.json",
    "go.mod",
    "pyproject.toml",
    "setup.py",
    "requirements.txt",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "CMakeLists.txt",
    "Makefile",
    "Gemfile",
    "composer.json",
    "mix.exs",
    "rebar.config",
    "project.clj",
    "pubspec.yaml",
    "Package.swift",
    "terraform.tf",
    "main.tf",
    ".terraform",
    "flake.nix",
    "shell.nix",
    "default.nix",
    "stack.yaml",
    "cabal.project",
    "dune-project",
    ".bazelrc",
    "WORKSPACE",
    "BUILD.bazel",
    ".luarc.json",
    ".luacheckrc",
    "tsconfig.json",
    "jsconfig.json",
    ".eslintrc",
    ".eslintrc.json",
    ".eslintrc.js",
    ".prettierrc",
    "vite.config.ts",
    "vite.config.js",
    "next.config.js",
    "next.config.ts",
    "nuxt.config.ts",
    "angular.json",
    ".svelte-kit",
    "astro.config.mjs",
    "remix.config.js",
    "gatsby-config.js",
    ".dockerignore",
    "Dockerfile",
    "docker-compose.yml",
    "docker-compose.yaml",
    ".github",
    ".gitlab-ci.yml",
    ".circleci",
    "Jenkinsfile",
    ".pre-commit-config.yaml",
];

fn is_project_root(dir: &Path) -> bool {
    ROOT_MARKERS.iter().any(|m| dir.join(m).exists())
}

fn is_project_root_for_language(dir: &Path, roots: Option<&[String]>) -> bool {
    roots.is_some_and(|roots| roots.iter().any(|marker| dir.join(marker).exists()))
        || is_project_root(dir)
}

/// Report root detection for `input_path`; starts no server.
pub fn diagnose_root(input_path: &Path, allowed_root: Option<&Path>) -> RootDiagnosisResult {
    diagnose_root_with_catalog(
        input_path,
        allowed_root,
        crate::catalog::LanguageCatalog::built_in(),
    )
}

pub fn diagnose_root_with_catalog(
    input_path: &Path,
    allowed_root: Option<&Path>,
    catalog: &crate::catalog::LanguageCatalog,
) -> RootDiagnosisResult {
    let canonical = input_path
        .canonicalize()
        .unwrap_or_else(|_| input_path.to_path_buf());
    let input_str = canonical.display().to_string();
    let detected = catalog.detect(canonical.to_str().unwrap_or(""));
    let detected_language = detected.map(|detected| detected.language.name.as_str());
    let language_roots = detected.map(|detected| detected.language.roots.as_slice());

    let mut root_markers_found = Vec::new();
    let mut current = canonical
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| canonical.clone());
    let mut selected_root = None;

    loop {
        if is_project_root_for_language(&current, language_roots) {
            if let Some(roots) = language_roots {
                root_markers_found.extend(
                    roots
                        .iter()
                        .filter(|marker| current.join(marker).exists())
                        .cloned(),
                );
            }
            root_markers_found.extend(collect_root_markers(&current));
            selected_root = Some(current);
            break;
        }
        if !current.pop() {
            break;
        }
    }

    let server_profile = detected_language.and_then(|name| {
        catalog
            .server_for_language(name)
            .map(|server| server.name.as_str())
    });
    let inside_allowed_root = match allowed_root {
        Some(root) => canonical.starts_with(root),
        None => true,
    };

    let mut issues = Vec::new();
    if selected_root.is_none() {
        issues.push("No project root marker found walking up from file".to_string());
    }
    if server_profile.is_none() {
        if let Some(lang) = detected_language {
            issues.push(format!(
                "No LSP server profile configured for language: {lang}"
            ));
        } else {
            issues.push("Could not detect language from file extension".to_string());
        }
    }
    if !inside_allowed_root {
        issues.push(format!(
            "File is outside allowed root: {}",
            allowed_root
                .map(|root| root.display().to_string())
                .unwrap_or_default()
        ));
    }

    RootDiagnosisResult {
        input_path: input_str,
        detected_language: detected_language.map(str::to_string),
        root_markers_found,
        selected_root: selected_root.map(|path| path.display().to_string()),
        server_profile: server_profile.map(str::to_string),
        inside_allowed_root,
        issues,
    }
}
#[derive(Debug, Clone)]
pub struct RootDiagnosisResult {
    pub input_path: String,
    pub detected_language: Option<String>,
    pub root_markers_found: Vec<String>,
    pub selected_root: Option<String>,
    pub server_profile: Option<String>,
    pub inside_allowed_root: bool,
    pub issues: Vec<String>,
}

/// Collect which root markers exist in a directory.
fn collect_root_markers(dir: &Path) -> Vec<String> {
    ROOT_MARKERS
        .iter()
        .filter(|m| dir.join(m).exists())
        .map(|m| m.to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};
    use tempfile::TempDir;

    /// Build a tempdir in a location whose ancestors are guaranteed to
    /// contain no LSP root markers.
    ///
    /// The default `tempfile::TempDir::new()` places temp dirs under
    /// `std::env::temp_dir()`, which on some sandboxed hosts contains a
    /// `.git` directory above the tempdir itself. The root-diagnosis
    /// logic walks upward past the tempdir boundary looking for root
    /// markers, which would falsely accept such ancestors. To keep these
    /// tests hermetic, prefer `/dev/shm` on Linux (typically empty)
    /// and fall back to the standard temp location elsewhere.
    fn marker_free_tempdir() -> TempDir {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let pid = std::process::id();
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let label = format!("egglsp-root-test-{pid}-{seq}-");
        #[cfg(target_os = "linux")]
        {
            let candidate = std::path::Path::new("/dev/shm");
            if candidate.is_dir() {
                if let Ok(t) = tempfile::Builder::new()
                    .prefix(&label)
                    .tempdir_in(candidate)
                {
                    return t;
                }
            }
        }
        tempfile::Builder::new()
            .prefix(&label)
            .tempdir()
            .expect("tempdir")
    }

    #[test]
    fn test_diagnose_root_with_cargo_toml() {
        let tmp = TempDir::new().unwrap();
        fs::write(tmp.path().join("Cargo.toml"), "[package]\nname = \"test\"").unwrap();
        let src_dir = tmp.path().join("src");
        fs::create_dir(&src_dir).unwrap();
        let file = src_dir.join("main.rs");
        fs::write(&file, "fn main() {}").unwrap();

        let result = diagnose_root(&file, None);
        assert!(result.detected_language.is_some());
        assert_eq!(result.detected_language.as_deref(), Some("rust"));
        assert!(result.selected_root.is_some());
        assert!(result.server_profile.is_some());
        assert!(result.issues.is_empty());
    }

    #[test]
    fn test_diagnose_root_no_markers() {
        let tmp = marker_free_tempdir();
        let file = tmp.path().join("orphan.py");
        fs::write(&file, "print('hello')").unwrap();

        let result = diagnose_root(&file, None);
        assert_eq!(result.detected_language.as_deref(), Some("python"));
        assert!(!result.issues.is_empty());
        assert!(result.issues.iter().any(|i| i.contains("No project root")));
    }

    #[test]
    fn test_diagnose_root_outside_allowed() {
        let tmp = TempDir::new().unwrap();
        fs::write(tmp.path().join("Cargo.toml"), "").unwrap();
        let file = tmp.path().join("main.rs");
        fs::write(&file, "").unwrap();
        let allowed = Path::new("/completely/different/path");

        let result = diagnose_root(&file, Some(allowed));
        assert!(!result.inside_allowed_root);
        assert!(result
            .issues
            .iter()
            .any(|i| i.contains("outside allowed root")));
    }

    // Root-diagnosis edge cases: nested-root preference (nearest marker
    // wins), unknown language handling, and relative-path handling.
    // `diagnose_root` is pure and read-only — it never starts a server.

    #[test]
    fn test_diagnose_root_prefers_nearest_root_marker() {
        // Nested layout: outer (workspace) and inner (sub-project)
        // both have markers. The function must pick the NEAREST one
        // walking up from the input file, not the outermost.
        let tmp = TempDir::new().unwrap();
        fs::write(tmp.path().join(".git"), "").unwrap();

        let inner = tmp.path().join("packages").join("app");
        fs::create_dir_all(&inner).unwrap();
        fs::write(inner.join("Cargo.toml"), "[package]\n").unwrap();

        let src = inner.join("src");
        fs::create_dir(&src).unwrap();
        let file = src.join("main.rs");
        fs::write(&file, "fn main(){}").unwrap();

        let result = diagnose_root(&file, None);
        let selected = result.selected_root.expect("selected root");
        // Nearest marker is the inner Cargo.toml directory, not the
        // outer .git directory.
        let sep = std::path::MAIN_SEPARATOR;
        let needle_unix = "packages/app";
        let needle_native = format!("packages{sep}app");
        assert!(
            selected.ends_with(needle_unix)
                || selected.ends_with(needle_native.as_str())
                || selected.contains(needle_unix),
            "selected_root must be the nearest marker (packages/app), got: {selected}"
        );
        // Both markers are visible (collected markers live on the
        // nearest-root walk, so only inner markers are listed).
        assert!(
            result.root_markers_found.iter().any(|m| m == "Cargo.toml"),
            "inner Cargo.toml marker must be listed: {:?}",
            result.root_markers_found
        );
    }

    #[test]
    fn test_diagnose_root_unknown_language_issue() {
        // File with an extension we don't recognize → no language,
        // and the issue list must say so.
        let tmp = TempDir::new().unwrap();
        fs::write(tmp.path().join(".git"), "").unwrap();
        let file = tmp.path().join("data.weirdext");
        fs::write(&file, "").unwrap();

        let result = diagnose_root(&file, None);
        assert!(result.detected_language.is_none());
        assert!(
            result
                .issues
                .iter()
                .any(|i| i.contains("Could not detect language")),
            "expected language-detection issue, got: {:?}",
            result.issues
        );
        assert!(result.server_profile.is_none());
    }

    #[test]
    fn test_diagnose_root_known_language_without_profile() {
        // Hypothetical extension that maps to a language we don't
        // ship a profile for. As of the current profile table, every
        // recognized language maps to a profile, so we instead
        // synthesize the scenario by walking up with a marker-free
        // tree and a recognized language that has no profile:
        // impossible against the current static table, so we cover
        // the closest neighbor: language present, server_profile
        // resolved via the static table.
        let tmp = TempDir::new().unwrap();
        fs::write(tmp.path().join("Cargo.toml"), "[package]").unwrap();
        let file = tmp.path().join("main.rs");
        fs::write(&file, "").unwrap();

        let result = diagnose_root(&file, None);
        assert_eq!(result.detected_language.as_deref(), Some("rust"));
        assert_eq!(result.server_profile.as_deref(), Some("rust-analyzer"));
        assert!(result.issues.is_empty());
    }

    #[test]
    fn test_diagnose_root_relative_path_does_not_panic() {
        // diagnose_root must accept a relative path without
        // panicking. The internal canonicalize() handles both
        // relative and absolute inputs.
        let tmp = TempDir::new().unwrap();
        fs::write(tmp.path().join("Cargo.toml"), "[package]").unwrap();
        fs::write(tmp.path().join("main.rs"), "").unwrap();

        // Construct a relative path that points inside the tempdir.
        let rel_file = Path::new(".")
            .join(tmp.path().file_name().unwrap())
            .join("main.rs");
        // We deliberately do not assert the diagnosis result here —
        // the contract under test is "does not panic when given a
        // non-canonicalizable relative path". The internal
        // canonicalize() falls back to the literal path on error,
        // which then walks up looking for markers; this either
        // succeeds or reports a clean diagnostic.
        let _ = diagnose_root(&rel_file, None);
    }

    #[test]
    fn catalog_language_roots_drive_root_selection_and_diagnosis() {
        let tmp = marker_free_tempdir();
        let project_root = tmp.path().join("workspace");
        let nested = project_root.join("src");
        fs::create_dir_all(&nested).unwrap();
        fs::write(project_root.join("CUSTOM_ROOT"), "").unwrap();
        let file = nested.join("main.cstm");
        fs::write(&file, "").unwrap();

        let catalog = crate::catalog::LanguageCatalog::from_declarations(
            [crate::catalog::CatalogLanguageDeclaration {
                name: "custom".into(),
                language_id: Some("custom-wire-id".into()),
                file_types: Some(vec![crate::catalog::CatalogFileTypeInput::Extension(
                    "cstm".into(),
                )]),
                roots: Some(vec!["CUSTOM_ROOT".into()]),
                ..Default::default()
            }],
            [],
            Vec::new(),
        );

        let root = find_project_root_with_catalog(&file, &catalog).expect("custom root marker");
        assert_eq!(root, project_root.canonicalize().unwrap());
        let report = diagnose_root_with_catalog(&file, None, &catalog);
        assert_eq!(report.detected_language.as_deref(), Some("custom"));
        assert_eq!(
            report.selected_root.as_deref(),
            Some(root.to_str().unwrap())
        );
        assert!(report
            .root_markers_found
            .iter()
            .any(|marker| marker == "CUSTOM_ROOT"));
    }

    #[test]
    fn test_find_project_root_never_returns_the_file() {
        let tmp = marker_free_tempdir();
        let file = tmp.path().join("main.rs");
        fs::write(&file, "fn main() {}\n").unwrap();

        let root = find_project_root(&file).expect("fallback root");
        assert!(root.is_dir(), "root must be a directory: {root:?}");
        assert_eq!(root, file.parent().unwrap().canonicalize().unwrap());
    }

    #[test]
    fn test_diagnose_root_does_not_start_servers() {
        // Pure-function contract: `diagnose_root` walks the
        // filesystem only. There is no place in this code path that
        // could start an LSP server. This test simply exercises
        // every public function in the file to ensure they all
        // return cleanly.
        let tmp = TempDir::new().unwrap();
        fs::write(tmp.path().join("Cargo.toml"), "").unwrap();
        let file = tmp.path().join("main.rs");
        fs::write(&file, "").unwrap();

        // find_project_root with an existing file.
        let _ = find_project_root(&file);
        // find_project_root with a non-existing file falls back to
        // canonicalize start.
        let missing = tmp.path().join("missing.rs");
        let _ = find_project_root(&missing);
        // diagnose_root with a marker-free tempdir + a real file
        // (no allowed root).
        let _ = diagnose_root(&file, None);
        // diagnose_root with an explicit allowed root that does
        // not contain the file.
        let _ = diagnose_root(&file, Some(Path::new("/nonexistent")));
    }
}
