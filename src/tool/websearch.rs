use async_trait::async_trait;
use serde_json::json;
use std::time::Instant;

use crate::error::ToolError;
use crate::search_backend;
use crate::tool::{StructuredToolResult, Tool, ToolCategory, ToolExecutionContext};

/// Native `websearch` tool.
///
/// Model-facing name is `websearch`. Internally dispatches to the
/// configured eggsearch backend through the tool's explicit
/// `SearchRuntimeContext` — never a process-global slot.
#[derive(Default)]
pub struct WebSearchTool {
    search_runtime: crate::search_backend::SearchRuntimeContext,
}

impl WebSearchTool {
    /// Build the tool with an explicit runtime-owned search/MCP context.
    pub fn with_search_runtime(
        search_runtime: crate::search_backend::SearchRuntimeContext,
    ) -> Self {
        Self { search_runtime }
    }
}

#[async_trait]
impl Tool for WebSearchTool {
    fn remote_class(&self) -> crate::tool::RemoteToolClass {
        crate::tool::RemoteToolClass::CoordinatorOnly
    }

    fn name(&self) -> &str {
        "websearch"
    }

    fn causal_contract(&self) -> Option<crate::tool_advisor::causal_frontier::ToolCausalContract> {
        crate::tool_advisor::causal_frontier::native_causal_contract("websearch")
    }

    fn description(&self) -> &str {
        "Search the web using the configured search backend (eggsearch by default). \
         Returns compact source cards with titles, URLs, snippets, providers, and trust \
         labels. Use this for source discovery; use webfetch only for explicit URLs worth \
         reading. Output is capped (default max_search_output_chars=12000, marker \
         `[truncated by Codegg: output exceeded max_search_output_chars=…]`); tune with \
         num_results and excerpt_count. Pass detail='summary' (or compact:true) for a \
         compact canonical_name/path/description (title/URL/snippet) projection without the \
         telemetry envelope; default detail='full' keeps source cards. Search results are external_untrusted."
    }

    fn parameters(&self) -> serde_json::Value {
        json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Search query"
                },
                "num_results": {
                    "type": "number",
                    "description": "Number of results to return (default: 8, max: 30)"
                },
                "provider": {
                    "type": "string",
                    "description": "Optional provider hint. Unsupported or retired explicit values fail with migration guidance; use auto or omit for automatic routing.",
                    "enum": [
                        "auto", "duckduckgo", "mojeek", "wikipedia", "arxiv",
                        "openalex", "pubmed", "hn_algolia", "github",
                        "exa", "tavily", "brave", "brave_api", "kagi", "serpapi"
                    ]
                },
                "intent": {
                    "type": "string",
                    "description": "Optional eggsearch retrieval intent hint (web, docs, code, issues, releases, security, or news)"
                },
                "freshness": {
                    "type": "string",
                    "description": "Optional freshness hint (any, day, week, month, or year)"
                },
                "safe_search": {
                    "type": "string",
                    "enum": ["off", "moderate", "strict"],
                    "description": "Optional safe-search mode"
                },
                "excerpt_count": {
                    "type": "integer",
                    "minimum": 0,
                    "maximum": 3,
                    "description": "Number of provider-neutral extractive evidence excerpts to request (0-3)"
                },
                "compact": {
                    "type": "boolean",
                    "description": "Return the compact title/URL/snippet projection instead of the full telemetry envelope (equivalent to detail='summary')"
                },
                "detail": {
                    "type": "string",
                    "enum": ["summary", "full", "schema"],
                    "description": "Use summary for the compact title/URL/snippet projection; full (default, schema is an alias) keeps source cards with telemetry. Mirrors tool_search detail."
                }
            },
            "required": ["query"]
        })
    }

    fn category(&self) -> ToolCategory {
        ToolCategory::ReadOnly
    }

    async fn execute(&self, input: serde_json::Value) -> Result<String, ToolError> {
        self.search_runtime.dispatch_web_search(&input).await
    }

    async fn execute_structured(
        &self,
        input: serde_json::Value,
        _ctx: Option<ToolExecutionContext>,
    ) -> Result<StructuredToolResult, ToolError> {
        let start = Instant::now();
        let result = self
            .search_runtime
            .dispatch_web_search_structured(&input)
            .await?;
        let elapsed_ms = start.elapsed().as_millis() as u64;
        let mut provenance = self
            .search_runtime
            .provenance_for_search(Some(result.truncated))
            .expect("search provenance is defined for every backend");
        provenance.elapsed_ms = Some(elapsed_ms);
        Ok(search_backend::into_tool_result(result, provenance))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::Tool;

    #[test]
    fn name_is_websearch() {
        let t = WebSearchTool::default();
        assert_eq!(t.name(), "websearch");
    }

    #[test]
    fn parameters_require_query() {
        let t = WebSearchTool::default();
        let p = t.parameters();
        let required = p.get("required").and_then(|v| v.as_array()).unwrap();
        assert!(required.iter().any(|v| v == "query"));
    }
}
