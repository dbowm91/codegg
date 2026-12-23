use async_trait::async_trait;
use serde_json::Value;

use super::handle::{clamp_to_char_boundary, ContextHandle};

const DEFAULT_PAGE_BYTES: usize = 20_000;
const MAX_PAGE_BYTES: usize = 64_000;

pub struct ContextReadTool {
    store: std::sync::Arc<dyn crate::context::ContextArtifactStore>,
    session_id: String,
}

impl ContextReadTool {
    pub fn new(
        store: std::sync::Arc<dyn crate::context::ContextArtifactStore>,
        session_id: String,
    ) -> Self {
        Self { store, session_id }
    }
}

#[async_trait]
impl crate::tool::Tool for ContextReadTool {
    fn remote_class(&self) -> crate::tool::RemoteToolClass {
        crate::tool::RemoteToolClass::CoordinatorOnly
    }

    fn name(&self) -> &str {
        "context_read"
    }

    fn causal_contract(&self) -> Option<crate::tool_advisor::causal_frontier::ToolCausalContract> {
        crate::tool_advisor::causal_frontier::native_causal_contract("context_read")
    }

    fn description(&self) -> &str {
        "Read the full content of a stored context artifact by its ctx:// handle. \
         Use this to recover full tool output that was compressed in the model transcript, \
         or to recover checkpoint evidence omitted from the active prompt \
         (ctx://evidence/session_id/checkpoint_id/evidence_id). Handles are session-scoped \
         (same session only, never cross-session) and persist for the session lifetime; \
         copy the handle exactly — a mistyped handle fails closed with `no artifact found`. \
         Small outputs may already be inline in the transcript and need no second round-trip. \
          If the handle block already contains the full output, don't re-fetch; \
          context_read is for `Full output: use context_read` truncation only."
    }

    fn parameters(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "handle": {
                    "type": "string",
                    "description": "The ctx:// handle of the artifact to read (ctx://tool/session_id/turn_index/tool_call_id or ctx://evidence/session_id/checkpoint_id/evidence_id)"
                },
                "offset": {
                    "type": "integer",
                    "default": 0,
                    "description": "Byte offset to start reading from"
                },
                "max_bytes": {
                    "type": "integer",
                    "default": 20000,
                    "maximum": 64000,
                    "description": "Maximum bytes to return"
                }
            },
            "required": ["handle"]
        })
    }

    fn category(&self) -> crate::tool::ToolCategory {
        crate::tool::ToolCategory::ReadOnly
    }

    async fn execute(&self, input: Value) -> Result<String, crate::error::ToolError> {
        let handle_str = input
            .get("handle")
            .and_then(|v| v.as_str())
            .ok_or_else(|| crate::error::ToolError::Format("missing 'handle' parameter".into()))?;

        let offset = match input.get("offset") {
            None => 0,
            Some(value) => value
                .as_u64()
                .and_then(|offset| usize::try_from(offset).ok())
                .unwrap_or(usize::MAX),
        };

        let requested_max_bytes = input
            .get("max_bytes")
            .and_then(|v| v.as_u64())
            .unwrap_or(DEFAULT_PAGE_BYTES as u64);
        if requested_max_bytes > MAX_PAGE_BYTES as u64 {
            return Err(crate::error::ToolError::Format(format!(
                "max_bytes exceeds the {MAX_PAGE_BYTES}-byte page limit"
            )));
        }
        if requested_max_bytes == 0 {
            return Err(crate::error::ToolError::Format(
                "max_bytes must be greater than zero".into(),
            ));
        }
        let max_bytes = requested_max_bytes as usize;

        // Parse the handle with the typed parser. A malformed handle is a
        // caller parse error, not a tool formatting failure: name the
        // expected shape so the caller can fix the handle.
        let parsed = ContextHandle::parse(handle_str).map_err(|e| {
            crate::error::ToolError::Execution(format!(
                "invalid handle: {e} (expected ctx://tool/<session>/<turn>/<call> or ctx://evidence/<session>/<checkpoint>/<evidence>; handles are session-scoped)"
            ))
        })?;

        // Exact session match, not substring
        if !parsed.same_session(&self.session_id) {
            return Err(crate::error::ToolError::Permission(
                "cross-session artifact access not permitted".into(),
            ));
        }

        let artifact = self
            .store
            .get(handle_str)
            .await
            .map_err(|e| crate::error::ToolError::Execution(format!("store error: {e}")))?;

        match artifact {
            Some(artifact) => {
                let content = &artifact.redacted_content;
                let total_len = content.len();

                if offset >= total_len {
                    return Ok(format!(
                        "Artifact handle: {}\nTool: {}\nStatus: empty or fully consumed\nTotal bytes: {total_len}",
                        handle_str,
                        artifact.tool_name.as_deref().unwrap_or("unknown"),
                    ));
                }

                // Clamp offsets to valid UTF-8 boundaries
                let start = clamp_to_char_boundary(content, offset);
                let raw_end = (start + max_bytes).min(total_len);
                let end = clamp_to_char_boundary(content, raw_end);
                let slice = &content[start..end];
                let truncated = end < total_len;

                let mut result = format!(
                    "Artifact handle: {}\nTool: {}\nKind: {:?}\nBytes: {total_len} total, {start}-{end} shown\n",
                    handle_str,
                    artifact.tool_name.as_deref().unwrap_or("unknown"),
                    artifact.kind,
                );

                result.push_str("---\n");
                result.push_str(slice);

                if truncated {
                    result.push_str(&format!(
                        "\n---\n[truncated at {end}/{total_len} bytes. Use offset={end} to continue.]"
                    ));
                }

                Ok(result)
            }
            None => Err(crate::error::ToolError::NotFound(format!(
                "no artifact found for handle: {handle_str}"
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::{
        ArtifactKind, ContextArtifact, ContextArtifactStore, InMemoryArtifactStore,
    };
    use crate::tool::Tool;
    use std::sync::Arc;

    fn make_store_with_artifact(
        handle: &str,
        session_id: &str,
        content: &str,
    ) -> Arc<dyn ContextArtifactStore> {
        let store = Arc::new(InMemoryArtifactStore::new());
        let artifact = ContextArtifact {
            handle: handle.into(),
            session_id: session_id.into(),
            turn_index: 0,
            tool_call_id: Some("c1".into()),
            tool_name: Some("bash".into()),
            kind: ArtifactKind::ToolResult,
            created_at_ms: 1000,
            content_hash: crate::context::compute_content_hash(content),
            redacted_content: content.into(),
            raw_bytes_len: content.len(),
            estimated_tokens: 10,
        };
        // Synchronously block on the async put - this is fine in sync test context
        futures_executor::block_on(store.put(artifact)).unwrap();
        store
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_context_read_success() {
        let store = make_store_with_artifact("ctx://tool/s1/0/c1", "s1", "hello world");
        let tool = ContextReadTool::new(store, "s1".into());

        let input = serde_json::json!({"handle": "ctx://tool/s1/0/c1"});
        let result = tool.execute(input).await.unwrap();
        assert!(result.contains("hello world"));
        assert!(result.contains("ctx://tool/s1/0/c1"));
        assert!(result.contains("Tool: bash"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_context_read_missing_handle() {
        let store = Arc::new(InMemoryArtifactStore::new());
        let tool = ContextReadTool::new(store, "s1".into());

        let input = serde_json::json!({});
        let result = tool.execute(input).await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("missing 'handle'"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_context_read_invalid_handle_prefix() {
        let store = Arc::new(InMemoryArtifactStore::new());
        let tool = ContextReadTool::new(store, "s1".into());

        let input = serde_json::json!({"handle": "invalid://handle"});
        let result = tool.execute(input).await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("invalid handle"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_context_read_parse_error_names_shape_not_formatting() {
        // F17: a malformed handle is a caller parse error surfaced as
        // Execution, never as the Format ("tool formatting failed") layer.
        let store = Arc::new(InMemoryArtifactStore::new());
        let tool = ContextReadTool::new(store, "s1".into());

        let input = serde_json::json!({"handle": "ctx://tool/bad-session/bad-turn/bad-call"});
        let error = tool.execute(input).await.expect_err("malformed handle");
        assert!(
            matches!(error, crate::error::ToolError::Execution(_)),
            "parse error must be Execution, got: {error:?}"
        );
        let text = error.to_string();
        assert!(text.contains("invalid handle"));
        assert!(text.contains("expected ctx://tool/"));
        assert!(
            !text.contains("formatting failed"),
            "parse error must not name the formatting layer, got: {text}"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_context_read_cross_session_denied() {
        let store = make_store_with_artifact("ctx://tool/other/0/c1", "other", "secret");
        let tool = ContextReadTool::new(store, "s1".into());

        let input = serde_json::json!({"handle": "ctx://tool/other/0/c1"});
        let result = tool.execute(input).await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("cross-session"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_context_read_cross_session_substring_denied() {
        // "s1" must not match a handle with session "not-s1"
        let store = make_store_with_artifact("ctx://tool/not-s1/0/c1", "not-s1", "secret");
        let tool = ContextReadTool::new(store, "s1".into());

        let input = serde_json::json!({"handle": "ctx://tool/not-s1/0/c1"});
        let result = tool.execute(input).await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("cross-session"));
    }

    #[tokio::test]
    async fn context_read_rejects_zero_or_oversized_pages() {
        let store = make_store_with_artifact("ctx://tool/s1/0/c1", "s1", "content");
        let tool = ContextReadTool::new(store, "s1".into());
        for max_bytes in [0, (MAX_PAGE_BYTES as u64) + 1] {
            let error = tool
                .execute(serde_json::json!({
                    "handle": "ctx://tool/s1/0/c1",
                    "max_bytes": max_bytes
                }))
                .await
                .expect_err("invalid page limit");
            assert!(error.to_string().contains("max_bytes"));
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_context_read_not_found() {
        let store = Arc::new(InMemoryArtifactStore::new());
        let tool = ContextReadTool::new(store, "s1".into());

        let input = serde_json::json!({"handle": "ctx://tool/s1/0/nonexistent"});
        let result = tool.execute(input).await;
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("no artifact found"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_context_read_truncation() {
        let long_content = "x".repeat(50000);
        let store = make_store_with_artifact("ctx://tool/s1/0/c1", "s1", &long_content);
        let tool = ContextReadTool::new(store, "s1".into());

        let input = serde_json::json!({"handle": "ctx://tool/s1/0/c1", "max_bytes": 100});
        let result = tool.execute(input).await.unwrap();
        assert!(result.contains("truncated"));
        assert!(result.contains("100/50000"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_context_read_offset() {
        let store = make_store_with_artifact("ctx://tool/s1/0/c1", "s1", "abcdef");
        let tool = ContextReadTool::new(store, "s1".into());

        let input =
            serde_json::json!({"handle": "ctx://tool/s1/0/c1", "offset": 2, "max_bytes": 3});
        let result = tool.execute(input).await.unwrap();
        assert!(result.contains("cde"));
        assert!(result.contains("2-5 shown"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_context_read_offset_beyond_content() {
        let store = make_store_with_artifact("ctx://tool/s1/0/c1", "s1", "short");
        let tool = ContextReadTool::new(store, "s1".into());

        let input = serde_json::json!({"handle": "ctx://tool/s1/0/c1", "offset": 100});
        let result = tool.execute(input).await.unwrap();
        assert!(result.contains("empty or fully consumed"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_context_read_non_ascii_no_panic() {
        // Chinese characters + emoji: each char is multi-byte
        let content = "你好世界🚀🎉";
        let store = make_store_with_artifact("ctx://tool/s1/0/c1", "s1", content);
        let tool = ContextReadTool::new(store, "s1".into());

        // Offset in the middle of a multi-byte char should not panic
        let input =
            serde_json::json!({"handle": "ctx://tool/s1/0/c1", "offset": 1, "max_bytes": 10});
        let result = tool.execute(input).await.unwrap();
        assert!(result.contains("---"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_context_read_non_ascii_truncation_hint() {
        let content = "日本語テスト".repeat(100);
        let store = make_store_with_artifact("ctx://tool/s1/0/c1", "s1", &content);
        let tool = ContextReadTool::new(store, "s1".into());

        let input = serde_json::json!({"handle": "ctx://tool/s1/0/c1", "max_bytes": 50});
        let result = tool.execute(input).await.unwrap();
        assert!(result.contains("truncated"));
        // Continuation offset should be on a char boundary
        assert!(result.contains("Use offset="));
    }

    #[test]
    fn test_context_read_tool_metadata() {
        let store = Arc::new(InMemoryArtifactStore::new());
        let tool = ContextReadTool::new(store, "s1".into());

        assert_eq!(tool.name(), "context_read");
        assert!(tool.description().contains("ctx://"));
        assert_eq!(tool.category(), crate::tool::ToolCategory::ReadOnly);

        let params = tool.parameters();
        let props = params.get("properties").unwrap();
        assert!(props.get("handle").is_some());
        assert!(props.get("offset").is_some());
        assert!(props.get("max_bytes").is_some());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_context_read_malformed_handle_rejected_before_store() {
        let store = Arc::new(InMemoryArtifactStore::new());
        let tool = ContextReadTool::new(store, "s1".into());

        // Missing turn_index
        let input = serde_json::json!({"handle": "ctx://tool/s1/c1"});
        let result = tool.execute(input).await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("invalid handle"));
    }

    fn make_evidence_store(
        handle: &str,
        session_id: &str,
        content: &str,
    ) -> Arc<dyn ContextArtifactStore> {
        let store = Arc::new(InMemoryArtifactStore::new());
        let artifact = ContextArtifact {
            handle: handle.into(),
            session_id: session_id.into(),
            turn_index: 0,
            tool_call_id: None,
            tool_name: None,
            kind: ArtifactKind::ContinuationEvidence,
            created_at_ms: 1000,
            content_hash: crate::context::compute_content_hash(content),
            redacted_content: content.into(),
            raw_bytes_len: content.len(),
            estimated_tokens: 10,
        };
        futures_executor::block_on(store.put(artifact)).unwrap();
        store
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_context_read_evidence_success() {
        let handle = "ctx://evidence/s1/ckpt-1/ev-user-0000-abc123";
        let store = make_evidence_store(handle, "s1", "exact steering text");
        let tool = ContextReadTool::new(store, "s1".into());

        let input = serde_json::json!({"handle": handle});
        let result = tool.execute(input).await.unwrap();
        assert!(result.contains("exact steering text"));
        assert!(result.contains(handle));
        assert!(result.contains("ContinuationEvidence"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_context_read_evidence_cross_session_denied() {
        let handle = "ctx://evidence/other/ckpt-1/ev-user-0000-abc123";
        let store = make_evidence_store(handle, "other", "secret evidence");
        let tool = ContextReadTool::new(store, "s1".into());

        let input = serde_json::json!({"handle": handle});
        let result = tool.execute(input).await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("cross-session"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_context_read_evidence_substring_denied() {
        let handle = "ctx://evidence/not-s1/ckpt-1/ev-1";
        let store = make_evidence_store(handle, "not-s1", "secret");
        let tool = ContextReadTool::new(store, "s1".into());

        let input = serde_json::json!({"handle": handle});
        let result = tool.execute(input).await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("cross-session"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_context_read_evidence_not_found() {
        let store = Arc::new(InMemoryArtifactStore::new());
        let tool = ContextReadTool::new(store, "s1".into());

        let input = serde_json::json!({"handle": "ctx://evidence/s1/ckpt-1/ev-missing"});
        let result = tool.execute(input).await;
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("no artifact found"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_context_read_evidence_malformed_rejected() {
        let store = Arc::new(InMemoryArtifactStore::new());
        let tool = ContextReadTool::new(store, "s1".into());

        let input = serde_json::json!({"handle": "ctx://evidence/s1/ckpt-1"});
        let result = tool.execute(input).await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("invalid handle"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_context_read_evidence_offset_utf8_safe() {
        let handle = "ctx://evidence/s1/ckpt-1/ev-1";
        let store = make_evidence_store(handle, "s1", "你好世界🚀🎉");
        let tool = ContextReadTool::new(store, "s1".into());

        let input = serde_json::json!({"handle": handle, "offset": 1, "max_bytes": 10});
        let result = tool.execute(input).await.unwrap();
        assert!(result.contains("---"));
    }
}
