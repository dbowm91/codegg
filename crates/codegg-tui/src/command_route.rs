//! Where a resolved command form goes.
//!
//! ADR-0052 (accepted 2026-10-24) gives the daemon the command catalog and
//! splits every command form into exactly two kinds:
//!
//! * a **daemon effect** — the daemon owns the effect and the authoritative
//!   data. The frontend asks the daemon to execute it through
//!   [`CoreRequest::CommandExecute`], and the daemon records the execution as
//!   a canonical `Run`.
//! * a **frontend effect** — the frontend owns it, and the daemon's declared
//!   frontend-action set names the action that serves it.
//!
//! This module is the TUI's side of that split. It answers one question —
//! *where does this form go?* — from the three sources of truth, and it
//! builds the one request a daemon-effect form travels through.
//!
//! The three sources are:
//!
//! * the **catalog** (`codegg_core::command_catalog`) — which forms exist and
//!   what kind each is;
//! * the **declared frontend-action set**
//!   (`codegg_core::frontend_action`) — which action serves a frontend-effect
//!   form;
//! * the **daemon's effect table** (`codegg::core::daemon_commands`) — which
//!   daemon-effect forms the daemon can serve from a scope and an argument.
//!
//! A daemon-effect form the daemon cannot serve yet is
//! [`CommandRoute::NotServed`]: the TUI keeps its local arm, and the
//! classification artifact records the form. The daemon is never asked to
//! guess what a command means.

#[cfg(test)]
#[path = "command_route_tests.rs"]
mod command_route_tests;

use codegg_core::command_catalog::{find_by_command_id, CommandKind};
use codegg_core::frontend_action::{action_for_form, FrontendAction};
use codegg_protocol::core::{
    CommandCatalogScopeDto, CommandExecuteRequestDto, CoreRequest, CoreResponse,
};

/// The refusal's code and reason, recovered from a refused execution.
///
/// A migrated call site sees a refusal wrapped in the command execution's
/// result rather than as a bare error response, so the code and the
/// message have to be recovered from the summary to keep the text a user
/// reads the same as it was before the migration.
///
/// The summary a refusal carries is `"{code}: {reason}"`, and a code never
/// contains a colon, so the first colon is the boundary.
pub fn refusal_parts(result: &codegg_protocol::core::CommandExecuteResultDto) -> (String, String) {
    let line = result
        .lines
        .first()
        .cloned()
        .unwrap_or_else(|| result.summary.clone());
    match line.split_once(": ") {
        Some((code, reason)) => (code.to_string(), reason.to_string()),
        None => (String::new(), line),
    }
}

/// Resolve a command execution to the request the daemon would run.
///
/// The daemon builds the inner request from the scope and the
/// argument, so a test double that answers a command execution answers the
/// **daemon's** request rather than a copy of it. A double that parses the
/// argument itself can drift from the daemon's row; this cannot.
#[cfg(test)]
pub(crate) fn inner_request_for_test(request: &CommandExecuteRequestDto) -> Option<CoreRequest> {
    let ctx = codegg::core::daemon_commands::CommandContext {
        project_id: &request.scope.project_id,
        workspace_id: &request.scope.workspace_id,
        session_id: request.scope.session_id.as_deref(),
        argument: &request.argument,
        authority: None,
        turn_id: None,
    };
    match codegg::core::daemon_commands::build_inner_request(
        &request.command_id,
        &request.form,
        &ctx,
    ) {
        Some(codegg::core::daemon_commands::CommandEffect::Ready(inner)) => Some(*inner),
        _ => None,
    }
}

/// Wrap an inner response the way the daemon's executor does.
///
/// The daemon's executor returns the inner response verbatim, so a double
/// that wraps its answer this way is indistinguishable from the daemon.
#[cfg(test)]
pub(crate) fn command_execute_response_for_test(
    request: &CommandExecuteRequestDto,
    inner: CoreResponse,
) -> CoreResponse {
    CoreResponse::CommandExecute {
        result: codegg_protocol::core::CommandExecuteResultDto {
            run_id: "run-1".to_string(),
            command_id: request.command_id.clone(),
            status: codegg_protocol::core::CommandOutcomeStatusDto::Completed,
            summary: "ok".to_string(),
            lines: Vec::new(),
            report: None,
            started_at_ms: 0,
            completed_at_ms: 1,
            response: serde_json::to_value(&inner).ok(),
        },
    }
}

/// Where one command form goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandRoute {
    /// The daemon owns the effect and serves it.
    DaemonEffect {
        /// The command's stable identity.
        command_id: &'static str,
        /// The argument form.
        form: &'static str,
    },
    /// The frontend owns the effect; the declared action serves it.
    FrontendEffect {
        /// The declared action.
        action: FrontendAction,
    },
    /// Nobody serves the effect yet.
    ///
    /// The TUI keeps its local arm for this form. The classification
    /// artifact records it, so the gap is visible rather than implicit.
    NotServed,
}

/// Split a typed tail into the command's longest declared form and its rest.
///
/// A form is a whitespace-separated selector path, so resolution is a longest
/// declared prefix rather than a positional guess: `/lsp cache clear` resolves
/// `cache clear` and leaves an empty rest, and a tail that matches no declared
/// path keeps the command's empty form. Because the paths come from the
/// catalog, a spelling the catalog does not declare can never be dispatched —
/// which is what makes a folded family safe to introduce before the popup
/// completes its forms.
pub fn split_form<'a>(command_id: &str, tail: &'a str) -> (&'static str, &'a str) {
    let Some(command) = find_by_command_id(command_id) else {
        return ("", tail);
    };
    let tail = tail.trim();
    let mut best: &'static str = "";
    for form in command.forms {
        let path = form.form;
        if path.is_empty() || path.len() <= best.len() {
            continue;
        }
        let matches = tail == path
            || tail
                .strip_prefix(path)
                .is_some_and(|rest| rest.starts_with(char::is_whitespace));
        if matches {
            best = path;
        }
    }
    (best, tail[best.len()..].trim_start())
}

/// The route for one catalog form.
///
/// The decision is made from the catalog's own classification, so a frontend
/// and the daemon can never disagree about what a form is.
pub fn route_for(command_id: &str, form: &str) -> CommandRoute {
    let Some(command) = find_by_command_id(command_id) else {
        return CommandRoute::NotServed;
    };
    let Some(catalog_form) = command.forms.iter().find(|f| f.form == form) else {
        return CommandRoute::NotServed;
    };
    match catalog_form.kind {
        CommandKind::FrontendEffect => match action_for_form(command_id, form) {
            Some(action) => CommandRoute::FrontendEffect { action },
            // A frontend-effect form with no declared action is a defect the
            // frontend-action guard rejects; the route falls back to the
            // local arm rather than to a daemon request.
            None => CommandRoute::NotServed,
        },
        CommandKind::DaemonEffect => {
            if codegg::core::daemon_commands::serves_form(command_id, form) {
                CommandRoute::DaemonEffect {
                    command_id: command.command_id,
                    form: catalog_form.form,
                }
            } else {
                CommandRoute::NotServed
            }
        }
    }
}

/// The scope a command acts in.
///
/// Without an attached session, the active tab supplies the daemon-assigned
/// project and workspace identities. An attached session keeps its own
/// binding and session id; if that binding disagrees with the active tab, the
/// session wins and the mismatch is logged rather than silently choosing.
pub fn scope_for(app: &crate::app::App) -> CommandCatalogScopeDto {
    let session = app.session_state.session.as_ref();
    let tab = app.project_tabs.active();
    if let Some(session) = session {
        if tab.is_some_and(|tab| {
            tab.project_id.as_deref() != Some(session.project_id.as_str())
                || tab.workspace_id.as_deref() != session.workspace_id.as_deref()
        }) {
            tracing::warn!(
                session_id = %session.id,
                "attached session binding differs from the selected project context; using the session binding for command scope"
            );
        }
        CommandCatalogScopeDto {
            project_id: session.project_id.clone(),
            workspace_id: session.workspace_id.clone().unwrap_or_default(),
            session_id: Some(session.id.clone()),
        }
    } else {
        CommandCatalogScopeDto {
            project_id: tab
                .and_then(|tab| tab.project_id.clone())
                .unwrap_or_default(),
            workspace_id: tab
                .and_then(|tab| tab.workspace_id.clone())
                .unwrap_or_default(),
            session_id: None,
        }
    }
}

/// The request that executes a daemon-effect command.
///
/// The daemon builds the inner request from the scope and the argument, so
/// the frontend never supplies one: `command.execute` is the authority to
/// *run* a command, and the daemon re-authorizes the inner request on its
/// own operation.
pub fn command_execute(
    scope: CommandCatalogScopeDto,
    command_id: &str,
    form: &str,
    argument: &str,
) -> CoreRequest {
    CoreRequest::CommandExecute {
        request: CommandExecuteRequestDto {
            scope,
            command_id: command_id.to_string(),
            form: form.to_string(),
            argument: argument.to_string(),
            catalog_version: codegg_core::command_catalog::catalog_version(),
        },
    }
}

/// Send a command to the daemon and unwrap its inner response.
///
/// This is the whole of a migrated command's effect call: the daemon
/// executes the command's effect, and the caller receives the same response
/// it received before the migration, so the presentation code around it does
/// not change.
pub async fn send_command(
    core_client: &std::sync::Arc<dyn codegg::core::CoreClient>,
    scope: CommandCatalogScopeDto,
    command_id: &str,
    form: &str,
    argument: &str,
) -> Result<CoreResponse, codegg::error::AppError> {
    let request = codegg::core::new_request(
        format!("command-{command_id}-{}", uuid::Uuid::new_v4()),
        command_execute(scope, command_id, form, argument),
    );
    let response = core_client.request(request).await?;
    Ok(unwrap_inner_response(response))
}

/// Unwrap a command execution's inner response.
///
/// The daemon's executor returns the inner response verbatim, so a call site
/// that already matches on that response keeps matching on it: the
/// observable outcome of a migrated command does not change.
///
/// A response that carries no inner response — a refusal, or an effect that
/// produced nothing — is returned unchanged.
pub fn unwrap_inner_response(response: CoreResponse) -> CoreResponse {
    let CoreResponse::CommandExecute { result } = &response else {
        return response;
    };
    let Some(inner) = result.response.as_ref() else {
        return response;
    };
    match serde_json::from_value::<CoreResponse>(inner.clone()) {
        Ok(inner) => inner,
        Err(_) => response,
    }
}

/// Unwrap a command execution's inner response, keeping the error.
///
/// The counterpart of [`unwrap_inner_response`] for a call site that matches
/// on the response *and* on the transport error.
pub fn unwrap_inner_result(
    result: Result<CoreResponse, codegg::error::AppError>,
) -> Result<CoreResponse, codegg::error::AppError> {
    Ok(unwrap_inner_response(result?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_daemon_effect_the_daemon_serves_routes_to_the_daemon() {
        assert_eq!(
            route_for("reload", ""),
            CommandRoute::DaemonEffect {
                command_id: "reload",
                form: ""
            }
        );
    }

    #[test]
    fn a_frontend_effect_routes_to_its_declared_action() {
        assert_eq!(
            route_for("exit", ""),
            CommandRoute::FrontendEffect {
                action: FrontendAction::Quit
            }
        );
    }

    #[test]
    fn a_retired_spelling_resolves_to_nothing() {
        // Retired IDs and renamed parent identities have no route.
        for retired in [
            "lsp_doctor",
            "lsp_preview",
            "lsp_preview_apply",
            "lsp_servers",
            "memory_search",
            "memory_remember",
            "chat_read",
            "chat_send",
            "terminal_list",
            "terminal_send",
            "shell_rerun",
            "plugin_disable",
            "plugin_enable",
            "plugin_install",
            "plugin_remove",
            "plugin_info",
            "plugin_doctor",
            "research_open",
            "research_runs",
            "research_show",
            "skill_promote",
            "skill_proposal",
            "skill_proposals",
            "habit_dismiss",
            "plugins",
            "skills",
            "habits",
        ] {
            assert_eq!(
                route_for(retired, ""),
                CommandRoute::NotServed,
                "{retired} must resolve to nothing"
            );
        }
    }

    #[test]
    fn plugin_mutations_route_through_their_family_forms() {
        for form in ["enable", "disable", "remove", "install"] {
            assert_eq!(
                route_for("plugin", form),
                CommandRoute::DaemonEffect {
                    command_id: "plugin",
                    form
                },
                "plugin/{form} must route to the daemon"
            );
        }
    }

    #[test]
    fn split_form_uses_the_catalog_prefix_and_preserves_the_remaining_argument() {
        assert_eq!(
            split_form("skill", "proposal publish proposal-1 global"),
            ("proposal", "publish proposal-1 global")
        );
        assert_eq!(
            split_form("plugin", "info sample plugin"),
            ("info", "sample plugin")
        );
        assert_eq!(
            split_form("research", "show report run-1"),
            ("show", "report run-1")
        );
        assert_eq!(split_form("lsp", "cache clear"), ("cache clear", ""));
        assert_eq!(
            split_form("lsp", "cache clear extra"),
            ("cache clear", "extra")
        );
    }

    #[test]
    fn an_unknown_command_or_form_is_not_served() {
        assert_eq!(route_for("not_a_command", ""), CommandRoute::NotServed);
        assert_eq!(route_for("reload", "not_a_form"), CommandRoute::NotServed);
    }

    #[test]
    fn every_frontend_effect_form_routes_to_a_declared_action() {
        let catalog = codegg_core::command_catalog::the_catalog();
        for command in catalog.commands {
            for form in command.forms {
                if form.kind != CommandKind::FrontendEffect {
                    continue;
                }
                assert!(
                    matches!(
                        route_for(command.command_id, form.form),
                        CommandRoute::FrontendEffect { .. }
                    ),
                    "{} must route to a declared action",
                    command.command_id
                );
            }
        }
    }

    #[test]
    fn the_command_execute_request_carries_the_scope_and_the_argument() {
        let request = command_execute(
            CommandCatalogScopeDto {
                project_id: "project".to_string(),
                workspace_id: "workspace".to_string(),
                session_id: Some("session".to_string()),
            },
            "memory",
            "search",
            "needle",
        );
        match request {
            CoreRequest::CommandExecute { request } => {
                assert_eq!(request.command_id, "memory");
                assert_eq!(request.form, "search");
                assert_eq!(request.argument, "needle");
                assert_eq!(request.scope.session_id.as_deref(), Some("session"));
                assert_eq!(
                    request.catalog_version,
                    codegg_core::command_catalog::catalog_version()
                );
            }
            other => panic!("expected a command execution, got {other:?}"),
        }
    }

    #[test]
    fn an_inner_response_is_unwrapped_and_a_refusal_is_not() {
        let inner = CoreResponse::Error {
            code: "inner".to_string(),
            message: "the inner response".to_string(),
        };
        let wrapped = CoreResponse::CommandExecute {
            result: codegg_protocol::core::CommandExecuteResultDto {
                run_id: "run".to_string(),
                command_id: "policy".to_string(),
                status: codegg_protocol::core::CommandOutcomeStatusDto::Completed,
                summary: "ok".to_string(),
                lines: Vec::new(),
                report: None,
                started_at_ms: 0,
                completed_at_ms: 1,
                response: serde_json::to_value(&inner).ok(),
            },
        };
        let unwrapped = unwrap_inner_response(wrapped);
        assert_eq!(
            serde_json::to_value(&unwrapped).ok(),
            serde_json::to_value(&inner).ok(),
            "the inner response must come back verbatim"
        );

        // A refusal carries no inner response and is returned unchanged.
        let refusal = CoreResponse::Error {
            code: "unknown_command".to_string(),
            message: "no such command".to_string(),
        };
        let unchanged = unwrap_inner_response(refusal.clone());
        assert_eq!(
            serde_json::to_value(&unchanged).ok(),
            serde_json::to_value(&refusal).ok(),
            "a refusal must come back unchanged"
        );
    }
}
