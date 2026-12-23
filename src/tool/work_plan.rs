//! Bounded model-facing WorkPlan tools.
//!
//! `work_plan_get` is the compact read surface: it defaults to the
//! current/actionable slice and supports bounded pagination/lookup for larger
//! plans. `work_plan_update_item` is the narrow mutation surface: it requires
//! the expected item revision, validates status/dependency transitions,
//! permits progress notes (`next_action`) and blocker updates, and forbids
//! direct fabrication of host evidence, immutable objective provenance, and
//! dependency rewrites. Stale writers receive explicit conflicts.

use async_trait::async_trait;
use sqlx::SqlitePool;

use crate::error::ToolError;
use crate::tool::{Tool, ToolCategory};
use codegg_core::work_plan::{
    lookup_item_summary, project_work_plan, WorkItemId, WorkItemStatus, WorkPlanId,
    WorkPlanProjectionParams, WorkPlanStore,
};

fn parse_status(value: &str) -> Option<WorkItemStatus> {
    WorkItemStatus::parse(value)
}

fn work_plan_snapshot(
    plan: &codegg_core::work_plan::WorkPlan,
    actionable_count: usize,
    blocked_count: usize,
    in_progress_count: usize,
    assessment: &codegg_core::work_plan::WorkPlanCompletionAssessment,
    items: &[codegg_core::work_plan::WorkItem],
) -> codegg_core::bus::events::WorkPlanSnapshot {
    let objective_preview: String = plan.objective.chars().take(200).collect();
    codegg_core::bus::events::WorkPlanSnapshot {
        plan_id: plan.id.as_str().to_string(),
        revision: plan.revision,
        status: plan.status.as_str().to_string(),
        objective_preview,
        current_phase: plan.current_phase.clone(),
        current_item_id: plan
            .current_item_id
            .as_ref()
            .map(|id| id.as_str().to_string()),
        total_items: 0,
        actionable_count,
        blocked_count,
        in_progress_count,
        assessment: assessment.reason_code().to_string(),
        updated_at_ms: plan.updated_at.timestamp_millis(),
        // The daemon owns the plan and publishes it, so the
        // published plan carries the items a frontend renders.
        items: items
            .iter()
            .take(64)
            .map(|item| codegg_core::bus::events::WorkPlanItemSnapshot {
                item_id: item.id.as_str().to_string(),
                description: item.description.chars().take(400).collect(),
                status: item.status.as_str().to_string(),
                blocker: item.blocker.clone(),
                next_action: item.next_action.clone(),
            })
            .collect(),
    }
}

fn publish_work_plan(
    session_id: &str,
    plan: &codegg_core::work_plan::WorkPlan,
    items: &[codegg_core::work_plan::WorkItem],
    assessment: &codegg_core::work_plan::WorkPlanCompletionAssessment,
) {
    use codegg_core::work_plan::WorkItemStatus as ItemStatus;
    let actionable = items
        .iter()
        .filter(|item| matches!(item.status, ItemStatus::Pending | ItemStatus::Actionable))
        .count();
    let mut snapshot = work_plan_snapshot(
        plan,
        actionable,
        items
            .iter()
            .filter(|item| item.status == ItemStatus::Blocked)
            .count(),
        items
            .iter()
            .filter(|item| item.status == ItemStatus::InProgress)
            .count(),
        assessment,
        items,
    );
    snapshot.total_items = items.len();
    crate::bus::global::GlobalEventBus::publish(crate::bus::events::AppEvent::WorkPlanUpdated {
        session_id: session_id.to_string(),
        plan: snapshot,
    });
}

pub struct WorkPlanGetTool {
    pool: SqlitePool,
    session_id: String,
}

impl WorkPlanGetTool {
    pub fn new(pool: SqlitePool, session_id: String) -> Self {
        Self { pool, session_id }
    }
}

#[async_trait]
impl Tool for WorkPlanGetTool {
    fn remote_class(&self) -> crate::tool::RemoteToolClass {
        crate::tool::RemoteToolClass::CoordinatorOnly
    }

    fn name(&self) -> &str {
        "work_plan_get"
    }

    fn causal_contract(&self) -> Option<crate::tool_advisor::causal_frontier::ToolCausalContract> {
        crate::tool_advisor::causal_frontier::native_causal_contract("work_plan_get")
    }

    fn description(&self) -> &str {
        "Router: use work_plan_get for the actionable slice + revision; no active plan means use todowrite. Read the durable WorkPlan projection: current/actionable items by default with bounded pagination. Canonical map: goal = session intent, work_plan = actionable slice + revision, work_order = future-session queue, todowrite = in-turn steps. See the planning skill decision table."
    }

    fn parameters(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "plan_id": { "type": "string", "description": "Optional plan id (defaults to the active session plan)" },
                "item_id": { "type": "string", "description": "Optional single item lookup (wi_ id)" },
                "offset": { "type": "integer", "minimum": 0, "maximum": 64, "description": "Pagination offset into the actionable slice. Whole-valued floats (e.g. 5.0) are coerced to that integer; fractional values fail validation." },
                "limit": { "type": "integer", "minimum": 1, "maximum": 8, "description": "Maximum items to return. Whole-valued floats (e.g. 5.0) are coerced to that integer; fractional values fail validation." },
                "include_completed": { "type": "boolean" }
            }
        })
    }

    fn category(&self) -> ToolCategory {
        ToolCategory::ReadOnly
    }

    async fn execute(&self, input: serde_json::Value) -> Result<String, ToolError> {
        let store = WorkPlanStore::new(self.pool.clone());
        let plan = if let Some(plan_id) = input.get("plan_id").and_then(|value| value.as_str()) {
            let id = WorkPlanId(plan_id.to_string());
            store
                .get(&id)
                .await
                .map_err(|error| ToolError::Execution(error.to_string()))?
                .ok_or_else(|| ToolError::Execution("work plan not found".to_string()))?
        } else {
            let active = store
                .active_for_session(&self.session_id)
                .await
                .map_err(|error| ToolError::Execution(error.to_string()))?;
            match active {
                Some(plan) => plan,
                None => {
                    return Ok(serde_json::json!({
                        "active": false,
                        "plan_id": serde_json::Value::Null,
                        "total_items": 0,
                        "completed_items": 0,
                        "actionable_count": 0,
                        "blocked_count": 0,
                        "in_progress_count": 0,
                        "items": Vec::<serde_json::Value>::new(),
                        "truncated": false,
                        "hint": "use todowrite for in-turn steps",
                    })
                    .to_string());
                }
            }
        };
        if plan.session_id != self.session_id {
            return Err(ToolError::Execution(
                "work plan belongs to a different session".to_string(),
            ));
        }
        let items = store
            .list_items(&plan.id)
            .await
            .map_err(|error| ToolError::Execution(error.to_string()))?;

        if let Some(item_id) = input.get("item_id").and_then(|value| value.as_str()) {
            let lookup = WorkItemId(item_id.to_string());
            let summary = lookup_item_summary(&items, &lookup)
                .ok_or_else(|| ToolError::Execution("work item not found".to_string()))?;
            // Display reads go through engine selection; adapter
            // failures surface as tool errors (fail-closed display).
            let workspace_root =
                crate::work_plan_eggplan::session_workspace_root(&self.pool, &self.session_id)
                    .await;
            let backed = crate::work_plan_eggplan::assess_with_engine(
                &self.pool,
                workspace_root.as_deref(),
                &plan,
                &items,
            )
            .await
            .map_err(|error| ToolError::Execution(error.to_string()))?;
            let assessment = backed.assessment;
            return Ok(serde_json::json!({
                "plan_id": plan.id.as_str(),
                "plan_revision": plan.revision,
                "plan_status": plan.status.as_str(),
                "assessment": assessment.reason_code(),
                "item": summary,
            })
            .to_string());
        }

        // F1: whole-valued floats coerce (5.0 -> 5) via the shared
        // tolerant parser; absent or unparseable values keep the defaults.
        let (offset, limit) = bounded_offset_limit(&input);
        let include_completed = input
            .get("include_completed")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let params = WorkPlanProjectionParams {
            offset,
            limit,
            include_completed,
        };
        let projection = project_work_plan(&plan, &items, &params);
        let workspace_root =
            crate::work_plan_eggplan::session_workspace_root(&self.pool, &self.session_id).await;
        let backed = crate::work_plan_eggplan::assess_with_engine(
            &self.pool,
            workspace_root.as_deref(),
            &plan,
            &items,
        )
        .await
        .map_err(|error| ToolError::Execution(error.to_string()))?;
        let assessment = backed.assessment;
        Ok(serde_json::json!({
            "plan_id": projection.plan_id.as_str(),
            "plan_revision": projection.revision,
            "plan_status": projection.status.as_str(),
            "objective_preview": projection.objective_preview,
            "current_phase": projection.current_phase,
            "current_item_id": projection.current_item_id.as_ref().map(|id| id.as_str()),
            "total_items": projection.total_items,
            "completed_items": projection.completed_items,
            "actionable_count": projection.actionable_count,
            "blocked_count": projection.blocked_count,
            "in_progress_count": projection.in_progress_count,
            "assessment": assessment.reason_code(),
            "items": projection.items,
            "truncated": projection.truncated,
        })
        .to_string())
    }
}

pub struct WorkPlanUpdateItemTool {
    pool: SqlitePool,
    session_id: String,
}

impl WorkPlanUpdateItemTool {
    pub fn new(pool: SqlitePool, session_id: String) -> Self {
        Self { pool, session_id }
    }
}

#[async_trait]
impl Tool for WorkPlanUpdateItemTool {
    fn remote_class(&self) -> crate::tool::RemoteToolClass {
        crate::tool::RemoteToolClass::CoordinatorOnly
    }

    fn name(&self) -> &str {
        "work_plan_update_item"
    }

    fn causal_contract(&self) -> Option<crate::tool_advisor::causal_frontier::ToolCausalContract> {
        crate::tool_advisor::causal_frontier::native_causal_contract("work_plan_update_item")
    }

    fn description(&self) -> &str {
        "Router: use work_plan_update_item for the actionable slice + revision; no active plan means use todowrite. Update one WorkPlan item: status/blocker/next-action with revision checking (no host-evidence fabrication). Canonical map: goal = session intent, work_plan = actionable slice + revision, work_order = future-session queue, todowrite = in-turn steps. See the planning skill decision table."
    }

    fn parameters(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "required": ["item_id", "expected_revision"],
            "properties": {
                "item_id": { "type": "string", "description": "Work item id (wi_ prefix)" },
                "expected_revision": { "type": "integer", "minimum": 0, "description": "Expected item revision for optimistic concurrency. Whole-valued floats (e.g. 3.0) are coerced to that integer; fractional values fail." },
                "status": { "type": "string", "enum": ["pending", "actionable", "in_progress", "blocked", "completed", "cancelled"] },
                "blocker": { "type": ["string", "null"] },
                "next_action": { "type": ["string", "null"] },
                "caller_run_id": { "type": "string", "description": "Optional delegated-run identity for child reporting" }
            }
        })
    }

    fn category(&self) -> ToolCategory {
        ToolCategory::SafeMutating
    }

    async fn execute(&self, input: serde_json::Value) -> Result<String, ToolError> {
        let item_id_str = input
            .get("item_id")
            .and_then(|value| value.as_str())
            .ok_or_else(|| ToolError::Execution("missing 'item_id'".to_string()))?;
        // F1: coerce whole-valued floats (3.0 -> 3) like every other
        // integer param; distinguish a missing key from a malformed value
        // so a coerced-through float is never misreported as missing.
        let expected_revision = match input.get("expected_revision") {
            None => {
                return Err(ToolError::Execution(
                    "missing 'expected_revision'".to_string(),
                ));
            }
            Some(value) => crate::tool::util::json_usize(value)
                .and_then(|n| i64::try_from(n).ok())
                .ok_or_else(|| {
                    ToolError::Execution(format!(
                        "'expected_revision' must be a whole number, got {value}"
                    ))
                })?,
        };
        let item_id = WorkItemId(item_id_str.to_string());
        if !item_id_str.starts_with("wi_") {
            return Err(ToolError::Execution(
                "work item id must carry wi_ prefix".to_string(),
            ));
        }

        // Reject forbidden model-mutated fields loudly rather than silently
        // ignoring them: dependencies, acceptance, evidence, objective, and
        // owner refs are host-owned.
        for forbidden in [
            "dependencies",
            "parent_item_id",
            "acceptance",
            "evidence",
            "objective",
            "origin_provenance",
            "owner_run_id",
            "owner_job_id",
        ] {
            if input.get(forbidden).is_some() {
                return Err(ToolError::Execution(format!(
                    "field '{forbidden}' is host-owned and cannot be set through this tool"
                )));
            }
        }

        let store = WorkPlanStore::new(self.pool.clone());
        let current = store
            .get_item(&item_id)
            .await
            .map_err(|error| ToolError::Execution(error.to_string()))?
            .ok_or_else(|| ToolError::Execution("work item not found".to_string()))?;
        let plan = store
            .get(&current.plan_id)
            .await
            .map_err(|error| ToolError::Execution(error.to_string()))?
            .ok_or_else(|| ToolError::Execution("owning work plan not found".to_string()))?;
        if plan.session_id != self.session_id {
            return Err(ToolError::Execution(
                "work plan belongs to a different session".to_string(),
            ));
        }
        if current.revision != expected_revision {
            return Err(ToolError::Execution(format!(
                "stale work item revision: expected {expected_revision}, found {}",
                current.revision
            )));
        }
        // Child reporting authority: an item assigned to a delegated run can
        // only be reported against by that same run. Unassigned items accept
        // session-owner updates; callers without a run id cannot touch
        // assigned items.
        let caller_run_id = input.get("caller_run_id").and_then(|value| value.as_str());
        if let Some(owner) = current.owner_run_id.as_deref() {
            match caller_run_id {
                Some(caller) if caller == owner => {}
                Some(_) => {
                    return Err(ToolError::Execution(
                        "child cannot update an item assigned to a different run".to_string(),
                    ));
                }
                None => {
                    return Err(ToolError::Execution(
                        "this item is assigned to a delegated run; caller_run_id is required"
                            .to_string(),
                    ));
                }
            }
        }

        let blocker = input
            .get("blocker")
            .and_then(|value| value.as_str())
            .map(str::to_string);
        let next_action = input
            .get("next_action")
            .and_then(|value| value.as_str())
            .map(str::to_string);
        if let Some(action) = next_action.as_deref() {
            if action.chars().count() > 1024 || action.contains('\0') {
                return Err(ToolError::Execution(
                    "next_action exceeds bound".to_string(),
                ));
            }
        }

        if let Some(status_str) = input.get("status").and_then(|value| value.as_str()) {
            let new_status = parse_status(status_str)
                .ok_or_else(|| ToolError::Execution(format!("invalid status: {status_str}")))?;
            // Host-evidence gate for completion: a model assertion alone can
            // never satisfy host-only acceptance. Resolve canonical evidence
            // first; dangling refs stay unavailable.
            if new_status == WorkItemStatus::Completed {
                let items = store
                    .list_items(&plan.id)
                    .await
                    .map_err(|error| ToolError::Execution(error.to_string()))?;
                let evidence = crate::work_plan_evidence::assemble(&self.pool, &items)
                    .await
                    .unwrap_or_default();
                let Some(latest) = items.iter().find(|item| item.id == item_id) else {
                    return Err(ToolError::Execution("work item not found".to_string()));
                };
                if !codegg_core::work_plan::item_is_satisfied(latest, &evidence) {
                    return Err(ToolError::Execution(
                        "host-owned evidence is required before completing this item".to_string(),
                    ));
                }
            }
            // A bound repository item is a canonical repository lifecycle
            // operation: the repository commits first and the CodeGG mirror
            // follows. Unbound items keep the path.
            let binding_service =
                crate::work_plan_repository_binding::RepositoryBindingService::new(
                    self.pool.clone(),
                );
            let bound = if binding_service.binding_tables_available().await {
                binding_service
                    .load_binding(&plan.id)
                    .await
                    .map_err(|error| ToolError::Execution(error.to_string()))?
            } else {
                None
            };
            let (updated_plan, updated_item) = if bound.is_some() {
                let workspace_root =
                    crate::work_plan_eggplan::session_workspace_root(&self.pool, &self.session_id)
                        .await
                        .ok_or_else(|| {
                            ToolError::Execution(
                                "bound work plan has no resolvable canonical workspace".to_string(),
                            )
                        })?;
                binding_service
                    .update_bound_item(
                        &item_id,
                        expected_revision,
                        new_status,
                        blocker,
                        next_action,
                        &workspace_root,
                    )
                    .await
                    .map_err(|error| ToolError::Execution(error.to_string()))?
            } else {
                store
                    .transition_item(
                        &item_id,
                        expected_revision,
                        new_status,
                        blocker,
                        next_action,
                    )
                    .await
                    .map_err(|error| match error {
                        codegg_core::work_plan::WorkPlanError::Conflict { expected, found } => {
                            ToolError::Execution(format!(
                                "stale work item revision: expected {expected}, found {found}"
                            ))
                        }
                        other => ToolError::Execution(other.to_string()),
                    })?
            };
            let items = store
                .list_items(&updated_plan.id)
                .await
                .map_err(|error| ToolError::Execution(error.to_string()))?;
            let workspace_root =
                crate::work_plan_eggplan::session_workspace_root(&self.pool, &self.session_id)
                    .await;
            let backed = crate::work_plan_eggplan::assess_with_engine(
                &self.pool,
                workspace_root.as_deref(),
                &updated_plan,
                &items,
            )
            .await
            .map_err(|error| ToolError::Execution(error.to_string()))?;
            let assessment = backed.assessment;
            publish_work_plan(&self.session_id, &updated_plan, &items, &assessment);
            // Keep the durable Todo projection in sync without erasing plan
            // history: terminal items stay out of Todo context.
            if let Ok(policy) = todo_policy_for_session() {
                let _ = crate::work_plan_todo_sync::project_plan_to_session_todos(
                    &self.pool,
                    &self.session_id,
                    &policy,
                )
                .await;
            }
            return Ok(serde_json::json!({
                "plan_id": updated_plan.id.as_str(),
                "plan_revision": updated_plan.revision,
                "item_id": updated_item.id.as_str(),
                "item_revision": updated_item.revision,
                "item_status": updated_item.status.as_str(),
                "assessment": assessment.reason_code(),
            })
            .to_string());
        }

        // Progress-note path: blocker/next-action only, no status change.
        if blocker.is_none() && next_action.is_none() {
            return Err(ToolError::Execution(
                "nothing to update: provide status, blocker, or next_action".to_string(),
            ));
        }
        let patch = codegg_core::work_plan::model::WorkItemPatch {
            blocker: blocker.clone().map(Some),
            next_action: next_action.clone().map(Some),
            ..Default::default()
        };
        let binding_service =
            crate::work_plan_repository_binding::RepositoryBindingService::new(self.pool.clone());
        let bound = if binding_service.binding_tables_available().await {
            binding_service
                .load_binding(&plan.id)
                .await
                .map_err(|error| ToolError::Execution(error.to_string()))?
        } else {
            None
        };
        // A bound item's blocker/next-action is repository-canonical, so it
        // routes through the same repository-first service as a status change
        let (updated_plan, updated_item) = if bound.is_some() {
            let workspace_root =
                crate::work_plan_eggplan::session_workspace_root(&self.pool, &self.session_id)
                    .await
                    .ok_or_else(|| {
                        ToolError::Execution(
                            "bound work plan has no resolvable canonical workspace".to_string(),
                        )
                    })?;
            binding_service
                .update_bound_item(
                    &item_id,
                    expected_revision,
                    current.status,
                    blocker,
                    next_action,
                    &workspace_root,
                )
                .await
                .map_err(|error| ToolError::Execution(error.to_string()))?
        } else {
            store
                .update_item(&item_id, expected_revision, patch)
                .await
                .map_err(|error| match error {
                    codegg_core::work_plan::WorkPlanError::Conflict { expected, found } => {
                        ToolError::Execution(format!(
                            "stale work item revision: expected {expected}, found {found}"
                        ))
                    }
                    other => ToolError::Execution(other.to_string()),
                })?
        };
        let items = store
            .list_items(&updated_plan.id)
            .await
            .map_err(|error| ToolError::Execution(error.to_string()))?;
        let workspace_root =
            crate::work_plan_eggplan::session_workspace_root(&self.pool, &self.session_id).await;
        let backed = crate::work_plan_eggplan::assess_with_engine(
            &self.pool,
            workspace_root.as_deref(),
            &updated_plan,
            &items,
        )
        .await
        .map_err(|error| ToolError::Execution(error.to_string()))?;
        let assessment = backed.assessment;
        publish_work_plan(&self.session_id, &updated_plan, &items, &assessment);
        Ok(serde_json::json!({
            "plan_id": updated_plan.id.as_str(),
            "plan_revision": updated_plan.revision,
            "item_id": updated_item.id.as_str(),
            "item_revision": updated_item.revision,
            "item_status": updated_item.status.as_str(),
            "assessment": assessment.reason_code(),
        })
        .to_string())
    }
}

fn todo_policy_for_session() -> Result<codegg_core::model_profile::types::TaskStatePolicy, String> {
    Ok(codegg_core::model_profile::types::TaskStatePolicy::explicit_todo())
}

/// Bounded pagination for the actionable slice (F1).
///
/// Whole-valued floats coerce to that integer (`5.0` -> `5`) via the
/// shared tolerant parser; absent or unparseable values keep the
/// defaults instead of failing the read.
fn bounded_offset_limit(input: &serde_json::Value) -> (usize, usize) {
    let offset = input
        .get("offset")
        .and_then(crate::tool::util::json_usize)
        .unwrap_or(0)
        .min(64);
    let limit = input
        .get("limit")
        .and_then(crate::tool::util::json_usize)
        .unwrap_or(5)
        .clamp(1, 8);
    (offset, limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// F1: whole-valued floats coerce to the integer the caller meant,
    /// while absent values keep the bounded defaults.
    #[test]
    fn whole_valued_float_pagination_coerces_to_integers() {
        assert_eq!(
            bounded_offset_limit(&serde_json::json!({"offset": 2.0, "limit": 5.0})),
            (2, 5)
        );
        assert_eq!(bounded_offset_limit(&serde_json::json!({})), (0, 5));
    }

    /// F1: pagination stays bounded no matter what whole numbers arrive;
    /// a fractional offset falls back to the default while a zero limit
    /// clamps to the minimum instead of emptying the page.
    #[test]
    fn pagination_bounds_clamp_large_whole_values() {
        assert_eq!(
            bounded_offset_limit(&serde_json::json!({"offset": 500.0, "limit": 500.0})),
            (64, 8)
        );
        assert_eq!(
            bounded_offset_limit(&serde_json::json!({"offset": 1.5, "limit": 0})),
            (0, 1)
        );
    }

    /// F1: integer schemas document the whole-float coercion contract.
    #[tokio::test(flavor = "current_thread")]
    async fn integer_schemas_document_whole_float_coercion() {
        let pool =
            sqlx::SqlitePool::connect_lazy("sqlite::memory:").expect("lazy pool never connects");
        let get_params = WorkPlanGetTool::new(pool.clone(), "session".to_string()).parameters();
        for field in ["offset", "limit"] {
            let description = get_params["properties"][field]["description"]
                .as_str()
                .unwrap_or_default();
            assert!(
                description.contains("Whole-valued floats"),
                "{field} schema must document whole-float coercion"
            );
        }
        let update_params = WorkPlanUpdateItemTool::new(pool, "session".to_string()).parameters();
        assert!(
            update_params["properties"]["expected_revision"]["description"]
                .as_str()
                .unwrap_or_default()
                .contains("Whole-valued floats")
        );
    }
}
