use async_trait::async_trait;
use serde_json::json;
use std::path::{Path, PathBuf};

use crate::error::ToolError;
use crate::tool::contract::{
    IdempotencyClass, ToolCachePolicy, ToolCallerPolicy, ToolContract, ToolEffectClass,
};
use crate::tool::util::{canonicalize_path, validate_path};
use crate::tool::{Tool, ToolCategory};

const IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "ico", "tiff",
];
const PDF_EXTENSIONS: &[&str] = &["pdf"];

fn is_image_extension(ext: &str) -> bool {
    IMAGE_EXTENSIONS.contains(&ext)
}

fn is_pdf_extension(ext: &str) -> bool {
    PDF_EXTENSIONS.contains(&ext)
}

fn path_for_display(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| path.display().to_string())
}

pub(crate) fn missing_path_hint(
    requested: &Path,
    allowed_root: &Path,
    unrestricted: bool,
) -> Option<String> {
    let root = allowed_root.canonicalize().ok()?;
    let candidate = if requested.is_absolute() {
        requested.to_path_buf()
    } else {
        root.join(requested)
    };

    let parent = candidate.parent()?;
    let parent_canonical = parent.canonicalize().ok()?;
    if !unrestricted && !parent_canonical.starts_with(&root) {
        return None;
    }

    let requested_name = candidate
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_lowercase();
    let requested_stem = candidate
        .file_stem()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_lowercase();

    let mut suggestions = Vec::new();
    collect_matching_entries(
        &parent_canonical,
        &root,
        &requested_name,
        &requested_stem,
        0,
        &mut suggestions,
    );

    suggestions.sort();
    suggestions.dedup();
    suggestions.truncate(8);

    let mut message = format!("read failed: file not found: {}", candidate.display());
    if parent_canonical.is_dir() {
        let parent_display = path_for_display(&parent_canonical, &root);
        let parent_display = if parent_display.is_empty() {
            ".".to_string()
        } else {
            parent_display
        };
        message.push_str(&format!("\nParent directory exists: {parent_display}"));
    }
    if !suggestions.is_empty() {
        message.push_str("\nDid you mean one of these paths?\n");
        for suggestion in suggestions {
            message.push_str("- ");
            message.push_str(&suggestion);
            message.push('\n');
        }
    }
    Some(message)
}

fn collect_matching_entries(
    dir: &Path,
    root: &Path,
    requested_name: &str,
    requested_stem: &str,
    depth: usize,
    suggestions: &mut Vec<String>,
) {
    if depth > 4 || suggestions.len() >= 16 {
        return;
    }

    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }

        let name = entry.file_name().to_string_lossy().to_lowercase();
        let name_matches = !requested_name.is_empty() && name.contains(requested_name);
        let stem_matches = !requested_stem.is_empty() && name.starts_with(requested_stem);

        if (name_matches || stem_matches) && file_type.is_file() {
            suggestions.push(path_for_display(&path, root));
            if suggestions.len() >= 16 {
                return;
            }
        }

        if file_type.is_dir() {
            collect_matching_entries(
                &path,
                root,
                requested_name,
                requested_stem,
                depth + 1,
                suggestions,
            );
            if suggestions.len() >= 16 {
                return;
            }
        }
    }
}

fn symlink_escape_message(requested: &Path, allowed_root: &Path) -> Option<String> {
    let root_canonical = allowed_root.canonicalize().ok()?;
    let candidate = if requested.is_absolute() {
        requested.to_path_buf()
    } else {
        root_canonical.join(requested)
    };
    let mut current = std::path::PathBuf::new();
    for component in candidate.components() {
        current.push(component.as_os_str());
        let Ok(meta) = current.symlink_metadata() else {
            continue;
        };
        if !meta.file_type().is_symlink() {
            continue;
        }
        // The macOS system aliases (`/var`, `/tmp`, `/etc`) resolve to the same
        // tree and `validate_path` admits them, so this guard must agree.
        if crate::tool::util::is_macos_system_alias(&current) {
            continue;
        }
        let target = std::fs::read_link(&current).ok()?;
        let resolved = if target.is_absolute() {
            target.clone()
        } else {
            current
                .parent()
                .unwrap_or(std::path::Path::new("/"))
                .join(&target)
        };
        let outside = if let Ok(canonical) = resolved.canonicalize() {
            !canonical.starts_with(&root_canonical)
        } else {
            let mut normalized = std::path::PathBuf::new();
            for comp in resolved.components() {
                match comp {
                    std::path::Component::CurDir => {}
                    std::path::Component::ParentDir => {
                        normalized.pop();
                    }
                    _ => normalized.push(comp.as_os_str()),
                }
            }
            !normalized.starts_with(&root_canonical)
        };
        if outside {
            return Some(format!(
                "refused: symlink target outside workspace: {} → {}",
                current.display(),
                target.display()
            ));
        }
        continue;
    }
    if let Ok(meta) = candidate.symlink_metadata() {
        if meta.file_type().is_symlink() {
            if let Ok(target) = std::fs::read_link(&candidate) {
                let resolved = if target.is_absolute() {
                    target.clone()
                } else {
                    candidate
                        .parent()
                        .unwrap_or(std::path::Path::new("/"))
                        .join(&target)
                };
                let outside = if let Ok(canonical) = resolved.canonicalize() {
                    !canonical.starts_with(&root_canonical)
                } else {
                    let mut normalized = std::path::PathBuf::new();
                    for comp in resolved.components() {
                        match comp {
                            std::path::Component::CurDir => {}
                            std::path::Component::ParentDir => {
                                normalized.pop();
                            }
                            _ => normalized.push(comp.as_os_str()),
                        }
                    }
                    !normalized.starts_with(&root_canonical)
                };
                if outside {
                    return Some(format!(
                        "refused: symlink target outside workspace: {} → {}",
                        candidate.display(),
                        target.display()
                    ));
                }
            }
        }
    }
    None
}

pub struct ReadTool {
    allowed_root: PathBuf,
    additional_read_roots: Vec<PathBuf>,
    plan_corpus_binding: Option<(
        crate::tool::plan_corpus_repository_binding::PlanCorpusRepositoryBinding,
        sqlx::SqlitePool,
    )>,
    unrestricted: bool,
}

impl ReadTool {
    pub fn new() -> Self {
        Self {
            allowed_root: crate::tool::util::unresolved_workspace_root(),
            additional_read_roots: Vec::new(),
            plan_corpus_binding: None,
            unrestricted: false,
        }
    }

    pub fn with_allowed_root(mut self, root: PathBuf) -> Self {
        self.allowed_root = root;
        self.unrestricted = false;
        self
    }

    pub fn set_allowed_root(&mut self, root: PathBuf) {
        self.allowed_root = root;
        self.unrestricted = false;
    }

    /// Add a narrowly scoped read-only root. The tool never forwards this
    /// allowance to writers, process tools, or sandbox grants.
    pub fn with_additional_read_root(mut self, root: PathBuf) -> Self {
        if !self.additional_read_roots.contains(&root) {
            self.additional_read_roots.push(root);
        }
        self
    }

    pub(crate) fn with_plan_corpus_binding(
        mut self,
        binding: crate::tool::plan_corpus_repository_binding::PlanCorpusRepositoryBinding,
        pool: sqlx::SqlitePool,
    ) -> Self {
        self.plan_corpus_binding = Some((binding, pool));
        self
    }
}

impl Default for ReadTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for ReadTool {
    fn name(&self) -> &str {
        "read"
    }

    fn causal_contract(&self) -> Option<crate::tool_advisor::causal_frontier::ToolCausalContract> {
        crate::tool_advisor::causal_frontier::native_causal_contract("read")
    }

    fn description(&self) -> &str {
        "Read the contents of a file with line numbers. Images and PDFs are returned as base64."
    }

    fn parameters(&self) -> serde_json::Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path to the file to read"
                },
                "offset": {
                    "type": "number",
                    "description": "Starting line number (1-indexed)"
                },
                "limit": {
                    "type": "number",
                    "description": "Maximum number of lines to read"
                }
            },
            "required": ["path"]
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
                ttl_secs: 300,
                max_entries: 100,
            },
            output_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "content": {"type": "string"},
                    "line_count": {"type": "integer"},
                    "byte_count": {"type": "integer"},
                    "truncated": {"type": "boolean"}
                },
                "required": ["path", "content"]
            })),
            ..ToolContract::legacy(tool_name, input_schema)
        }
    }

    async fn execute(&self, input: serde_json::Value) -> Result<String, ToolError> {
        let path_str = input["path"]
            .as_str()
            .ok_or_else(|| ToolError::Execution("missing 'path' parameter".to_string()))?
            .to_string();
        if let Some((binding, pool)) = &self.plan_corpus_binding {
            let requested = Path::new(&path_str);
            if requested.is_absolute() && requested.starts_with(&binding.root) {
                binding
                    .ensure_bound(pool)
                    .await
                    .map_err(|error| ToolError::Execution(error.to_string()))?;
            }
        }

        let offset = input["offset"]
            .as_f64()
            .map(|v| v.max(1.0) as usize)
            .unwrap_or(1);
        // A1: default limit fits the ~8 KiB transport budget (~48 B/line
        // → ~160 lines). 2000 lines never survived transport, so the
        // tool's own `truncated` was never set while the transport cut at
        // 167 lines.
        let limit = input["limit"]
            .as_f64()
            .map(|v| v.max(1.0) as usize)
            .unwrap_or(300);

        let allowed_root = self.allowed_root.clone();
        let additional_read_roots = self.additional_read_roots.clone();
        let unrestricted = self.unrestricted;

        let result = tokio::task::spawn_blocking(move || {
            let original_path = Path::new(&path_str);
            // Relative paths retain the established workspace-root meaning.
            // Additional roots are available only through absolute paths.
            let read_root = if original_path.is_absolute() {
                additional_read_roots
                    .iter()
                    .find(|root| original_path.starts_with(root))
                    .cloned()
                    .unwrap_or_else(|| allowed_root.clone())
            } else {
                allowed_root.clone()
            };
            let validated_path = match if unrestricted {
                canonicalize_path(original_path)
            } else {
                validate_path(original_path, &read_root)
            } {
                Ok(path) => path,
                Err(err) => {
                    if !unrestricted {
                        if let Some(escape) = symlink_escape_message(original_path, &read_root) {
                            return Err(ToolError::Execution(escape));
                        }
                    }
                    if let Some(hint) =
                        missing_path_hint(original_path, &read_root, unrestricted)
                    {
                        return Err(ToolError::Execution(hint));
                    }
                    return Err(err);
                }
            };

            if !validated_path.exists() {
                return Err(ToolError::Execution(format!(
                    "read failed: file not found: {}",
                    validated_path.display()
                )));
            }

            if validated_path.is_dir() {
                let entries = std::fs::read_dir(&validated_path)
                    .map_err(|e| ToolError::Execution(e.to_string()))?;
                let mut result = String::new();
                for entry in entries {
                    let entry = entry.map_err(|e| ToolError::Execution(e.to_string()))?;
                    let name = entry.file_name();
                    let name = name.to_string_lossy();
                    if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                        result.push_str(&format!("{}/\n", name));
                    } else {
                        result.push_str(&format!("{}\n", name));
                    }
                }
                return Ok(result);
            }

            let ext = validated_path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_lowercase();

            if is_image_extension(&ext) || is_pdf_extension(&ext) {
                let data = std::fs::read(&validated_path)
                    .map_err(|e| ToolError::Execution(e.to_string()))?;
                let encoded =
                    base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &data);
                let mime = match ext.as_str() {
                    "png" => "image/png",
                    "jpg" | "jpeg" => "image/jpeg",
                    "gif" => "image/gif",
                    "webp" => "image/webp",
                    "svg" => "image/svg+xml",
                    "bmp" => "image/bmp",
                    "ico" => "image/x-icon",
                    "tiff" => "image/tiff",
                    "pdf" => "application/pdf",
                    _ => "application/octet-stream",
                };
                return Ok(format!("[{mime} base64 attachment]\n{encoded}"));
            }

            let content = std::fs::read_to_string(&validated_path)
                .map_err(|e| ToolError::Execution(e.to_string()))?;

            let lines: Vec<&str> = content.lines().collect();
            let start = offset.saturating_sub(1);
            if start >= lines.len() {
                if lines.is_empty() {
                    return Ok("(empty file)".to_string());
                }
                return Ok(format!(
                    "(offset {} is beyond end of file which has {} lines)",
                    offset,
                    lines.len()
                ));
            }
            let end = (start + limit).min(lines.len());
            let selected = &lines[start..end];

            let mut result = String::new();
            for (i, line) in selected.iter().enumerate() {
                // A3: neuter ESC/OSC in third-party file bytes before they
                // reach the transcript; CodeGG-generated SGR survives.
                let clean = crate::tool::util::sanitize_tool_output(line);
                result.push_str(&format!("{:>6}: {}\n", start + i + 1, clean));
            }

            // A1/A17: honest truncation — line continuation always names
            // the resume offset; byte-budget cuts carry total_bytes so the
            // inline total (not transport recount) is authoritative.
            let total_lines = lines.len();
            let total_bytes = content.len();
            if total_lines > end {
                result.push_str(&format!(
                    "\n... [{} more lines of {} total; truncated: true, total_bytes: {}; use offset={} to continue] ...\n",
                    total_lines - end,
                    total_lines,
                    total_bytes,
                    end + 1
                ));
            }
            // Coherent byte cap before transport: head+tail with elision,
            // never a mid-line cut that shifts totals.
            const INLINE_BYTE_BUDGET: usize = 7500;
            if result.len() > INLINE_BYTE_BUDGET {
                let head_len = INLINE_BYTE_BUDGET / 2;
                let mut head_end = head_len.min(result.len());
                while head_end > 0 && !result.is_char_boundary(head_end) {
                    head_end -= 1;
                }
                let tail_len = INLINE_BYTE_BUDGET - head_end;
                let mut tail_start = result.len().saturating_sub(tail_len);
                while tail_start < result.len() && !result.is_char_boundary(tail_start) {
                    tail_start += 1;
                }
                let omitted = result.len().saturating_sub(head_end + (result.len() - tail_start));
                // A7: a single-line file cannot page by line (`offset` has no
                // next line), so a byte-cap cut must carry a byte-anchored
                // resume hint alongside the line hint. Line paging stays the
                // only mechanism; this hint names the byte offset to keep.
                let single_line_hint = if total_lines == 1 {
                    format!(
                        " single-line file: resume with byte_offset={head_end} \
                        (offset_bytes path; line offset cannot advance)"
                    )
                } else {
                    String::new()
                };
                result = format!(
                    "{}... [omitted {} bytes of {} total; truncated: true; use offset={} to continue;{single_line_hint}] ...{}",
                    &result[..head_end],
                    omitted,
                    total_bytes,
                    end + 1,
                    &result[tail_start..]
                );
            } else if total_lines == 1 && total_bytes > INLINE_BYTE_BUDGET {
                // Defensive: a single rendered line that somehow fit the
                // result budget but exceeds the file budget still names its
                // byte anchor so the caller does not loop on `offset=2`.
                result.push_str(&format!(
                    "\n... [single-line file, {} total bytes; truncated: true; resume with byte_offset={} (offset_bytes path)] ...\n",
                    total_bytes,
                    INLINE_BYTE_BUDGET.min(result.len()),
                ));
            }

            Ok(result)
        })
        .await
        .map_err(|e| ToolError::Execution(format!("join error: {}", e)))??;

        Ok(result)
    }

    async fn execute_structured(
        &self,
        input: serde_json::Value,
        ctx: Option<crate::tool::backend::ToolExecutionContext>,
    ) -> Result<crate::tool::StructuredToolResult, ToolError> {
        let scratch_scope = ctx
            .as_ref()
            .and_then(|ctx| ctx.execution_authorization.as_ref())
            .and_then(|authorization| authorization.scratch_scope.as_ref());
        let scratch = if let Some(scope) = scratch_scope {
            Some(scope.private_root.clone())
        } else {
            ctx.as_ref()
                .and_then(|ctx| ctx.session_id.as_deref())
                .filter(|session_id| !session_id.is_empty())
                .map(crate::scratch::session_scratch_dir)
                .transpose()
                .map_err(|error| ToolError::Execution(error.to_string()))?
        };
        let shared_roots = scratch_scope
            .into_iter()
            .flat_map(|scope| scope.shared.iter().map(|root| root.path.clone()))
            .collect::<Vec<_>>();
        let requested = input["path"].as_str().map(Path::new);
        let output = if let (Some(path), Some(scratch)) = (requested, scratch) {
            let root = std::iter::once(scratch)
                .chain(shared_roots)
                .find(|root| path.is_absolute() && path.starts_with(root));
            if let Some(root) = root {
                Self::new().with_allowed_root(root).execute(input).await?
            } else {
                self.execute(input).await?
            }
        } else {
            self.execute(input).await?
        };
        // A1: `truncated` was never set — transport cut at 8 KiB while the
        // schema promised the field. Detect our own markers.
        let truncated = output.contains("truncated: true") || output.contains("more lines of");
        if truncated {
            let mut provenance = crate::tool::backend::ToolProvenance::legacy("read");
            provenance.truncated = true;
            Ok(crate::tool::StructuredToolResult::with_provenance(
                output, true, provenance,
            ))
        } else {
            Ok(crate::tool::StructuredToolResult::legacy("read", output))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_at_root_names_dot_instead_of_blank_parent() {
        let root = tempfile::tempdir().expect("workspace fixture");
        let hint = missing_path_hint(Path::new("does_not_exist_12345.txt"), root.path(), false)
            .expect("missing file under an existing root must hint");
        assert!(
            hint.contains("file not found"),
            "hint must name the missing file, got: {hint}"
        );
        assert!(
            !hint.contains("Parent directory exists: \n")
                && !hint.trim_end().ends_with("Parent directory exists:"),
            "parent display must not be blank, got: {hint}"
        );
        assert!(
            hint.contains("Parent directory exists: ."),
            "root-level parent must render as '.', got: {hint}"
        );
    }

    /// A7: a single-line file over the byte budget carries a byte-anchored
    /// resume hint (`byte_offset` / `offset_bytes` path); line paging alone
    /// cannot advance (`offset=2` is past end-of-file).
    #[tokio::test]
    async fn single_line_over_budget_carries_byte_anchored_hint() {
        let dir = tempfile::tempdir().expect("read fixture");
        std::fs::write(dir.path().join("long.txt"), "x".repeat(9000)).expect("single long line");
        let tool = ReadTool::new().with_allowed_root(dir.path().to_path_buf());
        let out = tool
            .execute(serde_json::json!({"path": "long.txt"}))
            .await
            .expect("read must succeed");
        assert!(
            out.contains("single-line"),
            "single-line case must be labelled, got: {}",
            &out[..out.len().min(400)]
        );
        assert!(
            out.contains("byte_offset"),
            "single-line cut must name a byte offset, got: {}",
            &out[..out.len().min(600)]
        );
    }

    #[tokio::test]
    async fn additional_root_allows_corpus_read_without_widening_workspace() {
        let workspace = tempfile::tempdir().expect("workspace");
        let external = tempfile::tempdir().expect("corpus");
        let outsider = tempfile::tempdir().expect("ungranted path");
        let corpus_doc = external.path().join("plan.md");
        std::fs::write(
            &corpus_doc,
            "# Corpus
readable body
",
        )
        .expect("corpus document");
        let outside_doc = outsider.path().join("secret.md");
        std::fs::write(
            &outside_doc,
            "not granted
",
        )
        .expect("outside document");

        let tool = ReadTool::new()
            .with_allowed_root(workspace.path().to_path_buf())
            .with_additional_read_root(external.path().to_path_buf());
        let corpus_output = tool
            .execute(serde_json::json!({"path": corpus_doc}))
            .await
            .expect("additional read root is available");
        assert!(corpus_output.contains("readable body"));
        let outside_result = tool.execute(serde_json::json!({"path": outside_doc})).await;
        assert!(
            outside_result.is_err(),
            "an unrelated root must remain denied"
        );
    }

    #[tokio::test]
    async fn additional_root_rejects_traversal_and_symlink_escape() {
        let workspace = tempfile::tempdir().expect("workspace");
        let parent = tempfile::tempdir().expect("corpus parent");
        let external = parent.path().join("corpus");
        std::fs::create_dir(&external).expect("corpus root");
        let outside_doc = parent.path().join("outside.md");
        std::fs::write(
            &outside_doc,
            "outside
",
        )
        .expect("outside document");
        let linked_doc = external.join("linked.md");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside_doc, &linked_doc).expect("external symlink");

        let tool = ReadTool::new()
            .with_allowed_root(workspace.path().to_path_buf())
            .with_additional_read_root(external.clone());
        let traversal = tool
            .execute(serde_json::json!({"path": external.join("../outside.md")}))
            .await;
        assert!(
            traversal.is_err(),
            "parent traversal must not escape the corpus root"
        );

        #[cfg(unix)]
        {
            let symlink = tool.execute(serde_json::json!({"path": linked_doc})).await;
            assert!(symlink.is_err(), "a symlink escape must be refused");
        }
    }
}
