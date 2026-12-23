use crate::error::ToolError;
use crate::search_backend;
use crate::tool::util::tolerant_usize;
use crate::tool::{StructuredToolResult, Tool, ToolCategory, ToolExecutionContext};
use async_trait::async_trait;
use serde::Deserialize;
use std::time::Instant;

const MAX_QUERY_LENGTH: usize = 10000;

#[derive(Debug, Deserialize)]
struct CodeSearchInput {
    query: String,
    #[serde(default = "default_tokens", deserialize_with = "tolerant_usize")]
    tokens_num: usize,
}

fn default_tokens() -> usize {
    5000
}

#[derive(Default)]
pub struct CodeSearchTool {
    search_runtime: crate::search_backend::SearchRuntimeContext,
}

impl CodeSearchTool {
    /// Build the tool with an explicit runtime-owned search/MCP context.
    /// Registries constructed via `ToolRegistry::with_options` always use
    /// this; `Default` yields an isolated default context with no shared
    /// service (eggsearch calls report unavailable, never a global slot).
    pub fn with_search_runtime(
        search_runtime: crate::search_backend::SearchRuntimeContext,
    ) -> Self {
        Self { search_runtime }
    }
}

impl CodeSearchTool {
    fn request_input(input: serde_json::Value) -> Result<serde_json::Value, ToolError> {
        let parsed: CodeSearchInput = serde_json::from_value(input)
            .map_err(|e| ToolError::Execution(format!("invalid codesearch input: {e}")))?;

        if parsed.query.len() > MAX_QUERY_LENGTH {
            return Err(ToolError::Execution(format!(
                "query exceeds maximum length of {} characters",
                MAX_QUERY_LENGTH
            )));
        }

        let sanitized: String = parsed
            .query
            .chars()
            .filter(|&c| {
                !c.is_control() && c != '\'' && c != '"' && c != ';' && c != '\\' && c != '\0'
            })
            .collect();

        if sanitized.is_empty() {
            return Err(ToolError::Execution(
                "query contains no valid characters".to_string(),
            ));
        }

        let max_results = (parsed.tokens_num.clamp(1000, 50_000) / 500).clamp(1, 30);
        Ok(serde_json::json!({
            "query": sanitized,
            "profile": "coding",
            "max_results": max_results,
        }))
    }
}

#[async_trait]
impl Tool for CodeSearchTool {
    fn remote_class(&self) -> crate::tool::RemoteToolClass {
        crate::tool::RemoteToolClass::CoordinatorOnly
    }

    fn name(&self) -> &str {
        "codesearch"
    }

    fn description(&self) -> &str {
        "Compatibility alias for coding-focused repository search through eggsearch. Prefer repo_search for structured repository queries. Results are external_untrusted evidence."
    }

    fn parameters(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Search query for code context"
                },
                "tokens_num": {
                    "type": "integer",
                    "minimum": 1,
                    "description": "Number of tokens to return (1000-50000, default: 5000)"
                }
            },
            "required": ["query"]
        })
    }

    fn category(&self) -> ToolCategory {
        ToolCategory::ReadOnly
    }

    /// Compatibility alias is hidden: the canonical `repo_search`
    /// stays core. The alias remains registered and callable for compat
    /// but is excluded from definitions and `tool_search` listings.
    fn defer_loading(&self) -> bool {
        true
    }

    fn expose_in_definitions(&self) -> bool {
        false
    }

    async fn execute(&self, input: serde_json::Value) -> Result<String, ToolError> {
        let request = Self::request_input(input)?;
        self.search_runtime.dispatch_repo_search(&request).await
    }

    async fn execute_structured(
        &self,
        input: serde_json::Value,
        ctx: Option<ToolExecutionContext>,
    ) -> Result<StructuredToolResult, ToolError> {
        let start = Instant::now();
        let request = Self::request_input(input)?;
        let result = self
            .search_runtime
            .dispatch_repo_search_host_scoped(
                &request,
                crate::tool::repo_search::RepoSearchTool::authorized_local_root(ctx.as_ref())
                    .as_deref(),
            )
            .await?;
        let elapsed_ms = start.elapsed().as_millis() as u64;
        let mut provenance = self
            .search_runtime
            .provenance_for_repo_search(Some(result.truncated))
            .unwrap_or_else(|| {
                use crate::tool::{ToolBackendKind, ToolProvenance, ToolTrust};
                ToolProvenance {
                    backend: ToolBackendKind::Mcp.label().to_lowercase(),
                    implementation: "repo_search (codesearch compatibility alias)".to_string(),
                    version: None,
                    elapsed_ms: Some(elapsed_ms),
                    truncated: false,
                    trust: ToolTrust::ExternalUntrusted,
                }
            });
        provenance.elapsed_ms = Some(elapsed_ms);
        Ok(search_backend::into_tool_result(result, provenance))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn compatibility_alias_advertises_only_the_controls_it_forwards() {
        let schema = CodeSearchTool::default().parameters();
        let properties = schema["properties"].as_object().expect("properties");
        assert!(properties.contains_key("query"));
        assert!(properties.contains_key("tokens_num"));
        assert!(!properties.contains_key("include_local"));
        assert!(!properties.contains_key("repo"));

        let request = CodeSearchTool::request_input(json!({
            "query":"a query",
            "tokens_num":5000
        }))
        .expect("valid alias input");
        assert_eq!(request["profile"], "coding");
        assert_eq!(request["max_results"], 10);
        assert!(request.get("include_local").is_none());
    }
}
