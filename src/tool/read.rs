use async_trait::async_trait;
use serde_json::json;
use std::path::{Path, PathBuf};

use crate::error::ToolError;
use crate::provider::MediaKind;
use crate::tool::backend::ToolAttachment;
use crate::tool::contract::{
    IdempotencyClass, ToolCachePolicy, ToolCallerPolicy, ToolContract, ToolEffectClass,
};
use crate::tool::util::{canonicalize_path, validate_path};
use crate::tool::{Tool, ToolCategory};

const IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "ico", "tiff",
];
const PDF_EXTENSIONS: &[&str] = &["pdf"];
const INLINE_BYTE_BUDGET: usize = 7500;

#[derive(Clone, Copy)]
struct RenderedLine {
    number: usize,
    start: usize,
    end: usize,
}

fn read_more_lines_hint(total_lines: usize, end: usize, total_bytes: usize) -> String {
    if total_lines <= end {
        return String::new();
    }
    format!(
        "\n... [{} more lines of {} total; truncated: true, total_bytes: {}; use offset={} to continue] ...\n",
        total_lines - end,
        total_lines,
        total_bytes,
        end + 1
    )
}

fn line_page_is_reachable(line: RenderedLine, total_lines: usize, total_bytes: usize) -> bool {
    let page_bytes =
        line.end - line.start + read_more_lines_hint(total_lines, line.number, total_bytes).len();
    page_bytes <= INLINE_BYTE_BUDGET
}

fn continuation_after_byte_cut(
    lines: &[RenderedLine],
    total_lines: usize,
    total_bytes: usize,
    end: usize,
    head_end: usize,
    tail_start: usize,
) -> (Option<usize>, bool) {
    let mut unreachable_line = false;
    for line in lines {
        let fully_visible = line.end <= head_end || line.start >= tail_start;
        if fully_visible {
            continue;
        }
        if line_page_is_reachable(*line, total_lines, total_bytes) {
            return (Some(line.number), unreachable_line);
        }
        unreachable_line = true;
    }
    if total_lines > end {
        (Some(end + 1), unreachable_line)
    } else {
        (None, unreachable_line)
    }
}

fn is_image_extension(ext: &str) -> bool {
    IMAGE_EXTENSIONS.contains(&ext)
}

fn is_pdf_extension(ext: &str) -> bool {
    PDF_EXTENSIONS.contains(&ext)
}

fn media_type_for_extension(ext: &str) -> &'static str {
    match ext {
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
    }
}

fn attachment_for_path(
    path: &Path,
    allowed_root: &Path,
    unrestricted: bool,
) -> Result<Option<ToolAttachment>, ToolError> {
    let ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_lowercase();
    if !is_image_extension(&ext) && !is_pdf_extension(&ext) {
        return Ok(None);
    }
    let validated = if unrestricted {
        canonicalize_path(path)
    } else {
        validate_path(path, allowed_root)
    }?;
    let bytes =
        std::fs::read(&validated).map_err(|error| ToolError::Execution(error.to_string()))?;
    let media_type = media_type_for_extension(&ext).to_owned();
    let kind = if is_pdf_extension(&ext) {
        MediaKind::Document
    } else {
        MediaKind::Image
    };
    Ok(Some(ToolAttachment {
        kind,
        media_type,
        bytes,
        name: validated
            .file_name()
            .map(|name| name.to_string_lossy().into_owned()),
    }))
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
    unrestricted: bool,
}

impl ReadTool {
    pub fn new() -> Self {
        Self {
            allowed_root: crate::tool::util::unresolved_workspace_root(),
            additional_read_roots: Vec::new(),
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
}

impl Default for ReadTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for ReadTool {
    fn remote_class(&self) -> crate::tool::RemoteToolClass {
        crate::tool::RemoteToolClass::Forwarded
    }

    fn name(&self) -> &str {
        "read"
    }

    fn causal_contract(&self) -> Option<crate::tool_advisor::causal_frontier::ToolCausalContract> {
        crate::tool_advisor::causal_frontier::native_causal_contract("read")
    }

    fn description(&self) -> &str {
        "Read UTF-8 file contents with line numbers, or return image and PDF attachments with a concise text summary. Non-UTF-8 data reports the first invalid byte offset; use the `file` utility to identify the format, then inspect it with a byte-oriented reader."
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
        let offset = match input["offset"].as_f64() {
            Some(value) if value < 1.0 => {
                return Err(ToolError::Execution(format!(
                    "offset must be >= 1 (got {value})"
                )));
            }
            Some(value) => value as usize,
            None => 1,
        };
        // Keep the established 300-line default.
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
                let mime = media_type_for_extension(&ext);
                if is_pdf_extension(&ext) {
                    return Ok(format!("[document {mime} {} bytes]", data.len()));
                }
                let dimensions = image::load_from_memory(&data)
                    .ok()
                    .map(|image| format!(" {}x{}", image.width(), image.height()))
                    .unwrap_or_default();
                return Ok(format!("[image {mime}{dimensions} {} bytes]", data.len()));
            }

            let bytes = std::fs::read(&validated_path)
                .map_err(|error| ToolError::Execution(error.to_string()))?;
            let content = String::from_utf8(bytes).map_err(|error| {
                let offset = error.utf8_error().valid_up_to();
                ToolError::Execution(format!(
                    "stream did not contain valid UTF-8 at byte offset {offset}; use the `file` utility to identify the format, then inspect it with a byte-oriented reader"
                ))
            })?;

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
            let mut rendered_lines = Vec::with_capacity(selected.len());
            for (i, line) in selected.iter().enumerate() {
                // A3: neuter ESC/OSC in third-party file bytes before they
                // reach the transcript; CodeGG-generated SGR survives.
                let clean = crate::tool::util::sanitize_tool_output(line);
                let line_start = result.len();
                result.push_str(&format!("{:>6}: {}\n", start + i + 1, clean));
                rendered_lines.push(RenderedLine {
                    number: start + i + 1,
                    start: line_start,
                    end: result.len(),
                });
            }

            let total_lines = lines.len();
            let total_bytes = content.len();
            let footer = read_more_lines_hint(total_lines, end, total_bytes);
            if result.len().saturating_add(footer.len()) <= INLINE_BYTE_BUDGET {
                result.push_str(&footer);
            } else {
                let cut_source = result;
                let notice_reserve = format!(
                    "... [omitted {} bytes of {} total; truncated: true; use offset={} and limit=1 to continue; single-line file: line paging cannot expose omitted bytes inside this over-budget line] ...",
                    usize::MAX,
                    total_bytes,
                    usize::MAX,
                )
                .len();
                let content_budget = INLINE_BYTE_BUDGET.saturating_sub(notice_reserve);
                let visible_budget = content_budget.min(cut_source.len());
                let head_len = visible_budget / 2;
                let tail_len = visible_budget - head_len;
                let mut head_end = head_len;
                while head_end > 0 && !cut_source.is_char_boundary(head_end) {
                    head_end -= 1;
                }
                let mut tail_start = cut_source.len().saturating_sub(tail_len);
                while tail_start < cut_source.len() && !cut_source.is_char_boundary(tail_start) {
                    tail_start += 1;
                }
                let omitted = tail_start.saturating_sub(head_end);
                let (next_offset, unreachable_line) = continuation_after_byte_cut(
                    &rendered_lines,
                    total_lines,
                    total_bytes,
                    end,
                    head_end,
                    tail_start,
                );
                let continuation = next_offset
                    .map(|offset| format!("; use offset={offset} and limit=1 to continue"))
                    .unwrap_or_default();
                let limitation = if unreachable_line && total_lines == 1 {
                    "; single-line file: line paging cannot expose omitted bytes inside this over-budget line"
                } else if unreachable_line {
                    "; line paging cannot expose omitted bytes inside an over-budget line"
                } else {
                    ""
                };
                let head = &cut_source[..head_end];
                let tail = &cut_source[tail_start..];
                result = format!(
                    "{head}... [omitted {omitted} bytes of {total_bytes} total; truncated: true{continuation}{limitation}] ...{tail}"
                );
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
        let scoped_root = requested.and_then(|path| {
            std::iter::once(scratch.clone())
                .flatten()
                .chain(shared_roots.iter().cloned())
                .find(|root| path.is_absolute() && path.starts_with(root))
        });
        let output = if let Some(root) = scoped_root.as_ref() {
            Self::new()
                .with_allowed_root(root.clone())
                .execute(input.clone())
                .await?
        } else {
            self.execute(input.clone()).await?
        };
        let attachment = if let Some(path) = input["path"].as_str() {
            let path = PathBuf::from(path);
            let is_scoped = scoped_root.is_some();
            let root = scoped_root.unwrap_or_else(|| {
                if path.is_absolute() {
                    self.additional_read_roots
                        .iter()
                        .find(|root| path.starts_with(root))
                        .cloned()
                        .unwrap_or_else(|| self.allowed_root.clone())
                } else {
                    self.allowed_root.clone()
                }
            });
            let unrestricted = self.unrestricted && !is_scoped;
            tokio::task::spawn_blocking(move || attachment_for_path(&path, &root, unrestricted))
                .await
                .map_err(|error| ToolError::Execution(format!("join error: {error}")))??
        } else {
            None
        };
        // A1: `truncated` was never set — transport cut at 8 KiB while the
        // schema promised the field. Detect our own markers.
        let truncated = output.contains("truncated: true") || output.contains("more lines of");
        let mut result = if truncated {
            let mut provenance = crate::tool::backend::ToolProvenance::legacy("read");
            provenance.truncated = true;
            crate::tool::StructuredToolResult::with_provenance(output, true, provenance)
        } else {
            crate::tool::StructuredToolResult::legacy("read", output)
        };
        result.attachments.extend(attachment);
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[tokio::test]
    async fn non_utf8_read_error_names_byte_offset_and_binary_remedy() {
        let root = tempfile::tempdir().expect("read fixture");
        std::fs::write(root.path().join("binary.dat"), [b'a', 0xff]).expect("write bytes");
        let tool = ReadTool::new().with_allowed_root(root.path().to_path_buf());
        let error = tool
            .execute(serde_json::json!({"path": "binary.dat"}))
            .await
            .expect_err("non-UTF-8 data must be refused as text")
            .to_string();
        assert!(
            error.contains("byte offset 1"),
            "must report the invalid byte: {error}"
        );
        assert!(
            error.contains("file` utility to identify the format"),
            "must name the binary-inspection remedy: {error}"
        );
        assert!(
            tool.description().contains("first invalid byte offset"),
            "description must document the same remedy"
        );
    }

    #[tokio::test]
    async fn read_png_and_pdf_return_typed_attachments_without_base64_text() {
        use image::ImageEncoder;

        let root = tempfile::tempdir().expect("read fixture");
        let png = root.path().join("small.png");
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(&[255, 0, 0, 255], 1, 1, image::ColorType::Rgba8.into())
            .expect("encode PNG");
        std::fs::write(&png, bytes).expect("write PNG");
        std::fs::write(root.path().join("sample.pdf"), b"%PDF-1.7 sample").expect("write PDF");
        let tool = ReadTool::new().with_allowed_root(root.path().to_path_buf());

        let image = tool
            .execute_structured(serde_json::json!({"path": "small.png"}), None)
            .await
            .expect("read image");
        assert_eq!(image.attachments.len(), 1);
        assert_eq!(image.attachments[0].kind, MediaKind::Image);
        assert!(image.output.contains("1x1"));
        assert!(!image.output.to_ascii_lowercase().contains("base64"));

        let pdf = tool
            .execute_structured(serde_json::json!({"path": "sample.pdf"}), None)
            .await
            .expect("read PDF");
        assert_eq!(pdf.attachments.len(), 1);
        assert_eq!(pdf.attachments[0].kind, MediaKind::Document);
        assert!(pdf.output.contains("application/pdf"));
        assert!(!pdf.output.to_ascii_lowercase().contains("base64"));
    }

    #[tokio::test]
    async fn read_tool_preparation_persists_real_attachment_handle_and_attribution() {
        use crate::context::{ContextArtifactStore, InMemoryArtifactStore};
        use crate::provider::{ContentPart, MediaCapabilities, MediaSupport};

        let root = tempfile::tempdir().expect("read fixture");
        let bytes = b"%PDF-1.7\nreal read attachment\n";
        std::fs::write(root.path().join("guide.pdf"), bytes).expect("write PDF");
        let session_id = "read-media-integration";
        let tool_call_id = "read-call-integration";
        let mut execution =
            crate::tool::ToolExecutionContext::with_backend(crate::tool::ToolBackendKind::Native);
        execution.cwd = root.path().to_path_buf();
        execution.session_id = Some(session_id.to_owned());
        execution.turn_id = Some("read-turn-integration".to_owned());
        execution.invocation_key = Some(tool_call_id.to_owned());

        let result = ReadTool::new()
            .with_allowed_root(root.path().to_path_buf())
            .execute_structured(serde_json::json!({"path": "guide.pdf"}), Some(execution))
            .await
            .expect("invoke actual read tool");
        assert_eq!(
            result
                .provenance
                .as_ref()
                .map(|provenance| provenance.implementation.as_str()),
            Some("read")
        );
        assert_eq!(result.attachments.len(), 1);
        assert_eq!(result.attachments[0].kind, MediaKind::Document);
        assert_eq!(result.attachments[0].media_type, "application/pdf");
        assert_eq!(result.attachments[0].bytes, bytes);
        assert!(result.output.contains("application/pdf"));

        let store = InMemoryArtifactStore::new();
        let mut budget = crate::agent::media::MediaBudget::default();
        let capabilities = MediaCapabilities {
            document: MediaSupport::Supported,
            ..MediaCapabilities::default()
        };
        let (provider_parts, withheld) = crate::agent::media::prepare_tool_attachments(
            result.attachments,
            capabilities,
            &mut budget,
            &store,
            true,
            crate::agent::media::AttachmentOrigin {
                session_id,
                turn_index: 2,
                tool_call_id,
                tool_name: "read",
            },
        )
        .await;
        assert!(withheld.is_empty(), "unexpected withholding: {withheld:?}");
        assert_eq!(provider_parts.len(), 2);
        assert!(matches!(
            provider_parts.get(1),
            Some(ContentPart::Document { .. })
        ));
        assert_eq!(budget.transcript_media.len(), 1);
        let (attributed_call, media) = &budget.transcript_media[0];
        assert_eq!(attributed_call, tool_call_id);
        assert_eq!(media.media_type, "application/pdf");
        assert_eq!(media.name.as_deref(), Some("guide.pdf"));
        assert!(!media.handle.is_empty());

        let metadata = store
            .get(&media.handle)
            .await
            .expect("read stored artifact metadata")
            .expect("artifact metadata exists");
        assert_eq!(metadata.handle, media.handle);
        assert_eq!(metadata.kind, crate::context::ArtifactKind::Document);
        assert_eq!(metadata.tool_name.as_deref(), Some("read"));
        assert_eq!(metadata.tool_call_id.as_deref(), Some(tool_call_id));
        assert_eq!(metadata.raw_bytes_len, bytes.len());
        assert_eq!(
            store
                .get_media_bytes(&media.handle)
                .await
                .expect("read stored media bytes")
                .as_deref(),
            Some(bytes.as_slice())
        );
    }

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

    #[tokio::test]
    async fn a_negative_offset_is_refused_before_the_path_is_resolved() {
        let root = tempfile::tempdir().expect("read fixture");
        std::fs::write(root.path().join("f.txt"), "first\nsecond\n").expect("write file");
        let tool = ReadTool::new().with_allowed_root(root.path().to_path_buf());
        for path in ["f.txt", "absent.txt"] {
            let error = tool
                .execute(serde_json::json!({"path": path, "offset": -5}))
                .await
                .expect_err("a negative offset is outside the contract");
            assert!(
                error.to_string().contains("offset must be >= 1"),
                "the refusal must name the bound for {path}, got: {error}"
            );
        }
    }

    fn continuation_offsets(output: &str) -> Vec<usize> {
        output
            .split("use offset=")
            .skip(1)
            .filter_map(|tail| {
                let digits: String = tail.chars().take_while(|ch| ch.is_ascii_digit()).collect();
                digits.parse().ok()
            })
            .collect()
    }

    fn assert_schema_hint_agreement(output: &str) {
        let schema = ReadTool::new().parameters();
        let properties = schema["properties"].as_object().expect("read properties");
        let declared: BTreeSet<_> = properties.keys().map(String::as_str).collect();
        assert_eq!(declared, BTreeSet::from(["limit", "offset", "path"]));
        assert_eq!(schema["required"], serde_json::json!(["path"]));
        assert!(
            !output.contains("byte_offset"),
            "undeclared byte field: {output}"
        );
        assert!(
            !output.contains("offset_bytes"),
            "undeclared byte field: {output}"
        );

        for clause in output.split("use ").skip(1) {
            let clause = clause.split(" to continue").next().unwrap_or(clause);
            for token in clause.split_whitespace() {
                let token = token.trim_matches(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_');
                if let Some((field, _)) = token.split_once('=') {
                    assert!(
                        properties.contains_key(field),
                        "continuation names undeclared field {field:?}: {output}"
                    );
                }
            }
        }
    }

    #[tokio::test]
    async fn read_schema_default_limit_and_non_cut_continuation_are_unchanged() {
        let root = tempfile::tempdir().expect("read fixture");
        let content = (1..=301)
            .map(|line| format!("line-{line}"))
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(root.path().join("lines.txt"), &content).expect("write lines");
        let tool = ReadTool::new().with_allowed_root(root.path().to_path_buf());

        let output = tool
            .execute(serde_json::json!({"path": "lines.txt"}))
            .await
            .expect("read default page");
        assert!(output.contains("     1: line-1\n"));
        assert!(output.contains("   300: line-300\n"));
        assert!(!output.contains("line-301"));
        assert_eq!(continuation_offsets(&output), vec![301]);
        assert_schema_hint_agreement(&output);

        let next = tool
            .execute(serde_json::json!({"path": "lines.txt", "offset": 301, "limit": 1}))
            .await
            .expect("read suggested line");
        assert!(next.contains("   301: line-301\n"));
        assert!(continuation_offsets(&next).is_empty());
        assert_schema_hint_agreement(&next);

        let cut_content = (1..=301)
            .map(|line| format!("line-{line:03}-{}", "x".repeat(100)))
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(root.path().join("cut-lines.txt"), &cut_content).expect("write cut lines");
        let cut_output = tool
            .execute(serde_json::json!({"path": "cut-lines.txt"}))
            .await
            .expect("read byte-cut default page");
        assert!(
            cut_output.len() <= INLINE_BYTE_BUDGET,
            "{} bytes",
            cut_output.len()
        );
        assert_eq!(
            cut_output.matches("truncated: true").count(),
            1,
            "{cut_output}"
        );
        assert!(!cut_output.contains("more lines of"), "{cut_output}");
        assert!(!cut_output.contains("total_bytes:"), "{cut_output}");
        assert_eq!(continuation_offsets(&cut_output).len(), 1);
        assert_schema_hint_agreement(&cut_output);
    }

    #[tokio::test]
    async fn byte_cut_continuation_walks_unshown_lines_without_looping() {
        let root = tempfile::tempdir().expect("read fixture");
        let source_lines: Vec<_> = (1..=32)
            .map(|line| format!("row-{line:02}-{}", "x".repeat(390)))
            .collect();
        let content = source_lines.join("\n");
        std::fs::write(root.path().join("many.txt"), &content).expect("write lines");
        let tool = ReadTool::new().with_allowed_root(root.path().to_path_buf());
        let output = tool
            .execute(serde_json::json!({"path": "many.txt", "limit": 32}))
            .await
            .expect("read byte-cut page");

        let offsets = continuation_offsets(&output);
        assert_eq!(offsets.len(), 1, "expected one continuation: {output}");
        let first = offsets[0];
        assert!((1..=source_lines.len()).contains(&first));
        assert!(output.contains(&format!("of {} total", content.len())));
        assert_schema_hint_agreement(&output);
        assert!(
            !output.contains(&format!("{:>6}: {}\n", first, source_lines[first - 1])),
            "the target line must not already be fully visible"
        );

        let mut visited = Vec::new();
        for line in first..=source_lines.len() {
            assert!(visited.last().map_or(true, |previous| line > *previous));
            visited.push(line);
            let page = tool
                .execute(serde_json::json!({"path": "many.txt", "offset": line, "limit": 1}))
                .await
                .expect("read continuation page");
            assert!(
                page.contains(&format!("{:>6}: {}\n", line, source_lines[line - 1])),
                "continuation did not reveal line {line}"
            );
            assert_schema_hint_agreement(&page);
            let next = continuation_offsets(&page);
            if line < source_lines.len() {
                assert_eq!(
                    next,
                    vec![line + 1],
                    "continuation skipped or looped at {line}"
                );
            } else {
                assert!(next.is_empty(), "EOF must not emit a continuation: {page}");
            }
        }
        assert_eq!(visited, (first..=source_lines.len()).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn single_line_over_budget_reports_line_paging_limit_without_hint() {
        let root = tempfile::tempdir().expect("read fixture");
        let content = "🙂".repeat(3_000);
        std::fs::write(root.path().join("long.txt"), &content).expect("single long line");
        let tool = ReadTool::new().with_allowed_root(root.path().to_path_buf());
        let output = tool
            .execute(serde_json::json!({"path": "long.txt"}))
            .await
            .expect("read must succeed");

        assert!(output.len() <= INLINE_BYTE_BUDGET, "{} bytes", output.len());
        assert!(output.contains("single-line file"));
        assert!(output.contains("line paging cannot expose omitted bytes"));
        assert!(output.contains(&format!("of {} total", content.len())));
        assert!(output.contains("🙂"), "UTF-8 boundary cut lost all content");
        assert!(!output.contains("byte_offset"));
        assert!(!output.contains("offset_bytes"));
        assert!(continuation_offsets(&output).is_empty());
        assert_schema_hint_agreement(&output);

        let sanitized_content = format!("\u{1b}]0;{}\u{7}visible", "x".repeat(8_000));
        std::fs::write(root.path().join("sanitized-long.txt"), &sanitized_content)
            .expect("write sanitization fixture");
        let sanitized = tool
            .execute(serde_json::json!({"path": "sanitized-long.txt"}))
            .await
            .expect("read sanitized single line");
        assert_eq!(sanitized, "     1: visible\n");
        assert!(!sanitized.contains("truncated: true"));
        assert!(!sanitized.contains("line paging cannot expose omitted bytes"));
    }

    #[tokio::test]
    async fn over_budget_line_in_multi_line_file_continues_at_next_reachable_line() {
        let root = tempfile::tempdir().expect("read fixture");
        let mut source_lines = vec!["H".repeat(9_000)];
        source_lines.extend((2..=40).map(|line| format!("row-{line:02}-{}", "y".repeat(220))));
        let content = source_lines.join("\n");
        std::fs::write(root.path().join("mixed.txt"), &content).expect("write lines");
        let tool = ReadTool::new().with_allowed_root(root.path().to_path_buf());
        let output = tool
            .execute(serde_json::json!({"path": "mixed.txt"}))
            .await
            .expect("read byte-cut page");

        assert!(output.len() <= INLINE_BYTE_BUDGET, "{} bytes", output.len());
        assert!(
            output.contains("line paging cannot expose omitted bytes inside an over-budget line")
        );
        assert_eq!(continuation_offsets(&output), vec![2]);
        assert_schema_hint_agreement(&output);
        let next = tool
            .execute(serde_json::json!({"path": "mixed.txt", "offset": 2, "limit": 1}))
            .await
            .expect("read next reachable line");
        assert!(next.contains("     2: row-02-"));
        assert_eq!(continuation_offsets(&next), vec![3]);
        assert_schema_hint_agreement(&next);
    }

    #[tokio::test]
    async fn eof_and_visible_tail_do_not_emit_noop_hints() {
        let root = tempfile::tempdir().expect("read fixture");
        std::fs::write(root.path().join("short.txt"), "first\nsecond\nthird")
            .expect("write short file");
        let tool = ReadTool::new().with_allowed_root(root.path().to_path_buf());

        for input in [
            serde_json::json!({"path": "short.txt", "offset": 3, "limit": 1}),
            serde_json::json!({"path": "short.txt", "offset": 4, "limit": 1}),
        ] {
            let output = tool.execute(input).await.expect("read EOF case");
            assert!(continuation_offsets(&output).is_empty(), "{output}");
            assert_schema_hint_agreement(&output);
        }
        std::fs::write(root.path().join("empty.txt"), "").expect("write empty file");
        let empty = tool
            .execute(serde_json::json!({"path": "empty.txt"}))
            .await
            .expect("read empty file");
        assert_eq!(empty, "(empty file)");
        assert!(continuation_offsets(&empty).is_empty());

        let mut content = "H".repeat(9_000);
        content.push_str("\ntail-2\ntail-3\ntail-4");
        std::fs::write(root.path().join("tail-visible.txt"), &content).expect("write tail file");
        let cut = tool
            .execute(serde_json::json!({"path": "tail-visible.txt"}))
            .await
            .expect("read tail-visible cut");
        assert!(cut.contains("     2: tail-2\n"));
        assert!(cut.contains("     4: tail-4\n"));
        assert!(cut.contains("line paging cannot expose omitted bytes"));
        assert!(continuation_offsets(&cut).is_empty());
        assert_schema_hint_agreement(&cut);
    }

    #[tokio::test]
    async fn read_output_keeps_line_numbers_and_sanitizes_file_text() {
        let root = tempfile::tempdir().expect("read fixture");
        std::fs::write(
            root.path().join("controls.txt"),
            "plain\n\u{1b}]0;title\u{7}safe\n",
        )
        .expect("write controls");
        let tool = ReadTool::new().with_allowed_root(root.path().to_path_buf());
        let output = tool
            .execute(serde_json::json!({"path": "controls.txt"}))
            .await
            .expect("read text");

        assert!(output.contains("     1: plain\n"));
        assert!(output.contains("     2: ") && output.contains("safe\n"));
        assert!(!output.contains('\u{1b}') && !output.contains('\u{7}'));
        assert_schema_hint_agreement(&output);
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
