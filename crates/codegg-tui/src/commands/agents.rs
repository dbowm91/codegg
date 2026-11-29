//! Agent management commands for the TUI.

use crate::app::state::agent::AgentState;
use crate::app::App;
use crate::app::Dialog;
use crate::app::TuiCommand;
use crate::async_cmd::spawn_registered_tui_task;
use crate::commands::close_command_mode;
use crate::task_lifecycle::TuiTaskKind;
use codegg::agent::asset_context::{AssetContext, AssetContextBuilder, ProjectId};
use codegg::agent::registry::{AgentRegistry, AgentSourceKind};
#[cfg(test)]
use codegg::agent::resolve_agents;
use codegg::config::schema::Config;
use codegg::protocol::core::{
    AssetRefreshReasonDto, AssetRefreshRequestDto, AssetRefreshScopeDto, CoreRequest, CoreResponse,
};
use codegg::util::truncate::truncate_prefix;

/// Route `/reload` and all focused reload aliases through the daemon-owned
/// refresh coordinator. The TUI never discovers assets or edits foreign
/// harness directories locally.
pub(crate) fn start_refresh_assets(app: &mut crate::app::App) {
    refresh_assets_for_session(app, true, AssetRefreshTrigger::Command);
}

/// Why the asset registry is being refreshed.
///
/// The distinction is M007-D's: the `/reload` **command** is executed by
/// the daemon's command executor, and the editor's save is an internal
/// effect that is not a command at all. One shared helper serves both, so
/// the trigger travels with it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum AssetRefreshTrigger {
    /// The `/reload` command.
    Command,
    /// The editor's save.
    Internal,
}

/// Refresh the asset registry, staying silent when nothing is bound.
///
/// The editor's `:wq` calls this after saving an agent config, and an editor
/// user may have no session attached at all. Reporting that as an *error*
/// would put a red toast on the screen after a save that actually succeeded;
/// the refresh simply has nowhere to run. `report_unbound` is what the `/`
/// command wants and the save path does not.
pub(crate) fn refresh_assets_for_session(
    app: &mut crate::app::App,
    report_unbound: bool,
    trigger: AssetRefreshTrigger,
) {
    let Some(session) = app.session_state.session.as_ref() else {
        if report_unbound {
            app.messages_state
                .toasts
                .error("Cannot refresh assets without an attached session");
        }
        return;
    };
    let Some(workspace_id) = session.workspace_id.clone() else {
        if report_unbound {
            app.messages_state
                .toasts
                .error("Asset refresh requires a canonical project/workspace binding");
        }
        return;
    };
    let core_client = app.core_client.clone();
    // M007-D: the scope names the project, the workspace and the session
    // the command acts on.
    let scope = crate::command_route::scope_for(app);
    let tx = app.tui_cmd_tx.clone();
    let session_id = session.id.clone();
    let project_id = session.project_id.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "refresh-assets",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::AssetRefreshFinished {
                    report: None,
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                });
            };
            // M007-D: the `/reload` command is executed by the daemon's
            // command executor; the editor's save is an internal effect and
            // keeps its own request.
            let request = match trigger {
                AssetRefreshTrigger::Command => codegg::core::new_request(
                    format!("asset-refresh-{}", uuid::Uuid::new_v4()),
                    crate::command_route::command_execute(scope, "reload", "", ""),
                ),
                AssetRefreshTrigger::Internal => codegg::core::new_request(
                    format!("asset-refresh-{}", uuid::Uuid::new_v4()),
                    CoreRequest::AssetRefresh {
                        request: AssetRefreshRequestDto {
                            scope: AssetRefreshScopeDto {
                                project_id,
                                workspace_id,
                            },
                            reason: AssetRefreshReasonDto::Reload,
                            session_id: Some(session_id),
                        },
                    },
                ),
            };
            match crate::command_route::unwrap_inner_result(core_client.request(request).await) {
                Ok(CoreResponse::AssetRefresh { report }) => {
                    Some(TuiCommand::AssetRefreshFinished {
                        report: Some(report),
                        error: None,
                    })
                }
                Ok(CoreResponse::Error { code, message }) => {
                    Some(TuiCommand::AssetRefreshFinished {
                        report: None,
                        error: Some(format!("Asset refresh failed ({}): {}", code, message)),
                    })
                }
                Ok(_) => Some(TuiCommand::AssetRefreshFinished {
                    report: None,
                    error: Some("Unexpected daemon response for asset refresh".to_string()),
                }),
                Err(error) => Some(TuiCommand::AssetRefreshFinished {
                    report: None,
                    error: Some(format!("Asset refresh request failed: {error}")),
                }),
            }
        },
    );
}

pub(crate) fn apply_asset_refresh_finished(
    app: &mut crate::app::App,
    report: Option<codegg::protocol::core::AssetRefreshReportDto>,
    error: Option<String>,
) {
    if let Some(error) = error {
        app.messages_state.toasts.error(&error);
        return;
    }
    let Some(report) = report else {
        app.messages_state
            .toasts
            .error("Asset refresh returned no report");
        return;
    };
    let outcome = format!("{:?}", report.outcome).to_lowercase();
    let message = format!(
        "Runtime assets {} (generation {}): +{} -{} ~{} shadowed {} invalid {} retained {}",
        outcome,
        report
            .generation
            .map(|generation| generation.to_string())
            .unwrap_or_else(|| "none".to_string()),
        report.added.len(),
        report.removed.len(),
        report.changed.len(),
        report.shadowed.len(),
        report.invalid.len(),
        report.retained.len(),
    );
    if matches!(
        report.outcome,
        codegg::protocol::core::AssetRefreshOutcomeDto::Published
    ) {
        app.messages_state.toasts.success(&message);
    } else {
        app.messages_state.toasts.info(&message);
    }
}

/// Build an `AssetContext` rooted at the given workspace for
/// `/agents` commands. CLI bootstrap is allowed to fall back to
/// process-global cwd for the project root; the result is still an
/// explicit context with a synthetic `ProjectId` so the registry no
/// longer reads `PWD` directly.
fn cli_compat_context(workspace_root: &std::path::Path) -> AssetContext {
    AssetContextBuilder::new()
        .with_synthetic_project_id(ProjectId::new())
        .with_workspace_root(workspace_root)
        .build()
        .expect("workspace root is valid")
}

fn load_registry_for_root(
    workspace_root: &std::path::Path,
) -> Result<AgentRegistry, codegg::error::AgentError> {
    let config = Config::load_or_default();
    let ctx = cli_compat_context(workspace_root);
    AgentRegistry::load_for_context(&config, &ctx)
}

/// Format `/agents` output: visible agents grouped by mode.
#[allow(dead_code)]
pub(crate) fn format_agents_list(agent_state: &AgentState, show_all: bool) -> Vec<String> {
    format_agents_list_for_root(agent_state, show_all, std::path::Path::new("."))
}

pub(crate) fn format_axes(agent: &codegg::agent::Agent) -> String {
    let (selectable, subagent, default) = agent.resolved_axes();
    format!(
        "selectable={}, subagent={}, default={}",
        selectable, subagent, default
    )
}

fn format_agent_source(source: &codegg::agent::registry::AgentSource) -> String {
    let kind = match &source.kind {
        AgentSourceKind::Builtin => "builtin",
        AgentSourceKind::GlobalFile => "global",
        AgentSourceKind::ProjectFile => "project",
        AgentSourceKind::ConfigAgent => "config",
        AgentSourceKind::ConfigMode => "mode",
        AgentSourceKind::Session => "session",
        AgentSourceKind::PluginFile => "plugin",
    };
    source
        .path
        .as_ref()
        .map(|path| format!("{kind}: {}", path.display()))
        .unwrap_or_else(|| format!("{kind}: generated"))
}

fn agent_index_after_reload(agents: &[codegg::agent::Agent], current_name: Option<&str>) -> usize {
    current_name
        .and_then(|name| agents.iter().position(|agent| agent.name == name))
        .or_else(|| {
            codegg::agent::file_agents::find_default_agent(agents)
                .and_then(|default| agents.iter().position(|agent| agent.name == default.name))
        })
        .unwrap_or(0)
}

fn format_agents_list_for_root(
    agent_state: &AgentState,
    show_all: bool,
    workspace_root: &std::path::Path,
) -> Vec<String> {
    let registry = match load_registry_for_root(workspace_root) {
        Ok(r) => r,
        Err(e) => return vec![format!("Failed to load agent registry: {e}")],
    };

    let agents: Vec<_> = if show_all {
        registry.list().collect()
    } else {
        registry.list_visible()
    };

    if agents.is_empty() {
        return vec!["No agents found.".to_string()];
    }

    let primary: Vec<_> = agents
        .iter()
        .filter(|ra| ra.agent.resolved_axes().0 && !ra.agent.hidden)
        .collect();
    let subagents: Vec<_> = agents
        .iter()
        .filter(|ra| ra.agent.resolved_axes().1 && !ra.agent.hidden)
        .collect();

    let mut lines = Vec::new();
    let current_name = agent_state
        .agents
        .get(agent_state.current_agent)
        .map(|a| a.name.as_str())
        .unwrap_or("");

    if !primary.is_empty() {
        lines.push("Primary agents:".to_string());
        for ra in &primary {
            let marker = if ra.agent.name == current_name {
                "*"
            } else {
                " "
            };
            let hidden = if ra.agent.hidden { " (hidden)" } else { "" };
            let axes = format_axes(&ra.agent);
            let source = ra
                .sources
                .last()
                .map(format_agent_source)
                .unwrap_or_else(|| "unknown".to_string());
            lines.push(format!(
                "  {} {:<20} {} [{}] source={}{}",
                marker, ra.agent.name, ra.agent.description, axes, source, hidden
            ));
        }
    }

    if !subagents.is_empty() {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.push("Subagents:".to_string());
        for ra in &subagents {
            let hidden = if ra.agent.hidden { " (hidden)" } else { "" };
            let axes = format_axes(&ra.agent);
            let source = ra
                .sources
                .last()
                .map(format_agent_source)
                .unwrap_or_else(|| "unknown".to_string());
            lines.push(format!(
                "    {:<20} {} [{}] source={}{}",
                ra.agent.name, ra.agent.description, axes, source, hidden
            ));
        }
    }

    let other: Vec<_> = agents
        .iter()
        .filter(|ra| {
            let (selectable, subagent, _) = ra.agent.resolved_axes();
            !ra.agent.hidden && !selectable && !subagent
        })
        .collect();
    if !other.is_empty() {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.push("Other agents:".to_string());
        for ra in &other {
            let axes = format_axes(&ra.agent);
            let source = ra
                .sources
                .last()
                .map(format_agent_source)
                .unwrap_or_else(|| "unknown".to_string());
            lines.push(format!(
                "    {:<20} {} [{}] source={}",
                ra.agent.name, ra.agent.description, axes, source
            ));
        }
    }

    if show_all {
        let hidden: Vec<_> = agents.iter().filter(|ra| ra.agent.hidden).collect();
        if !hidden.is_empty() {
            if !lines.is_empty() {
                lines.push(String::new());
            }
            lines.push("Hidden/system agents:".to_string());
            for ra in &hidden {
                let source = ra
                    .sources
                    .last()
                    .map(format_agent_source)
                    .unwrap_or_else(|| "unknown".to_string());
                lines.push(format!(
                    "    {:<20} {} [{}] source={}",
                    ra.agent.name,
                    ra.agent.description,
                    format_axes(&ra.agent),
                    source
                ));
            }
        }
    }

    lines
}

/// Format `/agents show <name>` output: resolved agent metadata.
#[allow(dead_code)]
pub(crate) fn format_agent_show(name: &str) -> Vec<String> {
    format_agent_show_for_root(name, std::path::Path::new("."))
}

pub(crate) fn format_agent_show_for_root(
    name: &str,
    workspace_root: &std::path::Path,
) -> Vec<String> {
    let registry = match load_registry_for_root(workspace_root) {
        Ok(r) => r,
        Err(e) => return vec![format!("Failed to load agent registry: {e}")],
    };

    let ra = match registry.get(name) {
        Some(ra) => ra,
        None => return vec![format!("Agent '{}' not found.", name)],
    };

    let agent = &ra.agent;
    let mut lines = Vec::new();

    lines.push(format!("name: {}", agent.name));
    if let Some(ref role) = agent.role {
        lines.push(format!("role: {role}"));
    }
    lines.push(format!("description: {}", agent.description));
    lines.push(format!("mode: {:?}", agent.mode));
    lines.push("axes:".to_string());
    for (axis, value) in [
        (
            codegg::agent::registry::AgentAxis::Selectable,
            agent.resolved_axes().0,
        ),
        (
            codegg::agent::registry::AgentAxis::Subagent,
            agent.resolved_axes().1,
        ),
        (
            codegg::agent::registry::AgentAxis::Default,
            agent.resolved_axes().2,
        ),
    ] {
        let source = registry
            .axis_source(name, axis)
            .map(format_agent_source)
            .unwrap_or_else(|| "unrecorded".to_string());
        lines.push(format!(
            "  {}: {} (source: {})",
            axis.as_str(),
            value,
            source
        ));
    }
    if let Some(ref runtime) = agent.runtime_kind {
        lines.push(format!("runtime: {runtime:?}"));
    }
    if let Some(ref model) = agent.model {
        lines.push(format!("model: {model}"));
    }
    if let Some(ref fallback) = agent.fallback_model {
        lines.push(format!("fallback_model: {fallback}"));
    }
    if let Some(ref variant) = agent.variant {
        lines.push(format!("variant: {variant}"));
    }
    if let Some(temp) = agent.temperature {
        lines.push(format!("temperature: {temp}"));
    }
    if let Some(ref color) = agent.color {
        lines.push(format!("color: {color}"));
    }
    if let Some(steps) = agent.steps {
        lines.push(format!("steps: {steps}"));
    }
    if agent.hidden {
        lines.push("hidden: true".to_string());
    }

    // Source stack
    lines.push(String::new());
    lines.push("sources:".to_string());
    for source in &ra.sources {
        let kind_str = match source.kind {
            AgentSourceKind::Builtin => "builtin",
            AgentSourceKind::GlobalFile => "global",
            AgentSourceKind::ProjectFile => "project",
            AgentSourceKind::ConfigAgent => "config",
            AgentSourceKind::ConfigMode => "mode",
            AgentSourceKind::Session => "session",
            AgentSourceKind::PluginFile => "plugin",
        };
        match &source.path {
            Some(path) => lines.push(format!("  {kind_str}: {}", path.display())),
            None => lines.push(format!("  {kind_str}: generated")),
        }
    }

    // Permissions
    if !agent.permissions.is_empty() {
        lines.push(String::new());
        lines.push("permissions:".to_string());
        let mut perms: Vec<_> = agent.permissions.iter().collect();
        perms.sort_by_key(|(k, _)| k.as_str());
        for (key, value) in perms {
            lines.push(format!("  {key}: {value}"));
        }
    }

    // Prompt preview
    if let Some(ref prompt) = agent.system_prompt {
        lines.push(String::new());
        lines.push("prompt:".to_string());
        let preview = if prompt.len() > 120 {
            format!("{}...", truncate_prefix(prompt, 120))
        } else {
            prompt.clone()
        };
        for line in preview.lines() {
            lines.push(format!("  {line}"));
        }
    }

    // Diagnostics
    if !ra.diagnostics.is_empty() {
        lines.push(String::new());
        lines.push("diagnostics:".to_string());
        for diag in &ra.diagnostics {
            lines.push(format!("  [{:?}] {}", diag.severity, diag.message));
        }
    }

    lines
}

/// Format `/agents diff <name>` output: overlay changes.
#[allow(dead_code)]
pub(crate) fn format_agent_diff(name: &str) -> Vec<String> {
    format_agent_diff_for_root(name, std::path::Path::new("."))
}

pub(crate) fn format_agent_diff_for_root(
    name: &str,
    workspace_root: &std::path::Path,
) -> Vec<String> {
    let registry = match load_registry_for_root(workspace_root) {
        Ok(r) => r,
        Err(e) => return vec![format!("Failed to load agent registry: {e}")],
    };

    let ra = match registry.get(name) {
        Some(ra) => ra,
        None => return vec![format!("Agent '{}' not found.", name)],
    };

    let mut lines = Vec::new();
    lines.push(name.to_string());

    // Source stack
    lines.push(String::new());
    lines.push("source stack:".to_string());
    for source in &ra.sources {
        let kind_str = match source.kind {
            AgentSourceKind::Builtin => "builtin",
            AgentSourceKind::GlobalFile => "global",
            AgentSourceKind::ProjectFile => "project",
            AgentSourceKind::ConfigAgent => "config",
            AgentSourceKind::ConfigMode => "mode",
            AgentSourceKind::Session => "session",
            AgentSourceKind::PluginFile => "plugin",
        };
        match &source.path {
            Some(path) => lines.push(format!("  {kind_str}: {}", path.display())),
            None => lines.push(format!("  {kind_str}: generated")),
        }
    }

    // Check for replace flag in source history
    let has_builtin = ra
        .sources
        .iter()
        .any(|s| s.kind == AgentSourceKind::Builtin);
    let has_overlay = ra.sources.iter().any(|s| {
        matches!(
            s.kind,
            AgentSourceKind::GlobalFile | AgentSourceKind::ProjectFile
        )
    });

    if has_builtin && has_overlay {
        // Check if any overlay replaced the builtin
        let builtin_agent = {
            let base_config = Config::default();
            let base_ctx = AssetContextBuilder::new()
                .with_synthetic_project_id(ProjectId::new())
                .with_workspace_root(std::path::PathBuf::from("."))
                .build()
                .expect("base context is valid");
            if let Ok(base_reg) = AgentRegistry::load_for_context(&base_config, &base_ctx) {
                base_reg.get(name).map(|ra| ra.agent.clone())
            } else {
                None
            }
        };

        if let Some(base) = builtin_agent {
            // Compare key fields to detect changes
            let agent = &ra.agent;
            let mut changed = Vec::new();

            if agent.model != base.model {
                changed.push(format!("model: {:?} -> {:?}", base.model, agent.model));
            }
            if agent.temperature != base.temperature {
                changed.push(format!(
                    "temperature: {:?} -> {:?}",
                    base.temperature, agent.temperature
                ));
            }
            if agent.description != base.description {
                changed.push(format!(
                    "description: {:?} -> {:?}",
                    base.description, agent.description
                ));
            }
            if agent.mode != base.mode {
                changed.push(format!("mode: {:?} -> {:?}", base.mode, agent.mode));
            }
            if agent.hidden != base.hidden {
                changed.push(format!("hidden: {} -> {}", base.hidden, agent.hidden));
            }
            if agent.permissions != base.permissions {
                // Show changed permissions
                let mut perm_changes = Vec::new();
                for (key, val) in &agent.permissions {
                    match base.permissions.get(key) {
                        Some(old_val) if old_val != val => {
                            perm_changes.push(format!("  {key}: {old_val} -> {val}"));
                        }
                        None => {
                            perm_changes.push(format!("  {key}: <none> -> {val}"));
                        }
                        _ => {}
                    }
                }
                for (key, val) in &base.permissions {
                    if !agent.permissions.contains_key(key) {
                        perm_changes.push(format!("  {key}: {val} -> <removed>"));
                    }
                }
                if !perm_changes.is_empty() {
                    changed.push("permissions:".to_string());
                    changed.extend(perm_changes);
                }
            }

            if changed.is_empty() {
                lines.push(String::new());
                lines.push("no changed fields (overlay is identical to built-in)".to_string());
            } else {
                lines.push(String::new());
                lines.push("changed fields:".to_string());
                for c in &changed {
                    lines.push(format!("  {c}"));
                }
            }

            // Unchanged critical fields
            let mut critical = Vec::new();
            if agent.runtime_kind == base.runtime_kind {
                if let Some(ref rk) = agent.runtime_kind {
                    critical.push(format!("runtime.kind: {rk:?}"));
                }
            }
            for key in &["edit", "write", "security", "lsp", "bash", "read"] {
                if let (Some(base_val), Some(agent_val)) =
                    (base.permissions.get(*key), agent.permissions.get(*key))
                {
                    if base_val == agent_val {
                        critical.push(format!("  {key}: {agent_val}"));
                    }
                }
            }
            if !critical.is_empty() {
                lines.push(String::new());
                lines.push("unchanged critical fields:".to_string());
                for c in &critical {
                    lines.push(format!("  {c}"));
                }
            }
        }
    } else if !has_builtin && has_overlay {
        lines.push(String::new());
        lines.push("custom agent (no built-in base)".to_string());
    } else if has_builtin && !has_overlay {
        lines.push(String::new());
        lines.push("built-in only (no overlay applied)".to_string());
    }

    lines
}

/// Format `/agents validate` output: registry diagnostics.
#[allow(dead_code)]
pub(crate) fn format_agents_validate() -> Vec<String> {
    let (lines, _has_errors) = format_agents_validate_inner(std::path::Path::new("."));
    lines
}

/// Validate agents and return diagnostics with error status.
/// Returns (lines, has_errors) for headless/CLI mode.
pub(crate) fn format_agents_validate_inner(
    workspace_root: &std::path::Path,
) -> (Vec<String>, bool) {
    let registry = match load_registry_for_root(workspace_root) {
        Ok(r) => r,
        Err(e) => return (vec![format!("error: failed to load registry: {e}")], true),
    };

    let mut lines = Vec::new();
    let total = registry.list().count();
    let visible = registry.list_visible().len();
    let diags = registry.diagnostics();

    lines.push(format!("ok: {total} agents loaded ({visible} visible)"));

    let mut has_errors = false;
    if diags.is_empty() {
        lines.push("ok: no diagnostics".to_string());
    } else {
        let errors = diags
            .iter()
            .filter(|d| d.severity == codegg::agent::registry::AgentDiagnosticSeverity::Error)
            .count();
        let warnings = diags
            .iter()
            .filter(|d| d.severity == codegg::agent::registry::AgentDiagnosticSeverity::Warning)
            .count();
        let infos = diags
            .iter()
            .filter(|d| d.severity == codegg::agent::registry::AgentDiagnosticSeverity::Info)
            .count();
        has_errors = errors > 0;
        lines.push(format!(
            "{errors} error(s), {warnings} warning(s), {infos} info(s)"
        ));
        lines.push(String::new());
        for diag in diags {
            let prefix = match diag.severity {
                codegg::agent::registry::AgentDiagnosticSeverity::Info => "info",
                codegg::agent::registry::AgentDiagnosticSeverity::Warning => "warning",
                codegg::agent::registry::AgentDiagnosticSeverity::Error => "error",
            };
            let source_str = diag
                .source
                .as_ref()
                .map(|s| format!(" ({:?})", s))
                .unwrap_or_default();
            let field_str = diag
                .field
                .as_ref()
                .map(|f| format!(" [field: {f}]"))
                .unwrap_or_default();
            let suggestion_str = diag
                .suggestion
                .as_ref()
                .map(|s| format!(" — {s}"))
                .unwrap_or_default();
            lines.push(format!(
                "{prefix}: [{}] {}{source_str}{field_str}{suggestion_str}",
                diag.agent_name, diag.message
            ));
        }
    }

    (lines, has_errors)
}

/// Rebuild the agent registry from scratch and return new agent list + diagnostics.
/// Unlike reload, this uses the full AgentRegistry to capture source provenance
/// and diagnostics, then converts to plain agents.
#[allow(dead_code)]
pub(crate) fn rebuild_agents() -> (Vec<codegg::agent::Agent>, Vec<String>) {
    rebuild_agents_for_root(std::path::Path::new("."))
}

pub(crate) fn rebuild_agents_for_root(
    workspace_root: &std::path::Path,
) -> (Vec<codegg::agent::Agent>, Vec<String>) {
    match load_registry_for_root(workspace_root) {
        Ok(registry) => {
            let count = registry.list().count();
            let visible = registry.list_visible().len();
            let diags_count = registry.diagnostics().len();
            let errors = registry
                .diagnostics()
                .iter()
                .filter(|d| d.severity == codegg::agent::registry::AgentDiagnosticSeverity::Error)
                .count();
            let agents = registry.into_agents();
            let mut diags = vec![format!("Rebuilt {count} agents ({visible} visible)")];
            if diags_count > 0 {
                diags.push(format!("{diags_count} diagnostic(s) ({errors} error(s))"));
            }
            (agents, diags)
        }
        Err(e) => {
            let diags = vec![format!("Rebuild failed: {e}")];
            (Vec::new(), diags)
        }
    }
}

/// Handle `/agent <name>`: validate and return the agent index if valid.
pub(crate) fn validate_agent_select(name: &str, agent_state: &AgentState) -> Result<usize, String> {
    // Find agent by name
    let idx = agent_state
        .agents
        .iter()
        .position(|a| a.name == name)
        .ok_or_else(|| format!("Agent '{}' not found.", name))?;

    let agent = &agent_state.agents[idx];

    if !agent.resolved_axes().0 {
        return Err(format!(
            "Agent '{}' is not selectable as the active agent.",
            name
        ));
    }

    Ok(idx)
}

pub(crate) fn dispatch_reload(app: &mut App) {
    app.enqueue_tui_command(TuiCommand::RefreshAssets);
    close_command_mode(app);
}

pub(crate) fn dispatch_agent_select(app: &mut App, argument: &str) {
    let name = argument.to_string();
    if name.is_empty() {
        // No argument: open the agent selection dialog
        app.ui_state.command_mode = false;
        app.open_dialog(Dialog::Agent);
        return;
    }
    match crate::commands::agents::validate_agent_select(&name, &app.agent_state) {
        Ok(idx) => {
            app.agent_state.current_agent = idx;
            let agent = &app.agent_state.agents[idx];
            let model = app.agent_state.current_model.clone();
            app.messages_state.toasts.info(&format!(
                "selected agent: {} (model: {})",
                agent.name, model
            ));
        }
        Err(e) => {
            app.messages_state.toasts.error(&e);
        }
    }
}

pub(crate) fn dispatch_agents(app: &mut App, argument: &str) {
    let workspace_root = match app.project_execution_context() {
        Ok(context) => context.workspace_root,
        Err(error) => {
            app.messages_state.toasts.error(&error);
            return;
        }
    };
    // The argument is everything after the command spelling.
    let args = argument.to_string();

    if args.is_empty() {
        // Bare `/agents` opens **agents**, the same surface `/agent`
        // opens. It used to open the panel picker instead — "where
        // should this panel live?" — which answered a question the
        // user did not ask: someone typing `/agents` wants to see
        // agents, and asking them to choose a placement first made
        // the command look broken.
        //
        // Panel *placement* is a real question and stays reachable
        // through `/panels`; the two are different questions and
        // should not share an entry point. Everything below here —
        // `/agents show`, `--all`, `diff`, `validate`, `reload` —
        // is unchanged, so nothing that worked before is now
        // harder to reach.
        app.ui_state.command_mode = false;
        app.open_dialog(Dialog::Agent);
        return;
    }

    let parts: Vec<&str> = args.splitn(2, ' ').collect();
    let subcmd = parts[0];
    let subargs = parts.get(1).copied().unwrap_or("").trim();

    match subcmd {
        "--all" | "-a" => {
            let lines = crate::commands::agents::format_agents_list_for_root(
                &app.agent_state,
                true,
                &workspace_root,
            );
            app.show_short_or_info(crate::components::dialogs::info::InfoType::Agents, lines);
        }
        "show" => {
            if subargs.is_empty() {
                app.messages_state
                    .toasts
                    .warning("Usage: /agents show <name>");
                return;
            }
            let lines =
                crate::commands::agents::format_agent_show_for_root(subargs, &workspace_root);
            app.show_short_or_info(crate::components::dialogs::info::InfoType::Agents, lines);
        }
        "diff" => {
            if subargs.is_empty() {
                app.messages_state
                    .toasts
                    .warning("Usage: /agents diff <name>");
                return;
            }
            let lines =
                crate::commands::agents::format_agent_diff_for_root(subargs, &workspace_root);
            app.show_short_or_info(crate::components::dialogs::info::InfoType::Agents, lines);
        }
        "validate" => {
            let (lines, _) = crate::commands::agents::format_agents_validate_inner(&workspace_root);
            app.show_short_or_info(crate::components::dialogs::info::InfoType::Agents, lines);
        }
        "reload" | "rebuild" => {
            let (new_agents, diags) =
                crate::commands::agents::rebuild_agents_for_root(&workspace_root);
            if !new_agents.is_empty() {
                // Preserve current agent if still valid
                let current_name = app
                    .agent_state
                    .agents
                    .get(app.agent_state.current_agent)
                    .map(|a| a.name.clone());
                // A session default may be non-selectable; preserve it while present.
                let current_index = agent_index_after_reload(&new_agents, current_name.as_deref());
                app.agent_state.agents = new_agents;
                app.agent_state.current_agent = current_index;
            }
            app.show_short_or_info(crate::components::dialogs::info::InfoType::Agents, diags);
        }
        _ => {
            // Treat unknown subcommand as agent name for convenience
            // e.g., `/agents build` shows that agent
            let lines =
                crate::commands::agents::format_agent_show_for_root(subcmd, &workspace_root);
            app.show_short_or_info(crate::components::dialogs::info::InfoType::Agents, lines);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_agent_browse_shows_axes_and_source() {
        let tmp = tempfile::tempdir().unwrap();
        let agents_dir = tmp.path().join(".codegg/agents");
        std::fs::create_dir_all(&agents_dir).unwrap();
        std::fs::write(
            agents_dir.join("project-selectable.toml"),
            r#"name = "project-selectable"
selectable = true
subagent = false
default = false
"#,
        )
        .unwrap();
        let state = AgentState {
            snapshot: None,
            agents: resolve_agents(&Config::default()).unwrap_or_default(),
            current_agent: 0,
            current_model: String::new(),
            models: Vec::new(),
            model_idx: 0,
            plan_mode: false,
            plan_topic: None,
        };

        let output = format_agents_list_for_root(&state, false, tmp.path()).join("\n");
        assert!(output.contains("project-selectable"));
        assert!(output.contains("selectable=true, subagent=false, default=false"));
        assert!(output.contains("source=project:"));
        assert!(output.lines().any(|line| {
            line.contains("build")
                && line.contains("selectable=false, subagent=false, default=true")
                && line.contains("source=builtin: generated")
        }));
    }

    #[test]
    fn removed_selected_agent_falls_back_to_declared_default() {
        let agents = vec![
            codegg::agent::Agent {
                name: "other".to_string(),
                selectable: true,
                ..Default::default()
            },
            codegg::agent::Agent {
                name: "declared-default".to_string(),
                selectable: true,
                default: true,
                ..Default::default()
            },
        ];

        assert_eq!(
            agent_index_after_reload(&agents, Some("removed-user-agent")),
            1
        );
    }

    #[test]
    fn format_agents_list_shows_primary_and_subagents() {
        let state = AgentState {
            snapshot: None,
            agents: resolve_agents(&Config::default()).unwrap_or_default(),
            current_agent: 0,
            current_model: String::new(),
            models: Vec::new(),
            model_idx: 0,
            plan_mode: false,
            plan_topic: None,
        };
        let lines = format_agents_list(&state, false);
        let text = lines.join("\n");
        assert!(text.contains("Primary agents:"));
        assert!(text.contains("Subagents:"));
    }

    #[test]
    fn format_agent_show_displays_metadata() {
        let lines = format_agent_show("build");
        let text = lines.join("\n");
        assert!(text.contains("name: build"));
        assert!(text.contains("mode:"));
        assert!(text.contains("sources:"));
    }

    #[test]
    fn format_agent_show_unknown_agent() {
        let lines = format_agent_show("nonexistent");
        assert!(lines[0].contains("not found"));
    }

    #[test]
    fn format_agents_validate_reports_ok() {
        let lines = format_agents_validate();
        assert!(lines[0].contains("ok:"));
    }

    #[test]
    fn validate_agent_select_accepts_selectable_subagent() {
        let state = AgentState {
            snapshot: None,
            agents: resolve_agents(&Config::default()).unwrap_or_default(),
            current_agent: 0,
            current_model: String::new(),
            models: Vec::new(),
            model_idx: 0,
            plan_mode: false,
            plan_topic: None,
        };
        // "general" is both selectable and spawnable.
        assert!(validate_agent_select("general", &state).is_ok());
    }

    #[test]
    fn validate_agent_select_rejects_nonselectable_default() {
        let state = AgentState {
            snapshot: None,
            agents: resolve_agents(&Config::default()).unwrap_or_default(),
            current_agent: 0,
            current_model: String::new(),
            models: Vec::new(),
            model_idx: 0,
            plan_mode: false,
            plan_topic: None,
        };
        let error = validate_agent_select("build", &state).unwrap_err();
        assert!(error.contains("not selectable"));
    }

    #[test]
    fn format_agents_list_all_shows_hidden() {
        let state = AgentState {
            snapshot: None,
            agents: resolve_agents(&Config::default()).unwrap_or_default(),
            current_agent: 0,
            current_model: String::new(),
            models: Vec::new(),
            model_idx: 0,
            plan_mode: false,
            plan_topic: None,
        };
        let lines = format_agents_list(&state, true);
        let text = lines.join("\n");
        assert!(
            text.contains("Hidden/system agents:"),
            "Expected 'Hidden/system agents:' section in --all output"
        );
        assert!(
            text.contains("compactor") || text.contains("summary") || text.contains("title"),
            "Expected at least one hidden agent name in output"
        );
    }

    #[test]
    fn validate_agent_select_accepts_hidden_selectable_agent() {
        let hidden_agent = codegg::agent::Agent {
            name: "compaction".to_string(),
            hidden: true,
            selectable: true,
            description: "hidden but selectable".to_string(),
            ..Default::default()
        };
        let state = AgentState {
            snapshot: None,
            agents: vec![hidden_agent],
            current_agent: 0,
            current_model: String::new(),
            models: Vec::new(),
            model_idx: 0,
            plan_mode: false,
            plan_topic: None,
        };
        assert!(validate_agent_select("compaction", &state).is_ok());
    }

    #[test]
    fn format_agent_diff_nonexistent_agent() {
        let lines = format_agent_diff("nonexistent-agent");
        let text = lines.join("\n");
        assert!(
            text.contains("not found"),
            "Expected 'not found' for unknown agent"
        );
    }

    #[test]
    fn format_agents_validate_clean() {
        let lines = format_agents_validate();
        assert!(
            lines[0].starts_with("ok:"),
            "Expected output to start with 'ok:', got: {}",
            lines[0]
        );
    }
}
