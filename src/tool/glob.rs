use async_trait::async_trait;
use globset::GlobBuilder;
use ignore::WalkBuilder;
use serde_json::json;
use std::path::{Path, PathBuf};

use crate::error::ToolError;
use crate::tool::contract::{
    IdempotencyClass, ToolCachePolicy, ToolCallerPolicy, ToolContract, ToolEffectClass,
};
use crate::tool::util::{canonicalize_path, is_internal_discovery_name, validate_path};
use crate::tool::{Tool, ToolCategory};

const MAX_PATTERN_SIZE: usize = 4096;
const MAX_WALK_ENTRIES: usize = 100_000;
const DEFAULT_PAGE_LIMIT: usize = 200;
const MAX_PAGE_LIMIT: usize = 1_000;
const MAX_OUTPUT_BYTES: usize = 16 * 1024;
const PAGE_FOOTER_RESERVE: usize = 768;

pub struct GlobTool {
    allowed_root: PathBuf,
    unrestricted: bool,
}

impl GlobTool {
    pub fn new() -> Self {
        Self {
            allowed_root: crate::tool::util::unresolved_workspace_root(),
            unrestricted: false,
        }
    }

    pub fn with_allowed_root(mut self, root: PathBuf) -> Self {
        self.allowed_root = root;
        self.unrestricted = false;
        self
    }
}

impl Default for GlobTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for GlobTool {
    fn remote_class(&self) -> crate::tool::RemoteToolClass {
        crate::tool::RemoteToolClass::Forwarded
    }

    fn name(&self) -> &str {
        "glob"
    }

    fn causal_contract(&self) -> Option<crate::tool_advisor::causal_frontier::ToolCausalContract> {
        crate::tool_advisor::causal_frontier::native_causal_contract("glob")
    }

    fn description(&self) -> &str {
        "Find files matching a glob pattern. Results are sorted and returned in bounded pages (`offset` is zero-based; `limit` defaults to 200, max 1000; each response is capped at 16 KiB). Use the returned `next_offset` to continue. `read` sees ignored files; discovery skips them and `.git`/`.codegg` internals unless include_ignored:true. Note: `.codegg/test-runs/*` may be gitignored — use include_ignored:true or read directly. Always pass `path` as the search root (the 100k-entry cap applies to the root, so a narrow `path` makes `include_ignored` work)."
    }

    fn parameters(&self) -> serde_json::Value {
        json!({
            "type": "object",
            "properties": {
                "pattern": {
                    "type": "string",
                    "description": "Glob pattern to match"
                },
                "path": {
                    "type": "string",
                    "description": "Directory to search in (default: the session workspace root). A relative path resolves against that root."
                },
                "include_ignored": {
                    "type": "boolean",
                    "description": "Include gitignored files (default false; read sees ignored files, discovery skips them unless include_ignored:true)"
                },
                "offset": {
                    "type": "integer",
                    "minimum": 0,
                    "description": "Zero-based index into sorted matches; use next_offset to continue"
                },
                "limit": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": 1000,
                    "description": "Maximum matches in this page (default 200, maximum 1000)"
                }
            },
            "required": ["pattern"]
        })
    }

    fn category(&self) -> ToolCategory {
        ToolCategory::ReadOnly
    }

    fn contract(&self, tool_name: &str, input_schema: serde_json::Value) -> ToolContract {
        ToolContract {
            name: tool_name.to_string(),
            caller_policy: ToolCallerPolicy::DirectOrProgrammatic,
            effect_class: ToolEffectClass::ReadOnly,
            idempotency: IdempotencyClass::Idempotent,
            cache_policy: ToolCachePolicy {
                enabled: true,
                ttl_secs: 60,
                max_entries: 50,
            },
            output_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "pattern": {"type": "string"},
                    "files": {"type": "array", "items": {"type": "string"}},
                    "count": {"type": "integer"},
                    "truncated": {"type": "boolean"}
                },
                "required": ["files"]
            })),
            ..ToolContract::legacy(tool_name, input_schema)
        }
    }

    async fn execute(&self, input: serde_json::Value) -> Result<String, ToolError> {
        if self.unrestricted {
            tracing::warn!("GlobTool executing with unrestricted=true - no path validation");
        }

        let pattern = input["pattern"]
            .as_str()
            .ok_or_else(|| ToolError::Execution("missing 'pattern' parameter".to_string()))?;

        if pattern.len() > MAX_PATTERN_SIZE {
            return Err(ToolError::Execution(format!(
                "pattern exceeds maximum size of {} bytes",
                MAX_PATTERN_SIZE
            )));
        }

        let search_path_str = input["path"].as_str().unwrap_or(".");
        let search_path = Path::new(search_path_str);
        let include_ignored = input
            .get("include_ignored")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let offset = crate::tool::util::json_usize(&input["offset"]).unwrap_or(0);
        let limit = crate::tool::util::json_usize(&input["limit"])
            .unwrap_or(DEFAULT_PAGE_LIMIT)
            .clamp(1, MAX_PAGE_LIMIT);

        let allowed_root = self.allowed_root.clone();
        let unrestricted = self.unrestricted;

        let canonical_search = if unrestricted {
            canonicalize_path(search_path)?
        } else {
            validate_path(search_path, &allowed_root)?
        };

        let glob = GlobBuilder::new(pattern)
            .case_insensitive(false)
            .literal_separator(true)
            .build()
            .map_err(|e| ToolError::Execution(e.to_string()))?;

        let matcher = glob.compile_matcher();

        // Walk the validated root, never the raw request path. `path` defaults
        // to "." and a relative `path` resolves against the workspace root,
        // but this walk started from the process cwd — so it traversed a
        // directory the session does not own and the containment filter below
        // then discarded every match, surfacing as "No files matching ...".
        // The old validate-against-the-process-cwd behavior had been rejecting
        // that walk outright, which masked the split.
        let canonical_search = canonical_search.clone();
        let display_search = canonical_search.clone();
        let walk_root = canonical_search.clone();
        let walk_root_for_skipped = walk_root.clone();
        let canonical_for_skipped = canonical_search.clone();
        let matcher_for_skipped = matcher.clone();

        let walk = WalkBuilder::new(&walk_root)
            .hidden(false)
            .git_ignore(!include_ignored)
            .git_exclude(!include_ignored)
            .ignore(!include_ignored)
            .follow_links(false)
            .filter_entry(move |entry| {
                include_ignored || !is_internal_discovery_name(entry.file_name())
            })
            .build();

        let (matches, truncated, walk_error) = tokio::task::spawn_blocking(move || {
            let mut matches = Vec::new();
            let mut truncated = false;
            let mut walk_error = None;
            for (visited, entry) in walk.enumerate() {
                if visited >= MAX_WALK_ENTRIES {
                    truncated = true;
                    break;
                }
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(error) => {
                        walk_error.get_or_insert_with(|| error.to_string());
                        continue;
                    }
                };
                if entry.file_type().map(|t| t.is_symlink()).unwrap_or(false) {
                    continue;
                }
                let path = entry.into_path();
                if !unrestricted && !path.starts_with(&walk_root) {
                    continue;
                }
                // Glob patterns are expressed relative to the requested
                // search directory, while WalkBuilder yields absolute
                // paths. Match against the root-relative subject so a
                // pattern such as `scripts/verify*.sh` behaves the same
                // regardless of the daemon's process cwd.
                let Ok(relative) = path.strip_prefix(&walk_root) else {
                    continue;
                };
                if !matcher.is_match(relative) {
                    continue;
                }
                let canonical = match path.canonicalize() {
                    Ok(c) => c,
                    Err(error) => {
                        walk_error.get_or_insert_with(|| error.to_string());
                        continue;
                    }
                };

                if !unrestricted && !canonical.starts_with(&canonical_search) {
                    continue;
                }

                matches.push(canonical.display().to_string());
            }
            (matches, truncated, walk_error)
        })
        .await
        .map_err(|e| ToolError::Execution(format!("task join error: {}", e)))?;

        let mut sorted_matches = matches;
        sorted_matches.sort();

        if sorted_matches.is_empty() {
            if let Some(error) = walk_error {
                Err(ToolError::Execution(format!(
                    "glob scan under '{}' failed before finding matches: {error}",
                    display_search.display()
                )))
            } else if truncated {
                Ok(format!(
                    "No files matching '{}' found under '{}' before the {}-entry scan limit (results may be incomplete)",
                    pattern,
                    display_search.display(),
                    MAX_WALK_ENTRIES
                ))
            } else {
                let mut msg = format!(
                    "No files matching '{}' under '{}'",
                    pattern,
                    display_search.display()
                );
                if !include_ignored {
                    let skipped = count_ignored_glob_matches(
                        &walk_root_for_skipped,
                        &matcher_for_skipped,
                        &canonical_for_skipped,
                        unrestricted,
                    );
                    if skipped > 0 {
                        msg.push_str(&format!(
                            " [skipped {skipped} ignored (gitignore); retry include_ignored:true]"
                        ));
                    }
                }
                Ok(msg)
            }
        } else {
            Ok(render_glob_page(
                &sorted_matches,
                offset,
                limit,
                truncated,
                walk_error.as_deref(),
            ))
        }
    }
}

fn render_glob_page(
    matches: &[String],
    offset: usize,
    limit: usize,
    scan_truncated: bool,
    scan_warning: Option<&str>,
) -> String {
    let total = matches.len();
    let start = offset.min(total);
    let end = offset.saturating_add(limit).min(total);
    let mut output = format!(
        "[glob matches_seen={total} offset={offset} limit={limit} scan_truncated={scan_truncated}]\n\n"
    );
    let mut next_offset = start;
    let mut byte_truncated = false;

    for (index, path) in matches.iter().enumerate().skip(start).take(end - start) {
        let available = MAX_OUTPUT_BYTES.saturating_sub(output.len() + PAGE_FOOTER_RESERVE + 1);
        if path.len() > available {
            const SUFFIX: &str = " [path truncated]";
            let prefix = utf8_prefix(path, available.saturating_sub(SUFFIX.len()));
            if prefix.is_empty() {
                byte_truncated = true;
                break;
            }
            output.push_str(prefix);
            output.push_str(SUFFIX);
            output.push('\n');
            next_offset = index + 1;
            byte_truncated = true;
            break;
        }
        output.push_str(path);
        output.push('\n');
        next_offset = index + 1;
    }

    let more_matches = next_offset < total;
    if more_matches || byte_truncated {
        output.push_str(&format!(
            "\n... [truncated: true; next_offset={next_offset}; use offset={next_offset} to continue]"
        ));
    } else if scan_truncated {
        output.push_str(&format!(
            "\n[truncated: true; scan incomplete after {MAX_WALK_ENTRIES} entries; narrow path]"
        ));
    } else {
        output.push_str("\n[truncated: false]");
    }
    if scan_truncated && (more_matches || byte_truncated) {
        output.push_str(&format!(
            "\n[scan incomplete: reached {MAX_WALK_ENTRIES} entries; narrow path for exhaustive results]"
        ));
    }
    if let Some(warning) = scan_warning {
        output.push_str("\n[scan warning: ");
        output.push_str(utf8_prefix(warning, 256));
        output.push(']');
    }
    if start == total && total > 0 {
        output.push_str(&format!("\nNo matches at or after offset={offset}."));
    }
    output
}

fn utf8_prefix(value: &str, max_bytes: usize) -> &str {
    let mut end = value.len().min(max_bytes);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    &value[..end]
}

/// Best-effort count of matches visible only when ignored files are included.
fn count_ignored_glob_matches(
    walk_root: &std::path::Path,
    matcher: &globset::GlobMatcher,
    canonical_search: &std::path::Path,
    unrestricted: bool,
) -> usize {
    let walk = WalkBuilder::new(walk_root)
        .hidden(false)
        .git_ignore(false)
        .git_exclude(false)
        .ignore(false)
        .follow_links(false)
        .filter_entry(|entry| !is_internal_discovery_name(entry.file_name()))
        .build();
    let mut count = 0usize;
    for entry in walk.take(MAX_WALK_ENTRIES) {
        let Ok(entry) = entry else { continue };
        if entry.file_type().map(|t| t.is_symlink()).unwrap_or(false) {
            continue;
        }
        let path = entry.into_path();
        if !unrestricted && !path.starts_with(walk_root) {
            continue;
        }
        let Ok(relative) = path.strip_prefix(walk_root) else {
            continue;
        };
        if !matcher.is_match(relative) {
            continue;
        }
        if unrestricted {
            count += 1;
        } else if let Ok(canonical) = path.canonicalize() {
            if canonical.starts_with(canonical_search) {
                count += 1;
            }
        }
        if count >= 1000 {
            break;
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::Tool;

    #[tokio::test]
    async fn relative_pattern_matches_under_an_alternate_search_root() {
        let temp = tempfile::tempdir().expect("tempdir");
        let workspace = temp.path().join("workspace");
        let search_root = workspace.join("scripts");
        std::fs::create_dir_all(search_root.join("nested")).expect("create dirs");
        std::fs::write(search_root.join("verify.sh"), "#!/bin/sh\n").expect("fixture");
        std::fs::write(search_root.join("nested/verify-extra.sh"), "#!/bin/sh\n")
            .expect("nested fixture");

        let tool = GlobTool::new().with_allowed_root(workspace);
        let result = tool
            .execute(json!({"pattern": "verify*.sh", "path": "scripts"}))
            .await
            .expect("glob should match relative to path");
        assert!(result.contains("verify.sh"), "{result}");
        assert!(!result.contains("verify-extra.sh"), "{result}");
    }

    #[tokio::test]
    async fn nested_relative_pattern_matches_workspace_script() {
        let temp = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(temp.path().join("scripts")).expect("create scripts");
        std::fs::write(temp.path().join("scripts/verify.sh"), "#!/bin/sh\n").expect("fixture");
        let tool = GlobTool::new().with_allowed_root(temp.path().to_path_buf());
        let result = tool
            .execute(json!({"pattern": "scripts/verify*.sh"}))
            .await
            .expect("glob should match workspace-relative path");
        assert!(result.contains("verify.sh"), "{result}");
    }

    #[tokio::test]
    async fn single_star_does_not_match_across_path_separators() {
        let temp = tempfile::tempdir().expect("tempdir");
        let crate_dir = temp.path().join("crates/core");
        std::fs::create_dir_all(crate_dir.join("fuzz")).expect("create fixture dirs");
        std::fs::write(crate_dir.join("Cargo.toml"), "[package]\n").expect("fixture");
        std::fs::write(crate_dir.join("fuzz/Cargo.toml"), "[package]\n").expect("nested fixture");
        let tool = GlobTool::new().with_allowed_root(temp.path().to_path_buf());
        let shallow = tool
            .execute(json!({"pattern": "crates/*/Cargo.toml"}))
            .await
            .expect("single-star glob");
        assert!(shallow.contains("core/Cargo.toml"), "{shallow}");
        assert!(
            !shallow.contains("fuzz/Cargo.toml"),
            "single-star glob must not match path separators; got: {shallow}"
        );
        let recursive = tool
            .execute(json!({"pattern": "crates/**/*.toml"}))
            .await
            .expect("recursive glob");
        assert!(
            recursive.contains("fuzz/Cargo.toml"),
            "double-star glob must match nested files; got: {recursive}"
        );
    }

    #[tokio::test]
    async fn glob_pages_sorted_matches_with_a_resumable_offset() {
        let temp = tempfile::tempdir().expect("tempdir");
        for name in ["c.txt", "a.txt", "b.txt"] {
            std::fs::write(temp.path().join(name), name).expect("fixture");
        }
        let tool = GlobTool::new().with_allowed_root(temp.path().to_path_buf());
        let first = tool
            .execute(json!({
                "pattern": "*.txt",
                "path": temp.path().to_string_lossy(),
                "limit": 1
            }))
            .await
            .expect("first page");
        assert!(first.contains("a.txt"), "{first}");
        assert!(!first.contains("b.txt"), "{first}");
        assert!(first.contains("next_offset=1"), "{first}");

        let second = tool
            .execute(json!({
                "pattern": "*.txt",
                "path": temp.path().to_string_lossy(),
                "offset": 1,
                "limit": 1
            }))
            .await
            .expect("second page");
        assert!(second.contains("b.txt"), "{second}");
        assert!(!second.contains("a.txt"), "{second}");
        assert!(second.contains("next_offset=2"), "{second}");
    }

    #[test]
    fn glob_page_respects_byte_cap_and_reports_continuation() {
        let matches = (0..100)
            .map(|index| format!("{}-{index}", "a".repeat(300)))
            .collect::<Vec<_>>();
        let output = render_glob_page(&matches, 0, 100, false, None);
        assert!(output.len() <= MAX_OUTPUT_BYTES, "{} bytes", output.len());
        assert!(output.contains("truncated: true"), "{output}");
        assert!(output.contains("next_offset="), "{output}");
    }

    #[test]
    fn glob_scan_cap_is_never_reported_as_complete() {
        let output = render_glob_page(&["a.txt".to_string()], 0, 10, true, None);
        assert!(output.contains("truncated: true"), "{output}");
        assert!(!output.contains("truncated: false"), "{output}");
        assert!(output.contains("scan incomplete"), "{output}");
        assert!(!output.contains("next_offset="), "{output}");
    }

    #[tokio::test]
    async fn glob_skips_git_and_codegg_by_default() {
        let temp = tempfile::tempdir().expect("glob fixture");
        std::fs::create_dir_all(temp.path().join(".git/hooks")).unwrap();
        std::fs::create_dir_all(temp.path().join(".codegg/runs")).unwrap();
        std::fs::write(temp.path().join(".git/hooks/pre-commit.sample"), "x").unwrap();
        std::fs::write(temp.path().join(".codegg/runs/run.json"), "x").unwrap();
        std::fs::write(temp.path().join("a.txt"), "x").unwrap();
        let tool = GlobTool::new().with_allowed_root(temp.path().to_path_buf());
        let out = tool
            .execute(json!({"pattern": "**/*", "path": temp.path().to_string_lossy()}))
            .await
            .expect("glob");
        assert!(out.contains("a.txt"), "{out}");
        assert!(!out.contains(".git"), "{out}");
        assert!(!out.contains(".codegg"), "{out}");
        let included = tool
            .execute(json!({
                "pattern": "**/*",
                "path": temp.path().to_string_lossy(),
                "include_ignored": true
            }))
            .await
            .expect("glob include_ignored");
        assert!(included.contains(".git"), "{included}");
        assert!(included.contains(".codegg"), "{included}");
    }
}
