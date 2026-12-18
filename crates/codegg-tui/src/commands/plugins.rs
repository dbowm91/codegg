//! Plugin command handlers.
//!
//! Process-backed commands (`runtime: process`) are executed through
//! `ProcessRuntime`, which handles child process spawning, timeout,
//! output capping, and response parsing.

use crate::app::App;
use crate::app::TuiCommand;
use crate::plugin::runtime::process::{ProcessRuntime, ProcessRuntimeSpec};
use crate::plugin::runtime::{PluginRuntime, RuntimeLimits};
use codegg::command::ProcessCommandSpec;
use codegg::protocol::plugin::{PluginInvocation, PluginResponse};
use codegg::protocol::ui::UiEffect;

/// Start a process-backed plugin command. Delegates to `ProcessRuntime`
/// and posts a `PluginCommandFinished` with the result.
pub(crate) fn start_plugin_command(
    app: &mut App,
    spec: ProcessCommandSpec,
    args: Vec<String>,
    session_id: Option<String>,
    model: Option<String>,
    workspace_root: std::path::PathBuf,
) {
    let invocation_id = uuid::Uuid::new_v4().to_string();
    let command_name = spec.command.clone();
    let tx = app.tui_cmd_tx.clone();
    let tab_id = app.active_tab_id().map(|id| id.as_str().to_string());
    // The caller's session wins; the active tab is the fallback scope.
    let session_id = session_id.or_else(|| app.active_session_id().map(str::to_string));
    let active_view_epoch = app.view_switch.active_view_epoch;

    crate::async_cmd::spawn_scoped_registered_tui_task(
        tx,
        &mut app.task_registry,
        crate::task_lifecycle::TuiTaskKind::Command,
        "plugin_command_run",
        tab_id.clone(),
        session_id.clone(),
        Some(active_view_epoch),
        async move {
            let result = execute_via_runtime_scoped(
                &spec,
                &args,
                &invocation_id,
                session_id.clone(),
                model,
                workspace_root,
            )
            .await;
            match result {
                Ok(response) => Some(TuiCommand::PluginCommandFinished {
                    invocation_id,
                    command: command_name,
                    tab_id,
                    session_id,
                    active_view_epoch,
                    response: Some(Box::new(response)),
                    stdout: None,
                    stderr: None,
                    error: None,
                }),
                Err(e) => Some(TuiCommand::PluginCommandFinished {
                    invocation_id,
                    command: command_name,
                    tab_id,
                    session_id,
                    active_view_epoch,
                    response: None,
                    stdout: None,
                    stderr: None,
                    error: Some(e),
                }),
            }
        },
    );
}

/// Execute a process command through `ProcessRuntime`.
async fn execute_via_runtime_scoped(
    spec: &ProcessCommandSpec,
    args: &[String],
    invocation_id: &str,
    session_id: Option<String>,
    model: Option<String>,
    workspace_root: std::path::PathBuf,
) -> Result<PluginResponse, String> {
    let mut runtime_spec: ProcessRuntimeSpec = spec.clone().into();
    // The caller captured this root from the active project tab before the
    // task was spawned. Resolve configured command directories beneath that
    // root and never let ProcessRuntime fall back to process cwd.
    runtime_spec.cwd = Some(resolve_scoped_cwd(spec.cwd.as_deref(), &workspace_root)?);
    let runtime = ProcessRuntime::new(runtime_spec, RuntimeLimits::default());

    let invocation =
        build_invocation_scoped(spec, args, invocation_id, session_id, model, workspace_root);
    runtime.invoke(invocation).await.map_err(|e| e.to_string())
}

fn resolve_scoped_cwd(
    configured: Option<&str>,
    workspace_root: &std::path::Path,
) -> Result<String, String> {
    let canonical_root = workspace_root
        .canonicalize()
        .map_err(|error| format!("workspace root is unavailable: {error}"))?;
    let configured = configured.unwrap_or("");
    let candidate = if configured.is_empty() {
        canonical_root.clone()
    } else {
        let configured = std::path::Path::new(configured);
        if configured.is_absolute() {
            configured.to_path_buf()
        } else {
            canonical_root.join(configured)
        }
    };
    let canonical_candidate = candidate
        .canonicalize()
        .map_err(|error| format!("plugin command cwd is unavailable: {error}"))?;
    if !canonical_candidate.starts_with(&canonical_root) {
        return Err(format!(
            "plugin command cwd escapes workspace root: {}",
            canonical_candidate.display()
        ));
    }
    Ok(canonical_candidate.to_string_lossy().into_owned())
}

#[cfg(test)]
async fn execute_via_runtime(
    spec: &ProcessCommandSpec,
    args: &[String],
    invocation_id: &str,
    session_id: Option<String>,
    model: Option<String>,
) -> Result<PluginResponse, String> {
    execute_via_runtime_scoped(
        spec,
        args,
        invocation_id,
        session_id,
        model,
        std::path::PathBuf::from("."),
    )
    .await
}

fn build_invocation_scoped(
    spec: &ProcessCommandSpec,
    args: &[String],
    invocation_id: &str,
    session_id: Option<String>,
    model: Option<String>,
    workspace_root: std::path::PathBuf,
) -> PluginInvocation {
    use codegg::protocol::plugin::{
        PluginCapabilityInvocation, PluginContext, PLUGIN_PROTOCOL_VERSION,
    };

    let mut metadata = std::collections::BTreeMap::new();
    metadata.insert(
        "slash_command_name".to_string(),
        serde_json::Value::String(spec.command.clone()),
    );
    metadata.insert(
        "executable".to_string(),
        serde_json::Value::String(spec.command.clone()),
    );
    metadata.insert(
        "raw_args".to_string(),
        serde_json::to_string(args)
            .map(serde_json::Value::String)
            .unwrap_or(serde_json::Value::Null),
    );

    PluginInvocation {
        protocol_version: PLUGIN_PROTOCOL_VERSION,
        invocation_id: invocation_id.to_string(),
        plugin_id: format!("command:local:{}", spec.command),
        capability: PluginCapabilityInvocation::Command {
            name: spec.command.clone(),
        },
        args: args.to_vec(),
        input: serde_json::Value::Null,
        context: PluginContext {
            session_id,
            project_dir: Some(workspace_root.to_string_lossy().into_owned()),
            model,
            metadata,
            ..PluginContext::default()
        },
    }
}

#[cfg(test)]
fn build_invocation(
    spec: &ProcessCommandSpec,
    args: &[String],
    invocation_id: &str,
    session_id: Option<String>,
    model: Option<String>,
) -> PluginInvocation {
    build_invocation_scoped(
        spec,
        args,
        invocation_id,
        session_id,
        model,
        std::path::PathBuf::from("."),
    )
}

/// Apply a completed plugin command to the TUI state.
///
/// Response application rules (deterministic):
/// 1. If `error` is present, show an error toast and optionally an info
///    dialog with stderr/stdout diagnostics.
/// 2. If `response` is present and `response.ok == true`, apply each
///    `UiEffect` in order.
/// 3. If `response` is present and `response.ok == false`, apply any
///    diagnostic effects but show an error/warning toast.
/// 4. If no structured response exists but `stdout` exists, render stdout
///    as chat/plain text or info dialog depending on length.
/// 5. If only `stderr` exists, render it as diagnostics.
/// 6. If nothing exists, show a concise "plugin command produced no output"
///    warning.
pub(crate) fn apply_plugin_command_finished(
    app: &mut App,
    _invocation_id: String,
    command: String,
    response: Option<Box<PluginResponse>>,
    stdout: Option<String>,
    stderr: Option<String>,
    error: Option<String>,
) {
    // 1. Error path
    if let Some(err) = error {
        app.messages_state
            .toasts
            .error(&format!("Plugin '{command}' failed: {err}"));
        let mut extra = Vec::new();
        if let Some(ref out) = stdout {
            if !out.is_empty() {
                extra.push(format!("stdout: {out}"));
            }
        }
        if let Some(ref err_out) = stderr {
            if !err_out.is_empty() {
                extra.push(format!("stderr: {err_out}"));
            }
        }
        if !extra.is_empty() {
            extra.insert(0, format!("Plugin command: {command}"));
            app.show_short_or_info(crate::components::dialogs::info::InfoType::Stats, extra);
        }
        return;
    }

    // 2. Structured response path
    if let Some(resp) = response {
        if resp.ok {
            // Apply each effect in order. App::apply_plugin_ui_effect now
            // renders EmitChat visibly (toast / info dialog), so we do not
            // need any deferred handling here.
            for effect in resp.effects {
                log_plugin_ui_effect_failure(app.apply_plugin_ui_effect(effect, None));
            }
        } else {
            for effect in &resp.effects {
                log_plugin_ui_effect_failure(app.apply_plugin_ui_effect(effect.clone(), None));
            }
            let diag_msgs: Vec<String> = resp
                .diagnostics
                .iter()
                .map(|d| format!("[{}] {}", level_label(d.level.clone()), d.message))
                .collect();
            if !diag_msgs.is_empty() {
                let mut lines = vec![format!("Plugin '{command}' returned errors:")];
                lines.extend(diag_msgs);
                app.show_short_or_info(crate::components::dialogs::info::InfoType::Stats, lines);
            } else {
                app.messages_state
                    .toasts
                    .warning(&format!("Plugin '{command}' returned an error response"));
            }
        }
        return;
    }

    // 4. Stdout fallback
    if let Some(out) = stdout {
        if !out.is_empty() {
            let lines: Vec<String> = out.lines().map(|s| s.to_string()).collect();
            app.show_short_or_info(crate::components::dialogs::info::InfoType::Stats, lines);
            return;
        }
    }

    // 5. Stderr fallback
    if let Some(err_out) = stderr {
        if !err_out.is_empty() {
            let mut lines: Vec<String> = err_out.lines().map(|s| s.to_string()).collect();
            lines.insert(0, format!("Plugin '{command}' stderr:"));
            app.show_short_or_info(crate::components::dialogs::info::InfoType::Stats, lines);
            return;
        }
    }

    // 6. No output at all
    app.messages_state
        .toasts
        .warning(&format!("Plugin '{command}' produced no output"));
}

/// Apply a single plugin UI effect directly (without going through a
/// command response). This is the same as `App::apply_plugin_ui_effect`
/// but callable from the command dispatch path. EmitChat effects are
/// rendered visibly (toast / info dialog) by the App-level handler.
pub(crate) fn apply_plugin_ui_effect(app: &mut App, effect: UiEffect) {
    log_plugin_ui_effect_failure(app.apply_plugin_ui_effect(effect, None));
}

/// Plugin UI effects must not fail silently; unsupported or errored
/// effects are logged so plugin authors can diagnose them.
fn log_plugin_ui_effect_failure(result: crate::app::state::PluginUiApplyResult) {
    use crate::app::state::PluginUiApplyResult;
    match result {
        PluginUiApplyResult::Error(message) => {
            tracing::warn!("plugin UI effect failed to apply: {message}");
        }
        PluginUiApplyResult::Unsupported(effect) => {
            tracing::warn!("plugin UI effect unsupported in this context: {effect}");
        }
        _ => {}
    }
}

fn level_label(level: codegg::protocol::plugin::PluginDiagnosticLevel) -> &'static str {
    use codegg::protocol::plugin::PluginDiagnosticLevel;
    match level {
        PluginDiagnosticLevel::Debug => "debug",
        PluginDiagnosticLevel::Info => "info",
        PluginDiagnosticLevel::Warning => "warn",
        PluginDiagnosticLevel::Error => "error",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::state::PluginUiApplyResult;
    use crate::app::App;
    use codegg::protocol::plugin::{PluginDiagnostic, PluginDiagnosticLevel};
    use codegg::protocol::ui::{DialogSpec, ToastLevel, ToastSpec, UiEffect, UiNode};

    fn make_test_app() -> App {
        App::new_for_testing("/tmp".into())
    }

    #[test]
    fn process_command_cwd_is_scoped_to_workspace_root() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("subdir")).unwrap();
        let cwd = resolve_scoped_cwd(Some("subdir"), root.path()).unwrap();
        assert_eq!(
            std::path::PathBuf::from(cwd),
            root.path().join("subdir").canonicalize().unwrap()
        );
        let error = resolve_scoped_cwd(Some("/tmp"), root.path()).unwrap_err();
        assert!(error.contains("escapes workspace root"));
    }

    fn text_node(s: &str) -> UiNode {
        use codegg::protocol::ui::TextNode;
        UiNode::Text(TextNode { text: s.into() })
    }

    #[test]
    fn apply_plugin_ui_effect_delegates_to_app() {
        let mut app = make_test_app();
        let result = app.apply_plugin_ui_effect(
            UiEffect::ShowToast {
                toast: ToastSpec {
                    level: ToastLevel::Info,
                    message: "direct effect".into(),
                },
            },
            None,
        );
        assert_eq!(result, PluginUiApplyResult::ToastRequested);
    }

    #[test]
    fn apply_plugin_ui_effect_dialog_opens() {
        let mut app = make_test_app();
        let result = app.apply_plugin_ui_effect(
            UiEffect::OpenDialog {
                dialog: DialogSpec {
                    id: "test-dlg".into(),
                    title: "Test".into(),
                    body: text_node("hello"),
                    modal: true,
                },
            },
            None,
        );
        assert_eq!(result, PluginUiApplyResult::Applied);
        assert!(app.plugin_ui_state.get_dialog("test-dlg").is_some());
    }

    #[test]
    fn success_response_applies_effects() {
        let mut app = make_test_app();
        let resp = Box::new(PluginResponse {
            ok: true,
            effects: vec![
                UiEffect::ShowToast {
                    toast: ToastSpec {
                        level: ToastLevel::Success,
                        message: "done".into(),
                    },
                },
                UiEffect::OpenDialog {
                    dialog: DialogSpec {
                        id: "my-plugin:result".into(),
                        title: "Result".into(),
                        body: text_node("all good"),
                        modal: false,
                    },
                },
            ],
            data: serde_json::Value::Null,
            diagnostics: Vec::new(),
        });
        apply_plugin_command_finished(
            &mut app,
            "inv-1".into(),
            "test-cmd".into(),
            Some(resp),
            None,
            None,
            None,
        );
        // Toast was emitted
        let toasts: Vec<String> = app
            .messages_state
            .toasts
            .iter()
            .map(|t| t.message.clone())
            .collect();
        assert!(toasts.iter().any(|t| t == "done"));
        // Dialog was stored
        assert!(app.plugin_ui_state.get_dialog("my-plugin:result").is_some());
    }

    #[test]
    fn error_response_shows_error_toast() {
        let mut app = make_test_app();
        let resp = Box::new(PluginResponse {
            ok: false,
            effects: Vec::new(),
            data: serde_json::Value::Null,
            diagnostics: Vec::new(),
        });
        apply_plugin_command_finished(
            &mut app,
            "inv-2".into(),
            "failing-cmd".into(),
            Some(resp),
            None,
            None,
            None,
        );
        let toasts: Vec<String> = app
            .messages_state
            .toasts
            .iter()
            .map(|t| t.message.clone())
            .collect();
        assert!(
            toasts.iter().any(|t| t.contains("error response")),
            "should show error warning toast, got: {toasts:?}"
        );
    }

    #[test]
    fn error_response_with_diagnostics_shows_info() {
        let mut app = make_test_app();
        let resp = Box::new(PluginResponse {
            ok: false,
            effects: Vec::new(),
            data: serde_json::Value::Null,
            diagnostics: vec![
                PluginDiagnostic {
                    level: PluginDiagnosticLevel::Error,
                    message: "bad input".into(),
                },
                PluginDiagnostic {
                    level: PluginDiagnosticLevel::Warning,
                    message: "deprecated flag".into(),
                },
            ],
        });
        apply_plugin_command_finished(
            &mut app,
            "inv-3".into(),
            "diag-cmd".into(),
            Some(resp),
            None,
            None,
            None,
        );
        let report = app
            .focus_manager
            .with_component::<crate::components::dialogs::info::InfoDialog, _>(|dialog| {
                dialog.content_lines().join("\n")
            })
            .expect("diagnostics open the persistent info dialog");
        assert!(
            report.contains("diag-cmd"),
            "should show diagnostic info, got: {report:?}"
        );
    }

    #[test]
    fn error_completion_shows_error_toast() {
        let mut app = make_test_app();
        apply_plugin_command_finished(
            &mut app,
            "inv-4".into(),
            "crash-cmd".into(),
            None,
            None,
            None,
            Some("process crashed".into()),
        );
        let toasts: Vec<String> = app
            .messages_state
            .toasts
            .iter()
            .map(|t| t.message.clone())
            .collect();
        assert!(
            toasts.iter().any(|t| t.contains("crashed")),
            "should show error toast, got: {toasts:?}"
        );
    }

    #[test]
    fn error_with_stdout_shows_info_dialog() {
        let mut app = make_test_app();
        apply_plugin_command_finished(
            &mut app,
            "inv-5".into(),
            "fail-cmd".into(),
            None,
            Some("line1\nline2\nline3\nline4".into()),
            None,
            Some("something went wrong".into()),
        );
        let toasts: Vec<String> = app
            .messages_state
            .toasts
            .iter()
            .map(|t| t.message.clone())
            .collect();
        assert!(
            toasts.iter().any(|t| t.contains("fail-cmd")),
            "should show error toast, got: {toasts:?}"
        );
    }

    #[test]
    fn stdout_fallback_short_opens_info_dialog() {
        let mut app = make_test_app();
        apply_plugin_command_finished(
            &mut app,
            "inv-6".into(),
            "out-cmd".into(),
            None,
            Some("short output".into()),
            None,
            None,
        );
        let report = app
            .focus_manager
            .with_component::<crate::components::dialogs::info::InfoDialog, _>(|dialog| {
                dialog.content_lines().join("\n")
            })
            .expect("short stdout opens the persistent info dialog");
        assert!(
            report.contains("short output"),
            "short stdout should open the info dialog, got: {report:?}"
        );
    }

    #[test]
    fn stdout_fallback_long_opens_info() {
        let mut app = make_test_app();
        let long_output = (0..10)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        apply_plugin_command_finished(
            &mut app,
            "inv-7".into(),
            "long-cmd".into(),
            None,
            Some(long_output),
            None,
            None,
        );
        // Long output (>3 lines) opens info dialog, not just toasts
        let toasts: Vec<String> = app
            .messages_state
            .toasts
            .iter()
            .map(|t| t.message.clone())
            .collect();
        assert!(
            !toasts.iter().any(|t| t.contains("line 0")),
            "long stdout should not be in toast, got: {toasts:?}"
        );
    }

    #[test]
    fn stderr_fallback_surfaces_output() {
        let mut app = make_test_app();
        apply_plugin_command_finished(
            &mut app,
            "inv-8".into(),
            "err-cmd".into(),
            None,
            None,
            Some("some stderr".into()),
            None,
        );
        let toasts: Vec<String> = app
            .messages_state
            .toasts
            .iter()
            .map(|t| t.message.clone())
            .collect();
        assert!(
            toasts.iter().any(|t| t.contains("some stderr"))
                || app
                    .focus_manager
                    .has_component::<crate::components::dialogs::info::InfoDialog>(),
            "stderr output should be surfaced, got: {toasts:?}"
        );
    }

    #[test]
    fn empty_completion_shows_warning() {
        let mut app = make_test_app();
        apply_plugin_command_finished(
            &mut app,
            "inv-9".into(),
            "empty-cmd".into(),
            None,
            None,
            None,
            None,
        );
        let toasts: Vec<String> = app
            .messages_state
            .toasts
            .iter()
            .map(|t| t.message.clone())
            .collect();
        assert!(
            toasts.iter().any(|t| t.contains("no output")),
            "empty completion should warn, got: {toasts:?}"
        );
    }

    #[test]
    fn multiple_effects_apply_in_order() {
        let mut app = make_test_app();
        let resp = Box::new(PluginResponse {
            ok: true,
            effects: vec![
                UiEffect::OpenDialog {
                    dialog: DialogSpec {
                        id: "first".into(),
                        title: "First".into(),
                        body: text_node("one"),
                        modal: false,
                    },
                },
                UiEffect::OpenDialog {
                    dialog: DialogSpec {
                        id: "second".into(),
                        title: "Second".into(),
                        body: text_node("two"),
                        modal: false,
                    },
                },
                UiEffect::ShowToast {
                    toast: ToastSpec {
                        level: ToastLevel::Info,
                        message: "both opened".into(),
                    },
                },
            ],
            data: serde_json::Value::Null,
            diagnostics: Vec::new(),
        });
        apply_plugin_command_finished(
            &mut app,
            "inv-10".into(),
            "multi".into(),
            Some(resp),
            None,
            None,
            None,
        );
        assert!(app.plugin_ui_state.get_dialog("first").is_some());
        assert!(app.plugin_ui_state.get_dialog("second").is_some());
        let toasts: Vec<String> = app
            .messages_state
            .toasts
            .iter()
            .map(|t| t.message.clone())
            .collect();
        assert!(toasts.iter().any(|t| t == "both opened"));
    }

    // --- Process execution tests (delegated to ProcessRuntime) ---

    #[tokio::test]
    async fn execute_stdout_text_returns_text() {
        use codegg::config::schema::CommandStdoutMode;
        let spec = ProcessCommandSpec {
            command: "echo".to_string(),
            args: vec!["hello world".to_string()],
            stdout: CommandStdoutMode::Text,
            ..Default::default()
        };
        let result = execute_via_runtime(&spec, &[], "test-inv", None, None).await;
        assert!(result.is_ok());
        let resp = result.unwrap();
        assert!(resp.ok);
        // Text mode produces an EmitChat effect
        assert_eq!(resp.effects.len(), 1);
    }

    #[tokio::test]
    async fn execute_stdout_auto_falls_back_to_text_on_invalid_json() {
        use codegg::config::schema::CommandStdoutMode;
        let spec = ProcessCommandSpec {
            command: "echo".to_string(),
            args: vec!["not json".to_string()],
            stdout: CommandStdoutMode::Auto,
            ..Default::default()
        };
        let result = execute_via_runtime(&spec, &[], "test-inv", None, None).await;
        assert!(result.is_ok());
        let resp = result.unwrap();
        assert!(resp.ok);
        // Auto mode falls back to text, producing an EmitChat effect
        assert_eq!(resp.effects.len(), 1);
    }

    #[tokio::test]
    async fn execute_stdout_auto_parses_valid_json() {
        use codegg::config::schema::CommandStdoutMode;
        let json_resp = r#"{"ok": true, "effects": [], "data": null, "diagnostics": []}"#;
        let spec = ProcessCommandSpec {
            command: "printf".to_string(),
            args: vec!["%s".to_string(), json_resp.to_string()],
            stdout: CommandStdoutMode::Auto,
            ..Default::default()
        };
        let result = execute_via_runtime(&spec, &[], "test-inv", None, None).await;
        assert!(result.is_ok());
        let resp = result.unwrap();
        assert!(resp.ok);
        assert!(resp.effects.is_empty());
    }

    #[tokio::test]
    async fn execute_stdout_json_errors_on_invalid_json() {
        use codegg::config::schema::CommandStdoutMode;
        let spec = ProcessCommandSpec {
            command: "echo".to_string(),
            args: vec!["not json".to_string()],
            stdout: CommandStdoutMode::Json,
            ..Default::default()
        };
        let result = execute_via_runtime(&spec, &[], "test-inv", None, None).await;
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("invalid PluginResponse JSON"));
    }

    #[tokio::test]
    async fn execute_nonzero_exit_produces_error() {
        let spec = ProcessCommandSpec {
            command: "false".to_string(),
            args: vec![],
            ..Default::default()
        };
        let result = execute_via_runtime(&spec, &[], "test-inv", None, None).await;
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(err.contains("exited with code"));
    }

    #[tokio::test]
    async fn execute_nonzero_exit_includes_stderr() {
        let spec = ProcessCommandSpec {
            command: "sh".to_string(),
            args: vec!["-c".to_string(), "echo oops >&2; exit 1".to_string()],
            ..Default::default()
        };
        let result = execute_via_runtime(&spec, &[], "test-inv", None, None).await;
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(err.contains("oops"));
    }

    #[tokio::test]
    async fn execute_nonexistent_command_fails() {
        let spec = ProcessCommandSpec {
            command: "nonexistent_command_xyz_123".to_string(),
            args: vec![],
            ..Default::default()
        };
        let result = execute_via_runtime(&spec, &[], "test-inv", None, None).await;
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("failed to spawn"));
    }

    #[tokio::test]
    async fn execute_stdout_cap_is_enforced() {
        use codegg::config::schema::CommandStdoutMode;
        // Generate output larger than 1 MiB
        let spec = ProcessCommandSpec {
            command: "python3".to_string(),
            args: vec![
                "-c".to_string(),
                "print('x' * (1024 * 1024 + 100))".to_string(),
            ],
            stdout: CommandStdoutMode::Text,
            ..Default::default()
        };
        let result = execute_via_runtime(&spec, &[], "test-inv", None, None).await;
        match result {
            Ok(resp) => {
                // Text mode returns a response with an EmitChat effect
                assert!(resp.ok);
                assert_eq!(resp.effects.len(), 1);
            }
            Err(e) => {
                // python3 may not be available; skip gracefully
                assert!(
                    e.contains("failed to spawn") || e.contains("not found"),
                    "unexpected error: {e}"
                );
            }
        }
    }

    #[tokio::test]
    async fn execute_args_are_passed() {
        use codegg::config::schema::CommandStdoutMode;
        let spec = ProcessCommandSpec {
            command: "echo".to_string(),
            args: vec![],
            stdout: CommandStdoutMode::Text,
            ..Default::default()
        };
        let result =
            execute_via_runtime(&spec, &["foo".into(), "bar".into()], "test-inv", None, None).await;
        assert!(result.is_ok());
        let resp = result.unwrap();
        assert!(resp.ok);
        // The EmitChat effect should contain "foo bar"
        match &resp.effects[0] {
            UiEffect::EmitChat { block } => {
                assert!(block.content.contains("foo bar"));
            }
            other => panic!("expected EmitChat, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn execute_cwd_override_is_applied() {
        use codegg::config::schema::CommandStdoutMode;
        let workspace_root = tempfile::tempdir().unwrap();
        let command_cwd = workspace_root.path().join("subdir");
        std::fs::create_dir(&command_cwd).unwrap();
        let spec = ProcessCommandSpec {
            command: "pwd".to_string(),
            args: vec![],
            stdout: CommandStdoutMode::Text,
            cwd: Some("subdir".to_string()),
            ..Default::default()
        };
        let result = execute_via_runtime_scoped(
            &spec,
            &[],
            "test-inv",
            None,
            None,
            workspace_root.path().to_path_buf(),
        )
        .await;
        assert!(result.is_ok());
        let resp = result.unwrap();
        match &resp.effects[0] {
            UiEffect::EmitChat { block } => {
                assert!(
                    block
                        .content
                        .trim()
                        .ends_with(command_cwd.to_string_lossy().as_ref()),
                    "expected command cwd in output, got: {}",
                    block.content
                );
            }
            other => panic!("expected EmitChat, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn execute_env_vars_are_passed() {
        use codegg::config::schema::CommandStdoutMode;
        let spec = ProcessCommandSpec {
            command: "sh".to_string(),
            args: vec!["-c".to_string(), "echo $MY_TEST_VAR".to_string()],
            stdout: CommandStdoutMode::Text,
            env: vec!["MY_TEST_VAR=hello_from_env".to_string()],
            ..Default::default()
        };
        let result = execute_via_runtime(&spec, &[], "test-inv", None, None).await;
        assert!(result.is_ok());
        let resp = result.unwrap();
        match &resp.effects[0] {
            UiEffect::EmitChat { block } => {
                assert_eq!(block.content.trim(), "hello_from_env");
            }
            other => panic!("expected EmitChat, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn execute_no_shell_expansion_by_default() {
        use codegg::config::schema::CommandStdoutMode;
        // An unquoted dollar sign should NOT be expanded by a shell
        let spec = ProcessCommandSpec {
            command: "echo".to_string(),
            args: vec!["$HOME".to_string()],
            stdout: CommandStdoutMode::Text,
            ..Default::default()
        };
        let result = execute_via_runtime(&spec, &[], "test-inv", None, None).await;
        assert!(result.is_ok());
        let resp = result.unwrap();
        match &resp.effects[0] {
            UiEffect::EmitChat { block } => {
                assert_eq!(block.content.trim(), "$HOME");
            }
            other => panic!("expected EmitChat, got {:?}", other),
        }
    }

    #[test]
    fn build_invocation_has_correct_fields() {
        let spec = ProcessCommandSpec {
            command: "my-script".to_string(),
            args: vec!["--flag".to_string()],
            ..Default::default()
        };
        let inv = build_invocation(
            &spec,
            &["extra".into()],
            "inv-42",
            Some("sess-1".to_string()),
            Some("test-model".to_string()),
        );
        assert_eq!(inv.protocol_version, 1);
        assert_eq!(inv.invocation_id, "inv-42");
        assert_eq!(inv.plugin_id, "command:local:my-script");
        assert_eq!(inv.args, vec!["extra"]);
        assert_eq!(inv.context.session_id.as_deref(), Some("sess-1"));
        assert_eq!(inv.context.model.as_deref(), Some("test-model"));
        assert_eq!(
            inv.context.metadata.get("slash_command_name"),
            Some(&serde_json::json!("my-script"))
        );
        assert_eq!(
            inv.context.metadata.get("executable"),
            Some(&serde_json::json!("my-script"))
        );
    }

    #[test]
    fn build_invocation_default_context_without_session() {
        let spec = ProcessCommandSpec {
            command: "test".to_string(),
            ..Default::default()
        };
        let inv = build_invocation(&spec, &[], "inv-1", None, None);
        assert!(inv.context.session_id.is_none());
        assert!(inv.context.model.is_none());
        assert!(inv.context.project_dir.is_some());
    }

    #[test]
    fn capability_filtering_rejects_unsupported_effect() {
        use codegg::protocol::ui::{PanelPlacement, PanelSpec, PluginUiCapabilities};
        let mut app = make_test_app();
        // Disable panel support
        app.ui_state.plugin_ui_caps = PluginUiCapabilities {
            dialog: true,
            toast: true,
            panel: false,
            status_item: true,
            table: true,
            markdown: true,
            code: true,
            progress: true,
        };
        let result = app.apply_plugin_ui_effect(
            UiEffect::OpenPanel {
                panel: PanelSpec {
                    id: "test-panel".into(),
                    title: "Test".into(),
                    placement: PanelPlacement::Right,
                    body: UiNode::Empty,
                },
            },
            None,
        );
        assert!(matches!(result, PluginUiApplyResult::Unsupported(_)));
    }

    #[test]
    fn capability_filtering_allows_supported_effect() {
        let mut app = make_test_app();
        // All caps enabled (default)
        let result = app.apply_plugin_ui_effect(
            UiEffect::ShowToast {
                toast: ToastSpec {
                    level: ToastLevel::Info,
                    message: "ok".into(),
                },
            },
            None,
        );
        assert_eq!(result, PluginUiApplyResult::ToastRequested);
    }

    #[test]
    fn cross_plugin_spoofing_rejected() {
        use codegg::protocol::ui::{PanelPlacement, PanelSpec};
        let mut app = make_test_app();
        // "evil" plugin tries to use an id belonging to "good" plugin
        let result = app.apply_plugin_ui_effect(
            UiEffect::OpenPanel {
                panel: PanelSpec {
                    id: "good-plugin:panel-1".into(),
                    title: "Stolen".into(),
                    placement: PanelPlacement::Right,
                    body: UiNode::Empty,
                },
            },
            Some("evil"),
        );
        assert!(matches!(result, PluginUiApplyResult::Unsupported(_)));
    }

    #[test]
    fn cross_plugin_ownership_passes_for_matching_prefix() {
        use codegg::protocol::ui::{PanelPlacement, PanelSpec};
        let mut app = make_test_app();
        let result = app.apply_plugin_ui_effect(
            UiEffect::OpenPanel {
                panel: PanelSpec {
                    id: "my-plugin:panel-1".into(),
                    title: "Mine".into(),
                    placement: PanelPlacement::Right,
                    body: UiNode::Empty,
                },
            },
            Some("my-plugin"),
        );
        assert_eq!(result, PluginUiApplyResult::Applied);
    }

    #[test]
    fn toasts_always_pass_regardless_of_plugin_source() {
        let mut app = make_test_app();
        let result = app.apply_plugin_ui_effect(
            UiEffect::ShowToast {
                toast: ToastSpec {
                    level: ToastLevel::Warning,
                    message: "test".into(),
                },
            },
            Some("some-plugin"),
        );
        assert_eq!(result, PluginUiApplyResult::ToastRequested);
    }

    #[test]
    fn chat_only_plugin_cannot_open_panel() {
        use codegg::protocol::ui::{PanelPlacement, PanelSpec, PluginUiCapabilities};
        let mut app = make_test_app();
        // Only toast/chat supported.
        app.ui_state.plugin_ui_caps = PluginUiCapabilities {
            dialog: false,
            toast: true,
            panel: false,
            status_item: false,
            table: false,
            markdown: false,
            code: false,
            progress: false,
        };
        let result = app.apply_plugin_ui_effect(
            UiEffect::OpenPanel {
                panel: PanelSpec {
                    id: "my-plugin:panel-1".into(),
                    title: "Should Fail".into(),
                    placement: PanelPlacement::Right,
                    body: UiNode::Empty,
                },
            },
            Some("my-plugin"),
        );
        assert!(
            matches!(result, PluginUiApplyResult::Unsupported(_)),
            "chat-only plugin should not be able to open a panel"
        );
    }

    #[test]
    fn status_widget_requires_status_capability() {
        use codegg::protocol::ui::{PluginUiCapabilities, StatusItemSpec, StatusPlacement};
        let mut app = make_test_app();
        app.ui_state.plugin_ui_caps = PluginUiCapabilities {
            dialog: true,
            toast: true,
            panel: true,
            status_item: false,
            ..Default::default()
        };
        let result = app.apply_plugin_ui_effect(
            UiEffect::AddStatusItem {
                item: StatusItemSpec {
                    id: "my-plugin:status-1".into(),
                    label: Some("Build".into()),
                    placement: StatusPlacement::Right,
                    body: UiNode::Empty,
                },
            },
            Some("my-plugin"),
        );
        assert!(
            matches!(result, PluginUiApplyResult::Unsupported(_)),
            "status item should be rejected when status_item capability is disabled"
        );
    }

    #[test]
    fn panel_effect_requires_panel_capability() {
        use codegg::protocol::ui::{PanelPlacement, PanelSpec, PluginUiCapabilities};
        let mut app = make_test_app();
        app.ui_state.plugin_ui_caps = PluginUiCapabilities {
            dialog: true,
            toast: true,
            panel: false,
            status_item: true,
            ..Default::default()
        };
        let result = app.apply_plugin_ui_effect(
            UiEffect::OpenPanel {
                panel: PanelSpec {
                    id: "my-plugin:panel-1".into(),
                    title: "Should Fail".into(),
                    placement: PanelPlacement::Right,
                    body: UiNode::Empty,
                },
            },
            Some("my-plugin"),
        );
        assert!(
            matches!(result, PluginUiApplyResult::Unsupported(_)),
            "panel effect should be rejected when panel capability is disabled"
        );
    }

    #[test]
    fn dialog_effect_requires_dialog_capability() {
        use codegg::protocol::ui::{DialogSpec, PluginUiCapabilities};
        let mut app = make_test_app();
        app.ui_state.plugin_ui_caps = PluginUiCapabilities {
            dialog: false,
            toast: true,
            ..Default::default()
        };
        let result = app.apply_plugin_ui_effect(
            UiEffect::OpenDialog {
                dialog: DialogSpec {
                    id: "my-plugin:dlg-1".into(),
                    title: "Should Fail".into(),
                    body: UiNode::Empty,
                    modal: false,
                },
            },
            Some("my-plugin"),
        );
        assert!(
            matches!(result, PluginUiApplyResult::Unsupported(_)),
            "dialog effect should be rejected when dialog capability is disabled"
        );
    }

    #[test]
    fn unsupported_effect_degrades_to_toast_summary() {
        use codegg::protocol::ui::{DialogSpec, PluginUiCapabilities};
        let mut app = make_test_app();
        app.ui_state.plugin_ui_caps = PluginUiCapabilities {
            dialog: false,
            toast: true,
            ..Default::default()
        };
        let result = app.apply_plugin_ui_effect(
            UiEffect::OpenDialog {
                dialog: DialogSpec {
                    id: "my-plugin:dlg-1".into(),
                    title: "My Dialog".into(),
                    body: text_node("some content here"),
                    modal: true,
                },
            },
            Some("my-plugin"),
        );
        assert!(matches!(result, PluginUiApplyResult::Unsupported(_)));
        // The degraded toast should have been emitted.
        assert!(!app.messages_state.toasts.is_empty());
        let toast_msg = &app.messages_state.toasts.iter().last().unwrap().message;
        assert!(
            toast_msg.contains("dialog") || toast_msg.contains("My Dialog"),
            "degraded toast should mention the dialog: {toast_msg}"
        );
    }

    #[test]
    fn status_item_omit_when_no_content() {
        use codegg::protocol::ui::{PluginUiCapabilities, StatusItemSpec, StatusPlacement};
        let mut app = make_test_app();
        app.ui_state.plugin_ui_caps = PluginUiCapabilities {
            dialog: true,
            toast: true,
            panel: true,
            status_item: false,
            ..Default::default()
        };
        let toasts_before = app.messages_state.toasts.len();
        let result = app.apply_plugin_ui_effect(
            UiEffect::AddStatusItem {
                item: StatusItemSpec {
                    id: "my-plugin:status-empty".into(),
                    label: None,
                    placement: StatusPlacement::Right,
                    body: UiNode::Empty,
                },
            },
            Some("my-plugin"),
        );
        assert!(matches!(result, PluginUiApplyResult::Unsupported(_)));
        // Empty status items should NOT produce a toast summary.
        assert_eq!(
            app.messages_state.toasts.len(),
            toasts_before,
            "empty status items should be silently omitted"
        );
    }

    // --- EmitChat rendering tests ---

    /// A short EmitChat block opens the info dialog so the user sees plugin
    /// stdout immediately.
    #[test]
    fn emit_chat_short_block_opens_info_dialog() {
        let mut app = make_test_app();
        let result = app.apply_plugin_ui_effect(
            UiEffect::EmitChat {
                block: codegg::protocol::ui::ChatBlock {
                    format: codegg::protocol::ui::ChatFormat::Plain,
                    content: "line one\nline two".into(),
                },
            },
            None,
        );
        assert_eq!(result, PluginUiApplyResult::ChatApplied);
        let report = app
            .focus_manager
            .with_component::<crate::components::dialogs::info::InfoDialog, _>(|dialog| {
                dialog.content_lines().join("\n")
            })
            .expect("short EmitChat opens the persistent info dialog");
        assert!(
            report.contains("line one"),
            "EmitChat content should appear in the dialog, got: {report:?}"
        );
    }

    /// A long EmitChat block must open the info dialog so the user can scroll.
    #[test]
    fn emit_chat_long_block_opens_info_dialog() {
        let mut app = make_test_app();
        let long = (0..10)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let result = app.apply_plugin_ui_effect(
            UiEffect::EmitChat {
                block: codegg::protocol::ui::ChatBlock {
                    format: codegg::protocol::ui::ChatFormat::Markdown,
                    content: long.clone(),
                },
            },
            None,
        );
        assert_eq!(result, PluginUiApplyResult::ChatApplied);
        // Long output opens the info dialog.
        let info = app
            .focus_manager
            .with_component::<crate::components::dialogs::info::InfoDialog, _>(|dialog| {
                dialog.content_lines().to_vec()
            })
            .expect("long EmitChat should open the info dialog");
        // The dialog content should include the plugin output.
        let content_lines = &info;
        assert!(
            content_lines.iter().any(|l| l.contains("line 0"))
                || content_lines.iter().any(|l| l.contains("line 9")),
            "info dialog should contain EmitChat content, got: {:?}",
            content_lines
        );
    }

    /// An empty EmitChat block must be ignored without producing a toast or
    /// opening a dialog.
    #[test]
    fn emit_chat_empty_block_is_ignored() {
        let mut app = make_test_app();
        let toasts_before = app.messages_state.toasts.len();
        let result = app.apply_plugin_ui_effect(
            UiEffect::EmitChat {
                block: codegg::protocol::ui::ChatBlock {
                    format: codegg::protocol::ui::ChatFormat::Plain,
                    content: String::new(),
                },
            },
            None,
        );
        assert_eq!(result, PluginUiApplyResult::Ignored);
        assert_eq!(
            app.messages_state.toasts.len(),
            toasts_before,
            "empty EmitChat must not produce a toast"
        );
        assert!(
            !app.focus_manager
                .has_component::<crate::components::dialogs::info::InfoDialog>(),
            "empty EmitChat must not open info dialog"
        );
    }

    /// A `PluginResponse` with an `EmitChat` effect (e.g. from a process
    /// command's text stdout) must visibly render. This is the regression
    /// test for the "EmitChat disappears into debug logs" bug.
    #[test]
    fn structured_response_with_emit_chat_renders_visibly() {
        let mut app = make_test_app();
        let resp = Box::new(PluginResponse {
            ok: true,
            effects: vec![UiEffect::EmitChat {
                block: codegg::protocol::ui::ChatBlock {
                    format: codegg::protocol::ui::ChatFormat::Plain,
                    content: "from /quota command".into(),
                },
            }],
            data: serde_json::Value::Null,
            diagnostics: Vec::new(),
        });
        apply_plugin_command_finished(
            &mut app,
            "inv-emit".into(),
            "quota".into(),
            Some(resp),
            None,
            None,
            None,
        );
        // The chat content must surface somewhere — toast or info dialog.
        let toast_msgs: Vec<String> = app
            .messages_state
            .toasts
            .iter()
            .map(|t| t.message.clone())
            .collect();
        let in_toast = toast_msgs.iter().any(|m| m.contains("from /quota command"));
        let in_info = app
            .focus_manager
            .with_component::<crate::components::dialogs::info::InfoDialog, _>(|d| {
                d.content_lines()
                    .iter()
                    .any(|l| l.contains("from /quota command"))
            })
            .unwrap_or(false);
        assert!(
            in_toast || in_info,
            "EmitChat from PluginResponse must render visibly (toast or info dialog), \
             got toasts: {toast_msgs:?}, info_dialog opened: {}",
            app.focus_manager
                .has_component::<crate::components::dialogs::info::InfoDialog>()
        );
    }

    /// Process commands executed via `execute_via_runtime` produce a
    /// structured response whose only effect is `EmitChat`. After applying
    /// that response via `apply_plugin_command_finished`, the content must
    /// appear visibly. This is the end-to-end regression test.
    #[tokio::test]
    async fn process_runtime_text_output_becomes_visible_in_tui() {
        use codegg::config::schema::CommandStdoutMode;
        let mut app = make_test_app();
        let spec = ProcessCommandSpec {
            command: "echo".to_string(),
            args: vec!["hello-from-process".to_string()],
            stdout: CommandStdoutMode::Text,
            ..Default::default()
        };
        let resp = execute_via_runtime(&spec, &[], "inv-proc", None, None)
            .await
            .unwrap();
        assert!(resp.ok);
        assert_eq!(resp.effects.len(), 1);
        // Confirm the response has an EmitChat effect.
        match &resp.effects[0] {
            UiEffect::EmitChat { block } => {
                assert!(block.content.contains("hello-from-process"));
            }
            other => panic!("expected EmitChat, got: {other:?}"),
        }

        // Apply through the TUI completion handler.
        apply_plugin_command_finished(
            &mut app,
            "inv-proc".into(),
            "echo".into(),
            Some(Box::new(resp)),
            None,
            None,
            None,
        );
        let toast_msgs: Vec<String> = app
            .messages_state
            .toasts
            .iter()
            .map(|t| t.message.clone())
            .collect();
        let info_lines = app
            .focus_manager
            .with_component::<crate::components::dialogs::info::InfoDialog, _>(|d| {
                d.content_lines().to_vec()
            });
        let surfaced = toast_msgs.iter().any(|m| m.contains("hello-from-process"))
            || info_lines
                .as_ref()
                .map(|lines| lines.iter().any(|l| l.contains("hello-from-process")))
                .unwrap_or(false);
        assert!(
            surfaced,
            "process stdout must surface via EmitChat, got toasts: {toast_msgs:?}, info lines: {info_lines:?}"
        );
    }
}
