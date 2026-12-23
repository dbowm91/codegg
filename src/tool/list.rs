use crate::error::ToolError;
use crate::tool::contract::{
    IdempotencyClass, ToolCachePolicy, ToolCallerPolicy, ToolContract, ToolEffectClass,
};
use crate::tool::util::{
    canonicalize_path, is_internal_discovery_name, tolerant_opt_usize, validate_path,
};
use crate::tool::{Tool, ToolCategory};
use async_trait::async_trait;
use ignore::WalkBuilder;
use serde::Deserialize;
use std::path::PathBuf;
use tokio::task;

const MAX_WALK_ENTRIES: usize = 100_000;

#[derive(Debug, Deserialize)]
struct ListInput {
    path: Option<String>,
    #[serde(default, deserialize_with = "tolerant_opt_usize")]
    offset: Option<usize>,
    #[serde(default, deserialize_with = "tolerant_opt_usize")]
    max_files: Option<usize>,
    #[serde(default)]
    include_ignored: bool,
}

pub struct ListTool {
    allowed_root: Option<PathBuf>,
    unrestricted: bool,
}

impl ListTool {
    pub fn new() -> Self {
        Self {
            allowed_root: None,
            unrestricted: false,
        }
    }

    pub fn with_allowed_root(mut self, root: PathBuf) -> Self {
        self.allowed_root = Some(root);
        self
    }

    pub fn with_unrestricted(mut self) -> Self {
        self.unrestricted = true;
        self
    }
}

impl Default for ListTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for ListTool {
    fn remote_class(&self) -> crate::tool::RemoteToolClass {
        crate::tool::RemoteToolClass::Forwarded
    }

    fn name(&self) -> &str {
        "list"
    }

    fn description(&self) -> &str {
        "List directory tree with ignore patterns (node_modules, .git, etc.). Results are sorted and returned in bounded pages (`offset` is zero-based; `max_files` defaults to 300). Use the returned `next_offset` to continue; each scan is capped at 100,000 entries. Workspace-scoped; resolves against the session workspace root. `read` sees ignored files; discovery skips them and `.git`/`.codegg` internals unless include_ignored:true. Note: `.codegg/test-runs/*` may be gitignored — use include_ignored:true or read directly."
    }

    fn parameters(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Directory to list (default: the session workspace root). A relative path resolves against that root."
                },
                "offset": {
                    "type": "integer",
                    "minimum": 0,
                    "description": "Zero-based index into sorted entries; use next_offset to continue"
                },
                "max_files": {
                    "type": "integer",
                    "minimum": 1,
                    "description": "Maximum entries in this page (default: 300)"
                },
                "include_ignored": {
                    "type": "boolean",
                    "description": "Include gitignored files (default false; read sees ignored files, discovery skips them unless include_ignored:true)"
                }
            }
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
                ttl_secs: 30,
                max_entries: 50,
            },
            output_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "entries": {"type": "array", "items": {"type": "string"}},
                    "count": {"type": "integer"},
                    "entries_seen": {"type": "integer"},
                    "offset": {"type": "integer"},
                    "next_offset": {"type": "integer"},
                    "truncated": {"type": "boolean"}
                },
                "required": ["entries"]
            })),
            ..ToolContract::legacy(tool_name, input_schema)
        }
    }

    async fn execute(&self, input: serde_json::Value) -> Result<String, ToolError> {
        let parsed: ListInput = serde_json::from_value(input)
            .map_err(|e| ToolError::Execution(format!("invalid list input: {e}")))?;

        // An omitted `path` lists the session's workspace. It used to default
        // to the daemon process's own current directory, which under the
        // daemon is whatever tree the daemon was launched from — so a session
        // listing "its" directory could be reading an unrelated repository.
        let root = self.allowed_root.clone();
        let dir = match parsed.path.as_ref() {
            Some(raw) => PathBuf::from(raw),
            None => root.clone().ok_or_else(|| {
                ToolError::Execution(
                    "no workspace root is bound to this tool; pass 'path' explicitly".to_string(),
                )
            })?,
        };

        // Walk the *validated* path. This used to validate `dir` and then
        // discard the result, walking the raw request instead — so the
        // containment check authorized one directory while the listing came
        // from another.
        let dir_for_task = if self.unrestricted {
            canonicalize_path(&dir)?
        } else {
            let root = root.ok_or_else(|| {
                ToolError::Execution(
                    "no workspace root is bound to this tool; pass 'path' explicitly".to_string(),
                )
            })?;
            validate_path(&dir, &root)?
        };

        if !dir_for_task.is_dir() {
            return Err(ToolError::Execution(format!(
                "not a directory: {} (not under workspace root or not a directory in the session workspace; relative paths resolve against the session workspace root)",
                dir_for_task.display()
            )));
        }

        let offset = parsed.offset.unwrap_or(0);
        let max_files = parsed.max_files.unwrap_or(300).max(1);
        let include_ignored = parsed.include_ignored;
        let dir_for_skipped = dir_for_task.clone();

        let (entries, scan_truncated) = task::spawn_blocking(move || {
            let canonical_dir = match std::fs::canonicalize(&dir_for_task) {
                Ok(c) => c,
                Err(e) => {
                    return Err(ToolError::Execution(format!(
                        "cannot access {}: {}",
                        dir_for_task.display(),
                        e
                    )));
                }
            };

            let walk = WalkBuilder::new(&dir_for_task)
                .hidden(false)
                .git_ignore(!include_ignored)
                .git_exclude(!include_ignored)
                .ignore(!include_ignored)
                .follow_links(false)
                .max_depth(Some(3))
                .filter_entry(move |entry| {
                    include_ignored || !is_internal_discovery_name(entry.file_name())
                })
                .build();

            let mut entries = Vec::new();
            let mut scan_truncated = false;

            for (visited, entry) in walk.enumerate() {
                if visited >= MAX_WALK_ENTRIES {
                    scan_truncated = true;
                    break;
                }
                if let Ok(entry) = entry {
                    if entry.file_type().map(|t| t.is_symlink()).unwrap_or(false) {
                        continue;
                    }
                    let path = entry.path();
                    if let Ok(canonical) = std::fs::canonicalize(path) {
                        if !canonical.starts_with(&canonical_dir) {
                            tracing::warn!(
                                path = %path.display(),
                                "skipping path outside allowed directory"
                            );
                            continue;
                        }
                    } else {
                        tracing::warn!(path = %path.display(), "skipping path that cannot be canonicalized");
                        continue;
                    }
                    if let Ok(rel) = path.strip_prefix(&dir_for_task) {
                        let rel_str = rel.to_string_lossy();
                        if !rel_str.is_empty() {
                            let entry_text = if entry.file_type().is_some_and(|ft| ft.is_dir()) {
                                format!("{}/", rel_str)
                            } else {
                                rel_str.to_string()
                            };
                            entries.push(entry_text);
                        }
                    }
                }
            }

            Ok((entries, scan_truncated))
        })
        .await
        .map_err(|e| ToolError::Execution(format!("spawn_blocking failed: {}", e)))??;

        // A10: deterministic order. Plain lexicographic (byte) sort before
        // join — not dirs-first — so repeated listings compare equal and the
        // truncation window is stable. The trailing `/` on directories keeps
        // them grouped naturally without a second ordering rule.
        let mut entries = entries;
        entries.sort();

        let mut result = render_list_page(&entries, offset, max_files, scan_truncated);
        if entries.is_empty() && !include_ignored {
            let skipped = count_ignored_list_entries(&dir_for_skipped);
            if skipped > 0 {
                if !result.is_empty() {
                    result.push('\n');
                }
                result.push_str(&format!(
                    "[skipped {skipped} ignored (gitignore); retry include_ignored:true]"
                ));
            }
        }

        Ok(result)
    }
}

fn render_list_page(
    entries: &[String],
    offset: usize,
    max_files: usize,
    scan_truncated: bool,
) -> String {
    let entries_seen = entries.len();
    let start = offset.min(entries_seen);
    let end = offset.saturating_add(max_files).min(entries_seen);
    let page = &entries[start..end];
    let mut output = format!(
        "[list count={} entries_seen={entries_seen} offset={offset} max_files={max_files} scan_truncated={scan_truncated}]\n\n",
        page.len()
    );
    for entry in page {
        output.push_str(entry);
        output.push('\n');
    }

    if end < entries_seen {
        output.push_str(&format!(
            "\n... [truncated: true; next_offset={end}; use offset={end} to continue]"
        ));
        if scan_truncated {
            output.push_str(&format!(
                "\n[scan incomplete: reached {MAX_WALK_ENTRIES} entries; narrow path for exhaustive results]"
            ));
        }
    } else if scan_truncated {
        output.push_str(&format!(
            "\n[truncated: true; scan incomplete after {MAX_WALK_ENTRIES} entries; narrow path]"
        ));
    } else {
        output.push_str("\n[truncated: false]");
    }
    if start == entries_seen && entries_seen > 0 && !scan_truncated {
        output.push_str(&format!("\nNo entries at or after offset={offset}."));
    }
    output
}

fn count_ignored_list_entries(dir: &std::path::Path) -> usize {
    fn count_with(dir: &std::path::Path, include_ignored: bool) -> usize {
        let walk = WalkBuilder::new(dir)
            .hidden(false)
            .git_ignore(!include_ignored)
            .git_exclude(!include_ignored)
            .ignore(!include_ignored)
            .follow_links(false)
            .max_depth(Some(3))
            .filter_entry(move |entry| {
                include_ignored || !is_internal_discovery_name(entry.file_name())
            })
            .build();
        let mut count = 0usize;
        for entry in walk {
            let Ok(entry) = entry else { continue };
            if entry.file_type().map(|t| t.is_symlink()).unwrap_or(false) {
                continue;
            }
            if let Ok(rel) = entry.path().strip_prefix(dir) {
                if !rel.as_os_str().is_empty() {
                    count += 1;
                }
            }
            if count >= 10_000 {
                break;
            }
        }
        count
    }
    let enabled = count_with(dir, false);
    let disabled = count_with(dir, true);
    disabled.saturating_sub(enabled).min(10_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list_entry_lines(output: &str) -> Vec<&str> {
        output
            .lines()
            .filter(|line| {
                !line.is_empty()
                    && !line.starts_with("[list ")
                    && !line.starts_with("...")
                    && !line.starts_with("[truncated:")
                    && !line.starts_with("[scan incomplete:")
                    && !line.starts_with("[skipped")
                    && !line.starts_with("No entries at or after ")
            })
            .collect()
    }

    /// A10: entries are sorted plain-lexicographically before join (not
    /// dirs-first), so repeated listings compare equal.
    #[tokio::test]
    async fn list_pages_resume_at_the_next_sorted_entry_without_gaps() {
        let dir = tempfile::tempdir().expect("list fixture");
        for name in ["d.txt", "b.txt", "c.txt", "a.txt"] {
            std::fs::write(dir.path().join(name), b"x").expect("fixture file");
        }
        let tool = ListTool::new().with_allowed_root(dir.path().to_path_buf());
        let first = tool
            .execute(serde_json::json!({"max_files": 2}))
            .await
            .expect("first page");
        assert!(first.contains("entries_seen=4"), "{first}");
        assert!(first.contains("use offset=2 to continue"), "{first}");

        let second = tool
            .execute(serde_json::json!({"offset": 2, "max_files": 2}))
            .await
            .expect("second page");
        let entries = list_entry_lines(&first)
            .into_iter()
            .chain(list_entry_lines(&second))
            .collect::<Vec<_>>();
        assert_eq!(entries, ["a.txt", "b.txt", "c.txt", "d.txt"]);
    }

    #[tokio::test]
    async fn entries_are_sorted_plain_lexicographic_before_join() {
        let dir = tempfile::tempdir().expect("list fixture");
        for name in ["zebra.txt", "apple.txt", "mango.txt"] {
            std::fs::write(dir.path().join(name), b"x").expect("fixture file");
        }
        std::fs::create_dir(dir.path().join("bdir")).expect("fixture dir");
        std::fs::write(dir.path().join("bdir/inner.txt"), b"x").expect("nested");
        let tool = ListTool::new().with_allowed_root(dir.path().to_path_buf());
        let out = tool
            .execute(serde_json::json!({}))
            .await
            .expect("list must succeed");
        let lines = list_entry_lines(&out);
        assert!(
            lines.len() >= 4,
            "expected files plus dir entry, got: {lines:?}"
        );
        let mut sorted = lines.clone();
        sorted.sort();
        assert_eq!(
            lines, sorted,
            "entries must be plain lexicographic, got: {lines:?}"
        );
    }

    #[tokio::test]
    async fn list_skips_git_and_codegg_by_default() {
        let dir = tempfile::tempdir().expect("list fixture");
        std::fs::create_dir_all(dir.path().join(".git/hooks")).expect("git dir");
        std::fs::create_dir_all(dir.path().join(".codegg/runs")).expect("codegg dir");
        std::fs::write(dir.path().join(".git/hooks/pre-commit.sample"), b"x").unwrap();
        std::fs::write(dir.path().join(".codegg/runs/run.json"), b"x").unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"x").unwrap();
        let tool = ListTool::new().with_allowed_root(dir.path().to_path_buf());
        let out = tool.execute(serde_json::json!({})).await.expect("list");
        let lines = list_entry_lines(&out);
        assert!(lines.contains(&"notes.txt"), "{lines:?}");
        assert!(
            !lines.iter().any(|line| line.starts_with(".git/")),
            "{lines:?}"
        );
        assert!(
            !lines.iter().any(|line| line.starts_with(".codegg/")),
            "{lines:?}"
        );
        let included = tool
            .execute(serde_json::json!({"include_ignored": true}))
            .await
            .expect("list include_ignored");
        let included_lines = list_entry_lines(&included);
        assert!(
            included_lines.iter().any(|line| *line == ".git/"),
            "{included_lines:?}"
        );
        assert!(
            included_lines.iter().any(|line| *line == ".codegg/"),
            "{included_lines:?}"
        );
    }
}
