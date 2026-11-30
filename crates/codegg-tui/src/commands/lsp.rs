//! The LSP command surface: server control, diagnostics, repair/review workflows and the semantic cache.

use crate::app::App;
use crate::app::TuiCommand;
use crate::components::dialogs::info::InfoType;
use egglsp::render_workflow_display;
use egglsp::LspWorkflowInvocation;
use egglsp::LspWorkflowRecipe;

/// Preserve the shared unavailable message at each existing LSP decision point.
pub(crate) fn show_lsp_unavailable(app: &mut App) {
    app.messages_state.toasts.info("LSP not available");
}

/// Open an LSP report in the persistent info dialog.
///
/// A usage line is a Usage dialog; anything else is the report itself. The
/// notification-surface milestone moved this class of output out of the toast
/// queue, and the LSP suite asserts the dialog rather than a toast.
fn show_lsp_result(app: &mut App, text: &str) {
    let info_type = if text.starts_with("Usage:") {
        InfoType::Usage
    } else {
        InfoType::Context
    };
    app.show_short_or_info(info_type, text.split('\n').map(str::to_string).collect());
}

/// Serve `/lsp <form> [args]`.
///
/// The form is resolved against the catalog's declared paths, so this is a
/// lookup and not a guess: a word the catalog does not publish falls through to
/// the form list instead of reaching a handler. The handlers below keep the
/// behaviour each retired LSP row had.
pub(crate) fn dispatch_lsp(app: &mut App, tail: &str) {
    let (form, rest) = crate::command_route::split_form("lsp", tail);
    match form {
        "status" => crate::commands::diagnostics::dispatch_lsp_status(app),
        "servers" => dispatch_lsp_servers(app),
        "capabilities" => dispatch_lsp_capabilities(app, rest),
        "errors" => dispatch_lsp_errors(app, rest),
        "root" => dispatch_lsp_root(app, rest),
        "restart" => dispatch_lsp_restart(app, rest),
        "stop" => dispatch_lsp_stop(app, rest),
        "cache status" => dispatch_lsp_cache_status(app),
        "cache clear" => dispatch_lsp_cache_clear(app, rest),
        "context diagnostics" => dispatch_lsp_context_diagnostics(app, rest),
        "repair local" => dispatch_lsp_repair_local(app, rest),
        "review file" => dispatch_lsp_review_file(app, rest),
        "impact" => dispatch_lsp_impact(app, rest),
        "repair test" => dispatch_lsp_test_repair(app, rest),
        "interface" => dispatch_lsp_interface(app, rest),
        "repair cross" => dispatch_lsp_cross_repair(app, rest),
        "call-neighbors" => dispatch_lsp_call_neighbors(app, rest),
        _ => dispatch_lsp_forms(app),
    }
}

fn dispatch_lsp_forms(app: &mut App) {
    app.ui_state.command_mode = false;
    show_lsp_result(
        app,
        concat!(
            "Usage: /lsp <form> [args]\nforms: status, servers, capabilities, errors, root, restart, stop, ",
            "cache status, cache clear, context diagnostics, repair local, repair test, repair cross, ",
            "review file, impact, interface, call-neighbors"
        ),
    );
}

pub(crate) fn dispatch_lsp_servers(app: &mut App) {
    app.ui_state.command_mode = false;
    app.enqueue_tui_command(TuiCommand::LspServersRequested);
}

pub(crate) fn dispatch_lsp_capabilities(app: &mut App, argument: &str) {
    app.ui_state.command_mode = false;
    let key = argument;
    if key.is_empty() {
        show_lsp_result(
            app,
            "Usage: /lsp capabilities <server-key>\nUse /lsp servers to see available keys.",
        );
    } else {
        app.enqueue_tui_command(TuiCommand::LspCapabilitiesRequested {
            server_id: key.to_string(),
        });
    }
}

pub(crate) fn dispatch_lsp_errors(app: &mut App, argument: &str) {
    app.ui_state.command_mode = false;
    let key = argument;
    if key.is_empty() {
        show_lsp_result(
            app,
            "Usage: /lsp errors <server-key>\nUse /lsp servers to see available keys.",
        );
    } else {
        app.enqueue_tui_command(TuiCommand::LspErrorsRequested {
            server_id: key.to_string(),
        });
    }
}

pub(crate) fn dispatch_lsp_root(app: &mut App, argument: &str) {
    app.ui_state.command_mode = false;
    let path_arg = argument;
    if path_arg.is_empty() {
        show_lsp_result(app, "Usage: /lsp root <file-path>");
    } else if app.core_client.is_some() {
        app.enqueue_tui_command(TuiCommand::LspWorkflowRequested {
            form: "root",
            argument: path_arg.to_string(),
        });
    } else if let Some(ref lsp_tool) = app.lsp_tool {
        let text = lsp_tool.lsp_root_diagnose(path_arg);
        show_lsp_result(app, &text);
    } else {
        show_lsp_unavailable(app);
    }
}

pub(crate) fn dispatch_lsp_context_diagnostics(app: &mut App, argument: &str) {
    app.ui_state.command_mode = false;
    let path_arg = argument;
    if path_arg.is_empty() {
        show_lsp_result(app, "Usage: /lsp context diagnostics <file-path>");
    } else if app.core_client.is_some() {
        app.enqueue_tui_command(TuiCommand::LspWorkflowRequested {
            form: "context diagnostics",
            argument: path_arg.to_string(),
        });
    } else if let Some(ref lsp_tool) = app.lsp_tool {
        let text = tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(lsp_tool.lsp_context_diagnostics(path_arg))
        });
        show_lsp_result(app, &text);
    } else {
        show_lsp_unavailable(app);
    }
}

pub(crate) fn dispatch_lsp_repair_local(app: &mut App, argument: &str) {
    app.ui_state.command_mode = false;
    let arg = argument;
    if arg.is_empty() {
        show_lsp_result(app, "Usage: /lsp repair local <path[:line]>");
    } else if app.core_client.is_some() {
        app.enqueue_tui_command(TuiCommand::LspWorkflowRequested {
            form: "repair local",
            argument: arg.to_string(),
        });
    } else if let Some(ref lsp_tool) = app.lsp_tool {
        let (path, line, col) = parse_path_line_col(arg);
        let invocation = LspWorkflowInvocation {
            recipe: LspWorkflowRecipe::RepairLocal,
            primary_path: Some(path),
            line,
            column: col,
            ..Default::default()
        };
        match tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(lsp_tool.run_lsp_workflow(&invocation))
        }) {
            Ok(display) => {
                let text = render_workflow_display(&display);
                show_lsp_result(app, &text);
            }
            Err(e) => show_lsp_result(app, &e),
        }
    } else {
        show_lsp_unavailable(app);
    }
}

pub(crate) fn dispatch_lsp_review_file(app: &mut App, argument: &str) {
    app.ui_state.command_mode = false;
    let arg = argument;
    if arg.is_empty() {
        show_lsp_result(app, "Usage: /lsp review file <path>");
    } else if app.core_client.is_some() {
        app.enqueue_tui_command(TuiCommand::LspWorkflowRequested {
            form: "review file",
            argument: arg.to_string(),
        });
    } else if let Some(ref lsp_tool) = app.lsp_tool {
        let invocation = LspWorkflowInvocation {
            recipe: LspWorkflowRecipe::ReviewFile,
            primary_path: Some(arg.to_string()),
            ..Default::default()
        };
        match tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(lsp_tool.run_lsp_workflow(&invocation))
        }) {
            Ok(display) => {
                let text = render_workflow_display(&display);
                show_lsp_result(app, &text);
            }
            Err(e) => show_lsp_result(app, &e),
        }
    } else {
        show_lsp_unavailable(app);
    }
}

pub(crate) fn dispatch_lsp_impact(app: &mut App, argument: &str) {
    app.ui_state.command_mode = false;
    let arg = argument;
    if arg.is_empty() {
        show_lsp_result(app, "Usage: /lsp impact <path:line:col>");
    } else if app.core_client.is_some() {
        app.enqueue_tui_command(TuiCommand::LspWorkflowRequested {
            form: "impact",
            argument: arg.to_string(),
        });
    } else if let Some(ref lsp_tool) = app.lsp_tool {
        let (path, line, col) = parse_path_line_col(arg);
        let invocation = LspWorkflowInvocation {
            recipe: LspWorkflowRecipe::ImpactAnalysis,
            primary_path: Some(path),
            line,
            column: col,
            ..Default::default()
        };
        match tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(lsp_tool.run_lsp_workflow(&invocation))
        }) {
            Ok(display) => {
                let text = render_workflow_display(&display);
                show_lsp_result(app, &text);
            }
            Err(e) => show_lsp_result(app, &e),
        }
    } else {
        show_lsp_unavailable(app);
    }
}

pub(crate) fn dispatch_lsp_test_repair(app: &mut App, argument: &str) {
    app.ui_state.command_mode = false;
    let arg = argument;
    if arg.is_empty() {
        show_lsp_result(app, "Usage: /lsp repair test <test-file> [failure-text]");
    } else if app.core_client.is_some() {
        app.enqueue_tui_command(TuiCommand::LspWorkflowRequested {
            form: "repair test",
            argument: arg.to_string(),
        });
    } else if let Some(ref lsp_tool) = app.lsp_tool {
        let parts: Vec<&str> = arg.splitn(2, ' ').collect();
        let test_file = parts[0].to_string();
        let failure_text = parts.get(1).map(|s| s.to_string());
        let invocation = LspWorkflowInvocation {
            recipe: LspWorkflowRecipe::TestFailureRepair,
            primary_path: Some(test_file),
            failure_text,
            ..Default::default()
        };
        match tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(lsp_tool.run_lsp_workflow(&invocation))
        }) {
            Ok(display) => {
                let text = render_workflow_display(&display);
                show_lsp_result(app, &text);
            }
            Err(e) => show_lsp_result(app, &e),
        }
    } else {
        show_lsp_unavailable(app);
    }
}

pub(crate) fn dispatch_lsp_interface(app: &mut App, argument: &str) {
    app.ui_state.command_mode = false;
    let arg = argument;
    if arg.is_empty() {
        show_lsp_result(app, "Usage: /lsp interface <path[:symbol]>");
    } else if app.core_client.is_some() {
        app.enqueue_tui_command(TuiCommand::LspWorkflowRequested {
            form: "interface",
            argument: arg.to_string(),
        });
    } else if let Some(ref lsp_tool) = app.lsp_tool {
        let parts: Vec<&str> = arg.splitn(2, ':').collect();
        let path = parts[0].to_string();
        let symbol = parts.get(1).map(|s| s.to_string());
        let invocation = LspWorkflowInvocation {
            recipe: LspWorkflowRecipe::InterfaceBoundary,
            primary_path: Some(path),
            symbol,
            ..Default::default()
        };
        match tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(lsp_tool.run_lsp_workflow(&invocation))
        }) {
            Ok(display) => {
                let text = render_workflow_display(&display);
                show_lsp_result(app, &text);
            }
            Err(e) => show_lsp_result(app, &e),
        }
    } else {
        show_lsp_unavailable(app);
    }
}

pub(crate) fn dispatch_lsp_cross_repair(app: &mut App, argument: &str) {
    app.ui_state.command_mode = false;
    let arg = argument;
    if arg.is_empty() {
        show_lsp_result(app, "Usage: /lsp repair cross <primary> [related...]");
    } else if app.core_client.is_some() {
        app.enqueue_tui_command(TuiCommand::LspWorkflowRequested {
            form: "repair cross",
            argument: arg.to_string(),
        });
    } else if let Some(ref lsp_tool) = app.lsp_tool {
        let parts: Vec<&str> = arg.split_whitespace().collect();
        let primary = parts[0].to_string();
        let related_files: Vec<String> = parts[1..].iter().map(|s| s.to_string()).collect();
        let invocation = LspWorkflowInvocation {
            recipe: LspWorkflowRecipe::CrossFileRepair,
            primary_path: Some(primary),
            related_files,
            ..Default::default()
        };
        match tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(lsp_tool.run_lsp_workflow(&invocation))
        }) {
            Ok(display) => {
                let text = render_workflow_display(&display);
                show_lsp_result(app, &text);
            }
            Err(e) => show_lsp_result(app, &e),
        }
    } else {
        show_lsp_unavailable(app);
    }
}

pub(crate) fn dispatch_lsp_call_neighbors(app: &mut App, argument: &str) {
    app.ui_state.command_mode = false;
    let arg = argument;
    if arg.is_empty() {
        show_lsp_result(
            app,
            "Usage: /lsp call-neighbors <path:line:col> [incoming|outgoing|both]",
        );
    } else if app.core_client.is_some() {
        app.enqueue_tui_command(TuiCommand::LspWorkflowRequested {
            form: "call-neighbors",
            argument: arg.to_string(),
        });
    } else if let Some(ref lsp_tool) = app.lsp_tool {
        let parts: Vec<&str> = arg.splitn(2, ' ').collect();
        let (path, line, col) = parse_path_line_col(parts[0]);
        let direction = match parts.get(1).copied() {
            Some("incoming") => Some(egglsp::context::HierarchyDirection::Incoming),
            Some("outgoing") => Some(egglsp::context::HierarchyDirection::Outgoing),
            Some("both") => Some(egglsp::context::HierarchyDirection::Both),
            _ => None,
        };
        let invocation = LspWorkflowInvocation {
            recipe: LspWorkflowRecipe::CallNeighborhood,
            primary_path: Some(path),
            line,
            column: col,
            direction,
            ..Default::default()
        };
        match tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(lsp_tool.run_lsp_workflow(&invocation))
        }) {
            Ok(display) => {
                let text = render_workflow_display(&display);
                show_lsp_result(app, &text);
            }
            Err(e) => show_lsp_result(app, &e),
        }
    } else {
        show_lsp_unavailable(app);
    }
}

pub(crate) fn dispatch_lsp_restart(app: &mut App, argument: &str) {
    app.ui_state.command_mode = false;
    let key = argument;
    if key.is_empty() {
        show_lsp_result(
            app,
            "Usage: /lsp restart <server-key>\nUse /lsp servers to see available keys.",
        );
    } else {
        app.enqueue_tui_command(TuiCommand::LspRestartRequested {
            server_id: key.to_string(),
        });
    }
}

pub(crate) fn dispatch_lsp_stop(app: &mut App, argument: &str) {
    app.ui_state.command_mode = false;
    let arg = argument;
    if app.core_client.is_some() {
        if arg.trim().is_empty() || arg.trim() == "--all" {
            show_lsp_result(
                app,
                "Usage: /lsp stop <server-key> (select one server from /lsp servers)",
            );
        } else {
            app.enqueue_tui_command(TuiCommand::LspControlRequested {
                form: "stop",
                argument: arg.trim().to_string(),
            });
        }
    } else if let Some(ref lsp_tool) = app.lsp_tool {
        let key_opt = if arg.is_empty() || arg == "--all" {
            None
        } else {
            Some(arg)
        };
        let result = tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(lsp_tool.lsp_stop_server(key_opt))
        });
        show_lsp_result(app, &result);
    } else {
        show_lsp_unavailable(app);
    }
}

pub(crate) fn dispatch_lsp_cache_status(app: &mut App) {
    app.ui_state.command_mode = false;
    if app.core_client.is_some() {
        app.enqueue_tui_command(TuiCommand::LspControlRequested {
            form: "cache status",
            argument: String::new(),
        });
    } else if let Some(ref lsp_tool) = app.lsp_tool {
        let text = lsp_tool.lsp_cache_status();
        show_lsp_result(app, &text);
    } else {
        show_lsp_unavailable(app);
    }
}

pub(crate) fn dispatch_lsp_cache_clear(app: &mut App, argument: &str) {
    app.ui_state.command_mode = false;
    let arg = argument;
    if app.core_client.is_some() {
        if !arg.trim().is_empty() && arg.trim() != "--all" {
            show_lsp_result(app, "Cache clear is scoped to the active session workspace; no root argument is accepted",);
        } else {
            app.enqueue_tui_command(TuiCommand::LspControlRequested {
                form: "cache clear",
                argument: String::new(),
            });
        }
    } else if let Some(ref lsp_tool) = app.lsp_tool {
        if arg.is_empty() || arg == "--all" {
            let count = lsp_tool.clear_semantic_cache();
            show_lsp_result(app, &format!("Cleared {count} cached entries"));
        } else {
            let root = std::path::PathBuf::from(arg);
            let count = lsp_tool.clear_semantic_cache_for_root(&root);
            show_lsp_result(
                app,
                &format!(
                    "Cleared {count} cached entries for root: {}",
                    root.display()
                ),
            );
        }
    } else {
        show_lsp_unavailable(app);
    }
}

/// Split `<path>[:line[:col]]` from an LSP command argument.
fn parse_path_line_col(s: &str) -> (String, Option<u32>, Option<u32>) {
    let parts: Vec<&str> = s.splitn(3, ':').collect();
    let path = parts[0].to_string();
    let line = parts.get(1).and_then(|l| l.parse::<u32>().ok());
    let col = parts.get(2).and_then(|c| c.parse::<u32>().ok());
    (path, line, col)
}
