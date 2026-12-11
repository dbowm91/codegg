//! Bus event handling: processes AppEvent variants from the global event bus.

use super::super::app::state::{
    apply_inactive_summary, classify_event, InactiveSummaryKind, RouteDecision,
};
use super::super::app::{App, SessionStatus};
use super::super::components::toast::Toast;
use crate::bus::events::AppEvent;
use codegg::permission::PermissionRequest;
use codegg::util::truncate::truncate_prefix;

/// Handle a batch of bus events. Returns `true` if the UI should re-render.
pub(crate) fn handle_app_event_batch(app: &mut App, events: Vec<AppEvent>) -> bool {
    let mut needs_render = false;
    for event in events {
        needs_render |= handle_routed_event(app, event);
    }
    needs_render
}

pub(crate) fn active_file_tree_refresh_target(
    app: &App,
) -> Option<crate::file_tree_coordinator::FileTreeRefreshTarget> {
    let context = app.project_execution_context().ok()?;
    Some(crate::file_tree_coordinator::FileTreeRefreshTarget {
        root: context.workspace_root,
        tab_id: app.active_tab_id().map(|id| id.to_string()),
        project_id: context.project_id?.to_string(),
        workspace_id: context.workspace_id?.to_string(),
    })
}

const NO_PRIOR_CONTENT: &str = "no prior content";

/// Record one observed file change and arm the debounced Files-tree refresh.
pub(crate) fn record_file_changed(
    app: &mut App,
    path: String,
    action: String,
    old_content: Option<String>,
) -> bool {
    record_file_changed_in_workspace(app, path, action, old_content, None)
}

pub(crate) fn record_file_changed_in_workspace(
    app: &mut App,
    path: String,
    action: String,
    old_content: Option<String>,
    workspace_id: Option<&str>,
) -> bool {
    use crate::app::state::session::{ChangedFile, DiffStatsState};

    if let Some(event_workspace) = workspace_id {
        let bound = active_file_tree_refresh_target(app).map(|target| target.workspace_id);
        if bound.as_deref() != Some(event_workspace) {
            return false;
        }
    }

    let path_buf = std::path::PathBuf::from(&path);
    let generation = if let Some(existing) = app
        .session_state
        .changed_files
        .iter_mut()
        .find(|file| file.path == path_buf)
    {
        let new_gen = existing.diff_state.generation().saturating_add(1);
        existing.action = action.clone();
        existing.diff_preview = Vec::new();
        new_gen
    } else {
        app.session_state.changed_files.push(ChangedFile {
            path: path_buf.clone(),
            action: action.clone(),
            diff_preview: Vec::new(),
            diff_state: DiffStatsState::Pending { generation: 0 },
        });
        0
    };

    let diff_state = match old_content {
        Some(prior) => {
            crate::file_diff::spawn_sidebar_diff_stats(
                app.tui_cmd_tx.clone(),
                app.active_workspace_root()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                path,
                Some(prior),
                generation,
                &mut app.task_registry,
            );
            DiffStatsState::Pending { generation }
        }
        None => DiffStatsState::Skipped {
            generation,
            reason: NO_PRIOR_CONTENT,
        },
    };

    if let Some(row) = app
        .session_state
        .changed_files
        .iter_mut()
        .find(|file| file.path == path_buf)
    {
        row.action = action;
        row.diff_preview = Vec::new();
        row.diff_state = diff_state;
    }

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

    if let Some(target) = active_file_tree_refresh_target(app) {
        app.file_tree_coordinator
            .schedule_file_change_refresh(target, std::time::Instant::now());
    }

    true
}

/// Run the latest due file-change refresh only if its captured tab and
/// canonical workspace still match the active view.
pub(crate) fn service_debounced_file_tree_refresh(app: &mut App, now: std::time::Instant) -> bool {
    let Some(target) = app.file_tree_coordinator.take_due_file_change_refresh(now) else {
        return false;
    };
    if active_file_tree_refresh_target(app).as_ref() != Some(&target) {
        tracing::debug!(
            target: "codegg::tui::events",
            "discarded stale file-change tree refresh"
        );
        return false;
    }
    crate::commands::file_tree::rebuild(app);
    true
}

/// Decide whether the event is allowed to mutate the heavy active view.
/// Returns `true` only when routing classifies the event as
/// `ActiveView` (or for genuine globals). All other routing outcomes
/// receive bounded summary updates or are dropped.
fn handle_routed_event(app: &mut App, event: AppEvent) -> bool {
    let active_tab_id = app.project_tabs.active_tab_id().cloned();
    let active_view_epoch = app.view_switch.active_view_epoch;
    // Event-hint → bounded dashboard refresh.
    // The dashboard marks the affected row (or the whole view) dirty
    // without stealing focus; a count/badge is enough until the user
    // refreshes or descends. Inactive permission/question events only
    // increment the badge — no global modal ever auto-opens.
    if app.dialog_state.workspace_dashboard.is_some() {
        if let Some(project) =
            crate::commands::workspace_dashboard::dashboard_hint_project(app, &event)
        {
            crate::commands::workspace_dashboard::note_dashboard_hint(app, project.as_deref());
        }
    }
    let decision = classify_event(
        &event,
        &app.routing_registry,
        active_tab_id.as_ref(),
        active_view_epoch,
    );
    match decision {
        RouteDecision::ActiveView { .. } | RouteDecision::Global => handle_event_inner(app, event),
        RouteDecision::InactiveSummary { tab_id } => {
            let kind = inactive_kind_for(&event);
            let detail = inactive_detail_for(&event);
            apply_inactive_summary(&mut app.routing_registry, &tab_id, kind, detail.as_deref());
            if matches!(kind, InactiveSummaryKind::PendingPermission) {
                let active_id = app.project_tabs.active_tab_id().cloned();
                if Some(&tab_id) != active_id.as_ref() {
                    app.messages_state.toasts.info(
                        "Permission request in inactive project; switch to that tab to respond.",
                    );
                }
            }
            if matches!(kind, InactiveSummaryKind::PendingQuestion) {
                let active_id = app.project_tabs.active_tab_id().cloned();
                if Some(&tab_id) != active_id.as_ref() {
                    app.messages_state.toasts.info(
                        "Question pending in inactive project; switch to that tab to answer.",
                    );
                }
            }
            true
        }
        RouteDecision::DropDiagnostic { reason } => {
            tracing::debug!(
                target: "codegg::tui::routing",
                ?event,
                reason,
                "dropped event: ownership could not be resolved"
            );
            // `DropDiagnostic` can hide approvals that then time out after 300s without a visible cause.
            let mut surfaced = false;
            match &event {
                AppEvent::PermissionPending { tool, path, .. } => {
                    let target = path
                        .as_deref()
                        .filter(|p| !p.is_empty())
                        .map(|p| format!("{tool} ({p})"))
                        .unwrap_or_else(|| tool.clone());
                    app.messages_state.toasts.warning(&format!(
                        "Approval request for {target} could not be routed to an open \
                         tab; answering it requires reopening that session."
                    ));
                    surfaced = true;
                }
                AppEvent::QuestionPending { .. } => {
                    app.messages_state
                        .toasts
                        .warning("A question is waiting on a session that is not open in any tab.");
                    surfaced = true;
                }
                _ => {}
            }
            surfaced
        }
        RouteDecision::RefreshRequired { reason } => {
            for tab in app.project_tabs.ordered() {
                app.routing_registry
                    .activity_mut(&tab.tab_id)
                    .mark_resync_required();
            }
            tracing::debug!(
                target: "codegg::tui::routing",
                ?event,
                reason,
                "refresh required: resync flag raised"
            );
            true
        }
    }
}

fn inactive_kind_for(event: &AppEvent) -> InactiveSummaryKind {
    match event {
        AppEvent::PermissionPending { .. } => InactiveSummaryKind::PendingPermission,
        AppEvent::QuestionPending { .. } => InactiveSummaryKind::PendingQuestion,
        AppEvent::AgentFinished { .. }
        | AppEvent::TextDelta { .. }
        | AppEvent::ReasoningDelta { .. }
        | AppEvent::ToolCallStarted { .. }
        | AppEvent::ToolResult { .. } => InactiveSummaryKind::UnreadActivity,
        AppEvent::CompactionTriggered { .. }
        | AppEvent::ContextEpochStarted { .. }
        | AppEvent::ContextUpdated { .. }
        | AppEvent::TodoUpdated { .. }
        | AppEvent::GoalUpdated { .. }
        | AppEvent::GoalUsageUpdated { .. }
        | AppEvent::GoalBudgetLimited { .. }
        | AppEvent::GoalCompleted { .. }
        | AppEvent::SubagentStarted { .. }
        | AppEvent::SubagentProgress { .. }
        | AppEvent::SubagentCompleted { .. }
        | AppEvent::SubagentFailed { .. }
        | AppEvent::TestRunStarted { .. }
        | AppEvent::TestRunProgress { .. }
        | AppEvent::TestRunCompleted { .. }
        | AppEvent::RunRerunLinked { .. } => InactiveSummaryKind::StatusUpdate,
        _ => InactiveSummaryKind::StatusUpdate,
    }
}

fn inactive_detail_for(event: &AppEvent) -> Option<String> {
    match event {
        AppEvent::PermissionPending { tool, .. } => Some(format!("permission: {tool}")),
        AppEvent::QuestionPending { .. } => Some("question pending".to_string()),
        AppEvent::ToolResult {
            tool_name, success, ..
        } => Some(format!(
            "tool {}: {}",
            tool_name,
            if *success { "ok" } else { "error" }
        )),
        AppEvent::SubagentCompleted { agent, .. } => Some(format!("subagent {agent} done")),
        AppEvent::SubagentFailed { agent, error, .. } => {
            Some(format!("subagent {agent} failed: {error}"))
        }
        AppEvent::CompactionTriggered { .. } => Some("compaction triggered".to_string()),
        AppEvent::ContextEpochStarted {
            reason, trigger, ..
        } => Some(format!("fresh context epoch ({trigger}/{reason})")),
        AppEvent::TestRunCompleted { status, .. } => Some(format!("test run {status}")),
        AppEvent::RunRerunLinked {
            parent_run_id,
            child_run_id,
            ..
        } => Some(format!("rerun linked: {parent_run_id} -> {child_run_id}")),
        _ => None,
    }
}

fn handle_event_inner(app: &mut App, event: AppEvent) -> bool {
    match event {
        AppEvent::TextDelta {
            delta, session_id, ..
        } => {
            tracing::debug!(
                target: "codegg::tui::events",
                session_id = %session_id,
                delta_len = delta.len(),
                "TextDelta received"
            );
            let delta_str = delta.to_string();
            if delta_str.contains('\n') {
                app.messages_state.messages.finalize_streaming();
            }
            app.add_live_output_delta(&delta_str);
            app.messages_state.messages.add_streaming_token(&delta_str);
            app.streaming_active = true;
            if matches!(app.session_state.session_status, SessionStatus::Working) {
                app.status_bar
                    .set_thinking(true, Some("Thinking...".to_string()));
            }
            true
        }
        AppEvent::ReasoningDelta { delta, .. } => {
            tracing::debug!(target: "codegg::tui::events", "ReasoningDelta received");
            app.messages_state.messages.add_reasoning(delta);
            app.streaming_active = true;
            true
        }
        AppEvent::ToolCallStarted {
            tool_name,
            tool_id,
            arguments,
            ..
        } => {
            tracing::debug!(target: "codegg::tui::events", tool = %tool_name, "ToolCallStarted");
            app.session_state.running_tool = Some(crate::app::state::session::RunningTool::new(
                tool_id.clone(),
                tool_name.clone(),
            ));
            app.messages_state.messages.finalize_streaming();
            app.streaming_active = true;
            match serde_json::from_str::<serde_json::Value>(&arguments) {
                Ok(args_val) => {
                    app.messages_state
                        .messages
                        .add_tool_call(tool_id.clone(), tool_name, args_val);
                    app.messages_state.messages.mark_tool_call_running(&tool_id);
                }
                Err(e) => {
                    tracing::warn!(
                        "Failed to parse tool call arguments for {}: {} (raw: {:?})",
                        tool_name,
                        e,
                        truncate_prefix(&arguments, 200)
                    );
                    app.messages_state.messages.add_tool_call(
                        tool_id.clone(),
                        tool_name,
                        serde_json::Value::Null,
                    );
                    app.messages_state.messages.mark_tool_call_running(&tool_id);
                }
            }
            true
        }
        AppEvent::ToolResult {
            tool_id,
            tool_name: _,
            output,
            success,
            ..
        } => {
            tracing::debug!(
                target: "codegg::tui::events",
                tool_id = %tool_id,
                "ToolResult received"
            );
            let status = if success {
                codegg::session::message::ToolStatus::Completed
            } else {
                codegg::session::message::ToolStatus::Error
            };
            // Matches the daemon path: clear only on an id match, so a late
            // out-of-order result cannot un-track a call still in flight.
            if app
                .session_state
                .running_tool
                .as_ref()
                .is_some_and(|running| running.tool_id == tool_id)
            {
                app.session_state.running_tool = None;
            }
            app.messages_state
                .messages
                .update_tool_call(&tool_id, output, status, None, None, None);
            true
        }
        AppEvent::AgentFinished {
            stop_reason,
            input_tokens,
            output_tokens,
            cached_tokens,
            reasoning_tokens,
            ..
        } => {
            tracing::debug!(
                target: "codegg::tui::events",
                stop_reason = %stop_reason,
                "AgentFinished received"
            );
            if stop_reason != "tool_calls" {
                app.session_state.session_status = SessionStatus::Idle;
                app.prompt_state.pending_send = false;
                app.status_bar.set_thinking(false, None);
                app.streaming_active = false;

                // The turn is over, so any tool call still tracked as running
                // cannot complete. Without this a turn that dies mid-tool-call
                // (provider error, aborted stream) leaves `running_tool` set
                // forever and the header shows a permanent spinner. Mark the
                // orphaned call errored so the transcript is truthful too.
                if let Some(running) = app.session_state.running_tool.take() {
                    app.messages_state.messages.update_tool_call(
                        &running.tool_id,
                        "Tool did not complete: the turn ended before a result arrived."
                            .to_string(),
                        codegg::session::message::ToolStatus::Error,
                        None,
                        None,
                        None,
                    );
                }

                if let (Some(in_tok), Some(out_tok)) = (input_tokens, output_tokens) {
                    app.set_tokens(in_tok as u64, out_tok as u64);
                    if let Some(ct) = cached_tokens {
                        app.session_state.cached_tokens = ct as u64;
                    }
                }
                if let Some(rt) = reasoning_tokens {
                    app.session_state.reasoning_tokens += rt;
                }

                if let Some(ref notif_mgr) = app.notification_manager {
                    let notif_type = crate::components::notification::NotificationType::Success;
                    let body = format!("Agent finished: {}", stop_reason);
                    let mgr = notif_mgr.clone();
                    tokio::task::spawn_blocking(move || {
                        if let Err(e) = mgr.blocking_send_with_config(notif_type, &body) {
                            tracing::warn!("Failed to send notification: {}", e);
                        }
                    });
                }

                app.messages_state.messages.finalize_streaming();

                let tts = app.ui_state.tts.clone();
                if tts.is_speaking()
                    && !matches!(
                        app.ui_state.mode,
                        crate::app::state::AppMode::RemoteCore { .. }
                    )
                {
                    tokio::spawn(async move {
                        if let Err(e) = tts.stop().await {
                            tracing::debug!("TTS stop error: {}", e);
                        }
                    });
                }
            } else if matches!(app.session_state.session_status, SessionStatus::Working) {
                app.status_bar
                    .set_thinking(true, Some("Thinking...".to_string()));
            }
            true
        }
        AppEvent::PermissionPending {
            perm_id,
            tool,
            path,
            args,
            ..
        } => {
            tracing::debug!(
                target: "codegg::tui::events",
                tool = %tool,
                ?path,
                "PermissionPending"
            );
            app.show_permission_dialog(perm_id, PermissionRequest { tool, path, args });
            true
        }
        AppEvent::QuestionPending {
            session_id,
            questions,
            ..
        } => {
            tracing::debug!(
                target: "codegg::tui::events",
                session_id = %session_id,
                "QuestionPending"
            );
            if let Ok(questions_vec) = serde_json::from_str::<
                Vec<crate::components::dialogs::question::QuestionSpec>,
            >(&questions)
            {
                app.show_question_dialog(questions_vec, session_id);
            }
            true
        }
        AppEvent::FileChanged {
            path,
            action,
            old_content,
        } => {
            tracing::debug!(
                target: "codegg::tui::events",
                path = %path,
                action = %action,
                "FileChanged"
            );
            record_file_changed(app, path, action, old_content)
        }
        AppEvent::Error {
            message,
            session_id,
        } => {
            let active_session_id = app
                .session_state
                .session
                .as_ref()
                .map(|session| session.id.as_str());
            if let (Some(event_session_id), Some(active)) =
                (session_id.as_deref(), active_session_id)
            {
                if event_session_id != active {
                    return false;
                }
            }
            tracing::debug!(
                target: "codegg::tui::events",
                message = %message,
                "Error received"
            );
            tracing::error!("Agent error: {}", message);
            app.session_state.session_status = SessionStatus::Error;
            app.status_bar.set_thinking(false, None);
            app.streaming_active = false;
            app.report_turn_error(&message);
            true
        }
        AppEvent::CompactionTriggered {
            tokens_before,
            tokens_after,
            ..
        } => {
            tracing::debug!(target: "codegg::tui::events", "CompactionTriggered");
            let compact_count = app.session_state.compaction_count + 1;
            app.session_state.compaction_count = compact_count;
            let before_str = if tokens_before > 0 {
                format!("~{}k", tokens_before / 1000)
            } else {
                "unknown".to_string()
            };
            let after_str = if tokens_after > 0 {
                format!("~{}k", tokens_after / 1000)
            } else {
                "unknown".to_string()
            };
            app.messages_state
                .toasts
                .info(&format!("Compacted: {} → {} tokens", before_str, after_str));
            true
        }
        AppEvent::ModelChanged { model, complexity } => {
            tracing::debug!(
                target: "codegg::tui::events",
                model = %model,
                complexity = %complexity,
                "ModelChanged received"
            );
            let short = model.split('/').next_back().unwrap_or(&model);
            app.messages_state
                .toasts
                .info(&format!("Routed: {} ({})", short, complexity));
            true
        }
        AppEvent::SubagentStarted { agent, .. } => {
            tracing::debug!(target: "codegg::tui::events", agent = %agent, "SubagentStarted");
            true
        }
        AppEvent::SubagentProgress { agent, .. } => {
            tracing::debug!(target: "codegg::tui::events", agent = %agent, "SubagentProgress");
            true
        }
        AppEvent::SubagentCompleted { agent, .. } => {
            tracing::debug!(target: "codegg::tui::events", agent = %agent, "SubagentCompleted");
            app.messages_state
                .toasts
                .add(Toast::success(&format!("Subagent '{}' completed", agent)));
            if let Some(ref notif_mgr) = app.notification_manager {
                let notif_type = crate::components::notification::NotificationType::Success;
                let body = format!("Subagent '{}' completed", agent);
                let mgr = notif_mgr.clone();
                tokio::task::spawn_blocking(move || {
                    if let Err(e) = mgr.blocking_send_with_config(notif_type, &body) {
                        tracing::warn!("Failed to send notification: {}", e);
                    }
                });
            }
            true
        }
        AppEvent::SubagentFailed { agent, error, .. } => {
            tracing::debug!(
                target: "codegg::tui::events",
                agent = %agent,
                error = %error,
                "SubagentFailed"
            );
            app.messages_state.toasts.add(Toast::error(&format!(
                "Subagent '{}' failed: {}",
                agent, error
            )));
            if let Some(ref notif_mgr) = app.notification_manager {
                let notif_type = crate::components::notification::NotificationType::Error;
                let body = format!("Subagent '{}' failed: {}", agent, error);
                let mgr = notif_mgr.clone();
                tokio::task::spawn_blocking(move || {
                    if let Err(e) = mgr.blocking_send_with_config(notif_type, &body) {
                        tracing::warn!("Failed to send notification: {}", e);
                    }
                });
            }
            true
        }
        AppEvent::ContextUpdated {
            context_tokens,
            context_limit,
            ..
        } => {
            tracing::debug!(
                target: "codegg::tui::events",
                context_tokens,
                context_limit,
                "ContextUpdated"
            );
            app.session_state.context_tokens = context_tokens;
            app.session_state.context_limit = context_limit;
            true
        }
        AppEvent::TodoUpdated {
            session_id: event_session,
            items,
            ..
        } => {
            if let Some(active_id) = app.session_state.session.as_ref().map(|s| s.id.clone()) {
                if event_session == active_id {
                    let entries: Vec<crate::app::TodoEntry> = items
                        .iter()
                        .map(|item| crate::app::TodoEntry {
                            content: item.content.clone(),
                            status: item.status.clone(),
                            priority: item.priority.clone(),
                        })
                        .collect();
                    app.set_todos(entries);
                }
            }
            true
        }
        AppEvent::GoalUpdated {
            session_id: event_session,
            goal,
        } => {
            if let Some(active_id) = app.session_state.session.as_ref().map(|s| s.id.clone()) {
                if event_session == active_id {
                    if let Some(snap) = *goal {
                        app.set_active_goal(Some(snap));
                    } else {
                        app.set_active_goal(None);
                    }
                }
            }
            true
        }
        AppEvent::GoalUsageUpdated {
            session_id: event_session,
            goal_id,
            usage,
            budget,
        } => {
            if let Some(active_id) = app.session_state.session.as_ref().map(|s| s.id.clone()) {
                if event_session == active_id {
                    if let Some(ref mut active) = app.active_goal {
                        if active.id == goal_id {
                            active.usage = usage.clone();
                            active.budget = budget.clone();
                        }
                    }
                }
            }
            true
        }
        AppEvent::GoalBudgetLimited {
            session_id: event_session,
            goal_id,
            reason,
        } => {
            if let Some(active_id) = app.session_state.session.as_ref().map(|s| s.id.clone()) {
                if event_session == active_id {
                    if let Some(ref mut active) = app.active_goal {
                        if active.id == goal_id {
                            active.status = "budget_limited".to_string();
                        }
                    }
                    app.messages_state
                        .toasts
                        .warning(&format!("Goal budget limited: {}", reason));
                }
            }
            true
        }
        AppEvent::GoalCompleted {
            session_id: event_session,
            goal_id,
            evidence,
        } => {
            if let Some(active_id) = app.session_state.session.as_ref().map(|s| s.id.clone()) {
                if event_session == active_id {
                    if let Some(ref mut active) = app.active_goal {
                        if active.id == goal_id {
                            active.status = "complete".to_string();
                        }
                    }
                    app.messages_state
                        .toasts
                        .info(&format!("Goal completed: {}", evidence));
                }
            }
            true
        }
        AppEvent::ContextEpochStarted {
            session_id: event_session,
            reason,
            trigger,
            checkpoint_id,
            work_plan_id,
            ..
        } => {
            if let Some(active_id) = app.session_state.session.as_ref().map(|s| s.id.clone()) {
                if event_session == active_id {
                    let plan_part = work_plan_id
                        .as_deref()
                        .map(|id| format!(" plan {id}"))
                        .unwrap_or_default();
                    app.messages_state.toasts.info(&format!(
                        "Fresh context epoch ({trigger}/{reason}) checkpoint {checkpoint_id}{plan_part}"
                    ));
                }
            }
            true
        }
        AppEvent::PluginUiEffect {
            session_id,
            plugin_id,
            invocation_id: _,
            effect,
        } => {
            let current_session = app
                .session_state
                .session
                .as_ref()
                .map(|s| s.id.as_str())
                .unwrap_or_default();
            let matches_session = session_id
                .as_deref()
                .map(|sid| sid == current_session)
                .unwrap_or(true);
            if matches_session {
                let _ = app.apply_plugin_ui_effect(effect, Some(&plugin_id));
            }
            true
        }
        _ => {
            tracing::debug!(target: "codegg::tui::events", "unhandled bus event");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::state::routing::{RouteDecision, RoutingRegistry};
    use crate::app::state::ProjectTabId;
    use crate::bus::events::AppEvent;

    #[test]
    fn an_error_reaches_the_row_before_any_session_is_adopted() {
        let mut app = make_app_with_two_tabs();
        app.session_state.session = None;
        assert!(
            handle_event_inner(
                &mut app,
                AppEvent::Error {
                    session_id: Some("still-being-created".into()),
                    message: "agents are not permitted".into(),
                },
            ),
            "a failure in the window before a session is adopted is still shown"
        );
        assert_eq!(
            app.session_state.last_error.as_deref(),
            Some("agents are not permitted")
        );
    }

    fn make_app_with_two_tabs() -> App {
        use crate::app::state::project_tabs::ProjectTabState;
        let mut app = App::new_for_testing(
            std::path::PathBuf::from("/tmp/test")
                .to_string_lossy()
                .into_owned(),
        );
        let active_id = app
            .project_tabs
            .active_tab_id()
            .cloned()
            .expect("compat tab");
        // Inject a second tab
        let second_id = ProjectTabId::new();
        let mut second = ProjectTabState::empty(second_id.clone(), "secondary".into());
        second.project_id = Some("p-other".into());
        second.workspace_id = Some("w-other".into());
        second.session_id = Some("s-other".into());
        app.project_tabs.add_and_activate(second);
        // Restore primary as active and update its session id.
        let _ = app.project_tabs.set_active(&active_id);
        // Register both sessions with the routing registry.
        app.routing_registry
            .register_open_session(active_id.clone(), "s-primary".into());
        app.routing_registry
            .register_open_session(second_id, "s-other".into());
        app
    }

    #[test]
    fn inactive_text_delta_updates_summary_only() {
        let app = make_app_with_two_tabs();
        let active_id = app.project_tabs.active_tab_id().cloned().unwrap();
        let other_tab = app
            .project_tabs
            .ordered()
            .iter()
            .find(|t| t.tab_id != active_id)
            .map(|t| t.tab_id.clone())
            .expect("at least one inactive tab");
        let decision = classify_event(
            &AppEvent::TextDelta {
                session_id: "s-other".into(),
                delta: "hi".into(),
            },
            &app.routing_registry,
            Some(&active_id),
            app.view_switch.active_view_epoch,
        );
        assert_eq!(
            decision,
            RouteDecision::InactiveSummary {
                tab_id: other_tab.clone()
            }
        );
    }

    #[test]
    fn stale_view_epoch_drops_per_session_events() {
        let mut registry = RoutingRegistry::new();
        let tid = ProjectTabId::new();
        registry.register_open_session(tid.clone(), "s1".into());
        let event = AppEvent::TextDelta {
            session_id: "s1".into(),
            delta: "hi".into(),
        };
        let good = classify_event(&event, &registry, Some(&tid), 7);
        assert_eq!(
            good,
            RouteDecision::ActiveView {
                tab_id: tid.clone()
            }
        );
    }

    #[test]
    fn unknown_session_dropped() {
        let registry = RoutingRegistry::new();
        let tid = ProjectTabId::new();
        let event = AppEvent::TextDelta {
            session_id: "ghost".into(),
            delta: "x".into(),
        };
        let decision = classify_event(&event, &registry, Some(&tid), 7);
        match decision {
            RouteDecision::DropDiagnostic { .. } => {}
            other => panic!("expected drop diagnostic, got {other:?}"),
        }
    }
}

#[cfg(test)]
mod workspace_scoped_file_change_tests {
    use super::{record_file_changed, record_file_changed_in_workspace};
    use crate::app::App;
    use std::path::Path;
    use std::time::Instant;

    const BOUND_WORKSPACE: &str = "workspace-a";
    const FOREIGN_WORKSPACE: &str = "workspace-b";

    fn app_bound_to(workspace: &str) -> App {
        let mut app = App::new_for_testing("/tmp".into());
        app.project_tabs.set_active_identities(
            Some("project-c004".into()),
            Some(workspace.to_string()),
            Some("session-c004".into()),
        );
        app
    }

    #[test]
    fn a_foreign_workspace_change_records_no_row_and_arms_no_refresh() {
        let mut app = app_bound_to(BOUND_WORKSPACE);

        assert!(
            !record_file_changed_in_workspace(
                &mut app,
                "foreign/secret.txt".into(),
                "Modified".into(),
                None,
                Some(FOREIGN_WORKSPACE),
            ),
            "a foreign change is refused so the caller requests no redraw"
        );
        assert!(
            !app.session_state
                .changed_files
                .iter()
                .any(|file| file.path == Path::new("foreign/secret.txt")),
            "another workspace's path never enters this session's changed files"
        );
        assert!(
            app.file_tree_coordinator
                .file_change_refresh_delay(Instant::now())
                .is_none(),
            "another workspace's change arms no Files-tree refresh"
        );
    }

    #[test]
    fn the_bound_workspace_change_records_the_row_and_arms_the_refresh() {
        let mut app = app_bound_to(BOUND_WORKSPACE);

        assert!(record_file_changed_in_workspace(
            &mut app,
            "mine/lib.rs".into(),
            "Modified".into(),
            None,
            Some(BOUND_WORKSPACE),
        ));
        assert!(app
            .session_state
            .changed_files
            .iter()
            .any(|file| file.path == Path::new("mine/lib.rs")));
        assert!(app
            .file_tree_coordinator
            .file_change_refresh_delay(Instant::now())
            .is_some());
    }

    #[test]
    fn an_identity_less_change_applies_without_a_bound_workspace() {
        let mut app = App::new_for_testing("/tmp".into());

        assert!(record_file_changed(
            &mut app,
            "notes/todo.md".into(),
            "Created".into(),
            None,
        ));
        assert!(app
            .session_state
            .changed_files
            .iter()
            .any(|file| file.path == Path::new("notes/todo.md")));
    }
}
