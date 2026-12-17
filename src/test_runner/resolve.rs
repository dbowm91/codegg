use std::path::Path;

use thiserror::Error;

use crate::test_runner::custom::{
    validate_custom_command, CustomCommandValidationError, ValidatedCustomCommand,
};
use crate::test_runner::index::{self, TestIndexError};
use crate::test_runner::types::{ResolvedTestCommand, TestLanguage, TestRunRequest, TestScope};

#[derive(Error, Debug)]
pub enum TestResolveError {
    #[error("missing workdir")]
    MissingWorkdir,
    #[error("missing package name for package scope")]
    MissingPackageName,
    #[error("missing file path for file scope")]
    MissingFilePath,
    #[error("empty custom command")]
    EmptyCustomCommand,
    #[error("custom command validation failed: {0}")]
    CustomCommandInvalid(#[from] CustomCommandValidationError),
    #[error("ambiguous ecosystem: both Rust and Python detected; use an explicit scope")]
    AmbiguousEcosystem,
    #[error("no supported test ecosystem detected in {0}")]
    UnsupportedEcosystem(String),
    #[error("unsupported scope {scope:?} for {language:?} ecosystem (file scope supports tests/... only; for src files use custom: cargo test --lib <filter>)")]
    UnsupportedScopeForEcosystem {
        scope: &'static str,
        language: TestLanguage,
    },
    #[error(transparent)]
    PreviousFailures(#[from] TestIndexError),
}

pub type Result<T> = std::result::Result<T, TestResolveError>;

pub fn resolve_test_command(request: &TestRunRequest) -> Result<ResolvedTestCommand> {
    let workdir = &request.workdir;
    if !workdir.exists() {
        return Err(TestResolveError::MissingWorkdir);
    }

    match &request.scope {
        TestScope::Auto => resolve_auto(workdir),
        TestScope::Workspace => resolve_workspace(workdir),
        TestScope::Changed => resolve_changed(workdir),
        TestScope::Package(name) => resolve_package(workdir, name),
        TestScope::File(path) => resolve_file(workdir, path),
        TestScope::PreviousFailures => resolve_previous_failures(workdir),
        TestScope::CustomCommand(cmd) => {
            let validated = resolve_validated_custom_command(cmd)?;
            Ok(ResolvedTestCommand {
                language: TestLanguage::Generic,
                argv: validated.argv,
                cwd: workdir.to_path_buf(),
                scope_label: format!("custom:{}", validated.label),
            })
        }
        TestScope::BashDispatch(argv) => {
            if argv.is_empty() {
                return Err(TestResolveError::EmptyCustomCommand);
            }
            Ok(ResolvedTestCommand {
                language: TestLanguage::Generic,
                argv: argv.clone(),
                cwd: request
                    .execution_cwd
                    .clone()
                    .unwrap_or_else(|| workdir.to_path_buf()),
                scope_label: "bash-dispatch".to_string(),
            })
        }
    }
}

fn resolve_previous_failures(workdir: &Path) -> Result<ResolvedTestCommand> {
    let index = index::load_index(workdir)?;
    let entry = index::find_newest_actionable_failure(&index, workdir)
        .ok_or(TestIndexError::NoPreviousFailures)?;

    index::validate_indexed_rerun_command(&entry.argv, workdir, &entry.cwd)?;

    Ok(ResolvedTestCommand {
        language: TestLanguage::Generic,
        argv: entry.argv.clone(),
        cwd: entry.cwd.clone(),
        scope_label: format!("previous-failures:{}", entry.run_id),
    })
}

fn resolve_auto(workdir: &Path) -> Result<ResolvedTestCommand> {
    let has_rust = has_cargo_manifest(workdir);
    let has_python = has_python_test_markers(workdir);

    match (has_rust, has_python) {
        (true, false) => Ok(ResolvedTestCommand {
            language: TestLanguage::Rust,
            argv: vec!["cargo".into(), "test".into()],
            cwd: workdir.to_path_buf(),
            scope_label: "auto-rust".to_string(),
        }),
        (false, true) => Ok(ResolvedTestCommand {
            language: TestLanguage::Python,
            argv: vec!["python3".into(), "-m".into(), "pytest".into()],
            cwd: workdir.to_path_buf(),
            scope_label: "auto-python".to_string(),
        }),
        (true, true) => Err(TestResolveError::AmbiguousEcosystem),
        (false, false) => Err(TestResolveError::UnsupportedEcosystem(
            workdir.display().to_string(),
        )),
    }
}

/// `changed` scope is currently a fallback that runs the same command as
/// `auto`. The label is prefixed so reports are honest about the behavior —
/// no git-based changed-file resolution is performed yet.
fn resolve_changed(workdir: &Path) -> Result<ResolvedTestCommand> {
    let mut resolved = resolve_auto(workdir)?;
    resolved.scope_label = match resolved.language {
        TestLanguage::Rust => "changed-fallback:auto-rust".to_string(),
        TestLanguage::Python => "changed-fallback:auto-python".to_string(),
        TestLanguage::Generic => "changed-fallback:auto".to_string(),
    };
    Ok(resolved)
}

fn resolve_workspace(workdir: &Path) -> Result<ResolvedTestCommand> {
    if has_cargo_manifest(workdir) {
        return Ok(ResolvedTestCommand {
            language: TestLanguage::Rust,
            argv: vec!["cargo".into(), "test".into()],
            cwd: workdir.to_path_buf(),
            scope_label: "workspace".to_string(),
        });
    }
    if has_python_test_markers(workdir) {
        return Ok(ResolvedTestCommand {
            language: TestLanguage::Python,
            argv: vec!["python3".into(), "-m".into(), "pytest".into()],
            cwd: workdir.to_path_buf(),
            scope_label: "workspace".to_string(),
        });
    }
    Err(TestResolveError::UnsupportedEcosystem(
        workdir.display().to_string(),
    ))
}

fn resolve_package(workdir: &Path, name: &str) -> Result<ResolvedTestCommand> {
    if has_cargo_manifest(workdir) {
        return Ok(ResolvedTestCommand {
            language: TestLanguage::Rust,
            argv: vec!["cargo".into(), "test".into(), "-p".into(), name.to_string()],
            cwd: workdir.to_path_buf(),
            scope_label: format!("package:{name}"),
        });
    }
    if has_python_test_markers(workdir) {
        return Err(TestResolveError::UnsupportedScopeForEcosystem {
            scope: "Package",
            language: TestLanguage::Python,
        });
    }
    Err(TestResolveError::UnsupportedEcosystem(
        workdir.display().to_string(),
    ))
}

/// The cargo test target that owns a consolidated family directory.
///
/// Cargo auto-discovers `tests/<name>.rs` as a target named `<name>`. A
/// consolidated family — `tests/<dir>/mod.rs` plus its `.inc` members — is
/// **not** auto-discovered: cargo ignores `tests/<dir>/mod.rs` entirely, so a
/// family is only a target because the manifest declares it. The declared
/// name is authoritative and is not necessarily the directory's name, so this
/// reads the manifest rather than guessing.
/// Derive a `cargo test --lib` module filter for `src/**/*.rs`.
///
/// Returns `Some(filter)` when `path` is a Rust file under a `src/`
/// directory. `lib.rs`/`main.rs` map to an empty filter
/// (`cargo test --lib` with no trailing filter); `foo.rs` maps to `foo`,
/// `a/b.rs` to `a::b`, and `a/mod.rs` to `a`. Returns `None` otherwise.
fn rust_lib_module_filter(workdir: &Path, path: &Path) -> Option<String> {
    if path.extension().and_then(|e| e.to_str()) != Some("rs") {
        return None;
    }
    let rel = path
        .strip_prefix(workdir)
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|_| path.to_path_buf());
    let components: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let src_pos = components.iter().rposition(|c| c == "src")?;
    let after: Vec<&str> = components[src_pos + 1..]
        .iter()
        .map(String::as_str)
        .collect();
    if after.is_empty() {
        return None;
    }
    if after.len() == 1 && (after[0] == "lib.rs" || after[0] == "main.rs") {
        return Some(String::new());
    }
    if after.last() == Some(&"mod.rs") {
        let mods = &after[..after.len() - 1];
        if mods.is_empty() {
            return Some(String::new());
        }
        return Some(mods.join("::"));
    }
    let last = after.last()?;
    let stem = last.strip_suffix(".rs")?;
    let mut mods: Vec<&str> = after[..after.len() - 1].to_vec();
    mods.push(stem);
    Some(mods.join("::"))
}

fn declared_family_target(workdir: &Path, family_dir: &str) -> Option<String> {
    let manifest = std::fs::read_to_string(workdir.join("Cargo.toml")).ok()?;
    let value: toml::Value = toml::from_str(&manifest).ok()?;
    for entry in value.get("test")?.as_array()? {
        let path = entry.get("path")?.as_str()?;
        let name = entry.get("name")?.as_str()?;
        let rest = path.strip_prefix("tests/")?;
        let dir = rest.strip_suffix("/mod.rs")?;
        if dir == family_dir {
            return Some(name.to_string());
        }
    }
    None
}

fn resolve_file(workdir: &Path, path: &Path) -> Result<ResolvedTestCommand> {
    if has_cargo_manifest(workdir) {
        let label = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".to_string());
        // Map an integration test file to its cargo test target. Bare
        // `cargo test` would silently broaden to the whole suite and discard
        // the requested file's relationship to reported failures.
        let stem = path.file_stem().and_then(|s| s.to_str());
        let parent = path.parent();
        let parent_name = parent.and_then(|p| p.file_name()).and_then(|n| n.to_str());
        if let (Some(stem), Some("tests")) = (stem, parent_name) {
            return Ok(ResolvedTestCommand {
                language: TestLanguage::Rust,
                argv: vec![
                    "cargo".into(),
                    "test".into(),
                    "--test".into(),
                    stem.to_string(),
                ],
                cwd: workdir.to_path_buf(),
                scope_label: format!("file:{label}"),
            });
        }
        let grandparent_is_tests = parent
            .and_then(|p| p.parent())
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            == Some("tests");
        if let (Some(family), true) = (parent_name, grandparent_is_tests) {
            if let Some(target) = declared_family_target(workdir, family) {
                return Ok(ResolvedTestCommand {
                    language: TestLanguage::Rust,
                    argv: vec!["cargo".into(), "test".into(), "--test".into(), target],
                    cwd: workdir.to_path_buf(),
                    scope_label: format!("file:{family}/{label}"),
                });
            }
        }
        if let Some(filter) = rust_lib_module_filter(workdir, path) {
            let mut argv = vec!["cargo".into(), "test".into(), "--lib".into()];
            if !filter.is_empty() {
                argv.push("--".into());
                argv.push(filter);
            }
            return Ok(ResolvedTestCommand {
                language: TestLanguage::Rust,
                argv,
                cwd: workdir.to_path_buf(),
                scope_label: format!("file:{label}"),
            });
        }
        return Err(TestResolveError::UnsupportedScopeForEcosystem {
            scope: "File",
            language: TestLanguage::Rust,
        });
    }
    if has_python_test_markers(workdir) {
        let argv = vec![
            "python3".into(),
            "-m".into(),
            "pytest".into(),
            path.to_string_lossy().into_owned(),
        ];
        let label = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".to_string());
        return Ok(ResolvedTestCommand {
            language: TestLanguage::Python,
            argv,
            cwd: workdir.to_path_buf(),
            scope_label: format!("file:{label}"),
        });
    }
    Err(TestResolveError::UnsupportedEcosystem(
        workdir.display().to_string(),
    ))
}

/// Validate and tokenize a custom command, returning the argv vector
/// ready for direct (non-shell) execution.
///
/// The resolver re-runs the strict validator as a defense-in-depth
/// measure — even if a caller forgets to validate at the boundary,
/// the resolver still rejects shell metacharacters, redirection,
/// command substitution, and allowlist-prefix smuggling.
///
/// On `Empty` this returns `EmptyCustomCommand` (the legacy variant)
/// so existing callers that distinguish empty input keep working.
pub fn resolve_validated_custom_command(
    cmd: &str,
) -> std::result::Result<ValidatedCustomCommand, TestResolveError> {
    match validate_custom_command(cmd) {
        Ok(v) => Ok(v),
        Err(CustomCommandValidationError::Empty) => Err(TestResolveError::EmptyCustomCommand),
        Err(other) => Err(TestResolveError::CustomCommandInvalid(other)),
    }
}

pub fn has_cargo_manifest(workdir: &Path) -> bool {
    workdir.join("Cargo.toml").exists()
}

pub fn has_python_test_markers(workdir: &Path) -> bool {
    if workdir.join("pyproject.toml").exists()
        || workdir.join("pytest.ini").exists()
        || workdir.join("tox.ini").exists()
        || workdir.join("noxfile.py").exists()
    {
        return true;
    }
    let tests_dir = workdir.join("tests");
    if !tests_dir.is_dir() {
        return false;
    }
    // A bare top-level `tests/` directory is shared with Rust integration
    // tests, so only treat it as a Python marker when it actually contains
    // Python files. This avoids an ambiguous-ecosystem error in Rust
    // workspaces that happen to have a `tests/` directory.
    if let Ok(entries) = std::fs::read_dir(&tests_dir) {
        for entry in entries.flatten() {
            if entry
                .path()
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("py"))
                .unwrap_or(false)
            {
                return true;
            }
        }
    }
    false
}

pub fn detect_language_for_auto(
    workdir: &Path,
) -> std::result::Result<TestLanguage, TestResolveError> {
    let has_rust = has_cargo_manifest(workdir);
    let has_python = has_python_test_markers(workdir);
    match (has_rust, has_python) {
        (true, false) => Ok(TestLanguage::Rust),
        (false, true) => Ok(TestLanguage::Python),
        (true, true) => Err(TestResolveError::AmbiguousEcosystem),
        (false, false) => Err(TestResolveError::UnsupportedEcosystem(
            workdir.display().to_string(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_runner::custom::CustomCommandValidationError;
    use std::fs;

    fn temp_dir_with_files(_name: &str, files: &[&str]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for file in files {
            let path = dir.path().join(file);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(&path, "").unwrap();
        }
        dir
    }

    fn request(scope: TestScope, workdir: &Path) -> TestRunRequest {
        TestRunRequest {
            scope,
            workdir: workdir.to_path_buf(),
            timeout_secs: None,
            stall_timeout_secs: None,
            max_report_bytes: None,
            session_id: None,
            parent_run_id: None,
            execution_cwd: None,
            cancellation: None,
        }
    }

    #[test]
    fn resolves_auto_rust_when_cargo_toml_exists() {
        let dir = temp_dir_with_files("rust", &["Cargo.toml"]);
        let result = resolve_test_command(&request(TestScope::Auto, dir.path())).unwrap();
        assert_eq!(result.language, TestLanguage::Rust);
        assert_eq!(result.argv, vec!["cargo", "test"]);
        assert_eq!(result.scope_label, "auto-rust");
    }

    #[test]
    fn resolves_auto_rust_when_cargo_toml_plus_rust_tests_dir() {
        // Regression: a Cargo workspace may have a top-level `tests/`
        // directory (Rust integration tests). The presence of `tests/`
        // alone must NOT trigger Python detection — that produced
        // `AmbiguousEcosystem` and broke the model-facing `test` tool
        // with `scope: "auto"` in Rust repos.
        let dir = temp_dir_with_files("rust-tests", &["Cargo.toml", "tests/foo.rs"]);
        let result = resolve_test_command(&request(TestScope::Auto, dir.path())).unwrap();
        assert_eq!(result.language, TestLanguage::Rust);
        assert_eq!(result.argv, vec!["cargo", "test"]);
        assert_eq!(result.scope_label, "auto-rust");
    }

    #[test]
    fn resolves_auto_python_when_pytest_markers_exist() {
        let dir = temp_dir_with_files("py", &["pyproject.toml"]);
        let result = resolve_test_command(&request(TestScope::Auto, dir.path())).unwrap();
        assert_eq!(result.language, TestLanguage::Python);
        assert_eq!(result.argv, vec!["python3", "-m", "pytest"]);
        assert_eq!(result.scope_label, "auto-python");
    }

    #[test]
    fn returns_ambiguity_for_mixed_rust_python_root() {
        let dir = temp_dir_with_files("mixed", &["Cargo.toml", "pyproject.toml"]);
        let result = resolve_test_command(&request(TestScope::Auto, dir.path()));
        assert!(matches!(result, Err(TestResolveError::AmbiguousEcosystem)));
    }

    #[test]
    fn resolves_rust_package_scope() {
        let dir = temp_dir_with_files("rust-pkg", &["Cargo.toml"]);
        let result =
            resolve_test_command(&request(TestScope::Package("my-crate".into()), dir.path()))
                .unwrap();
        assert_eq!(result.language, TestLanguage::Rust);
        assert_eq!(result.argv, vec!["cargo", "test", "-p", "my-crate"]);
        assert_eq!(result.scope_label, "package:my-crate");
    }

    #[test]
    fn resolves_python_file_scope() {
        let dir = temp_dir_with_files("py-file", &["tests/__init__.py"]);
        let path = dir.path().join("tests/test_foo.py");
        fs::write(&path, "").unwrap();
        let result =
            resolve_test_command(&request(TestScope::File(path.clone()), dir.path())).unwrap();
        assert_eq!(result.language, TestLanguage::Python);
        assert_eq!(
            result.argv,
            vec!["python3", "-m", "pytest", path.to_string_lossy().as_ref()]
        );
        assert_eq!(result.scope_label, "file:test_foo.py");
    }

    #[test]
    fn resolves_rust_integration_test_file_to_cargo_test_target() {
        let dir = temp_dir_with_files("rust-int", &["Cargo.toml", "tests/foo.rs"]);
        let path = dir.path().join("tests/foo.rs");
        let result = resolve_test_command(&request(TestScope::File(path), dir.path())).unwrap();
        assert_eq!(result.language, TestLanguage::Rust);
        assert_eq!(result.argv, vec!["cargo", "test", "--test", "foo"]);
        assert_eq!(result.scope_label, "file:foo.rs");
    }

    #[test]
    fn resolves_consolidated_family_member_to_its_declared_target() {
        // A consolidated family is one cargo executable whose members live
        // beside it as `.inc` files. Cargo does not auto-discover
        // `tests/<dir>/mod.rs`, so the family is only a target because the
        // manifest declares it — and the declared name is authoritative.
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("Cargo.toml"),
            "[[test]]\nname = \"my_family\"\npath = \"tests/my_family/mod.rs\"\n",
        )
        .unwrap();
        fs::create_dir_all(dir.path().join("tests/my_family")).unwrap();
        fs::write(dir.path().join("tests/my_family/mod.rs"), "").unwrap();
        fs::write(dir.path().join("tests/my_family/member.inc"), "").unwrap();

        let path = dir.path().join("tests/my_family/member.inc");
        let result = resolve_test_command(&request(TestScope::File(path), dir.path())).unwrap();
        assert_eq!(result.language, TestLanguage::Rust);
        assert_eq!(result.argv, vec!["cargo", "test", "--test", "my_family"]);
        assert_eq!(result.scope_label, "file:my_family/member.inc");
    }

    #[test]
    fn resolves_rust_src_file_to_lib_filter() {
        let dir = temp_dir_with_files("rust-src", &["Cargo.toml", "src/foo.rs"]);
        let path = dir.path().join("src/foo.rs");
        let result = resolve_test_command(&request(TestScope::File(path), dir.path())).unwrap();
        assert_eq!(result.language, TestLanguage::Rust);
        assert_eq!(result.argv, vec!["cargo", "test", "--lib", "--", "foo"]);
        assert_eq!(result.scope_label, "file:foo.rs");
    }

    #[test]
    fn resolves_nested_src_file_to_module_path_filter() {
        let dir = temp_dir_with_files("rust-src-nested", &["Cargo.toml", "src/a/b.rs"]);
        let path = dir.path().join("src/a/b.rs");
        let result = resolve_test_command(&request(TestScope::File(path), dir.path())).unwrap();
        assert_eq!(result.argv, vec!["cargo", "test", "--lib", "--", "a::b"]);
    }

    #[test]
    fn resolves_src_mod_rs_to_parent_module_filter() {
        let dir = temp_dir_with_files("rust-src-mod", &["Cargo.toml", "src/a/mod.rs"]);
        let path = dir.path().join("src/a/mod.rs");
        let result = resolve_test_command(&request(TestScope::File(path), dir.path())).unwrap();
        assert_eq!(result.argv, vec!["cargo", "test", "--lib", "--", "a"]);
    }

    #[test]
    fn rejects_rust_file_outside_tests_and_src() {
        let dir = temp_dir_with_files("rust-bench", &["Cargo.toml", "benches/foo.rs"]);
        let path = dir.path().join("benches/foo.rs");
        let result = resolve_test_command(&request(TestScope::File(path), dir.path()));
        assert!(matches!(
            result,
            Err(TestResolveError::UnsupportedScopeForEcosystem {
                scope: "File",
                language: TestLanguage::Rust,
            })
        ));
        let msg = result.unwrap_err().to_string();
        assert!(
            msg.contains("custom: cargo test --lib"),
            "unsupported file error must name the custom alternative, got: {msg}"
        );
        assert!(
            msg.contains("tests/..."),
            "unsupported file error must name the tests/... file shape, got: {msg}"
        );
    }

    #[test]
    fn changed_scope_uses_auto_fallback_with_distinct_label() {
        let dir = temp_dir_with_files("changed-rust", &["Cargo.toml"]);
        let result = resolve_test_command(&request(TestScope::Changed, dir.path())).unwrap();
        assert_eq!(result.language, TestLanguage::Rust);
        // The fallback command matches `auto-rust`, but the label is prefixed
        // so reports are honest about the changed-scope behavior.
        assert_eq!(result.argv, vec!["cargo", "test"]);
        assert_eq!(result.scope_label, "changed-fallback:auto-rust");
    }

    #[test]
    fn changed_scope_python_fallback_label() {
        let dir = temp_dir_with_files("changed-py", &["pyproject.toml"]);
        let result = resolve_test_command(&request(TestScope::Changed, dir.path())).unwrap();
        assert_eq!(result.language, TestLanguage::Python);
        assert_eq!(result.argv, vec!["python3", "-m", "pytest"]);
        assert_eq!(result.scope_label, "changed-fallback:auto-python");
    }

    #[test]
    fn custom_command_is_tokenized_into_argv() {
        let dir = temp_dir_with_files("custom", &[]);
        let result = resolve_test_command(&request(
            TestScope::CustomCommand("cargo test --lib".into()),
            dir.path(),
        ))
        .unwrap();
        assert_eq!(result.language, TestLanguage::Generic);
        assert_eq!(result.argv, vec!["cargo", "test", "--lib"]);
        assert_eq!(result.scope_label, "custom:cargo test");
    }

    #[test]
    fn custom_command_rejects_forbidden_shell_syntax() {
        let dir = temp_dir_with_files("custom-bypass", &[]);
        let result = resolve_test_command(&request(
            TestScope::CustomCommand("cargo test; rm -rf /".into()),
            dir.path(),
        ));
        assert!(matches!(
            result,
            Err(TestResolveError::CustomCommandInvalid(
                CustomCommandValidationError::ForbiddenShellSyntax
            ))
        ));
    }

    #[test]
    fn custom_command_rejects_unsupported_command() {
        let dir = temp_dir_with_files("custom-unsupported", &[]);
        let result = resolve_test_command(&request(
            TestScope::CustomCommand("rm -rf /".into()),
            dir.path(),
        ));
        assert!(matches!(
            result,
            Err(TestResolveError::CustomCommandInvalid(
                CustomCommandValidationError::UnsupportedCommand
            ))
        ));
    }

    #[test]
    fn custom_command_empty_maps_to_empty_custom_error() {
        let dir = temp_dir_with_files("custom-empty", &[]);
        let result =
            resolve_test_command(&request(TestScope::CustomCommand("".into()), dir.path()));
        assert!(matches!(result, Err(TestResolveError::EmptyCustomCommand)));
    }

    #[test]
    fn custom_command_rejects_prefix_collision() {
        let dir = temp_dir_with_files("custom-collision", &[]);
        let result = resolve_test_command(&request(
            TestScope::CustomCommand("pytestevil".into()),
            dir.path(),
        ));
        assert!(matches!(
            result,
            Err(TestResolveError::CustomCommandInvalid(
                CustomCommandValidationError::UnsupportedCommand
            ))
        ));
    }
}
