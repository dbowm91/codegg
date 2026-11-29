use async_trait::async_trait;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::Mutex;

use crate::bus::events::AppEvent;
use crate::bus::global::GlobalEventBus;
use crate::error::ToolError;
use crate::model_profile::types::{TaskStatePolicy, TodoMode};
use crate::task_state::{
    TodoItem, TodoOperation, TodoPriority, TodoState, TodoStateError, TodoStatus,
};
use crate::tool::{Tool, ToolCategory};

pub struct TodoWriteTool {
    state: Arc<Mutex<TodoState>>,
    policy: TaskStatePolicy,
    pool: Option<sqlx::SqlitePool>,
    session_id: Option<String>,
}

impl TodoWriteTool {
    pub fn new(state: Arc<Mutex<TodoState>>, policy: TaskStatePolicy) -> Self {
        Self {
            state,
            policy,
            pool: None,
            session_id: None,
        }
    }

    pub fn with_persistence(
        state: Arc<Mutex<TodoState>>,
        policy: TaskStatePolicy,
        pool: sqlx::SqlitePool,
        session_id: String,
    ) -> Self {
        Self {
            state,
            policy,
            pool: Some(pool),
            session_id: Some(session_id),
        }
    }

    fn parse_action(input: &Value) -> Result<TodoOperation, ToolError> {
        let explicit_action = input.get("action").is_some();
        let action = input
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or("replace");
        if !explicit_action && input.get("id").is_some() {
            return Err(ToolError::Execution(
                "an id requires an explicit action; action defaults to replace".to_string(),
            ));
        }
        match action {
            "replace" => {
                let todos = input
                    .get("todos")
                    .and_then(Value::as_array)
                    .ok_or_else(|| ToolError::Execution("missing 'todos' array".to_string()))?;
                let mut items = Vec::with_capacity(todos.len());
                for (index, todo) in todos.iter().enumerate() {
                    items.push(Self::parse_item(
                        todo,
                        Some(uuid::Uuid::new_v4().to_string()),
                        index,
                    )?);
                }
                Ok(TodoOperation::Replace(items))
            }
            "add" => Ok(TodoOperation::Add(Self::parse_item(
                input,
                Some(uuid::Uuid::new_v4().to_string()),
                0,
            )?)),
            "update" => {
                let id = Self::required_id(input)?;
                let content = Self::optional_string(input, "content")?;
                let status = input
                    .get("status")
                    .map(|value| Self::parse_status(value, "status"))
                    .transpose()?;
                let priority = input
                    .get("priority")
                    .map(|value| Self::parse_priority(value, "priority"))
                    .transpose()?;
                let blocker = match input.get("blocker") {
                    None => None,
                    Some(Value::Null) => Some(None),
                    Some(value) => Some(Some(Self::required_string(value, "blocker")?)),
                };
                if content.is_none() && status.is_none() && priority.is_none() && blocker.is_none()
                {
                    return Err(ToolError::Execution(
                        "update requires at least one field besides id".to_string(),
                    ));
                }
                Ok(TodoOperation::Update {
                    id,
                    content,
                    status,
                    priority,
                    blocker,
                })
            }
            "remove" => Ok(TodoOperation::Remove {
                id: Self::required_id(input)?,
            }),
            _ => Err(ToolError::Execution(format!(
                "invalid todo action: {action}"
            ))),
        }
    }

    fn parse_item(
        value: &Value,
        fallback_id: Option<String>,
        index: usize,
    ) -> Result<TodoItem, ToolError> {
        let object = value
            .as_object()
            .ok_or_else(|| ToolError::Execution(format!("todo item {index} must be an object")))?;
        let id = match object.get("id") {
            Some(value) => Self::required_string(value, "id")?,
            None => fallback_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
        };
        let content = object
            .get("content")
            .ok_or_else(|| ToolError::Execution(format!("todo item {index} missing 'content'")))
            .and_then(|value| Self::required_string(value, "content"))?;
        let status = object
            .get("status")
            .ok_or_else(|| ToolError::Execution(format!("todo item {index} missing 'status'")))
            .and_then(|value| Self::parse_status(value, "status"))?;
        let priority = match object.get("priority") {
            Some(value) => Self::parse_priority(value, "priority")?,
            None => TodoPriority::Medium,
        };
        let blocker = match object.get("blocker") {
            None | Some(Value::Null) => None,
            Some(value) => Some(Self::required_string(value, "blocker")?),
        };
        Ok(TodoItem {
            id,
            content,
            status,
            priority,
            blocker,
        })
    }

    fn required_id(input: &Value) -> Result<String, ToolError> {
        input
            .get("id")
            .ok_or_else(|| ToolError::Execution("missing 'id' parameter".to_string()))
            .and_then(|value| Self::required_string(value, "id"))
    }

    fn optional_string(input: &Value, key: &str) -> Result<Option<String>, ToolError> {
        input
            .get(key)
            .map(|value| Self::required_string(value, key))
            .transpose()
    }

    fn required_string(value: &Value, name: &str) -> Result<String, ToolError> {
        value
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| ToolError::Execution(format!("'{name}' must be a string")))
    }

    fn parse_status(value: &Value, name: &str) -> Result<TodoStatus, ToolError> {
        let raw = value
            .as_str()
            .ok_or_else(|| ToolError::Execution(format!("'{name}' must be a string")))?;
        match raw {
            "pending" => Ok(TodoStatus::Pending),
            "in_progress" => Ok(TodoStatus::InProgress),
            "completed" => Ok(TodoStatus::Completed),
            "blocked" => Ok(TodoStatus::Blocked),
            "cancelled" => Ok(TodoStatus::Cancelled),
            _ => Err(ToolError::Execution(
                TodoStateError::InvalidStatus(raw.to_string()).to_string(),
            )),
        }
    }

    fn parse_priority(value: &Value, name: &str) -> Result<TodoPriority, ToolError> {
        let raw = value
            .as_str()
            .ok_or_else(|| ToolError::Execution(format!("'{name}' must be a string")))?;
        match raw {
            "low" => Ok(TodoPriority::Low),
            "medium" => Ok(TodoPriority::Medium),
            "high" => Ok(TodoPriority::High),
            _ => Err(ToolError::Execution(format!("invalid priority: {raw}"))),
        }
    }
}

#[async_trait]
impl Tool for TodoWriteTool {
    fn name(&self) -> &str {
        "todowrite"
    }

    fn description(&self) -> &str {
        "Use todowrite/todoread for in-turn checklist steps. Use goal and WorkPlan tools for durable session or long-horizon work; this checklist is a bounded projection, not the plan database."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["replace", "add", "update", "remove"],
                    "default": "replace",
                    "description": "Operation; defaults to replace for compatibility."
                },
                "todos": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "id": { "type": "string", "description": "Stable optional id; generated when omitted." },
                            "content": { "type": "string" },
                            "status": { "type": "string", "enum": ["pending", "in_progress", "completed", "blocked", "cancelled"] },
                            "priority": { "type": "string", "enum": ["low", "medium", "high"] },
                            "blocker": { "type": "string", "description": "Blocker reason, required when policy requires one." }
                        },
                        "required": ["content", "status"]
                    },
                    "description": "For replace, the full list to replace the current list."
                },
                "id": { "type": "string", "description": "Target id for update/remove; optional id for add." },
                "content": { "type": "string", "description": "Content for add or replacement content for update." },
                "status": { "type": "string", "enum": ["pending", "in_progress", "completed", "blocked", "cancelled"] },
                "priority": { "type": "string", "enum": ["low", "medium", "high"] },
                "blocker": { "type": ["string", "null"], "description": "Blocker reason for add/update; null clears it." }
            },
            "required": []
        })
    }

    fn category(&self) -> ToolCategory {
        ToolCategory::SafeMutating
    }

    async fn execute(&self, input: Value) -> Result<String, ToolError> {
        if self.policy.mode == TodoMode::Disabled {
            return Err(ToolError::Execution(
                "Todo management is disabled for this model profile.".to_string(),
            ));
        }
        if self.policy.mode == TodoMode::GuidedCurrentTask {
            return Err(ToolError::Execution(
                "This model profile is configured for harness-guided todos. Use todoread and follow the active task.".to_string(),
            ));
        }
        if !self.policy.allow_model_todo_write {
            return Err(ToolError::Execution(
                "Model profile does not allow todo writes.".to_string(),
            ));
        }
        let operation = Self::parse_action(&input)?;

        // Keep the lock through persistence. The durable operation commits
        // before the shared in-memory state is changed, so a store failure
        // cannot publish an optimistic list.
        let mut state = self.state.lock().await;
        if let (Some(pool), Some(session_id)) = (&self.pool, &self.session_id) {
            let store = crate::session::store::TodoStore::new(pool.clone());
            let stored = store
                .apply(session_id, operation, &self.policy)
                .await
                .map_err(|error| ToolError::Execution(error.to_string()))?;
            state.items = stored.iter().map(TodoItem::from_session_model).collect();
            state.revision = state.revision.saturating_add(1);
            state.reminder_pending = !state.is_all_done();
        } else {
            state
                .apply_operation(operation, &self.policy)
                .map_err(|error| ToolError::Execution(error.to_string()))?;
        }

        let echo = state.bounded_echo();
        let revision = state.revision;
        let snapshot_items: Vec<crate::bus::events::TodoItemSnapshot> =
            state.items.iter().map(TodoItem::to_snapshot).collect();
        let accepted_todos = state.items.clone();
        drop(state);

        if let Some(session_id) = &self.session_id {
            GlobalEventBus::publish(AppEvent::TodoUpdated {
                session_id: session_id.clone(),
                revision,
                items: snapshot_items,
            });
        }

        // One-way Todo -> WorkPlan feedback (M003): only exact
        // identity/revision mappings translate, and Todo completion alone
        // never satisfies host-owned acceptance.
        let mut feedback_note = String::new();
        if let (Some(pool), Some(session_id)) = (&self.pool, &self.session_id) {
            let translated = crate::work_plan_todo_sync::try_translate_todo_feedback(
                pool,
                session_id,
                &accepted_todos,
            )
            .await;
            if translated > 0 {
                feedback_note = format!(
                    "
WorkPlan feedback: {translated} mapped item(s) updated."
                );
                let _ = crate::work_plan_todo_sync::project_plan_to_session_todos(
                    pool,
                    session_id,
                    &self.policy,
                )
                .await;
            }
        }
        Ok(format!("{echo}{feedback_note}"))
    }
}

pub struct TodoReadTool {
    state: Arc<Mutex<TodoState>>,
    policy: TaskStatePolicy,
}

impl TodoReadTool {
    pub fn new(state: Arc<Mutex<TodoState>>, policy: TaskStatePolicy) -> Self {
        Self { state, policy }
    }

    fn parse_status(raw: &str) -> Option<TodoStatus> {
        match raw {
            "pending" => Some(TodoStatus::Pending),
            "in_progress" => Some(TodoStatus::InProgress),
            "completed" => Some(TodoStatus::Completed),
            "blocked" => Some(TodoStatus::Blocked),
            "cancelled" => Some(TodoStatus::Cancelled),
            _ => None,
        }
    }
}

#[async_trait]
impl Tool for TodoReadTool {
    fn name(&self) -> &str {
        "todoread"
    }

    fn description(&self) -> &str {
        "Read a bounded page of the current checklist, optionally filtered by status."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "status": { "type": "string", "enum": ["pending", "in_progress", "completed", "blocked", "cancelled"], "description": "Optional status filter." },
                "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 20 },
                "offset": { "type": "integer", "minimum": 0, "default": 0 }
            },
            "required": []
        })
    }

    fn category(&self) -> ToolCategory {
        ToolCategory::ReadOnly
    }

    async fn execute(&self, input: Value) -> Result<String, ToolError> {
        if !self.policy.allow_model_todo_read {
            return Err(ToolError::Execution(
                "Model profile does not allow todo reads.".to_string(),
            ));
        }
        let status =
            match input.get("status") {
                None | Some(Value::Null) => None,
                Some(value) => {
                    let raw = value.as_str().ok_or_else(|| {
                        ToolError::Execution("'status' must be a string".to_string())
                    })?;
                    Some(Self::parse_status(raw).ok_or_else(|| {
                        ToolError::Execution(format!("invalid todo status: {raw}"))
                    })?)
                }
            };
        let limit = input
            .get("limit")
            .map(|value| {
                value
                    .as_u64()
                    .and_then(|value| usize::try_from(value).ok())
                    .filter(|value| *value > 0)
                    .ok_or_else(|| {
                        ToolError::Execution("'limit' must be a positive integer".to_string())
                    })
            })
            .transpose()?
            .unwrap_or(20)
            .min(100);
        let offset = input
            .get("offset")
            .map(|value| {
                value
                    .as_u64()
                    .and_then(|value| usize::try_from(value).ok())
                    .ok_or_else(|| {
                        ToolError::Execution("'offset' must be a non-negative integer".to_string())
                    })
            })
            .transpose()?
            .unwrap_or(0);

        let state = self.state.lock().await;
        let filtered: Vec<&TodoItem> = state
            .items
            .iter()
            .filter(|item| status.is_none_or(|status| item.status == status))
            .collect();
        let total = filtered.len();
        let items: Vec<Value> = filtered
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|item| {
                json!({
                    "id": item.id,
                    "content": item.content,
                    "status": item.status_str(),
                    "priority": item.priority_str(),
                    "blocker": item.blocker,
                })
            })
            .collect();
        let has_more = offset.saturating_add(items.len()) < total;
        Ok(json!({
            "items": items,
            "total": total,
            "offset": offset,
            "limit": limit,
            "has_more": has_more,
        })
        .to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_tool_with_items(items: Vec<TodoItem>) -> TodoReadTool {
        let mut state = TodoState::new();
        state.items = items;
        TodoReadTool::new(
            Arc::new(Mutex::new(state)),
            TaskStatePolicy::explicit_todo(),
        )
    }

    fn item(index: usize, status: TodoStatus) -> TodoItem {
        TodoItem {
            id: format!("todo-{index}"),
            content: format!("item {index}"),
            status,
            priority: TodoPriority::Medium,
            blocker: None,
        }
    }

    fn items_from_output(output: &str) -> Value {
        serde_json::from_str(output).expect("todo read returns JSON")
    }

    #[tokio::test(flavor = "current_thread")]
    async fn read_uses_default_page_and_reports_more_items() {
        let tool = read_tool_with_items((0..25).map(|i| item(i, TodoStatus::Pending)).collect());
        let output = tool.execute(json!({})).await.expect("read page");
        let page = items_from_output(&output);

        assert_eq!(page["items"].as_array().unwrap().len(), 20);
        assert_eq!(page["total"], 25);
        assert_eq!(page["offset"], 0);
        assert_eq!(page["limit"], 20);
        assert_eq!(page["has_more"], true);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn read_filters_status_and_caps_requested_page_size() {
        let items = (0..202)
            .map(|i| {
                item(
                    i,
                    if i % 2 == 0 {
                        TodoStatus::InProgress
                    } else {
                        TodoStatus::Pending
                    },
                )
            })
            .collect();
        let tool = read_tool_with_items(items);
        let output = tool
            .execute(json!({"status": "in_progress", "limit": 1000}))
            .await
            .expect("filtered read page");
        let page = items_from_output(&output);

        assert_eq!(page["total"], 101);
        assert_eq!(page["items"].as_array().unwrap().len(), 100);
        assert_eq!(page["limit"], 100);
        assert_eq!(page["has_more"], true);
        assert!(page["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["status"] == "in_progress"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn read_past_end_returns_empty_page_and_preserves_filtered_total() {
        let tool = read_tool_with_items(vec![
            item(0, TodoStatus::Completed),
            item(1, TodoStatus::Pending),
            item(2, TodoStatus::Completed),
        ]);
        let output = tool
            .execute(json!({"status": "completed", "limit": 1, "offset": 9}))
            .await
            .expect("past-end page");
        let page = items_from_output(&output);

        assert_eq!(page["items"].as_array().unwrap().len(), 0);
        assert_eq!(page["total"], 2);
        assert_eq!(page["offset"], 9);
        assert_eq!(page["has_more"], false);
    }
}
