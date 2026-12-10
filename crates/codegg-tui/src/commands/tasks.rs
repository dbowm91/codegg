//! Task, template, notification, and miscellaneous command handlers.

use crate::app::send_tui;
use crate::app::App;
use crate::app::Dialog;
use crate::app::TuiCommand;
use crate::async_cmd::spawn_registered_tui_task;
use crate::task_lifecycle::TuiTaskKind;
use codegg::core::CoreClient;
use codegg::protocol::core::{CoreRequest, CoreResponse};

fn show_task_usage(app: &mut App, message: &str) {
    app.open_info_dialog(
        crate::components::dialogs::info::InfoType::Usage,
        vec![message.to_string()],
    );
}

pub(crate) const SCHEDULE_DISPLAY_ID_LEN: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ScheduleIdResolutionError {
    Empty,
    TooShort { minimum: usize },
    NotFound(String),
    Ambiguous { input: String, matches: usize },
}

impl std::fmt::Display for ScheduleIdResolutionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => write!(f, "Schedule ID cannot be empty"),
            Self::TooShort { minimum } => write!(
                f,
                "Schedule ID prefix must be at least {minimum} characters (use the ID shown by /tasks)"
            ),
            Self::NotFound(input) => write!(f, "No schedule found for ID '{input}'"),
            Self::Ambiguous { input, matches } => write!(
                f,
                "Schedule ID prefix '{input}' is ambiguous ({matches} matches); use a longer or full schedule ID"
            ),
        }
    }
}

pub(crate) fn schedule_display_id(schedule_id: &str) -> String {
    schedule_id.chars().take(SCHEDULE_DISPLAY_ID_LEN).collect()
}

pub(crate) fn resolve_schedule_id(
    input: &str,
    schedules: &[codegg::protocol::dto::ScheduleSummaryDto],
) -> Result<String, ScheduleIdResolutionError> {
    let input = input.trim();
    if input.is_empty() {
        return Err(ScheduleIdResolutionError::Empty);
    }

    if let Some(schedule) = schedules
        .iter()
        .find(|schedule| schedule.schedule_id == input)
    {
        return Ok(schedule.schedule_id.clone());
    }

    if input.chars().count() < SCHEDULE_DISPLAY_ID_LEN {
        return Err(ScheduleIdResolutionError::TooShort {
            minimum: SCHEDULE_DISPLAY_ID_LEN,
        });
    }

    let matches: Vec<&str> = schedules
        .iter()
        .filter(|schedule| schedule.schedule_id.starts_with(input))
        .map(|schedule| schedule.schedule_id.as_str())
        .collect();
    match matches.as_slice() {
        [schedule_id] => Ok((*schedule_id).to_string()),
        [] => Err(ScheduleIdResolutionError::NotFound(input.to_string())),
        matches => Err(ScheduleIdResolutionError::Ambiguous {
            input: input.to_string(),
            matches: matches.len(),
        }),
    }
}

/// The durable spec a `/loop` command creates; the daemon's row builds the same one.
fn durable_schedule_spec(
    workspace_id: String,
    session_id: String,
    interval_secs: u64,
    message: String,
) -> codegg::protocol::dto::ScheduleCreateDto {
    codegg::background_task_migration::loop_schedule_spec(
        workspace_id,
        session_id,
        std::time::Duration::from_secs(interval_secs),
        message,
    )
}

fn schedule_kind(schedule: &codegg::protocol::dto::ScheduleSummaryDto) -> &str {
    schedule
        .kind
        .get("kind")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("schedule")
}

fn schedule_fallback_label(schedule: &codegg::protocol::dto::ScheduleSummaryDto) -> String {
    format!("{}/{}", schedule_kind(schedule), schedule.state)
}

pub(crate) fn schedule_label(
    summary: &codegg::protocol::dto::ScheduleSummaryDto,
    detail: Option<&codegg::protocol::dto::ScheduleRecordDto>,
) -> String {
    detail
        .and_then(|record| record.job_template.get("payload"))
        .and_then(|payload| payload.get("prompt"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|prompt| !prompt.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| schedule_fallback_label(summary))
}

fn durable_schedule_task_value_with_label(
    schedule: &codegg::protocol::dto::ScheduleSummaryDto,
    label: &str,
) -> serde_json::Value {
    let interval_secs = schedule
        .kind
        .get("every")
        .and_then(|every| every.get("secs"))
        .and_then(serde_json::Value::as_u64)
        .unwrap_or_default();

    serde_json::json!({
        "id": schedule.schedule_id,
        "kind": schedule_kind(schedule),
        "state": schedule.state,
        "interval_secs": interval_secs,
        "message": label,
    })
}

fn durable_schedule_task_value(
    schedule: &codegg::protocol::dto::ScheduleSummaryDto,
) -> serde_json::Value {
    let label = schedule_label(schedule, None);
    durable_schedule_task_value_with_label(schedule, &label)
}

fn durable_schedule_task_line(task: &serde_json::Value) -> String {
    let id = task.get("id").and_then(|v| v.as_str()).unwrap_or_default();
    let message = task
        .get("message")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    let kind = task
        .get("kind")
        .and_then(|v| v.as_str())
        .unwrap_or("schedule");
    let state = task
        .get("state")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown");
    let label = if message.is_empty() { kind } else { message };
    let interval_secs = task
        .get("interval_secs")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    format!(
        "{}: {} ({}s, {})",
        schedule_display_id(id),
        label.chars().take(30).collect::<String>(),
        interval_secs,
        state,
    )
}

async fn request_workspace_schedules(
    core_client: &std::sync::Arc<dyn CoreClient>,
    scope: &codegg::protocol::core::CommandCatalogScopeDto,
) -> Result<Vec<codegg::protocol::dto::ScheduleSummaryDto>, String> {
    // The daemon owns the effect. The schedule listing is the
    // catalog's `schedules` command, and the workspace it reads is the
    // one the scope names.
    match crate::command_route::send_command(core_client, scope.clone(), "schedules", "", "").await
    {
        Ok(CoreResponse::ScheduleList { schedules }) => Ok(schedules),
        Ok(CoreResponse::Error { message, .. }) => Err(format!("Failed to list tasks: {message}")),
        // A refusal that never reached the effect arrives as the command
        // execution's own result.
        Ok(CoreResponse::CommandExecute { result }) => {
            let (_code, message) = crate::command_route::refusal_parts(&result);
            Err(format!("Failed to list tasks: {message}"))
        }
        Ok(_other) => Err("Unexpected task response".to_string()),
        Err(error) => Err(format!("Failed to list tasks: {error}")),
    }
}

async fn request_schedule_detail(
    core_client: &dyn CoreClient,
    schedule_id: &str,
) -> Option<codegg::protocol::dto::ScheduleRecordDto> {
    let request = codegg::core::new_request(
        format!("task-get-{}", uuid::Uuid::new_v4()),
        CoreRequest::ScheduleGet {
            schedule_id: schedule_id.to_string(),
        },
    );
    match core_client.request(request).await {
        Ok(CoreResponse::ScheduleGet { schedule }) => Some(schedule),
        _ => None,
    }
}

pub(crate) fn start_list_tasks(app: &mut App) {
    if app
        .project_execution_context()
        .ok()
        .is_some_and(|context| context.project_id.is_some())
    {
        crate::commands::work_orders::start_tasks_command(app);
        return;
    }
    let Some(session) = app.session_state.session.as_ref() else {
        crate::commands::session_seam::with_session(
            app,
            crate::commands::session_seam::DeferredAction::ListTasksLegacy,
        );
        return;
    };
    let Some(workspace_id) = session.workspace_id.clone() else {
        app.messages_state
            .toasts
            .warning("Task listing requires a project workspace.");
        return;
    };
    let request_id = app.dialog_state.task_list_request.begin();
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    // The daemon owns the effect.
    let scope = crate::command_route::scope_for(app);

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "list_tasks",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::TasksListed {
                    request_id,
                    tasks: Vec::new(),
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                });
            };
            match request_workspace_schedules(&core_client, &scope).await {
                Ok(schedules) => {
                    let mut tasks = Vec::with_capacity(schedules.len());
                    for schedule in &schedules {
                        let detail =
                            request_schedule_detail(core_client.as_ref(), &schedule.schedule_id)
                                .await;
                        let detail = detail.filter(|record| record.workspace_id == workspace_id);
                        let task = match detail.as_ref() {
                            Some(detail) => {
                                let label = schedule_label(schedule, Some(detail));
                                durable_schedule_task_value_with_label(schedule, &label)
                            }
                            None => durable_schedule_task_value(schedule),
                        };
                        tasks.push(task);
                    }
                    Some(TuiCommand::TasksListed {
                        request_id,
                        tasks,
                        error: None,
                    })
                }
                Err(error) => Some(TuiCommand::TasksListed {
                    request_id,
                    tasks: Vec::new(),
                    error: Some(error),
                }),
            }
        },
    );
}

pub(crate) fn apply_tasks_listed(
    app: &mut App,
    request_id: u64,
    tasks: Vec<serde_json::Value>,
    error: Option<String>,
) {
    if let Some(err) = error {
        if !app
            .dialog_state
            .task_list_request
            .fail(request_id, err.clone())
        {
            return;
        }
        app.messages_state.toasts.warning(&err);
        return;
    }
    if !app.dialog_state.task_list_request.finish(request_id) {
        return;
    }
    let lines = if tasks.is_empty() {
        vec!["No background tasks".to_string()]
    } else {
        tasks.iter().map(durable_schedule_task_line).collect()
    };
    app.open_info_dialog(crate::components::dialogs::info::InfoType::TaskList, lines);
}

pub(crate) fn apply_task_operation_finished(
    app: &mut App,
    request_id: u64,
    op: String,
    _task_id: Option<String>,
    error: Option<String>,
) {
    let request = if op == "schedule" {
        &mut app.dialog_state.task_view.schedule_request
    } else {
        &mut app.dialog_state.task_delete_request
    };
    if let Some(err) = error {
        if !request.fail(request_id, err.clone()) {
            return;
        }
        app.messages_state.toasts.warning(&err);
        return;
    }
    // Nothing follows, so the completion is the whole tail: a request this
    // frontend no longer owns is discarded by finish() returning false.
    let _ = request.finish(request_id);
}

pub(crate) fn start_task_schedule(app: &mut App, interval_secs: u64, message: String) {
    let Some(session) = app.session_state.session.as_ref() else {
        crate::commands::session_seam::with_session(
            app,
            crate::commands::session_seam::DeferredAction::ScheduleTask {
                interval_secs,
                message,
            },
        );
        return;
    };
    let Some(workspace_id) = session.workspace_id.clone() else {
        app.messages_state
            .toasts
            .warning("Scheduling a task requires a project workspace.");
        return;
    };
    let request_id = app.dialog_state.task_view.schedule_request.begin();
    let core_client = app.core_client.clone();
    let session_id = session.id.clone();
    let tx = app.tui_cmd_tx.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "task_schedule",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::TaskOperationFinished {
                    request_id,
                    op: "schedule".to_string(),
                    task_id: None,
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                });
            };
            let request = codegg::core::new_request(
                format!("task-schedule-{}", uuid::Uuid::new_v4()),
                CoreRequest::ScheduleCreate {
                    spec: durable_schedule_spec(workspace_id, session_id, interval_secs, message),
                },
            );
            match core_client.request(request).await {
                Ok(CoreResponse::ScheduleCreated { schedule_id }) => {
                    Some(TuiCommand::TaskOperationFinished {
                        request_id,
                        op: "schedule".to_string(),
                        task_id: Some(schedule_id),
                        error: None,
                    })
                }
                Ok(CoreResponse::Error { message, .. }) => {
                    Some(TuiCommand::TaskOperationFinished {
                        request_id,
                        op: "schedule".to_string(),
                        task_id: None,
                        error: Some(format!("Failed to schedule task: {}", message)),
                    })
                }
                Ok(_other) => Some(TuiCommand::TaskOperationFinished {
                    request_id,
                    op: "schedule".to_string(),
                    task_id: None,
                    error: Some("Unexpected task response".to_string()),
                }),
                Err(e) => Some(TuiCommand::TaskOperationFinished {
                    request_id,
                    op: "schedule".to_string(),
                    task_id: None,
                    error: Some(format!("Failed to schedule task: {}", e)),
                }),
            }
        },
    );
}

pub(crate) fn start_send_notification(
    app: &mut App,
    notification_type: crate::components::notification::NotificationType,
    body: String,
) {
    let notification_mgr = app.notification_manager.clone();
    let tx = app.tui_cmd_tx.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Notification,
        "send_notification",
        async move {
            let Some(mgr) = notification_mgr else {
                return Some(TuiCommand::NotificationSent {
                    error: Some("Notification manager not available".to_string()),
                });
            };
            match mgr.send(notification_type, &body).await {
                Ok(()) => Some(TuiCommand::NotificationSent { error: None }),
                Err(e) => Some(TuiCommand::NotificationSent {
                    error: Some(format!("Failed to send notification: {}", e)),
                }),
            }
        },
    );
}

pub(crate) fn apply_notification_sent(app: &mut App, error: Option<String>) {
    if let Some(err) = error {
        tracing::warn!("{}", err);
        app.messages_state.toasts.warning(&err);
    }
}

pub(crate) fn handle_open_diff_dialog(
    app: &mut App,
    old_content: Box<str>,
    new_content: Box<str>,
    title: Box<str>,
) {
    let dialog = crate::components::dialogs::diff::DiffDialog::new(old_content, new_content, title);
    app.dialog_state.diff_dialog = Some(dialog);
    app.open_dialog(Dialog::Diff);
}

pub(crate) fn handle_spawn_subagent(app: &mut App, agent_name: String, prompt: String) {
    use crate::async_cmd::spawn_registered_tui_task;
    use crate::task_lifecycle::TuiTaskKind;

    if prompt.trim().is_empty() {
        app.messages_state
            .toasts
            .warning("A subagent prompt cannot be empty.");
        return;
    }

    let Some(session) = app.session_state.session.clone() else {
        crate::commands::session_seam::with_session(
            app,
            crate::commands::session_seam::DeferredAction::SpawnSubagent { agent_name, prompt },
        );
        return;
    };

    let Some(core_client) = app.core_client.clone() else {
        app.messages_state
            .toasts
            .warning("Spawning a subagent requires an available daemon.");
        return;
    };
    let context = match app.project_execution_context() {
        Ok(context) => context,
        Err(_) => {
            app.messages_state
                .toasts
                .warning("Spawning a subagent requires an active workspace.");
            return;
        }
    };
    let session_id = context
        .session_id
        .clone()
        .unwrap_or_else(|| session.id.clone());
    let workspace_root = context.workspace_root.to_string_lossy().into_owned();

    let tx = app.tui_cmd_tx.clone();
    let task_id = spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "spawn_subagent",
        async move {
            let workspace = match core_client
                .request(codegg::core::new_request(
                    format!("subagent-workspace-{}", uuid::Uuid::new_v4()),
                    codegg::protocol::core::CoreRequest::WorkspaceRegister {
                        root: workspace_root.clone(),
                    },
                ))
                .await
            {
                Ok(codegg::protocol::core::CoreResponse::WorkspaceSnapshot { workspace }) => {
                    workspace.workspace_id
                }
                Ok(codegg::protocol::core::CoreResponse::Error { message, .. }) => {
                    return Some(crate::app::TuiCommand::SubagentSpawnFinished {
                        agent_name,
                        session_id: session_id.clone(),
                        task_id: 0,
                        prompt,
                        error: Some(message),
                    });
                }
                Ok(other) => {
                    return Some(crate::app::TuiCommand::SubagentSpawnFinished {
                        agent_name,
                        session_id: session_id.clone(),
                        task_id: 0,
                        prompt,
                        error: Some(format!("unexpected workspace response: {other:?}")),
                    });
                }
                Err(e) => {
                    return Some(crate::app::TuiCommand::SubagentSpawnFinished {
                        agent_name,
                        session_id: session_id.clone(),
                        task_id: 0,
                        prompt,
                        error: Some(format!("workspace registration failed: {e}")),
                    });
                }
            };
            let spec = codegg::protocol::dto::JobSubmitDto {
                submission_key: Some(format!("tui-subagent-{}", uuid::Uuid::new_v4())),
                workspace_id: workspace,
                session_id: Some(session_id.clone()),
                turn_id: None,
                kind: "subagent".into(),
                priority: "interactive".into(),
                source: serde_json::json!({"kind": "agent_delegated"}),
                payload: serde_json::json!({
                    "kind": "subagent",
                    "prompt": prompt,
                    "agent": agent_name,
                    "parent_id": session_id,
                    "denied_tools": [],
                    "allowed_paths": [workspace_root],
                    "max_tool_calls": null
                }),
                timeout_ms: None,
                retry_max_attempts: 1,
                retryable_failures: Vec::new(),
                idempotency: "non_idempotent".into(),
                not_before_ms: None,
                deadline_ms: None,
                schedule_id: None,
                depends_on: Vec::new(),
                labels: std::collections::HashMap::new(),
                target: None,
                remote_resources: None,
            };
            let response = core_client
                .request(codegg::core::new_request(
                    format!("subagent-submit-{}", uuid::Uuid::new_v4()),
                    codegg::protocol::core::CoreRequest::JobSubmit { spec },
                ))
                .await;
            match response {
                Ok(codegg::protocol::core::CoreResponse::JobSubmitted { job_id }) => {
                    let task_id = job_id
                        .bytes()
                        .take(8)
                        .fold(0u64, |acc, b| acc.wrapping_mul(31).wrapping_add(b as u64));
                    Some(crate::app::TuiCommand::SubagentSpawnFinished {
                        agent_name,
                        session_id: session_id.clone(),
                        task_id,
                        prompt,
                        error: None,
                    })
                }
                Ok(codegg::protocol::core::CoreResponse::Error { message, .. }) => {
                    Some(crate::app::TuiCommand::SubagentSpawnFinished {
                        agent_name,
                        session_id: session_id.clone(),
                        task_id: 0,
                        prompt,
                        error: Some(message),
                    })
                }
                Ok(other) => Some(crate::app::TuiCommand::SubagentSpawnFinished {
                    agent_name,
                    session_id: session_id.clone(),
                    task_id: 0,
                    prompt,
                    error: Some(format!("unexpected job response: {other:?}")),
                }),
                Err(e) => Some(crate::app::TuiCommand::SubagentSpawnFinished {
                    agent_name,
                    session_id: session_id.clone(),
                    task_id: 0,
                    prompt,
                    error: Some(format!("subagent submission failed: {e}")),
                }),
            }
        },
    );
    if task_id.is_none() {
        app.messages_state.toasts.warning(
            "Could not start subagent work because the TUI command channel is unavailable.",
        );
    }
}

pub(crate) fn apply_subagent_spawn_finished(
    app: &mut App,
    agent_name: String,
    _task_id: u64,
    prompt: String,
    session_id: String,
    error: Option<String>,
) {
    if let Some(err) = error {
        app.messages_state.toasts.error(&err);
    } else if app
        .session_state
        .session
        .as_ref()
        .is_some_and(|session| session.id == session_id)
    {
        app.messages_state
            .messages
            .add_user_message(format!("@{} {}", agent_name, prompt), None);
    }
}

pub(crate) fn handle_file_diff_stats_ready(
    app: &mut App,
    path: std::path::PathBuf,
    generation: u64,
    result: crate::file_diff::FileDiffStatsResult,
) {
    use crate::app::state::session::DiffStatsState;

    // Find the changed-file entry by path.
    if let Some(entry) = app
        .session_state
        .changed_files
        .iter_mut()
        .find(|f| f.path == path)
    {
        // Ignore stale completions.
        if entry.diff_state.generation() != generation {
            return;
        }
        entry.diff_state = DiffStatsState::from_result(generation, result);
    } else {
        return;
    }

    // Refresh sidebar.
    let changes = app
        .session_state
        .changed_files
        .iter()
        .map(|file| crate::components::sidebar::SidebarFileChange {
            path: file.path.to_string_lossy().into_owned(),
            action: file.action.clone(),
            diff_preview: file.diff_preview.clone(),
            diff_state: file.diff_state.clone(),
        })
        .collect();
    app.sidebar.set_file_changes(changes);
}

pub(crate) fn dispatch_loop(app: &mut App, argument: &str) {
    // The argument is `<interval> "<message>"`; the command
    // spelling was already removed by the extraction point.
    let parts: Vec<&str> = argument.splitn(2, ' ').collect();
    if parts.len() < 2 {
        show_task_usage(
            app,
            "Usage: /loop <interval> \"<message>\" (e.g. /loop 5m \"check status\")",
        );
    } else if let Some(duration) = codegg::background_task_migration::parse_duration(parts[0]) {
        let message = parts[1].trim_matches('"').to_string();
        if let Some(ref tx) = app.tui_cmd_tx {
            let _ = send_tui(
                tx,
                TuiCommand::TaskSchedule {
                    interval_secs: duration.as_secs(),
                    message,
                },
            );
        }
    } else {
        show_task_usage(app, "Invalid interval. Examples: 30s, 5m, 1h, 1d");
    }
}

pub(crate) fn dispatch_schedules(app: &mut App) {
    if let Some(ref tx) = app.tui_cmd_tx {
        let _ = send_tui(tx, TuiCommand::ListTasks);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        apply_subagent_spawn_finished, apply_task_operation_finished, durable_schedule_spec,
        durable_schedule_task_line, durable_schedule_task_value,
        durable_schedule_task_value_with_label, handle_spawn_subagent, resolve_schedule_id,
        schedule_display_id, schedule_label, start_list_tasks, start_task_schedule,
        ScheduleIdResolutionError, SCHEDULE_DISPLAY_ID_LEN,
    };
    use crate::app::App;
    use crate::app::Dialog;
    use serde_json::json;

    fn summary(id: &str, workspace_id: &str) -> codegg::protocol::dto::ScheduleSummaryDto {
        codegg::protocol::dto::ScheduleSummaryDto {
            schedule_id: id.to_string(),
            workspace_id: workspace_id.to_string(),
            session_id: Some("session-1".to_string()),
            kind: json!({
                "kind": "interval",
                "every": {"secs": 60, "nanos": 0},
            }),
            state: "active".to_string(),
            overlap_policy: "skip_if_running".to_string(),
            missed_run_policy: json!("run_once_now"),
            next_run_at_ms: None,
            last_occurrence_at_ms: None,
            created_at_ms: 0,
            updated_at_ms: 0,
        }
    }

    fn record(
        id: &str,
        workspace_id: &str,
        job_template: serde_json::Value,
    ) -> codegg::protocol::dto::ScheduleRecordDto {
        codegg::protocol::dto::ScheduleRecordDto {
            schedule_id: id.to_string(),
            workspace_id: workspace_id.to_string(),
            session_id: Some("session-1".to_string()),
            kind: json!({
                "kind": "interval",
                "every": {"secs": 60, "nanos": 0},
            }),
            job_template,
            state: "active".to_string(),
            overlap_policy: "skip_if_running".to_string(),
            missed_run_policy: json!("run_once_now"),
            next_run_at_ms: None,
            last_occurrence_at_ms: None,
            created_at_ms: 0,
            updated_at_ms: 0,
            target_node_id: None,
        }
    }

    #[test]
    fn task_schedule_uses_durable_opaque_schedule_contract() {
        let spec = durable_schedule_spec(
            "workspace-1".to_string(),
            "session-1".to_string(),
            300,
            "check the build".to_string(),
        );

        assert_eq!(spec.workspace_id, "workspace-1");
        assert_eq!(spec.session_id.as_deref(), Some("session-1"));
        assert_eq!(spec.overlap_policy, "skip_if_running");
        assert_eq!(spec.kind["kind"], "interval");
        assert_eq!(spec.kind["every"]["secs"], 300);
        assert_eq!(spec.job_template["kind"], "subagent");
        assert_eq!(spec.job_template["payload"]["prompt"], "check the build");
        assert_eq!(spec.job_template["payload"]["parent_id"], "session-1");
    }

    #[test]
    fn task_list_projects_durable_schedule_summary_for_existing_view() {
        let schedule = codegg::protocol::dto::ScheduleSummaryDto {
            schedule_id: "schedule-opaque-id".to_string(),
            workspace_id: "workspace-1".to_string(),
            session_id: Some("session-1".to_string()),
            kind: json!({
                "kind": "interval",
                "every": {"secs": 60, "nanos": 0},
            }),
            state: "active".to_string(),
            overlap_policy: "skip_if_running".to_string(),
            missed_run_policy: json!("run_once_now"),
            next_run_at_ms: None,
            last_occurrence_at_ms: None,
            created_at_ms: 0,
            updated_at_ms: 0,
        };

        let task = durable_schedule_task_value(&schedule);
        assert_eq!(task["id"], "schedule-opaque-id");
        assert_eq!(task["kind"], "interval");
        assert_eq!(task["interval_secs"], 60);
        assert_eq!(task["state"], "active");
        assert_eq!(task["message"], "interval/active");
    }

    #[test]
    fn schedule_display_token_is_centralized_and_bounded() {
        assert_eq!(schedule_display_id("1234567890"), "12345678");
        assert_eq!(schedule_display_id("short"), "short");
        assert_eq!(SCHEDULE_DISPLAY_ID_LEN, 8);
    }

    #[test]
    fn schedule_id_resolver_accepts_exact_and_unique_display_prefix() {
        let schedules = vec![summary("12345678-full-id", "workspace-1")];

        assert_eq!(
            resolve_schedule_id("  12345678-full-id  ", &schedules),
            Ok("12345678-full-id".to_string())
        );
        assert_eq!(
            resolve_schedule_id("12345678", &schedules),
            Ok("12345678-full-id".to_string())
        );
    }

    #[test]
    fn schedule_id_resolver_rejects_empty_too_short_and_unknown_input() {
        let schedules = vec![summary("12345678-full-id", "workspace-1")];

        assert_eq!(
            resolve_schedule_id(" ", &schedules),
            Err(ScheduleIdResolutionError::Empty)
        );
        assert_eq!(
            resolve_schedule_id("1234567", &schedules),
            Err(ScheduleIdResolutionError::TooShort {
                minimum: SCHEDULE_DISPLAY_ID_LEN
            })
        );
        assert_eq!(
            resolve_schedule_id("abcdefgh", &schedules),
            Err(ScheduleIdResolutionError::NotFound("abcdefgh".to_string()))
        );
    }

    #[test]
    fn schedule_id_resolver_rejects_ambiguous_prefix_without_selecting_one() {
        let schedules = vec![
            summary("12345678-first", "workspace-1"),
            summary("12345678-second", "workspace-1"),
        ];

        assert_eq!(
            resolve_schedule_id("12345678", &schedules),
            Err(ScheduleIdResolutionError::Ambiguous {
                input: "12345678".to_string(),
                matches: 2,
            })
        );
    }

    #[test]
    fn schedule_id_resolver_only_considers_workspace_scoped_list_results() {
        let active_workspace_schedules = vec![summary("active-12345678", "workspace-1")];

        assert_eq!(
            resolve_schedule_id("other-12345678", &active_workspace_schedules),
            Err(ScheduleIdResolutionError::NotFound(
                "other-12345678".to_string()
            ))
        );
    }

    #[test]
    fn schedule_label_extracts_prompt_from_durable_subagent_record() {
        let schedule = summary("schedule-1", "workspace-1");
        let detail = record(
            "schedule-1",
            "workspace-1",
            json!({
                "kind": "subagent",
                "payload": {"kind": "subagent", "prompt": "check the build"}
            }),
        );

        assert_eq!(schedule_label(&schedule, Some(&detail)), "check the build");
    }

    #[test]
    fn schedule_label_falls_back_for_missing_or_unsupported_detail() {
        let schedule = summary("schedule-1", "workspace-1");
        let unsupported = record("schedule-1", "workspace-1", json!({"kind": "unknown"}));

        assert_eq!(
            schedule_label(&schedule, Some(&unsupported)),
            "interval/active"
        );
        assert_eq!(schedule_label(&schedule, None), "interval/active");
        assert_eq!(
            durable_schedule_task_value(&schedule)["message"],
            "interval/active"
        );
    }

    #[test]
    fn schedule_label_and_row_keep_long_prompt_bounded_at_presentation_boundary() {
        let schedule = summary("schedule-1", "workspace-1");
        let detail = record(
            "schedule-1",
            "workspace-1",
            json!({
                "kind": "subagent",
                "payload": {"kind": "subagent", "prompt": "abcdefghijklmnopqrstuvwxyz1234567890"}
            }),
        );
        let task = durable_schedule_task_value_with_label(
            &schedule,
            &schedule_label(&schedule, Some(&detail)),
        );

        assert_eq!(
            durable_schedule_task_line(&task),
            "schedule: abcdefghijklmnopqrstuvwxyz1234 (60s, active)"
        );
    }

    #[test]
    fn project_task_listing_uses_the_task_view_without_a_session() {
        let mut app = App::new_for_testing("/tmp".to_string());
        let project_id = "project-1".to_string();
        let tab = app
            .project_tabs
            .active_mut()
            .expect("a testing app has one project tab");
        tab.project_id = Some(project_id.clone());
        tab.workspace_id = Some("workspace-1".to_string());
        tab.workspace_root = Some(std::path::PathBuf::from("/tmp"));

        start_list_tasks(&mut app);

        assert_eq!(
            app.dialog_state.task_view.project_id.as_deref(),
            Some(project_id.as_str())
        );
        assert!(matches!(app.ui_state.dialog, Dialog::TaskView));
        assert!(app.session_state.session.is_none());
    }

    #[test]
    fn legacy_task_listing_defers_until_session_creation_finishes() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.session_seam_create_started = true;

        start_list_tasks(&mut app);

        assert_eq!(
            app.pending_session_actions.back(),
            Some(&crate::commands::session_seam::DeferredAction::ListTasksLegacy)
        );
        assert!(app.messages_state.toasts.is_empty());
    }

    #[test]
    fn session_scoped_task_mutations_defer_with_their_arguments() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.session_seam_create_started = true;

        start_task_schedule(&mut app, 60, "check status".to_string());
        handle_spawn_subagent(&mut app, "reviewer".to_string(), "check status".to_string());

        assert!(app.pending_session_actions.contains(
            &crate::commands::session_seam::DeferredAction::ScheduleTask {
                interval_secs: 60,
                message: "check status".to_string(),
            }
        ));
        assert!(app.pending_session_actions.contains(
            &crate::commands::session_seam::DeferredAction::SpawnSubagent {
                agent_name: "reviewer".to_string(),
                prompt: "check status".to_string(),
            }
        ));
        assert!(app.messages_state.toasts.is_empty());
    }

    #[test]
    fn task_schedule_reports_a_missing_project_workspace() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.session_state.session = Some(codegg::session::Session {
            id: "session-1".to_string(),
            project_id: "project-1".to_string(),
            directory: "/tmp".to_string(),
            ..Default::default()
        });

        start_task_schedule(&mut app, 60, "check status".to_string());

        assert!(app.messages_state.toasts.iter().any(|toast| {
            toast.message.contains("project workspace")
                && !toast.message.to_ascii_lowercase().contains("session")
        }));
    }

    #[test]
    fn subagent_spawn_reports_the_core_cause_when_binding_cannot_start() {
        let mut app = App::new_for_testing("/tmp".to_string());

        handle_spawn_subagent(&mut app, "agent".to_string(), "check status".to_string());

        assert!(app.messages_state.toasts.iter().any(|toast| {
            toast.message.contains("Core client unavailable")
                && !toast.message.to_ascii_lowercase().contains("session")
        }));
        assert!(app.messages_state.messages.messages.is_empty());
    }

    #[test]
    fn delete_completion_does_not_finish_a_schedule_request() {
        let mut app = App::new_for_testing("/tmp".to_string());
        let schedule_id = app.dialog_state.task_view.schedule_request.begin();
        let delete_id = app.dialog_state.task_delete_request.begin();

        apply_task_operation_finished(&mut app, delete_id, "delete".to_string(), None, None);

        assert!(app
            .dialog_state
            .task_view
            .schedule_request
            .is_current(schedule_id));
        assert!(app.dialog_state.task_view.schedule_request.is_loading());
        assert!(!app.dialog_state.task_delete_request.is_loading());
    }

    #[test]
    fn refused_subagent_completion_does_not_echo_a_delegation() {
        let mut app = App::new_for_testing("/tmp".to_string());

        apply_subagent_spawn_finished(
            &mut app,
            "agent".to_string(),
            0,
            "check status".to_string(),
            "session-1".to_string(),
            Some("daemon refused".to_string()),
        );

        assert!(app.messages_state.messages.messages.is_empty());
        assert!(app
            .messages_state
            .toasts
            .iter()
            .any(|toast| { toast.message.contains("daemon refused") }));
    }
}
