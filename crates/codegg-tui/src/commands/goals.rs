//! Goal-related TUI command handlers.
//!

use crate::app::send_tui;
use crate::app::App;
use crate::app::TuiCommand;
use crate::async_cmd::spawn_registered_tui_task;
use crate::task_lifecycle::TuiTaskKind;
use codegg::protocol::core::{CoreRequest, CoreResponse};

fn show_goal_usage(app: &mut App, message: &str) {
    app.open_info_dialog(
        crate::components::dialogs::info::InfoType::Usage,
        vec![message.to_string()],
    );
}

fn start_goal_mutation(app: &mut App, session_id: String, op: &'static str, request: CoreRequest) {
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    let op = op.to_string();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "goal_mutation",
        async move {
            let result = match core_client {
                Some(core_client) => {
                    let request = codegg::core::new_request(
                        format!("goal-{}-{}", op, uuid::Uuid::new_v4()),
                        request,
                    );
                    match core_client.request(request).await {
                        Ok(CoreResponse::Error { message, .. }) => Err(message),
                        Ok(response) => Ok(response),
                        Err(error) => Err(error.to_string()),
                    }
                }
                None => Err("Core unavailable — check daemon status with /doctor".to_string()),
            };
            let (response, error) = match result {
                Ok(response) => (Some(response), None),
                Err(message) => (None, Some(format!("Goal {op} failed: {message}"))),
            };
            Some(TuiCommand::GoalOperationFinished {
                session_id,
                op,
                response,
                error,
                panel: false,
            })
        },
    );
}

pub(crate) fn handle_goal_set(
    app: &mut App,
    session_id: String,
    project_id: String,
    objective: String,
) {
    start_goal_mutation(
        app,
        session_id.clone(),
        "set",
        CoreRequest::GoalSet {
            session_id,
            project_id,
            objective,
        },
    );
}

pub(crate) fn handle_goal_from_file(
    app: &mut App,
    session_id: String,
    project_id: String,
    path: String,
) {
    start_goal_mutation(
        app,
        session_id.clone(),
        "from-file",
        CoreRequest::GoalFromFile {
            session_id,
            project_id,
            path,
        },
    );
}

pub(crate) fn start_goal_show(app: &mut App, session_id: String, panel: bool) {
    let core_client = app.core_client.clone();
    // The scope names the project, the workspace and the session
    // the command acts on. The command named the session, so the scope
    // carries that one rather than the app's attached session.
    let mut scope = crate::command_route::scope_for(app);
    scope.session_id = Some(session_id.clone());
    let tx = app.tui_cmd_tx.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "goal_show",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::GoalOperationFinished {
                    session_id,
                    op: "show".to_string(),
                    response: None,
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                    panel,
                });
            };
            // The daemon owns the effect. The goal read is executed
            // as the catalog's `goal` command, scoped to the session the
            // command named.
            let response =
                crate::command_route::send_command(&core_client, scope, "goal", "", "").await;
            match response {
                Ok(resp) => Some(TuiCommand::GoalOperationFinished {
                    session_id,
                    op: "show".to_string(),
                    response: Some(resp),
                    error: None,
                    panel,
                }),
                Err(e) => Some(TuiCommand::GoalOperationFinished {
                    session_id,
                    op: "show".to_string(),
                    response: None,
                    error: Some(format!("Failed to show goal: {}", e)),
                    panel,
                }),
            }
        },
    );
}

pub(crate) fn apply_goal_operation_finished(
    app: &mut App,
    session_id: String,
    op: String,
    response: Option<CoreResponse>,
    error: Option<String>,
    panel: bool,
) {
    if let Some(err) = error {
        if panel {
            app.panel_host.set_placeholder_state(
                crate::panels::SidePanelId::Goal,
                crate::panels::hosted::PlaceholderState::Failed(err.clone()),
            );
        }
        app.messages_state.toasts.warning(&err);
        return;
    }
    let Some(response) = response else { return };
    match op.as_str() {
        "show" => {
            if let CoreResponse::Json { data } = response {
                if data.get("active").and_then(|v| v.as_bool()) == Some(false) {
                    if panel {
                        app.panel_host.set_placeholder_state(
                            crate::panels::SidePanelId::Goal,
                            crate::panels::hosted::PlaceholderState::Empty(
                                "the current project has no goal",
                            ),
                        );
                    } else {
                        app.open_info_dialog(
                            crate::components::dialogs::info::InfoType::GoalShow,
                            vec!["No active goal".to_string()],
                        );
                    }
                } else if let Some(rendered) = data.get("rendered").and_then(|v| v.as_str()) {
                    let lines: Vec<String> = rendered.lines().map(|l| l.to_string()).collect();
                    app.open_info_dialog(
                        crate::components::dialogs::info::InfoType::GoalShow,
                        lines,
                    );
                }
            }
        }
        "checkpoint" => {
            if let CoreResponse::Json { data } = response {
                if let Some(path) = data.get("checkpoint_path").and_then(|v| v.as_str()) {
                    tracing::info!("Goal checkpoint: {}", path);
                }
            }
        }
        "set" => app.messages_state.toasts.success("Goal set"),
        "from-file" => app.messages_state.toasts.success("Goal created from file"),
        "pause" => app.messages_state.toasts.success("Goal paused"),
        "resume" => app.messages_state.toasts.success("Goal resumed"),
        "clear" => app.messages_state.toasts.success("Goal cleared"),
        "done" => app.messages_state.toasts.success("Goal marked done"),
        "budget-raise" => {
            if let CoreResponse::Json { data } = response {
                let status = data.get("status").and_then(|v| v.as_str()).unwrap_or("ok");
                let label = data.get("label").and_then(|v| v.as_str()).unwrap_or("?");
                let value = data.get("value").and_then(|v| v.as_i64()).unwrap_or(0);
                app.open_info_dialog(
                    crate::components::dialogs::info::InfoType::GoalShow,
                    vec![format!(
                        "Goal budget: {} = {} (status: {})",
                        label, value, status
                    )],
                );
            }
        }
        _ => {}
    }
    let _ = session_id;
}

pub(crate) fn start_goal_checkpoint(app: &mut App, session_id: String, project_id: String) {
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "goal_checkpoint",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::GoalOperationFinished {
                    session_id,
                    op: "checkpoint".to_string(),
                    response: None,
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                    panel: false,
                });
            };
            let response = core_client
                .request(codegg::core::new_request(
                    format!("goal-checkpoint-{}", uuid::Uuid::new_v4()),
                    CoreRequest::GoalCheckpoint {
                        session_id: session_id.clone(),
                        project_id,
                    },
                ))
                .await;
            match response {
                Ok(resp) => Some(TuiCommand::GoalOperationFinished {
                    session_id,
                    op: "checkpoint".to_string(),
                    response: Some(resp),
                    error: None,
                    panel: false,
                }),
                Err(e) => Some(TuiCommand::GoalOperationFinished {
                    session_id,
                    op: "checkpoint".to_string(),
                    response: None,
                    error: Some(format!("Failed to create checkpoint: {}", e)),
                    panel: false,
                }),
            }
        },
    );
}

pub(crate) fn start_goal_budget_raise(
    app: &mut App,
    session_id: String,
    label: String,
    value: i64,
    max_turns: Option<i64>,
    max_model_tokens: Option<i64>,
    max_tool_calls: Option<i64>,
    max_wallclock_secs: Option<i64>,
) {
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "goal_budget_raise",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::GoalOperationFinished {
                    session_id,
                    op: "budget-raise".to_string(),
                    response: None,
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                    panel: false,
                });
            };
            let response = core_client
                .request(codegg::core::new_request(
                    format!("goal-budget-raise-{}", uuid::Uuid::new_v4()),
                    CoreRequest::GoalSetBudget {
                        session_id: session_id.clone(),
                        max_turns,
                        max_model_tokens,
                        max_tool_calls,
                        max_wallclock_secs,
                    },
                ))
                .await;
            match response {
                Ok(CoreResponse::Json { data }) => {
                    let mut enriched = data;
                    enriched["label"] = serde_json::Value::String(label);
                    enriched["value"] = serde_json::json!(value);
                    Some(TuiCommand::GoalOperationFinished {
                        session_id,
                        op: "budget-raise".to_string(),
                        response: Some(CoreResponse::Json { data: enriched }),
                        error: None,
                        panel: false,
                    })
                }
                Ok(CoreResponse::Error { message, .. }) => {
                    Some(TuiCommand::GoalOperationFinished {
                        session_id,
                        op: "budget-raise".to_string(),
                        response: None,
                        error: Some(format!("Failed to update budget: {}", message)),
                        panel: false,
                    })
                }
                Ok(_other) => Some(TuiCommand::GoalOperationFinished {
                    session_id,
                    op: "budget-raise".to_string(),
                    response: None,
                    error: Some("Unexpected budget response".to_string()),
                    panel: false,
                }),
                Err(e) => Some(TuiCommand::GoalOperationFinished {
                    session_id,
                    op: "budget-raise".to_string(),
                    response: None,
                    error: Some(format!("Budget update error: {}", e)),
                    panel: false,
                }),
            }
        },
    );
}

pub(crate) fn start_refresh_session_state(app: &mut App, session_id: String) {
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    // The daemon owns the effect. The active goal is the
    // catalog's `state` command, and the session it reads is the one the
    // caller named.
    let scope = crate::command_route::scope_for(app);
    let scope = codegg::protocol::core::CommandCatalogScopeDto {
        session_id: Some(session_id.clone()),
        ..scope
    };

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "refresh_session_state",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::SessionStateRefreshed {
                    todos: None,
                    active_goal: None,
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                });
            };
            // Hydrate the todo list. A reply that is not a `Json` payload is a
            // *failed* read, not an empty list: reporting it as `Some(vec![])`
            // made the strip blank out on a transient core error.
            let todos = match core_client
                .request(codegg::core::new_request(
                    format!("todo-list-{}", uuid::Uuid::new_v4()),
                    CoreRequest::TodoList {
                        session_id: session_id.clone(),
                    },
                ))
                .await
            {
                Ok(CoreResponse::Json { data }) => Some(
                    data.get("items")
                        .and_then(|v| v.as_array())
                        .map(|items| {
                            items
                                .iter()
                                .filter_map(|v| {
                                    Some(crate::app::TodoEntry {
                                        content: v.get("content")?.as_str()?.to_string(),
                                        status: v.get("status")?.as_str()?.to_string(),
                                        priority: v.get("priority")?.as_str()?.to_string(),
                                    })
                                })
                                .collect()
                        })
                        .unwrap_or_default(),
                ),
                Ok(CoreResponse::Error { code, message }) => {
                    return Some(TuiCommand::SessionStateRefreshed {
                        todos: None,
                        active_goal: None,
                        error: Some(format!("todo list unavailable ({code}): {message}")),
                    });
                }
                Ok(_) => {
                    return Some(TuiCommand::SessionStateRefreshed {
                        todos: None,
                        active_goal: None,
                        error: Some("todo list returned an unexpected response".to_string()),
                    });
                }
                Err(e) => {
                    return Some(TuiCommand::SessionStateRefreshed {
                        todos: None,
                        active_goal: None,
                        error: Some(format!("todo list request failed: {e}")),
                    });
                }
            };
            let active_goal = match crate::command_route::send_command(
                &core_client,
                scope,
                "state",
                "",
                "",
            )
            .await
            {
                Ok(CoreResponse::Json { data }) => {
                    if data.get("active").and_then(|v| v.as_bool()) == Some(true) {
                        if let Some(goal_val) = data.get("goal") {
                            serde_json::from_value::<crate::bus::events::GoalSnapshot>(
                                goal_val.clone(),
                            )
                            .ok()
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                }
                _ => None,
            };
            Some(TuiCommand::SessionStateRefreshed {
                todos,
                active_goal,
                error: None,
            })
        },
    );
}

pub(crate) fn apply_session_state_refreshed(
    app: &mut App,
    todos: Option<Vec<crate::app::TodoEntry>>,
    active_goal: Option<crate::bus::events::GoalSnapshot>,
    error: Option<String>,
) {
    if let Some(err) = error {
        tracing::warn!("Session state refresh failed: {}", err);
        // Leave whatever is on screen alone. A failed read is not evidence
        // that the user has no todos.
        return;
    }
    // `None` means the read never produced an authoritative list.
    if let Some(todos) = todos {
        app.set_todos(todos);
    }
    app.set_active_goal(active_goal);
}

pub(crate) fn handle_goal_simple(app: &mut App, request: CoreRequest, label: &'static str) {
    let session_id = match &request {
        CoreRequest::GoalPause { session_id }
        | CoreRequest::GoalResume { session_id }
        | CoreRequest::GoalClear { session_id }
        | CoreRequest::GoalDone { session_id } => session_id.clone(),
        _ => app
            .session_state
            .session
            .as_ref()
            .map(|session| session.id.clone())
            .unwrap_or_default(),
    };
    start_goal_mutation(app, session_id, label, request);
}

/// `/goal budget …` handler. Two flavors:
///   * `show` — show the active goal budget/usage in a persistent dialog.
///   * `raise <axis> <n>` — bump a single axis of the active goal's
///     budget. Valid axes: `tokens`, `turns`, `tool-calls`, `wallclock`.
pub(crate) fn handle_goal_budget(app: &mut App, session_id: String, subcommand: String) {
    let trimmed = subcommand.trim();
    let mut parts = trimmed.splitn(3, ' ');
    let head = parts.next().unwrap_or("").to_string();
    let rest = parts.collect::<Vec<_>>().join(" ").trim().to_string();

    if head == "show" {
        if let Some(ref g) = app.active_goal {
            let line = crate::app::format_goal_status_line(g);
            app.open_info_dialog(
                crate::components::dialogs::info::InfoType::GoalShow,
                vec![line],
            );
        } else {
            app.open_info_dialog(
                crate::components::dialogs::info::InfoType::GoalShow,
                vec!["No active goal — set one with /goal set <objective>".to_string()],
            );
        }
        return;
    }

    if head == "raise" {
        let mut parts = rest.splitn(2, ' ');
        let axis = parts.next().unwrap_or("").to_string();
        let value_str = parts.next().unwrap_or("").trim();
        if axis.is_empty() || value_str.is_empty() {
            show_goal_usage(
                app,
                "Usage: /goal budget raise <tokens|turns|tool-calls|wallclock> <n>",
            );
            return;
        }
        let value: i64 = match value_str.parse() {
            Ok(v) => v,
            Err(_) => {
                return;
            }
        };
        if value < 1 {
            return;
        }
        let mut max_turns: Option<i64> = None;
        let mut max_model_tokens: Option<i64> = None;
        let mut max_tool_calls: Option<i64> = None;
        let mut max_wallclock_secs: Option<i64> = None;
        let mut label = axis.clone();
        match axis.as_str() {
            "tokens" => max_model_tokens = Some(value),
            "turns" => max_turns = Some(value),
            "tool-calls" | "tool_calls" | "calls" => {
                max_tool_calls = Some(value);
                label = "tool-calls".into();
            }
            "wallclock" | "wall" => max_wallclock_secs = Some(value),
            _ => {
                show_goal_usage(
                    app,
                    &format!(
                        "Unknown axis '{}'. Use tokens, turns, tool-calls, or wallclock.",
                        axis
                    ),
                );
                return;
            }
        }
        start_goal_budget_raise(
            app,
            session_id,
            label,
            value,
            max_turns,
            max_model_tokens,
            max_tool_calls,
            max_wallclock_secs,
        );
        return;
    }

    show_goal_usage(app, "Usage: /goal budget [show | raise <axis> <n>]");
}

pub(crate) fn dispatch_goal(app: &mut App, argument: &str) {
    let query = argument;
    let parts: Vec<&str> = query.splitn(2, ' ').collect();
    let subcmd = parts.first().copied().unwrap_or("");
    let args = parts.get(1).copied().unwrap_or("").trim();

    let Some(session) = app.session_state.session.clone() else {
        return;
    };
    let session_id = session.id.clone();
    let project_id = app.active_project_key().unwrap_or_default();

    match subcmd {
        "set" => {
            if args.is_empty() {
                show_goal_usage(app, "Usage: /goal set <objective>");
                return;
            }
            if let Some(ref tx) = app.tui_cmd_tx {
                let _ = send_tui(
                    tx,
                    TuiCommand::GoalSet {
                        session_id,
                        project_id,
                        objective: args.to_string(),
                    },
                );
            }
        }
        "from-file" => {
            if args.is_empty() {
                show_goal_usage(app, "Usage: /goal from-file <path>");
                return;
            }
            if let Some(ref tx) = app.tui_cmd_tx {
                let _ = send_tui(
                    tx,
                    TuiCommand::GoalFromFile {
                        session_id,
                        project_id,
                        path: args.to_string(),
                    },
                );
            }
        }
        "show" => {
            if let Some(ref tx) = app.tui_cmd_tx {
                let _ = send_tui(tx, TuiCommand::GoalShow { session_id });
            }
        }
        "pause" => {
            if let Some(ref tx) = app.tui_cmd_tx {
                let _ = send_tui(tx, TuiCommand::GoalPause { session_id });
            }
        }
        "resume" => {
            if let Some(ref tx) = app.tui_cmd_tx {
                let _ = send_tui(tx, TuiCommand::GoalResume { session_id });
            }
        }
        "clear" => {
            if let Some(ref tx) = app.tui_cmd_tx {
                let _ = send_tui(tx, TuiCommand::GoalClear { session_id });
            }
        }
        "done" => {
            if let Some(ref tx) = app.tui_cmd_tx {
                let _ = send_tui(tx, TuiCommand::GoalDone { session_id });
            }
        }
        "checkpoint" => {
            if let Some(ref tx) = app.tui_cmd_tx {
                let _ = send_tui(
                    tx,
                    TuiCommand::GoalCheckpoint {
                        session_id,
                        project_id,
                    },
                );
            }
        }
        "budget" => {
            if args.is_empty() {
                show_goal_usage(
                    app,
                    "Usage: /goal budget [show | raise <axis> <n> | raise clear <axis>]",
                );
                return;
            }
            if let Some(ref tx) = app.tui_cmd_tx {
                let _ = send_tui(
                    tx,
                    TuiCommand::GoalBudget {
                        session_id,
                        subcommand: args.to_string(),
                    },
                );
            }
        }
        _ => {
            // Treat bare text as goal set (e.g., /goal fix the bug)
            if !subcmd.is_empty()
                && subcmd != "set"
                && subcmd != "from-file"
                && subcmd != "show"
                && subcmd != "pause"
                && subcmd != "resume"
                && subcmd != "clear"
                && subcmd != "done"
                && subcmd != "checkpoint"
                && subcmd != "budget"
            {
                // The whole query is the goal text
                let goal_text = query.trim();
                if !goal_text.is_empty() {
                    if let Some(ref tx) = app.tui_cmd_tx {
                        let _ = send_tui(
                            tx,
                            TuiCommand::GoalSet {
                                session_id,
                                project_id,
                                objective: goal_text.to_string(),
                            },
                        );
                    }
                } else {
                    show_goal_usage(app, "Usage: /goal <text> or /goal set <text>");
                }
            } else {
                show_goal_usage(app, "Usage: /goal <text> or /goal set <text>");
            }
        }
    }
}

#[cfg(test)]
mod goal_completion_tests {
    use super::*;
    use codegg::core::CoreClient;
    use codegg::protocol::core::{CoreEvent, EventEnvelope, RequestEnvelope};
    use std::sync::Arc;
    use tokio::sync::mpsc;

    fn render_app_text(app: &mut App) -> String {
        let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(160, 45))
            .expect("test terminal");
        terminal
            .draw(|frame| app.render(frame))
            .expect("render the app");
        let buffer = terminal.backend().buffer();
        (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn bound_goal_app() -> App {
        let mut app = App::new_for_testing("/tmp".into());
        let tab = app
            .project_tabs
            .active_mut()
            .expect("test app has an active project tab");
        tab.project_id = Some("project-1".into());
        tab.workspace_id = Some("workspace-1".into());
        tab.session_id = Some("session-1".into());
        app.session_state.session = Some(codegg::session::Session {
            id: "session-1".into(),
            project_id: "project-1".into(),
            workspace_id: Some("workspace-1".into()),
            ..Default::default()
        });
        app
    }

    struct FixedGoalClient {
        response: CoreResponse,
    }

    #[async_trait::async_trait]
    impl CoreClient for FixedGoalClient {
        async fn request(
            &self,
            _request: RequestEnvelope<CoreRequest>,
        ) -> Result<CoreResponse, codegg::error::AppError> {
            Ok(self.response.clone())
        }

        fn subscribe(&self) -> mpsc::Receiver<EventEnvelope<CoreEvent>> {
            mpsc::channel(1).1
        }
    }

    async fn next_goal_completion(
        rx: &mut mpsc::Receiver<TuiCommand>,
    ) -> (String, Option<CoreResponse>, Option<String>) {
        let command = tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
            .unwrap();
        match command {
            TuiCommand::GoalOperationFinished {
                session_id,
                op,
                response,
                error,
                panel: _,
            } => {
                assert!(!session_id.is_empty());
                (op, response, error)
            }
            other => panic!("expected goal completion, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn goal_mutations_return_registered_success_completions() {
        let mut app = App::new_for_testing("/tmp".into());
        let (tx, mut rx) = mpsc::channel(8);
        app.tui_cmd_tx = Some(tx);
        app.set_core_client(Arc::new(FixedGoalClient {
            response: CoreResponse::Json {
                data: serde_json::json!({"title": "Goal", "id": "goal-1"}),
            },
        }));
        handle_goal_set(
            &mut app,
            "session-1".into(),
            "project-1".into(),
            "Ship it".into(),
        );
        handle_goal_from_file(
            &mut app,
            "session-1".into(),
            "project-1".into(),
            "goal.md".into(),
        );
        handle_goal_simple(
            &mut app,
            CoreRequest::GoalPause {
                session_id: "session-1".into(),
            },
            "pause",
        );

        let mut operations = Vec::new();
        for _ in 0..3 {
            let (op, response, error) = next_goal_completion(&mut rx).await;
            assert!(response.is_some());
            assert!(error.is_none());
            apply_goal_operation_finished(
                &mut app,
                "session-1".into(),
                op.clone(),
                response,
                error,
                false,
            );
            let toast = app.messages_state.toasts.history().next().unwrap();
            assert_eq!(toast.level, crate::components::toast::ToastLevel::Success);
            operations.push(op);
        }
        operations.sort();
        assert_eq!(operations, ["from-file", "pause", "set"]);
    }

    #[tokio::test]
    async fn goal_mutation_refusal_and_missing_client_are_completions() {
        let mut app = App::new_for_testing("/tmp".into());
        let (tx, mut rx) = mpsc::channel(8);
        app.tui_cmd_tx = Some(tx);
        app.set_core_client(Arc::new(FixedGoalClient {
            response: CoreResponse::Error {
                code: "goal_refused".into(),
                message: "refused by daemon".into(),
            },
        }));
        handle_goal_set(
            &mut app,
            "session-1".into(),
            "project-1".into(),
            "Ship it".into(),
        );
        let (op, response, error) = next_goal_completion(&mut rx).await;
        assert_eq!(op, "set");
        assert!(response.is_none());
        assert!(error.as_deref().unwrap().contains("refused by daemon"));
        apply_goal_operation_finished(&mut app, "session-1".into(), op, response, error, false);
        assert_eq!(
            app.messages_state.toasts.history().next().unwrap().level,
            crate::components::toast::ToastLevel::Warning
        );

        let mut disconnected = App::new_for_testing("/tmp".into());
        let (tx, mut rx) = mpsc::channel(8);
        disconnected.tui_cmd_tx = Some(tx);
        handle_goal_set(
            &mut disconnected,
            "session-1".into(),
            "project-1".into(),
            "Ship it".into(),
        );
        let (op, response, error) = next_goal_completion(&mut rx).await;
        assert_eq!(op, "set");
        assert!(response.is_none());
        assert!(error.as_deref().unwrap().contains("Core unavailable"));
    }

    #[test]
    fn an_empty_goal_read_settles_the_goal_panel_in_place() {
        use crate::panels::hosted::PlaceholderState;
        use crate::panels::SidePanelId;

        let mut app = App::new_for_testing("/tmp".into());
        app.panel_host
            .set_placeholder_state(SidePanelId::Goal, PlaceholderState::Loading);
        app.panel_host
            .dock(SidePanelId::Goal, app.panel_host.placement());

        apply_goal_operation_finished(
            &mut app,
            "session-1".into(),
            "show".into(),
            Some(CoreResponse::Json {
                data: serde_json::json!({ "active": false }),
            }),
            None,
            true,
        );

        assert!(
            !app.panel_host.panel_is_loading(SidePanelId::Goal),
            "the completed empty read ends Loading"
        );
        assert_eq!(
            app.panel_host.placeholder_state(SidePanelId::Goal),
            Some(&PlaceholderState::Empty("the current project has no goal")),
            "the panel states the absence it established"
        );
        assert_eq!(app.ui_state.dialog, crate::Dialog::None);
        assert!(app.messages_state.toasts.is_empty());

        let text = render_app_text(&mut app);
        let normalized = text
            .replace('│', " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            normalized.contains("Nothing to show."),
            "the panel body reads the empty state: {text}"
        );
        assert!(
            normalized.contains("the current project has no goal"),
            "the empty body names the scope: {text}"
        );
    }

    #[tokio::test]
    async fn a_live_goal_read_keeps_the_panel_loading() {
        use crate::commands::panels::{select_panel, SelectOutcome};
        use crate::panels::hosted::PlaceholderState;
        use crate::panels::SidePanelId;

        let mut app = bound_goal_app();
        app.ensure_tui_cmd_channel();
        app.set_core_client(Arc::new(FixedGoalClient {
            response: CoreResponse::Json {
                data: serde_json::json!({ "active": false }),
            },
        }));

        assert_eq!(
            select_panel(&mut app, SidePanelId::Goal),
            SelectOutcome::Selected
        );
        assert!(app.panel_host.panel_is_loading(SidePanelId::Goal));
        assert_eq!(
            app.panel_host.placeholder_state(SidePanelId::Goal),
            Some(&PlaceholderState::Loading)
        );
        let text = render_app_text(&mut app);
        assert!(
            text.contains("Loading Goal"),
            "a read still in flight stays Loading: {text}"
        );
        assert!(
            !text.contains("Nothing to show."),
            "loading must not claim an empty answer: {text}"
        );
    }
}
