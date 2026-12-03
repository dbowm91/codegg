//! Diagnostics and doctor command handlers.

use crate::app::send_tui;
use crate::app::App;
use crate::app::TuiCommand;
use crate::async_cmd::spawn_registered_tui_task;
use crate::task_lifecycle::TuiTaskKind;
use codegg::protocol::projection::dto::ToolContractProjection;

/// How long the cached footer LSP status is reused.
pub const LSP_STATUS_REFRESH_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);

/// Enqueue an LSP status refresh when the cached value has aged out.
///
/// The status is derived from the live LSP service, so computing it awaits
/// that service. Doing that from `render` would require `Handle::block_on`,
/// which panics inside the event loop's runtime context, so the fetch runs
/// as a registered background task and the render pass reads the cache.
pub(crate) fn maybe_refresh_lsp_status(app: &mut App) {
    if app.lsp_tool.is_none() && app.core_client.is_none() {
        return;
    }
    let due = app
        .lsp_status_requested_at
        .map(|at| at.elapsed() >= LSP_STATUS_REFRESH_INTERVAL)
        .unwrap_or(true);
    if !due {
        return;
    }
    app.lsp_status_requested_at = Some(std::time::Instant::now());
    app.enqueue_tui_command(TuiCommand::LspStatusRefreshRequested);
}

/// Start the off-render-path LSP status fetch.
pub(crate) fn refresh_lsp_status(app: &mut App) {
    if let Some(client) = app.core_client.clone() {
        let scope = crate::command_route::scope_for(app);
        let tx = app.tui_cmd_tx.clone();
        spawn_registered_tui_task(
            tx,
            &mut app.task_registry,
            TuiTaskKind::Command,
            "lsp_status_footer",
            async move {
                let request = codegg::core::new_request(
                    uuid::Uuid::new_v4().to_string(),
                    codegg::protocol::core::CoreRequest::LspServerStatusGet {
                        request: codegg::protocol::lsp::LspServerStatusGetRequestDto {
                            session_id: scope.session_id.unwrap_or_default(),
                            server_id: None,
                        },
                    },
                );
                let status = match client.request(request).await {
                    Ok(codegg::protocol::core::CoreResponse::LspServerStatusGetResult {
                        result,
                    }) => result.servers.first().map(|server| {
                        format!(
                            "LSP: {} {} gen={}",
                            server.server_id, server.state, server.generation
                        )
                    }),
                    Err(_) => None,
                    _ => None,
                };
                Some(TuiCommand::LspStatusRefreshed { status })
            },
        );
        return;
    }
    let Some(lsp_tool) = app.lsp_tool.clone() else {
        app.lsp_status_cache = None;
        return;
    };
    let tx = app.tui_cmd_tx.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "lsp_status",
        async move {
            let status = lsp_tool.lsp_status_line().await;
            Some(TuiCommand::LspStatusRefreshed { status })
        },
    );
}

/// Start the off-render-path fetch of the multi-line `/lsp status` toast.
pub(crate) fn request_lsp_status_detail(app: &mut App) {
    request_lsp_server_status(app, "status", None);
}

pub(crate) fn request_lsp_server_status(
    app: &mut App,
    form: &'static str,
    server_id: Option<String>,
) {
    if let Some(client) = app.core_client.clone() {
        let scope = crate::command_route::scope_for(app);
        let tx = app.tui_cmd_tx.clone();
        spawn_registered_tui_task(
            tx,
            &mut app.task_registry,
            TuiTaskKind::Command,
            "lsp_server_status",
            async move {
                let request = codegg::core::new_request(
                    uuid::Uuid::new_v4().to_string(),
                    crate::command_route::command_execute(
                        scope,
                        "lsp",
                        form,
                        server_id.as_deref().unwrap_or_default(),
                    ),
                );
                let response = match client.request(request).await {
                    Ok(response) => crate::command_route::unwrap_inner_result(Ok(response)),
                    Err(error) => Err(error),
                };
                let detail = match response {
                    Ok(codegg::protocol::core::CoreResponse::LspServerStatusGetResult {
                        result,
                    }) => Some(format_lsp_server_status(
                        &result,
                        form,
                        server_id.as_deref(),
                    )),
                    Ok(codegg::protocol::core::CoreResponse::Error { message, .. }) => {
                        Some(message)
                    }
                    Ok(codegg::protocol::core::CoreResponse::CommandExecute { result }) => {
                        let (_, message) = crate::command_route::refusal_parts(&result);
                        Some(message)
                    }
                    Ok(other) => Some(format!("Unexpected LSP status response: {other:?}")),
                    Err(error) => Some(error.to_string()),
                };
                Some(TuiCommand::LspStatusDetailLoaded { detail })
            },
        );
        return;
    }
    let Some(lsp_tool) = app.lsp_tool.clone() else {
        crate::commands::lsp::show_lsp_unavailable(app);
        return;
    };
    let tx = app.tui_cmd_tx.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "lsp_status_detail",
        async move {
            let detail = match (form, server_id) {
                ("servers", _) => lsp_tool.lsp_servers_detail().await,
                ("capabilities", Some(server_id)) => {
                    lsp_tool.lsp_capabilities_for_key(&server_id).await
                }
                ("errors", Some(server_id)) => lsp_tool.lsp_errors_for_key(&server_id).await,
                _ => lsp_tool.lsp_summary_detail().await,
            };
            Some(TuiCommand::LspStatusDetailLoaded { detail })
        },
    );
}

fn format_lsp_server_status(
    result: &codegg::protocol::lsp::LspServerStatusResultDto,
    form: &str,
    server_id: Option<&str>,
) -> String {
    if result.server_not_found {
        return format!("Server not found: {}", server_id.unwrap_or_default());
    }
    if result.servers.is_empty() {
        return if server_id.is_some() {
            format!("No errors reported for {}", server_id.unwrap_or_default())
        } else {
            "No active LSP servers".to_string()
        };
    }
    result
        .servers
        .iter()
        .map(|server| {
            let mut line = format!(
                "{}: {} gen={} pending={} documents={}",
                server.server_id,
                server.state,
                server.generation,
                server.pending_requests,
                server.open_documents
            );
            if let Some(error) = server.last_error.as_deref() {
                line.push_str("\n  ");
                line.push_str(error);
            } else if server_id.is_some() {
                line.push_str("\n  No recent server error");
            }
            if form == "capabilities" {
                line.push_str("\n  capabilities: ");
                let capabilities = server.capabilities.join(", ");
                line.push_str(if capabilities.is_empty() {
                    "none reported"
                } else {
                    &capabilities
                });
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn request_lsp_restart(app: &mut App, server_id: String) {
    if let Some(client) = app.core_client.clone() {
        let scope = crate::command_route::scope_for(app);
        let tx = app.tui_cmd_tx.clone();
        spawn_registered_tui_task(
            tx,
            &mut app.task_registry,
            TuiTaskKind::Command,
            "lsp_restart",
            async move {
                let request = codegg::core::new_request(
                    uuid::Uuid::new_v4().to_string(),
                    crate::command_route::command_execute(scope, "lsp", "restart", &server_id),
                );
                let detail = match client.request(request).await {
                    Ok(response) => match crate::command_route::unwrap_inner_result(Ok(response)) {
                        Ok(codegg::protocol::core::CoreResponse::LspControlResult { result }) => {
                            Some(format!(
                                "Restarted {} (generation {} → {}, {})",
                                result.server_id,
                                result.previous_generation,
                                result.generation,
                                result.state
                            ))
                        }
                        Ok(codegg::protocol::core::CoreResponse::Error { message, .. }) => {
                            Some(message)
                        }
                        Ok(codegg::protocol::core::CoreResponse::CommandExecute { result }) => {
                            Some(crate::command_route::refusal_parts(&result).1)
                        }
                        Ok(other) => Some(format!("Unexpected LSP restart response: {other:?}")),
                        Err(error) => Some(error.to_string()),
                    },
                    Err(error) => Some(error.to_string()),
                };
                Some(TuiCommand::LspStatusDetailLoaded { detail })
            },
        );
        return;
    }
    let Some(lsp_tool) = app.lsp_tool.clone() else {
        crate::commands::lsp::show_lsp_unavailable(app);
        return;
    };
    let tx = app.tui_cmd_tx.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "lsp_restart_standalone",
        async move {
            let detail = Some(lsp_tool.lsp_restart_server(&server_id).await);
            Some(TuiCommand::LspStatusDetailLoaded { detail })
        },
    );
}

pub(crate) fn request_lsp_control(app: &mut App, form: &'static str, argument: String) {
    let Some(client) = app.core_client.clone() else {
        app.messages_state
            .toasts
            .warning("LSP control requires a daemon connection");
        return;
    };
    let scope = crate::command_route::scope_for(app);
    let tx = app.tui_cmd_tx.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        form,
        async move {
            let request = codegg::core::new_request(
                uuid::Uuid::new_v4().to_string(),
                crate::command_route::command_execute(scope, "lsp", form, &argument),
            );
            let detail = match client.request(request).await {
                Ok(response) => match crate::command_route::unwrap_inner_result(Ok(response)) {
                    Ok(codegg::protocol::core::CoreResponse::LspControlResult { result }) => {
                        let text = match form {
                            "stop" => {
                                format!("Stopped {} ({})", result.server_id, result.state)
                            }
                            "cache-status" => format!(
                                "LSP semantic cache: {} entries, {} bytes ({})",
                                result.cache_entries, result.cache_bytes, result.state
                            ),
                            "cache-clear" => format!(
                                "Cleared {} LSP cache entries; {} remain",
                                result.cleared_entries, result.cache_entries
                            ),
                            _ => format!("LSP control completed ({})", result.state),
                        };
                        Some(text)
                    }
                    Ok(codegg::protocol::core::CoreResponse::Error { message, .. }) => {
                        Some(message)
                    }
                    Ok(codegg::protocol::core::CoreResponse::CommandExecute { result }) => {
                        Some(crate::command_route::refusal_parts(&result).1)
                    }
                    Ok(other) => Some(format!("Unexpected LSP control response: {other:?}")),
                    Err(error) => Some(error.to_string()),
                },
                Err(error) => Some(error.to_string()),
            };
            Some(TuiCommand::LspStatusDetailLoaded { detail })
        },
    );
}

pub(crate) fn request_lsp_workflow(app: &mut App, form: &'static str, argument: String) {
    let Some(client) = app.core_client.clone() else {
        app.messages_state
            .toasts
            .warning("This LSP workflow requires the daemon connection");
        return;
    };
    let scope = crate::command_route::scope_for(app);
    let tx = app.tui_cmd_tx.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "lsp_workflow",
        async move {
            let request = codegg::core::new_request(
                uuid::Uuid::new_v4().to_string(),
                crate::command_route::command_execute(scope, "lsp", form, &argument),
            );
            let detail = match client.request(request).await {
                Ok(response) => match crate::command_route::unwrap_inner_result(Ok(response)) {
                    Ok(codegg::protocol::core::CoreResponse::LspWorkflowResult { result }) => {
                        Some(result.rendered)
                    }
                    Ok(codegg::protocol::core::CoreResponse::CommandExecute { result }) => {
                        let (_, message) = crate::command_route::refusal_parts(&result);
                        Some(message)
                    }
                    Ok(codegg::protocol::core::CoreResponse::Error { message, .. }) => {
                        Some(message)
                    }
                    Ok(other) => Some(format!("Unexpected LSP workflow response: {other:?}")),
                    Err(error) => Some(error.to_string()),
                },
                Err(error) => Some(error.to_string()),
            };
            Some(TuiCommand::LspStatusDetailLoaded { detail })
        },
    );
}

/// Ask the daemon for the configured nodes' host telemetry.
///
/// The read is off the render path and goes through the shared guarded task
/// registry, so a late completion is droppable rather than stale.
pub(crate) fn request_node_telemetry(app: &mut App) {
    let Some(client) = app.core_client.clone() else {
        app.messages_state
            .toasts
            .warning("Not connected to a daemon; node telemetry is unavailable");
        return;
    };
    // The scope names the project, workspace and session.
    let scope = crate::command_route::scope_for(app);
    let tx = app.tui_cmd_tx.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "node_telemetry",
        async move {
            // The daemon owns the effect. The telemetry read runs as the
            // catalog's `nodes` command; the presented response is the daemon's.
            let request = codegg::core::new_request(
                uuid::Uuid::new_v4().to_string(),
                crate::command_route::command_execute(scope, "nodes", "", ""),
            );
            let (nodes, error) =
                match crate::command_route::unwrap_inner_result(client.request(request).await) {
                    Ok(codegg::protocol::core::CoreResponse::NodeTelemetry { nodes }) => {
                        (nodes, None)
                    }
                    Ok(codegg::protocol::core::CoreResponse::Error { code, message }) => {
                        (Vec::new(), Some(format!("{code}: {message}")))
                    }
                    // An older daemon answers with some other shape. Treat that as an
                    // absent surface, not a failure the user must act on.
                    Ok(_) => (Vec::new(), None),
                    Err(error) => (Vec::new(), Some(error.to_string())),
                };
            Some(TuiCommand::NodeTelemetryLoaded { nodes, error })
        },
    );
}

/// Render the node telemetry snapshots as one bounded, readable summary.
///
/// The rendering keeps the node's own words for "not reported": a dimension
/// it could not measure shows as `unsupported`, never as `0`.
pub(crate) fn format_node_telemetry(nodes: &[codegg::protocol::dto::NodeTelemetryDto]) -> String {
    if nodes.is_empty() {
        return "No remote nodes are configured".to_string();
    }
    let mut lines = Vec::with_capacity(nodes.len());
    for node in nodes {
        let mut line = format!("{} [{}]", node.node_id, telemetry_state_label(node.state));
        if let Some(age) = node.age_ms {
            line.push_str(&format!(" age {}ms", age));
        }
        if let Some(diagnostic) = node.diagnostic.as_deref() {
            line.push_str(&format!(" - {diagnostic}"));
        } else {
            line.push_str(&format!(
                " cpu {} mem {}/{}",
                metric_pct(
                    node.cpu.as_ref().map(|cpu| cpu.state),
                    node.cpu.as_ref().and_then(|cpu| cpu.usage_pct),
                ),
                metric_bytes(
                    node.memory.as_ref().map(|memory| memory.state),
                    node.memory.as_ref().and_then(|memory| memory.used_bytes),
                ),
                metric_bytes(
                    node.memory.as_ref().map(|memory| memory.state),
                    node.memory.as_ref().and_then(|memory| memory.total_bytes),
                ),
            ));
        }
        lines.push(line);
    }
    lines.join("\n")
}

fn telemetry_state_label(state: codegg::protocol::dto::NodeTelemetryStateDto) -> &'static str {
    use codegg::protocol::dto::NodeTelemetryStateDto;
    match state {
        NodeTelemetryStateDto::Disabled => "disabled",
        NodeTelemetryStateDto::Warming => "warming",
        NodeTelemetryStateDto::Ready => "ready",
        NodeTelemetryStateDto::Stale => "stale",
        NodeTelemetryStateDto::Unavailable => "unavailable",
        NodeTelemetryStateDto::Invalid => "invalid",
    }
}

/// Render a percentage metric, keeping "not reported" distinct from a real zero.
fn metric_pct(
    state: Option<codegg::protocol::dto::NodeMetricStateDto>,
    value: Option<f64>,
) -> String {
    use codegg::protocol::dto::NodeMetricStateDto;
    match state {
        Some(NodeMetricStateDto::Value) => match value {
            Some(value) => format!("{value:.1}%"),
            None => "n/a".to_string(),
        },
        Some(NodeMetricStateDto::Unknown) => "unknown".to_string(),
        Some(NodeMetricStateDto::Unsupported) => "unsupported".to_string(),
        None => "n/a".to_string(),
    }
}

/// Render a byte metric, keeping "not reported" distinct from a real zero.
fn metric_bytes(
    state: Option<codegg::protocol::dto::NodeMetricStateDto>,
    value: Option<u64>,
) -> String {
    use codegg::protocol::dto::NodeMetricStateDto;
    match state {
        Some(NodeMetricStateDto::Value) => match value {
            Some(value) => format!("{value}B"),
            None => "n/a".to_string(),
        },
        Some(NodeMetricStateDto::Unknown) => "unknown".to_string(),
        Some(NodeMetricStateDto::Unsupported) => "unsupported".to_string(),
        None => "n/a".to_string(),
    }
}

#[allow(dead_code)]
#[cfg(test)]
pub(crate) async fn handle_run_doctor(app: &mut App) {
    let config = match codegg::config::schema::Config::load() {
        Ok(c) => c,
        Err(e) => {
            app.open_info_dialog(
                crate::components::dialogs::info::InfoType::DoctorReport,
                vec![format!("doctor: failed to load config: {e}")],
            );
            return;
        }
    };
    let mut lines: Vec<String> = Vec::new();
    let search_backend = config
        .search
        .as_ref()
        .and_then(|search| search.backend.as_ref())
        .map(|backend| format!("{backend:?}"))
        .unwrap_or_else(|| "not configured".to_string());
    lines.push(format!(
        "search: configured backend {search_backend}; no backend was started"
    ));

    let integrated = codegg::tool::integrated_config::resolve_integrated_config(&config);
    if let Some(det) = &integrated.deterministic {
        if det.enabled {
            lines.push(format!(
                "deterministic: {} profile={}",
                det.backend, det.profile
            ));
        } else {
            lines.push("deterministic: disabled".to_string());
        }
    }

    if let Some(pf) = &integrated.preflight {
        lines.push(format!("preflight: mode={}", pf.mode));
    }

    let summary = lines.join("\n");
    app.show_short_or_info(
        crate::components::dialogs::info::InfoType::DoctorReport,
        summary.split('\n').map(str::to_string).collect(),
    );
}

pub(crate) fn start_run_doctor(app: &mut App) {
    let tx = app.tui_cmd_tx.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "run_doctor",
        async move {
            let config = match codegg::config::schema::Config::load() {
                Ok(c) => c,
                Err(e) => {
                    return Some(TuiCommand::DoctorResult {
                        summary: format!("doctor: failed to load config: {e}"),
                        is_error: true,
                    });
                }
            };
            let mut lines: Vec<String> = Vec::new();
            let search_backend = config
                .search
                .as_ref()
                .and_then(|search| search.backend.as_ref())
                .map(|backend| format!("{backend:?}"))
                .unwrap_or_else(|| "not configured".to_string());
            lines.push(format!(
                "search: configured backend {search_backend}; no backend was started"
            ));
            if let Some(mcp) = config.mcp.as_ref() {
                tracing::info!(target: "codegg::doctor", "MCP servers: {}", mcp.len());
            }

            let integrated = codegg::tool::integrated_config::resolve_integrated_config(&config);
            if let Some(det) = &integrated.deterministic {
                if det.enabled {
                    lines.push(format!(
                        "deterministic: {} profile={}",
                        det.backend, det.profile
                    ));
                } else {
                    lines.push("deterministic: disabled".to_string());
                }
            } else {
                lines.push("deterministic: not configured".to_string());
            }

            if let Some(pf) = &integrated.preflight {
                lines.push(format!("preflight: mode={}", pf.mode));
            }

            let summary = lines.join("\n");
            Some(TuiCommand::DoctorResult {
                summary,
                is_error: false,
            })
        },
    );
}

pub(crate) fn apply_doctor_result(app: &mut App, summary: String, is_error: bool) {
    let lines: Vec<String> = summary.split('\n').map(str::to_string).collect();
    if is_error {
        app.open_info_dialog(
            crate::components::dialogs::info::InfoType::DoctorReport,
            lines,
        );
    } else {
        app.show_short_or_info(
            crate::components::dialogs::info::InfoType::DoctorReport,
            lines,
        );
    }
}
/// Render the tool contracts the daemon publishes for this session.
///
/// The published caller policy is the string this list has always shown
/// (`direct`, `direct+program`, `program-only`); the published effect and
/// idempotency are the contract's own names. The count is the published
/// collection's own.
pub(crate) fn handle_tool_contracts(app: &mut App) {
    let published = app
        .projection_client
        .active_snapshot()
        .map(|(_, snapshot)| snapshot.tool_contracts.clone());
    let Some(contracts) = published else {
        app.messages_state
            .toasts
            .warning("The daemon's tool contracts are unavailable");
        return;
    };

    let mut lines: Vec<String> = Vec::new();
    lines.push(format!("Tool contracts ({} tools):", contracts.len()));
    lines.push(String::new());

    let mut ordered: Vec<&ToolContractProjection> = contracts.iter().collect();
    ordered.sort_by(|a, b| a.name.cmp(&b.name));

    for contract in ordered {
        lines.push(format!(
            "  {:<24} caller={:<16} effect={:<20} idempotent={}",
            contract.name, contract.caller_policy, contract.effect_class, contract.idempotency
        ));
    }

    app.open_info_dialog(
        crate::components::dialogs::info::InfoType::DoctorReport,
        lines,
    );
}

pub(crate) fn dispatch_doctor(app: &mut App) {
    // Async (it awaits the eggsearch MCP spawn): fire it in a background task.
    if let Some(ref tx) = app.tui_cmd_tx {
        if !send_tui(tx, TuiCommand::RunDoctor) {
            app.messages_state
                .toasts
                .warning("doctor: command channel unavailable; request not sent");
        }
    } else {
        app.messages_state
            .toasts
            .info("doctor: not connected to a core client");
    }
}

pub(crate) fn dispatch_logs(app: &mut App) {
    app.ui_state.command_mode = false;
    app.open_logs_window(crate::app::LogsView::All);
}

pub(crate) fn dispatch_tool_contracts(app: &mut App) {
    if let Some(ref tx) = app.tui_cmd_tx {
        let _ = send_tui(tx, TuiCommand::ToolContracts);
    } else {
        app.messages_state
            .toasts
            .info("tool-contracts: not connected to a core client");
    }
}

pub(crate) fn dispatch_lsp_status(app: &mut App) {
    app.ui_state.command_mode = false;
    app.enqueue_tui_command(TuiCommand::LspStatusDetailRequested);
}

pub(crate) fn dispatch_advisor_status(app: &mut App, argument: &str) {
    app.ui_state.command_mode = false;
    // The bare form opens the advisor-target picker in the frontend; every
    // other form is a daemon effect, and each names its own form.
    let (form, rest) = crate::command_route::split_form("advisor", argument);
    match form {
        "" => {
            app.dispatch_frontend_action(
                codegg_core::frontend_action::FrontendAction::OpenAdvisorPicker,
                "",
            );
        }
        "on" | "off" | "status" => dispatch_advisor_effect(app, form, ""),
        "model" => dispatch_advisor_effect(app, form, rest),
        _ => {
            app.show_short_or_info(
                crate::components::dialogs::info::InfoType::Usage,
                vec!["Usage: /advisor [on|off|model <provider/model>|status]".to_string()],
            );
        }
    }
}

/// Write the advisor's model for this checkout, along the same path the
/// typed `/advisor model` form takes, so the daemon sees one shape.
pub(crate) fn dispatch_advisor_model(app: &mut App, model: &str) {
    app.ui_state.command_mode = false;
    dispatch_advisor_effect(app, "model", model);
}

/// Send one advisor form to the daemon and render the answer; the scope is
/// the session's own binding, so the daemon resolves the checkout.
fn dispatch_advisor_effect(app: &mut App, form: &str, argument: &str) {
    let Some(client) = app.core_client.clone() else {
        app.messages_state
            .toasts
            .error("advisor: not connected to a core client");
        return;
    };
    let scope = crate::command_route::scope_for(app);
    let tx = app.tui_cmd_tx.clone();
    let form = form.to_string();
    let argument = argument.to_owned();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "advisor_status",
        async move {
            let (message, is_error) = match crate::command_route::send_command(
                &client, scope, "advisor", &form, &argument,
            )
            .await
            {
                Ok(codegg::protocol::core::CoreResponse::CommandExecute { result }) => {
                    let is_error = !matches!(
                        result.status,
                        codegg::protocol::core::CommandOutcomeStatusDto::Completed
                    );
                    let message = if result.lines.is_empty() {
                        result.summary
                    } else {
                        result.lines.join(" · ")
                    };
                    (message, is_error)
                }
                Ok(codegg::protocol::core::CoreResponse::Error { code, message }) => {
                    (format!("{code}: {message}"), true)
                }
                Ok(response) => (format!("advisor: unexpected response: {response:?}"), true),
                Err(error) => (format!("advisor: {error}"), true),
            };
            Some(TuiCommand::AdvisorStatusLoaded { message, is_error })
        },
    );
}

pub(crate) fn apply_advisor_status(app: &mut App, message: String, is_error: bool) {
    if is_error {
        app.messages_state.toasts.error(&message);
    } else {
        app.show_short_or_info(
            crate::components::dialogs::info::InfoType::Context,
            message.split('\n').map(str::to_string).collect(),
        );
    }
}
pub(crate) fn dispatch_nodes(app: &mut App) {
    // A read-only operator read of the remote
    // nodes' host telemetry. It never touches the queue and
    // never creates a job.
    app.ui_state.command_mode = false;
    app.enqueue_tui_command(TuiCommand::NodeTelemetryRequested);
}

pub(crate) fn dispatch_tool_backends(app: &mut App) {
    // Built synchronously from resolved config: the App holds no live
    // `ToolRegistry`, so connectivity is unavailable here (`/mcps`).
    // never consult the deprecated search-backend process-global slots.
    let config = codegg::config::schema::Config::load_or_default();
    let search_cfg = config.search.clone().unwrap_or_default();
    let mcp_server_names: Option<Vec<String>> = None;
    let report = codegg::tool::backend::build_report(
        &search_cfg,
        config.tool_backends.as_ref(),
        mcp_server_names.as_deref(),
        Some(&codegg::tool::integrated_config::resolve_integrated_config(
            &config,
        )),
    );
    let rendered = report.render();
    app.show_short_or_info(
        crate::components::dialogs::info::InfoType::DoctorReport,
        rendered.split('\n').map(str::to_string).collect(),
    );
}

#[cfg(test)]
mod tool_contract_projection_tests {
    use super::{dispatch_doctor, handle_tool_contracts};
    use crate::app::App;
    use crate::components::dialogs::info::InfoDialog;
    use codegg::protocol::projection::dto::ToolContractProjection;
    use codegg::protocol::projection::replay::{
        ProjectionStreamDescriptor, ProjectionStreamId, ProjectionStreamKind,
        ProjectionSubscriptionId,
    };
    use codegg::protocol::projection::snapshot::SessionProjectionSnapshot;

    fn published_contract(
        name: &str,
        caller_policy: &str,
        effect_class: &str,
        idempotency: &str,
    ) -> ToolContractProjection {
        ToolContractProjection {
            name: name.to_string(),
            caller_policy: caller_policy.to_string(),
            effect_class: effect_class.to_string(),
            idempotency: idempotency.to_string(),
            implementation_id: format!("builtin.{name}"),
        }
    }

    fn app_with_published_contracts(contracts: Vec<ToolContractProjection>) -> App {
        let mut app = App::new_for_testing("/tmp".into());
        let mut snapshot = SessionProjectionSnapshot::empty("sess", "proj", "ws");
        snapshot.set_tool_contracts(contracts);
        app.projection_client.controller_mut().install_subscription(
            ProjectionSubscriptionId::new("sub-1"),
            ProjectionStreamDescriptor {
                stream_id: ProjectionStreamId::new("stream-1").expect("a valid stream id"),
                kind: ProjectionStreamKind::Session,
                project_id: "proj".into(),
                workspace_id: Some("ws".into()),
                session_id: Some("sess".into()),
                projection_version: 1,
                retention_floor_seq: 0,
                high_water_seq: 0,
                latest_checkpoint_seq: None,
            },
            snapshot,
        );
        app
    }

    fn dialog_text(app: &mut App) -> String {
        app.focus_manager
            .dialog_mut_any::<InfoDialog>()
            .expect("the contracts opened an info dialog")
            .content_lines()
            .join("\n")
    }

    #[test]
    fn tool_contracts_render_the_published_contracts() {
        let mut app = app_with_published_contracts(vec![
            published_contract("glob", "program-only", "ReadOnly", "Idempotent"),
            published_contract("bash", "direct", "Mutating", "NonIdempotent"),
        ]);

        handle_tool_contracts(&mut app);

        let text = dialog_text(&mut app);
        assert!(
            text.contains("Tool contracts (2 tools):"),
            "the count is the published collection's: {text}"
        );
        let bash_row = text
            .lines()
            .find(|line| line.contains("bash"))
            .expect("a row for bash");
        assert!(
            bash_row.contains("caller=direct"),
            "the row carries it: {bash_row}"
        );
        let glob_row = text
            .lines()
            .find(|line| line.contains("glob"))
            .expect("a row for glob");
        assert!(
            glob_row.contains("caller=program-only"),
            "the row carries it: {glob_row}"
        );
    }

    #[test]
    fn tool_contracts_say_so_when_no_daemon_is_attached() {
        let mut app = App::new_for_testing("/tmp".into());

        handle_tool_contracts(&mut app);

        let text = app
            .messages_state
            .toasts
            .iter()
            .map(|toast| toast.message.clone())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            text.contains("daemon's tool contracts are unavailable"),
            "an unattached projection is named, not faked: {text}"
        );
    }

    #[test]
    fn doctor_dispatch_reports_a_failed_command_send() {
        let mut app = App::new_for_testing("/tmp".into());
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        drop(rx);
        app.tui_cmd_tx = Some(tx);

        dispatch_doctor(&mut app);

        assert!(
            app.messages_state.toasts.iter().any(
                |toast| toast.message.contains("doctor:") && toast.message.contains("not sent")
            ),
            "a failed command-channel send must be visible to the user"
        );
    }

    #[test]
    fn doctor_path_does_not_bootstrap_the_search_backend() {
        let source = include_str!("diagnostics.rs");
        let forbidden_call = concat!("bootstrap_search_", "backend(");
        assert!(
            !source.contains(forbidden_call),
            "doctor reports the configured backend without starting it"
        );
    }
}
