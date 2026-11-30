//! Memory command handlers for summary, search, remember, and forget operations.

use codegg::protocol::core::CoreResponse;
// The test-only handlers below still build the request directly; the live
// handlers go through the daemon's command executor (M007-D).
use crate::app::send_tui;
use crate::app::App;
use crate::app::TuiCommand;
use crate::async_cmd::spawn_registered_tui_task;
use crate::task_lifecycle::TuiTaskKind;
#[cfg(test)]
use codegg::protocol::core::CoreRequest;

fn project_memory_namespaces(
    project_id: Option<&str>,
    workspace_root: Option<&std::path::Path>,
) -> Vec<(&'static str, String)> {
    let project_id = project_id.and_then(|id| codegg::identity::ProjectId::parse(id).ok());
    codegg::memory::MemoryReadScope::resolve(project_id.as_ref(), workspace_root)
        .project_namespaces()
}

#[allow(dead_code)]
#[cfg(test)]
pub(crate) async fn handle_memory_summary(app: &mut App) {
    let Some(core_client) = app.core_client.clone() else {
        app.messages_state
            .toasts
            .warning("Core unavailable — check daemon status with /doctor");
        return;
    };
    let workspace_root = app.active_workspace_root();
    let project_namespaces =
        project_memory_namespaces(app.active_project_id(), workspace_root.as_deref());
    let req_prefs = codegg::core::new_request(
        format!("memory-list-{}", uuid::Uuid::new_v4()),
        CoreRequest::MemoryList {
            namespace: "user/preferences".to_string(),
        },
    );
    let prefs = match core_client.request(req_prefs).await {
        Ok(CoreResponse::Json { data }) => data
            .get("memories")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    let mut proj = Vec::new();
    for (_, namespace) in &project_namespaces {
        let request = codegg::core::new_request(
            format!("memory-list-{}", uuid::Uuid::new_v4()),
            CoreRequest::MemoryList {
                namespace: namespace.clone(),
            },
        );
        if let Ok(CoreResponse::Json { data }) = core_client.request(request).await {
            proj.extend(
                data.get("memories")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default(),
            );
        }
    }
    let total = prefs.len() + proj.len();
    if total == 0 {
        app.show_short_or_info(
            crate::components::dialogs::info::InfoType::MemoryResults,
            vec!["No memories yet. Use /memory-remember <text> to save something.".to_string()],
        );
        return;
    }
    let mut lines = vec![format!("Memory Summary ({} total):", total)];
    if !prefs.is_empty() {
        lines.push(format!("  user/preferences ({}):", prefs.len()));
        for m in prefs.iter().take(5) {
            let id = m
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .chars()
                .take(8)
                .collect::<String>();
            let title = m
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("(untitled)");
            lines.push(format!("    - [{}] {}", id, title));
        }
    }
    if !proj.is_empty() {
        lines.push(format!("  project memories ({}):", proj.len()));
        for m in proj.iter().take(5) {
            let id = m
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .chars()
                .take(8)
                .collect::<String>();
            let title = m
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("(untitled)");
            lines.push(format!("    - [{}] {}", id, title));
        }
    }
    // Multi-line summaries belong in the scrollable info surface; a
    // joined toast of 5+ rows eats the toast column and pushes other
    // toasts out before they can be read.
    app.show_short_or_info(
        crate::components::dialogs::info::InfoType::MemoryResults,
        lines,
    );
}

#[allow(dead_code)]
#[cfg(test)]
pub(crate) async fn handle_memory_search(app: &mut App, query: String) {
    if query.is_empty() {
        app.messages_state
            .toasts
            .warning("Usage: /memory search <query>");
        return;
    }
    let Some(core_client) = app.core_client.clone() else {
        app.messages_state
            .toasts
            .warning("Core unavailable — check daemon status with /doctor");
        return;
    };
    let request = codegg::core::new_request(
        format!("memory-search-{}", uuid::Uuid::new_v4()),
        CoreRequest::MemorySearch {
            query: query.clone(),
        },
    );
    match core_client.request(request).await {
        Ok(CoreResponse::Json { data }) => {
            let results = data
                .get("memories")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            if results.is_empty() {
                app.show_short_or_info(
                    crate::components::dialogs::info::InfoType::MemoryResults,
                    vec![format!("No memories found matching '{}'", query)],
                );
            } else {
                let lines: Vec<String> = results
                    .iter()
                    .take(10)
                    .map(|m| {
                        let id = m
                            .get("id")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .chars()
                            .take(8)
                            .collect::<String>();
                        let title = m
                            .get("title")
                            .and_then(|v| v.as_str())
                            .unwrap_or("(untitled)");
                        format!("- [{}] {}", id, title)
                    })
                    .collect();
                let mut result_lines = vec![format!("Found {} memories:", results.len())];
                result_lines.extend(lines);
                app.show_short_or_info(
                    crate::components::dialogs::info::InfoType::MemoryResults,
                    result_lines,
                );
            }
        }
        Ok(CoreResponse::Error { message, .. }) => app
            .messages_state
            .toasts
            .warning(&format!("Memory search failed: {}", message)),
        Ok(_other) => app
            .messages_state
            .toasts
            .warning("Unexpected memory response"),
        Err(e) => app
            .messages_state
            .toasts
            .warning(&format!("Memory search failed: {}", e)),
    }
}

#[allow(dead_code)]
#[cfg(test)]
pub(crate) async fn handle_memory_remember(app: &mut App, text: String) {
    if text.is_empty() {
        app.messages_state
            .toasts
            .warning("Usage: /memory-remember <text to remember>");
        return;
    }
    let Some(core_client) = app.core_client.clone() else {
        app.messages_state
            .toasts
            .warning("Core unavailable — check daemon status with /doctor");
        return;
    };
    let request = codegg::core::new_request(
        format!("memory-remember-{}", uuid::Uuid::new_v4()),
        CoreRequest::MemoryRemember {
            text,
            namespace: Some("user/preferences".to_string()),
        },
    );
    match core_client.request(request).await {
        Ok(CoreResponse::Json { .. }) | Ok(CoreResponse::Ack) => app.show_short_or_info(
            crate::components::dialogs::info::InfoType::MemoryResults,
            vec!["Remembered".to_string()],
        ),
        Ok(CoreResponse::Error { message, .. }) => app
            .messages_state
            .toasts
            .warning(&format!("Memory remember failed: {}", message)),
        Ok(_other) => app
            .messages_state
            .toasts
            .warning("Unexpected memory response"),
        Err(e) => app
            .messages_state
            .toasts
            .warning(&format!("Memory remember failed: {}", e)),
    }
}

#[allow(dead_code)]
#[cfg(test)]
pub(crate) async fn handle_memory_forget(app: &mut App, id: String) {
    if id.is_empty() {
        app.messages_state
            .toasts
            .warning("Usage: /memory forget <id>");
        return;
    }
    let Some(core_client) = app.core_client.clone() else {
        app.messages_state
            .toasts
            .warning("Core unavailable — check daemon status with /doctor");
        return;
    };
    let request = codegg::core::new_request(
        format!("memory-forget-{}", uuid::Uuid::new_v4()),
        CoreRequest::MemoryForget { id: id.clone() },
    );
    match core_client.request(request).await {
        Ok(CoreResponse::Json { data }) => {
            let deleted = data
                .get("deleted")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if deleted {
                app.show_short_or_info(
                    crate::components::dialogs::info::InfoType::MemoryResults,
                    vec!["Memory deleted".to_string()],
                );
            } else {
                app.messages_state
                    .toasts
                    .warning(&format!("Memory '{}' not found", id));
            }
        }
        Ok(CoreResponse::Error { message, .. }) => app
            .messages_state
            .toasts
            .warning(&format!("Memory forget failed: {}", message)),
        Ok(_other) => app
            .messages_state
            .toasts
            .warning("Unexpected memory response"),
        Err(e) => app
            .messages_state
            .toasts
            .warning(&format!("Memory forget failed: {}", e)),
    }
}

pub(crate) fn start_memory_summary(app: &mut App, command_id: String, form: String) {
    let core_client = app.core_client.clone();
    let workspace_root = app.active_workspace_root();
    let project_namespaces =
        project_memory_namespaces(app.active_project_id(), workspace_root.as_deref());
    // M007-D: the scope names the project, the workspace and the session
    // the command acts on.
    let scope = crate::command_route::scope_for(app);
    let tx = app.tui_cmd_tx.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Memory,
        "memory_summary",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::MemoryResult {
                    toast_message: "Core unavailable — check daemon status with /doctor"
                        .to_string(),
                    is_error: true,
                });
            };

            // M007-D: the daemon owns the effect. The memory list is
            // executed as the catalog's `memory` command, and the response
            // the presentation reads is the one the daemon produced.
            let prefs = match crate::command_route::send_command(
                &core_client,
                scope.clone(),
                &command_id,
                &form,
                "user/preferences",
            )
            .await
            {
                Ok(CoreResponse::Json { data }) => data
                    .get("memories")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
            let mut proj = Vec::new();
            for (_, namespace) in &project_namespaces {
                if let Ok(CoreResponse::Json { data }) = crate::command_route::send_command(
                    &core_client,
                    scope.clone(),
                    &command_id,
                    &form,
                    namespace,
                )
                .await
                {
                    proj.extend(
                        data.get("memories")
                            .and_then(|v| v.as_array())
                            .cloned()
                            .unwrap_or_default(),
                    );
                }
            }
            let total = prefs.len() + proj.len();
            if total == 0 {
                return Some(TuiCommand::MemoryResult {
                    toast_message:
                        "No memories yet. Use /memory-remember <text> to save something."
                            .to_string(),
                    is_error: false,
                });
            }
            let mut lines = vec![format!("Memory Summary ({} total):", total)];
            if !prefs.is_empty() {
                lines.push(format!("  user/preferences ({}):", prefs.len()));
                for m in prefs.iter().take(5) {
                    let id = m
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .chars()
                        .take(8)
                        .collect::<String>();
                    let title = m
                        .get("title")
                        .and_then(|v| v.as_str())
                        .unwrap_or("(untitled)");
                    lines.push(format!("    - [{}] {}", id, title));
                }
            }
            if !proj.is_empty() {
                lines.push(format!("  project memories ({}):", proj.len()));
                for m in proj.iter().take(5) {
                    let id = m
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .chars()
                        .take(8)
                        .collect::<String>();
                    let title = m
                        .get("title")
                        .and_then(|v| v.as_str())
                        .unwrap_or("(untitled)");
                    lines.push(format!("    - [{}] {}", id, title));
                }
            }
            Some(TuiCommand::MemoryResult {
                toast_message: lines.join("\n"),
                is_error: false,
            })
        },
    );
}

pub(crate) fn start_memory_search(app: &mut App, query: String) {
    if query.is_empty() {
        app.messages_state
            .toasts
            .warning("Usage: /memory search <query>");
        return;
    }

    let core_client = app.core_client.clone();
    // M007-D: the scope names the project, the workspace and the session
    // the command acts on.
    let scope = crate::command_route::scope_for(app);
    let tx = app.tui_cmd_tx.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Memory,
        "memory_search",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::MemoryResult {
                    toast_message: "Core unavailable — check daemon status with /doctor"
                        .to_string(),
                    is_error: true,
                });
            };

            // M007-D: the daemon owns the effect; the query travels as the
            // command's argument.
            match crate::command_route::send_command(
                &core_client,
                scope.clone(),
                "memory",
                "search",
                &query,
            )
            .await
            {
                Ok(CoreResponse::Json { data }) => {
                    let results = data
                        .get("memories")
                        .and_then(|v| v.as_array())
                        .cloned()
                        .unwrap_or_default();
                    if results.is_empty() {
                        return Some(TuiCommand::MemoryResult {
                            toast_message: format!("No memories found matching '{}'", query),
                            is_error: false,
                        });
                    }
                    let lines: Vec<String> = results
                        .iter()
                        .take(10)
                        .map(|m| {
                            let id = m
                                .get("id")
                                .and_then(|v| v.as_str())
                                .unwrap_or_default()
                                .chars()
                                .take(8)
                                .collect::<String>();
                            let title = m
                                .get("title")
                                .and_then(|v| v.as_str())
                                .unwrap_or("(untitled)");
                            format!("- [{}] {}", id, title)
                        })
                        .collect();
                    Some(TuiCommand::MemoryResult {
                        toast_message: format!(
                            "Found {} memories:\n{}",
                            results.len(),
                            lines.join("\n")
                        ),
                        is_error: false,
                    })
                }
                Ok(CoreResponse::Error { message, .. }) => Some(TuiCommand::MemoryResult {
                    toast_message: format!("Memory search failed: {}", message),
                    is_error: true,
                }),
                Ok(_other) => Some(TuiCommand::MemoryResult {
                    toast_message: "Unexpected memory response".to_string(),
                    is_error: true,
                }),
                Err(e) => Some(TuiCommand::MemoryResult {
                    toast_message: format!("Memory search failed: {}", e),
                    is_error: true,
                }),
            }
        },
    );
}

pub(crate) fn start_memory_remember(app: &mut App, text: String) {
    if text.is_empty() {
        app.messages_state
            .toasts
            .warning("Usage: /memory-remember <text to remember>");
        return;
    }

    let core_client = app.core_client.clone();
    // M007-D: the scope names the project, the workspace and the session
    // the command acts on.
    let scope = crate::command_route::scope_for(app);
    let tx = app.tui_cmd_tx.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Memory,
        "memory_remember",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::MemoryResult {
                    toast_message: "Core unavailable — check daemon status with /doctor"
                        .to_string(),
                    is_error: true,
                });
            };

            // M007-D: the daemon owns the effect; the text travels as the
            // command's argument.
            match crate::command_route::send_command(
                &core_client,
                scope.clone(),
                "memory",
                "remember",
                &text,
            )
            .await
            {
                Ok(CoreResponse::Json { .. }) | Ok(CoreResponse::Ack) => {
                    Some(TuiCommand::MemoryResult {
                        toast_message: "Remembered".to_string(),
                        is_error: false,
                    })
                }
                Ok(CoreResponse::Error { message, .. }) => Some(TuiCommand::MemoryResult {
                    toast_message: format!("Memory remember failed: {}", message),
                    is_error: true,
                }),
                Ok(_other) => Some(TuiCommand::MemoryResult {
                    toast_message: "Unexpected memory response".to_string(),
                    is_error: true,
                }),
                Err(e) => Some(TuiCommand::MemoryResult {
                    toast_message: format!("Memory remember failed: {}", e),
                    is_error: true,
                }),
            }
        },
    );
}

pub(crate) fn start_memory_forget(app: &mut App, id: String) {
    if id.is_empty() {
        app.messages_state
            .toasts
            .warning("Usage: /memory forget <id>");
        return;
    }

    let core_client = app.core_client.clone();
    // M007-D: the scope names the project, the workspace and the session
    // the command acts on.
    let scope = crate::command_route::scope_for(app);
    let tx = app.tui_cmd_tx.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Memory,
        "memory_forget",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::MemoryResult {
                    toast_message: "Core unavailable — check daemon status with /doctor"
                        .to_string(),
                    is_error: true,
                });
            };

            // M007-D: the daemon owns the effect; the id travels as the
            // command's argument.
            match crate::command_route::send_command(
                &core_client,
                scope.clone(),
                "memory",
                "forget",
                &id,
            )
            .await
            {
                Ok(CoreResponse::Json { data }) => {
                    let deleted = data
                        .get("deleted")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    if deleted {
                        Some(TuiCommand::MemoryResult {
                            toast_message: "Memory deleted".to_string(),
                            is_error: false,
                        })
                    } else {
                        Some(TuiCommand::MemoryResult {
                            toast_message: format!("Memory '{}' not found", id),
                            is_error: false,
                        })
                    }
                }
                Ok(CoreResponse::Error { message, .. }) => Some(TuiCommand::MemoryResult {
                    toast_message: format!("Memory forget failed: {}", message),
                    is_error: true,
                }),
                Ok(_other) => Some(TuiCommand::MemoryResult {
                    toast_message: "Unexpected memory response".to_string(),
                    is_error: true,
                }),
                Err(e) => Some(TuiCommand::MemoryResult {
                    toast_message: format!("Memory forget failed: {}", e),
                    is_error: true,
                }),
            }
        },
    );
}

pub(crate) fn apply_memory_result(app: &mut App, toast_message: String, is_error: bool) {
    if is_error {
        app.messages_state.toasts.error(&toast_message);
    } else {
        let lines: Vec<String> = toast_message.lines().map(|s| s.to_string()).collect();
        app.show_short_or_info(
            crate::components::dialogs::info::InfoType::MemoryResults,
            lines,
        );
    }
}

pub(crate) fn start_habit_list(app: &mut App, ready_only: bool) {
    let core_client = app.core_client.clone();
    let scope = crate::command_route::scope_for(app);
    let tx = app.tui_cmd_tx.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Memory,
        "habit_list",
        async move {
            let result = async {
                let Some(core_client) = core_client else {
                    return Err("Core unavailable — check daemon status with /doctor".to_string());
                };
                let response = crate::command_route::send_command(
                    &core_client,
                    scope,
                    "habit",
                    "",
                    if ready_only { "ready" } else { "" },
                )
                .await
                .map_err(|error| error.to_string())?;
                match response {
                    CoreResponse::Json { data } => {
                        let candidates = data
                            .get("candidates")
                            .cloned()
                            .ok_or_else(|| "Habit list response is missing candidates".to_string())?;
                        let candidates = serde_json::from_value::<
                            Vec<codegg_core::memory::habit::HabitCandidate>,
                        >(candidates)
                        .map_err(|error| format!("Invalid habit list response: {error}"))?;
                        if candidates.is_empty() {
                            return Ok(if ready_only {
                                "No ready habit candidates.".to_string()
                            } else {
                                "No habit candidates yet.".to_string()
                            });
                        }
                        let mut lines =
                            vec![format!("Workflow habit candidates ({}):", candidates.len())];
                        for candidate in candidates {
                            let id = candidate.id.as_str().chars().take(8).collect::<String>();
                            let status = format!("{:?}", candidate.status).to_lowercase();
                            lines.push(format!(
                                "- [{}] {} — {} ({} successes, {} sessions)",
                                id,
                                status,
                                candidate.summary(),
                                candidate.successful_occurrences,
                                candidate.distinct_sessions
                            ));
                        }
                        lines.push("Dismiss with /habit dismiss <id>. Ready candidates are eligible for a later skill proposal.".to_string());
                        Ok(lines.join("\n"))
                    }
                    CoreResponse::Error { code, message } => Err(format!("{code}: {message}")),
                    _ => Err("Unexpected habit list response".to_string()),
                }
            }
            .await;
            Some(match result {
                Ok(message) => TuiCommand::HabitResult {
                    toast_message: message,
                    is_error: false,
                },
                Err(message) => TuiCommand::HabitResult {
                    toast_message: message,
                    is_error: true,
                },
            })
        },
    );
}

pub(crate) fn start_habit_dismiss(app: &mut App, id: String) {
    let Some(id) = codegg::memory::habit::HabitId::parse(&id) else {
        app.messages_state
            .toasts
            .warning("Invalid habit candidate ID");
        return;
    };
    let core_client = app.core_client.clone();
    let scope = crate::command_route::scope_for(app);
    let tx = app.tui_cmd_tx.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Memory,
        "habit_dismiss",
        async move {
            let result = async {
                let Some(core_client) = core_client else {
                    return Err("Core unavailable — check daemon status with /doctor".to_string());
                };
                let response = crate::command_route::send_command(
                    &core_client,
                    scope,
                    "habit",
                    "dismiss",
                    id.as_str(),
                )
                .await
                .map_err(|error| error.to_string())?;
                match response {
                    CoreResponse::Json { data } => {
                        let changed = data
                            .get("changed")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(false);
                        Ok(if changed {
                            "Habit candidate dismissed.".to_string()
                        } else {
                            "Habit candidate was already dismissed.".to_string()
                        })
                    }
                    CoreResponse::Error { code, message } => Err(format!("{code}: {message}")),
                    _ => Err("Unexpected habit dismissal response".to_string()),
                }
            }
            .await;
            Some(match result {
                Ok(message) => TuiCommand::HabitResult {
                    toast_message: message,
                    is_error: false,
                },
                Err(message) => TuiCommand::HabitResult {
                    toast_message: message,
                    is_error: true,
                },
            })
        },
    );
}

pub(crate) fn apply_habit_result(app: &mut App, message: String, is_error: bool) {
    if is_error {
        app.messages_state.toasts.error(&message);
    } else {
        let lines: Vec<String> = message.lines().map(str::to_string).collect();
        app.show_short_or_info(
            crate::components::dialogs::info::InfoType::MemoryResults,
            lines,
        );
    }
}

pub(crate) fn dispatch_memory(app: &mut App) {
    if let Some(ref tx) = app.tui_cmd_tx {
        let _ = send_tui(
            tx,
            TuiCommand::MemorySummary {
                command_id: "memory".to_string(),
                form: String::new(),
            },
        );
    } else {
        app.handle_memory_command(None);
    }
}

pub(crate) fn dispatch_memory_search(app: &mut App, argument: &str) {
    let query = argument.to_string();
    if let Some(ref tx) = app.tui_cmd_tx {
        let _ = send_tui(tx, TuiCommand::MemorySearch { query });
    } else {
        app.handle_memory_command(Some(("search", &query)));
    }
}

pub(crate) fn dispatch_memory_list(app: &mut App, argument: &str) {
    let query = argument.to_string();
    if let Some(ref tx) = app.tui_cmd_tx {
        let _ = send_tui(
            tx,
            TuiCommand::MemorySummary {
                command_id: "memory".to_string(),
                form: "list".to_string(),
            },
        );
    } else {
        app.handle_memory_command(Some(("list", &query)));
    }
}

pub(crate) fn dispatch_memory_remember(app: &mut App, argument: &str) {
    let text = argument.to_string();
    if let Some(ref tx) = app.tui_cmd_tx {
        let _ = send_tui(tx, TuiCommand::MemoryRemember { text });
    } else {
        app.handle_memory_command(Some(("remember", &text)));
    }
}

pub(crate) fn dispatch_memory_forget(app: &mut App, argument: &str) {
    let id = argument.to_string();
    if let Some(ref tx) = app.tui_cmd_tx {
        let _ = send_tui(tx, TuiCommand::MemoryForget { id });
    } else {
        app.handle_memory_command(Some(("forget", &id)));
    }
}

pub(crate) fn dispatch_memory_consolidate(app: &mut App) {
    start_memory_consolidate(app);
}

pub(crate) fn start_memory_consolidate(app: &mut App) {
    if app.session_state.session.is_none() {
        app.messages_state
            .toasts
            .info("No session is attached, so there is nothing to consolidate.");
        return;
    }
    let Some(core_client) = app.core_client.clone() else {
        app.messages_state
            .toasts
            .error("Core unavailable — check daemon status with /doctor");
        return;
    };
    let scope = crate::command_route::scope_for(app);
    let tx = app.tui_cmd_tx.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Memory,
        "memory_consolidate",
        async move {
            let result = crate::command_route::send_command(
                &core_client,
                scope,
                "memory",
                "consolidate",
                "",
            )
            .await;
            let (toast_message, is_error) = match result {
                Ok(CoreResponse::Json { data }) => {
                    let count = data
                        .get("count")
                        .and_then(serde_json::Value::as_u64)
                        .or_else(|| {
                            data.get("memories")
                                .and_then(serde_json::Value::as_array)
                                .map(|memories| memories.len() as u64)
                        })
                        .unwrap_or(0);
                    (format!("Consolidated session memories: {count} new"), false)
                }
                Ok(CoreResponse::Error { code, message }) => (
                    format!("Memory consolidation failed: {message} ({code})"),
                    true,
                ),
                Ok(CoreResponse::CommandExecute { result }) => (
                    format!("Memory consolidation refused: {}", result.summary),
                    true,
                ),
                Ok(_) => ("Unexpected memory consolidation response".to_string(), true),
                Err(error) => (format!("Memory consolidation failed: {error}"), true),
            };
            Some(TuiCommand::MemoryResult {
                toast_message,
                is_error,
            })
        },
    );
}

fn warn_habit_store_unavailable(app: &mut App) {
    app.messages_state.toasts.warning("Habit store unavailable");
}

pub(crate) fn dispatch_habits(app: &mut App, argument: &str) {
    let ready_only = argument == "ready";
    if let Some(ref tx) = app.tui_cmd_tx {
        let _ = send_tui(tx, TuiCommand::HabitList { ready_only });
    } else {
        warn_habit_store_unavailable(app);
    }
}

pub(crate) fn dispatch_habit_dismiss(app: &mut App, argument: &str) {
    let id = argument.to_string();
    if id.is_empty() {
        app.show_short_or_info(
            crate::components::dialogs::info::InfoType::Usage,
            vec!["Usage: /habit dismiss <id> (use /habit)".to_string()],
        );
    } else if let Some(ref tx) = app.tui_cmd_tx {
        let _ = send_tui(tx, TuiCommand::HabitDismiss { id });
    } else {
        warn_habit_store_unavailable(app);
    }
}
