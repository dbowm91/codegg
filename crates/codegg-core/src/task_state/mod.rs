use crate::model_profile::types::{CompletedTodoExposure, TaskStatePolicy, TodoMode};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const MAX_TODO_ITEMS: usize = 512;
pub const MAX_TODO_ITEM_CONTENT_CHARS: usize = 512;
pub const MAX_TODO_LIST_BYTES: usize = 262_144;
pub const MAX_TODO_PROJECTION_CHARS: usize = 2_048;
pub const MAX_PLAN_SPINE_BYTES: usize = 2_048;
pub const MAX_TODO_WINDOW_ITEMS: usize = 16;
pub const MAX_TODO_ECHO_ITEMS: usize = 8;

pub fn effective_todo_limit(policy: &TaskStatePolicy) -> usize {
    policy.max_total_items.min(MAX_TODO_ITEMS)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoItem {
    pub id: String,
    pub content: String,
    pub status: TodoStatus,
    pub priority: TodoPriority,
    pub blocker: Option<String>,
    #[serde(default)]
    pub plan_ref: Option<crate::plan_corpus::PlanAddress>,
    #[serde(default)]
    pub plan_digest: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoStatus {
    Pending,
    InProgress,
    Completed,
    Blocked,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoPriority {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TodoOperation {
    Replace(Vec<TodoItem>),
    Add(TodoItem),
    Update {
        id: String,
        content: Option<String>,
        status: Option<TodoStatus>,
        priority: Option<TodoPriority>,
        blocker: Option<Option<String>>,
        plan_ref: Option<Option<crate::plan_corpus::PlanAddress>>,
    },
    Remove {
        id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TodoState {
    pub items: Vec<TodoItem>,
    pub revision: u64,
    pub reminder_pending: bool,
    pub tool_calls_since_injection: usize,
}

#[derive(Debug, Error)]
pub enum TodoStateError {
    #[error("Todo mode is disabled for this model profile")]
    ModeDisabled,
    #[error("Model profile does not allow todo writes")]
    WriteNotAllowed,
    #[error("Todo list exceeds maximum of {max} items (got {got}); item {dropped} beyond the cap was dropped and the previous list was NOT written")]
    TooManyItems {
        max: usize,
        got: usize,
        dropped: String,
    },
    #[error("Multiple items marked as in_progress (require_single_in_progress is enabled)")]
    MultipleInProgress,
    #[error("Blocked item missing blocker reason (require_blocker_reason is enabled)")]
    MissingBlockerReason,
    #[error("Invalid status: {0}")]
    InvalidStatus(String),
    #[error("Todo item {index} content exceeds {max} characters")]
    ContentTooLong { index: usize, max: usize },
    #[error("Todo item {index} contains a control character")]
    ControlCharacter { index: usize },
    #[error("Todo list exceeds {max} bytes")]
    ListTooLarge { max: usize },
    #[error("Todo item id is empty or duplicated: {0}")]
    DuplicateId(String),
    #[error("Invalid plan_ref: {0}")]
    InvalidPlanAddress(String),
    #[error("No todo item exists with id {0}")]
    UnknownId(String),
}

impl TodoItem {
    /// String form of status, used for snapshot payloads.
    pub fn status_str(&self) -> &'static str {
        match self.status {
            TodoStatus::Pending => "pending",
            TodoStatus::InProgress => "in_progress",
            TodoStatus::Completed => "completed",
            TodoStatus::Blocked => "blocked",
            TodoStatus::Cancelled => "cancelled",
        }
    }

    pub fn priority_str(&self) -> &'static str {
        match self.priority {
            TodoPriority::Low => "low",
            TodoPriority::Medium => "medium",
            TodoPriority::High => "high",
        }
    }

    /// Snapshot the todo item for inclusion in an `AppEvent::TodoUpdated`
    /// event so the TUI can render without re-reading the in-memory
    /// state.
    pub fn to_snapshot(&self) -> crate::bus::events::TodoItemSnapshot {
        crate::bus::events::TodoItemSnapshot {
            id: self.id.clone(),
            content: self.content.clone(),
            status: self.status_str().to_string(),
            priority: self.priority_str().to_string(),
        }
    }

    pub fn to_session_input(&self, _position: i64) -> crate::session::models::TodoItemInput {
        let status = match self.status {
            TodoStatus::Pending => "pending".to_string(),
            TodoStatus::InProgress => "in_progress".to_string(),
            TodoStatus::Completed => "completed".to_string(),
            TodoStatus::Blocked => "blocked".to_string(),
            TodoStatus::Cancelled => "cancelled".to_string(),
        };
        let priority = match self.priority {
            TodoPriority::Low => "low".to_string(),
            TodoPriority::Medium => "medium".to_string(),
            TodoPriority::High => "high".to_string(),
        };
        crate::session::models::TodoItemInput {
            id: Some(self.id.clone()),
            content: self.content.clone(),
            status,
            priority,
            blocker: self.blocker.clone(),
            plan_ref_json: self
                .plan_ref
                .as_ref()
                .and_then(|address| serde_json::to_string(address).ok()),
            plan_digest: self.plan_digest.clone(),
        }
    }

    pub fn from_session_model(model: &crate::session::models::TodoItem) -> Self {
        let status = match model.status.as_str() {
            "pending" => TodoStatus::Pending,
            "in_progress" => TodoStatus::InProgress,
            "completed" => TodoStatus::Completed,
            "blocked" => TodoStatus::Blocked,
            "cancelled" => TodoStatus::Cancelled,
            _ => TodoStatus::Pending,
        };
        let priority = match model.priority.as_str() {
            "low" => TodoPriority::Low,
            "medium" => TodoPriority::Medium,
            "high" => TodoPriority::High,
            _ => TodoPriority::Medium,
        };
        TodoItem {
            id: model
                .id
                .clone()
                .unwrap_or_else(|| format!("legacy-{}", model.position)),
            content: model.content.clone(),
            status,
            priority,
            blocker: model.blocker.clone(),
            plan_ref: model
                .plan_ref_json
                .as_deref()
                .and_then(|value| serde_json::from_str(value).ok()),
            plan_digest: model.plan_digest.clone(),
        }
    }
}

impl TodoState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Rehydrate from the durable per-session todo rows.
    ///
    /// An **empty** store is treated as "nothing persisted", not as "the list
    /// is now empty". This is the only rehydration path for the per-turn
    /// `TodoState`, so clearing on an empty read wiped the live list whenever a
    /// turn boundary coincided with a store that had not been written yet —
    /// the user saw the todo list vanish on resume/pause. Callers that
    /// genuinely mean "clear the list" set it explicitly instead.
    ///
    /// Rehydration leaves this in-memory turn's revision untouched. The
    /// revision is per-turn and does not establish ordering across turns.
    pub fn load_from_session(&mut self, session_items: Vec<crate::session::models::TodoItem>) {
        if session_items.is_empty() {
            return;
        }
        self.items = session_items
            .iter()
            .map(TodoItem::from_session_model)
            .collect();
        let all_done = self.is_all_done();
        self.reminder_pending = !all_done && !self.items.is_empty();
        self.tool_calls_since_injection = 0;
    }

    /// Explicitly clear the todo list. Separate from
    /// [`Self::load_from_session`] precisely so an empty *read* cannot be
    /// mistaken for a clear.
    pub fn clear(&mut self) {
        self.items.clear();
        self.reminder_pending = false;
        self.tool_calls_since_injection = 0;
    }

    pub fn replace_from_model(
        &mut self,
        items: Vec<TodoItem>,
        policy: &TaskStatePolicy,
    ) -> Result<(), TodoStateError> {
        self.apply_operation(TodoOperation::Replace(items), policy)
    }

    /// Build and validate a candidate without mutating this state.
    pub fn candidate_for_operation(
        &self,
        operation: TodoOperation,
        policy: &TaskStatePolicy,
    ) -> Result<Vec<TodoItem>, TodoStateError> {
        if policy.mode == TodoMode::Disabled {
            return Err(TodoStateError::ModeDisabled);
        }
        if !policy.allow_model_todo_write {
            return Err(TodoStateError::WriteNotAllowed);
        }
        let mut candidate = self.items.clone();
        match operation {
            TodoOperation::Replace(items) => candidate = items,
            TodoOperation::Add(item) => candidate.push(item),
            TodoOperation::Update {
                id,
                content,
                status,
                priority,
                blocker,
                plan_ref,
            } => {
                let item = candidate
                    .iter_mut()
                    .find(|item| item.id == id)
                    .ok_or_else(|| TodoStateError::UnknownId(id.clone()))?;
                if let Some(content) = content {
                    item.content = content;
                }
                if let Some(status) = status {
                    item.status = status;
                }
                if let Some(priority) = priority {
                    item.priority = priority;
                }
                if let Some(blocker) = blocker {
                    item.blocker = blocker;
                }
                if let Some(plan_ref) = plan_ref {
                    item.plan_ref = plan_ref;
                    item.plan_digest = None;
                }
            }
            TodoOperation::Remove { id } => {
                let Some(index) = candidate.iter().position(|item| item.id == id) else {
                    return Err(TodoStateError::UnknownId(id));
                };
                candidate.remove(index);
            }
        }
        Self::validate_candidate(&candidate, policy)?;
        Ok(candidate)
    }

    fn validate_candidate(
        items: &[TodoItem],
        policy: &TaskStatePolicy,
    ) -> Result<(), TodoStateError> {
        // Check item-level constraints before the count so an invalid 513th
        // item reports its content error rather than hiding it behind the cap.
        let mut ids = std::collections::HashSet::with_capacity(items.len());
        let mut bytes = 0usize;
        for (index, item) in items.iter().enumerate() {
            if item.id.is_empty() || !ids.insert(item.id.as_str()) {
                return Err(TodoStateError::DuplicateId(item.id.clone()));
            }
            if let Some(address) = &item.plan_ref {
                address
                    .validate()
                    .map_err(|error| TodoStateError::InvalidPlanAddress(error.to_string()))?;
            }
            let content_chars = item.content.chars().count();
            if content_chars > MAX_TODO_ITEM_CONTENT_CHARS {
                return Err(TodoStateError::ContentTooLong {
                    index,
                    max: MAX_TODO_ITEM_CONTENT_CHARS,
                });
            }
            if item.content.chars().any(char::is_control) {
                return Err(TodoStateError::ControlCharacter { index });
            }
            bytes = bytes
                .saturating_add(item.id.len())
                .saturating_add(item.content.len())
                .saturating_add(item.blocker.as_ref().map_or(0, String::len))
                .saturating_add(item.status_str().len())
                .saturating_add(item.priority_str().len())
                .saturating_add(3);
            if bytes > MAX_TODO_LIST_BYTES {
                return Err(TodoStateError::ListTooLarge {
                    max: MAX_TODO_LIST_BYTES,
                });
            }
        }

        let max = effective_todo_limit(policy);
        if items.len() > max {
            let dropped = items
                .get(max)
                .map(|item| {
                    let preview: String = item.content.chars().take(80).collect();
                    format!("'{}' (id {})", preview, item.id)
                })
                .unwrap_or_else(|| "unknown".to_string());
            return Err(TodoStateError::TooManyItems {
                max,
                got: items.len(),
                dropped,
            });
        }
        if policy.require_single_in_progress
            && items
                .iter()
                .filter(|item| item.status == TodoStatus::InProgress)
                .count()
                > 1
        {
            return Err(TodoStateError::MultipleInProgress);
        }
        if policy.require_blocker_reason
            && items.iter().any(|item| {
                item.status == TodoStatus::Blocked
                    && item
                        .blocker
                        .as_ref()
                        .is_none_or(|reason| reason.trim().is_empty())
            })
        {
            return Err(TodoStateError::MissingBlockerReason);
        }
        Ok(())
    }

    pub fn apply_operation(
        &mut self,
        operation: TodoOperation,
        policy: &TaskStatePolicy,
    ) -> Result<(), TodoStateError> {
        let items = self.candidate_for_operation(operation, policy)?;
        self.items = items;
        self.revision += 1;
        self.reminder_pending = !self.is_all_done();
        Ok(())
    }

    pub fn active_item(&self) -> Option<&TodoItem> {
        self.items
            .iter()
            .find(|i| i.status == TodoStatus::InProgress)
    }

    pub fn unfinished_items(&self) -> impl Iterator<Item = &TodoItem> {
        self.items
            .iter()
            .filter(|i| !matches!(i.status, TodoStatus::Completed | TodoStatus::Cancelled))
    }

    pub fn is_all_done(&self) -> bool {
        self.items
            .iter()
            .all(|i| matches!(i.status, TodoStatus::Completed | TodoStatus::Cancelled))
    }

    pub fn compact_projection(&self, policy: &TaskStatePolicy) -> Option<String> {
        use crate::model_profile::types::TodoMode;

        if policy.mode == TodoMode::Disabled {
            return None;
        }
        if self.items.is_empty() {
            return None;
        }

        let unfinished: Vec<&TodoItem> = self.unfinished_items().collect();
        if unfinished.is_empty() {
            return None;
        }

        let expose_completed = match policy.expose_completed_items {
            CompletedTodoExposure::Full => true,
            CompletedTodoExposure::SummaryOnly => false,
            CompletedTodoExposure::NoneUnlessAsked => false,
        };

        let mut display_items: Vec<&TodoItem> = if expose_completed {
            self.items.iter().collect()
        } else {
            unfinished
        };
        display_items.sort_by_key(|item| match item.status {
            TodoStatus::InProgress => 0,
            TodoStatus::Blocked => 1,
            TodoStatus::Pending => 2,
            TodoStatus::Completed => 3,
            TodoStatus::Cancelled => 4,
        });
        display_items.truncate(MAX_TODO_WINDOW_ITEMS);

        let mut result = String::new();
        match policy.mode {
            TodoMode::SparsePlan => {
                let in_progress: Vec<&TodoItem> = display_items
                    .iter()
                    .filter(|i| i.status == TodoStatus::InProgress)
                    .copied()
                    .collect();
                let pending: Vec<&TodoItem> = display_items
                    .iter()
                    .filter(|i| i.status == TodoStatus::Pending)
                    .copied()
                    .collect();
                let blocked: Vec<&TodoItem> = display_items
                    .iter()
                    .filter(|i| i.status == TodoStatus::Blocked)
                    .copied()
                    .collect();

                result.push_str("Active task state: ");
                let mut parts = Vec::new();
                for item in &in_progress {
                    parts.push(format!("in_progress: {}", item.content));
                }
                for item in &blocked {
                    parts.push(format!("blocked: {}", item.content));
                }
                for item in &pending {
                    parts.push(format!("pending: {}", item.content));
                }
                result.push_str(&parts.join("; "));
                result
                    .push_str(". Continue from the active item unless the user changes direction.");
            }
            TodoMode::ExplicitTodo => {
                result.push_str("Active todo state:\n");
                for item in &display_items {
                    let status = match item.status {
                        TodoStatus::Pending => "pending",
                        TodoStatus::InProgress => "in_progress",
                        TodoStatus::Completed => "completed",
                        TodoStatus::Blocked => "blocked",
                        TodoStatus::Cancelled => "cancelled",
                    };
                    result.push_str(&format!("- {}: {}\n", status, item.content));
                }
                result.push_str(
                    "Continue from the in-progress item unless the user changes direction.",
                );
            }
            TodoMode::GuidedCurrentTask => {
                let unfinished_display: Vec<&TodoItem> = if expose_completed {
                    self.items.iter().collect()
                } else {
                    self.unfinished_items().collect()
                };
                if let Some(active) = self.active_item() {
                    result.push_str(&format!(
                        "Current task: {}. Do this task only. Report a blocker if unable to continue.",
                        active.content
                    ));
                    if let Some(next) = unfinished_display
                        .iter()
                        .find(|i| i.status == TodoStatus::Pending)
                    {
                        result.push_str(&format!("\nNext task: {}.", next.content));
                    }
                } else if let Some(first) = unfinished_display.first() {
                    result.push_str(&format!(
                        "Next task: {}. Do this task only. Report a blocker if unable to continue.",
                        first.content
                    ));
                }
            }
            TodoMode::Disabled => return None,
        }

        Some(bounded_projection(result))
    }

    pub fn plan_spine_projection(&self, policy: &TaskStatePolicy) -> Option<String> {
        if !self.items.iter().any(|item| item.plan_ref.is_some()) {
            return None;
        }
        let task_window = self.compact_projection(policy)?;
        let mut text = format!(
            "Planning corpus spine\nStanding instructions: Use todoread detail to resolve each linked section; read its body only when needed. Addresses and digests are not section content.\n{task_window}\nDocument and section index:\n"
        );
        for item in self
            .items
            .iter()
            .filter(|item| item.plan_ref.is_some())
            .take(MAX_TODO_WINDOW_ITEMS)
        {
            if let Some(address) = &item.plan_ref {
                text.push_str(&format!("- {}#{}\n", address.doc, address.anchor));
            }
        }
        Some(bounded_spine_bytes(text))
    }

    pub fn bounded_echo(&self) -> String {
        let counts = [
            ("pending", TodoStatus::Pending),
            ("in_progress", TodoStatus::InProgress),
            ("blocked", TodoStatus::Blocked),
            ("completed", TodoStatus::Completed),
            ("cancelled", TodoStatus::Cancelled),
        ];
        let mut result = format!("Todos: {} total", self.items.len());
        for (label, status) in counts {
            let count = self
                .items
                .iter()
                .filter(|item| item.status == status)
                .count();
            result.push_str(&format!(", {label}={count}"));
        }
        for item in self.items.iter().take(MAX_TODO_ECHO_ITEMS) {
            result.push_str(&format!(
                "\n- [{}] {} (id: {})",
                item.status_str(),
                item.content,
                item.id
            ));
        }
        if self.items.len() > MAX_TODO_ECHO_ITEMS {
            result.push_str(&format!(
                "\n… {} more",
                self.items.len() - MAX_TODO_ECHO_ITEMS
            ));
        }
        bounded_projection(result)
    }

    pub fn full_projection_for_user(&self) -> String {
        if self.items.is_empty() {
            return "No todos.".to_string();
        }
        let mut result = String::from("Todos:\n");
        for (i, item) in self.items.iter().enumerate() {
            let status = match item.status {
                TodoStatus::Pending => "pending",
                TodoStatus::InProgress => "in_progress",
                TodoStatus::Completed => "completed",
                TodoStatus::Blocked => "blocked",
                TodoStatus::Cancelled => "cancelled",
            };
            let priority = match item.priority {
                TodoPriority::Low => "low",
                TodoPriority::Medium => "medium",
                TodoPriority::High => "high",
            };
            result.push_str(&format!(
                "{}. [{}] {} (priority: {})\n",
                i + 1,
                status,
                item.content,
                priority
            ));
        }
        result
    }
}

fn bounded_projection(value: String) -> String {
    if value.chars().count() <= MAX_TODO_PROJECTION_CHARS {
        return value;
    }
    let mut bounded: String = value.chars().take(MAX_TODO_PROJECTION_CHARS - 1).collect();
    bounded.push('…');
    bounded
}

fn bounded_spine_bytes(mut value: String) -> String {
    if value.len() < MAX_PLAN_SPINE_BYTES {
        return value;
    }

    const INDEX_HEADER: &str = "
Document and section index:
";
    if let Some(index_start) = value
        .find(INDEX_HEADER)
        .map(|start| start + INDEX_HEADER.len())
    {
        while value.len() >= MAX_PLAN_SPINE_BYTES {
            let Some(last_item) = value[index_start..].rfind(
                "
- ",
            ) else {
                break;
            };
            value.truncate(index_start + last_item);
        }
    }
    if value.len() < MAX_PLAN_SPINE_BYTES {
        return value;
    }

    let index_start = value.find(INDEX_HEADER).unwrap_or(value.len());
    if let Some(last_item) = value[..index_start].rfind(
        "
- ",
    ) {
        value.truncate(last_item);
    }
    if value.len() < MAX_PLAN_SPINE_BYTES {
        return value;
    }

    let mut end = MAX_PLAN_SPINE_BYTES - 1 - '…'.len_utf8();
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    let mut bounded = value[..end].to_owned();
    bounded.push('…');
    bounded
}

/// Build a compact reminder string for injection into the agent loop.
pub fn build_todo_reminder(todo: &TodoState, policy: &TaskStatePolicy) -> Option<String> {
    if policy.mode == TodoMode::Disabled {
        return None;
    }
    if todo.items.is_empty() {
        return None;
    }
    if !todo.reminder_pending
        && todo.tool_calls_since_injection < policy.inject_after_tool_calls.unwrap_or(usize::MAX)
    {
        return None;
    }
    todo.plan_spine_projection(policy)
        .or_else(|| todo.compact_projection(policy))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session_todo(content: &str) -> crate::session::models::TodoItem {
        crate::session::models::TodoItem {
            session_id: "s1".into(),
            id: Some(format!("test-{}", content)),
            content: content.into(),
            status: "pending".into(),
            priority: "medium".into(),
            blocker: None,
            plan_ref_json: None,
            plan_digest: None,
            position: 0,
            time_created: 0,
            time_updated: 0,
        }
    }

    #[test]
    fn empty_rehydration_preserves_the_live_list() {
        // Regression: `load_from_session` used to overwrite unconditionally, so
        // a turn boundary that rehydrated from a not-yet-written store wiped
        // the todo list the user was looking at (the visible symptom of
        // "todos vanish when the agent pauses").
        let mut state = TodoState::new();
        state.load_from_session(vec![session_todo("keep me"), session_todo("and me")]);
        assert_eq!(state.items.len(), 2);

        state.load_from_session(Vec::new());
        assert_eq!(
            state.items.len(),
            2,
            "an empty read must not be treated as a clear"
        );

        // A genuine clear is explicit, and only explicit.
        state.clear();
        assert!(state.items.is_empty());
    }

    #[test]
    fn rehydration_replaces_content_and_keeps_revision_monotonic() {
        let mut state = TodoState::new();
        state.load_from_session(vec![session_todo("old")]);
        let baseline = state.revision;

        state.load_from_session(vec![session_todo("new-a"), session_todo("new-b")]);
        assert_eq!(state.items.len(), 2);
        assert!(
            !state.items.iter().any(|i| i.content == "old"),
            "a non-empty read must replace the list"
        );

        // Revision is never rewound by a rehydration; a restarted counter
        // makes a subsequent write look stale to revision-gating consumers.
        state.load_from_session(vec![]);
        assert_eq!(state.revision, baseline);
    }

    fn make_policy() -> TaskStatePolicy {
        TaskStatePolicy::explicit_todo()
    }

    fn make_item(id: &str, content: &str, status: TodoStatus) -> TodoItem {
        TodoItem {
            id: id.to_string(),
            content: content.to_string(),
            status,
            priority: TodoPriority::Medium,
            blocker: None,
            plan_ref: None,
            plan_digest: None,
        }
    }

    fn assert_rejected_preserves(
        state: &mut TodoState,
        policy: &TaskStatePolicy,
        operation: TodoOperation,
        expected: fn(&TodoStateError) -> bool,
    ) {
        let before = state.clone();
        let error = state.apply_operation(operation, policy).unwrap_err();
        assert!(
            expected(&error),
            "unexpected todo validation error: {error}"
        );
        assert_eq!(
            state, &before,
            "a rejected operation must leave the full state unchanged"
        );
    }

    #[test]
    fn no_corpus_todo_reminder_matches_the_existing_projection() {
        let mut todo = TodoState::new();
        todo.items = vec![make_item("one", "baseline item", TodoStatus::Pending)];
        todo.reminder_pending = true;
        let policy = make_policy();
        assert_eq!(
            build_todo_reminder(&todo, &policy),
            todo.compact_projection(&policy),
            "without corpus links, the baseline reminder remains byte-identical"
        );
    }

    #[test]
    fn test_replace_basic() {
        let mut state = TodoState::new();
        let policy = make_policy();
        let items = vec![
            make_item("1", "Task A", TodoStatus::InProgress),
            make_item("2", "Task B", TodoStatus::Pending),
        ];
        state.replace_from_model(items, &policy).unwrap();
        assert_eq!(state.revision, 1);
        assert!(state.reminder_pending);
        assert_eq!(state.items.len(), 2);
    }

    #[test]
    fn test_active_item() {
        let mut state = TodoState::new();
        let policy = make_policy();
        let items = vec![
            make_item("1", "Task A", TodoStatus::Pending),
            make_item("2", "Task B", TodoStatus::InProgress),
        ];
        state.replace_from_model(items, &policy).unwrap();
        let active = state.active_item().unwrap();
        assert_eq!(active.content, "Task B");
    }

    #[test]
    fn test_is_all_done() {
        let mut state = TodoState::new();
        let policy = make_policy();
        let items = vec![
            make_item("1", "Task A", TodoStatus::Completed),
            make_item("2", "Task B", TodoStatus::Cancelled),
        ];
        state.replace_from_model(items, &policy).unwrap();
        assert!(state.is_all_done());
        assert!(!state.reminder_pending);
    }

    #[test]
    fn test_disabled_rejects() {
        let mut state = TodoState::new();
        let policy = TaskStatePolicy::disabled();
        let items = vec![make_item("1", "Task A", TodoStatus::Pending)];
        let err = state.replace_from_model(items, &policy).unwrap_err();
        assert!(matches!(err, TodoStateError::ModeDisabled));
    }

    #[test]
    fn test_write_not_allowed() {
        let mut state = TodoState::new();
        let mut policy = make_policy();
        policy.allow_model_todo_write = false;
        let items = vec![make_item("1", "Task A", TodoStatus::Pending)];
        let err = state.replace_from_model(items, &policy).unwrap_err();
        assert!(matches!(err, TodoStateError::WriteNotAllowed));
    }

    #[test]
    fn test_too_many_items() {
        let mut state = TodoState::new();
        let mut policy = make_policy();
        policy.max_total_items = 2;
        let items = vec![
            make_item("1", "A", TodoStatus::Pending),
            make_item("2", "B", TodoStatus::Pending),
            make_item("3", "C", TodoStatus::Pending),
        ];
        let err = state.replace_from_model(items, &policy).unwrap_err();
        assert!(matches!(err, TodoStateError::TooManyItems { .. }));
        let msg = err.to_string();
        assert!(
            msg.contains("NOT written"),
            "cap error must state the previous list was not written, got: {msg}"
        );
        assert!(
            msg.contains('C') || msg.contains('3'),
            "cap error must name the dropped item, got: {msg}"
        );
        assert!(
            state.items.is_empty(),
            "rejected write must leave the previous list untouched"
        );
    }

    #[test]
    fn explicit_todo_allows_parallel_in_progress_items_by_default() {
        let mut state = TodoState::new();
        let policy = make_policy();
        assert!(!policy.require_single_in_progress);
        let items = vec![
            make_item("1", "A", TodoStatus::InProgress),
            make_item("2", "B", TodoStatus::InProgress),
        ];
        state.replace_from_model(items, &policy).unwrap();
        assert_eq!(state.items.len(), 2);
        assert_eq!(state.revision, 1);
    }

    #[test]
    fn explicit_todo_config_can_restore_single_in_progress_rule() {
        let policy = TaskStatePolicy::explicit_todo().apply_config(
            &crate::model_profile::types::TaskStatePolicyConfig {
                require_single_in_progress: Some(true),
                ..Default::default()
            },
        );
        assert!(policy.require_single_in_progress);
        assert!(TaskStatePolicy::guided_current_task().require_single_in_progress);
    }

    #[test]
    fn strict_single_in_progress_rejection_preserves_previous_state() {
        let mut state = TodoState::new();
        let policy = make_policy();
        state
            .replace_from_model(
                vec![make_item("old", "Existing", TodoStatus::InProgress)],
                &policy,
            )
            .unwrap();
        let revision = state.revision;
        let mut strict = policy;
        strict.require_single_in_progress = true;
        let err = state
            .replace_from_model(
                vec![
                    make_item("1", "A", TodoStatus::InProgress),
                    make_item("2", "B", TodoStatus::InProgress),
                ],
                &strict,
            )
            .unwrap_err();
        assert!(matches!(err, TodoStateError::MultipleInProgress));
        assert_eq!(state.revision, revision);
        assert_eq!(state.items[0].id, "old");
    }

    #[test]
    fn test_missing_blocker_reason() {
        let mut state = TodoState::new();
        let mut policy = make_policy();
        policy.require_blocker_reason = true;
        let items = vec![TodoItem {
            id: "1".to_string(),
            content: "A".to_string(),
            status: TodoStatus::Blocked,
            priority: TodoPriority::Medium,
            blocker: None,
            plan_ref: None,
            plan_digest: None,
        }];
        let err = state.replace_from_model(items, &policy).unwrap_err();
        assert!(matches!(err, TodoStateError::MissingBlockerReason));
    }

    #[test]
    fn test_compact_projection_explicit_todo() {
        let mut state = TodoState::new();
        let policy = make_policy();
        let items = vec![
            make_item("1", "Task A", TodoStatus::InProgress),
            make_item("2", "Task B", TodoStatus::Pending),
        ];
        state.replace_from_model(items, &policy).unwrap();
        let proj = state.compact_projection(&policy).unwrap();
        assert!(proj.contains("in_progress: Task A"));
        assert!(proj.contains("pending: Task B"));
    }

    #[test]
    fn test_compact_projection_sparse_plan() {
        let mut state = TodoState::new();
        let policy = TaskStatePolicy::sparse_plan();
        let items = vec![
            make_item("1", "Task A", TodoStatus::InProgress),
            make_item("2", "Task B", TodoStatus::Pending),
        ];
        state.replace_from_model(items, &policy).unwrap();
        let proj = state.compact_projection(&policy).unwrap();
        assert!(proj.contains("Active task state:"));
        assert!(proj.contains("in_progress: Task A"));
    }

    #[test]
    fn test_compact_projection_guided() {
        let mut state = TodoState::new();
        let mut policy = TaskStatePolicy::guided_current_task();
        // guided_current_task has allow_model_todo_write=false, so we bypass replace_from_model
        // and test compact_projection directly with manually set items.
        policy.allow_model_todo_write = true;
        let items = vec![
            make_item("1", "Task A", TodoStatus::InProgress),
            make_item("2", "Task B", TodoStatus::Pending),
        ];
        state.replace_from_model(items, &policy).unwrap();
        let proj = state.compact_projection(&policy).unwrap();
        assert!(proj.contains("Current task: Task A"));
        assert!(proj.contains("Next task: Task B"));
    }

    #[test]
    fn test_empty_list_clears_state() {
        let mut state = TodoState::new();
        let policy = make_policy();
        let items = vec![make_item("1", "Task A", TodoStatus::InProgress)];
        state.replace_from_model(items, &policy).unwrap();
        assert_eq!(state.items.len(), 1);

        state.replace_from_model(vec![], &policy).unwrap();
        assert!(state.items.is_empty());
        assert_eq!(state.revision, 2);
    }

    #[test]
    fn test_build_todo_reminder_disabled() {
        let state = TodoState::new();
        let policy = TaskStatePolicy::disabled();
        assert!(build_todo_reminder(&state, &policy).is_none());
    }

    #[test]
    fn test_build_todo_reminder_empty() {
        let state = TodoState::new();
        let policy = make_policy();
        assert!(build_todo_reminder(&state, &policy).is_none());
    }

    #[test]
    fn add_update_remove_operations_preserve_identity_and_untouched_fields() {
        let mut state = TodoState::new();
        let policy = make_policy();
        let first = TodoItem {
            id: "first".into(),
            content: "First".into(),
            status: TodoStatus::Pending,
            priority: TodoPriority::High,
            blocker: Some("existing blocker".into()),
            plan_ref: None,
            plan_digest: None,
        };
        let second = make_item("second", "Second", TodoStatus::Pending);
        state
            .replace_from_model(vec![first.clone(), second], &policy)
            .unwrap();

        let added = make_item("third", "Third", TodoStatus::Pending);
        state
            .apply_operation(TodoOperation::Add(added.clone()), &policy)
            .unwrap();
        assert_eq!(
            state.items,
            vec![
                first.clone(),
                make_item("second", "Second", TodoStatus::Pending),
                added.clone()
            ]
        );

        state
            .apply_operation(
                TodoOperation::Update {
                    id: "second".into(),
                    content: Some("Second revised".into()),
                    status: Some(TodoStatus::Blocked),
                    priority: Some(TodoPriority::Low),
                    blocker: Some(Some("waiting on input".into())),
                    plan_ref: None,
                },
                &policy,
            )
            .unwrap();
        let updated = TodoItem {
            id: "second".into(),
            content: "Second revised".into(),
            status: TodoStatus::Blocked,
            priority: TodoPriority::Low,
            blocker: Some("waiting on input".into()),
            plan_ref: None,
            plan_digest: None,
        };
        assert_eq!(state.items, vec![first.clone(), updated.clone(), added]);

        state
            .apply_operation(TodoOperation::Remove { id: "first".into() }, &policy)
            .unwrap();
        assert_eq!(
            state.items,
            vec![updated, make_item("third", "Third", TodoStatus::Pending)]
        );
    }

    #[test]
    fn rejected_operations_preserve_the_full_todo_state() {
        let mut policy = make_policy();
        policy.max_total_items = MAX_TODO_ITEMS;
        policy.require_single_in_progress = true;
        policy.require_blocker_reason = true;
        let mut state = TodoState::new();
        state
            .replace_from_model(
                vec![
                    make_item("first", "First", TodoStatus::InProgress),
                    make_item("second", "Second", TodoStatus::Pending),
                ],
                &policy,
            )
            .unwrap();

        assert_rejected_preserves(
            &mut state,
            &policy,
            TodoOperation::Update {
                id: "missing".into(),
                content: Some("changed".into()),
                status: None,
                priority: None,
                blocker: None,
                plan_ref: None,
            },
            |error| matches!(error, TodoStateError::UnknownId(_)),
        );
        assert_rejected_preserves(
            &mut state,
            &policy,
            TodoOperation::Add(make_item("first", "duplicate", TodoStatus::Pending)),
            |error| matches!(error, TodoStateError::DuplicateId(_)),
        );
        assert_rejected_preserves(
            &mut state,
            &policy,
            TodoOperation::Update {
                id: "second".into(),
                content: None,
                status: Some(TodoStatus::InProgress),
                priority: None,
                blocker: None,
                plan_ref: None,
            },
            |error| matches!(error, TodoStateError::MultipleInProgress),
        );
        assert_rejected_preserves(
            &mut state,
            &policy,
            TodoOperation::Update {
                id: "second".into(),
                content: None,
                status: Some(TodoStatus::Blocked),
                priority: None,
                blocker: None,
                plan_ref: None,
            },
            |error| matches!(error, TodoStateError::MissingBlockerReason),
        );
        assert_rejected_preserves(
            &mut state,
            &policy,
            TodoOperation::Update {
                id: "second".into(),
                content: Some("x".repeat(MAX_TODO_ITEM_CONTENT_CHARS + 1)),
                status: None,
                priority: None,
                blocker: None,
                plan_ref: None,
            },
            |error| matches!(error, TodoStateError::ContentTooLong { index: 1, .. }),
        );
    }

    #[test]
    fn configured_item_limit_is_clamped_and_accepts_exactly_the_hard_cap() {
        let mut policy = make_policy();
        policy.max_total_items = 10_000;
        assert_eq!(effective_todo_limit(&policy), MAX_TODO_ITEMS);

        let items: Vec<TodoItem> = (0..MAX_TODO_ITEMS)
            .map(|index| make_item(&format!("id-{index}"), "step", TodoStatus::Pending))
            .collect();
        let mut state = TodoState::new();
        state.replace_from_model(items, &policy).unwrap();
        assert_eq!(state.items.len(), MAX_TODO_ITEMS);

        let error = state
            .candidate_for_operation(
                TodoOperation::Add(make_item("over-cap", "next", TodoStatus::Pending)),
                &policy,
            )
            .unwrap_err();
        assert!(matches!(
            error,
            TodoStateError::TooManyItems { max, got, .. }
                if max == MAX_TODO_ITEMS && got == MAX_TODO_ITEMS + 1
        ));
        let message = error.to_string();
        assert!(message.contains("maximum of 512"));
        assert!(message.contains("got 513"));
        assert!(message.contains("over-cap"));
        assert_eq!(state.items.len(), MAX_TODO_ITEMS);
    }

    #[test]
    fn overlong_513th_item_is_rejected_by_content_before_count() {
        let mut policy = make_policy();
        policy.max_total_items = MAX_TODO_ITEMS;
        let mut previous = TodoState::new();
        previous
            .replace_from_model(
                vec![make_item("existing", "keep", TodoStatus::Pending)],
                &policy,
            )
            .unwrap();
        let before = previous.clone();
        let mut candidate: Vec<TodoItem> = (0..MAX_TODO_ITEMS)
            .map(|index| make_item(&format!("id-{index}"), "step", TodoStatus::Pending))
            .collect();
        candidate.push(make_item(
            "too-long",
            &"x".repeat(MAX_TODO_ITEM_CONTENT_CHARS + 1),
            TodoStatus::Pending,
        ));

        let error = previous.replace_from_model(candidate, &policy).unwrap_err();
        assert!(matches!(
            error,
            TodoStateError::ContentTooLong {
                index: MAX_TODO_ITEMS,
                max: MAX_TODO_ITEM_CONTENT_CHARS
            }
        ));
        assert_eq!(previous, before);
    }

    #[test]
    fn list_byte_limit_and_render_control_characters_are_enforced_atomically() {
        let mut policy = make_policy();
        policy.max_total_items = MAX_TODO_ITEMS;
        let mut state = TodoState::new();
        state
            .replace_from_model(
                vec![make_item("old", "stable", TodoStatus::Pending)],
                &policy,
            )
            .unwrap();
        let before = state.clone();

        let oversized: Vec<TodoItem> = (0..MAX_TODO_ITEMS)
            .map(|index| {
                make_item(
                    &format!("id-{index}"),
                    &"x".repeat(MAX_TODO_ITEM_CONTENT_CHARS),
                    TodoStatus::Pending,
                )
            })
            .collect();
        let error = state.replace_from_model(oversized, &policy).unwrap_err();
        assert!(matches!(
            error,
            TodoStateError::ListTooLarge {
                max: MAX_TODO_LIST_BYTES
            }
        ));
        assert_eq!(state, before);

        let error = state
            .apply_operation(
                TodoOperation::Add(make_item("bad-line", "line\nbreak", TodoStatus::Pending)),
                &policy,
            )
            .unwrap_err();
        assert!(matches!(
            error,
            TodoStateError::ControlCharacter { index: 1 }
        ));
        assert_eq!(state, before);
    }

    #[test]
    fn reminder_prioritizes_active_and_blocked_items_before_pending_window() {
        let policy = make_policy();
        let mut state = TodoState::new();
        let mut items: Vec<TodoItem> = (0..16)
            .map(|index| make_item(&format!("pending-{index}"), "pending", TodoStatus::Pending))
            .collect();
        items.push(make_item(
            "blocked-late",
            "blocked-late",
            TodoStatus::Blocked,
        ));
        items.push(make_item(
            "active-late",
            "active-late",
            TodoStatus::InProgress,
        ));
        state.replace_from_model(items, &policy).unwrap();

        let projection = state.compact_projection(&policy).unwrap();
        assert!(projection.contains("in_progress: active-late"));
        assert!(projection.contains("blocked: blocked-late"));
        assert!(!projection.contains("pending-15"));
    }

    #[test]
    fn maximum_sized_todo_injection_is_measured_and_bounded() {
        let mut policy = make_policy();
        policy.max_total_items = 10_000;
        let items: Vec<TodoItem> = (0..MAX_TODO_ITEMS)
            .map(|index| {
                make_item(
                    &format!("id-{index}"),
                    &"x".repeat(400),
                    TodoStatus::Pending,
                )
            })
            .collect();
        let mut state = TodoState::new();
        state.replace_from_model(items, &policy).unwrap();
        assert_eq!(state.items.len(), MAX_TODO_ITEMS);

        let reminder = build_todo_reminder(&state, &policy).unwrap();
        let measured_chars = reminder.chars().count();
        println!("512-item todo injection: {measured_chars} characters");
        assert!(measured_chars <= MAX_TODO_PROJECTION_CHARS);
    }

    #[test]
    fn echo_is_capped_and_reports_full_status_counts() {
        let policy = make_policy();
        let mut state = TodoState::new();
        let items: Vec<TodoItem> = (0..10)
            .map(|index| {
                make_item(
                    &format!("id-{index}"),
                    &format!("item-{index}"),
                    TodoStatus::Pending,
                )
            })
            .collect();
        state.replace_from_model(items, &policy).unwrap();

        let echo = state.bounded_echo();
        assert!(echo.contains("Todos: 10 total, pending=10"));
        assert_eq!(echo.matches("\n- [pending]").count(), MAX_TODO_ECHO_ITEMS);
        assert!(echo.contains("item-7"));
        assert!(!echo.contains("item-8"));
        assert!(echo.contains("… 2 more"));
    }
}
