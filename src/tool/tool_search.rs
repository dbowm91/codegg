//! Tool search for on-demand tool discovery.
//!
//! Discovery is monotonic: results are restricted to the already-allowed
//! policy set (`available_tools` installed by the agent loop after
//! deny/plan/disable/backend/ceiling filtering). Discovery never turns a
//! prohibited tool into a callable one. Hidden/internal tools are never
//! returned, even when the allow-list is unset (unit-test construction).

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::json;

use crate::error::ToolError;
use crate::tool::catalog::ToolCatalog;
use crate::tool::{Tool, ToolCategory};
use crate::tool_advisor::{AdvisorMode, ToolAdvisorCandidate, ToolAdvisorInput};

/// Maximum tools returned per search so a broad query cannot move prompt
/// bloat into the search result.
pub const MAX_SEARCH_RESULTS: usize = 10;
pub const MAX_SEARCH_PAGE: usize = 50;
const MAX_QUERY_BYTES: usize = 512;

async fn project_discovery_with_engine(
    engine: Arc<dyn codegg_core::decision::DecisionEngine>,
    current: &[crate::tool::catalog::ToolMetadata],
    deferred_allowed: &[crate::tool::catalog::ToolMetadata],
    mut input: ToolAdvisorInput,
    mode: AdvisorMode,
    threshold: f64,
    max_promotions: usize,
    timeout: std::time::Duration,
) -> crate::tool_advisor::AdvisorProjection {
    if mode == AdvisorMode::Off {
        return crate::tool_advisor::project_discovery_from_prediction(
            current,
            deferred_allowed,
            mode,
            threshold,
            max_promotions,
            None,
            false,
        );
    }
    if !matches!(engine.state(), codegg_core::decision::BackendState::Ready)
        || !engine.capabilities().rank
    {
        tracing::debug!(
            scope = "tool_search",
            backend_state = ?engine.state(),
            "decision backend cannot rank; using deterministic discovery"
        );
        return crate::tool_advisor::project_discovery_from_prediction(
            current,
            deferred_allowed,
            mode,
            threshold,
            max_promotions,
            None,
            true,
        );
    }
    let capability_limit = engine.capabilities().max_candidates;
    if capability_limit == 0 {
        return crate::tool_advisor::project_discovery_from_prediction(
            current,
            deferred_allowed,
            mode,
            threshold,
            max_promotions,
            None,
            true,
        );
    }
    let (candidates, preselection) = crate::tool_advisor::preselect_candidates(
        input.candidates,
        &input.context,
        capability_limit.min(crate::tool_advisor::MAX_CANDIDATES),
    );
    input.candidates = candidates;
    tracing::debug!(
        scope = "tool_search",
        eligible = preselection.eligible_deferred,
        shortlisted = preselection.shortlisted,
        truncated = preselection.truncated,
        preselect_millis = preselection.elapsed_millis,
        "bounded decision candidate set"
    );
    use futures_util::FutureExt;
    let result = std::panic::AssertUnwindSafe(
        crate::tool_advisor::decision_adapter::rank_with_engine(&engine, &input, timeout),
    )
    .catch_unwind()
    .await;
    let result = match result {
        Ok(Ok(result)) => result,
        Ok(Err(_)) | Err(_) => {
            tracing::debug!(
                scope = "tool_search",
                "decision failed; using deterministic discovery"
            );
            return crate::tool_advisor::project_discovery_from_prediction(
                current,
                deferred_allowed,
                mode,
                threshold,
                max_promotions,
                None,
                true,
            );
        }
    };
    tracing::debug!(
        scope = "tool_search",
        backend = %result.provenance.backend,
        model = ?result.provenance.model,
        runtime_version = ?result.provenance.runtime_version,
        latency_micros = result.provenance.latency_micros,
        "decision backend returned discovery ranking"
    );
    crate::tool_advisor::project_discovery_from_prediction(
        current,
        deferred_allowed,
        mode,
        threshold,
        max_promotions,
        Some(result.prediction),
        false,
    )
}

/// Tool for searching available tools by query.
///
/// This enables on-demand tool discovery - the LLM can search for tools
/// based on the current context, and only relevant tools need to be
/// sent to the LLM.
fn concise_listing_description(description: &str) -> String {
    const MAX_CHARS: usize = 160;
    let one_line = description.lines().next().unwrap_or("").trim();
    if one_line.chars().count() <= MAX_CHARS {
        one_line.to_string()
    } else {
        let mut short: String = one_line.chars().take(MAX_CHARS - 3).collect();
        short.push_str("...");
        short
    }
}

#[derive(Clone)]
pub struct ToolSearchTool {
    catalog: Arc<ToolCatalog>,
    available_tools: Option<Vec<String>>,
    decision_engine: Arc<dyn codegg_core::decision::DecisionEngine>,
    decision_timeout: std::time::Duration,
    advisor_mode: AdvisorMode,
    advisor_threshold: f64,
    advisor_max_promotions: usize,
    #[cfg(test)]
    test_advisor: Option<Arc<dyn crate::tool_advisor::ToolAdvisor>>,
}

impl ToolSearchTool {
    /// Create a new ToolSearchTool with the given catalog.
    pub fn new(catalog: Arc<ToolCatalog>) -> Self {
        Self {
            catalog,
            available_tools: None,
            decision_engine: Arc::new(codegg_core::decision::NoopDecisionEngine),
            decision_timeout: std::time::Duration::from_millis(25),
            advisor_mode: AdvisorMode::Off,
            advisor_threshold: 0.5,
            advisor_max_promotions: 2,
            #[cfg(test)]
            test_advisor: None,
        }
    }

    /// Set the list of tool names that are currently available (after filtering).
    /// When set, search results are restricted to these tools.
    pub fn set_available_tools(&mut self, tools: Vec<String>) {
        self.available_tools = Some(tools);
    }

    /// Configure the optional advisory projection. The caller is responsible
    /// for constructing the advisor only after the normal policy surface is
    /// known; this method never changes that surface itself.
    pub fn set_decision_engine(
        &mut self,
        engine: Arc<dyn codegg_core::decision::DecisionEngine>,
        mode: AdvisorMode,
        timeout: std::time::Duration,
    ) {
        self.decision_engine = engine;
        self.advisor_mode = mode;
        self.decision_timeout = timeout;
    }

    #[cfg(test)]
    pub fn set_advisor(
        &mut self,
        advisor: Arc<dyn crate::tool_advisor::ToolAdvisor>,
        mode: AdvisorMode,
    ) {
        self.test_advisor = Some(advisor);
        self.advisor_mode = mode;
    }

    pub fn set_advisor_policy(&mut self, threshold: f64, max_promotions: usize) {
        self.advisor_threshold = threshold.clamp(0.0, 1.0);
        self.advisor_max_promotions = max_promotions.min(4);
    }

    fn policy_allows(&self, metadata: &crate::tool::catalog::ToolMetadata) -> bool {
        if crate::tool::disclosure::is_hidden(&metadata.name) {
            return false;
        }
        self.available_tools
            .as_ref()
            .map(|available| available.iter().any(|name| name == &metadata.name))
            .unwrap_or(true)
    }

    /// Deferred tools the current policy allows, grouped by task (F15).
    ///
    /// Names only — no schemas — so the broad page stays smaller than the
    /// full census. Derived from the catalog's deferred set through the
    /// same policy filter as discovery, bucketed by [`deferred_task_group`].
    /// Groups are emitted in a fixed order with sorted names; empty groups
    /// are omitted.
    fn deferred_by_task(&self) -> serde_json::Value {
        const GROUP_ORDER: &[&str] = &[
            "validation",
            "planning",
            "search-evidence",
            "shell-process",
            "memory-mcp",
            "specialist",
        ];
        let mut grouped: std::collections::BTreeMap<&str, Vec<String>> =
            std::collections::BTreeMap::new();
        for metadata in self.catalog.deferred_tools() {
            if !self.policy_allows(&metadata) {
                continue;
            }
            grouped
                .entry(deferred_task_group(&metadata.name))
                .or_default()
                .push(metadata.name);
        }
        let mut ordered = serde_json::Map::new();
        for group in GROUP_ORDER {
            if let Some(mut names) = grouped.remove(group) {
                names.sort();
                names.dedup();
                if !names.is_empty() {
                    ordered.insert((*group).to_string(), serde_json::json!(names));
                }
            }
        }
        serde_json::Value::Object(ordered)
    }
}

/// Task group for one deferred tool name (F15).
///
/// One-line discovery buckets so an agent that never paged still learns
/// that `config_preflight`, `security_search`, and the other deferred tools
/// exist. Unmapped (including future) names fall into `specialist` rather
/// than vanishing.
fn deferred_task_group(name: &str) -> &'static str {
    match name {
        "config_preflight"
        | "text_inspect"
        | "identifier_inspect"
        | "structured_data_compare"
        | "text_fingerprint"
        | "math_eval"
        | "unit_convert"
        | "security"
        | "lsp_preview_apply" => "validation",
        "skill_proposal" | "review" | "commit" | "replace" | "image" => "planning",
        "research" | "research_search" | "repo_fetch" | "repo_map" | "security_search"
        | "batch_fetch" | "evidence_bundle" | "git_query" => "search-evidence",
        "terminal" | "python_script" | "tool_program" => "shell-process",
        "memory_search"
        | "memory_get"
        | "mcp_resource_search"
        | "mcp_resource_read"
        | "extension_search"
        | "extension_install_request" => "memory-mcp",
        _ => "specialist",
    }
}

/// Pagination hint appended when more matches remain (F7).
///
/// Names the exact next offset so an agent that would otherwise stop at
/// the first page learns to page without already knowing `offset`.
fn page_hint(remaining: usize, next_offset: usize) -> String {
    format!("{remaining} more match; call with offset={next_offset}")
}

/// F5: independent relevance threshold for `tool_search::execute`.
/// Mirrors `catalog::keyword_score`: single-term queries pass on any match;
/// multi-term queries need >=2 matched terms, an exact-phrase hit, or a
/// strong hit (score >= 8). `foobar_nonexistent_tool_xyz` (4 terms, one
/// generic `tool` hit, even a name hit scoring 4) fails and falls to
/// `no_results`.
fn meets_search_threshold(
    _query: &str,
    terms: &[String],
    candidates: &[crate::tool::catalog::ToolMetadata],
) -> bool {
    if terms.len() <= 1 {
        return true;
    }
    let phrase = terms.join(" ");
    for tool in candidates {
        let name_terms = crate::tool::catalog::tokenize(&tool.name);
        let desc_terms = crate::tool::catalog::tokenize(&tool.description);
        if tool.name.to_lowercase().contains(&phrase)
            || tool.description.to_lowercase().contains(&phrase)
        {
            return true;
        }
        let mut matched = 0;
        let mut score = 0;
        for term in terms {
            let name_match = name_terms.iter().any(|c| c == term || c.starts_with(term));
            let desc_match = desc_terms.iter().any(|c| c == term || c.starts_with(term));
            if name_match || desc_match {
                matched += 1;
                score += if name_match { 4 } else { 1 };
            }
        }
        if matched >= 2 || score >= 8 {
            return true;
        }
    }
    false
}

#[async_trait]
impl Tool for ToolSearchTool {
    fn remote_class(&self) -> crate::tool::RemoteToolClass {
        crate::tool::RemoteToolClass::CoordinatorOnly
    }

    fn name(&self) -> &str {
        "tool_search"
    }

    fn description(&self) -> &str {
        "Search for available tools by name or description. \
         Searches multiple words by relevance and returns compact authorized tool names. \
         Use query='' to list tools in bounded pages, then request one exact schema by name. \
         Paged results carry a hint with the next offset; an empty query also lists deferred tools grouped by task. \
         Curated bundles: file ops read/write/edit/apply_patch; validation validate_json/validate_toml/config_preflight; search websearch/repo_search; shell bash/test/python_script."
    }

    fn set_available_tools(&mut self, tools: Vec<String>) {
        self.available_tools = Some(tools);
    }

    fn parameters(&self) -> serde_json::Value {
        json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Search query to find relevant tools (searches name and description). Optional when name plus detail=schema is supplied for an exact lookup; otherwise required (use query='' to browse)."
                },
                "name": {
                    "type": "string",
                    "description": "Optional exact canonical tool name to describe"
                },
                "detail": {
                    "type": "string",
                    "enum": ["summary", "schema"],
                    "description": "Use schema only after selecting one exact tool; broad searches stay compact"
                }
                ,"offset": {
                    "type": "integer",
                    "minimum": 0,
                    "description": "Zero-based result offset; use with limit to page through authorized tools"
                },
                "limit": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": 50,
                    "description": "Maximum compact descriptors to return (default 10, maximum 50)"
                }
            },
            "required": []
        })
    }

    fn category(&self) -> ToolCategory {
        ToolCategory::ReadOnly
    }

    async fn execute(&self, input: serde_json::Value) -> Result<String, ToolError> {
        let exact_name = input["name"]
            .as_str()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(ToOwned::to_owned);
        // `query` is optional for an exact `name` + `detail=schema` lookup
        // (agents asking "give me this tool's schema" should not have to
        // invent a throwaway query string); every other call still needs
        // a query, with `""` browsing the authorized set.
        let query = match input["query"].as_str() {
            Some(query) => query.to_string(),
            None if exact_name.is_some() => String::new(),
            None => {
                return Err(ToolError::Execution(
                    "query required (or supply name plus detail=schema for an exact lookup)".into(),
                ));
            }
        };
        let query = query.as_str();
        let detail = input["detail"].as_str().unwrap_or("summary");
        let offset = input
            .get("offset")
            .and_then(crate::tool::util::json_usize)
            .unwrap_or(0);
        let limit = input
            .get("limit")
            .and_then(crate::tool::util::json_usize)
            .unwrap_or(MAX_SEARCH_RESULTS)
            .clamp(1, MAX_SEARCH_PAGE);
        if query.len() > MAX_QUERY_BYTES {
            return Err(ToolError::Execution(format!(
                "query exceeds maximum size of {MAX_QUERY_BYTES} bytes"
            )));
        }
        if !matches!(detail, "summary" | "schema") {
            return Err(ToolError::Execution(
                "detail must be either 'summary' or 'schema'".into(),
            ));
        }

        let results = match &exact_name {
            Some(name) => self.catalog.get(name.as_str()).into_iter().collect(),
            None if query.trim().is_empty() => self.catalog.list(),
            None => self.catalog.search(query),
        };

        // Policy filtering first: only tools the current agent/session
        // policy allows are discoverable. When no allow-list is installed
        // (direct unit construction), still exclude hidden/internal tools.
        let filtered: Vec<crate::tool::catalog::ToolMetadata> = results
            .into_iter()
            .filter(|metadata| self.policy_allows(metadata))
            .collect();

        // F5: independent relevance gate — even if the catalog returned hits,
        // a multi-term query with no tool matching >=2 terms (and no exact
        // phrase) is nonsense like `foobar_nonexistent_tool_xyz` and must
        // fall to `no_results` instead of 10 low-relevance hits.
        let thresholded: Vec<crate::tool::catalog::ToolMetadata> =
            if exact_name.is_none() && !query.trim().is_empty() && !filtered.is_empty() {
                let terms = crate::tool::catalog::tokenize(query);
                if terms.len() > 1 && !meets_search_threshold(query, &terms, &filtered) {
                    Vec::new()
                } else {
                    filtered
                }
            } else {
                filtered
            };

        if thresholded.is_empty() && self.advisor_mode != AdvisorMode::Promote {
            // R20: math/calc/units queries without a registered math tool
            // still get an actionable fallback instead of a bare no_results.
            let lower = query.to_lowercase();
            let looks_like_math = ["math", "calc", "calcul", "arith", "unit", "constant"]
                .iter()
                .any(|token| lower.contains(token));
            let suggestion = if looks_like_math {
                "No dedicated math tool matched. Use python_script with {\"mode\": \"analyze\", \"code\": \"print(2+2*2)\"} \
                 for arithmetic, or discover the deferred math_eval / unit_convert tools via query='math' \
                 (e.g. tool_search {\"query\": \"math eval units\"}). Example: python_script analyze 'print((100/7))'."
            } else {
                "Try a shorter task phrase, or query='' with offset/limit to browse authorized tools. Curated bundles: file ops read/write/edit/apply_patch; validation validate_json/validate_toml/config_preflight; search websearch/repo_search; shell bash/test/python_script."
            };
            return Ok(json!({
                "status": "no_results",
                "query": query,
                "name": exact_name,
                "suggestion": suggestion,
                // F5: bundle hints so nonsense queries still teach discovery.
                "bundles": [
                    "file ops: read/write/edit/apply_patch",
                    "validation: validate_json/validate_toml/config_preflight",
                    "search: websearch/repo_search",
                    "shell: bash/test/python_script"
                ],
                "tools": []
            })
            .to_string());
        }
        let filtered = thresholded;

        if exact_name.is_none() && query.trim().is_empty() {
            let total_matches = filtered.len();
            let tools: Vec<_> = filtered
                .into_iter()
                .skip(offset)
                .take(limit)
                .map(|metadata| {
                    json!({
                        "canonical_name": metadata.name,
                        "name": metadata.name,
                        "description": concise_listing_description(&metadata.description),
                        "defer_load": metadata.defer_load,
                        "schema_available": true,
                        "category": metadata.category,
                        "disclosure": metadata.disclosure
                    })
                })
                .collect();
            let count = tools.len();
            let next_offset = (offset + count < total_matches).then_some(offset + count);
            let mut value = json!({
                "status": "success",
                "query": query,
                "offset": offset,
                "limit": limit,
                "count": count,
                "total_matches": total_matches,
                "next_offset": next_offset,
                "tools": tools
            });
            // F7: name the exact next offset while matches remain. F15:
            // every empty-query page also lists the policy-allowed
            // deferred tools grouped by task (names only, no schemas).
            if let Some(next) = next_offset {
                let remaining = total_matches - (offset + count);
                value["hint"] = json!(page_hint(remaining, next));
            }
            value["deferred_by_task"] = self.deferred_by_task();
            return Ok(value.to_string());
        }

        if exact_name.is_some() && detail == "schema" {
            // Exact expansion is intentionally policy-gated by the same
            // allow-list and hidden-tool filter as broad discovery. The
            // catalog is live, so the schema is the current registration,
            // not a stale request-time snapshot.
            let metadata = &filtered[0];
            let risk =
                crate::tool::risk::classify_tool_risk(&metadata.name, &serde_json::json!({}));
            let tool = json!({
                "canonical_name": metadata.name,
                "name": metadata.name,
                "description": metadata.description,
                "parameters": metadata.parameters,
                "defer_load": metadata.defer_load,
                "category": metadata.category,
                "risk": format!("{risk:?}"),
                "disclosure": metadata.disclosure,
                "schema_truncated": false
            });
            return Ok(json!({
                "status": "success",
                "query": query,
                "name": metadata.name,
                "detail": "schema",
                "count": 1,
                "total_matches": 1,
                "tools": [tool]
            })
            .to_string());
        }

        // Cap the current shortlist before advice so reranking cannot expand
        // the normal discovery result set. Promotion gets a separate,
        // policy-filtered deferred universe below.
        let total_matches = filtered.len();
        let page_limit = limit.min(MAX_SEARCH_RESULTS);
        let current: Vec<_> = filtered.into_iter().skip(offset).take(page_limit).collect();
        let deferred_allowed: Vec<_> = if self.advisor_mode == AdvisorMode::Promote {
            self.catalog
                .deferred_tools()
                .into_iter()
                .filter(|metadata| self.policy_allows(metadata))
                .collect()
        } else {
            Vec::new()
        };
        let candidates = current
            .iter()
            .chain(deferred_allowed.iter())
            .map(ToolAdvisorCandidate::from_metadata)
            .collect();
        let input = ToolAdvisorInput {
            case_id: "tool-search".to_string(),
            context: query.to_string(),
            candidates,
            surface_fingerprint: format!("query:{}", query),
        };
        #[cfg(test)]
        let projection = if let Some(advisor) = &self.test_advisor {
            crate::tool_advisor::project_discovery(
                &current,
                &deferred_allowed,
                &input,
                advisor.as_ref(),
                self.advisor_mode,
                self.advisor_threshold,
                self.advisor_max_promotions,
            )
        } else {
            project_discovery_with_engine(
                Arc::clone(&self.decision_engine),
                &current,
                &deferred_allowed,
                input,
                self.advisor_mode,
                self.advisor_threshold,
                self.advisor_max_promotions,
                self.decision_timeout,
            )
            .await
        };
        #[cfg(not(test))]
        let projection = project_discovery_with_engine(
            Arc::clone(&self.decision_engine),
            &current,
            &deferred_allowed,
            input,
            self.advisor_mode,
            self.advisor_threshold,
            self.advisor_max_promotions,
            self.decision_timeout,
        )
        .await;
        let total_matches = total_matches + projection.promoted.len();
        let tools: Vec<serde_json::Value> = projection
            .ordered
            .into_iter()
            .map(|metadata| {
                // Selection metadata only: canonical name, purpose,
                // category/risk/disclosure for correct choice among related
                // research/evidence tools. No backend config, endpoints,
                // credentials, reasoning, or plugin internals are returned.
                let risk =
                    crate::tool::risk::classify_tool_risk(&metadata.name, &serde_json::json!({}));
                json!({
                    "canonical_name": metadata.name,
                    "name": metadata.name,
                    "description": concise_listing_description(&metadata.description),
                    "defer_load": metadata.defer_load,
                    "schema_available": true,
                    "category": metadata.category,
                    "risk": format!("{risk:?}"),
                    "disclosure": metadata.disclosure
                })
            })
            .collect();

        // F7: echo the paging window and name the next offset while matches
        // remain, mirroring the empty-query page.
        let count = tools.len();
        let next_offset = (offset + count < total_matches).then_some(offset + count);
        let mut value = json!({
            "status": "success",
            "query": query,
            "offset": offset,
            "limit": limit,
            "count": count,
            "total_matches": total_matches,
            "next_offset": next_offset,
            "advisor": {
                "mode": format!("{:?}", self.advisor_mode).to_lowercase(),
                "promoted": projection.promoted,
                "abstained": projection.abstained,
                "fallback": projection.fallback,
            },
            "tools": tools
        });
        if let Some(next) = next_offset {
            let remaining = total_matches - (offset + count);
            value["hint"] = json!(page_hint(remaining, next));
        }
        Ok(value.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool_advisor::{ToolAdvisor, ToolAdvisorInput};
    use async_trait::async_trait;

    struct MockTool {
        name: &'static str,
        hidden: bool,
        deferred: bool,
    }

    #[async_trait]
    impl Tool for MockTool {
        fn remote_class(&self) -> crate::tool::RemoteToolClass {
            crate::tool::RemoteToolClass::CoordinatorOnly
        }
        fn name(&self) -> &str {
            self.name
        }

        fn description(&self) -> &str {
            "A deliberately large semantic tool for deterministic discovery tests"
        }

        fn parameters(&self) -> serde_json::Value {
            json!({
                "type": "object",
                "properties": {
                    "operation": {"type": "string", "enum": ["status", "diff", "log"]},
                    "content": {"type": "string"}
                },
                "required": ["operation"]
            })
        }

        async fn execute(&self, _input: serde_json::Value) -> Result<String, ToolError> {
            Ok(String::new())
        }

        fn expose_in_definitions(&self) -> bool {
            !self.hidden
        }

        fn defer_loading(&self) -> bool {
            self.deferred
        }
    }

    struct FixedSearchAdvisor;

    impl ToolAdvisor for FixedSearchAdvisor {
        fn score(
            &self,
            input: &ToolAdvisorInput,
        ) -> anyhow::Result<crate::tool_advisor::ToolAdvisorPrediction> {
            let mut ranked = input
                .candidates
                .iter()
                .map(|candidate| crate::tool_advisor::RankedCandidate {
                    name: candidate.name.clone(),
                    score: if candidate.name == "git_diff" {
                        0.9
                    } else if candidate.name == "git_deferred" {
                        0.8
                    } else {
                        0.1
                    },
                })
                .collect::<Vec<_>>();
            ranked.sort_by(|left, right| {
                right
                    .score
                    .partial_cmp(&left.score)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            Ok(crate::tool_advisor::ToolAdvisorPrediction {
                schema_version: crate::tool_advisor::PREDICTION_SCHEMA_VERSION,
                case_id: input.case_id.clone(),
                ranked,
                abstain_probability: Some(0.1),
                mode: "test".into(),
            })
        }
    }

    fn test_search() -> ToolSearchTool {
        let mut catalog = ToolCatalog::new();
        catalog.register(&MockTool {
            name: "git_query",
            hidden: false,
            deferred: false,
        });
        catalog.register(&MockTool {
            name: "git_diff",
            hidden: false,
            deferred: false,
        });
        catalog.register(&MockTool {
            name: "git_deferred",
            hidden: false,
            deferred: true,
        });
        catalog.register(&MockTool {
            name: "git_read",
            hidden: true,
            deferred: false,
        });
        let mut search = ToolSearchTool::new(Arc::new(catalog));
        search.set_available_tools(vec![
            "git_query".to_string(),
            "git_diff".to_string(),
            "git_deferred".to_string(),
            "git_read".to_string(),
        ]);
        search
    }

    #[tokio::test]
    async fn broad_search_is_compact_and_schema_expansion_is_exact() {
        let search = test_search();

        let broad = search
            .execute(json!({"query": "git"}))
            .await
            .expect("broad search");
        let broad: serde_json::Value = serde_json::from_str(&broad).expect("json");
        let result = &broad["tools"][0];
        assert!(result.get("schema_available").is_some());
        assert!(result.get("parameters").is_none());

        let expanded = search
            .execute(json!({"query": "git", "name": "git_query", "detail": "schema"}))
            .await
            .expect("schema expansion");
        let expanded: serde_json::Value = serde_json::from_str(&expanded).expect("json");
        assert_eq!(expanded["count"], 1);
        assert!(expanded["tools"][0].get("parameters").is_some());
        assert_eq!(expanded["tools"][0]["name"], "git_query");
    }

    #[tokio::test]
    async fn hidden_and_denied_tools_cannot_be_described() {
        let search = test_search();
        let hidden = search
            .execute(json!({
                "query": "internal",
                "name": "git_read",
                "detail": "schema"
            }))
            .await
            .expect("hidden search");
        let hidden: serde_json::Value = serde_json::from_str(&hidden).expect("json");
        assert_eq!(hidden["status"], "no_results");

        let mut search = test_search();
        search.set_available_tools(vec!["some_other_tool".to_string()]);
        let denied = search
            .execute(json!({"query": "git", "name": "git_query", "detail": "schema"}))
            .await
            .expect("denied search");
        let denied: serde_json::Value = serde_json::from_str(&denied).expect("json");
        assert_eq!(denied["status"], "no_results");
    }

    #[tokio::test]
    async fn empty_query_lists_only_allowed_tools_in_bounded_pages() {
        let search = test_search();
        let first = search
            .execute(json!({"query": "", "limit": 2}))
            .await
            .expect("first page");
        let first: serde_json::Value = serde_json::from_str(&first).expect("json");
        assert_eq!(first["count"], 2);
        assert_eq!(first["total_matches"], 3);
        assert_eq!(first["next_offset"], 2);
        assert!(first["tools"]
            .as_array()
            .unwrap()
            .iter()
            .all(|tool| tool["name"] != "git_read"));

        let next = search
            .execute(json!({"query": "", "offset": 2, "limit": 50}))
            .await
            .expect("last page");
        let next: serde_json::Value = serde_json::from_str(&next).expect("json");
        assert_eq!(next["count"], 1);
        assert!(next["next_offset"].is_null());
    }

    /// F7: a partial empty-query page names the exact next offset so an
    /// agent that would otherwise stop learns to page.
    #[tokio::test]
    async fn empty_query_page_carries_paging_hint() {
        let search = test_search();
        let first = search
            .execute(json!({"query": "", "limit": 2}))
            .await
            .expect("first page");
        let first: serde_json::Value = serde_json::from_str(&first).expect("json");
        assert_eq!(first["hint"], "1 more match; call with offset=2");

        let last = search
            .execute(json!({"query": "", "offset": 2, "limit": 50}))
            .await
            .expect("last page");
        let last: serde_json::Value = serde_json::from_str(&last).expect("json");
        assert!(last.get("hint").is_none());
        assert!(last["next_offset"].is_null());
    }

    /// F15: every empty-query page lists the policy-allowed deferred tools
    /// grouped by task as names only — no schemas, no hidden tools.
    #[tokio::test]
    async fn empty_query_page_lists_deferred_tools_grouped_by_task() {
        let search = test_search();
        let out = search
            .execute(json!({"query": "", "limit": 50}))
            .await
            .expect("empty query");
        let out: serde_json::Value = serde_json::from_str(&out).expect("json");
        let groups = out.get("deferred_by_task").expect("deferred task groups");
        assert_eq!(groups["specialist"], json!(["git_deferred"]));
        let rendered = serde_json::to_string(groups).expect("groups serialize");
        assert!(
            !rendered.contains("parameters"),
            "deferred groups must stay names-only, got: {rendered}"
        );
        assert!(
            !rendered.contains("git_read"),
            "hidden tools must never appear in deferred groups, got: {rendered}"
        );
    }

    /// F7: keyword searches echo the paging window and hint at the next
    /// offset, mirroring the empty-query page.
    #[tokio::test]
    async fn keyword_search_echoes_paging_window_with_hint() {
        let search = test_search();
        let out = search
            .execute(json!({"query": "git", "limit": 1}))
            .await
            .expect("keyword search");
        let out: serde_json::Value = serde_json::from_str(&out).expect("json");
        assert_eq!(out["offset"], 0);
        assert_eq!(out["limit"], 1);
        assert_eq!(out["count"], 1);
        assert_eq!(out["total_matches"], 3);
        assert_eq!(out["next_offset"], 1);
        assert_eq!(out["hint"], "2 more match; call with offset=1");
    }

    #[tokio::test]
    async fn rerank_is_opt_in_and_promotion_is_bounded_to_allowed_deferred_tools() {
        let mut search = test_search();
        let baseline = search
            .execute(json!({"query": "git"}))
            .await
            .expect("baseline search");
        let baseline: serde_json::Value = serde_json::from_str(&baseline).expect("baseline json");
        assert_eq!(baseline["advisor"]["mode"], "off");

        search.set_advisor(Arc::new(FixedSearchAdvisor), AdvisorMode::Rerank);
        let reranked = search
            .execute(json!({"query": "git"}))
            .await
            .expect("reranked search");
        let reranked: serde_json::Value = serde_json::from_str(&reranked).expect("reranked json");
        assert_eq!(reranked["tools"][0]["name"], "git_diff");
        assert_eq!(reranked["count"], baseline["count"]);

        search.set_advisor(Arc::new(FixedSearchAdvisor), AdvisorMode::Promote);
        search.set_advisor_policy(0.7, 1);
        let promoted = search
            .execute(json!({"query": "unmatched"}))
            .await
            .expect("promoted search");
        let promoted: serde_json::Value = serde_json::from_str(&promoted).expect("promoted json");
        assert_eq!(promoted["count"], 1);
        assert_eq!(promoted["tools"][0]["name"], "git_deferred");
        assert_eq!(promoted["advisor"]["promoted"][0], "git_deferred");
    }

    #[test]
    fn schema_census_records_large_surface_and_compact_selection() {
        let registry = crate::tool::ToolRegistry::with_defaults();
        for name in ["git", "git_query", "lsp", "task", "work_order"] {
            if let Some(metadata) = registry.catalog().get(name) {
                let bytes = serde_json::to_vec(&json!({
                    "description": metadata.description,
                    "parameters": metadata.parameters,
                }))
                .expect("schema census serialization")
                .len();
                eprintln!("m003 schema census {name}: {bytes} bytes");
            }
        }

        let broad_bytes = registry
            .catalog()
            .search("lsp")
            .into_iter()
            .take(MAX_SEARCH_RESULTS)
            .map(|metadata| {
                serde_json::to_vec(&json!({
                    "name": metadata.name,
                    "description": metadata.description,
                    "category": metadata.category,
                    "disclosure": metadata.disclosure,
                    "schema_available": true,
                }))
                .expect("compact census serialization")
                .len()
            })
            .sum::<usize>();
        let full_bytes = registry
            .catalog()
            .search("lsp")
            .into_iter()
            .take(MAX_SEARCH_RESULTS)
            .map(|metadata| {
                serde_json::to_vec(&json!({
                    "name": metadata.name,
                    "description": metadata.description,
                    "parameters": metadata.parameters,
                    "category": metadata.category,
                    "disclosure": metadata.disclosure,
                }))
                .expect("full census serialization")
                .len()
            })
            .sum::<usize>();
        assert!(broad_bytes < full_bytes);
        eprintln!(
            "m003 broad lsp search: {full_bytes} -> {broad_bytes} bytes ({}% reduction)",
            100usize.saturating_sub(broad_bytes.saturating_mul(100) / full_bytes.max(1))
        );
    }

    #[test]
    fn description_names_curated_bundles() {
        let catalog = ToolCatalog::new();
        let search = ToolSearchTool::new(Arc::new(catalog));
        assert!(search.description().contains("Curated bundles"));
        assert!(search.description().contains("read/write/edit/apply_patch"));
    }

    #[tokio::test]
    async fn math_query_without_match_suggests_python_fallback() {
        let catalog = ToolCatalog::new();
        let search = ToolSearchTool::new(Arc::new(catalog));
        let out = search
            .execute(json!({"query": "math calculator units"}))
            .await
            .expect("math fallback search");
        let value: serde_json::Value = serde_json::from_str(&out).expect("json");
        assert_eq!(value["status"], "no_results");
        let suggestion = value["suggestion"].as_str().unwrap_or_default();
        assert!(suggestion.contains("python_script"));
        assert!(suggestion.contains("math_eval"));
    }

    #[tokio::test]
    async fn nonsense_query_returns_no_results_with_bundle_hints() {
        // F5: `foobar_nonexistent_tool_xyz` must threshold to no_results
        // with suggestion + bundle hints, capped at MAX 10.
        let search = test_search();
        let out = search
            .execute(json!({"query": "foobar_nonexistent_tool_xyz"}))
            .await
            .expect("nonsense search");
        let value: serde_json::Value = serde_json::from_str(&out).expect("json");
        assert_eq!(
            value["status"], "no_results",
            "nonsense query must return no_results, got: {value}"
        );
        let suggestion = value["suggestion"].as_str().unwrap_or_default();
        assert!(
            !suggestion.is_empty(),
            "no_results must carry a suggestion, got: {value}"
        );
        let bundles = value["bundles"].as_array().expect("bundles present");
        assert!(
            !bundles.is_empty(),
            "no_results must carry bundle hints, got: {value}"
        );
        assert!(
            value["tools"].as_array().unwrap().is_empty(),
            "no_results must carry no tools"
        );
    }
}
