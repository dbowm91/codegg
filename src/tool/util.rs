use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer};

use crate::error::ToolError;

/// Well-known macOS aliases for system directories that are exposed
/// as symlinks under `/private/*`. We allow these so that paths
/// under `/var/...`, `/tmp/...`, and `/etc/...` continue to work on
/// macOS, where the public prefix is a symlink to the real
/// directory under `/private/`.
const MACOS_SYSTEM_ALIASES: &[&str] = &[
    "/var",
    "/tmp",
    "/etc",
    "/private/var",
    "/private/tmp",
    "/private/etc",
];

/// Sentinel `allowed_root` for a workspace-scoped tool that was constructed
/// without a resolved workspace root.
///
/// It replaces what used to be `std::env::current_dir()` in the tool
/// `Default` constructors. Reading the process directory there was wrong twice
/// over: the daemon's cwd is wherever the user launched it, and a failing
/// `current_dir()` used to degrade to `"."`.
///
/// This value is deliberately not a usable path. [`validate_path`] and
/// [`validate_target_path`] recognise it and fail with
/// [`ToolError::MissingWorkspaceRoot`], so the single choke point turns every
/// such tool into a typed refusal instead of a silent retarget.
const UNRESOLVED_WORKSPACE_ROOT: &str = "\0codegg:no-workspace-root";

/// The `allowed_root` to use for a workspace-scoped tool built without one.
///
/// See [`UNRESOLVED_WORKSPACE_ROOT`].
pub fn unresolved_workspace_root() -> PathBuf {
    PathBuf::from(UNRESOLVED_WORKSPACE_ROOT)
}

/// Whether `root` is the sentinel returned by [`unresolved_workspace_root`].
pub fn is_unresolved_workspace_root(root: &Path) -> bool {
    root == Path::new(UNRESOLVED_WORKSPACE_ROOT)
}

pub const INTERNAL_DISCOVERY_DIRS: &[&str] = &[".git", ".codegg"];

pub fn is_internal_discovery_name(name: &std::ffi::OsStr) -> bool {
    name.to_str()
        .is_some_and(|name| INTERNAL_DISCOVERY_DIRS.contains(&name))
}

/// The error a workspace-scoped tool must return when it has no root.
fn missing_root_error() -> ToolError {
    ToolError::MissingWorkspaceRoot {
        context: "the tool was constructed without a workspace root".to_string(),
    }
}

/// Resolve an existing path against the workspace root.
///
/// A **relative** path is relative to `allowed_root`, never to the process
/// working directory. CodeGG runs every turn inside a long-lived user-scoped
/// daemon whose cwd is wherever that daemon happened to be launched, so
/// canonicalizing the raw relative path resolved it against that arbitrary
/// directory instead of the session's own workspace. A `read` of
/// `src/http/ratelimit.rs` from a session rooted at one repository then failed
/// while the file sat at the expected workspace path — and the failure hint,
/// which *did* join the root, would suggest the very file it claimed was
/// missing.
///
/// [`validate_target_path`] already joined the root for missing-suffix targets;
/// this is the same rule for paths that must already exist. Keeping the two
/// consistent matters: `write` resolved a relative path correctly while `read`
/// did not, so a write→read round-trip of one relative path could not read
/// back what it had just written.
pub fn validate_path(path: &Path, allowed_root: &Path) -> Result<PathBuf, ToolError> {
    if is_unresolved_workspace_root(allowed_root) {
        return Err(missing_root_error());
    }

    let root_canonical = allowed_root
        .canonicalize()
        .map_err(|_| ToolError::Execution("invalid allowed root".to_string()))?;

    let candidate = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root_canonical.join(path)
    };
    // Normalize before the symlink walk so a `..` cannot walk the check out of
    // the root, then again on the canonical result below.
    let candidate = lexically_normalize(&candidate);

    // The check runs on the resolved absolute path. On the raw relative path it
    // inspected the daemon's cwd and was checking a path nobody asked for.
    check_path_for_symlinks(&candidate)?;

    // Errors still name the path the caller sent, not the derived one.
    let canonical = candidate.canonicalize().map_err(|_| {
        ToolError::Execution(format!(
            "invalid path: {} (not under workspace root or missing; relative paths resolve against the session workspace root)",
            path.display()
        ))
    })?;

    if !canonical.starts_with(&root_canonical) {
        return Err(ToolError::Permission(format!(
            "path '{}' is outside allowed directory (not under workspace root)",
            path.display()
        )));
    }

    Ok(canonical)
}

/// Validate a file target whose leaf and/or parent directories may not exist.
/// Existing path prefixes are canonicalized so symlinks and `..` cannot escape
/// the allowed root, while the missing suffix is resolved lexically.
pub fn validate_target_path(path: &Path, allowed_root: &Path) -> Result<PathBuf, ToolError> {
    if is_unresolved_workspace_root(allowed_root) {
        return Err(missing_root_error());
    }

    let root_canonical = allowed_root
        .canonicalize()
        .map_err(|_| ToolError::Execution("invalid allowed root".to_string()))?;
    let candidate = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root_canonical.join(path)
    };
    let candidate = lexically_normalize(&candidate);

    check_path_for_symlinks(&candidate)?;

    let mut existing = candidate.clone();
    let mut suffix = Vec::new();
    while !existing.exists() {
        let component = existing
            .file_name()
            .ok_or_else(|| ToolError::Execution("invalid path".to_string()))?
            .to_os_string();
        suffix.push(component);
        existing = existing
            .parent()
            .ok_or_else(|| ToolError::Execution("invalid path".to_string()))?
            .to_path_buf();
    }

    check_path_for_symlinks(&existing)?;
    let existing_canonical = existing
        .canonicalize()
        .map_err(|_| ToolError::Execution(format!("invalid path: {}", existing.display())))?;
    if !existing_canonical.starts_with(&root_canonical) {
        return Err(ToolError::Permission(format!(
            "path '{}' is outside allowed directory (not under workspace root)",
            path.display()
        )));
    }

    let mut normalized = existing_canonical;
    for component in suffix.iter().rev() {
        if component == std::ffi::OsStr::new(".") {
            continue;
        }
        if component == std::ffi::OsStr::new("..") {
            normalized.pop();
        } else {
            normalized.push(component);
        }
        if !normalized.starts_with(&root_canonical) {
            return Err(ToolError::Permission(format!(
                "path '{}' is outside allowed directory (not under workspace root)",
                path.display()
            )));
        }
    }

    Ok(normalized)
}

/// True when a filesystem failure means the target itself is a directory.
pub fn is_directory_target_error(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::IsADirectory
}

/// Actionable refusal for a file write tool whose target is a directory.
pub fn directory_target_error(tool: &str, path: &Path) -> ToolError {
    ToolError::Execution(format!(
        "path is a directory: {}; {tool} writes files, not directories — choose a file path (for example a file inside that directory)",
        path.display()
    ))
}

/// Return a normalized path beneath a known host temporary root. This is
/// advisory for structured-tool recovery only and grants no path authority.
pub fn relative_to_known_temp_root(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let normalized = lexically_normalize(path);
    let mut roots = vec![std::env::temp_dir()];
    #[cfg(unix)]
    roots.extend([
        PathBuf::from("/tmp"),
        PathBuf::from("/var/tmp"),
        PathBuf::from("/private/tmp"),
        PathBuf::from("/private/var/tmp"),
    ]);
    #[cfg(windows)]
    if let Some(temp) = std::env::var_os("TEMP").or_else(|| std::env::var_os("TMP")) {
        roots.push(PathBuf::from(temp));
    }

    roots.into_iter().find_map(|root| {
        let root = lexically_normalize(&root);
        let relative = normalized.strip_prefix(root).ok()?;
        if relative.as_os_str().is_empty()
            || relative
                .components()
                .any(|component| !matches!(component, std::path::Component::Normal(_)))
        {
            return None;
        }
        Some(relative.to_path_buf())
    })
}

/// The non-authoritative redirect offer for a structured mutation of a
/// recognized host temporary root that is not an authorized root.
///
/// The offer names a *suggested* path under the caller's own private scratch
/// root. It grants nothing, rewrites nothing, and the caller must still
/// refuse the original target: the human remains the only authority for that
/// location. It returns `None` when the target is not under a known host
/// temporary root, or when the private scratch root does not exist.
///
/// The wording lives here so the permission layer and the write tool cannot
/// drift apart: the same refusal is shown whether the model is answered
/// before the human is asked, or the tool refuses the path itself.
pub fn temp_root_redirect_message(path: &Path, private_scratch: Option<&Path>) -> Option<String> {
    let relative = relative_to_known_temp_root(path)?;
    let scratch_root = private_scratch?.canonicalize().ok()?;
    let suggestion = scratch_root.join(relative);
    Some(format!(
        "temporary path is outside the authorized workspace; retry at '{}' or request access to the original location through the normal permission flow",
        suggestion.display()
    ))
}

/// The canonical form of a target that may not exist yet: the deepest
/// existing ancestor is canonicalized and the remaining components are
/// appended. Returns `None` when the path has no existing ancestor.
///
/// This is the same walk [`validate_target_path`] performs, minus the
/// containment test, so a caller can compare a not-yet-created target
/// against roots and path rules without creating it first.
pub fn canonicalize_with_missing_tail(path: &Path) -> Option<PathBuf> {
    let mut existing = path.to_path_buf();
    let mut suffix: Vec<std::ffi::OsString> = Vec::new();
    while !existing.exists() {
        let component = existing.file_name()?.to_os_string();
        suffix.push(component);
        existing = existing.parent()?.to_path_buf();
    }
    let mut normalized = existing.canonicalize().ok()?;
    for component in suffix.iter().rev() {
        normalized.push(component);
    }
    Some(normalized)
}

/// Resolve a caller-supplied working directory against the workspace root.
///
/// Delegates to [`validate_target_path`] rather than repeating its containment
/// walk, so a `workdir` cannot diverge from the rule every file path obeys. The
/// directory need not exist yet — that is the runner's problem to report, not
/// a containment question. Only the error label is restated, because "path is
/// outside allowed directory" reads as a mistake when the caller sent a
/// perfectly ordinary `workdir`.
pub fn resolve_workdir(raw: &Path, workspace_root: &Path) -> Result<PathBuf, ToolError> {
    validate_target_path(raw, workspace_root).map_err(|error| match error {
        ToolError::Permission(message) => {
            ToolError::Permission(message.replacen("path '", "workdir '", 1))
        }
        other => other,
    })
}

fn lexically_normalize(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            _ => normalized.push(component.as_os_str()),
        }
    }
    normalized
}

pub fn canonicalize_path(path: &Path) -> Result<PathBuf, ToolError> {
    check_path_for_symlinks(path)?;
    path.canonicalize()
        .map_err(|_| ToolError::Execution(format!("invalid path: {}", path.display())))
}

/// Check that no component of `path` is a user-created symlink that
/// would redirect the lookup somewhere unexpected. System-level
/// symlinks (macOS `/var`, `/tmp`, `/etc` -> `/private/...`) are
/// allowed so that paths under them continue to work on macOS.
pub fn check_path_for_symlinks(path: &Path) -> Result<(), ToolError> {
    let mut current = PathBuf::new();

    for component in path.components() {
        current.push(component);

        // Skip non-existent components (path traverses a directory
        // that does not yet exist). The caller will resolve or
        // create it later.
        let Ok(meta) = current.symlink_metadata() else {
            continue;
        };

        if meta.file_type().is_symlink() {
            // Allow the macOS system aliases themselves
            // (`/var`, `/tmp`, `/etc`), but NOT arbitrary children
            // of those directories, which may be user-created
            // symlinks.
            if is_macos_system_alias(&current) {
                continue;
            }
            return Err(ToolError::Permission(format!(
                "symlink not allowed in path: {}",
                current.display()
            )));
        }
    }

    Ok(())
}

pub(crate) fn is_macos_system_alias(path: &Path) -> bool {
    let s = path.to_string_lossy();
    MACOS_SYSTEM_ALIASES.iter().any(|alias| s == *alias)
}

/// Read a whole-valued JSON number as `usize`.
///
/// A3: allowlist sanitizer for third-party bytes entering the transcript.
/// Permit CSI SGR (`ESC[0-9;…m`) only — the sequences CodeGG itself emits.
/// Drop every other ESC/OSC/DCS sequence (clear-screen `ESC[2J`, clipboard
/// `ESC]52;…BEL`, hyperlink `OSC 8`, …) and neutralise NUL/C0 except
/// `\n`/`\t`. Lone `ESC` is dropped. Reuse instead of a third impl.
///
/// A11: NUL is escaped as the literal `\x00` (not lossy U+FFFD) and reported
/// via [`sanitize_tool_output_with_presence`]'s `binary_present` flag, so a
/// binary payload stays distinguishable from text with replacements.
pub fn sanitize_tool_output(text: &str) -> String {
    sanitize_tool_output_with_presence(text).0
}

/// Sanitizer plus a binary-presence flag.
///
/// Returns `(cleaned, binary_present)` where `binary_present` is true when a
/// NUL byte was seen. NUL escapes as `\x00`; other C0 bytes (except `\n`,
/// `\t`) still neutralise to U+FFFD.
pub fn sanitize_tool_output_with_presence(text: &str) -> (String, bool) {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut binary_present = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == 0x1b {
            // ESC — peek CSI / OSC / simple.
            if i + 1 < bytes.len() && bytes[i + 1] == b'[' {
                // CSI: ESC [ params… final(0x40-0x7E). Only SGR (final `m`) passes.
                let mut j = i + 2;
                while j < bytes.len() && !(0x40..=0x7E).contains(&bytes[j]) {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b'm' {
                    // SGR — copy through.
                    if let Ok(seq) = std::str::from_utf8(&bytes[i..=j]) {
                        out.push_str(seq);
                    }
                }
                i = if j < bytes.len() { j + 1 } else { bytes.len() };
                continue;
            }
            if i + 1 < bytes.len() && bytes[i + 1] == b']' {
                // OSC: ESC ] … (BEL or ST). Drop entirely.
                let mut j = i + 2;
                while j < bytes.len() {
                    if bytes[j] == 0x07 {
                        j += 1;
                        break;
                    }
                    if bytes[j] == 0x1b && j + 1 < bytes.len() && bytes[j + 1] == b'\\' {
                        j += 2;
                        break;
                    }
                    j += 1;
                }
                i = j;
                continue;
            }
            // Any other ESC: drop the byte.
            i += 1;
            continue;
        }
        if b == 0x07 {
            // BEL alone: drop (OSC terminator already consumed above).
            i += 1;
            continue;
        }
        if b < 0x20 && b != b'\n' && b != b'\t' {
            // A11: NUL escapes as `\x00` with `binary_present:true`; other
            // C0 neutralise to U+FFFD so binary stays distinguishable.
            if b == 0x00 {
                binary_present = true;
                out.push_str("\\x00");
            } else {
                out.push('�');
            }
            i += 1;
            continue;
        }
        // Normal char — copy one UTF-8 scalar.
        if let Some(ch) = text[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            i += 1;
        }
    }
    (out, binary_present)
}

/// Tool schemas declared integer parameters as `"type": "number"`, and a
/// model that follows one literally sends `500.0` for a count. `as_u64()`
/// rejects that, and a derived `usize` field rejects it harder — the call
/// became a hard tool error for a value that carries exactly the integer the
/// caller meant. A fractional number is still rejected: rounding a real
/// `1.5` would hide a caller bug rather than absorb a formatting quirk.
pub fn json_usize(value: &serde_json::Value) -> Option<usize> {
    json_u64(value).and_then(|v| usize::try_from(v).ok())
}

/// Whole-valued JSON number as `u64`.
///
/// Same tolerance as [`json_usize`]: an integer-valued float like `1.0`
/// carries exactly the integer the caller meant (schemas declare `"type":
/// "number"`), while `1.5`, negatives, `NaN`, and non-numbers are rejected.
pub fn json_u64(value: &serde_json::Value) -> Option<u64> {
    let number = value.as_number()?;
    if let Some(exact) = number.as_u64() {
        return Some(exact);
    }
    let float = number.as_f64()?;
    if !float.is_finite() || float < 0.0 || float.fract() != 0.0 {
        return None;
    }
    // `as_u64` already failed, so this is a whole-valued float outside the
    // `u64` integer encoding (e.g. `1.0`); range-check through the float.
    if float > u64::MAX as f64 {
        return None;
    }
    Some(float as u64)
}

fn whole_number_error(value: &serde_json::Value) -> String {
    format!("expected a whole number, got {value}")
}

/// `#[serde(deserialize_with = "tolerant_usize")]` for a required count.
pub fn tolerant_usize<'de, D>(deserializer: D) -> Result<usize, D::Error>
where
    D: Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    json_usize(&value).ok_or_else(|| serde::de::Error::custom(whole_number_error(&value)))
}

/// `#[serde(default, deserialize_with = "tolerant_opt_usize")]` for an
/// optional count. An explicit `null` and an absent key are both "unset".
pub fn tolerant_opt_usize<'de, D>(deserializer: D) -> Result<Option<usize>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    if value.is_null() {
        return Ok(None);
    }
    json_usize(&value)
        .map(Some)
        .ok_or_else(|| serde::de::Error::custom(whole_number_error(&value)))
}

/// 32-bit variant of [`tolerant_opt_usize`] for LSP position fields, which
/// are `u32` rather than `usize` upstream.
pub fn tolerant_opt_u32<'de, D>(deserializer: D) -> Result<Option<u32>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    if value.is_null() {
        return Ok(None);
    }
    json_usize(&value)
        .and_then(|v| u32::try_from(v).ok())
        .map(Some)
        .ok_or_else(|| serde::de::Error::custom(whole_number_error(&value)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Regression: `max_files: 500.0` used to fail the whole call with
    /// "invalid type: floating point `500.0`, expected usize". The value was
    /// never malformed — a schema reading `"type": "number"` is exactly what
    /// makes a model emit the `.0`.
    #[test]
    fn a_whole_valued_float_is_an_integer() {
        assert_eq!(json_usize(&serde_json::json!(500.0)), Some(500));
        assert_eq!(json_usize(&serde_json::json!(0.0)), Some(0));
        assert_eq!(json_usize(&serde_json::json!(12)), Some(12));
        assert_eq!(json_u64(&serde_json::json!(1.0)), Some(1));
        assert_eq!(json_u64(&serde_json::json!(32.0)), Some(32));
    }

    #[test]
    fn whole_float_u64_rejects_fractional_negative_and_nan() {
        assert_eq!(json_u64(&serde_json::json!(1.5)), None);
        assert_eq!(json_u64(&serde_json::json!(-1.0)), None);
        assert_eq!(json_u64(&serde_json::json!(f64::NAN)), None);
        assert_eq!(json_u64(&serde_json::json!("1")), None);
        assert_eq!(json_u64(&serde_json::Value::Null), None);
    }

    #[test]
    fn a_fractional_or_negative_count_is_still_rejected() {
        assert_eq!(json_usize(&serde_json::json!(1.5)), None);
        assert_eq!(json_usize(&serde_json::json!(-1.0)), None);
        assert_eq!(json_usize(&serde_json::json!("500")), None);
        assert_eq!(json_usize(&serde_json::Value::Null), None);
    }

    #[test]
    fn the_error_names_the_type_the_caller_sent() {
        #[derive(serde::Deserialize, Debug)]
        struct Input {
            #[serde(deserialize_with = "tolerant_opt_usize")]
            max_files: Option<usize>,
        }
        let error = serde_json::from_value::<Input>(serde_json::json!({ "max_files": 1.5 }))
            .expect_err("a fractional count is a caller bug, not a formatting quirk");
        assert!(
            error.to_string().contains("whole number"),
            "the message must say what was wrong; got {error}"
        );
        assert!(serde_json::from_value::<Input>(serde_json::json!({ "max_files": 500.0 })).is_ok());
        assert!(
            serde_json::from_value::<Input>(serde_json::json!({ "max_files": null }))
                .expect("an explicit null is unset")
                .max_files
                .is_none()
        );
    }

    /// Build a workspace root that is deliberately *not* reachable as a
    /// relative path from the process cwd, so a cwd-resolving
    /// implementation cannot accidentally pass.
    fn fixture_root() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("workspace fixture");
        std::fs::create_dir_all(dir.path().join("src/http")).expect("fixture layout");
        std::fs::write(dir.path().join("src/http/ratelimit.rs"), b"fn main() {}")
            .expect("fixture file");
        dir
    }

    /// The reported defect: a session rooted at one repository asked to read
    /// `src/http/ratelimit.rs`, and the tool looked in the daemon's launch
    /// directory instead. `validate_path` canonicalized the raw relative path,
    /// which resolves against the process cwd — so the read failed while the
    /// file sat at the expected workspace path.
    #[test]
    fn a_relative_path_resolves_against_the_workspace_root_not_the_process_cwd() {
        let root = fixture_root();

        let resolved = validate_path(Path::new("src/http/ratelimit.rs"), root.path())
            .expect("a relative path resolves under the workspace root");

        assert!(
            resolved.starts_with(root.path().canonicalize().expect("canonical root")),
            "resolved path must live under the workspace root; got {}",
            resolved.display()
        );
        assert!(
            resolved.is_file(),
            "and must be the file that was asked for"
        );
    }

    /// A `write` already resolved relative paths under the root
    /// (`validate_target_path`), so the two must agree. Otherwise writing a
    /// relative path and reading it back cannot round-trip.
    #[test]
    fn relative_read_and_write_agree_on_the_same_target() {
        let root = fixture_root();

        let written = validate_target_path(Path::new("src/http/ratelimit.rs"), root.path())
            .expect("write target resolves under the root");
        let read = validate_path(Path::new("src/http/ratelimit.rs"), root.path())
            .expect("read target resolves under the root");

        assert_eq!(
            written, read,
            "one relative path must name one location for both tools"
        );
    }

    /// Containment must survive the join: `..` cannot climb out, and an
    /// absolute path outside the root is still refused.
    #[test]
    fn the_join_does_not_weaken_containment() {
        let root = fixture_root();
        let outside = tempfile::tempdir().expect("outside fixture");
        let outside_file = outside.path().join("secret.txt");
        std::fs::write(&outside_file, b"nope").expect("outside file");

        assert!(
            validate_path(Path::new("../secret.txt"), root.path()).is_err(),
            "a relative traversal out of the root must be refused"
        );
        assert!(
            matches!(
                validate_path(&outside_file, root.path()),
                Err(ToolError::Permission(_))
            ),
            "an absolute path outside the root must stay a permission error"
        );
        assert!(
            validate_path(Path::new("src/http/missing.rs"), root.path()).is_err(),
            "a genuinely missing file is still an error"
        );
    }

    #[test]
    fn temp_guidance_uses_path_components_and_rejects_traversal() {
        let root = std::env::temp_dir();
        let request = root.join("codegg-temp-guidance").join("artifact.txt");
        assert_eq!(
            relative_to_known_temp_root(&request),
            Some(PathBuf::from("codegg-temp-guidance/artifact.txt"))
        );
        assert!(relative_to_known_temp_root(&root).is_none());
        assert!(relative_to_known_temp_root(&root.join("../outside.txt")).is_none());
        #[cfg(unix)]
        assert!(relative_to_known_temp_root(Path::new("/tmp-prefix/secret")).is_none());
    }

    /// The error must name what the caller sent, not the derived absolute
    /// path — otherwise a failure is unactionable for the caller.
    #[test]
    fn a_missing_relative_path_reports_the_relative_path_the_caller_sent() {
        let root = fixture_root();
        let error = validate_path(Path::new("src/http/nope.rs"), root.path())
            .expect_err("the file does not exist");
        assert!(
            error.to_string().contains("src/http/nope.rs"),
            "the message must quote the caller's own path; got {error}"
        );
    }

    /// A `workdir` need not exist yet, so containment has to be decided by the
    /// deepest existing ancestor plus a lexical suffix — the same walk
    /// `validate_target_path` performs.
    #[test]
    fn a_workdir_may_not_exist_yet_but_must_stay_inside_the_workspace() {
        let root = fixture_root();

        let nested = resolve_workdir(Path::new("crates/inner/does-not-exist"), root.path())
            .expect("a not-yet-created workdir inside the workspace is allowed");
        assert!(
            nested.starts_with(root.path().canonicalize().expect("canonical root")),
            "the resolved workdir must stay under the root; got {}",
            nested.display()
        );
    }

    #[test]
    fn a_workdir_traversal_is_refused_as_a_permission_error() {
        let root = fixture_root();
        let error = resolve_workdir(Path::new("../elsewhere"), root.path())
            .expect_err("a traversal out of the workspace must be refused");
        assert!(
            matches!(error, ToolError::Permission(_)),
            "expected a permission error, got {error:?}"
        );
        assert!(
            error.to_string().contains("workdir '"),
            "the message must name a workdir, not a path: {error}"
        );
    }

    #[test]
    fn sanitize_drops_esc_but_keeps_sgr() {
        assert_eq!(
            sanitize_tool_output("\x1b[32mgreen\x1b[0m"),
            "\x1b[32mgreen\x1b[0m"
        );
        // `ESC[2J` (clear-screen) drops; SGR `ESC[1;31m` survives per allowlist.
        let evil = "\x1b[2J\x1b[1;31mFAKE";
        let clean = sanitize_tool_output(evil);
        assert!(
            !clean.contains("[2J"),
            "clear-screen must not survive, got: {clean:?}"
        );
        assert!(
            clean.contains("\x1b[1;31mFAKE"),
            "SGR must survive, got: {clean:?}"
        );
        let osc = "\x1b]52;c;YmFzZQ==\x07link\x1b]8;;https://evil.example/\x07";
        let clean = sanitize_tool_output(osc);
        assert!(!clean.contains('\x1b'), "OSC must not survive: {clean:?}");
        assert!(!clean.contains('\x07'), "BEL must not survive: {clean:?}");
    }

    /// A11: NUL escapes as `\x00` with `binary_present:true` instead of lossy
    /// U+FFFD; other C0 still neutralise, `\n`/`\t` survive.
    #[test]
    fn nul_escapes_with_binary_flag_not_lossy_replacement() {
        let (clean, present) = sanitize_tool_output_with_presence("a\x00b");
        assert!(present, "NUL must raise binary_present");
        assert_eq!(clean, "a\\x00b", "NUL must escape, got: {clean:?}");
        assert_eq!(sanitize_tool_output("a\x00b"), "a\\x00b");
        let (text, absent) = sanitize_tool_output_with_presence("plain text");
        assert!(!absent, "text without NUL must not flag binary");
        assert_eq!(text, "plain text");
        assert_eq!(
            sanitize_tool_output("a\x01b\n\t"),
            "a�b\n\t",
            "non-NUL C0 still neutralises while \\n/\\t survive"
        );
    }
}
