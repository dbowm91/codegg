//! Per-turn request preparation: policy, routing, and tool definitions.
//!
//! Physical decomposition of [`super::r#loop`]: agent/model-profile
//! application, automatic model routing, research-hint injection, context
//! frame assembly, persisted-todo loading, and model-facing tool-definition
//! assembly. Broker, permission, and disclosure authority are unchanged.

use super::r#loop::AgentLoop;
use super::tool_inspect::{compute_model_flags, filter_tools_for_model, mcp_tool_surface_revision};
use crate::bus::events::AppEvent;
use crate::provider::wire::ReasoningControl;
use crate::provider::{ChatRequest, ContentPart, Message};

fn project_initial_tool_palette(
    mode: crate::agent::policy::ToolExposureMode,
    contextual_immediate: &std::collections::BTreeSet<String>,
    definitions: Vec<crate::provider::ToolDefinition>,
) -> Vec<crate::provider::ToolDefinition> {
    definitions
        .into_iter()
        .map(|mut definition| {
            let initially_advertised = contextual_immediate.contains(&definition.name)
                || match mode {
                    crate::agent::policy::ToolExposureMode::Full => true,
                    crate::agent::policy::ToolExposureMode::Curated => {
                        crate::tool::disclosure::CURATED_PALETTE.contains(&definition.name.as_str())
                    }
                    crate::agent::policy::ToolExposureMode::MinimalWithDiscovery => {
                        crate::tool::disclosure::MINIMAL_PALETTE.contains(&definition.name.as_str())
                    }
                };
            if !initially_advertised {
                definition.defer_loading = Some(true);
            }
            definition
        })
        .collect()
}

fn strip_unsupported_defer_flags(
    definitions: Vec<crate::provider::ToolDefinition>,
) -> Vec<crate::provider::ToolDefinition> {
    definitions
        .into_iter()
        .map(|mut definition| {
            definition.defer_loading = None;
            definition
        })
        .collect()
}

fn discovery_metadata_for_surface(
    surface: &crate::agent::tool_surface::ResolvedToolSurface,
    catalog: &crate::tool::catalog::ToolCatalog,
    deferred_names: &std::collections::BTreeSet<String>,
) -> Vec<crate::tool::catalog::ToolMetadata> {
    surface
        .tools
        .iter()
        .filter(|tool| !crate::tool::disclosure::is_hidden(&tool.canonical_name))
        .map(|tool| {
            let description = tool
                .definition
                .description
                .chars()
                .take(1024)
                .collect::<String>();
            let parameters = if tool.backend == crate::tool::ToolBackendKind::Mcp {
                crate::mcp::protocol::bounded_schema(tool.definition.parameters.clone())
            } else {
                tool.definition.parameters.clone()
            };
            let category = match tool.category {
                crate::tool::ToolCategory::ReadOnly => "ReadOnly",
                crate::tool::ToolCategory::SafeMutating => "SafeMutating",
                crate::tool::ToolCategory::Mutating => "Mutating",
                crate::tool::ToolCategory::ShellExec => "ShellExec",
            };
            let native_metadata = catalog.get(&tool.canonical_name);
            let deferred = deferred_names.contains(&tool.canonical_name);
            let disclosure = if tool.backend == crate::tool::ToolBackendKind::Mcp {
                if deferred {
                    "deferred"
                } else {
                    "core"
                }
            } else {
                crate::tool::disclosure::disclosure_for(&tool.canonical_name).as_str()
            };
            crate::tool::catalog::ToolMetadata {
                name: tool.canonical_name.clone(),
                description: if description.is_empty() {
                    native_metadata
                        .as_ref()
                        .map(|metadata| metadata.description.chars().take(1024).collect())
                        .unwrap_or_default()
                } else {
                    description
                },
                parameters,
                defer_load: deferred,
                category: category.to_string(),
                disclosure: disclosure.to_string(),
            }
        })
        .collect()
}

fn canonical_for_definition<'a>(
    surface: &'a crate::agent::tool_surface::ResolvedToolSurface,
    wire_name: &'a str,
) -> &'a str {
    surface
        .wire_to_canonical
        .get(wire_name)
        .map(String::as_str)
        .unwrap_or(wire_name)
}

fn immediate_mandates(
    surface: &crate::agent::tool_surface::ResolvedToolSurface,
    always_loaded: &[String],
    promoted: &std::collections::BTreeSet<String>,
    agent_name: &str,
) -> std::collections::BTreeSet<String> {
    surface
        .tools
        .iter()
        .filter(|tool| {
            tool.required
                || always_loaded
                    .iter()
                    .any(|name| name == &tool.canonical_name || name == &tool.wire_name)
                || crate::tool::disclosure::immediate_for_agent(&tool.canonical_name, agent_name)
                || promoted.contains(&tool.canonical_name)
        })
        .map(|tool| tool.canonical_name.clone())
        .collect()
}

fn apply_initial_tool_limit(
    immediate: Vec<crate::provider::ToolDefinition>,
    deferred: &mut Vec<crate::provider::ToolDefinition>,
    max_initial: Option<usize>,
    mandatory: &std::collections::BTreeSet<String>,
    surface: &crate::agent::tool_surface::ResolvedToolSurface,
) -> Vec<crate::provider::ToolDefinition> {
    let Some(max_initial) = max_initial else {
        return immediate;
    };
    let required_count = immediate
        .iter()
        .filter(|definition| {
            mandatory.contains(canonical_for_definition(surface, &definition.name))
        })
        .count();
    let optional_budget = max_initial.saturating_sub(required_count);
    let mut optional_kept = 0;
    let mut kept = Vec::new();
    for mut definition in immediate {
        let required = mandatory.contains(canonical_for_definition(surface, &definition.name));
        if required || optional_kept < optional_budget {
            if !required {
                optional_kept += 1;
            }
            kept.push(definition);
        } else {
            definition.defer_loading = Some(true);
            deferred.push(definition);
        }
    }
    kept
}

fn contextual_tool_names(
    context_read_available: bool,
    active_goal: bool,
    active_work_plan: bool,
) -> std::collections::BTreeSet<String> {
    let mut tools = std::collections::BTreeSet::new();
    if context_read_available {
        tools.insert("context_read".to_string());
    }
    if active_goal {
        tools.extend([
            "goal_get".to_string(),
            "goal_update_progress".to_string(),
            "goal_request_completion".to_string(),
        ]);
    }
    if active_work_plan {
        tools.extend([
            "work_plan_get".to_string(),
            "work_plan_update_item".to_string(),
        ]);
    }
    tools
}

struct PreturnDecisionConfig<'a> {
    engine: &'a std::sync::Arc<dyn codegg_core::decision::DecisionEngine>,
    timeout: std::time::Duration,
    mode: crate::tool_advisor::AdvisorMode,
    threshold: f64,
    max_promotions: usize,
    schema_budget: usize,
    max_candidates: usize,
}

#[cfg(test)]
struct PreturnDisclosureConfig<'a> {
    advisor: &'a dyn crate::tool_advisor::ToolAdvisor,
    mode: crate::tool_advisor::AdvisorMode,
    threshold: f64,
    max_promotions: usize,
    schema_budget: usize,
    max_candidates: usize,
}

/// Project proactive disclosure over the final resolved surface. The return
/// value is canonical-name-only; the caller revalidates it against each wire
/// definition immediately before provider palette construction.
async fn project_preturn_decision(
    surface: &crate::agent::tool_surface::ResolvedToolSurface,
    deferred: &[crate::provider::ToolDefinition],
    context: &str,
    config: PreturnDecisionConfig<'_>,
) -> std::collections::BTreeSet<String> {
    if matches!(
        config.mode,
        crate::tool_advisor::AdvisorMode::Off | crate::tool_advisor::AdvisorMode::Rerank
    ) || context.is_empty()
        || (config.mode == crate::tool_advisor::AdvisorMode::Promote && config.max_promotions == 0)
    {
        return std::collections::BTreeSet::new();
    }
    if !matches!(
        config.engine.state(),
        codegg_core::decision::BackendState::Ready
    ) || !config.engine.capabilities().rank
    {
        tracing::debug!(
            scope = "preturn_disclosure",
            backend_state = ?config.engine.state(),
            "decision backend cannot rank; palette unchanged"
        );
        return std::collections::BTreeSet::new();
    }
    let deferred_names: std::collections::BTreeSet<String> = deferred
        .iter()
        .map(|definition| definition.name.clone())
        .collect();
    let eligible = crate::tool_advisor::candidates_from_deferred_surface(surface, &deferred_names);
    let backend_limit = config.engine.capabilities().max_candidates.max(1);
    let (candidates, preselection) = crate::tool_advisor::preselect_candidates(
        eligible,
        context,
        config
            .max_candidates
            .min(crate::tool_advisor::MAX_CANDIDATES)
            .min(backend_limit),
    );
    tracing::debug!(
        scope = "preturn_disclosure",
        eligible_deferred = preselection.eligible_deferred,
        shortlisted = preselection.shortlisted,
        truncated = preselection.truncated,
        preselect_millis = preselection.elapsed_millis,
        "projected deferred-first decision shortlist"
    );
    if candidates.is_empty() {
        return std::collections::BTreeSet::new();
    }
    let input = crate::tool_advisor::ToolAdvisorInput {
        case_id: "preturn-disclosure".into(),
        context: context.into(),
        candidates,
        surface_fingerprint: surface.fingerprint.clone(),
    };
    use futures_util::FutureExt;
    let result =
        std::panic::AssertUnwindSafe(crate::tool_advisor::decision_adapter::rank_with_engine(
            config.engine,
            &input,
            config.timeout,
        ))
        .catch_unwind()
        .await;
    let result = match result {
        Ok(Ok(result)) => result,
        Ok(Err(_)) | Err(_) => {
            tracing::debug!(
                scope = "preturn_disclosure",
                "decision scoring failed; palette unchanged"
            );
            return std::collections::BTreeSet::new();
        }
    };
    tracing::debug!(
        scope = "preturn_disclosure",
        backend = %result.provenance.backend,
        model = ?result.provenance.model,
        runtime_version = ?result.provenance.runtime_version,
        latency_micros = result.provenance.latency_micros,
        "decision backend returned advisor observation"
    );
    apply_preturn_prediction(
        surface,
        deferred,
        &result.prediction,
        config.mode,
        config.threshold,
        config.max_promotions,
        config.schema_budget,
    )
}

#[cfg(test)]
fn project_preturn_promotions(
    surface: &crate::agent::tool_surface::ResolvedToolSurface,
    deferred: &[crate::provider::ToolDefinition],
    context: &str,
    config: PreturnDisclosureConfig<'_>,
) -> std::collections::BTreeSet<String> {
    if matches!(
        config.mode,
        crate::tool_advisor::AdvisorMode::Off | crate::tool_advisor::AdvisorMode::Rerank
    ) || context.is_empty()
        || (config.mode == crate::tool_advisor::AdvisorMode::Promote && config.max_promotions == 0)
    {
        return std::collections::BTreeSet::new();
    }
    let deferred_names: std::collections::BTreeSet<String> = deferred
        .iter()
        .map(|definition| definition.name.clone())
        .collect();
    // Deferred-first shortlisting: build the full eligible deferred universe
    // from the resolved surface before applying any candidate limit, so a
    // relevant deferred tool past the first-N surface window still reaches
    // the advisor. Authority filtering stays upstream in `ResolvedToolSurface`;
    // required/never-reduce entries are excluded here and revalidated again
    // at promotion time.
    let eligible = crate::tool_advisor::candidates_from_deferred_surface(surface, &deferred_names);
    let (candidates, preselection) = crate::tool_advisor::preselect_candidates(
        eligible,
        context,
        config
            .max_candidates
            .min(crate::tool_advisor::MAX_CANDIDATES),
    );
    tracing::debug!(
        scope = "preturn_disclosure",
        eligible_deferred = preselection.eligible_deferred,
        shortlisted = preselection.shortlisted,
        truncated = preselection.truncated,
        preselect_millis = preselection.elapsed_millis,
        "projected deferred-first advisor shortlist"
    );
    if candidates.is_empty() {
        return std::collections::BTreeSet::new();
    }
    let input = crate::tool_advisor::ToolAdvisorInput {
        case_id: "preturn-disclosure".into(),
        context: context.into(),
        candidates,
        surface_fingerprint: surface.fingerprint.clone(),
    };
    let prediction = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        config.advisor.score(&input)
    })) {
        Ok(Ok(prediction)) => prediction,
        Ok(Err(_)) | Err(_) => {
            tracing::debug!(
                scope = "preturn_disclosure",
                "advisor scoring failed; palette unchanged"
            );
            return std::collections::BTreeSet::new();
        }
    };
    if prediction.abstain_probability.unwrap_or(0.0) >= 0.5 {
        tracing::debug!(scope = "preturn_disclosure", "advisor abstained");
        return std::collections::BTreeSet::new();
    }
    if config.mode == crate::tool_advisor::AdvisorMode::Observe {
        tracing::debug!(
            scope = "preturn_disclosure",
            predictions = prediction.ranked.len(),
            "recorded pre-turn advisor observation"
        );
        return std::collections::BTreeSet::new();
    }
    apply_preturn_prediction(
        surface,
        deferred,
        &prediction,
        config.mode,
        config.threshold,
        config.max_promotions,
        config.schema_budget,
    )
}

fn apply_preturn_prediction(
    surface: &crate::agent::tool_surface::ResolvedToolSurface,
    deferred: &[crate::provider::ToolDefinition],
    prediction: &crate::tool_advisor::ToolAdvisorPrediction,
    mode: crate::tool_advisor::AdvisorMode,
    threshold: f64,
    max_promotions: usize,
    schema_budget: usize,
) -> std::collections::BTreeSet<String> {
    if prediction.abstain_probability.unwrap_or(0.0) >= 0.5 {
        tracing::debug!(scope = "preturn_disclosure", "advisor abstained");
        return std::collections::BTreeSet::new();
    }
    if mode == crate::tool_advisor::AdvisorMode::Observe {
        tracing::debug!(
            scope = "preturn_disclosure",
            predictions = prediction.ranked.len(),
            "recorded pre-turn advisor observation"
        );
        return std::collections::BTreeSet::new();
    }
    let scores: std::collections::BTreeMap<_, _> = prediction
        .ranked
        .iter()
        .map(|candidate| (candidate.name.as_str(), candidate.score))
        .collect();
    let mut selected = std::collections::BTreeSet::new();
    let mut bytes = 0usize;
    let mut ranked = deferred
        .iter()
        .filter_map(|definition| {
            let canonical = surface
                .wire_to_canonical
                .get(&definition.name)
                .map(String::as_str)
                .unwrap_or(&definition.name);
            let eligible = surface.tools.iter().any(|tool| {
                tool.canonical_name == canonical && !tool.required && !tool.never_reduce
            });
            if !eligible {
                return None;
            }
            scores
                .get(canonical)
                .copied()
                .filter(|score| *score >= threshold)
                .map(|score| (canonical.to_string(), score, definition))
        })
        .collect::<Vec<_>>();
    ranked.sort_by(|left, right| {
        right
            .1
            .partial_cmp(&left.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.0.cmp(&right.0))
    });
    for (canonical, _, definition) in ranked {
        let definition_bytes = serde_json::to_vec(definition)
            .map(|bytes| bytes.len())
            .unwrap_or(0);
        if bytes.saturating_add(definition_bytes) > schema_budget {
            continue;
        }
        bytes = bytes.saturating_add(definition_bytes);
        selected.insert(canonical);
        if selected.len() >= max_promotions {
            break;
        }
    }
    tracing::debug!(
        scope = "preturn_disclosure",
        promoted = selected.len(),
        schema_bytes = bytes,
        "projected proactive advisor disclosure"
    );
    selected
}

impl AgentLoop {
    async fn current_advisor_context_v2(&self) -> String {
        let frame = self.build_context_frame().await;
        let mut work_plan_task: Option<String> = None;
        let mut work_plan_next_steps = Vec::new();
        if let Some(pool) = self.services.todo_pool.clone() {
            let store = codegg_core::work_plan::WorkPlanStore::new(pool);
            if let Ok(Some(plan)) = store.active_for_session(&self.session_id).await {
                if let Ok(items) = store.list_items(&plan.id).await {
                    work_plan_task = plan
                        .current_item_id
                        .as_ref()
                        .and_then(|id| items.iter().find(|item| &item.id == id))
                        .or_else(|| {
                            items.iter().find(|item| {
                                item.status == codegg_core::work_plan::WorkItemStatus::InProgress
                            })
                        })
                        .map(|item| item.description.clone());
                    work_plan_next_steps = items
                        .iter()
                        .filter(|item| {
                            matches!(
                                item.status,
                                codegg_core::work_plan::WorkItemStatus::Pending
                                    | codegg_core::work_plan::WorkItemStatus::Actionable
                            )
                        })
                        .take(2)
                        .map(|item| item.description.clone())
                        .collect();
                }
            }
        }
        crate::tool_advisor::context_v2::AdvisorContextV2::from_context_frame(
            self.current_user_prompt.as_deref(),
            self.original_user_prompt.as_deref(),
            &frame,
            work_plan_task.as_deref(),
            &work_plan_next_steps,
            None,
        )
        .serialize()
    }

    /// Observe-mode switch: default-off experimental config surface
    /// (`[tool_advisor.causal_frontier] mode = "off" | "observe"`).
    /// Config omission is behaviorally identical to current main. There is
    /// no active/promote mode.
    fn causal_frontier_mode(&self) -> crate::tool_advisor::causal_observe::CausalFrontierMode {
        crate::tool_advisor::causal_observe::CausalFrontierMode::parse(
            self.services
                .config
                .tool_advisor
                .as_ref()
                .and_then(|advisor| advisor.causal_frontier.as_ref())
                .and_then(|frontier| frontier.mode.as_deref()),
        )
    }

    /// Build the bounded host-owned causal state inputs for observe mode.
    ///
    /// Every fact comes from its canonical host source (see
    /// `crate::tool_advisor::causal_frontier` module docs). Two pilot facts
    /// are unavailable at preparation time and stay absent rather than
    /// guessed: failed-test evidence (no structured per-turn execution
    /// status here — ledger result strings are never parsed) and LSP
    /// preview availability (the turn-local `PreviewArtifactRegistry` is
    /// not held by the loop at preparation time). Absent facts can only
    /// abstain the frontier, never widen it.
    async fn causal_observe_inputs(
        &self,
    ) -> crate::tool_advisor::causal_frontier::CausalStateInputs {
        use crate::tool_advisor::causal_frontier::CausalStateInputs;
        let mut inputs = CausalStateInputs::default();
        let goal = if let Some(store) = self.services.goal_store.clone() {
            store
                .active_for_session(&self.session_id)
                .await
                .ok()
                .flatten()
        } else {
            None
        };
        inputs.apply_goal(goal.as_ref());
        if let Some(pool) = self.services.todo_pool.clone() {
            let store = codegg_core::work_plan::WorkPlanStore::new(pool);
            match store.active_for_session(&self.session_id).await {
                Ok(Some(plan)) => {
                    let items = store.list_items(&plan.id).await.unwrap_or_default();
                    inputs.apply_work_plan(Some(&plan), &items);
                }
                _ => inputs.apply_work_plan(None, &[]),
            }
        }
        inputs.apply_ledger(&self.context_ledger);
        inputs.set_failed_tests(false);
        inputs.set_security_findings(self.recent_findings.len());
        inputs.set_context_read_available(self.services.tool_registry.contains("context_read"));
        inputs
    }

    async fn contextual_immediate_tools(&self) -> std::collections::BTreeSet<String> {
        let context_read_available = self.services.tool_registry.contains("context_read")
            && !self.context_ledger.artifact_handles.is_empty();
        let mut active_goal = false;

        if let Some(goal_store) = self.services.goal_store.clone() {
            active_goal = matches!(
                goal_store.active_for_session(&self.session_id).await,
                Ok(Some(goal)) if goal.status == crate::goal::model::GoalStatus::Active
            );
        }

        let mut active_work_plan = false;
        if let Some(pool) = self.services.todo_pool.clone() {
            let store = codegg_core::work_plan::WorkPlanStore::new(pool);
            active_work_plan = matches!(
                store.active_for_session(&self.session_id).await,
                Ok(Some(_))
            );
        }

        contextual_tool_names(context_read_available, active_goal, active_work_plan)
    }

    /// Project the policy's initial palette without deleting the allowed
    /// discovery universe.  Palette omission is represented as provider
    /// deferral; deny/disable/callability filtering happens before this
    /// projection and remains authoritative for both prompt and search.
    fn apply_tool_exposure_filter(
        &self,
        contextual_immediate: &std::collections::BTreeSet<String>,
        definitions: Vec<crate::provider::ToolDefinition>,
    ) -> Vec<crate::provider::ToolDefinition> {
        let Some(ref policy) = self.services.execution_policy else {
            return definitions;
        };

        let filtered = project_initial_tool_palette(
            policy.initial_tool_mode,
            contextual_immediate,
            definitions,
        );

        // Then apply model profile disabled_tools filter
        if let Some(ref disabled) = policy.disabled_tools {
            if !disabled.is_empty() {
                return filtered
                    .into_iter()
                    .filter(|t| !disabled.contains(&t.name))
                    .collect();
            }
        }

        filtered
    }

    // Keep this compatibility constructor available to embedded/test callers;
    // daemon production construction goes through `build_agent_loop`, whose
    // typed input binds the execution context before initialization.

    /// Evaluate the research trigger heuristic against a user prompt
    /// and, if it fires, prepend a hint to the next user message that
    /// tells the model about the `research` subagent. Returns
    /// `Some(hint)` when the hint was generated (caller can prepend
    /// it to the user-visible message), `None` otherwise.
    ///
    /// The trigger config lives at `config.research.auto_trigger`.
    /// When `enabled` is `false` or the confidence is below
    /// `min_confidence`, the hint is suppressed. Plan mode always
    /// suppresses the hint (research is not part of the plan-mode
    /// surface).
    pub fn maybe_inject_research_hint(&self, user_prompt: &str) -> Option<String> {
        if self.state.plan_mode {
            return None;
        }
        let trigger_cfg = self
            .services
            .config
            .research
            .as_ref()
            .and_then(|r| r.auto_trigger.clone())
            .unwrap_or_default();
        if !trigger_cfg.enabled {
            return None;
        }
        // Build a fresh TriggerConfig from the resolved profile (the
        // keyword lists live in the research module and are not part
        // of the user-facing schema).
        let trigger = crate::research::triggers::TriggerConfig {
            enabled: true,
            min_confidence: f64::from(trigger_cfg.min_confidence),
            ..Default::default()
        };
        let analysis = crate::research::triggers::analyze_trigger(user_prompt, &[], &[], &trigger);
        if !analysis.should_invoke {
            return None;
        }
        Some(format!(
            "[Hint: this task looks like a `{:?}` question (confidence: {:.2}). \
             Consider spawning a `research` subagent via \
             `task({{action: 'spawn', agent: 'research', prompt: '…'}})` for a structured, \
             multi-source answer with citations. You can also just use `websearch` for a quick lookup.]",
            analysis.suggested_mode,
            analysis.confidence,
        ))
    }

    pub fn execution_policy(&self) -> Option<&crate::agent::policy::ExecutionPolicy> {
        self.services.execution_policy.as_ref()
    }

    pub async fn build_context_frame(&self) -> crate::agent::context_frame::ContextFrame {
        let todo = self.services.todo_state.lock().await;
        let current_task = todo
            .items
            .iter()
            .find(|item| item.status == crate::task_state::TodoStatus::InProgress)
            .map(|item| item.content.clone());
        let next_steps: Vec<String> = todo
            .items
            .iter()
            .filter(|item| item.status == crate::task_state::TodoStatus::Pending)
            .take(3)
            .map(|item| item.content.clone())
            .collect();
        let security_findings: Vec<String> = self
            .recent_findings
            .iter()
            .map(|f| {
                let cat = format!("{:?}", f.category);
                format!("[{}] {}", cat, f.evidence)
            })
            .take(5)
            .collect();
        drop(todo);

        let mut frame = crate::agent::context_frame::ContextFrame {
            user_goal: self.original_user_prompt.clone(),
            goal_tools_active: Some(false),
            current_task,
            constraints: Vec::new(),
            decisions: Vec::new(),
            touched_files: Vec::new(),
            commands_run: Vec::new(),
            test_results: Vec::new(),
            unresolved_errors: Vec::new(),
            security_findings,
            next_steps,
            artifact_handles: crate::agent::context_frame::bounded_artifact_handles(
                &self.context_ledger.artifact_handles,
            ),
        };

        let ledger_frame = self.context_ledger.to_context_frame();
        if !ledger_frame.touched_files.is_empty() {
            frame.touched_files = ledger_frame.touched_files;
        }
        if !ledger_frame.commands_run.is_empty() {
            frame.commands_run = ledger_frame.commands_run;
        }
        if !ledger_frame.test_results.is_empty() {
            frame.test_results = ledger_frame.test_results;
        }
        if !ledger_frame.unresolved_errors.is_empty() {
            frame.unresolved_errors = ledger_frame.unresolved_errors;
        }
        if !ledger_frame.artifact_handles.is_empty() {
            frame.artifact_handles = ledger_frame.artifact_handles;
        }

        // Authoritative goal precedence: an active durable Goal
        // outranks the immutable session-origin prompt for the current
        // objective. Origin provenance is retained separately by the
        // continuation assembler; this compatibility frame keeps the
        // resolved objective visible. Lookup failure falls back to origin
        // provenance and never produces a fake goal.
        if let Some(goal_store) = self.services.goal_store.clone() {
            match goal_store.active_for_session(&self.session_id).await {
                Ok(Some(goal)) if goal.status == crate::goal::model::GoalStatus::Active => {
                    frame.goal_tools_active = Some(true);
                    if !goal.objective.trim().is_empty() {
                        frame.user_goal = Some(goal.objective.clone());
                    }
                    if frame.current_task.is_none() {
                        frame.current_task = goal
                            .next_action
                            .clone()
                            .filter(|action| !action.trim().is_empty())
                            .or_else(|| {
                                goal.current_phase
                                    .clone()
                                    .filter(|phase| !phase.trim().is_empty())
                            });
                    }
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::debug!(error = %error, "goal lookup failed; using origin provenance");
                }
            }
        }

        frame
    }

    pub fn todo_state(&self) -> std::sync::Arc<tokio::sync::Mutex<crate::task_state::TodoState>> {
        self.services.todo_state.clone()
    }

    pub async fn load_persisted_todos(&self) {
        if let Some(pool) = &self.services.todo_pool {
            if !self.session_id.is_empty() {
                let store = crate::session::store::TodoStore::new(pool.clone());
                match store.list(&self.session_id).await {
                    Ok(session_items) => {
                        let mut todo = self.services.todo_state.lock().await;
                        todo.load_from_session(session_items);
                    }
                    Err(e) => {
                        tracing::debug!("No persisted todos for session: {}", e);
                    }
                }
            }
        }
    }

    pub(super) fn apply_agent_config(&self, request: &mut ChatRequest) {
        if let Some(agent) = self.services.agents.get(&self.state.current_agent) {
            if let Some(ref model) = agent.model {
                request.model = model.clone();
            }
            if let Some(temp) = agent.temperature {
                request.temperature = Some(temp);
            }
            if let Some(top_p) = agent.top_p {
                request.top_p = Some(top_p);
            }
            if let Some(budget) = agent.thinking_budget {
                request.thinking_budget = Some(budget);
            }
            if let Some(effort) = agent.reasoning_effort.clone() {
                request.reasoning_effort = Some(effort);
            }
        }
    }

    pub(super) async fn apply_semantic_routing(
        &mut self,
        request: &mut ChatRequest,
    ) -> Result<bool, crate::error::AppError> {
        if !self
            .services
            .semantic_router
            .is_virtual_model(&request.model)
        {
            return Ok(false);
        }

        let decision = self
            .services
            .semantic_router
            .resolve(
                request,
                &self.services.provider_registry,
                self.cancel_rx.as_mut(),
            )
            .await?
            .ok_or_else(|| {
                crate::error::AppError::Agent(crate::error::AgentError::Invalid(
                    "semantic model router returned no decision".to_string(),
                ))
            })?;
        let concrete_model =
            super::semantic_router::validate_semantic_route_against_selected_connection(
                self.services.provider.id(),
                &decision.resolved_model,
            )
            .map_err(|error| {
                crate::error::AppError::Config(crate::error::ConfigError::Invalid(
                    error.to_string(),
                ))
            })?;
        request.model = concrete_model.to_string();
        tracing::info!(
            requested_model = %decision.requested_model,
            resolved_model = %decision.resolved_model,
            route_id = %decision.route_id,
            route_label = %decision.route_label,
            source = decision.source.as_str(),
            attempts = decision.attempts,
            fallback_reason = ?decision.fallback_reason,
            "semantic model route resolved"
        );
        crate::bus::global::GlobalEventBus::publish(AppEvent::ModelChanged {
            model: decision.resolved_model,
            complexity: format!("semantic:{}", decision.route_label),
        });
        Ok(true)
    }

    pub(super) fn apply_model_profile_defaults(
        &self,
        request: &mut ChatRequest,
        profile: &crate::model_profile::types::ResolvedModelProfile,
    ) {
        if request.reasoning_effort.is_none() {
            request.reasoning_effort = profile.default_reasoning_effort.clone();
        }
        if request.thinking_budget.is_none() {
            request.thinking_budget = profile.default_thinking_budget;
        }
    }

    /// Apply the frontend's explicit extended-thinking choice for this turn.
    ///
    /// Runs *after* the agent config and model-profile defaults, so an
    /// explicit user selection always wins over configuration. `Inherit`
    /// leaves whatever the earlier steps decided untouched.
    ///
    /// `Off` clears both selection fields *and* marks the request as an
    /// explicit disable. Clearing the fields is not enough on its own: the
    /// wire encoder treats "neither field set" as "no preference", so a
    /// request that only cleared them would be indistinguishable from a
    /// request that never asked for thinking. The explicit-disable mark is
    /// what reaches the wire as a disable.
    pub(super) fn apply_reasoning_override(&self, request: &mut ChatRequest) {
        let Some(chosen) = self.state.reasoning_override.clone() else {
            return;
        };
        Self::apply_reasoning_choice(request, chosen);
    }

    /// Apply an explicit extended-thinking choice to a prepared request.
    ///
    /// Pure so the precedence rules are directly testable: an explicit user
    /// choice must win over agent config and model-profile defaults, and effort
    /// and budget must never both be set (the wire encoder picks its mode from
    /// whichever is present, so leaving both would silently prefer budget).
    ///
    /// The effort label is **open and provider-scoped** (ADR-0049): it is
    /// carried verbatim, never normalized, lower-cased, or mapped onto a
    /// closed level set.
    fn apply_reasoning_choice(
        request: &mut ChatRequest,
        chosen: crate::protocol::core::ReasoningOverride,
    ) {
        use crate::protocol::core::ReasoningOverride;
        match chosen {
            ReasoningOverride::Effort { level } => {
                request.thinking_budget = None;
                request.reasoning_effort = Some(level);
                request.context.reasoning = ReasoningControl::Unspecified;
            }
            ReasoningOverride::Budget { tokens } => {
                request.reasoning_effort = None;
                request.thinking_budget = Some(tokens);
                request.context.reasoning = ReasoningControl::Unspecified;
            }
            ReasoningOverride::Off => {
                // Both cleared, so no configured selection survives, and the
                // request is marked as an explicit disable so the wire
                // boundary can tell "off" from "no preference".
                request.reasoning_effort = None;
                request.thinking_budget = None;
                request.context.reasoning = ReasoningControl::Disabled;
            }
        }
    }

    pub(super) fn apply_auto_routing(&self, request: &mut ChatRequest) {
        if !self.services.model_router.is_enabled() {
            return;
        }

        let (prompt, tool_name) = self.extract_current_prompt_and_tool(request);
        if prompt.is_empty() {
            return;
        }

        let complexity = self.services.model_router.classify(&prompt, tool_name);
        if let Some(model) = self.services.model_router.route_model(complexity) {
            tracing::info!(
                "Auto-routing task to {} (complexity: {:?}, prompt: {:.50}...)",
                model,
                complexity,
                prompt
            );
            crate::bus::global::GlobalEventBus::publish(AppEvent::ModelChanged {
                model: model.clone(),
                complexity: complexity.as_str().to_string(),
            });
            request.model = model;
        }
    }

    fn infer_tool_from_prompt(prompt: &str) -> &'static str {
        let p = prompt.to_lowercase();
        if p.contains("debug")
            || p.contains("analyze")
            || p.contains("review")
            || p.contains("architect")
            || p.contains("investigate")
        {
            return "debug";
        }
        if p.contains("edit")
            || p.contains("rewrite")
            || p.contains("refactor")
            || p.contains("patch")
            || p.contains("modify")
            || p.contains("update")
            || p.contains("change")
        {
            return "edit";
        }
        if p.contains("write")
            || p.contains("create")
            || p.contains("implement")
            || p.contains("add")
            || p.contains("build")
        {
            return "write";
        }
        if p.contains("search") || p.contains("find") || p.contains("grep") {
            return "search";
        }
        if p.contains("list") || p.contains("show") || p.contains("read") || p.contains("view") {
            return "read";
        }
        "read"
    }

    pub(super) fn latest_user_prompt(request: &ChatRequest) -> String {
        request
            .messages
            .iter()
            .rev()
            .find_map(|msg| match msg {
                Message::User { content } => {
                    let prompt = content
                        .iter()
                        .filter_map(|part| match part {
                            ContentPart::Text { text } => Some(text.as_str()),
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                        .join(" ");
                    (!prompt.trim().is_empty()).then_some(prompt)
                }
                _ => None,
            })
            .unwrap_or_default()
    }

    fn extract_current_prompt_and_tool(&self, request: &ChatRequest) -> (String, &'static str) {
        let prompt = Self::latest_user_prompt(request);
        let tool = Self::infer_tool_from_prompt(&prompt);
        (prompt, tool)
    }

    async fn advisor_preference_scope(
        &self,
    ) -> Result<crate::advisor::AdvisorScope, crate::advisor::AdvisorError> {
        let Some(pool) = self.services.todo_pool.clone() else {
            return Ok(crate::advisor::AdvisorScope::Config);
        };
        if self.session_id.is_empty() {
            return Ok(crate::advisor::AdvisorScope::Config);
        }
        let storage = codegg_core::project_storage::ProjectStorage::new(pool);
        let binding = storage
            .session_binding(&self.session_id)
            .await
            .map_err(|error| {
                crate::advisor::AdvisorError::PreferenceUnavailable(error.to_string())
            })?;
        let Some(workspace_id) = binding
            .filter(|binding| {
                binding.status == codegg_core::project_storage::BindingStatus::Resolved
            })
            .and_then(|binding| binding.workspace_id)
        else {
            return Ok(crate::advisor::AdvisorScope::Config);
        };
        match storage.resolve_worktree_scope(&workspace_id).await {
            Ok(Some((project_id, worktree_id))) => Ok(crate::advisor::AdvisorScope::Checkout {
                project_id,
                worktree_id,
            }),
            Ok(None) => Ok(crate::advisor::AdvisorScope::Config),
            Err(error) => Err(crate::advisor::AdvisorError::PreferenceUnavailable(
                error.to_string(),
            )),
        }
    }

    async fn resolve_advisor_effective(
        &self,
    ) -> Result<Option<crate::advisor::ResolvedAdvisor>, crate::advisor::AdvisorError> {
        let config = self.services.config.advisor.clone();
        let registry = std::sync::Arc::clone(&self.services.provider_registry);
        let turn_provider_id = self.services.provider.id().to_owned();
        let session_id =
            (!self.session_id.is_empty()).then(|| std::sync::Arc::from(self.session_id.as_str()));
        let scope = self.advisor_preference_scope().await?;
        let preferences = match (self.services.todo_pool.clone(), scope.checkout()) {
            (Some(pool), Some(_)) => {
                crate::advisor::read_preferences(
                    &codegg_core::storage::WorktreePreferences::new(pool),
                    &scope,
                )
                .await?
            }
            _ => crate::advisor::AdvisorPreferences::default(),
        };
        crate::advisor::resolve_effective(
            config.as_ref(),
            &preferences,
            &registry,
            &turn_provider_id,
            session_id,
        )
        .await
    }

    async fn advisor_tool_available(&mut self) -> bool {
        if self
            .services
            .tool_registry
            .get(crate::advisor::ADVISOR_TOOL_NAME)
            .is_none()
        {
            return false;
        }
        if self.advisor_resolution.is_none() {
            self.advisor_resolution = Some(self.resolve_advisor_effective().await);
            if let Some(Err(error)) = self.advisor_resolution.as_ref() {
                crate::bus::global::GlobalEventBus::publish(AppEvent::Error {
                    session_id: (!self.session_id.is_empty()).then(|| self.session_id.clone()),
                    message: error.to_string(),
                });
            }
        }
        matches!(self.advisor_resolution, Some(Ok(Some(_))))
    }

    pub(super) fn advisor_batch_context(
        &self,
        messages: &[Message],
    ) -> Option<crate::advisor::AdvisorBatchContext> {
        self.services
            .tool_registry
            .get(crate::advisor::ADVISOR_TOOL_NAME)?;
        let advisor = match self.advisor_resolution.as_ref()? {
            Ok(Some(advisor)) => advisor.clone(),
            Ok(None) | Err(_) => return None,
        };
        let context_window = advisor.context_window;
        Some(crate::advisor::AdvisorBatchContext::new(
            advisor,
            crate::advisor::project_messages(
                messages,
                self.original_user_prompt.as_deref(),
                context_window,
            ),
            std::sync::Arc::clone(&self.advisor_turn_state),
        ))
    }

    fn tool_definition_surface_token(&self) -> String {
        let model = self
            .services
            .agents
            .get(&self.state.current_agent)
            .and_then(|agent| agent.model.clone());
        let lsp_enabled = self
            .services
            .config
            .experimental
            .as_ref()
            .and_then(|experimental| experimental.lsp_tool)
            .unwrap_or(false);
        let mcp_fingerprint = self
            .services
            .mcp_service
            .as_ref()
            .map(|service| match service.try_read() {
                Ok(mcp) => mcp.catalog_fingerprint(),
                Err(_) => "locked".to_string(),
            })
            .unwrap_or_else(|| "none".to_string());
        format!(
            "{model:?}\n{}\n{}\n{lsp_enabled}\n{mcp_fingerprint}\n{}\n{}\n{:?}\n{}",
            self.state.current_agent,
            self.state.plan_mode,
            self.permission_version(),
            self.services
                .tool_registry
                .tool_search_session()
                .cache_identity(),
            self.services.config.tool_deferral,
            self.services.search_runtime.config().expose_raw_mcp_tools(),
        )
    }

    pub(super) async fn rebuild_tool_definitions(
        &mut self,
        request: &mut ChatRequest,
        model_profile: &crate::model_profile::types::ResolvedModelProfile,
    ) {
        let filtered = crate::agent::policy::filter_tool_definitions_for_profile(
            self.build_tool_definitions().await,
            model_profile,
        );
        request.tools = Some(filtered.clone());
        self.services.base_request_tools = filtered;
        self.services.tool_definition_refresh_token = Some(self.tool_definition_surface_token());
    }

    /// Re-run request preparation before the next provider request when
    /// activation state, authority or the MCP inventory changed mid-turn.
    pub(super) async fn refresh_tool_definitions_for_request(
        &mut self,
        request: &mut ChatRequest,
        model_profile: &crate::model_profile::types::ResolvedModelProfile,
    ) {
        let token = self.tool_definition_surface_token();
        if self.services.tool_definition_refresh_token.as_deref() == Some(token.as_str()) {
            return;
        }
        self.rebuild_tool_definitions(request, model_profile).await;
    }

    pub(super) async fn build_tool_definitions(&mut self) -> Vec<crate::provider::ToolDefinition> {
        let advisor_available = self.advisor_tool_available().await;
        let model = self
            .services
            .agents
            .get(&self.state.current_agent)
            .and_then(|a| a.model.as_ref());

        let lsp_enabled = self
            .services
            .config
            .experimental
            .as_ref()
            .and_then(|e| e.lsp_tool)
            .unwrap_or(false);

        // Build an MCP exposure policy from the resolved
        // `[search]` and `[tool_backends.*]` config so raw
        // Codegg-managed backends (eggsearch today, future
        // egglsp/eggsentry MCP adapters) are hidden by default while
        // user-configured third-party MCP servers stay visible.
        // The search config comes from the loop-owned explicit runtime
        // context, never a process-global slot.
        let search_cfg = self.services.search_runtime.config().clone();
        let tool_backends = self.services.tool_registry.tool_backends();
        let expose_raw_search = search_cfg.expose_raw_mcp_tools();
        let eggsearch_server = search_cfg
            .eggsearch
            .as_ref()
            .and_then(|e| e.server_name.clone())
            .unwrap_or_else(|| "eggsearch".to_string());
        let mut hidden_servers: Vec<String> = Vec::new();
        // Always hide eggsearch raw tools unless explicitly opted
        // in via `[search].expose_raw_mcp_tools = true`.
        if !expose_raw_search {
            hidden_servers.push(eggsearch_server.clone());
        }
        // Per-domain backend config: when the user has set
        // `expose_raw_mcp_tools = true` for a managed backend,
        // unhide that server. This is the forward-compatible hook
        // for the future `egglsp` and `eggsentry` MCP adapters.
        for domain_cfg in [
            tool_backends.lsp.as_ref(),
            tool_backends.security.as_ref(),
            tool_backends.context.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            if let Some(server) = domain_cfg.server_name.as_ref() {
                if domain_cfg.expose_raw_mcp_tools() {
                    hidden_servers.retain(|s| s != server);
                } else if !hidden_servers.iter().any(|s| s == server) {
                    hidden_servers.push(server.clone());
                }
            }
        }
        let policy = crate::mcp::McpExposurePolicy {
            show_raw: true,
            hidden_servers,
        };

        let mcp_tools = if let Some(ref mcp_arc) = self.services.mcp_service {
            match mcp_arc.try_read() {
                Ok(mcp) => mcp.list_filtered_tools(&policy),
                Err(_) => {
                    tracing::debug!("MCP service write-locked during tool def building, retrying");
                    tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;
                    mcp_arc
                        .try_read()
                        .map(|mcp| mcp.list_filtered_tools(&policy))
                        .unwrap_or_default()
                }
            }
        } else {
            Vec::new()
        };
        // MCP definitions remain query-time metadata; they are not registered
        // into the native callable catalog.
        let mcp_tool_revision = mcp_tool_surface_revision(&mcp_tools);
        let catalog = self.services.tool_registry.catalog();
        let contextual_immediate = self.contextual_immediate_tools().await;
        let contextual_revision = contextual_immediate
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join(",");

        let permission_version = self.permission_version();
        let search_session = self.services.tool_registry.tool_search_session();
        let provider_id = self.services.provider.id();
        let caps = crate::provider::ProviderCapabilities::for_provider(provider_id);
        let deferral_enabled = self
            .services
            .config
            .tool_deferral
            .as_ref()
            .and_then(|td| td.defer_loading)
            .unwrap_or(true);
        let surface_cache_identity =
            format!("{mcp_tool_revision}\n{}", search_session.cache_identity());

        if let Some((
            ref cache_model,
            cache_plan,
            cache_lsp,
            ref cache_mcp_count,
            cache_perm_ver,
            ref cache_contextual_revision,
            cache_expose_raw,
            ref cache_tool_deferral,
            ref cached_defs,
            ref cached_deferred,
        )) = self.services.tool_def_cache
        {
            if cache_model.as_ref().map(|s| s.as_str()) == model.map(|s| s.as_str())
                && cache_plan == self.state.plan_mode
                && cache_lsp == lsp_enabled
                && cache_mcp_count == &surface_cache_identity
                && cache_perm_ver == permission_version
                && cache_contextual_revision == &contextual_revision
                && cache_expose_raw == expose_raw_search
                && cache_tool_deferral == &self.services.config.tool_deferral
                && self.services.tool_advisor_mode != crate::tool_advisor::AdvisorMode::Promote
            {
                let mut definitions = cached_defs.clone();
                self.services.deferred_tool_definitions = cached_deferred.clone();

                if let Some(ref plugin_svc) = self.plugin_service {
                    let input = serde_json::json!({
                        "tools": definitions,
                        "model": model,
                    });
                    let hook_result = plugin_svc.dispatch_tool_definition(input).await;
                    if let Some(tools) = hook_result.output.get("tools").and_then(|v| v.as_array())
                    {
                        let mut definitions: Vec<_> = tools
                            .iter()
                            .filter_map(|t| {
                                Some(crate::provider::ToolDefinition {
                                    name: t.get("name")?.as_str()?.to_string(),
                                    description: t.get("description")?.as_str()?.to_string(),
                                    parameters: t.get("parameters")?.clone(),
                                    defer_loading: None,
                                })
                            })
                            .collect();
                        append_advisor_definition(&mut definitions, advisor_available);
                        return definitions;
                    }
                }

                definitions.extend(self.services.deferred_tool_definitions.iter().cloned());
                append_advisor_definition(&mut definitions, advisor_available);
                return definitions;
            }
        }

        let tools = self.services.tool_registry.list();
        let flags = compute_model_flags(model, self.services.search_runtime.backend());
        let native_categories = tools
            .iter()
            .map(|tool| (tool.name().to_string(), tool.category()))
            .collect::<std::collections::BTreeMap<_, _>>();
        // Hide tools that the registry marks as non-exposed
        // (e.g. `DisabledTool` stubs) so the model never sees a
        // tool whose every call is a guaranteed failure. This is
        // the model-facing half of the same predicate the
        // registry uses in `definitions()`.
        let tools: Vec<&dyn crate::tool::Tool> = tools
            .into_iter()
            .filter(|t| t.expose_in_definitions())
            .collect();
        let filtered =
            filter_tools_for_model(model, &tools, self.state.plan_mode, lsp_enabled, &flags);
        let all_definitions: Vec<_> = filtered
            .iter()
            .map(|t| crate::provider::ToolDefinition {
                name: t.name().to_string(),
                description: t.description().to_string(),
                parameters: t.parameters(),
                defer_loading: if t.defer_loading() { Some(true) } else { None },
            })
            .collect();

        let mut all_definitions = all_definitions;
        all_definitions.extend(mcp_tools);
        let all_definitions =
            self.apply_tool_exposure_filter(&contextual_immediate, all_definitions);

        // Resolve the complete model-facing surface once.  Prompt assembly,
        // provider schemas, palette reduction, and diagnostics all consume
        // this deterministic snapshot; the broker remains the execution and
        // permission authority.
        let has_functional_spawner = self
            .services
            .tool_registry
            .list()
            .iter()
            .find(|tool| tool.name() == "task")
            .is_some_and(|tool| tool.has_functional_backend());
        let surface = match crate::agent::tool_surface::ResolvedToolSurface::resolve_with_categories(
            all_definitions,
            &self
                .services
                .agents
                .get(&self.state.current_agent)
                .map(|agent| {
                    agent
                        .permissions
                        .iter()
                        .filter(|(_, level)| level.eq_ignore_ascii_case("deny"))
                        .map(|(name, _)| name.clone())
                        .collect()
                })
                .unwrap_or_default(),
            &std::collections::BTreeSet::new(),
            self.state.plan_mode,
            has_functional_spawner,
            None,
            &std::collections::BTreeMap::new(),
            &native_categories,
        ) {
            Ok(surface) => surface,
            Err(error) => {
                tracing::error!(error = ?error, "invalid resolved tool surface");
                return Vec::new();
            }
        };
        tracing::debug!(
            surface_fingerprint = %surface.fingerprint,
            selected_tool_count = surface.tools.len(),
            omitted_tool_count = surface.omissions.len(),
            capabilities = ?surface.capabilities.capabilities(),
            "resolved agent tool surface"
        );
        let all_definitions = surface.definitions();

        // Observe-only causal frontier: inspect the immutable resolved
        // surface plus bounded host-owned state and record diagnostics. This
        // takes `&surface` and returns no definitions: provider definitions
        // and `defer_loading` bits below are byte-for-byte identical with
        // observe disabled. Cached preparations return before any surface
        // exists, so they reuse the last recorded outcome for the same
        // cache identity rather than evaluating again.
        if self.causal_frontier_mode()
            == crate::tool_advisor::causal_observe::CausalFrontierMode::Observe
        {
            let inputs = self.causal_observe_inputs().await;
            let outcome = crate::tool_advisor::causal_observe::evaluate_observe(&surface, &inputs);
            tracing::debug!(
                scope = "causal_frontier_observe",
                surface_fingerprint = %outcome.surface_fingerprint,
                state_fingerprint = %outcome.state_fingerprint,
                contract_catalog_fingerprint = %outcome.contract_catalog_fingerprint,
                admissible = outcome.admissible_count,
                inadmissible = outcome.inadmissible_count,
                uncontracted = outcome.uncontracted_count,
                required = outcome.required_count,
                evaluation_millis = outcome.evaluation_millis,
                fallback_reason = ?outcome.fallback_reason,
                deferred_promotion = ?outcome.deferred_promotion(),
                "evaluated causal frontier in observe mode"
            );
            crate::tool_advisor::causal_observe::record_observe_outcome(&self.session_id, outcome);
        }

        let candidate_deferred: Vec<_> = all_definitions
            .iter()
            .filter(|definition| definition.defer_loading == Some(true))
            .cloned()
            .collect();
        let advisor_context = self.current_advisor_context_v2().await;
        let decision_timeout = std::time::Duration::from_millis(
            self.services
                .config
                .tool_advisor
                .as_ref()
                .and_then(|advisor| advisor.timeout_ms)
                .unwrap_or(25)
                .clamp(1, 1_000),
        );
        let mut promoted_names = project_preturn_decision(
            &surface,
            &candidate_deferred,
            &advisor_context,
            PreturnDecisionConfig {
                engine: &self.services.decision_engine,
                timeout: decision_timeout,
                mode: self.services.tool_advisor_mode,
                threshold: self.services.tool_advisor_threshold,
                max_promotions: self.services.tool_advisor_max_promotions,
                schema_budget: self.services.tool_advisor_schema_budget,
                max_candidates: self
                    .services
                    .config
                    .tool_advisor
                    .as_ref()
                    .and_then(|advisor| advisor.max_candidates)
                    .unwrap_or(16),
            },
        )
        .await;

        // Bounded active causal disclosure (opt-in): union at most two
        // causally admissible deferred tools, within a 16 KiB promoted
        // schema budget, into the advisor promotion set. Required, core, and
        // contextual immediacy are untouched: causal names only exempt
        // definitions from deferral below, exactly like advisor promotions.
        // Uncontracted tools are never promoted and stay discoverable via
        // `tool_search`. When the outcome carries no promotion, definitions
        // are byte-identical to active-disabled preparation.
        if self.causal_frontier_mode()
            == crate::tool_advisor::causal_observe::CausalFrontierMode::Active
        {
            let mut deferred_schema_bytes = std::collections::BTreeMap::new();
            for definition in &candidate_deferred {
                let canonical_name = surface
                    .wire_to_canonical
                    .get(&definition.name)
                    .map(String::as_str)
                    .unwrap_or(&definition.name);
                let bytes = definition.parameters.to_string().len();
                deferred_schema_bytes
                    .entry(canonical_name.to_string())
                    .and_modify(|entry| {
                        if bytes > *entry {
                            *entry = bytes;
                        }
                    })
                    .or_insert(bytes);
            }
            let inputs = self.causal_observe_inputs().await;
            let outcome = crate::tool_advisor::causal_active::evaluate_active(
                &surface,
                &inputs,
                &deferred_schema_bytes,
            );
            tracing::debug!(
                scope = "causal_frontier_active",
                surface_fingerprint = %outcome.observe.surface_fingerprint,
                state_fingerprint = %outcome.observe.state_fingerprint,
                contract_catalog_fingerprint = %outcome.observe.contract_catalog_fingerprint,
                promotion_applied = outcome.promotion_applied,
                promoted = ?outcome.promoted,
                promoted_schema_bytes = outcome.promoted_schema_bytes,
                no_change_reason = ?outcome.no_change_reason,
                active_evaluation_millis = outcome.active_evaluation_millis,
                "evaluated bounded causal active disclosure"
            );
            if outcome.promotion_applied {
                promoted_names.extend(outcome.promoted.iter().cloned());
            }
            crate::tool_advisor::causal_observe::record_observe_outcome(
                &self.session_id,
                outcome.observe,
            );
        }

        let always_loaded = self
            .services
            .config
            .tool_deferral
            .as_ref()
            .and_then(|td| td.always_loaded.clone())
            .unwrap_or_default();
        let max_initial = self
            .services
            .config
            .tool_deferral
            .as_ref()
            .and_then(|td| td.max_initial_tools);
        let agent_name = self.state.current_agent.clone();
        let mandatory = immediate_mandates(&surface, &always_loaded, &promoted_names, &agent_name);
        let mut immediate = Vec::new();
        let mut deferred_tools = Vec::new();
        for mut definition in all_definitions {
            let canonical_name = canonical_for_definition(&surface, &definition.name);
            let should_defer = deferral_enabled
                && !mandatory.contains(canonical_name)
                && definition.defer_loading == Some(true);
            if should_defer {
                deferred_tools.push(definition);
            } else {
                definition.defer_loading = None;
                immediate.push(definition);
            }
        }
        if !promoted_names.is_empty() {
            immediate.sort_by_key(|definition| {
                let canonical_name = canonical_for_definition(&surface, &definition.name);
                (
                    !promoted_names.contains(canonical_name),
                    definition.name.clone(),
                )
            });
        }
        if deferral_enabled {
            immediate = apply_initial_tool_limit(
                immediate,
                &mut deferred_tools,
                max_initial,
                &mandatory,
                &surface,
            );
        }

        let deferred_names = deferred_tools
            .iter()
            .map(|definition| canonical_for_definition(&surface, &definition.name).to_string())
            .collect();
        search_session.replace_surface(discovery_metadata_for_surface(
            &surface,
            catalog,
            &deferred_names,
        ));

        let mut definitions = if !deferral_enabled || caps.supports_defer_loading {
            search_session.set_activation_capacity(None);
            if caps.supports_defer_loading && deferral_enabled {
                self.services.deferred_tool_definitions = deferred_tools;
                immediate
            } else {
                self.services.deferred_tool_definitions.clear();
                strip_unsupported_defer_flags(immediate)
            }
        } else {
            let advisor_slot = usize::from(
                advisor_available
                    && !immediate
                        .iter()
                        .any(|definition| definition.name == crate::advisor::ADVISOR_TOOL_NAME),
            );
            let reserved = immediate.len().saturating_add(advisor_slot);
            if caps
                .max_tools_per_request
                .is_some_and(|maximum| reserved > maximum)
            {
                tracing::error!(
                    immediate_count = immediate.len(),
                    advisor_slot,
                    maximum = ?caps.max_tools_per_request,
                    "required immediate tool surface exceeds provider limit"
                );
                return Vec::new();
            }
            search_session.set_activation_capacity(
                caps.max_tools_per_request
                    .map(|maximum| maximum.saturating_sub(reserved)),
            );
            let active = search_session.snapshot().active;
            let selected = append_active_definitions(&surface, immediate, &deferred_tools, &active);
            self.services.deferred_tool_definitions.clear();
            strip_unsupported_defer_flags(selected)
        };
        let deferred = self.services.deferred_tool_definitions.clone();

        let available_names = surface
            .tools
            .iter()
            .map(|tool| tool.wire_name.clone())
            .collect();
        self.services
            .tool_registry
            .set_search_tool_available_tools(available_names);

        let surface_cache_identity =
            format!("{mcp_tool_revision}\n{}", search_session.cache_identity());
        self.services.tool_def_cache = Some((
            model.map(|s| s.to_string()),
            self.state.plan_mode,
            lsp_enabled,
            surface_cache_identity,
            permission_version,
            contextual_revision,
            expose_raw_search,
            self.services.config.tool_deferral.clone(),
            definitions.clone(),
            deferred,
        ));

        let mut result = std::mem::take(&mut definitions);
        result.extend(self.services.deferred_tool_definitions.iter().cloned());
        append_advisor_definition(&mut result, advisor_available);
        if caps
            .max_tools_per_request
            .is_some_and(|maximum| result.len() > maximum)
        {
            tracing::error!(
                definition_count = result.len(),
                maximum = ?caps.max_tools_per_request,
                "resolved tool surface exceeds provider limit"
            );
            return Vec::new();
        }

        if let Some(ref plugin_svc) = self.plugin_service {
            let input = serde_json::json!({
                "tools": result,
                "model": model,
            });
            let hook_result = plugin_svc.dispatch_tool_definition(input).await;
            if let Some(tools) = hook_result.output.get("tools").and_then(|v| v.as_array()) {
                let mut definitions: Vec<_> = tools
                    .iter()
                    .filter_map(|t| {
                        Some(crate::provider::ToolDefinition {
                            name: t.get("name")?.as_str()?.to_string(),
                            description: t.get("description")?.as_str()?.to_string(),
                            parameters: t.get("parameters")?.clone(),
                            defer_loading: None,
                        })
                    })
                    .collect();
                append_advisor_definition(&mut definitions, advisor_available);
                return definitions;
            }
        }

        result
    }
}

fn append_advisor_definition(
    definitions: &mut Vec<crate::provider::ToolDefinition>,
    available: bool,
) {
    if available
        && !definitions
            .iter()
            .any(|definition| definition.name == crate::advisor::ADVISOR_TOOL_NAME)
    {
        definitions.push(crate::advisor::tool_definition());
    }
}

/// Test-only: expose `build_tool_definitions` so integration tests can
/// assert the actual tool set the agent sends to the model.
#[doc(hidden)]
impl AgentLoop {
    #[doc(hidden)]
    pub async fn test_build_tool_definitions(&mut self) -> Vec<crate::provider::ToolDefinition> {
        self.build_tool_definitions().await
    }
}

fn append_active_definitions(
    surface: &crate::agent::tool_surface::ResolvedToolSurface,
    mut immediate: Vec<crate::provider::ToolDefinition>,
    deferred: &[crate::provider::ToolDefinition],
    active: &[String],
) -> Vec<crate::provider::ToolDefinition> {
    for canonical_name in active {
        if immediate
            .iter()
            .any(|definition| canonical_for_definition(surface, &definition.name) == canonical_name)
        {
            continue;
        }
        let Some(wire_name) = surface.canonical_to_wire.get(canonical_name) else {
            continue;
        };
        if let Some(mut definition) = deferred
            .iter()
            .find(|definition| &definition.name == wire_name)
            .cloned()
        {
            definition.defer_loading = None;
            immediate.push(definition);
        }
    }
    immediate
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::schema::{
        Config, ResearchAutoTriggerConfig, ResearchConfig, ToolDeferralConfig,
    };
    use std::sync::Arc;

    fn config_with_trigger(enabled: bool, min_confidence: f32) -> Config {
        Config {
            research: Some(ResearchConfig {
                search_provider: None,
                auto_trigger: Some(ResearchAutoTriggerConfig {
                    enabled,
                    min_confidence,
                }),
            }),
            ..Default::default()
        }
    }

    #[test]
    fn research_trigger_fires_on_comparison_query() {
        let trigger = crate::research::triggers::TriggerConfig {
            enabled: true,
            min_confidence: 0.5,
            ..Default::default()
        };
        let analysis = crate::research::triggers::analyze_trigger(
            "Compare React and Vue for our frontend",
            &[],
            &[],
            &trigger,
        );
        assert!(analysis.should_invoke);
        assert_eq!(
            analysis.suggested_mode,
            crate::research::types::ResearchMode::LibraryEvaluation
        );
    }

    #[test]
    fn research_trigger_config_resolves_enabled_flag() {
        let cfg = config_with_trigger(false, 0.5);
        let resolved = cfg
            .research
            .as_ref()
            .and_then(|r| r.auto_trigger.as_ref())
            .cloned()
            .unwrap_or_default();
        assert!(!resolved.enabled);
        assert!((resolved.min_confidence - 0.5).abs() < f32::EPSILON);
    }

    #[test]
    fn current_turn_prompt_uses_latest_user_message() {
        let request = ChatRequest {
            messages: vec![
                Message::User {
                    content: vec![ContentPart::Text {
                        text: "Compare the old libraries".to_string().into(),
                    }],
                },
                Message::Assistant {
                    content: vec![ContentPart::Text {
                        text: "Historical answer".to_string().into(),
                    }],
                    tool_calls: Vec::new(),
                },
                Message::User {
                    content: vec![ContentPart::Text {
                        text: "Read src/main.rs".to_string().into(),
                    }],
                },
            ],
            model: "test/model".to_string(),
            tools: None,
            system: None,
            temperature: None,
            top_p: None,
            max_tokens: None,
            response_format: None,
            thinking_budget: None,
            reasoning_effort: None,
            context: Default::default(),
        };

        assert_eq!(AgentLoop::latest_user_prompt(&request), "Read src/main.rs");
    }

    #[test]
    fn palette_projection_retains_deferred_discovery() {
        let definitions = vec![
            crate::provider::ToolDefinition {
                name: "read".into(),
                description: "read files".into(),
                parameters: serde_json::json!({"type": "object"}),
                defer_loading: None,
            },
            crate::provider::ToolDefinition {
                name: "security".into(),
                description: "security analysis".into(),
                parameters: serde_json::json!({"type": "object"}),
                defer_loading: None,
            },
        ];
        let projected = project_initial_tool_palette(
            crate::agent::policy::ToolExposureMode::Curated,
            &std::collections::BTreeSet::new(),
            definitions,
        );
        assert_eq!(projected.len(), 2);
        assert_eq!(projected[0].defer_loading, None);
        assert_eq!(projected[1].defer_loading, Some(true));
    }

    #[test]
    fn unsupported_endpoint_receives_no_defer_loading_fields() {
        let definitions = vec![crate::provider::ToolDefinition {
            name: "tool_search".into(),
            description: "discover tools".into(),
            parameters: serde_json::json!({"type":"object"}),
            defer_loading: Some(true),
        }];
        let sanitized = strip_unsupported_defer_flags(definitions);
        assert_eq!(sanitized.len(), 1);
        assert_eq!(sanitized[0].name, "tool_search");
        assert_eq!(sanitized[0].defer_loading, None);
    }

    #[test]
    fn contextual_tools_are_host_state_driven_and_bounded() {
        let inactive = contextual_tool_names(false, false, false);
        assert!(inactive.is_empty());

        let active = contextual_tool_names(true, true, true);
        assert_eq!(active.len(), 6);
        assert!(active.contains("context_read"));
        assert!(active.contains("goal_update_progress"));
        assert!(active.contains("work_plan_update_item"));
        assert!(!active.contains("work_order"));
    }

    struct RecordingAdvisor {
        seen: std::sync::Mutex<Vec<String>>,
        calls: std::sync::atomic::AtomicUsize,
        promote_first: Vec<String>,
        abstain: f64,
        fail: bool,
    }

    impl RecordingAdvisor {
        fn new(promote_first: Vec<String>) -> Self {
            Self {
                seen: std::sync::Mutex::new(Vec::new()),
                calls: std::sync::atomic::AtomicUsize::new(0),
                promote_first,
                abstain: 0.0,
                fail: false,
            }
        }

        fn seen_names(&self) -> Vec<String> {
            self.seen.lock().expect("seen names").clone()
        }

        fn call_count(&self) -> usize {
            self.calls.load(std::sync::atomic::Ordering::Relaxed)
        }
    }

    impl crate::tool_advisor::ToolAdvisor for RecordingAdvisor {
        fn score(
            &self,
            input: &crate::tool_advisor::ToolAdvisorInput,
        ) -> anyhow::Result<crate::tool_advisor::ToolAdvisorPrediction> {
            self.calls
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            *self.seen.lock().expect("record input") = input
                .candidates
                .iter()
                .map(|candidate| candidate.name.clone())
                .collect();
            if self.fail {
                return Err(anyhow::anyhow!("injected advisor failure"));
            }
            let mut ranked = Vec::new();
            for name in &self.promote_first {
                if input
                    .candidates
                    .iter()
                    .any(|candidate| &candidate.name == name)
                {
                    ranked.push(crate::tool_advisor::RankedCandidate {
                        name: name.clone(),
                        score: 1.0 - ranked.len() as f64 * 0.1,
                    });
                }
            }
            for candidate in &input.candidates {
                if !ranked.iter().any(|item| item.name == candidate.name) {
                    ranked.push(crate::tool_advisor::RankedCandidate {
                        name: candidate.name.clone(),
                        score: 0.05,
                    });
                }
            }
            Ok(crate::tool_advisor::ToolAdvisorPrediction {
                schema_version: crate::tool_advisor::PREDICTION_SCHEMA_VERSION,
                case_id: input.case_id.clone(),
                ranked,
                abstain_probability: Some(self.abstain),
                mode: "test".into(),
            })
        }
    }

    fn tool_definition(
        name: &str,
        description: &str,
        deferred: bool,
    ) -> crate::provider::ToolDefinition {
        crate::provider::ToolDefinition {
            name: name.into(),
            description: description.into(),
            parameters: serde_json::json!({"type": "object"}),
            defer_loading: deferred.then_some(true),
        }
    }

    fn deferred_from_surface(
        surface: &crate::agent::tool_surface::ResolvedToolSurface,
    ) -> Vec<crate::provider::ToolDefinition> {
        surface
            .definitions()
            .into_iter()
            .filter(|definition| definition.defer_loading == Some(true))
            .collect()
    }

    #[test]
    fn active_deferred_definitions_append_in_canonical_order_using_surface_aliases() {
        let aliases = std::collections::BTreeMap::from([
            ("mcp__wire_b".to_string(), "mcp__docs__b".to_string()),
            ("mcp__wire_a".to_string(), "mcp__docs__a".to_string()),
        ]);
        let surface = crate::agent::tool_surface::ResolvedToolSurface::resolve_with_aliases(
            vec![
                tool_definition("read", "read files", false),
                tool_definition("mcp__wire_b", "search b", true),
                tool_definition("mcp__wire_a", "search a", true),
            ],
            &std::collections::BTreeSet::new(),
            &std::collections::BTreeSet::new(),
            false,
            true,
            None,
            &aliases,
        )
        .expect("valid aliases");
        let deferred = deferred_from_surface(&surface);
        let selected = append_active_definitions(
            &surface,
            vec![tool_definition("read", "read files", false)],
            &deferred,
            &["mcp__docs__b".into(), "mcp__docs__a".into()],
        );
        assert_eq!(
            selected
                .iter()
                .map(|definition| definition.name.as_str())
                .collect::<Vec<_>>(),
            vec!["read", "mcp__wire_b", "mcp__wire_a"]
        );
        assert!(selected
            .iter()
            .all(|definition| definition.defer_loading.is_none()));
    }

    #[test]
    fn initial_limit_keeps_required_and_moves_other_tools_to_discovery() {
        let surface = crate::agent::tool_surface::ResolvedToolSurface::resolve(
            vec![
                tool_definition("read", "read files", false),
                tool_definition("tool_search", "find tools", false),
                tool_definition("extra", "extra capability", false),
            ],
            &std::collections::BTreeSet::new(),
            &std::collections::BTreeSet::new(),
            false,
            true,
            None,
        )
        .expect("valid surface");
        let mandatory =
            immediate_mandates(&surface, &[], &std::collections::BTreeSet::new(), "coder");
        let mut deferred = Vec::new();
        let immediate = apply_initial_tool_limit(
            surface.definitions(),
            &mut deferred,
            Some(0),
            &mandatory,
            &surface,
        );
        assert_eq!(
            immediate
                .iter()
                .map(|definition| definition.name.as_str())
                .collect::<Vec<_>>(),
            vec!["read", "tool_search"]
        );
        assert_eq!(deferred.len(), 1);
        assert_eq!(deferred[0].name, "extra");
    }

    #[test]
    fn discovery_metadata_bounds_mcp_description_and_uses_resolved_deferral() {
        let long_description = "d".repeat(2_000);
        let surface = crate::agent::tool_surface::ResolvedToolSurface::resolve(
            [crate::provider::ToolDefinition {
                name: "mcp__docs__search".into(),
                description: long_description,
                parameters: serde_json::json!({"type": "object"}),
                defer_loading: Some(true),
            }],
            &std::collections::BTreeSet::new(),
            &std::collections::BTreeSet::new(),
            false,
            true,
            None,
        )
        .expect("valid MCP surface");
        let catalog = crate::tool::catalog::ToolCatalog::new();
        let deferred = std::collections::BTreeSet::from(["mcp__docs__search".to_string()]);
        let metadata = discovery_metadata_for_surface(&surface, &catalog, &deferred);
        assert_eq!(metadata.len(), 1);
        assert_eq!(metadata[0].description.chars().count(), 1_024);
        assert!(metadata[0].defer_load);
        assert_eq!(metadata[0].disclosure, "deferred");
    }

    fn promote_config<'a>(
        advisor: &'a dyn crate::tool_advisor::ToolAdvisor,
        max_candidates: usize,
    ) -> PreturnDisclosureConfig<'a> {
        PreturnDisclosureConfig {
            advisor,
            mode: crate::tool_advisor::AdvisorMode::Promote,
            threshold: 0.5,
            max_promotions: 2,
            schema_budget: 16 * 1024,
            max_candidates,
        }
    }

    struct FixedDecisionEngine {
        target: String,
        calls: std::sync::atomic::AtomicUsize,
        rank: bool,
    }

    #[async_trait::async_trait]
    impl codegg_core::decision::DecisionEngine for FixedDecisionEngine {
        fn state(&self) -> codegg_core::decision::BackendState {
            codegg_core::decision::BackendState::Ready
        }

        fn capabilities(&self) -> codegg_core::decision::BackendCapabilities {
            codegg_core::decision::BackendCapabilities {
                binary: false,
                choice: false,
                score: false,
                rank: self.rank,
                max_options: 0,
                max_candidates: 16,
            }
        }

        async fn decide(
            &self,
            request: codegg_core::decision::DecisionRequest,
            _deadline: std::time::Instant,
        ) -> Result<codegg_core::decision::DecisionResponse, codegg_core::decision::DecisionError>
        {
            use codegg_core::decision::{
                DecisionAnswer, DecisionCandidate, DecisionProvenance, DecisionResponse,
                DecisionSpec, DecisionStatus, RankedDecisionCandidate,
            };
            self.calls
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let DecisionSpec::Rank { candidates, .. } = request.spec else {
                panic!("expected Rank request")
            };
            let candidates = candidates
                .into_iter()
                .map(|candidate: DecisionCandidate| RankedDecisionCandidate {
                    relevance: if candidate.id == self.target {
                        0.95
                    } else {
                        0.05
                    },
                    ranking_score: if candidate.id == self.target {
                        2.0
                    } else {
                        0.1
                    },
                    candidate_id: candidate.id,
                })
                .collect();
            Ok(DecisionResponse {
                request_id: request.request_id,
                schema_version: request.schema_version,
                status: DecisionStatus::Answered,
                answer: Some(DecisionAnswer::Rank { candidates }),
                provenance: DecisionProvenance {
                    backend: "request-preparation-test".into(),
                    model: None,
                    runtime_version: Some("test".into()),
                    latency_micros: 0,
                },
            })
        }
    }

    #[tokio::test]
    async fn request_preparation_uses_decision_rank_and_preserves_authority() {
        let surface = crate::agent::tool_surface::ResolvedToolSurface::resolve(
            vec![
                tool_definition("lsp_definition", "Find a symbol definition", true),
                tool_definition("secret_admin", "Delete every workspace", true),
            ],
            &std::collections::BTreeSet::new(),
            &std::collections::BTreeSet::from(["secret_admin".into()]),
            false,
            true,
            None,
        )
        .expect("resolved surface");
        let deferred = deferred_from_surface(&surface);
        let engine = Arc::new(FixedDecisionEngine {
            target: "lsp_definition".into(),
            calls: std::sync::atomic::AtomicUsize::new(0),
            rank: true,
        });
        let engine_trait: Arc<dyn codegg_core::decision::DecisionEngine> = engine.clone();
        let promoted = project_preturn_decision(
            &surface,
            &deferred,
            "find the definition of a symbol",
            PreturnDecisionConfig {
                engine: &engine_trait,
                timeout: std::time::Duration::from_millis(25),
                mode: crate::tool_advisor::AdvisorMode::Promote,
                threshold: 0.5,
                max_promotions: 2,
                schema_budget: 16 * 1024,
                max_candidates: 16,
            },
        )
        .await;
        assert_eq!(
            promoted,
            std::collections::BTreeSet::from(["lsp_definition".into()])
        );
        assert_eq!(engine.calls.load(std::sync::atomic::Ordering::Relaxed), 1);

        let unsupported = Arc::new(FixedDecisionEngine {
            target: "lsp_definition".into(),
            calls: std::sync::atomic::AtomicUsize::new(0),
            rank: false,
        });
        let unsupported_trait: Arc<dyn codegg_core::decision::DecisionEngine> = unsupported.clone();
        let none = project_preturn_decision(
            &surface,
            &deferred,
            "find the definition of a symbol",
            PreturnDecisionConfig {
                engine: &unsupported_trait,
                timeout: std::time::Duration::from_millis(25),
                mode: crate::tool_advisor::AdvisorMode::Promote,
                threshold: 0.5,
                max_promotions: 2,
                schema_budget: 16 * 1024,
                max_candidates: 16,
            },
        )
        .await;
        assert!(none.is_empty());
        assert_eq!(
            unsupported.calls.load(std::sync::atomic::Ordering::Relaxed),
            0
        );
    }

    #[test]
    fn late_position_deferred_tool_reaches_the_advisor() {
        // Nine immediate tools sort before the deferred target; the old
        // first-N truncation would have hidden it from the advisor.
        let mut definitions = Vec::new();
        for index in 0..9 {
            definitions.push(tool_definition(
                &format!("core_{index:02}"),
                "Unrelated scaffold maintenance",
                false,
            ));
        }
        definitions.push(tool_definition(
            "zzz_lsp_definition",
            "Jump to a symbol definition using language server semantics",
            true,
        ));
        let surface = crate::agent::tool_surface::ResolvedToolSurface::resolve(
            definitions,
            &std::collections::BTreeSet::new(),
            &std::collections::BTreeSet::new(),
            false,
            true,
            None,
        )
        .expect("resolved surface");
        let deferred = deferred_from_surface(&surface);
        let advisor = RecordingAdvisor::new(vec!["zzz_lsp_definition".into()]);
        let promoted = project_preturn_promotions(
            &surface,
            &deferred,
            "find the symbol definition",
            promote_config(&advisor, 4),
        );
        assert_eq!(
            promoted,
            std::collections::BTreeSet::from(["zzz_lsp_definition".into()])
        );
        assert_eq!(advisor.seen_names(), vec!["zzz_lsp_definition".to_string()]);
    }

    #[test]
    fn immediate_tools_do_not_consume_neural_candidate_slots() {
        let mut definitions = Vec::new();
        for index in 0..8 {
            definitions.push(tool_definition(
                &format!("core_{index:02}"),
                "Unrelated scaffold maintenance",
                false,
            ));
        }
        definitions.push(tool_definition(
            "deferred_a",
            "Unrelated scaffold maintenance",
            true,
        ));
        definitions.push(tool_definition(
            "deferred_b",
            "Unrelated scaffold maintenance",
            true,
        ));
        definitions.push(tool_definition(
            "zzz_relevant",
            "Jump to a symbol definition using language server semantics",
            true,
        ));
        let surface = crate::agent::tool_surface::ResolvedToolSurface::resolve(
            definitions,
            &std::collections::BTreeSet::new(),
            &std::collections::BTreeSet::new(),
            false,
            true,
            None,
        )
        .expect("resolved surface");
        let deferred = deferred_from_surface(&surface);
        let advisor = RecordingAdvisor::new(vec!["zzz_relevant".into()]);
        let promoted = project_preturn_promotions(
            &surface,
            &deferred,
            "find the symbol definition",
            promote_config(&advisor, 2),
        );
        assert_eq!(
            promoted,
            std::collections::BTreeSet::from(["zzz_relevant".into()])
        );
        let seen = advisor.seen_names();
        assert!(seen.contains(&"zzz_relevant".to_string()));
        assert!(seen.iter().all(|name| !name.starts_with("core_")));
        assert!(seen.len() <= 2);
    }

    #[test]
    fn large_deferred_catalog_preselects_the_relevant_late_candidate() {
        let mut definitions = vec![
            tool_definition("read", "Read files", false),
            tool_definition("grep", "Search literal text", false),
        ];
        for index in 0..10 {
            definitions.push(tool_definition(
                &format!("deferred_{index:02}"),
                "Unrelated scaffold maintenance",
                true,
            ));
        }
        definitions.push(tool_definition(
            "zzz_target",
            "Jump to a symbol definition using language server semantics",
            true,
        ));
        let surface = crate::agent::tool_surface::ResolvedToolSurface::resolve(
            definitions,
            &std::collections::BTreeSet::new(),
            &std::collections::BTreeSet::new(),
            false,
            true,
            None,
        )
        .expect("resolved surface");
        let deferred = deferred_from_surface(&surface);
        let advisor = RecordingAdvisor::new(vec!["zzz_target".into()]);
        let promoted = project_preturn_promotions(
            &surface,
            &deferred,
            "find the symbol definition",
            promote_config(&advisor, 3),
        );
        assert_eq!(
            promoted,
            std::collections::BTreeSet::from(["zzz_target".into()])
        );
        let seen = advisor.seen_names();
        assert!(seen.contains(&"zzz_target".to_string()));
        assert!(seen.len() <= 3);
    }

    #[test]
    fn preselection_tie_ordering_is_stable() {
        let definitions = vec![
            tool_definition("aaa_dup", "Jump to a symbol definition", true),
            tool_definition("zzz_dup", "Jump to a symbol definition", true),
        ];
        let surface = crate::agent::tool_surface::ResolvedToolSurface::resolve(
            definitions,
            &std::collections::BTreeSet::new(),
            &std::collections::BTreeSet::new(),
            false,
            true,
            None,
        )
        .expect("resolved surface");
        let deferred = deferred_from_surface(&surface);
        let first_advisor = RecordingAdvisor::new(vec!["aaa_dup".into(), "zzz_dup".into()]);
        project_preturn_promotions(
            &surface,
            &deferred,
            "find the symbol definition",
            promote_config(&first_advisor, 1),
        );
        let second_advisor = RecordingAdvisor::new(vec!["aaa_dup".into(), "zzz_dup".into()]);
        project_preturn_promotions(
            &surface,
            &deferred,
            "find the symbol definition",
            promote_config(&second_advisor, 1),
        );
        assert_eq!(first_advisor.seen_names(), second_advisor.seen_names());
        assert_eq!(first_advisor.seen_names().len(), 1);
    }

    #[test]
    fn denied_and_disabled_tools_never_enter_the_eligible_set() {
        for (denied, disabled) in [
            (
                std::collections::BTreeSet::from(["lsp_definition".to_string()]),
                std::collections::BTreeSet::new(),
            ),
            (
                std::collections::BTreeSet::new(),
                std::collections::BTreeSet::from(["lsp_definition".to_string()]),
            ),
        ] {
            let surface = crate::agent::tool_surface::ResolvedToolSurface::resolve(
                vec![
                    tool_definition("read", "Read files", false),
                    tool_definition("lsp_definition", "Jump to a symbol definition", true),
                ],
                &denied,
                &disabled,
                false,
                true,
                None,
            )
            .expect("resolved surface");
            assert!(surface
                .omissions
                .iter()
                .any(|omission| omission.canonical_name == "lsp_definition"));
            let deferred = deferred_from_surface(&surface);
            assert!(deferred
                .iter()
                .all(|definition| definition.name != "lsp_definition"));
            // Even an adversarial advisor ranking the denied tool first
            // cannot promote it: it never reaches the scorer.
            let advisor = RecordingAdvisor::new(vec!["lsp_definition".into()]);
            let promoted = project_preturn_promotions(
                &surface,
                &deferred,
                "find the symbol definition",
                promote_config(&advisor, 16),
            );
            assert!(promoted.is_empty());
            assert!(
                !advisor.seen_names().contains(&"lsp_definition".to_string()),
                "denied/disabled tool reached the advisor input"
            );
        }
    }

    #[test]
    fn required_tools_are_excluded_from_learned_promotion_candidates() {
        // `read` is required/never-reduce by surface construction.
        let surface = crate::agent::tool_surface::ResolvedToolSurface::resolve(
            vec![
                tool_definition("read", "Read files", true),
                tool_definition("lsp_definition", "Jump to a symbol definition", true),
            ],
            &std::collections::BTreeSet::new(),
            &std::collections::BTreeSet::new(),
            false,
            true,
            None,
        )
        .expect("resolved surface");
        assert!(surface
            .tools
            .iter()
            .find(|tool| tool.canonical_name == "read")
            .is_some_and(|tool| tool.required && tool.never_reduce));
        let deferred = deferred_from_surface(&surface);
        let advisor = RecordingAdvisor::new(vec!["read".into(), "lsp_definition".into()]);
        let promoted = project_preturn_promotions(
            &surface,
            &deferred,
            "find the symbol definition",
            promote_config(&advisor, 16),
        );
        assert_eq!(
            promoted,
            std::collections::BTreeSet::from(["lsp_definition".into()])
        );
        assert!(!advisor.seen_names().contains(&"read".to_string()));
    }

    #[test]
    fn plugin_wire_alias_mapping_survives_preselection() {
        let surface = crate::agent::tool_surface::ResolvedToolSurface::resolve_with_aliases(
            vec![
                tool_definition("read", "Read files", false),
                tool_definition("mcp__docs_search", "Search documentation pages", true),
            ],
            &std::collections::BTreeSet::new(),
            &std::collections::BTreeSet::new(),
            false,
            true,
            None,
            &std::collections::BTreeMap::from([(
                "mcp__docs_search".to_string(),
                "docs_search".to_string(),
            )]),
        )
        .expect("resolved surface");
        let deferred = deferred_from_surface(&surface);
        assert_eq!(deferred.len(), 1);
        assert_eq!(deferred[0].name, "mcp__docs_search");
        let advisor = RecordingAdvisor::new(vec!["docs_search".into()]);
        let promoted = project_preturn_promotions(
            &surface,
            &deferred,
            "search the documentation pages",
            promote_config(&advisor, 16),
        );
        assert_eq!(
            promoted,
            std::collections::BTreeSet::from(["docs_search".into()])
        );
        assert_eq!(advisor.seen_names(), vec!["docs_search".to_string()]);
    }

    #[test]
    fn unknown_textual_tool_enters_via_descriptor_relevance() {
        let mut definitions = Vec::new();
        for index in 0..6 {
            definitions.push(tool_definition(
                &format!("deferred_{index:02}"),
                "Unrelated scaffold maintenance",
                true,
            ));
        }
        definitions.push(tool_definition(
            "zorg_lattice",
            "Jump to a symbol definition using language server semantics",
            true,
        ));
        let surface = crate::agent::tool_surface::ResolvedToolSurface::resolve(
            definitions,
            &std::collections::BTreeSet::new(),
            &std::collections::BTreeSet::new(),
            false,
            true,
            None,
        )
        .expect("resolved surface");
        let deferred = deferred_from_surface(&surface);
        let advisor = RecordingAdvisor::new(vec!["zorg_lattice".into()]);
        let promoted = project_preturn_promotions(
            &surface,
            &deferred,
            "find the symbol definition",
            promote_config(&advisor, 3),
        );
        assert_eq!(
            promoted,
            std::collections::BTreeSet::from(["zorg_lattice".into()])
        );
    }

    #[test]
    fn empty_and_failed_preselection_leave_the_palette_unchanged() {
        let surface = crate::agent::tool_surface::ResolvedToolSurface::resolve(
            vec![
                tool_definition("read", "Read files", false),
                tool_definition("lsp_definition", "Jump to a symbol definition", true),
            ],
            &std::collections::BTreeSet::new(),
            &std::collections::BTreeSet::new(),
            false,
            true,
            None,
        )
        .expect("resolved surface");
        let deferred = deferred_from_surface(&surface);
        // Empty context short-circuits before the advisor is consulted.
        let advisor = RecordingAdvisor::new(vec!["lsp_definition".into()]);
        assert!(
            project_preturn_promotions(&surface, &deferred, "", promote_config(&advisor, 16),)
                .is_empty()
        );
        assert_eq!(advisor.call_count(), 0);
        // Advisor failure also leaves the palette unchanged.
        let failing = RecordingAdvisor {
            fail: true,
            ..RecordingAdvisor::new(vec!["lsp_definition".into()])
        };
        assert!(project_preturn_promotions(
            &surface,
            &deferred,
            "find the symbol definition",
            promote_config(&failing, 16),
        )
        .is_empty());
    }

    #[test]
    fn candidate_and_schema_budgets_apply_independently() {
        let definitions = vec![
            tool_definition(
                "aaa_first",
                "Jump to a symbol definition using language server semantics",
                true,
            ),
            tool_definition(
                "zzz_second",
                "Jump to a symbol definition using language server semantics",
                true,
            ),
        ];
        let surface = crate::agent::tool_surface::ResolvedToolSurface::resolve(
            definitions,
            &std::collections::BTreeSet::new(),
            &std::collections::BTreeSet::new(),
            false,
            true,
            None,
        )
        .expect("resolved surface");
        let deferred = deferred_from_surface(&surface);
        // The neural budget admits one candidate even though promotion would
        // allow two: at most one promotion is possible.
        let advisor = RecordingAdvisor::new(vec!["aaa_first".into(), "zzz_second".into()]);
        let promoted = project_preturn_promotions(
            &surface,
            &deferred,
            "find the symbol definition",
            promote_config(&advisor, 1),
        );
        assert_eq!(promoted.len(), 1);
        // A starved schema budget independently blocks promotion.
        let starved = PreturnDisclosureConfig {
            schema_budget: 1,
            ..promote_config(&advisor, 16)
        };
        assert!(project_preturn_promotions(
            &surface,
            &deferred,
            "find the symbol definition",
            starved,
        )
        .is_empty());
    }

    #[test]
    fn proactive_disclosure_promotes_only_final_deferred_surface_without_search() {
        let surface = crate::agent::tool_surface::ResolvedToolSurface::resolve(
            vec![
                crate::provider::ToolDefinition {
                    name: "read".into(),
                    description: "Read files".into(),
                    parameters: serde_json::json!({"type": "object"}),
                    defer_loading: None,
                },
                crate::provider::ToolDefinition {
                    name: "lsp_definition".into(),
                    description: "Jump to a symbol definition".into(),
                    parameters: serde_json::json!({"type": "object"}),
                    defer_loading: Some(true),
                },
            ],
            &std::collections::BTreeSet::new(),
            &std::collections::BTreeSet::new(),
            false,
            true,
            None,
        )
        .expect("resolved surface");
        let deferred = surface
            .definitions()
            .into_iter()
            .filter(|definition| definition.defer_loading == Some(true))
            .collect::<Vec<_>>();
        let advisor = RecordingAdvisor::new(vec!["lsp_definition".into()]);
        assert!(project_preturn_promotions(
            &surface,
            &deferred,
            "find the symbol definition",
            PreturnDisclosureConfig {
                advisor: &advisor,
                mode: crate::tool_advisor::AdvisorMode::Off,
                threshold: 0.5,
                max_promotions: 2,
                schema_budget: 16 * 1024,
                max_candidates: 16,
            },
        )
        .is_empty());
        let promoted = project_preturn_promotions(
            &surface,
            &deferred,
            "find the symbol definition",
            PreturnDisclosureConfig {
                advisor: &advisor,
                mode: crate::tool_advisor::AdvisorMode::Promote,
                threshold: 0.5,
                max_promotions: 2,
                schema_budget: 16 * 1024,
                max_candidates: 16,
            },
        );
        assert_eq!(
            promoted,
            std::collections::BTreeSet::from(["lsp_definition".into()])
        );
        assert!(!promoted.contains("not_on_surface"));

        assert!(project_preturn_promotions(
            &surface,
            &deferred,
            "find the symbol definition",
            PreturnDisclosureConfig {
                advisor: &advisor,
                mode: crate::tool_advisor::AdvisorMode::Observe,
                threshold: 0.5,
                max_promotions: 2,
                schema_budget: 16 * 1024,
                max_candidates: 16,
            },
        )
        .is_empty());
        assert!(project_preturn_promotions(
            &surface,
            &deferred,
            "find the symbol definition",
            PreturnDisclosureConfig {
                advisor: &advisor,
                mode: crate::tool_advisor::AdvisorMode::Promote,
                threshold: 0.5,
                max_promotions: 2,
                schema_budget: 1,
                max_candidates: 16,
            },
        )
        .is_empty());
        let mut abstaining_advisor = RecordingAdvisor::new(vec!["lsp_definition".into()]);
        abstaining_advisor.abstain = 0.9;
        assert!(project_preturn_promotions(
            &surface,
            &deferred,
            "find the symbol definition",
            PreturnDisclosureConfig {
                advisor: &abstaining_advisor,
                mode: crate::tool_advisor::AdvisorMode::Promote,
                threshold: 0.5,
                max_promotions: 2,
                schema_budget: 16 * 1024,
                max_candidates: 16,
            },
        )
        .is_empty());
    }

    /// A request pre-seeded as if agent config / model profile already
    /// configured thinking, so precedence is observable.
    fn request_with_thinking_configured() -> ChatRequest {
        ChatRequest {
            messages: Vec::new(),
            model: "test/model".to_string(),
            tools: None,
            system: None,
            temperature: None,
            top_p: None,
            max_tokens: None,
            response_format: None,
            // Both set, as if agent config and model profile both configured
            // thinking: the explicit choice must still win over these.
            reasoning_effort: Some("high".to_string()),
            thinking_budget: Some(8192),
            context: Default::default(),
        }
    }

    #[test]
    fn reasoning_effort_choice_overrides_a_configured_budget() {
        use crate::protocol::core::ReasoningOverride;
        let mut request = request_with_thinking_configured();
        AgentLoop::apply_reasoning_choice(
            &mut request,
            ReasoningOverride::Effort {
                level: "low".to_string(),
            },
        );
        assert_eq!(request.reasoning_effort.as_deref(), Some("low"));
        assert_eq!(
            request.thinking_budget, None,
            "effort and budget are mutually exclusive; leaving both would make \
             the wire encoder pick budget over the user's choice"
        );
    }

    #[test]
    fn reasoning_budget_choice_overrides_a_configured_effort() {
        use crate::protocol::core::ReasoningOverride;
        let mut request = request_with_thinking_configured();
        AgentLoop::apply_reasoning_choice(&mut request, ReasoningOverride::Budget { tokens: 2048 });
        assert_eq!(request.thinking_budget, Some(2048));
        assert_eq!(request.reasoning_effort, None);
    }

    #[test]
    fn reasoning_off_clears_both_configured_fields() {
        use crate::protocol::core::ReasoningOverride;
        let mut request = request_with_thinking_configured();
        AgentLoop::apply_reasoning_choice(&mut request, ReasoningOverride::Off);
        assert_eq!(
            (request.reasoning_effort, request.thinking_budget),
            (None, None),
            "Off must clear both, or the model keeps thinking anyway"
        );
    }

    #[test]
    fn reasoning_off_marks_the_request_as_an_explicit_disable() {
        use crate::protocol::core::ReasoningOverride;
        let mut request = request_with_thinking_configured();
        let unset = request.context.reasoning;
        AgentLoop::apply_reasoning_choice(&mut request, ReasoningOverride::Off);
        assert_eq!(
            request.context.reasoning,
            ReasoningControl::Disabled,
            "Off must mark the request as an explicit disable. Clearing the selection \
             alone is indistinguishable from no preference on the wire."
        );
        assert_ne!(
            request.context.reasoning, unset,
            "an explicit disable must be distinguishable from an unset request"
        );
    }

    #[test]
    fn an_explicit_selection_leaves_the_request_unmarked() {
        use crate::protocol::core::ReasoningOverride;
        let mut effort_request = request_with_thinking_configured();
        AgentLoop::apply_reasoning_choice(
            &mut effort_request,
            ReasoningOverride::Effort {
                level: "low".to_string(),
            },
        );
        assert_eq!(
            effort_request.context.reasoning,
            ReasoningControl::Unspecified,
            "a concrete selection is not an explicit disable"
        );

        let mut budget_request = request_with_thinking_configured();
        AgentLoop::apply_reasoning_choice(
            &mut budget_request,
            ReasoningOverride::Budget { tokens: 2048 },
        );
        assert_eq!(
            budget_request.context.reasoning,
            ReasoningControl::Unspecified,
            "a concrete selection is not an explicit disable"
        );
    }

    struct LoopTestProvider(&'static str);

    #[async_trait::async_trait]
    impl crate::provider::Provider for LoopTestProvider {
        fn id(&self) -> &str {
            self.0
        }

        fn name(&self) -> &str {
            self.0
        }

        fn clone_box(&self) -> Box<dyn crate::provider::Provider> {
            Box::new(Self(self.0))
        }

        async fn stream(
            &self,
            _request: &crate::provider::ChatRequest,
        ) -> Result<crate::provider::EventStream, crate::provider::ProviderError> {
            Ok(Box::pin(futures_util::stream::empty()))
        }

        async fn models(
            &self,
        ) -> Result<Vec<crate::provider::ModelInfo>, crate::provider::ProviderError> {
            Ok(Vec::new())
        }
    }

    fn deferral_config(defer_loading: bool, max_initial_tools: Option<usize>) -> Config {
        Config {
            tool_deferral: Some(ToolDeferralConfig {
                defer_loading: Some(defer_loading),
                always_loaded: None,
                search_mode: None,
                max_initial_tools,
            }),
            ..Default::default()
        }
    }

    fn mock_mcp_with_docs_search() -> Arc<tokio::sync::RwLock<crate::mcp::McpService>> {
        let mut service = crate::mcp::McpService::new();
        service.register_mock_server(
            "docs",
            vec![crate::mcp::McpTool {
                name: "search".to_string(),
                description: "Search documentation pages".to_string(),
                input_schema: serde_json::json!({
                    "type": "object",
                    "properties": {"query": {"type": "string"}},
                    "required": ["query"]
                }),
                server: "docs".to_string(),
                ..Default::default()
            }],
            Box::new(
                |_tool: &str, _args: serde_json::Value| -> Result<String, crate::error::McpError> {
                    Ok("ok".to_string())
                },
            ),
        );
        Arc::new(tokio::sync::RwLock::new(service))
    }

    fn test_loop(
        provider_id: &'static str,
        config: Config,
        mcp: Option<Arc<tokio::sync::RwLock<crate::mcp::McpService>>>,
    ) -> AgentLoop {
        let workspace_root = std::env::current_dir().expect("test workspace root");
        let registry = crate::tool::ToolRegistry::with_options(crate::tool::ToolRegistryOptions {
            workspace_root: Some(workspace_root.clone()),
            working_directory: Some(workspace_root.clone()),
            ..Default::default()
        });
        let permission_checker = crate::permission::PermissionChecker::new(Some(&config), None);
        AgentLoop::new(
            Vec::new(),
            Box::new(LoopTestProvider(provider_id)),
            permission_checker,
            registry,
            config,
            mcp,
            None,
            Arc::new(crate::context::InMemoryArtifactStore::new()),
            workspace_root,
            "progressive-disclosure-test".to_string(),
            None,
            None,
        )
    }

    fn test_profile() -> crate::model_profile::types::ResolvedModelProfile {
        crate::model_profile::resolve::infer_builtin_profile("openai/gpt-5")
    }

    fn configure_curated(agent_loop: &mut AgentLoop, config: &Config) {
        let profile = test_profile();
        let mut policy = crate::agent::policy::ExecutionPolicy::from_profile(&profile, config);
        policy.initial_tool_mode = crate::agent::policy::ToolExposureMode::Curated;
        policy.disabled_tools = None;
        agent_loop.set_execution_policy(policy);
    }

    fn empty_request() -> ChatRequest {
        ChatRequest {
            messages: Vec::new(),
            model: "openai/gpt-5".to_string(),
            tools: None,
            system: None,
            temperature: None,
            top_p: None,
            max_tokens: None,
            response_format: None,
            thinking_budget: None,
            reasoning_effort: None,
            context: Default::default(),
        }
    }

    async fn tool_search_output(
        agent_loop: &AgentLoop,
        input: serde_json::Value,
    ) -> serde_json::Value {
        let search = agent_loop
            .services
            .tool_registry
            .get("tool_search")
            .expect("tool_search registered");
        let output = search.execute(input).await.expect("tool_search execution");
        serde_json::from_str(&output).expect("tool_search json")
    }

    fn cache_identity(agent_loop: &AgentLoop) -> String {
        agent_loop
            .services
            .tool_def_cache
            .as_ref()
            .expect("tool definition cache populated")
            .3
            .clone()
    }

    #[tokio::test]
    async fn non_native_provider_applies_exact_lookup_on_the_next_request() {
        let config = deferral_config(true, None);
        let mut agent_loop = test_loop("openai", config.clone(), Some(mock_mcp_with_docs_search()));
        configure_curated(&mut agent_loop, &config);
        let profile = test_profile();
        let mut request = empty_request();

        agent_loop
            .rebuild_tool_definitions(&mut request, &profile)
            .await;
        let initial = request.tools.clone().expect("initial tools");
        assert!(initial.iter().any(|definition| definition.name == "read"));
        assert!(initial
            .iter()
            .any(|definition| definition.name == "tool_search"));
        assert!(!initial
            .iter()
            .any(|definition| definition.name == "mcp__docs__search"));
        assert!(initial
            .iter()
            .all(|definition| definition.defer_loading.is_none()));

        let deferred_native: Vec<String> = agent_loop
            .services
            .tool_registry
            .catalog()
            .deferred_tools()
            .into_iter()
            .map(|metadata| metadata.name)
            .filter(|name| name != "tool_search" && name != "read")
            .collect();
        assert!(
            !deferred_native.is_empty(),
            "default registry should carry deferred native tools"
        );
        for name in &deferred_native {
            assert!(
                !initial.iter().any(|definition| &definition.name == name),
                "{name} must remain omitted on a non-native provider until activated"
            );
        }

        let broad =
            tool_search_output(&agent_loop, serde_json::json!({"query": "documentation"})).await;
        assert!(broad["tools"]
            .as_array()
            .expect("broad tools")
            .iter()
            .any(|tool| tool["name"] == "mcp__docs__search"));
        assert!(agent_loop
            .services
            .tool_registry
            .tool_search_session()
            .snapshot()
            .pending
            .is_empty());
        agent_loop
            .refresh_tool_definitions_for_request(&mut request, &profile)
            .await;
        let after_broad = request.tools.clone().expect("tools after broad search");
        assert!(!after_broad
            .iter()
            .any(|definition| definition.name == "mcp__docs__search"));

        let exact = tool_search_output(
            &agent_loop,
            serde_json::json!({"name": "mcp__docs__search", "detail": "schema"}),
        )
        .await;
        assert_eq!(exact["activation"], "queued_for_next_request");
        assert_eq!(
            exact["tools"][0]["parameters"]["properties"]["query"]["type"],
            "string"
        );
        let native_deferred = agent_loop
            .services
            .tool_registry
            .tool_search_session()
            .metadata()
            .expect("discovery view")
            .into_iter()
            .find(|metadata| metadata.defer_load && !metadata.name.starts_with("mcp__"))
            .map(|metadata| metadata.name)
            .expect("a native deferred tool in the discovery view");
        let native_exact = tool_search_output(
            &agent_loop,
            serde_json::json!({"name": native_deferred, "detail": "schema"}),
        )
        .await;
        assert_eq!(native_exact["activation"], "queued_for_next_request");

        agent_loop
            .refresh_tool_definitions_for_request(&mut request, &profile)
            .await;
        let after_exact = request.tools.clone().expect("tools after activation");
        let mcp_definition = after_exact
            .iter()
            .find(|definition| definition.name == "mcp__docs__search")
            .expect("activated MCP definition present");
        assert_eq!(mcp_definition.defer_loading, None);
        assert!(after_exact
            .iter()
            .any(|definition| definition.name == native_deferred
                && definition.defer_loading.is_none()));
        assert!(after_exact
            .iter()
            .all(|definition| definition.defer_loading.is_none()));
        assert_eq!(
            after_exact
                .iter()
                .filter(|definition| definition.name == "mcp__docs__search")
                .count(),
            1
        );
        let active = agent_loop
            .services
            .tool_registry
            .tool_search_session()
            .snapshot()
            .active;
        assert!(active.contains(&"mcp__docs__search".to_string()));
        assert!(active.contains(&native_deferred));

        agent_loop
            .refresh_tool_definitions_for_request(&mut request, &profile)
            .await;
        let repeated = request.tools.clone().expect("repeated tools");
        assert_eq!(
            repeated
                .iter()
                .filter(|definition| definition.name == "mcp__docs__search")
                .count(),
            1
        );
        let other = test_loop(
            "openai",
            deferral_config(true, None),
            Some(mock_mcp_with_docs_search()),
        );
        assert!(other
            .services
            .tool_registry
            .tool_search_session()
            .snapshot()
            .active
            .is_empty());
        assert!(other
            .services
            .tool_registry
            .tool_search_session()
            .snapshot()
            .pending
            .is_empty());
    }

    #[tokio::test]
    async fn activated_mcp_tool_executes_through_existing_permission_boundary() {
        let mut config = deferral_config(true, None);
        config.permission = Some(crate::config::schema::PermissionConfig {
            tools: Some(std::collections::HashMap::from([(
                "mcp__docs__search".to_string(),
                "allow".to_string(),
            )])),
            ..Default::default()
        });
        let mut agent_loop = test_loop("openai", config.clone(), Some(mock_mcp_with_docs_search()));
        configure_curated(&mut agent_loop, &config);
        let profile = test_profile();
        let mut request = empty_request();
        agent_loop
            .rebuild_tool_definitions(&mut request, &profile)
            .await;

        let exact = tool_search_output(
            &agent_loop,
            serde_json::json!({"name": "mcp__docs__search", "detail": "schema"}),
        )
        .await;
        assert_eq!(exact["activation"], "queued_for_next_request");
        agent_loop
            .refresh_tool_definitions_for_request(&mut request, &profile)
            .await;
        assert!(request
            .tools
            .as_ref()
            .expect("tools")
            .iter()
            .any(|definition| definition.name == "mcp__docs__search"));

        let results = crate::agent::tool_batch::ToolBatchExecutor::new(&mut agent_loop, None)
            .execute(&[crate::provider::ToolCall {
                id: std::sync::Arc::new("call-1".to_string()),
                name: std::sync::Arc::new("mcp__docs__search".to_string()),
                arguments: serde_json::json!({"query": "page"}),
            }])
            .await
            .expect("tool batch execution");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].0, "call-1");
        assert_eq!(
            results[0].1.status,
            crate::agent::progress_recovery::ToolExecutionStatus::Success
        );
        assert_eq!(results[0].1.model_text, "ok");
    }

    #[tokio::test]
    async fn native_provider_preserves_deferral_flags_and_rollback_restores_immediate_surface() {
        let config = deferral_config(true, None);
        let mut native = test_loop(
            "anthropic",
            config.clone(),
            Some(mock_mcp_with_docs_search()),
        );
        configure_curated(&mut native, &config);
        let definitions = native.test_build_tool_definitions().await;
        let mcp_definition = definitions
            .iter()
            .find(|definition| definition.name == "mcp__docs__search")
            .expect("native provider keeps deferred MCP definitions on the wire");
        assert_eq!(mcp_definition.defer_loading, Some(true));
        assert_eq!(
            definitions
                .iter()
                .find(|definition| definition.name == "read")
                .expect("read present")
                .defer_loading,
            None
        );

        native.services.config.tool_deferral = Some(ToolDeferralConfig {
            defer_loading: Some(false),
            always_loaded: None,
            search_mode: None,
            max_initial_tools: None,
        });
        let rollback = native.test_build_tool_definitions().await;
        let mcp_rollback = rollback
            .iter()
            .find(|definition| definition.name == "mcp__docs__search")
            .expect("rollback sends all authorized tools");
        assert_eq!(mcp_rollback.defer_loading, None);
        assert!(rollback
            .iter()
            .all(|definition| definition.defer_loading.is_none()));

        let non_native_config = deferral_config(false, None);
        let mut non_native = test_loop(
            "openai",
            non_native_config.clone(),
            Some(mock_mcp_with_docs_search()),
        );
        configure_curated(&mut non_native, &non_native_config);
        let non_native_rollback = non_native.test_build_tool_definitions().await;
        assert!(non_native_rollback
            .iter()
            .any(|definition| definition.name == "mcp__docs__search"));
        assert!(non_native_rollback
            .iter()
            .all(|definition| definition.defer_loading.is_none()));
    }

    #[tokio::test]
    async fn plan_mode_revokes_activation_and_requires_a_fresh_lookup() {
        let config = deferral_config(true, None);
        let mut agent_loop = test_loop("openai", config.clone(), Some(mock_mcp_with_docs_search()));
        configure_curated(&mut agent_loop, &config);
        let profile = test_profile();
        let mut request = empty_request();

        agent_loop
            .rebuild_tool_definitions(&mut request, &profile)
            .await;
        let initial_cache = cache_identity(&agent_loop);
        let exact = tool_search_output(
            &agent_loop,
            serde_json::json!({"name": "mcp__docs__search", "detail": "schema"}),
        )
        .await;
        assert_eq!(exact["activation"], "queued_for_next_request");
        agent_loop
            .refresh_tool_definitions_for_request(&mut request, &profile)
            .await;
        assert!(request
            .tools
            .as_ref()
            .expect("tools")
            .iter()
            .any(|definition| definition.name == "mcp__docs__search"));
        let active_cache = cache_identity(&agent_loop);
        assert_ne!(initial_cache, active_cache);
        assert_eq!(
            agent_loop
                .services
                .tool_registry
                .tool_search_session()
                .snapshot()
                .active,
            vec!["mcp__docs__search"]
        );

        agent_loop.state.plan_mode = true;
        agent_loop
            .refresh_tool_definitions_for_request(&mut request, &profile)
            .await;
        assert!(!request
            .tools
            .as_ref()
            .expect("tools")
            .iter()
            .any(|definition| definition.name == "mcp__docs__search"));
        assert!(agent_loop
            .services
            .tool_registry
            .tool_search_session()
            .snapshot()
            .active
            .is_empty());
        let revoked_cache = cache_identity(&agent_loop);
        assert_ne!(active_cache, revoked_cache);

        agent_loop.state.plan_mode = false;
        agent_loop
            .refresh_tool_definitions_for_request(&mut request, &profile)
            .await;
        assert!(!request
            .tools
            .as_ref()
            .expect("tools")
            .iter()
            .any(|definition| definition.name == "mcp__docs__search"));
        assert!(agent_loop
            .services
            .tool_registry
            .tool_search_session()
            .snapshot()
            .active
            .is_empty());

        let fresh = tool_search_output(
            &agent_loop,
            serde_json::json!({"name": "mcp__docs__search", "detail": "schema"}),
        )
        .await;
        assert_eq!(fresh["activation"], "queued_for_next_request");
        agent_loop
            .refresh_tool_definitions_for_request(&mut request, &profile)
            .await;
        assert!(request
            .tools
            .as_ref()
            .expect("tools")
            .iter()
            .any(|definition| definition.name == "mcp__docs__search"));
    }

    #[tokio::test]
    async fn max_initial_tools_keeps_required_tools_and_appends_activations() {
        let config = deferral_config(true, Some(2));
        let mut agent_loop = test_loop("openai", config.clone(), Some(mock_mcp_with_docs_search()));
        configure_curated(&mut agent_loop, &config);
        let profile = test_profile();
        let mut request = empty_request();

        agent_loop
            .rebuild_tool_definitions(&mut request, &profile)
            .await;
        let initial = request.tools.clone().expect("initial tools");
        let initial_names: Vec<&str> = initial
            .iter()
            .map(|definition| definition.name.as_str())
            .collect();
        assert_eq!(initial_names, vec!["read", "tool_search"]);

        let exact = tool_search_output(
            &agent_loop,
            serde_json::json!({"name": "mcp__docs__search", "detail": "schema"}),
        )
        .await;
        assert_eq!(exact["activation"], "queued_for_next_request");
        agent_loop
            .refresh_tool_definitions_for_request(&mut request, &profile)
            .await;
        let activated = request.tools.clone().expect("activated tools");
        let names: Vec<&str> = activated
            .iter()
            .map(|definition| definition.name.as_str())
            .collect();
        assert!(names.contains(&"read"));
        assert!(names.contains(&"tool_search"));
        assert!(names.contains(&"mcp__docs__search"));
        assert_eq!(names.len(), 3);
    }

    #[test]
    fn mcp_definitions_obey_palette_projection_and_disabled_filter() {
        let config = deferral_config(true, None);
        let mut agent_loop = test_loop("openai", config.clone(), Some(mock_mcp_with_docs_search()));
        let profile = test_profile();
        let mut policy = crate::agent::policy::ExecutionPolicy::from_profile(&profile, &config);
        policy.initial_tool_mode = crate::agent::policy::ToolExposureMode::Curated;
        policy.disabled_tools = None;
        agent_loop.set_execution_policy(policy);
        let mcp_definition = crate::provider::ToolDefinition {
            name: "mcp__docs__search".to_string(),
            description: "Search documentation pages".to_string(),
            parameters: serde_json::json!({"type": "object"}),
            defer_loading: None,
        };
        let projected = agent_loop.apply_tool_exposure_filter(
            &std::collections::BTreeSet::new(),
            vec![mcp_definition.clone()],
        );
        assert_eq!(projected[0].defer_loading, Some(true));

        let mut disabled_policy =
            crate::agent::policy::ExecutionPolicy::from_profile(&profile, &config);
        disabled_policy.initial_tool_mode = crate::agent::policy::ToolExposureMode::Curated;
        disabled_policy.disabled_tools = Some(vec!["mcp__docs__search".to_string()]);
        agent_loop.set_execution_policy(disabled_policy);
        let filtered = agent_loop
            .apply_tool_exposure_filter(&std::collections::BTreeSet::new(), vec![mcp_definition]);
        assert!(filtered.is_empty());
    }

    #[test]
    fn immediate_mandates_include_required_always_loaded_role_and_promoted_tools() {
        let surface = crate::agent::tool_surface::ResolvedToolSurface::resolve(
            vec![
                tool_definition("read", "read files", false),
                tool_definition("security", "security analysis", true),
                tool_definition("research", "research task", true),
                tool_definition("review", "review changes", true),
            ],
            &std::collections::BTreeSet::new(),
            &std::collections::BTreeSet::new(),
            false,
            true,
            None,
        )
        .expect("resolved surface");
        let always_loaded = vec!["security".to_string()];
        let promoted = std::collections::BTreeSet::from(["review".to_string()]);
        let mandates = immediate_mandates(&surface, &always_loaded, &promoted, "research");
        assert!(mandates.contains("read"));
        assert!(mandates.contains("security"));
        assert!(mandates.contains("research"));
        assert!(mandates.contains("review"));
    }
}
