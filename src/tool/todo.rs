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
    corpus_binding:
        Option<crate::tool::plan_corpus_repository_binding::PlanCorpusRepositoryBinding>,
}

impl TodoWriteTool {
    pub fn new(state: Arc<Mutex<TodoState>>, policy: TaskStatePolicy) -> Self {
        Self {
            state,
            policy,
            pool: None,
            session_id: None,
            corpus_binding: None,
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
            corpus_binding: None,
        }
    }

    pub fn with_corpus_binding(
        mut self,
        binding: crate::tool::plan_corpus_repository_binding::PlanCorpusRepositoryBinding,
    ) -> Self {
        self.corpus_binding = Some(binding);
        self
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
                let plan_ref = input
                    .get("plan_ref")
                    .map(Self::parse_plan_ref)
                    .transpose()?;
                if content.is_none()
                    && status.is_none()
                    && priority.is_none()
                    && blocker.is_none()
                    && plan_ref.is_none()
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
                    plan_ref,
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
        let plan_ref = object
            .get("plan_ref")
            .map(Self::parse_plan_ref)
            .transpose()?
            .flatten();
        Ok(TodoItem {
            id,
            content,
            status,
            priority,
            blocker,
            plan_ref,
            plan_digest: None,
        })
    }

    fn parse_plan_ref(
        value: &Value,
    ) -> Result<Option<codegg_core::plan_corpus::PlanAddress>, ToolError> {
        if value.is_null() {
            return Ok(None);
        }
        serde_json::from_value(value.clone())
            .map(Some)
            .map_err(|error| ToolError::Execution(format!("invalid 'plan_ref': {error}")))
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
    fn remote_class(&self) -> crate::tool::RemoteToolClass {
        crate::tool::RemoteToolClass::CoordinatorOnly
    }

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
                            "blocker": { "type": "string", "description": "Blocker reason, required when policy requires one." },
                            "plan_ref": { "type": ["object", "null"], "properties": { "doc": { "type": "string" }, "anchor": { "type": "string" } }, "required": ["doc", "anchor"], "additionalProperties": false, "description": "Optional address into the planning corpus; the harness proves it and computes its digest." }
                        },
                        "required": ["content", "status"]
                    },
                    "description": "For replace, the full list to replace the current list."
                },
                "id": { "type": "string", "description": "Target id for update/remove; optional id for add." },
                "content": { "type": "string", "description": "Content for add or replacement content for update." },
                "status": { "type": "string", "enum": ["pending", "in_progress", "completed", "blocked", "cancelled"] },
                "priority": { "type": "string", "enum": ["low", "medium", "high"] },
                "blocker": { "type": ["string", "null"], "description": "Blocker reason for add/update; null clears it." },
                "plan_ref": { "type": ["object", "null"], "properties": { "doc": { "type": "string" }, "anchor": { "type": "string" } }, "required": ["doc", "anchor"], "additionalProperties": false, "description": "Planning corpus address for add/update; null clears it." }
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
        let mut operation = Self::parse_action(&input)?;

        // Keep the state lock through resolution and persistence.
        let mut state = self.state.lock().await;
        let mut candidate = state
            .candidate_for_operation(operation.clone(), &self.policy)
            .map_err(|error| ToolError::Execution(error.to_string()))?;
        if candidate.iter().any(|item| item.plan_ref.is_some()) {
            let binding = self.corpus_binding.as_ref().ok_or_else(|| {
                let doc = candidate
                    .iter()
                    .find_map(|item| item.plan_ref.as_ref().map(|address| address.doc.as_str()))
                    .unwrap_or("<unknown>");
                ToolError::Execution(format!(
                    "refused: planning corpus unavailable for {doc}: no project corpus binding"
                ))
            })?;
            let pool = self.pool.as_ref().ok_or_else(|| {
                ToolError::Execution(
                    "refused: plan_ref requires durable session storage and a corpus binding"
                        .into(),
                )
            })?;
            match binding
                .ensure_available(pool)
                .await
                .map_err(|error| ToolError::Execution(error.to_string()))?
            {
                crate::tool::plan_corpus_repository_binding::CorpusStatus::Available => {}
                crate::tool::plan_corpus_repository_binding::CorpusStatus::Unavailable(reason) => {
                    return Err(ToolError::Execution(format!(
                        "refused: planning corpus unavailable: {reason}"
                    )));
                }
            }
            for item in &mut candidate {
                if let Some(address) = &item.plan_ref {
                    let section = binding
                        .read_section(address)
                        .map_err(|error| ToolError::Execution(error.to_string()))?;
                    item.plan_digest = Some(section.section.digest);
                } else {
                    item.plan_digest = None;
                }
            }
            operation = TodoOperation::Replace(candidate);
        }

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

        // One-way Todo -> WorkPlan feedback: only exact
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
    pool: Option<sqlx::SqlitePool>,
    corpus_binding:
        Option<crate::tool::plan_corpus_repository_binding::PlanCorpusRepositoryBinding>,
}

impl TodoReadTool {
    pub fn new(state: Arc<Mutex<TodoState>>, policy: TaskStatePolicy) -> Self {
        Self {
            state,
            policy,
            pool: None,
            corpus_binding: None,
        }
    }

    pub fn with_binding(
        mut self,
        binding: crate::tool::plan_corpus_repository_binding::PlanCorpusRepositoryBinding,
    ) -> Self {
        self.corpus_binding = Some(binding);
        self
    }

    pub fn with_corpus(
        mut self,
        pool: sqlx::SqlitePool,
        binding: crate::tool::plan_corpus_repository_binding::PlanCorpusRepositoryBinding,
    ) -> Self {
        self.pool = Some(pool);
        self.corpus_binding = Some(binding);
        self
    }

    async fn read_detail(&self, id: &str) -> Result<String, ToolError> {
        let item = {
            let state = self.state.lock().await;
            state.items.iter().find(|item| item.id == id).cloned()
        }
        .ok_or_else(|| ToolError::Execution(format!("no todo item exists with id {id}")))?;
        let Some(address) = item.plan_ref else {
            return Err(ToolError::Execution(format!(
                "todo item {id} has no planning-corpus address"
            )));
        };
        let unavailable = |reason: String| {
            json!({
                "id": id,
                "plan_ref": address,
                "resolution": { "state": "unavailable", "reason": reason }
            })
            .to_string()
        };
        let Some(binding) = &self.corpus_binding else {
            return Ok(unavailable("no project corpus binding".into()));
        };
        // A read reports the corpus it finds. Creation belongs to the write and
        // turn-end paths, so reading a detail never initializes a repository.
        let availability = binding.repository_status().await;
        match availability {
            Ok(crate::tool::plan_corpus_repository_binding::CorpusStatus::Available) => {}
            Ok(crate::tool::plan_corpus_repository_binding::CorpusStatus::Unavailable(reason)) => {
                return Ok(unavailable(reason));
            }
            Err(error) => return Ok(unavailable(error.to_string())),
        }
        let section = match binding.read_section(&address) {
            Ok(section) => section,
            Err(error) => return Ok(unavailable(error.to_string())),
        };
        let dirty = match binding.is_dirty().await {
            Ok(dirty) => dirty,
            Err(error) => return Ok(unavailable(error.to_string())),
        };
        let state = if item.plan_digest.as_deref() != Some(section.section.digest.as_str()) {
            "changed"
        } else if dirty {
            "dirty"
        } else {
            "unchanged"
        };
        let line_count = section.section.line_count();
        let suggested_read = json!({
            "path": section.absolute_path,
            "offset": section.section.start_line,
            "limit": line_count,
        });
        Ok(json!({
            "id": id,
            "plan_ref": address,
            "resolution": {
                "state": state,
                "title": section.section.title,
                "start_line": section.section.start_line,
                "end_line": section.section.end_line,
                "digest": section.section.digest,
                "stored_digest": item.plan_digest,
                "inline_allowed": section.section.inline_allowed,
                "suggested_read": suggested_read,
            }
        })
        .to_string())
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
    fn remote_class(&self) -> crate::tool::RemoteToolClass {
        crate::tool::RemoteToolClass::CoordinatorOnly
    }

    fn name(&self) -> &str {
        "todoread"
    }

    fn description(&self) -> &str {
        "Read a bounded page of the current checklist, or request one linked planning-corpus section detail without returning its body."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "status": { "type": "string", "enum": ["pending", "in_progress", "completed", "blocked", "cancelled"], "description": "Optional status filter." },
                "detail": { "type": "string", "description": "Return resolution detail for this single todo item id; the section body is never returned." },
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
        if let Some(detail_id) = input.get("detail") {
            let id = detail_id.as_str().ok_or_else(|| {
                ToolError::Execution("'detail' must be a todo item id string".into())
            })?;
            return self.read_detail(id).await;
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
                    "plan_ref": item.plan_ref,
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
            plan_ref: None,
            plan_digest: None,
        }
    }

    async fn corpus_fixture() -> (
        tempfile::TempDir,
        sqlx::SqlitePool,
        crate::tool::plan_corpus_repository_binding::PlanCorpusRepositoryBinding,
    ) {
        let base = tempfile::tempdir().expect("corpus fixture");
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("in-memory database");
        sqlx::query(
            "CREATE TABLE todo (session_id TEXT NOT NULL, id TEXT, content TEXT NOT NULL, status TEXT NOT NULL, priority TEXT NOT NULL, blocker TEXT, plan_ref_json TEXT, plan_digest TEXT, position INTEGER NOT NULL, time_created INTEGER NOT NULL, time_updated INTEGER NOT NULL, PRIMARY KEY (session_id, position))",
        )
        .execute(&pool)
        .await
        .expect("todo table fixture");
        sqlx::query(
            "CREATE TABLE plan_corpus_binding (project_identity TEXT PRIMARY KEY, corpus_root TEXT NOT NULL UNIQUE, repository_identity TEXT NOT NULL, head_commit TEXT, last_observed_digest TEXT, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL)",
        )
        .execute(&pool)
        .await
        .expect("corpus binding table fixture");
        let binding = crate::tool::plan_corpus_repository_binding::PlanCorpusRepositoryBinding::resolve_with_base(
            "todo-test-project",
            base.path(),
            None,
        )
        .expect("corpus binding");
        (base, pool, binding)
    }

    fn write_tool(
        state: Arc<Mutex<TodoState>>,
        pool: sqlx::SqlitePool,
        binding: crate::tool::plan_corpus_repository_binding::PlanCorpusRepositoryBinding,
    ) -> TodoWriteTool {
        TodoWriteTool::with_persistence(
            state,
            TaskStatePolicy::explicit_todo(),
            pool,
            "session-1".into(),
        )
        .with_corpus_binding(binding)
    }

    fn items_from_output(output: &str) -> Value {
        serde_json::from_str(output).expect("todo read returns JSON")
    }

    #[tokio::test(flavor = "current_thread")]
    async fn replace_preserves_supplied_todo_ids() {
        let state = Arc::new(Mutex::new(TodoState::new()));
        let tool = TodoWriteTool::new(Arc::clone(&state), TaskStatePolicy::explicit_todo());
        tool.execute(json!({
            "action": "replace",
            "todos": [
                {"id": "keep-a", "content": "first", "status": "pending"},
                {"id": "keep-b", "content": "second", "status": "in_progress"}
            ]
        }))
        .await
        .expect("valid todo replace");
        let state = state.lock().await;
        let ids: Vec<String> = state.items.iter().map(|item| item.id.clone()).collect();
        assert_eq!(ids, vec!["keep-a".to_string(), "keep-b".to_string()]);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn linked_plan_ref_is_proven_and_round_trips_with_harness_digest() {
        let (_base, pool, binding) = corpus_fixture().await;
        std::fs::create_dir_all(&binding.root).expect("corpus root");
        std::fs::write(
            binding.root.join("plan.md"),
            "# Plan\n## Install {#install}\nsection body\n",
        )
        .expect("corpus document");
        crate::tool::plan_corpus_repository_binding::git_fixture::init_repo_with_marker(
            &binding.root,
            "fixture\n",
        );
        let address = codegg_core::plan_corpus::PlanAddress::new("plan.md", "install")
            .expect("valid address");
        let expected_digest = binding
            .read_section(&address)
            .expect("resolve linked section")
            .section
            .digest;
        let state = Arc::new(Mutex::new(TodoState::new()));
        let tool = write_tool(state, pool.clone(), binding);
        let output = tool
            .execute(json!({
                "action": "replace",
                "todos": [{
                    "id": "linked",
                    "content": "Install the feature",
                    "status": "pending",
                    "plan_ref": {"doc": "plan.md", "anchor": "install"},
                    "plan_digest": "forged-by-model"
                }]
            }))
            .await
            .expect("valid plan address writes");
        assert!(!output.contains("section body"));
        assert!(!output.contains("forged-by-model"));

        let reloaded = crate::session::store::TodoStore::new(pool)
            .list("session-1")
            .await
            .expect("reload todo");
        assert_eq!(reloaded.len(), 1);
        assert_eq!(
            reloaded[0].plan_ref_json.as_deref(),
            Some(serde_json::to_string(&address).unwrap().as_str())
        );
        assert_eq!(
            reloaded[0].plan_digest.as_deref(),
            Some(expected_digest.as_str())
        );
        assert_ne!(reloaded[0].plan_digest.as_deref(), Some("forged-by-model"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn invalid_missing_and_ambiguous_plan_refs_preserve_the_previous_list() {
        let (_base, pool, binding) = corpus_fixture().await;
        std::fs::create_dir_all(&binding.root).expect("corpus root");
        std::fs::write(
            binding.root.join("plan.md"),
            "# Plan\n## First {#repeat}\nfirst body\n## Second {#repeat}\nsecond body\n",
        )
        .expect("duplicate-anchor document");
        crate::tool::plan_corpus_repository_binding::git_fixture::init_repo_with_marker(
            &binding.root,
            "fixture\n",
        );

        let previous = item(0, TodoStatus::Pending);
        let store = crate::session::store::TodoStore::new(pool.clone());
        store
            .set("session-1", vec![previous.to_session_input(0)])
            .await
            .expect("seed previous list");
        let before_rows = serde_json::to_value(store.list("session-1").await.unwrap()).unwrap();
        let state = Arc::new(Mutex::new(TodoState {
            items: vec![previous.clone()],
            revision: 9,
            reminder_pending: true,
            ..Default::default()
        }));
        let tool = write_tool(state.clone(), pool.clone(), binding);

        for address in [
            json!({"doc": "../escape.md", "anchor": "escape"}),
            json!({"doc": "missing.md", "anchor": "missing"}),
            json!({"doc": "plan.md", "anchor": "repeat"}),
        ] {
            let result = tool
                .execute(json!({
                    "action": "replace",
                    "todos": [{
                        "id": "replacement",
                        "content": "must not replace",
                        "status": "pending",
                        "plan_ref": address,
                        "plan_digest": "untrusted"
                    }]
                }))
                .await;
            assert!(result.is_err(), "invalid plan address must be refused");
            assert_eq!(state.lock().await.items, vec![previous.clone()]);
            let after_rows = serde_json::to_value(store.list("session-1").await.unwrap()).unwrap();
            assert_eq!(
                after_rows, before_rows,
                "rejected address changed durable todos"
            );
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn detail_reports_four_states_and_never_returns_section_bodies() {
        let (_base, pool, binding) = corpus_fixture().await;
        std::fs::create_dir_all(&binding.root).expect("corpus root");
        let long_body = (0..300)
            .map(|line| format!("long section body line {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        let original = format!(
            "# Plan\n## Setup {{#setup}}\nsetup body\n## Other {{#other}}\nother body\n## Long {{#long}}\n{long_body}\n"
        );
        std::fs::write(binding.root.join("plan.md"), &original).expect("corpus document");
        crate::tool::plan_corpus_repository_binding::git_fixture::init_repo_with_marker(
            &binding.root,
            "fixture\n",
        );
        assert!(binding
            .commit_if_dirty(&pool, "session-seed", "turn-seed")
            .await
            .expect("clean baseline is not an error")
            .is_none());

        let setup =
            codegg_core::plan_corpus::PlanAddress::new("plan.md", "setup").expect("setup address");
        let long =
            codegg_core::plan_corpus::PlanAddress::new("plan.md", "long").expect("long address");
        let setup_digest = binding.read_section(&setup).unwrap().section.digest;
        let long_section = binding.read_section(&long).unwrap().section;
        assert_eq!(long_section.line_count(), 301);
        assert!(!long_section.inline_allowed);
        let missing = codegg_core::plan_corpus::PlanAddress::new("absent.md", "absent")
            .expect("missing address");
        let todo = TodoState {
            items: vec![
                TodoItem {
                    id: "setup".into(),
                    content: "configure setup".into(),
                    status: TodoStatus::Pending,
                    priority: TodoPriority::Medium,
                    blocker: None,
                    plan_ref: Some(setup.clone()),
                    plan_digest: Some(setup_digest.clone()),
                },
                TodoItem {
                    id: "missing".into(),
                    content: "missing doc".into(),
                    status: TodoStatus::Pending,
                    priority: TodoPriority::Medium,
                    blocker: None,
                    plan_ref: Some(missing),
                    plan_digest: Some("old-digest".into()),
                },
                TodoItem {
                    id: "long".into(),
                    content: "review long section".into(),
                    status: TodoStatus::Pending,
                    priority: TodoPriority::Medium,
                    blocker: None,
                    plan_ref: Some(long.clone()),
                    plan_digest: Some(long_section.digest.clone()),
                },
            ],
            ..Default::default()
        };
        let tool = TodoReadTool::new(Arc::new(Mutex::new(todo)), TaskStatePolicy::explicit_todo())
            .with_corpus(pool, binding.clone());

        let unchanged = tool.execute(json!({"detail": "setup"})).await.unwrap();
        let unchanged_value = items_from_output(&unchanged);
        assert_eq!(unchanged_value["resolution"]["state"], "unchanged");
        assert!(unchanged_value["resolution"]["start_line"]
            .as_u64()
            .is_some());
        assert!(unchanged_value["resolution"]["digest"].as_str().is_some());
        assert!(!unchanged.contains("setup body"));

        let unavailable = tool.execute(json!({"detail": "missing"})).await.unwrap();
        let unavailable_value = items_from_output(&unavailable);
        assert_eq!(unavailable_value["resolution"]["state"], "unavailable");
        assert!(unavailable_value["resolution"]["reason"].as_str().is_some());

        let long_detail = tool.execute(json!({"detail": "long"})).await.unwrap();
        let long_value = items_from_output(&long_detail);
        assert_eq!(long_value["resolution"]["inline_allowed"], false);
        assert_eq!(
            long_value["resolution"]["end_line"].as_u64().unwrap()
                - long_value["resolution"]["start_line"].as_u64().unwrap()
                + 1,
            301
        );
        assert!(!long_detail.contains("long section body line 150"));

        let changed_document = original.replace("setup body", "new setup body");
        std::fs::write(binding.root.join("plan.md"), &changed_document)
            .expect("edit linked section");
        let changed = tool.execute(json!({"detail": "setup"})).await.unwrap();
        let changed_value = items_from_output(&changed);
        assert_eq!(changed_value["resolution"]["state"], "changed");
        assert_ne!(
            changed_value["resolution"]["digest"],
            changed_value["resolution"]["stored_digest"]
        );
        assert!(!changed.contains("new setup body"));

        let unrelated_edit = changed_document
            .replace("new setup body", "setup body")
            .replace("other body", "edited unrelated body");
        std::fs::write(binding.root.join("plan.md"), &unrelated_edit)
            .expect("edit unlinked section");
        let dirty = tool.execute(json!({"detail": "setup"})).await.unwrap();
        assert_eq!(items_from_output(&dirty)["resolution"]["state"], "dirty");
        assert!(!dirty.contains("setup body"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn unavailable_corpus_detail_keeps_the_linked_todo_readable() {
        let (_base, pool, binding) = corpus_fixture().await;
        let address = codegg_core::plan_corpus::PlanAddress::new("plan.md", "install")
            .expect("valid address");
        let todo = TodoItem {
            id: "linked".into(),
            content: "Install the feature".into(),
            status: TodoStatus::Pending,
            priority: TodoPriority::Medium,
            blocker: None,
            plan_ref: Some(address),
            plan_digest: Some("stored-digest".into()),
        };
        let state = Arc::new(Mutex::new(TodoState {
            items: vec![todo.clone()],
            ..Default::default()
        }));
        let root = binding.root.clone();
        let tool = TodoReadTool::new(Arc::clone(&state), TaskStatePolicy::explicit_todo())
            .with_corpus(pool, binding);

        let detail = tool
            .execute(json!({"detail": "linked"}))
            .await
            .expect("unavailable corpus is a detail result, not a tool failure");
        let detail = items_from_output(&detail);
        assert_eq!(detail["id"], "linked");
        assert_eq!(detail["resolution"]["state"], "unavailable");
        assert_eq!(
            detail["resolution"]["reason"],
            crate::tool::plan_corpus_repository_binding::CORPUS_REPOSITORY_UNAVAILABLE_REASON
        );
        assert_eq!(state.lock().await.items, vec![todo]);
        assert!(
            !root.join(".git").exists(),
            "reading a linked detail must not initialize the corpus repository"
        );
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
