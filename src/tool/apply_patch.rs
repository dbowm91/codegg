use crate::error::ToolError;
use crate::preflight::{PreflightDecision, PreflightService};
use crate::tool::backend::ToolExecutionContext;
use crate::tool::patch_util::apply_unified_diff;
use crate::tool::util::{
    canonicalize_path, check_path_for_symlinks, directory_target_error, is_directory_target_error,
    validate_path, validate_target_path,
};
use crate::tool::writer_fence::{
    acquire_writer_permit, settle_writer_fence, writer_fence_key, NativeEffectClass,
    WriterFenceOutcome,
};
use crate::tool::{Tool, ToolCategory};
use async_trait::async_trait;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MAX_PATCH_SIZE: usize = 100_000;

#[derive(Debug, Deserialize)]
struct ApplyPatchInput {
    path: String,
    #[serde(default)]
    patch: String,
    #[serde(default)]
    mode: Option<String>,
}

pub struct ApplyPatchTool {
    allowed_root: PathBuf,
    unrestricted: bool,
    preflight: Option<Arc<PreflightService>>,
}

impl ApplyPatchTool {
    pub fn new() -> Self {
        Self {
            allowed_root: crate::tool::util::unresolved_workspace_root(),
            unrestricted: false,
            preflight: None,
        }
    }

    pub fn with_allowed_root(mut self, root: PathBuf) -> Self {
        self.allowed_root = root;
        self
    }

    pub fn with_preflight(mut self, service: PreflightService) -> Self {
        self.preflight = Some(Arc::new(service));
        self
    }

    pub fn set_allowed_root(&mut self, root: PathBuf) {
        self.allowed_root = root;
    }
}

impl Default for ApplyPatchTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for ApplyPatchTool {
    fn remote_class(&self) -> crate::tool::RemoteToolClass {
        crate::tool::RemoteToolClass::Forwarded
    }

    fn name(&self) -> &str {
        "apply_patch"
    }

    fn description(&self) -> &str {
        "Create, update, delete, or move a workspace file with unified-diff hunks (mode=update takes line-numbered @@ -<start>[,<count>] +<start>[,<count>] @@ hunk headers with no wrapper; e.g. \"@@ -1,3 +1,3 @@\"). See tool_search for the file-op chooser."
    }

    fn parameters(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path to the file to patch; relative paths resolve against the session workspace root like all file-op modes. mode=delete and mode=update require an existing file at path."
                },
                "patch": {
                    "type": "string",
                    "description": "File contents for mode=create or mode=overwrite; unified diff with line-numbered @@ -<start>[,<count>] +<start>[,<count>] @@ hunk headers for mode=update (e.g. \"@@ -1,3 +1,3 @@\"); no \"*** Begin Patch ***\" wrapper; empty string for mode=delete; \"rename from <old>\" plus \"rename to <new>\" (or \"--- a/<old>\" plus \"+++ b/<new>\") for mode=move"
                },
                "mode": {
                    "type": "string",
                    "enum": ["update", "create", "overwrite", "delete", "move"],
                    "description": "Operation mode (default: update). mode=create refuses when the file exists; use mode=overwrite to replace with a diff."
                }
            },
            "required": ["path"]
        })
    }

    fn category(&self) -> ToolCategory {
        ToolCategory::Mutating
    }

    async fn execute(&self, input: serde_json::Value) -> Result<String, ToolError> {
        self.execute_inner(input, None).await
    }

    async fn execute_structured(
        &self,
        input: serde_json::Value,
        ctx: Option<ToolExecutionContext>,
    ) -> Result<crate::tool::StructuredToolResult, ToolError> {
        let output = self.execute_inner(input, ctx.as_ref()).await?;
        Ok(crate::tool::StructuredToolResult::legacy(
            self.name(),
            output,
        ))
    }
}

impl ApplyPatchTool {
    /// Dispatch to the mode's effect, with the checkout writer fence held
    /// across it.
    ///
    /// The fence is an *additional* refusal on top of the existing path
    /// boundary: it never widens what this tool may write. A context without
    /// a fence mints no permit, so the legacy path behaves exactly as
    /// before.
    async fn execute_inner(
        &self,
        input: serde_json::Value,
        ctx: Option<&ToolExecutionContext>,
    ) -> Result<String, ToolError> {
        let parsed: ApplyPatchInput = serde_json::from_value(input)
            .map_err(|e| ToolError::Execution(format!("invalid patch input: {e}")))?;

        if parsed.patch.len() > MAX_PATCH_SIZE {
            return Err(ToolError::Execution(format!(
                "patch exceeds maximum size of {} bytes",
                MAX_PATCH_SIZE
            )));
        }

        let mode = parsed.mode.as_deref().unwrap_or("update");

        match mode {
            "delete" => self.apply_delete(&parsed.path, ctx).await,
            "create" => self.apply_create(&parsed.path, &parsed.patch, ctx).await,
            "overwrite" => self.apply_overwrite(&parsed.path, &parsed.patch, ctx).await,
            "move" => self.apply_move(&parsed.patch, ctx).await,
            "update" => self.apply_update(&parsed.path, &parsed.patch, ctx).await,
            _ => Err(ToolError::Execution(format!("unknown mode: {mode}"))),
        }
    }

    async fn apply_delete(
        &self,
        path: &str,
        ctx: Option<&ToolExecutionContext>,
    ) -> Result<String, ToolError> {
        let path_for_resolution = path.to_string();
        let path_owned = path.to_string();
        let path_for_error = path.to_string();
        let allowed_root = self.allowed_root.clone();
        let unrestricted = self.unrestricted;

        // Resolve the target before the permit is taken: the fence has to
        // name the very path the delete lands on.
        let validated_path = tokio::task::spawn_blocking(move || {
            let original_path = Path::new(&path_for_resolution);
            if unrestricted {
                canonicalize_path(original_path)
            } else {
                validate_path(original_path, &allowed_root).map_err(|err| {
                    map_existing_path_error(original_path, &allowed_root, unrestricted, err)
                })
            }
        })
        .await
        .map_err(|e| ToolError::Execution(format!("join error: {}", e)))??;

        // The permit is taken after the path boundary approved the target
        // and immediately before the mutation, and it is held until the
        // delete has settled.
        let targets = vec![validated_path.clone()];
        let permit = acquire_writer_permit(
            ctx,
            NativeEffectClass::FileWrite,
            targets.clone(),
            writer_fence_key(self.name(), &targets, ctx),
        )
        .await?;

        let effect = match tokio::task::spawn_blocking(move || {
            if !validated_path.exists() {
                return Err((
                    ToolError::Execution(format!("file not found: {path_owned}")),
                    WriterFenceOutcome::NoEffect,
                ));
            }

            if validated_path.is_dir() {
                return Err((
                    directory_target_error("apply_patch mode=delete", &validated_path),
                    WriterFenceOutcome::NoEffect,
                ));
            }
            // `remove_file` unlinks the entry: when it fails the file is
            // still in place, so nothing was deleted.
            std::fs::remove_file(&validated_path).map_err(|e| {
                if is_directory_target_error(&e) {
                    return (
                        directory_target_error("apply_patch mode=delete", &validated_path),
                        WriterFenceOutcome::NoEffect,
                    );
                }
                let message = format!("failed to delete file: {e}");
                (
                    ToolError::Execution(message.clone()),
                    WriterFenceOutcome::NoEffect,
                )
            })
        })
        .await
        {
            Ok(Ok(written)) => Ok(written),
            Ok(Err(failure)) => Err(failure),
            Err(join_error) => Err((
                ToolError::Execution(format!("join error: {}", join_error)),
                WriterFenceOutcome::Unproven(format!("join error: {}", join_error)),
            )),
        };

        match effect {
            Ok(()) => {
                // The delete landed and was observed, so the permit is
                // released. A failure to release it is reported: the caller
                // has to know the checkout was not handed on.
                settle_writer_fence(permit, WriterFenceOutcome::Settled, false).await?;
            }
            Err((error, outcome)) => {
                // Settle before the error propagates: a failed effect must
                // still release (or park) the permit it held. The tool's own
                // error is the one the caller sees.
                settle_writer_fence(permit, outcome, true).await?;
                return Err(error);
            }
        }

        Ok(format!("Deleted: {path_for_error}"))
    }

    async fn apply_create(
        &self,
        path: &str,
        content: &str,
        ctx: Option<&ToolExecutionContext>,
    ) -> Result<String, ToolError> {
        // mode=create takes file contents, not a diff. Reject unified-diff
        // shapes before any filesystem effect so a mis-routed patch creates
        // nothing.
        if is_unified_diff_shape(content) {
            return Err(ToolError::Execution(
                "mode=create expects raw file contents; you supplied a unified diff (found `@@`). Pass raw contents, or use mode=update with @@ hunks for an existing file.".to_string(),
            ));
        }
        // Config format validation for create mode
        if let Some(ref svc) = self.preflight {
            if is_config_file(path) {
                let ext = Path::new(path)
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("");
                let config_decision = match ext {
                    "json" | "jsonc" | "json5" => svc.check_json_valid(content).await,
                    "toml" => svc.check_toml_valid(content).await,
                    _ => svc.check_config(content).await,
                };
                if let PreflightDecision::Block { findings } = config_decision {
                    return Err(ToolError::Execution(format!(
                        "preflight blocked config create: {}",
                        PreflightDecision::Block { findings }.summary()
                    )));
                }
            }
            // Unicode safety check on new content
            let unicode_decision = svc.check_text_security(content).await;
            if let PreflightDecision::Block { findings } = unicode_decision {
                return Err(ToolError::Execution(format!(
                    "preflight blocked create: {}",
                    PreflightDecision::Block { findings }.summary()
                )));
            }
        }

        let path_owned = path.to_string();
        let content_owned = content.to_string();
        let path_for_error = path.to_string();
        let path_for_output = path.to_string();
        let allowed_root = self.allowed_root.clone();
        let unrestricted = self.unrestricted;

        // Resolve the target before the permit is taken: the fence has to
        // name the very path the create lands on, and the target may not
        // exist yet.
        let validated_path = tokio::task::spawn_blocking(move || {
            let original_path = Path::new(&path_owned);
            if unrestricted {
                validate_target_path_unrestricted(original_path)
            } else {
                validate_target_path(original_path, &allowed_root)
            }
        })
        .await
        .map_err(|e| ToolError::Execution(format!("join error: {}", e)))??;

        // The permit is taken after the path boundary and the preflight
        // checks approved the create, and immediately before the mutation;
        // it is held until the create has settled.
        let targets = vec![validated_path.clone()];
        let permit = acquire_writer_permit(
            ctx,
            NativeEffectClass::FileWrite,
            targets.clone(),
            writer_fence_key(self.name(), &targets, ctx),
        )
        .await?;

        let effect = match tokio::task::spawn_blocking(move || {
            if validated_path.is_dir() {
                return Err((
                    directory_target_error("apply_patch mode=create", &validated_path),
                    WriterFenceOutcome::NoEffect,
                ));
            }
            // Exclusive create (O_EXCL): refuse when the file already exists
            // before any truncation, so mode=create can never clobber.
            if validated_path.exists() {
                return Err((
                    ToolError::Execution(format!(
                        "file exists; use mode=update or mode=overwrite: {path_for_error}"
                    )),
                    WriterFenceOutcome::NoEffect,
                ));
            }
            if let Some(parent) = validated_path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    (
                        ToolError::Execution(format!("failed to create directory: {e}")),
                        WriterFenceOutcome::NoEffect,
                    )
                })?;
            }

            // `fs::write` truncates before it writes, so a failure here can
            // leave a partially written file behind: the effect is unproven,
            // not absent.
            std::fs::write(&validated_path, content_owned).map_err(|e| {
                if is_directory_target_error(&e) {
                    return (
                        directory_target_error("apply_patch mode=create", &validated_path),
                        WriterFenceOutcome::NoEffect,
                    );
                }
                let message = format!("failed to create file: {e}");
                (
                    ToolError::Execution(message.clone()),
                    WriterFenceOutcome::Unproven(message),
                )
            })
        })
        .await
        {
            Ok(Ok(written)) => Ok(written),
            Ok(Err(failure)) => Err(failure),
            Err(join_error) => Err((
                ToolError::Execution(format!("join error: {}", join_error)),
                WriterFenceOutcome::Unproven(format!("join error: {}", join_error)),
            )),
        };

        match effect {
            Ok(()) => {
                // The create landed and was observed, so the permit is
                // released. A failure to release it is reported: the caller
                // has to know the checkout was not handed on.
                settle_writer_fence(permit, WriterFenceOutcome::Settled, false).await?;
            }
            Err((error, outcome)) => {
                // Settle before the error propagates: a failed effect must
                // still release (or park) the permit it held. The tool's own
                // error is the one the caller sees.
                settle_writer_fence(permit, outcome, true).await?;
                return Err(error);
            }
        }

        let preview = generate_diff_preview(
            "",
            content,
            &path_for_output,
            Some(self.allowed_root.as_path()),
        );
        Ok(format!("Created: {path}\n\n{preview}"))
    }

    async fn apply_overwrite(
        &self,
        path: &str,
        content: &str,
        ctx: Option<&ToolExecutionContext>,
    ) -> Result<String, ToolError> {
        if is_unified_diff_shape(content) {
            return Err(ToolError::Execution(
                "mode=overwrite takes file contents, not a diff; use mode=update with @@ hunks (bare @@ -<start>[,<count>] +<start>[,<count>] @@, no \"*** Begin Patch ***\" wrapper)".to_string(),
            ));
        }
        if let Some(ref svc) = self.preflight {
            if is_config_file(path) {
                let ext = Path::new(path)
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("");
                let config_decision = match ext {
                    "json" | "jsonc" | "json5" => svc.check_json_valid(content).await,
                    "toml" => svc.check_toml_valid(content).await,
                    _ => svc.check_config(content).await,
                };
                if let PreflightDecision::Block { findings } = config_decision {
                    return Err(ToolError::Execution(format!(
                        "preflight blocked config overwrite: {}",
                        PreflightDecision::Block { findings }.summary()
                    )));
                }
            }
            let unicode_decision = svc.check_text_security(content).await;
            if let PreflightDecision::Block { findings } = unicode_decision {
                return Err(ToolError::Execution(format!(
                    "preflight blocked overwrite: {}",
                    PreflightDecision::Block { findings }.summary()
                )));
            }
        }

        let path_owned = path.to_string();
        let content_owned = content.to_string();
        let path_for_output = path.to_string();
        let allowed_root = self.allowed_root.clone();
        let unrestricted = self.unrestricted;

        let validated_path = tokio::task::spawn_blocking(move || {
            let original_path = Path::new(&path_owned);
            if unrestricted {
                validate_target_path_unrestricted(original_path)
            } else {
                validate_target_path(original_path, &allowed_root)
            }
        })
        .await
        .map_err(|e| ToolError::Execution(format!("join error: {}", e)))??;

        let targets = vec![validated_path.clone()];
        let permit = acquire_writer_permit(
            ctx,
            NativeEffectClass::FileWrite,
            targets.clone(),
            writer_fence_key(self.name(), &targets, ctx),
        )
        .await?;

        let effect = match tokio::task::spawn_blocking(move || {
            if validated_path.is_dir() {
                return Err((
                    directory_target_error("apply_patch mode=overwrite", &validated_path),
                    WriterFenceOutcome::NoEffect,
                ));
            }
            let old_content = if validated_path.exists() {
                std::fs::read_to_string(&validated_path).unwrap_or_default()
            } else {
                String::new()
            };
            if let Some(parent) = validated_path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    (
                        ToolError::Execution(format!("failed to create directory: {e}")),
                        WriterFenceOutcome::NoEffect,
                    )
                })?;
            }
            std::fs::write(&validated_path, content_owned).map_err(|e| {
                if is_directory_target_error(&e) {
                    return (
                        directory_target_error("apply_patch mode=overwrite", &validated_path),
                        WriterFenceOutcome::NoEffect,
                    );
                }
                let message = format!("failed to overwrite file: {e}");
                (
                    ToolError::Execution(message.clone()),
                    WriterFenceOutcome::Unproven(message),
                )
            })?;
            Ok::<_, (ToolError, WriterFenceOutcome)>(old_content)
        })
        .await
        {
            Ok(Ok(written)) => Ok(written),
            Ok(Err(failure)) => Err(failure),
            Err(join_error) => Err((
                ToolError::Execution(format!("join error: {}", join_error)),
                WriterFenceOutcome::Unproven(format!("join error: {}", join_error)),
            )),
        };

        let old_content = match effect {
            Ok(written) => {
                settle_writer_fence(permit, WriterFenceOutcome::Settled, false).await?;
                written
            }
            Err((error, outcome)) => {
                settle_writer_fence(permit, outcome, true).await?;
                return Err(error);
            }
        };

        let preview = generate_diff_preview(
            &old_content,
            content,
            &path_for_output,
            Some(self.allowed_root.as_path()),
        );
        Ok(format!("Overwrote: {path}\n\n{preview}"))
    }

    async fn apply_move(
        &self,
        patch: &str,
        ctx: Option<&ToolExecutionContext>,
    ) -> Result<String, ToolError> {
        let (old_path, new_path) = parse_rename(patch).ok_or_else(|| {
            ToolError::Execution("move mode requires rename in patch header".to_string())
        })?;

        let old_path_owned = old_path.to_string();
        let new_path_owned = new_path.to_string();
        let old_path_for_error = old_path.to_string();
        let allowed_root = self.allowed_root.clone();
        let unrestricted = self.unrestricted;

        // Both ends of the rename are resolved before the permit is taken:
        // the fence has to name the very paths the rename touches.
        let (old_full, new_full) = tokio::task::spawn_blocking(move || {
            let old_original = Path::new(&old_path_owned);
            let new_original = Path::new(&new_path_owned);

            let old_full = if unrestricted {
                canonicalize_path(old_original)?
            } else {
                validate_path(old_original, &allowed_root).map_err(|err| {
                    map_existing_path_error(old_original, &allowed_root, unrestricted, err)
                })?
            };

            let new_full = if unrestricted {
                validate_target_path_unrestricted(new_original)?
            } else {
                validate_target_path(new_original, &allowed_root)?
            };

            Ok::<_, ToolError>((old_full, new_full))
        })
        .await
        .map_err(|e| ToolError::Execution(format!("join error: {}", e)))??;

        // The permit is taken after the path boundary approved both paths
        // and immediately before the mutation, and it is held until the
        // rename has settled.
        let targets = vec![old_full.clone(), new_full.clone()];
        let permit = acquire_writer_permit(
            ctx,
            NativeEffectClass::FileWrite,
            targets.clone(),
            writer_fence_key(self.name(), &targets, ctx),
        )
        .await?;

        let effect = match tokio::task::spawn_blocking(move || {
            if !old_full.exists() {
                return Err((
                    ToolError::Execution(format!("source file not found: {old_path_for_error}")),
                    WriterFenceOutcome::NoEffect,
                ));
            }

            if new_full.is_dir() {
                return Err((
                    directory_target_error("apply_patch mode=move", &new_full),
                    WriterFenceOutcome::NoEffect,
                ));
            }
            if let Some(parent) = new_full.parent() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    (
                        ToolError::Execution(format!("failed to create directory: {e}")),
                        WriterFenceOutcome::NoEffect,
                    )
                })?;
            }

            // A failed rename can leave the destination partially updated
            // (a cross-device rename copies before it unlinks), so the
            // effect is unproven rather than absent.
            std::fs::rename(&old_full, &new_full).map_err(|e| {
                let message = format!("failed to rename file: {e}");
                (
                    ToolError::Execution(message.clone()),
                    WriterFenceOutcome::Unproven(message),
                )
            })
        })
        .await
        {
            Ok(Ok(written)) => Ok(written),
            Ok(Err(failure)) => Err(failure),
            Err(join_error) => Err((
                ToolError::Execution(format!("join error: {}", join_error)),
                WriterFenceOutcome::Unproven(format!("join error: {}", join_error)),
            )),
        };

        match effect {
            Ok(()) => {
                // The rename landed and was observed, so the permit is
                // released. A failure to release it is reported: the caller
                // has to know the checkout was not handed on.
                settle_writer_fence(permit, WriterFenceOutcome::Settled, false).await?;
            }
            Err((error, outcome)) => {
                // Settle before the error propagates: a failed effect must
                // still release (or park) the permit it held. The tool's own
                // error is the one the caller sees.
                settle_writer_fence(permit, outcome, true).await?;
                return Err(error);
            }
        }

        let old_str = old_path.to_string();
        let new_str = new_path.to_string();
        Ok(format!("Renamed: {old_str} -> {new_str}"))
    }

    async fn apply_update(
        &self,
        path: &str,
        patch: &str,
        ctx: Option<&ToolExecutionContext>,
    ) -> Result<String, ToolError> {
        let path_owned = path.to_string();
        let patch_owned = patch.to_string();
        let allowed_root = self.allowed_root.clone();
        let unrestricted = self.unrestricted;

        // Resolve the target, read it and compute the patched content first:
        // none of that mutates the file, and the fence is taken only once
        // the write is certain to happen.
        let (result, preview, validated_path) = tokio::task::spawn_blocking(move || {
            let original_path = Path::new(&path_owned);
            let validated_path = if unrestricted {
                canonicalize_path(original_path)?
            } else {
                validate_path(original_path, &allowed_root).map_err(|err| {
                    map_existing_path_error(original_path, &allowed_root, unrestricted, err)
                })?
            };

            if validated_path.is_dir() {
                return Err(directory_target_error(
                    "apply_patch mode=update",
                    &validated_path,
                ));
            }
            let original = std::fs::read_to_string(&validated_path).map_err(|e| {
                if is_directory_target_error(&e) {
                    directory_target_error("apply_patch mode=update", &validated_path)
                } else {
                    ToolError::Execution(format!("failed to read file: {e}"))
                }
            })?;

            let result =
                apply_unified_diff(&original, &patch_owned).map_err(ToolError::Execution)?;

            let preview = generate_diff_preview(
                &original,
                &result,
                &path_owned,
                Some(allowed_root.as_path()),
            );

            Ok::<_, ToolError>((result, preview, validated_path))
        })
        .await
        .map_err(|e| ToolError::Execution(format!("join error: {}", e)))??;

        // The permit is taken after the path boundary approved the target
        // and immediately before the mutation, and it is held until the
        // write has settled.
        let targets = vec![validated_path.clone()];
        let permit = acquire_writer_permit(
            ctx,
            NativeEffectClass::FileWrite,
            targets.clone(),
            writer_fence_key(self.name(), &targets, ctx),
        )
        .await?;

        let effect = match tokio::task::spawn_blocking(move || {
            // `fs::write` truncates before it writes, so a failure here can
            // leave a partially written file behind: the effect is unproven,
            // not absent.
            std::fs::write(&validated_path, &result).map_err(|e| {
                if is_directory_target_error(&e) {
                    return (
                        directory_target_error("apply_patch mode=update", &validated_path),
                        WriterFenceOutcome::NoEffect,
                    );
                }
                let message = format!("failed to write file: {e}");
                (
                    ToolError::Execution(message.clone()),
                    WriterFenceOutcome::Unproven(message),
                )
            })?;

            Ok::<_, (ToolError, WriterFenceOutcome)>(result)
        })
        .await
        {
            Ok(Ok(written)) => Ok(written),
            Ok(Err(failure)) => Err(failure),
            Err(join_error) => Err((
                ToolError::Execution(format!("join error: {}", join_error)),
                WriterFenceOutcome::Unproven(format!("join error: {}", join_error)),
            )),
        };

        let result = match effect {
            Ok(written) => {
                // The patch landed and was observed, so the permit is
                // released. A failure to release it is reported: the caller
                // has to know the checkout was not handed on.
                settle_writer_fence(permit, WriterFenceOutcome::Settled, false).await?;
                written
            }
            Err((error, outcome)) => {
                // Settle before the error propagates: a failed effect must
                // still release (or park) the permit it held. The tool's own
                // error is the one the caller sees.
                settle_writer_fence(permit, outcome, true).await?;
                return Err(error);
            }
        };

        // Post-patch validation on the result
        let mut warnings = Vec::new();
        if let Some(ref svc) = self.preflight {
            // Config format validation for config files
            if is_config_file(path) {
                let ext = Path::new(path)
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("");
                let config_decision = match ext {
                    "json" | "jsonc" | "json5" => svc.check_json_valid(&result).await,
                    "toml" => svc.check_toml_valid(&result).await,
                    _ => svc.check_config(&result).await,
                };
                match config_decision {
                    PreflightDecision::Block { findings } => {
                        return Err(ToolError::Execution(format!(
                            "preflight blocked config write: {}",
                            PreflightDecision::Block { findings }.summary()
                        )));
                    }
                    w @ PreflightDecision::Warn { .. } => warnings.push(w.summary()),
                    _ => {}
                }
            }
            // Unicode safety check on result
            let unicode_decision = svc.check_text_security(&result).await;
            match unicode_decision {
                PreflightDecision::Block { findings } => {
                    return Err(ToolError::Execution(format!(
                        "preflight blocked patch result: {}",
                        PreflightDecision::Block { findings }.summary()
                    )));
                }
                w @ PreflightDecision::Warn { .. } => warnings.push(w.summary()),
                _ => {}
            }
        }

        let mut output = format!("Applied patch to: {path}\n\n{preview}");
        if !warnings.is_empty() {
            output = format!("{}\n\n{}", warnings.join("\n"), output);
        }
        Ok(output)
    }
}

fn generate_diff_preview(
    original: &str,
    modified: &str,
    path: &str,
    workspace_root: Option<&Path>,
) -> String {
    let preview = crate::tool::diff::format_grouped_diff(original, modified, path, workspace_root);
    crate::tool::diff::truncate_grouped_preview(preview, 4000)
}

fn parse_rename(patch: &str) -> Option<(String, String)> {
    for line in patch.lines() {
        if line.starts_with("rename from ") {
            let old = line.strip_prefix("rename from ")?;
            for line2 in patch.lines() {
                if line2.starts_with("rename to ") {
                    let new = line2.strip_prefix("rename to ")?;
                    return Some((old.to_string(), new.to_string()));
                }
            }
        }
    }

    for line in patch.lines() {
        if let Some(rest) = line.strip_prefix("--- a/") {
            for line2 in patch.lines() {
                if let Some(new) = line2.strip_prefix("+++ b/") {
                    return Some((rest.to_string(), new.to_string()));
                }
            }
        }
    }

    None
}

/// Map a `validate_path` failure on an existing-file mode (delete/update)
/// to file-not-found vs outside-root.
///
/// `validate_path` canonicalizes, so a missing file and an outside-root
/// path both surface as an error; the former must read as file-not-found
/// (with the same parent/suggestion hint `read` uses) while the latter
/// stays a permission refusal.
fn map_existing_path_error(
    original: &Path,
    allowed_root: &Path,
    unrestricted: bool,
    err: ToolError,
) -> ToolError {
    if matches!(err, ToolError::Permission(_)) {
        return err;
    }
    if let Some(hint) = crate::tool::read::missing_path_hint(original, allowed_root, unrestricted) {
        // `read`'s hint is prefixed for its own surface; the file-op
        // surface names the same missing file without that prefix.
        let msg = hint.replacen("read failed: ", "", 1);
        return ToolError::Execution(msg);
    }
    ToolError::Execution(format!("file not found: {} ({err})", original.display()))
}

fn validate_target_path_unrestricted(path: &Path) -> Result<PathBuf, ToolError> {
    check_path_for_symlinks(path)?;
    let parent = path
        .parent()
        .ok_or_else(|| ToolError::Execution("invalid path".to_string()))?;
    check_path_for_symlinks(parent)?;
    let parent_canonical = parent
        .canonicalize()
        .map_err(|_| ToolError::Execution(format!("invalid path: {}", parent.display())))?;
    let file_name = path
        .file_name()
        .ok_or_else(|| ToolError::Execution("invalid path".to_string()))?;
    Ok(parent_canonical.join(file_name))
}

/// Returns true when `content` looks like a unified diff rather than file
/// contents (`@@ ` hunk headers, `---`/`+++` file headers, or a
/// `*** Begin Patch ***` wrapper).
fn is_unified_diff_shape(content: &str) -> bool {
    for line in content.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("@@ ") || trimmed.starts_with("@@@ ") {
            return true;
        }
        if trimmed.starts_with("--- ")
            || trimmed.starts_with("+++ ")
            || trimmed.starts_with("*** Begin Patch ***")
        {
            return true;
        }
    }
    false
}

/// Returns true if the path looks like a structured config file.
fn is_config_file(path: &str) -> bool {
    let lower = path.to_lowercase();
    lower.ends_with(".json")
        || lower.ends_with(".jsonc")
        || lower.ends_with(".json5")
        || lower.ends_with(".toml")
        || lower.ends_with(".yaml")
        || lower.ends_with(".yml")
        || lower.ends_with(".env")
        || lower.ends_with("cargo.toml")
        || lower.ends_with("package.json")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn validate_target_path_allows_nonexistent_file_within_root() {
        let temp = TempDir::new().expect("temp dir");
        let root = temp.path();
        std::fs::create_dir_all(root.join("nested")).expect("create nested");

        let validated =
            validate_target_path(Path::new("nested/new.txt"), root).expect("path should validate");
        let expected_parent = root
            .join("nested")
            .canonicalize()
            .expect("canonical nested parent");
        assert_eq!(validated, expected_parent.join("new.txt"));
    }

    #[test]
    fn create_rejects_unified_diff_shapes() {
        for diff in [
            "@@ -1,3 +1,3 @@\n context\n",
            "--- a/foo\n+++ b/foo\n",
            "*** Begin Patch ***\n",
        ] {
            assert!(
                is_unified_diff_shape(diff),
                "diff shape must be detected: {diff:?}"
            );
        }
        assert!(!is_unified_diff_shape("hello\nworld\n"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn create_mode_rejects_diff_and_creates_nothing() {
        let temp = TempDir::new().expect("temp dir");
        let tool = ApplyPatchTool::new().with_allowed_root(temp.path().to_path_buf());
        for diff in [
            "@@ -1,1 +1,1 @@\n-old\n+new\n",
            "--- a/file\n+++ b/file\n",
            "*** Begin Patch ***\n*** End Patch ***\n",
        ] {
            let err = tool
                .execute(serde_json::json!({
                    "path": "new.txt",
                    "mode": "create",
                    "patch": diff,
                }))
                .await
                .expect_err("create with diff shape must fail");
            let msg = err.to_string();
            assert!(
                msg.contains("mode=create expects raw file contents"),
                "unexpected create rejection: {msg}"
            );
            assert!(
                msg.contains("mode=update"),
                "create rejection must point at mode=update, got: {msg}"
            );
        }
        assert!(
            !temp.path().join("new.txt").exists(),
            "rejected create must not leave a file behind"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn create_on_existing_refuses_and_does_not_clobber() {
        let temp = TempDir::new().expect("temp dir");
        std::fs::write(temp.path().join("a.txt"), "original\n").expect("seed");
        let tool = ApplyPatchTool::new().with_allowed_root(temp.path().to_path_buf());
        let err = tool
            .execute(serde_json::json!({
                "path": "a.txt",
                "mode": "create",
                "patch": "this would clobber\n",
            }))
            .await
            .expect_err("create on existing must refuse");
        let msg = err.to_string();
        assert!(
            msg.contains("file exists"),
            "must mention file exists: {msg}"
        );
        assert!(msg.contains("mode=update"), "must suggest update: {msg}");
        assert!(
            msg.contains("mode=overwrite"),
            "must suggest overwrite: {msg}"
        );
        assert_eq!(
            std::fs::read_to_string(temp.path().join("a.txt")).unwrap(),
            "original\n",
            "refused create must not clobber"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn overwrite_replaces_with_diff() {
        let temp = TempDir::new().expect("temp dir");
        std::fs::write(temp.path().join("b.txt"), "A\nB\nC\n").expect("seed");
        let tool = ApplyPatchTool::new().with_allowed_root(temp.path().to_path_buf());
        let out = tool
            .execute(serde_json::json!({
                "path": "b.txt",
                "mode": "overwrite",
                "patch": "A\nINSERTED\nB\nC\n",
            }))
            .await
            .expect("overwrite must succeed");
        assert!(out.contains("Overwrote"), "got: {out}");
        assert!(out.contains("--- a/b.txt"), "relative header, got: {out}");
        assert!(!out.contains("[CWD]"), "got: {out}");
        assert!(
            out.contains("   2 INSERTED"),
            "new-side numbering, got: {out}"
        );
        assert_eq!(
            std::fs::read_to_string(temp.path().join("b.txt")).unwrap(),
            "A\nINSERTED\nB\nC\n"
        );
    }

    #[test]
    fn create_preview_uses_relative_headers_and_new_side_numbering() {
        let preview = generate_diff_preview("A\nB\nC\n", "A\nINSERTED\nB\nC\n", "d.txt", None);
        assert!(preview.contains("--- a/d.txt"), "got: {preview}");
        assert!(preview.contains("+++ b/d.txt"), "got: {preview}");
        assert!(!preview.contains("[CWD]"), "got: {preview}");
        assert!(preview.contains("   2 INSERTED"), "got: {preview}");
        assert!(preview.contains("   3 B"), "got: {preview}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn malformed_update_does_not_change_file() {
        let temp = TempDir::new().expect("temp dir");
        let path = temp.path().join("file.txt");
        std::fs::write(&path, "original\n").expect("initial file");
        let tool = ApplyPatchTool::new().with_allowed_root(temp.path().to_path_buf());
        let error = tool
            .execute(serde_json::json!({
                "path":"file.txt",
                "mode":"update",
                "patch":"@@\n-original\n+changed"
            }))
            .await
            .expect_err("malformed diff must fail");
        assert!(error.to_string().contains("patch line 1"));
        assert_eq!(std::fs::read_to_string(path).unwrap(), "original\n");
    }

    #[test]
    fn validate_target_path_rejects_outside_root() {
        let temp = TempDir::new().expect("temp dir");
        let root = temp.path().join("root");
        let outside = temp.path().join("outside");
        std::fs::create_dir_all(&root).expect("create root");
        std::fs::create_dir_all(&outside).expect("create outside");

        let path = Path::new("../outside/new.txt");
        let err = validate_target_path(path, &root).expect_err("must reject");
        match err {
            ToolError::Permission(msg) => {
                assert!(
                    msg.contains("outside allowed directory"),
                    "unexpected permission message: {msg}"
                );
            }
            other => panic!("unexpected error type: {other:?}"),
        }
    }

    #[test]
    fn validate_target_path_rejects_dotdot_through_missing_parent() {
        let temp = TempDir::new().expect("temp dir");
        let root = temp.path().join("root");
        std::fs::create_dir_all(&root).expect("create root");

        let err = validate_target_path(Path::new("missing/../../outside.txt"), &root)
            .expect_err("must reject traversal through a missing parent");
        assert!(matches!(err, ToolError::Permission(_)), "got {err:?}");
    }

    #[test]
    fn validate_target_path_allows_missing_nested_parent() {
        let temp = TempDir::new().expect("temp dir");
        let root = temp.path().join("root");
        std::fs::create_dir_all(&root).expect("create root");

        let validated = validate_target_path(Path::new("nested/deeper/new.txt"), &root)
            .expect("missing nested parent should be allowed");
        assert_eq!(
            validated,
            root.canonicalize()
                .expect("canonical root")
                .join("nested/deeper/new.txt")
        );
    }

    #[test]
    fn generated_lsp_patch_applies_with_codegg_patch_parser() {
        let dir = TempDir::new().unwrap();
        let file_path = dir.path().join("main.rs");
        let original = "fn main() {\n    old_name();\n}\n";
        std::fs::write(&file_path, original).unwrap();

        let edits = vec![egglsp::lsp_types::TextEdit {
            range: egglsp::lsp_types::Range {
                start: egglsp::lsp_types::Position {
                    line: 1,
                    character: 4,
                },
                end: egglsp::lsp_types::Position {
                    line: 1,
                    character: 14,
                },
            },
            new_text: "new_name()".to_string(),
        }];
        let preview = egglsp::edit::preview_text_edits_for_file(
            "rename",
            &file_path,
            edits,
            Some(dir.path()),
        )
        .unwrap();
        assert!(!preview.files[0].patch_omitted);
        let patch = &preview.files[0].patch;
        let updated = crate::tool::patch_util::apply_unified_diff(original, patch)
            .expect("patch should apply");
        assert_eq!(updated, "fn main() {\n    new_name();\n}\n");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn delete_accepts_relative_path_like_read_and_update() {
        let temp = TempDir::new().expect("temp dir");
        std::fs::write(temp.path().join("scratch_probe_test.txt"), "probe\n").expect("seed");
        let tool = ApplyPatchTool::new().with_allowed_root(temp.path().to_path_buf());
        let out = tool
            .execute(serde_json::json!({
                "path": "scratch_probe_test.txt",
                "mode": "delete",
                "patch": "",
            }))
            .await
            .expect("relative delete must succeed like read/update");
        assert!(out.contains("Deleted"), "got: {out}");
        assert!(!temp.path().join("scratch_probe_test.txt").exists());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn directory_targets_get_actionable_errors_and_stay_untouched() {
        let temp = TempDir::new().expect("temp dir");
        let target = temp.path().join("folder");
        std::fs::create_dir(&target).expect("create target directory");
        let tool = ApplyPatchTool::new().with_allowed_root(temp.path().to_path_buf());
        for (mode, patch) in [
            ("create", "content\n"),
            ("overwrite", "content\n"),
            ("update", "@@ -1,1 +1,1 @@\n-old\n+new\n"),
            ("delete", ""),
        ] {
            let err = tool
                .execute(serde_json::json!({
                    "path": "folder",
                    "mode": mode,
                    "patch": patch,
                }))
                .await
                .expect_err("directory target must be refused");
            let msg = err.to_string();
            assert!(
                msg.contains("is a directory"),
                "{mode} must say directory, got: {msg}"
            );
            assert!(
                msg.contains("choose a file path"),
                "{mode} must be actionable, got: {msg}"
            );
            assert!(target.is_dir(), "{mode} must not touch the directory");
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn delete_missing_maps_to_file_not_found_not_invalid_path() {
        let temp = TempDir::new().expect("temp dir");
        let tool = ApplyPatchTool::new().with_allowed_root(temp.path().to_path_buf());
        let err = tool
            .execute(serde_json::json!({
                "path": "does_not_exist_12345.txt",
                "mode": "delete",
                "patch": "",
            }))
            .await
            .expect_err("missing delete must fail");
        let msg = err.to_string();
        assert!(
            msg.contains("file not found"),
            "missing delete must read as file-not-found, got: {msg}"
        );
        assert!(
            !msg.contains("invalid path"),
            "must not conflate missing with outside-root, got: {msg}"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn update_missing_maps_to_file_not_found_with_parent_hint() {
        let temp = TempDir::new().expect("temp dir");
        let tool = ApplyPatchTool::new().with_allowed_root(temp.path().to_path_buf());
        let err = tool
            .execute(serde_json::json!({
                "path": "does_not_exist_12345.txt",
                "mode": "update",
                "patch": "@@ -1,1 +1,1 @@\n-old\n+new\n",
            }))
            .await
            .expect_err("missing update must fail");
        let msg = err.to_string();
        assert!(
            msg.contains("file not found"),
            "missing update must read as file-not-found, got: {msg}"
        );
        assert!(
            msg.contains("Parent directory exists: ."),
            "root-level parent must render as '.', got: {msg}"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn delete_outside_root_stays_permission() {
        let temp = TempDir::new().expect("temp dir");
        let root = temp.path().join("root");
        std::fs::create_dir_all(&root).expect("create root");
        // An existing file outside the root must refuse as permission: the
        // canonical path resolves, so containment (not existence) decides.
        std::fs::write(temp.path().join("outside.txt"), "outside\n").expect("seed outside");
        let tool = ApplyPatchTool::new().with_allowed_root(root.clone());
        let err = tool
            .execute(serde_json::json!({
                "path": "../outside.txt",
                "mode": "delete",
                "patch": "",
            }))
            .await
            .expect_err("outside-root delete must fail");
        assert!(
            matches!(err, ToolError::Permission(_)),
            "outside-root must stay permission, got: {err:?}"
        );
    }
}
