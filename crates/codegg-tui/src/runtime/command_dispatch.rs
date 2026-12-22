//! Command dispatch: routes TuiCommand variants to handler functions.
//!
//! This is intentionally the single runtime entry point. The match is grouped
//! by existing domain handlers (sessions, project/projection, prompt/turn,
//! plugin UI, shell/terminal, and diagnostics) rather than introducing a
//! second router. Request variants start bounded work; completion variants
//! synchronously apply typed results and retain their existing stale/context
//! guards.

use super::super::app::state::session::GitSidebarInfo;
use super::super::app::state::DurableModelSelection;
use super::super::app::{send_tui, App, TuiCommand};
use crate::components::hint_line::HintLine;

use super::super::commands::agents::{apply_asset_refresh_finished, start_refresh_assets};
use super::super::commands::diagnostics::{
    apply_doctor_result, handle_tool_contracts, start_run_doctor,
};
use super::super::commands::goals::{
    apply_goal_operation_finished, apply_session_state_refreshed, handle_goal_budget,
    handle_goal_from_file, handle_goal_set, handle_goal_simple, start_goal_checkpoint,
    start_goal_show, start_refresh_session_state,
};
use super::super::commands::interactive_terminal::{
    apply_terminal_attach_finished, apply_terminal_create_finished, apply_terminal_list_finished,
    apply_terminal_op_finished, apply_terminal_resume_finished, handle_terminal_show,
};
use super::super::commands::memory::{
    apply_habit_result, apply_memory_result, start_habit_dismiss, start_habit_list,
    start_memory_forget, start_memory_remember, start_memory_search, start_memory_summary,
};
use super::super::commands::plugins::{
    apply_plugin_command_finished, apply_plugin_ui_effect, start_plugin_command,
};
use super::super::commands::project_catalog::{
    apply_project_catalog_refreshed, start_refresh_project_catalog,
};
use super::super::commands::project_init::{
    start_project_init_draft, start_project_init_publish, start_project_init_refresh,
};
use super::super::commands::provider_connections::start_connection_lifecycle;
use super::super::commands::research::{
    apply_research_run_loaded, apply_research_runs_loaded, apply_research_section_loaded,
    start_research_list_runs, start_research_load_run, start_research_load_section,
};
use super::super::commands::security::{
    handle_security_review_finished, handle_security_review_run,
};
use super::super::commands::sessions::{
    apply_export_session_finished, apply_session_messages_loaded, apply_session_mutation_finished,
    apply_sessions_reloaded, apply_share_session_finished, apply_template_session_created,
    apply_tree_dialog_loaded, apply_unshare_session_finished, start_archive_session,
    start_bulk_archive, start_bulk_delete, start_bulk_export, start_create_from_template,
    start_delete_session, start_export_session, start_fork_session, start_load_session_messages,
    start_open_tree_dialog, start_reload_sessions, start_rename_session, start_session_launch,
    start_share_session, start_undo_delete, start_unshare_session,
};
use super::super::commands::shell::{
    handle_run_human_shell, handle_shell_event, handle_shell_expand, handle_shell_include,
    handle_shell_kill, handle_shell_list, handle_shell_rerun, handle_shell_show,
};
use super::super::commands::tasks::{
    apply_notification_sent, apply_subagent_spawn_finished, apply_task_operation_finished,
    apply_tasks_listed, handle_file_diff_stats_ready, handle_open_diff_dialog,
    handle_spawn_subagent, start_list_tasks, start_send_notification, start_task_schedule,
};
use super::super::commands::test::{apply_test_run_finished, start_test_run};

use codegg::protocol::core::{CoreRequest, CoreResponse};

pub(crate) async fn dispatch_tui_command(app: &mut App, cmd: TuiCommand) {
    match cmd {
        TuiCommand::ProjectAgentTrustRead {
            request_id,
            workspace_id,
        } => {
            super::super::commands::agent_trust::start_project_agent_trust_read(
                app,
                request_id,
                workspace_id,
            );
        }
        TuiCommand::ProjectAgentTrustLoaded {
            request_id,
            workspace_id,
            state,
            error,
        } => {
            super::super::commands::agent_trust::apply_project_agent_trust_loaded(
                app,
                request_id,
                workspace_id,
                state,
                error,
            );
        }
        TuiCommand::ProjectAgentTrustRecord {
            request_id,
            workspace_id,
            allowed,
        } => {
            super::super::commands::agent_trust::start_project_agent_trust_record_request(
                app,
                request_id,
                workspace_id,
                allowed,
            );
        }
        TuiCommand::ProjectAgentTrustRecorded {
            request_id,
            workspace_id,
            state,
            error,
        } => {
            super::super::commands::agent_trust::apply_project_agent_trust_recorded(
                app,
                request_id,
                workspace_id,
                state,
                error,
            );
        }
        TuiCommand::ProjectInitDraft => {
            start_project_init_draft(app);
        }
        TuiCommand::ProjectInitDraftFinished { draft, error } => {
            if let Some(error) = error {
                app.messages_state.toasts.error(&error);
                record_completion_message(app, &error);
            } else if let Some(draft) = draft {
                let mut lines = vec![
                    format!(
                        "Operation: {:?} {}",
                        draft.operation, draft.target_relative_path
                    ),
                    String::new(),
                    "Proposed AGENTS.md:".into(),
                ];
                lines.extend(draft.candidate_markdown.lines().map(str::to_owned));
                lines.push(String::new());
                lines.push("Diff:".into());
                lines.extend(draft.unified_diff.lines().map(str::to_owned));
                if !draft.evidence.is_empty() {
                    lines.push(String::new());
                    lines.push("Evidence:".into());
                    lines.extend(draft.evidence.iter().map(|item| {
                        format!("- [{}] {} — {}", item.confidence, item.source, item.fact)
                    }));
                }
                lines.extend(
                    draft
                        .diagnostics
                        .iter()
                        .map(|item| format!("Diagnostic: {} — {}", item.source, item.message)),
                );
                app.dialog_state.project_init_draft = Some(draft);
                app.open_info_dialog(
                    crate::components::dialogs::info::InfoType::ProjectInit,
                    lines,
                );
                if let Some(dialog) = app
                    .focus_manager
                    .dialog_mut_any::<crate::components::dialogs::info::InfoDialog>()
                {
                    dialog.set_custom_footer(HintLine::from_items(&[
                        ("a", "publish"),
                        ("Esc", "cancel"),
                    ]));
                }
            }
        }
        TuiCommand::ProjectInitPublish {
            project_id,
            workspace_id,
            draft_token,
        } => {
            start_project_init_publish(app, project_id, workspace_id, draft_token);
        }
        TuiCommand::ProjectInitPublishFinished {
            project_id,
            workspace_id,
            error,
        } => {
            if let Some(error) = error {
                app.messages_state.toasts.error(&error);
                record_completion_message(app, &error);
            } else {
                let message = "AGENTS.md published; refreshing project instructions for future turns (active turns remain pinned)";
                app.messages_state.toasts.success(message);
                record_completion_message(app, message);
                start_project_init_refresh(app, project_id, workspace_id);
            }
        }
        TuiCommand::RefreshAssets => {
            start_refresh_assets(app);
        }
        TuiCommand::AssetRefreshFinished { report, error } => {
            apply_asset_refresh_finished(app, report, error);
            app.refresh_project_command_registry();
        }
        TuiCommand::PermissionResponseFinished { error } => {
            if let Some(error) = error {
                app.messages_state.toasts.error(&error);
                record_completion_message(app, &error);
            }
        }
        TuiCommand::LspPreviewApplyFinished {
            session_id,
            result,
            error,
        } => {
            if app.active_session_id() != Some(session_id.as_str()) {
                return;
            }
            match (result, error) {
                (Some(result), None) => {
                    if let Some(tool) = app.lsp_tool.as_ref() {
                        tool.mark_preview_applied(&result.preview_id);
                    }
                    let mut message = format!(
                        "Applied {} patch(es) for preview {}.\nCheckpoint: {}\nFiles: {}",
                        result.written_files.len(),
                        result.preview_id,
                        result.checkpoint_id,
                        result.written_files.join(", ")
                    );
                    if !result.synchronization_errors.is_empty() {
                        message.push_str(&format!(
                            "\nLSP synchronization warnings: {}",
                            result.synchronization_errors.join("; ")
                        ));
                    }
                    app.messages_state.toasts.info(&message);
                    record_completion_message(app, &message);
                }
                (_, Some(error)) => {
                    let message = format!("LSP preview apply blocked: {error}");
                    app.messages_state.toasts.info(&message);
                    record_completion_message(app, &message);
                }
                _ => {
                    let message = "LSP preview apply did not return a result";
                    app.messages_state.toasts.info(message);
                    record_completion_message(app, message);
                }
            }
        }
        TuiCommand::DeleteSession { session_id } => {
            start_delete_session(app, session_id);
        }
        TuiCommand::ArchiveSession {
            session_id,
            unarchive,
        } => {
            start_archive_session(app, session_id, unarchive);
        }
        TuiCommand::ForkSession { session_id } => {
            start_fork_session(app, session_id);
        }
        TuiCommand::LspStatusRefreshRequested => {
            crate::commands::diagnostics::refresh_lsp_status(app);
        }
        TuiCommand::LspStatusRefreshed { status } => {
            app.lsp_status_cache = status;
        }
        TuiCommand::LspStatusDetailRequested => {
            crate::commands::diagnostics::request_lsp_status_detail(app);
        }
        TuiCommand::LspErrorsRequested { server_id } => {
            crate::commands::diagnostics::request_lsp_server_status(app, "errors", Some(server_id));
        }
        TuiCommand::LspServersRequested => {
            crate::commands::diagnostics::request_lsp_server_status(app, "servers", None);
        }
        TuiCommand::LspCapabilitiesRequested { server_id } => {
            crate::commands::diagnostics::request_lsp_server_status(
                app,
                "capabilities",
                Some(server_id),
            );
        }
        TuiCommand::LspRestartRequested { server_id } => {
            crate::commands::diagnostics::request_lsp_restart(app, server_id);
        }
        TuiCommand::LspControlRequested { form, argument } => {
            crate::commands::diagnostics::request_lsp_control(app, form, argument)
        }
        TuiCommand::LspWorkflowRequested { form, argument } => {
            crate::commands::diagnostics::request_lsp_workflow(app, form, argument)
        }
        TuiCommand::LspStatusDetailLoaded { detail } => {
            let text = detail.unwrap_or_else(|| "No LSP server connected".to_string());
            app.show_short_or_info(
                crate::components::dialogs::info::InfoType::Context,
                text.split('\n').map(str::to_owned).collect(),
            );
        }
        TuiCommand::NodeTelemetryRequested => {
            crate::commands::diagnostics::request_node_telemetry(app);
        }
        TuiCommand::NodeTelemetryLoaded { nodes, error } => match error {
            Some(error) => {
                app.messages_state.toasts.warning(&error);
                record_completion_message(app, &error);
            }
            None => {
                let text = crate::commands::diagnostics::format_node_telemetry(&nodes);
                app.show_short_or_info(
                    crate::components::dialogs::info::InfoType::Stats,
                    text.split('\n').map(str::to_owned).collect(),
                );
            }
        },
        TuiCommand::ShareSession { session_id } => {
            start_share_session(app, session_id);
        }
        TuiCommand::UnshareSession { session_id } => {
            start_unshare_session(app, session_id);
        }
        TuiCommand::ExportSession { session_id } => {
            start_export_session(app, session_id);
        }
        TuiCommand::RenameSession {
            session_id,
            new_title,
        } => {
            start_rename_session(app, session_id, new_title);
        }
        TuiCommand::BulkDelete { session_ids } => {
            start_bulk_delete(app, session_ids);
        }
        TuiCommand::BulkArchive {
            session_ids,
            unarchive,
        } => {
            start_bulk_archive(app, session_ids, unarchive);
        }
        TuiCommand::BulkExport { session_ids } => {
            start_bulk_export(app, session_ids);
        }
        TuiCommand::ReloadSessions => {
            start_reload_sessions(app);
        }
        TuiCommand::RefreshProjectCatalog => {
            start_refresh_project_catalog(app);
        }
        TuiCommand::ProjectCatalogRefreshed {
            request_id,
            supported,
            entries,
            truncated,
            error,
        } => {
            apply_project_catalog_refreshed(app, request_id, supported, entries, truncated, error);
        }
        TuiCommand::PolicySnapshotRequested {
            request_id: _,
            reason,
        } => {
            super::super::commands::policy::start_snapshot_refresh(app, reason);
        }
        TuiCommand::PolicySnapshotLoaded {
            request_id,
            reason,
            preference,
            snapshot,
            error,
        } => {
            super::super::commands::policy::apply_snapshot_loaded(
                app, request_id, reason, preference, snapshot, error,
            );
        }
        TuiCommand::PolicyUpdateFinished {
            request_id,
            preference,
            snapshot,
            error,
        } => {
            super::super::commands::policy::apply_policy_updated(
                app, request_id, preference, snapshot, error,
            );
        }
        TuiCommand::ReasoningPreferenceUpdated {
            request_id,
            preference,
            previous,
            error,
        } => {
            super::super::commands::reasoning::apply_preference_updated(
                app, request_id, preference, previous, error,
            );
        }
        TuiCommand::ReasoningPreferenceLoaded {
            request_id,
            preference,
            error,
        } => {
            super::super::commands::reasoning::apply_preference_loaded(
                app, request_id, preference, error,
            );
        }
        TuiCommand::RefreshPresence { project_id } => {
            super::super::commands::presence::start_refresh_presence(
                app,
                project_id,
                super::super::commands::presence::PresenceRefresh::User,
            );
        }
        TuiCommand::PresenceSnapshotLoaded {
            request_id,
            project_id,
            snapshot,
            error,
            unauthorized,
            unsupported,
            reconnect_epoch,
        } => {
            super::super::commands::presence::apply_presence_snapshot_loaded(
                app,
                super::super::commands::presence::PresenceSnapshotCompletion {
                    request_id,
                    project_id,
                    snapshot,
                    error,
                    unauthorized,
                    unsupported,
                    reconnect_epoch,
                },
            );
        }
        TuiCommand::PresenceHint { project_id } => {
            // Liveness hint only: flag for a bounded re-fetch when the
            // project is not already loading. No task per hint.
            if app.presence.note_hint(&project_id) {
                // Only auto-refresh the active project to avoid a
                // background storm across inactive tabs. Inactive tabs
                // refresh on foreground.
                let is_active = app.active_project_id() == Some(project_id.as_str());
                if is_active {
                    super::super::commands::presence::start_refresh_presence(
                        app,
                        project_id,
                        super::super::commands::presence::PresenceRefresh::Hint,
                    );
                }
            }
        }
        TuiCommand::StartObserve {
            project_id,
            session_id,
        } => {
            super::super::commands::observe::start_observe(app, project_id, session_id);
        }
        TuiCommand::ObserveSubscribed {
            request_id,
            project_id,
            session_id,
            subscription_id,
            cursor,
            projection,
            error,
            unauthorized,
            unsupported,
            reconnect_epoch,
        } => {
            super::super::commands::observe::apply_observe_subscribed(
                app,
                super::super::commands::observe::ObserveSubscribedCompletion {
                    request_id,
                    project_id,
                    session_id,
                    subscription_id,
                    cursor,
                    projection,
                    error,
                    unauthorized,
                    unsupported,
                    reconnect_epoch,
                },
            );
        }
        TuiCommand::ObserveResumed {
            request_id,
            project_id,
            session_id,
            subscription_id,
            cursor,
            projection,
            replay,
            last_delivered_seq,
            error,
            unauthorized,
            unsupported,
            capabilities,
            reconnect_epoch,
        } => {
            super::super::commands::observe::apply_observe_resumed(
                app,
                request_id,
                project_id,
                session_id,
                subscription_id,
                cursor,
                projection,
                replay,
                last_delivered_seq,
                error,
                unauthorized,
                unsupported,
                capabilities,
                reconnect_epoch,
            );
        }
        TuiCommand::StopObserving => {
            super::super::commands::observe::stop_observing(app);
        }
        TuiCommand::ObserveUnsubscribed { .. } => {
            // Best-effort unsubscribe completion; no state to apply
            // (reducer already cleared on stop). Ignored when stale.
        }
        TuiCommand::PrimaryProjectionSubscribed {
            request_id,
            project_id,
            session_id,
            tab_id,
            subscription_id,
            cursor,
            projection,
            error,
            unsupported,
        } => {
            super::super::commands::primary_projection::apply_subscribed(
                app,
                super::super::commands::primary_projection::PrimaryProjectionCompletion {
                    request_id,
                    project_id,
                    session_id,
                    tab_id,
                    subscription_id,
                    cursor,
                    projection,
                    error,
                    unsupported,
                },
            );
        }
        TuiCommand::RefreshChat { project_id } => {
            super::super::commands::chat::start_chat_history(app, project_id);
        }
        TuiCommand::SubagentTranscriptPage {
            request_id,
            route,
            tab_id,
            run_id,
            from_ordinal,
            page,
            error,
            error_code,
        } => {
            super::super::commands::transcript_follow::apply_page(
                app,
                super::super::commands::transcript_follow::TranscriptPageCompletion {
                    request_id,
                    route,
                    tab_id,
                    run_id,
                    from_ordinal,
                    page,
                    error,
                    error_code,
                },
            );
        }
        TuiCommand::SubagentTranscriptPass { tab_id } => {
            super::super::commands::transcript_follow::continue_pass(
                app,
                &crate::app::state::center_tabs::SubagentTabId::new(tab_id),
            );
        }
        TuiCommand::ChatHistoryLoaded {
            request_id,
            project_id,
            channel_id,
            messages,
            next_cursor,
            truncated,
            retention_floor_seq,
            error,
            unauthorized,
            unsupported,
            reconnect_epoch,
        } => {
            app.apply_chat_history(
                request_id,
                project_id,
                channel_id,
                messages,
                next_cursor,
                truncated,
                retention_floor_seq,
                error,
                unauthorized,
                unsupported,
                reconnect_epoch,
            );
        }
        TuiCommand::ChatHistoryOlderLoaded {
            request_id,
            project_id,
            channel_id,
            messages,
            has_older,
            retention_floor_seq,
            error,
            reconnect_epoch,
        } => {
            crate::commands::chat::apply_chat_history_older_loaded(
                app,
                request_id,
                project_id,
                channel_id,
                messages,
                has_older,
                retention_floor_seq,
                error,
                reconnect_epoch,
            );
        }
        TuiCommand::ChatSyncLoaded {
            request_id,
            project_id,
            channel_id,
            messages,
            next_cursor,
            resync_required,
            retention_floor_seq,
            error,
            unauthorized,
            unsupported,
            reconnect_epoch,
        } => {
            app.apply_chat_sync(
                request_id,
                project_id,
                channel_id,
                messages,
                next_cursor,
                resync_required,
                retention_floor_seq,
                error,
                unauthorized,
                unsupported,
                reconnect_epoch,
            );
        }
        TuiCommand::ChatMessageSent {
            request_id: _,
            project_id,
            channel_id,
            message,
            duplicate,
            draft,
            error,
            unauthorized,
            unsupported,
            reconnect_epoch,
        } => {
            app.apply_chat_sent(
                project_id,
                channel_id,
                message,
                duplicate,
                draft,
                error,
                unauthorized,
                unsupported,
                reconnect_epoch,
            );
        }
        TuiCommand::ChatEditFinished {
            request_id: _,
            project_id,
            channel_id,
            message,
            message_id: _,
            error,
            unauthorized,
            unsupported,
            reconnect_epoch,
        } => {
            app.apply_chat_edit(
                project_id,
                channel_id,
                message,
                error,
                unauthorized,
                unsupported,
                reconnect_epoch,
            );
        }
        TuiCommand::ChatRedactFinished {
            request_id: _,
            project_id,
            channel_id,
            message_id,
            revision,
            error,
            unauthorized,
            unsupported,
            reconnect_epoch,
        } => {
            app.apply_chat_redact(
                project_id,
                channel_id,
                message_id,
                revision,
                error,
                unauthorized,
                unsupported,
                reconnect_epoch,
            );
        }
        TuiCommand::ChatReadMarkerSet {
            project_id,
            channel_id,
            last_read_seq,
            error,
        } => {
            app.apply_chat_read(project_id, channel_id, last_read_seq, error);
        }
        TuiCommand::ChatComposingLoaded {
            request_id: _,
            project_id,
            channel_id,
            composing,
            error,
            unauthorized,
            unsupported,
            reconnect_epoch,
        } => {
            app.apply_chat_composing(
                project_id,
                channel_id,
                composing,
                error,
                unauthorized,
                unsupported,
                reconnect_epoch,
            );
        }
        TuiCommand::ChatHint {
            project_id,
            channel_id,
        } => {
            // Liveness hint only: flag for a bounded re-fetch when the
            // project is not already loading. No task per hint.
            // Workspace selection owns the target while active.
            if app.chat.note_hint(&project_id) {
                let is_target =
                    app.chat_target_project_id().as_deref() == Some(project_id.as_str());
                if is_target {
                    super::super::commands::chat::start_chat_history(app, project_id);
                } else {
                    let _ = channel_id;
                }
            }
        }
        TuiCommand::ChatActionListLoaded {
            request_id,
            project_id,
            channel_id,
            actions,
            error,
            unauthorized,
            unsupported,
            reconnect_epoch,
        } => {
            app.apply_chat_action_list(
                request_id,
                project_id,
                channel_id,
                actions,
                error,
                unauthorized,
                unsupported,
                reconnect_epoch,
            );
        }
        TuiCommand::ChatActionHint {
            project_id,
            channel_id,
            message_id,
        } => {
            // Action liveness hint: flag for a bounded action re-fetch
            // when the project is the chat target; otherwise mark resync.
            // Workspace selection owns the target while active.
            if app.chat.note_hint(&project_id) {
                let is_target =
                    app.chat_target_project_id().as_deref() == Some(project_id.as_str());
                if is_target {
                    super::super::commands::chat::start_chat_action_list(
                        app,
                        project_id,
                        Some(message_id),
                    );
                } else {
                    let _ = channel_id;
                }
            }
        }
        TuiCommand::OpenTreeDialog => {
            start_open_tree_dialog(app);
        }
        TuiCommand::PreviewImport { source } => {
            super::super::commands::import::start_preview_import(app, source);
        }
        TuiCommand::ConfirmImport { source } => {
            super::super::commands::import::start_confirm_import(app, source);
        }
        TuiCommand::CreateFromTemplate { key, template } => {
            start_create_from_template(app, key, template);
        }
        TuiCommand::LoadSessionMessages { session_id } => {
            start_load_session_messages(app, session_id);
        }
        TuiCommand::RefreshSessionState { session_id } => {
            start_refresh_session_state(app, session_id);
        }
        TuiCommand::McpServersLoaded {
            request_id,
            session_id,
            snapshot,
        } => {
            super::super::commands::mcp_sidebar::apply_mcp_servers_loaded(
                app, request_id, session_id, snapshot,
            );
        }
        TuiCommand::SnippetsLoaded { purpose, result } => {
            super::super::commands::snippet::apply_snippets_loaded(app, purpose, result);
        }
        TuiCommand::SnippetWriteFinished { outcome } => {
            super::super::commands::snippet::apply_write_finished(app, outcome);
        }
        TuiCommand::SnippetLibraryFinished { outcome } => {
            super::super::commands::snippet::apply_library_finished(app, outcome);
        }
        TuiCommand::SkillCatalogueLoaded {
            request_id,
            session_id,
            project_id,
            catalogue,
        } => {
            super::super::commands::skills_sidebar::apply_skills_catalogue_loaded(
                app, request_id, session_id, project_id, catalogue,
            );
        }
        TuiCommand::SpawnSubagent { agent_name, prompt } => {
            handle_spawn_subagent(app, agent_name, prompt);
        }
        TuiCommand::UndoDelete { session_id } => {
            start_undo_delete(app, session_id);
        }
        TuiCommand::ListTasks => {
            start_list_tasks(app);
        }
        TuiCommand::UpdateModels {
            models,
            capabilities,
        } => {
            // Recorded first, so no row is drawn without its level.
            for (model, capability) in capabilities {
                app.record_reasoning_capability(
                    crate::components::dialogs::model::bare_model_id(&model),
                    Some(capability),
                );
            }
            // The mounted box is a clone, so both instances take it.
            {
                let capabilities = app.ui_state.reasoning_capabilities.clone();
                let loaded = models.clone();
                let dialog = &mut app.dialog_state.model_dialog;
                dialog.set_capabilities(capabilities.clone());
                dialog.set_capabilities_loaded(loaded.clone());
                app.focus_manager
                    .with_dialog_mut::<crate::components::dialogs::model::ModelDialog, _>(
                        crate::components::component::DialogType::Model,
                        move |mounted| {
                            mounted.set_capabilities(capabilities);
                            mounted.set_capabilities_loaded(loaded);
                        },
                    );
            }
            app.set_models(models);
        }
        TuiCommand::TaskSchedule {
            interval_secs,
            message,
        } => {
            start_task_schedule(app, interval_secs, message);
        }
        TuiCommand::MemorySummary { command_id, form } => {
            start_memory_summary(app, command_id, form);
        }
        TuiCommand::MemorySearch { query } => {
            start_memory_search(app, query);
        }
        TuiCommand::MemoryRemember { text } => {
            start_memory_remember(app, text);
        }
        TuiCommand::MemoryForget { id } => {
            start_memory_forget(app, id);
        }
        TuiCommand::HabitList { ready_only } => {
            start_habit_list(app, ready_only);
        }
        TuiCommand::HabitDismiss { id } => {
            start_habit_dismiss(app, id);
        }
        TuiCommand::SkillPromotionFinished {
            action,
            response,
            error,
        } => {
            crate::commands::promotion::apply_skill_promotion_finished(
                app, action, response, error,
            );
        }
        TuiCommand::CompactSessionFinished {
            session_id,
            response,
            error,
        } => {
            crate::commands::compaction::apply_compact_session_finished(
                app, session_id, response, error,
            );
        }
        TuiCommand::OpenDiffDialog {
            old_content,
            new_content,
            title,
        } => {
            handle_open_diff_dialog(app, old_content, new_content, title);
        }
        TuiCommand::SendNotification {
            notification_type,
            body,
        } => {
            start_send_notification(app, notification_type, body);
        }
        TuiCommand::GoalSet {
            session_id,
            project_id,
            objective,
        } => {
            handle_goal_set(app, session_id, project_id, objective);
        }
        TuiCommand::GoalFromFile {
            session_id,
            project_id,
            path,
        } => {
            handle_goal_from_file(app, session_id, project_id, path);
        }
        TuiCommand::GoalShow { session_id } => {
            start_goal_show(app, session_id, false);
        }
        TuiCommand::GoalPause { session_id } => {
            handle_goal_simple(app, CoreRequest::GoalPause { session_id }, "pause");
        }
        TuiCommand::GoalResume { session_id } => {
            handle_goal_simple(app, CoreRequest::GoalResume { session_id }, "resume");
        }
        TuiCommand::GoalClear { session_id } => {
            handle_goal_simple(app, CoreRequest::GoalClear { session_id }, "clear");
        }
        TuiCommand::GoalDone { session_id } => {
            handle_goal_simple(app, CoreRequest::GoalDone { session_id }, "done");
        }
        TuiCommand::GoalCheckpoint {
            session_id,
            project_id,
        } => {
            start_goal_checkpoint(app, session_id, project_id);
        }
        TuiCommand::GoalBudget {
            session_id,
            subcommand,
        } => {
            handle_goal_budget(app, session_id, subcommand);
        }
        TuiCommand::ResearchListRuns => {
            start_research_list_runs(app);
        }
        TuiCommand::ResearchLoadRun { run_id } => {
            start_research_load_run(app, run_id);
        }
        TuiCommand::ResearchLoadSection { run_id, section } => {
            start_research_load_section(app, run_id, section);
        }
        TuiCommand::OpenRunDetailLoaded { request_id, dialog } => {
            if !app.dialog_state.run_detail_request.finish(request_id) {
                return;
            }
            app.push_dialog(crate::Dialog::RunDetail, Box::new(dialog));
        }
        TuiCommand::OpenRunDetailError { request_id, error } => {
            if !app
                .dialog_state
                .run_detail_request
                .fail(request_id, error.clone())
            {
                return;
            }
            app.messages_state.toasts.error(&error);
            record_completion_message(app, &error);
        }
        TuiCommand::LogsTailLoaded {
            request_id,
            log_path,
            tail,
        } => {
            app.apply_logs_tail_loaded(request_id, log_path, tail);
        }
        TuiCommand::OpenJobDetailLoaded {
            request_id,
            job_id,
            job,
            attempts,
            error,
            notice,
        } => {
            if !app.dialog_state.job_detail_request.finish(request_id)
                || app.ui_state.dialog != crate::Dialog::JobDetail
            {
                return;
            }
            if app.ui_state.dialog == crate::Dialog::JobDetail {
                app.close_dialog();
            }
            if let Some(notice) = notice {
                app.messages_state.toasts.info(&notice);
                record_completion_message(app, &notice);
            }
            let mut dialog = crate::components::dialogs::job_detail::JobDetailDialog::loaded(
                job_id, job, attempts,
            );
            dialog.can_cancel = !app.is_observing();
            dialog.error = error;
            app.push_dialog(crate::Dialog::JobDetail, Box::new(dialog));
        }
        TuiCommand::TestRunHistoryLoaded {
            request_id,
            route,
            runs,
        } => {
            crate::commands::run_rerun::apply_test_run_history_loaded(app, request_id, route, runs);
        }
        TuiCommand::RunRerunFinished {
            parent_run_id,
            child_job_id,
            error,
            clear_in_flight,
        } => {
            crate::commands::run_rerun::apply_run_rerun_finished(
                app,
                parent_run_id,
                child_job_id,
                error,
                clear_in_flight,
            );
        }
        TuiCommand::RunDoctor => {
            start_run_doctor(app);
        }
        TuiCommand::ToolContracts => {
            handle_tool_contracts(app);
        }
        TuiCommand::SecurityReviewRun {
            id,
            root,
            args,
            lsp_tool,
        } => {
            handle_security_review_run(app, id, root, args, lsp_tool);
        }
        TuiCommand::SecurityReviewFinished { id, receipt, error } => {
            handle_security_review_finished(app, id, receipt, error);
        }
        TuiCommand::SubagentSpawnFinished {
            agent_name,
            session_id,
            task_id,
            prompt,
            error,
        } => {
            apply_subagent_spawn_finished(app, agent_name, task_id, prompt, session_id, error);
        }
        TuiCommand::GitSidebarRefreshFinished {
            generation,
            root,
            branch,
            dirty,
            staged_count,
            unstaged_count,
            untracked_count,
            conflicted_count,
            ahead,
            behind,
            error,
            operation_state_label,
            available_actions,
            conflicted_paths,
        } => {
            let info = GitSidebarInfo {
                root,
                branch,
                dirty,
                staged_count,
                unstaged_count,
                untracked_count,
                conflicted_count,
                ahead,
                behind,
                operation_state_label,
                available_actions,
                conflicted_paths,
            };
            super::super::commands::git_sidebar::apply_git_sidebar_refresh(
                app, generation, error, info,
            );
        }
        TuiCommand::SessionsReloaded {
            request_id,
            sessions,
            message_counts,
            checkouts,
            error,
        } => {
            apply_sessions_reloaded(app, request_id, sessions, message_counts, checkouts, error);
        }
        TuiCommand::SessionLaunch {
            project_id,
            intent,
            parent_session_id,
            placement,
            idempotency_key,
        } => {
            start_session_launch(
                app,
                project_id,
                intent,
                parent_session_id,
                placement,
                idempotency_key,
            );
        }
        TuiCommand::SessionRefreshed {
            request_id,
            session_id,
            title,
            error,
        } => {
            crate::commands::sessions::apply_session_refreshed(
                app, request_id, session_id, title, error,
            );
        }
        TuiCommand::SessionActivated {
            request_id,
            tab_id,
            session,
            workspace_root,
            error,
        } => {
            crate::commands::sessions::apply_session_activated(
                app,
                request_id,
                tab_id,
                session,
                workspace_root,
                error,
            );
        }
        TuiCommand::SessionMessagesLoaded {
            request_id,
            session_id,
            messages,
            error,
        } => {
            apply_session_messages_loaded(app, request_id, session_id, messages, error);
        }
        TuiCommand::TreeDialogLoaded {
            current_session_id,
            nodes,
            error,
        } => {
            apply_tree_dialog_loaded(app, current_session_id, nodes, error);
        }
        TuiCommand::ImportPreviewLoaded {
            request_id,
            session,
            msg_count,
            error,
        } => {
            super::super::commands::import::apply_import_preview_loaded(
                app, request_id, session, msg_count, error,
            );
        }
        TuiCommand::ImportConfirmed {
            request_id,
            session,
            error,
        } => {
            super::super::commands::import::apply_import_confirmed(app, request_id, session, error);
        }
        TuiCommand::ResearchRunsLoaded {
            request_id,
            runs,
            error,
        } => {
            apply_research_runs_loaded(app, request_id, runs, error);
        }
        TuiCommand::ResearchRunLoaded {
            request_id,
            run_id,
            bundle,
            error,
        } => {
            apply_research_run_loaded(app, request_id, run_id, bundle, error);
        }
        TuiCommand::ResearchSectionLoaded {
            request_id,
            section,
            content,
            error,
        } => {
            apply_research_section_loaded(app, request_id, section, content, error);
        }
        TuiCommand::MemoryResult {
            toast_message,
            is_error,
        } => {
            apply_memory_result(app, toast_message, is_error);
        }
        TuiCommand::HabitResult {
            toast_message,
            is_error,
        } => {
            apply_habit_result(app, toast_message, is_error);
        }
        TuiCommand::DoctorResult { summary, is_error } => {
            apply_doctor_result(app, summary, is_error);
        }
        TuiCommand::AdvisorStatusLoaded { message, is_error } => {
            super::super::commands::diagnostics::apply_advisor_status(app, message, is_error);
        }
        TuiCommand::ShareSessionFinished {
            session_id,
            session,
            error,
        } => {
            apply_share_session_finished(app, session_id, session, error);
        }
        TuiCommand::UnshareSessionFinished {
            session_id,
            session,
            error,
        } => {
            apply_unshare_session_finished(app, session_id, session, error);
        }
        TuiCommand::ExportSessionFinished {
            session_id,
            json,
            error,
        } => {
            apply_export_session_finished(app, session_id, json, error);
        }
        TuiCommand::SessionMutationFinished {
            request_id,
            op,
            affected_ids,
            message,
            reload_after,
            error,
        } => {
            apply_session_mutation_finished(
                app,
                request_id,
                op,
                affected_ids,
                message,
                reload_after,
                error,
            );
        }
        TuiCommand::GoalOperationFinished {
            session_id,
            op,
            response,
            error,
            panel,
        } => {
            apply_goal_operation_finished(app, session_id, op, response, error, panel);
        }
        TuiCommand::ChangeReviewOpened {
            request_id,
            response,
            error,
        } => {
            crate::commands::change_review::apply_opened(app, request_id, response, error);
        }
        TuiCommand::RevertFinished { response, error } => {
            crate::commands::revert::apply_revert_finished(app, response, error);
        }
        TuiCommand::DiffFinished { response, error } => {
            crate::commands::diff::apply_diff_finished(app, response, error);
        }
        TuiCommand::SessionStateRefreshed {
            todos,
            active_goal,
            error,
        } => {
            apply_session_state_refreshed(app, todos, active_goal, error);
        }
        TuiCommand::EggpoolConnectionFinished {
            operation_id,
            result,
        } => {
            let is_current = app
                .dialog_state
                .connect_dialog
                .as_ref()
                .and_then(|dialog| dialog.operation_id.as_deref())
                == Some(operation_id.as_str());
            if !is_current {
                return;
            }
            match result {
                Ok(result) => {
                    let message = format!(
                        "Eggpool connected on {} ({} models)",
                        result.connection.endpoint,
                        result.models.len()
                    );
                    app.messages_state.toasts.success(&message);
                    record_completion_message(app, &message);
                    app.dialog_state.connect_dialog = None;
                    app.close_dialog();
                }
                Err(error) => {
                    apply_connect_error(app, &error);
                }
            }
        }
        TuiCommand::ConnectSetupLoaded { providers, error } => {
            // The dialog stays open in loading state until this completion.
            // A closed dialog means stale completion: drop it.
            if app.dialog_state.connect_dialog.is_none() {
                return;
            }
            if let Some(error) = error {
                if let Some(dialog) = app.dialog_state.connect_dialog.as_mut() {
                    dialog.set_setup_error(error.clone());
                }
                app.focus_manager
                    .with_dialog_mut::<crate::components::dialogs::connect::ConnectDialog, _>(
                        crate::components::component::DialogType::Connect,
                        |live| {
                            live.set_setup_error(error.clone());
                        },
                    );
                return;
            }
            if let Some(dialog) = app.dialog_state.connect_dialog.as_mut() {
                dialog.set_setup_entries(&providers);
            }
            app.focus_manager
                .with_dialog_mut::<crate::components::dialogs::connect::ConnectDialog, _>(
                    crate::components::component::DialogType::Connect,
                    |live| {
                        live.set_setup_entries(&providers);
                    },
                );
        }
        TuiCommand::OAuthFlowUpdated { flow } => {
            let is_current = app
                .dialog_state
                .connect_dialog
                .as_ref()
                .and_then(|dialog| dialog.oauth_flow.as_ref())
                .is_some_and(|current| current.flow_id == flow.flow_id);
            if !is_current {
                return;
            }
            let already_completed = app
                .dialog_state
                .connect_dialog
                .as_ref()
                .and_then(|dialog| dialog.oauth_flow.as_ref())
                .is_some_and(|current| {
                    current.state == codegg::protocol::provider::OAuthFlowStateDto::Completed
                });
            let completed = flow.state == codegg::protocol::provider::OAuthFlowStateDto::Completed;
            if let Some(dialog) = app.dialog_state.connect_dialog.as_mut() {
                dialog.apply_oauth_flow(flow.clone());
            }
            app.focus_manager
                .with_dialog_mut::<crate::components::dialogs::connect::ConnectDialog, _>(
                    crate::components::component::DialogType::Connect,
                    |live| {
                        live.apply_oauth_flow(flow.clone());
                    },
                );
            if completed && !already_completed {
                let provider_name = app
                    .dialog_state
                    .connect_dialog
                    .as_ref()
                    .and_then(|dialog| dialog.selected_entry().map(|entry| entry.name.clone()))
                    .unwrap_or_else(|| flow.provider_id.clone());
                let message = format!("{provider_name} connected — OAuth sign-in complete");
                app.messages_state.toasts.success(&message);
                record_completion_message(app, &message);
                if let Some(tx) = app.tui_cmd_tx.clone() {
                    let _ = send_tui(
                        &tx,
                        TuiCommand::SessionSelectionRefresh {
                            focus_connection_id: None,
                        },
                    );
                }
            }
        }
        TuiCommand::ProviderConnectionFinished {
            operation_id,
            provider_id,
            display_name: _,
            result,
        } => {
            // Stale-completion guard: only the in-flight operation may mutate
            // the dialog. Closing the dialog cancels the task and drops late
            // completions via the operation-ID check.
            let is_current = app
                .dialog_state
                .connect_dialog
                .as_ref()
                .and_then(|dialog| dialog.operation_id.as_deref())
                == Some(operation_id.as_str());
            if !is_current {
                return;
            }
            match result {
                Ok(result) => {
                    // State catalog reachability and credential
                    // verification as the separate facts they are. A single
                    // "connected" message implied the credential had been
                    // validated, which catalog discovery never establishes for
                    // most providers.
                    let message = crate::components::dialogs::connect::connect_success_message(
                        &result.connection.display_name,
                        &result.connection.endpoint,
                        result.models.len(),
                        result
                            .connection
                            .health
                            .as_ref()
                            .and_then(|health| health.credential_status.as_deref()),
                    );
                    app.messages_state.toasts.success(&message);
                    record_completion_message(app, &message);
                    let _ = provider_id;
                    app.dialog_state.connect_dialog = None;
                    app.close_dialog();
                    // Refresh the existing connections/model projections
                    // rather than maintaining a second TUI-only provider
                    // list. No-ops unless the management surface is open.
                    if let Some(tx) = app.tui_cmd_tx.clone() {
                        let _ = send_tui(
                            &tx,
                            TuiCommand::SessionSelectionRefresh {
                                focus_connection_id: None,
                            },
                        );
                    }
                }
                Err(error) => {
                    apply_connect_error(app, &error);
                }
            }
        }
        TuiCommand::ConnectionRotationFinished {
            operation_id,
            result,
        } => {
            let is_current = app
                .dialog_state
                .connect_dialog
                .as_ref()
                .and_then(|dialog| dialog.operation_id.as_deref())
                == Some(operation_id.as_str());
            if !is_current {
                return;
            }
            match result {
                Ok(result) => {
                    let message = format!("Provider credential rotation {}", result.state);
                    app.messages_state.toasts.success(&message);
                    record_completion_message(app, &message);
                    app.dialog_state.connect_dialog = None;
                    app.close_dialog();
                    if let Some(tx) = app.tui_cmd_tx.clone() {
                        let _ = send_tui(
                            &tx,
                            TuiCommand::SessionSelectionRefresh {
                                focus_connection_id: None,
                            },
                        );
                    }
                }
                Err(error) => {
                    // Clearing the secret is required — the failed attempt's
                    // credential must not stay in memory — but it used to
                    // leave the dialog on `EnterApiKey` with an empty masked
                    // field and no explanation, which reads as a silent
                    // re-prompt for the same key. Say what failed and that the
                    // field is now empty on purpose.
                    let message = format!(
                        "Rotation failed: {error}. The credential field is now empty — enter it again."
                    );
                    if let Some(dialog) = app.dialog_state.connect_dialog.as_mut() {
                        dialog.operation_id = None;
                        dialog.clear_secret();
                        dialog.set_error(message.clone());
                    }
                    app.focus_manager
                        .with_dialog_mut::<crate::components::dialogs::connect::ConnectDialog, _>(
                            crate::components::component::DialogType::Connect,
                            |live| {
                                live.operation_id = None;
                                live.clear_secret();
                                live.set_error(message);
                            },
                        );
                }
            }
        }
        TuiCommand::SessionSelectionRefresh {
            focus_connection_id,
        } => {
            // The dialog was opened (or the user requested a refresh).
            // Drive a fresh selection fetch through the daemon.
            if app.dialog_state.connection_selection_dialog.is_some() {
                let session_id = app
                    .dialog_state
                    .connection_selection_dialog
                    .as_ref()
                    .map(|d| d.session_id.clone())
                    .unwrap_or_default();
                if let Some(tx) = app.tui_cmd_tx.clone() {
                    let _ = send_tui(
                        &tx,
                        TuiCommand::SessionSelectionLoad {
                            session_id,
                            focus_connection_id,
                            preference: None,
                        },
                    );
                }
            }
        }
        TuiCommand::SessionSelectionLoad {
            session_id,
            focus_connection_id,
            preference,
        } => {
            if let Some(preference) = preference {
                app.adopt_runtime_preference_revision(preference.revision);
            }
            crate::commands::session_selection::start_selection_refresh(
                app,
                session_id,
                focus_connection_id,
            );
        }
        TuiCommand::ModelSelectPersist {
            session_id,
            model,
            reasoning,
            expected_revision,
        } => {
            crate::commands::session_selection::start_model_select_persist(
                app,
                session_id,
                model,
                reasoning,
                expected_revision,
            );
        }
        TuiCommand::ConnectionLifecycle {
            action,
            connection_id,
            expected_revision,
        } => {
            start_connection_lifecycle(app, action, connection_id, expected_revision);
        }
        TuiCommand::ConnectionLifecycleFinished {
            action,
            connection_id,
            message,
            error,
        } => {
            if let Some(error) = error {
                let message =
                    format!("Provider connection {connection_id} {action:?} failed: {error}");
                app.messages_state.toasts.error(&message);
                record_completion_message(app, &message);
            } else if let Some(message) = message {
                app.messages_state.toasts.info(&message);
                record_completion_message(app, &message);
            }
            if app.dialog_state.connection_selection_dialog.is_some() {
                let session_id = app
                    .dialog_state
                    .connection_selection_dialog
                    .as_ref()
                    .map(|dialog| dialog.session_id.clone())
                    .unwrap_or_default();
                if let Some(tx) = app.tui_cmd_tx.clone() {
                    let _ = send_tui(
                        &tx,
                        TuiCommand::SessionSelectionLoad {
                            session_id,
                            focus_connection_id: None,
                            preference: None,
                        },
                    );
                }
            }
        }
        TuiCommand::ModelDialogConnectionsLoad => {
            crate::commands::session_selection::start_model_dialog_connections(app);
        }
        TuiCommand::ModelDialogConnectionsLoaded {
            connections,
            models,
            error,
        } => {
            app.apply_model_dialog_connections(connections, models, error);
        }
        TuiCommand::ModelFavoritesLoad => {
            crate::commands::session_selection::start_model_favorites_load(app);
        }
        TuiCommand::ModelFavoritesLoaded {
            favorites,
            revision,
            error,
        } => {
            app.apply_model_favorites_loaded(favorites, revision, error);
        }
        TuiCommand::ModelFavoritesSet {
            favorites,
            expected_revision,
        } => {
            crate::commands::session_selection::start_model_favorites_set(
                app,
                favorites,
                expected_revision,
            );
        }
        TuiCommand::ModelFavoritesSetFinished {
            favorites,
            revision,
            error,
            conflict,
        } => {
            app.apply_model_favorites_set_finished(favorites, revision, error, conflict);
        }
        TuiCommand::ModelSelectPersisted {
            model,
            preference,
            error,
        } => {
            app.apply_model_select_persisted(model, preference, error);
        }
        TuiCommand::SessionSelectionLoaded {
            session_id,
            selection,
            connections,
            models,
            focused_connection_id,
            error,
        } => {
            // The durable session selection is authoritative for what the
            // daemon will actually run, so it must be reflected in the
            // displayed model even when no dialog is open. Previously the
            // handler returned early unless the connection dialog existed,
            // so the fetched selection was discarded and the status line
            // kept showing a manifest-sourced model — the UI and the
            // provider could silently disagree.
            let mut catalog_model_ids = models
                .iter()
                .map(|model| model.model_id.clone())
                .collect::<Vec<_>>();
            if error.is_none() {
                if let Some(selection) = selection.as_ref() {
                    // The capability rides on the model-resolution response;
                    // recording it lets `/reasoning` offer the model's own.
                    if let codegg_protocol::provider::SessionSelectionDto::Selected {
                        model, ..
                    } = selection
                    {
                        catalog_model_ids.push(model.model_id.clone());
                        app.record_reasoning_capability(
                            model.model_id.as_str(),
                            model.reasoning_capability.clone(),
                        );
                    }
                }
                for model in &models {
                    app.record_reasoning_capability(
                        model.model_id.as_str(),
                        model.reasoning_capability.clone(),
                    );
                }
            }

            let capability_snapshot = app.ui_state.reasoning_capabilities.clone();
            app.dialog_state
                .model_dialog
                .set_capabilities(capability_snapshot.clone());
            if error.is_some() {
                app.dialog_state.model_dialog.set_capabilities_failed();
            } else {
                app.dialog_state
                    .model_dialog
                    .set_capabilities_loaded(catalog_model_ids.clone());
            }
            app.focus_manager
                .with_dialog_mut::<crate::components::dialogs::model::ModelDialog, _>(
                    crate::components::component::DialogType::Model,
                    |dialog| {
                        dialog.set_capabilities(capability_snapshot);
                        if error.is_some() {
                            dialog.set_capabilities_failed();
                        } else {
                            dialog.set_capabilities_loaded(catalog_model_ids);
                        }
                    },
                );
            if error.is_none() {
                app.dialog_state.model_dialog.set_connection_context(
                    &connections,
                    selection.as_ref(),
                    &models,
                    focused_connection_id.as_deref(),
                );
                app.focus_manager
                    .with_dialog_mut::<crate::components::dialogs::model::ModelDialog, _>(
                        crate::components::component::DialogType::Model,
                        |dialog| {
                            dialog.set_connection_context(
                                &connections,
                                selection.as_ref(),
                                &models,
                                focused_connection_id.as_deref(),
                            );
                        },
                    );
                // The durable selection is authoritative for what the daemon
                // will actually run, so reflect it after the connection
                // context is in place — identity resolution needs the
                // connection pairing. A response for a session that is no
                // longer active must not overwrite the live display.
                let active_matches = app
                    .active_session_id()
                    .map_or(true, |active| active == session_id.as_str());
                if active_matches {
                    let durable = selection.as_ref().and_then(|selection| {
                        DurableModelSelection::from_dto(Some(&session_id), selection)
                    });
                    if let Some(durable) = durable {
                        app.reconcile_durable_selection(&durable);
                    } else {
                        app.clear_durable_selection_for_session(&session_id);
                    }
                } else {
                    app.clear_durable_selection_for_session(&session_id);
                }
            }

            let Some(dialog) = app.dialog_state.connection_selection_dialog.as_mut() else {
                return;
            };
            if dialog.session_id != session_id {
                return;
            }
            dialog.finish_loading();
            if let Some(err) = error {
                dialog.set_error(err);
            } else {
                dialog.set_connections(connections);
                dialog.set_models(models);
                if let Some(focused) = focused_connection_id {
                    if let Some(idx) = dialog.connections.iter().position(|c| c.id == focused) {
                        dialog.connection_idx = idx;
                    }
                }
                if let Some(sel) = selection {
                    dialog.set_selection(sel);
                }
            }
            // The focus stack owns the rendered instance. Apply the same
            // authoritative completion directly to that live component.
            let loading_error = dialog.last_error.clone();
            let connections = dialog.connections.clone();
            let models = dialog.models.clone();
            let selection = dialog.selection.clone();
            let focused_connection_id = dialog
                .connections
                .get(dialog.connection_idx)
                .map(|connection| connection.id.clone());
            let _ = app
                .focus_manager
                .dialog_mut::<crate::components::dialogs::connection_selection::ConnectionSelectionDialog>(
                    crate::components::component::DialogType::ConnectionSelection,
                )
                .map(|live| {
                    live.finish_loading();
                    if let Some(error) = loading_error {
                        live.set_error(error);
                    } else {
                        live.set_connections(connections);
                        live.set_models(models);
                        if let Some(focused) = focused_connection_id {
                            if let Some(idx) = live.connections.iter().position(|c| c.id == focused) {
                                live.connection_idx = idx;
                            }
                        }
                        if let Some(selection) = selection {
                            live.set_selection(selection);
                        }
                    }
                });
        }
        TuiCommand::TasksListed {
            request_id,
            tasks,
            error,
        } => {
            apply_tasks_listed(app, request_id, tasks, error);
        }
        TuiCommand::TaskOperationFinished {
            request_id,
            op,
            task_id,
            error,
        } => {
            apply_task_operation_finished(app, request_id, op, task_id, error);
        }
        TuiCommand::TemplateSessionCreated {
            request_id,
            session,
            agent,
            model,
            error,
        } => {
            apply_template_session_created(app, request_id, session, agent, model, error);
        }
        TuiCommand::NewSessionCreated {
            request_id,
            session,
            error,
        } => {
            super::super::commands::sessions::apply_new_session_created(
                app, request_id, session, error,
            );
        }
        TuiCommand::PromptSessionCreated {
            request_id,
            route,
            prompt,
            session,
            error,
        } => {
            super::super::commands::prompt::apply_session_create_for_prompt(
                app, request_id, route, prompt, session, error,
            );
        }
        TuiCommand::SessionSeamCreated {
            request_id,
            session,
            error,
        } => {
            super::super::commands::session_seam::apply_pending_session_create(
                app, request_id, session, error,
            );
        }
        TuiCommand::TaskSheetPrefetched {
            request_id,
            route,
            project_id,
            data,
            error,
        } => {
            super::super::commands::work_orders::apply_sheet_prefetched(
                app, request_id, route, project_id, data, error,
            );
        }
        TuiCommand::WorkOrderCreated {
            request_id,
            route,
            project_id,
            prompt,
            work_order,
            duplicate,
            schedule_summary,
            error,
        } => {
            super::super::commands::work_orders::apply_work_order_created(
                app,
                request_id,
                route,
                project_id,
                prompt,
                work_order,
                duplicate,
                schedule_summary,
                error,
            );
        }
        TuiCommand::TaskViewRefreshed {
            request_id,
            route,
            generation,
            project_id,
            work_orders,
            summary,
            lanes,
            capabilities_supported,
            truncated,
            error,
        } => {
            super::super::commands::work_orders::apply_task_view_refreshed(
                app,
                request_id,
                route,
                generation,
                project_id,
                work_orders,
                summary,
                lanes,
                capabilities_supported,
                truncated,
                error,
            );
        }
        TuiCommand::TaskOccurrenceLoaded {
            request_id,
            route,
            generation,
            work_order_id,
            occurrence,
            error,
        } => {
            super::super::commands::work_orders::apply_occurrence_loaded(
                app,
                request_id,
                route,
                generation,
                work_order_id,
                occurrence,
                error,
            );
        }
        TuiCommand::LaneReordered {
            request_id,
            route,
            generation,
            lane_id,
            revision,
            error,
        } => {
            super::super::commands::work_orders::apply_lane_reordered(
                app, request_id, route, generation, lane_id, revision, error,
            );
        }
        TuiCommand::TaskMutationFinished {
            request_id,
            route,
            generation,
            op,
            work_order_id,
            error,
        } => {
            super::super::commands::work_orders::apply_task_mutation_finished(
                app,
                request_id,
                route,
                generation,
                op,
                work_order_id,
                error,
            );
        }
        TuiCommand::TaskSessionFocus {
            request_id,
            route,
            generation,
            project_id,
            session_id,
            sessions,
            error,
        } => {
            super::super::commands::work_orders::apply_task_session_focus(
                app, request_id, route, generation, project_id, session_id, sessions, error,
            );
        }
        TuiCommand::TaskModelPrefetched {
            request_id,
            route,
            connection,
            model,
            revision,
            error,
        } => {
            super::super::commands::work_orders::apply_task_model_prefetched(
                app, request_id, route, connection, model, revision, error,
            );
        }
        TuiCommand::TaskModelPrefSaved {
            request_id,
            revision,
            error,
        } => {
            super::super::commands::work_orders::apply_task_model_pref_saved(
                app, request_id, revision, error,
            );
        }
        TuiCommand::WorkOrderTriggerCreated {
            request_id,
            route,
            project_id,
            work_order_id,
            trigger,
            secret,
            duplicate,
            error,
        } => {
            super::super::commands::work_orders::apply_trigger_created(
                app,
                request_id,
                route,
                project_id,
                work_order_id,
                trigger,
                secret,
                duplicate,
                error,
            );
        }
        TuiCommand::WorkOrderTriggersListed {
            request_id,
            route,
            generation,
            project_id,
            work_order_id,
            triggers,
            truncated,
            error,
        } => {
            super::super::commands::work_orders::apply_triggers_listed(
                app,
                request_id,
                route,
                generation,
                project_id,
                work_order_id,
                triggers,
                truncated,
                error,
            );
        }
        TuiCommand::WorkOrderTriggerRevoked {
            request_id,
            route,
            project_id,
            work_order_id,
            trigger_id,
            trigger,
            error,
        } => {
            super::super::commands::work_orders::apply_trigger_revoked(
                app,
                request_id,
                route,
                project_id,
                work_order_id,
                trigger_id,
                trigger,
                error,
            );
        }
        TuiCommand::TeamMembershipLoaded {
            request_id,
            project_id,
            memberships,
            policy,
            truncated,
            error,
            unauthorized,
            unsupported,
            reconnect_epoch,
        } => {
            super::super::commands::team::apply_team_membership_loaded(
                app,
                request_id,
                project_id,
                memberships,
                policy,
                truncated,
                error,
                unauthorized,
                unsupported,
                reconnect_epoch,
            );
        }
        TuiCommand::TeamPrincipalsLoaded {
            request_id,
            principals,
            truncated,
            error,
            unauthorized,
            reconnect_epoch,
        } => {
            super::super::commands::team::apply_team_principals_loaded(
                app,
                request_id,
                principals,
                truncated,
                error,
                unauthorized,
                reconnect_epoch,
            );
        }
        TuiCommand::TeamTokensLoaded {
            request_id,
            principal_id,
            tokens,
            truncated,
            error,
            unauthorized,
            reconnect_epoch,
        } => {
            super::super::commands::team::apply_team_tokens_loaded(
                app,
                request_id,
                principal_id,
                tokens,
                truncated,
                error,
                unauthorized,
                reconnect_epoch,
            );
        }
        TuiCommand::TeamMutationFinished {
            request_id,
            project_id,
            message,
            error,
            unauthorized,
            reconnect_epoch,
        } => {
            super::super::commands::team::apply_team_mutation_finished(
                app,
                request_id,
                project_id,
                message,
                error,
                unauthorized,
                reconnect_epoch,
            );
        }
        TuiCommand::TeamTokenCreated {
            request_id,
            project_id,
            principal_id,
            token,
            plaintext,
            error,
            unauthorized,
            reconnect_epoch,
        } => {
            super::super::commands::team::apply_team_token_created(
                app,
                request_id,
                project_id,
                principal_id,
                token,
                plaintext,
                error,
                unauthorized,
                reconnect_epoch,
            );
        }
        TuiCommand::ControlLoaded {
            request_id,
            session_id,
            controller,
            requests,
            truncated,
            error,
            unauthorized,
            unsupported,
            reconnect_epoch,
        } => {
            super::super::commands::control::apply_control_loaded(
                app,
                request_id,
                session_id,
                controller,
                requests,
                truncated,
                error,
                unauthorized,
                unsupported,
                reconnect_epoch,
            );
        }
        TuiCommand::ControlMutationFinished {
            request_id,
            session_id,
            message,
            error,
            unauthorized,
            reconnect_epoch,
        } => {
            super::super::commands::control::apply_control_mutation(
                app,
                request_id,
                session_id,
                message,
                error,
                unauthorized,
                reconnect_epoch,
            );
        }
        TuiCommand::EditorOpened {
            request_id,
            generation,
            result,
            state,
        } => {
            super::super::commands::editor::apply_editor_opened(
                app, request_id, generation, result, state,
            );
        }
        TuiCommand::EditorLspSyncSettled {
            generation,
            document_id,
            sync,
        } => {
            super::super::commands::editor::apply_editor_lsp_sync_settled(
                app,
                generation,
                document_id,
                sync,
            );
        }
        TuiCommand::EditorOperationFinished {
            request_id,
            generation,
            operation,
            error,
            state,
        } => {
            super::super::commands::editor::apply_editor_operation_finished(
                app, request_id, generation, operation, error, state,
            );
        }
        TuiCommand::DocumentDeleted { path, scope, error } => {
            super::super::commands::editor::apply_document_deleted(app, path, scope, error);
        }
        TuiCommand::EditorDiagnosticsFinished {
            request_id,
            scope,
            result,
            error,
        } => {
            super::super::commands::editor::apply_editor_diagnostics(
                app, request_id, scope, result, error,
            );
        }
        TuiCommand::EditorDiagnosticsStreamUpdated {
            scope,
            result,
            stale,
        } => {
            if app.editor_state.generation == scope.generation
                && super::super::commands::editor::current_lsp_scope(app).as_ref() == Some(&scope)
                && result.project_id == scope.project_id
                && matches!(
                    result.status,
                    codegg::protocol::lsp::LspDiagnosticsStatus::Ready
                        | codegg::protocol::lsp::LspDiagnosticsStatus::NotReady
                )
            {
                app.editor_state
                    .lsp
                    .apply_streamed_diagnostics(&scope, result, stale);
            }
        }
        TuiCommand::EditorLspReadFinished {
            request_id,
            scope,
            operation,
            document_revision,
            request_position,
            result,
            error,
        } => {
            super::super::commands::editor::apply_editor_lsp_read_fresh(
                app,
                request_id,
                scope,
                operation,
                document_revision,
                request_position,
                result,
                error,
            );
        }
        TuiCommand::EditorInlineGenerated {
            request_id,
            generation: _,
            document_id,
            document_revision,
            outcome,
        } => {
            super::super::commands::editor::apply_editor_inline_generated(
                app,
                request_id,
                document_id,
                document_revision,
                outcome,
            );
        }
        TuiCommand::EditorCompletionFinished {
            request_id,
            completion_epoch,
            scope,
            result,
            error,
        } => {
            super::super::commands::editor::apply_editor_completion(
                app,
                request_id,
                completion_epoch,
                scope,
                result,
                error,
            );
        }
        TuiCommand::FileTreeListed {
            request_id,
            generation,
            root,
            listing,
        } => {
            super::super::commands::file_tree::apply_listing(
                app, request_id, generation, root, listing,
            );
        }
        TuiCommand::FileTreeFailed {
            request_id,
            generation,
            root,
            message,
        } => {
            super::super::commands::file_tree::apply_failure(
                app, request_id, generation, root, message,
            );
        }
        TuiCommand::WorkspaceChangesLoaded {
            generation,
            project_id,
            workspace_id,
            result,
            error,
        } => {
            super::super::commands::workspace_changes::apply_loaded(
                app,
                generation,
                project_id,
                workspace_id,
                result,
                error,
            );
        }
        TuiCommand::WorkspaceFileMutationFinished {
            request_id,
            serial,
            root,
            result,
            error,
        } => {
            super::super::commands::file_tree::apply_workspace_file_mutation(
                app, request_id, serial, root, result, error,
            );
        }
        TuiCommand::ChangeReviewAccepted {
            request_id,
            generation,
            written_files,
            checkpoint_id,
            error,
        } => {
            super::super::commands::change_review::apply_completion(
                app,
                request_id,
                generation,
                written_files,
                checkpoint_id,
                error,
            );
        }
        TuiCommand::WorkspaceProjectLoaded {
            request_id,
            view_instance_id,
            generation,
            reconnect_epoch,
            project_id,
            project,
            error,
        } => {
            super::super::commands::workspace_view::apply_project_loaded(
                app,
                request_id,
                view_instance_id,
                generation,
                reconnect_epoch,
                project_id,
                project,
                error,
            );
            super::super::commands::workspace_dashboard::resume_pending_composer_target(
                app, request_id,
            );
        }
        TuiCommand::TaskProjectMaterialized {
            request_id,
            project_id,
            workspace_id,
            generation,
            reconnect_epoch,
            project,
            error,
        } => {
            super::super::commands::work_orders::apply_task_project_materialized(
                app,
                request_id,
                project_id,
                workspace_id,
                generation,
                reconnect_epoch,
                project,
                error,
            );
        }
        TuiCommand::TaskScheduleProjectMaterialized {
            request_id,
            project_id,
            workspace_id,
            reconnect_epoch,
            project,
            error,
        } => {
            super::super::commands::work_orders::apply_task_schedule_project_materialized(
                app,
                request_id,
                project_id,
                workspace_id,
                reconnect_epoch,
                project,
                error,
            );
        }
        TuiCommand::WorktreeRowsLoaded {
            request_id,
            rows,
            error,
        } => {
            super::super::commands::worktree_picker::apply_rows(app, request_id, rows, error);
        }
        TuiCommand::WorktreeCleanupFinished {
            request_id,
            label,
            error,
        } => {
            super::super::commands::worktree_picker::apply_cleanup(app, request_id, &label, error);
        }
        TuiCommand::WorkspaceWorktreesLoaded {
            request_id: _,
            workspace_id,
            worktrees,
            error,
        } => {
            super::super::commands::workspace_view::apply_worktrees_loaded(
                app,
                workspace_id,
                worktrees,
                error,
            );
        }
        TuiCommand::WorkspaceBranchesLoaded {
            request_id,
            branches,
            error,
        } => {
            super::super::commands::workspace_view::apply_branches_loaded(
                app, request_id, branches, error,
            );
        }
        TuiCommand::WorkspaceLaunchFinished {
            request_id,
            session_id,
            workspace_id: _,
            branch,
            stage,
            converged,
            outcome,
            error,
        } => {
            super::super::commands::workspace_view::apply_launch_finished(
                app, request_id, outcome, session_id, branch, stage, converged, error,
            );
        }
        TuiCommand::WorkspaceDashboardLoaded {
            request_id,
            generation,
            reconnect_epoch,
            rows,
            truncated,
            next_cursor,
            error,
        } => {
            super::super::commands::workspace_dashboard::apply_dashboard_loaded(
                app,
                request_id,
                generation,
                reconnect_epoch,
                rows,
                truncated,
                next_cursor,
                error,
            );
        }
        TuiCommand::WorkspaceDashboardExpanded {
            request_id,
            generation,
            reconnect_epoch,
            project_id,
            tasks,
            error,
        } => {
            super::super::commands::workspace_dashboard::apply_dashboard_expanded(
                app,
                request_id,
                generation,
                reconnect_epoch,
                project_id,
                tasks,
                error,
            );
        }
        TuiCommand::NotificationSent { error } => {
            apply_notification_sent(app, error);
        }
        TuiCommand::RunHumanShell {
            command,
            promote_after,
            cwd,
            confirmed_dangerous,
        } => {
            handle_run_human_shell(app, command, promote_after, cwd, confirmed_dangerous);
        }
        TuiCommand::RemoteShellRunAccepted {
            local_id,
            command,
            cwd,
            promote_after,
            shell_binding,
            binding,
        } => {
            let capture_policy = if promote_after {
                codegg::shell::types::ShellCapturePolicy::StoreAndPromote
            } else {
                codegg::shell::types::ShellCapturePolicy::StoreEphemeral
            };
            let request = codegg::shell::types::ShellRequest {
                id: codegg::shell::types::ShellCommandId(local_id),
                origin: if promote_after {
                    codegg::shell::types::ShellOrigin::HumanPromoted
                } else {
                    codegg::shell::types::ShellOrigin::HumanEphemeral
                },
                command,
                cwd,
                timeout: std::time::Duration::from_secs(300),
                capture_policy,
                env_policy: codegg::shell::types::ShellEnvPolicy::Clean,
            };
            app.shell_store.insert_started(&request);
            app.remote_shell_runs.insert(local_id, binding);
            app.shell_command_bindings.insert(local_id, shell_binding);
            let retained: std::collections::HashSet<u64> = app
                .shell_store
                .list_recent(usize::MAX)
                .iter()
                .map(|entry| entry.id.0)
                .collect();
            app.shell_command_bindings
                .retain(|run_id, _| retained.contains(run_id));
        }
        TuiCommand::RemoteShellRunCancelResult { message } => {
            if message != "Cancellation requested" {
                app.messages_state.toasts.error(&message);
                record_completion_message(app, &message);
            }
        }
        TuiCommand::TestRun { scope, args } => {
            start_test_run(app, scope, args);
        }
        TuiCommand::TestRunFinished {
            request_id,
            report,
            summary,
            error,
        } => {
            apply_test_run_finished(app, request_id, report, summary, error);
        }
        TuiCommand::ShellEvent(event) => {
            handle_shell_event(app, event);
        }
        TuiCommand::RegisterShellHandle { id, handle } => {
            app.shell_handles.insert(id, handle);
        }
        TuiCommand::ShellInclude { id, mode, question } => {
            handle_shell_include(app, id, mode, question);
        }
        TuiCommand::ShellRerun { id } => {
            handle_shell_rerun(app, id);
        }
        TuiCommand::ShellKill { id } => {
            handle_shell_kill(app, id);
        }
        TuiCommand::ShellList => {
            handle_shell_list(app);
        }
        TuiCommand::ShellShow { id } => {
            handle_shell_show(app, id);
        }
        TuiCommand::ShellAskSubmitted {
            id,
            promotion_id,
            text,
            error,
        } => {
            crate::commands::shell::apply_shell_ask_submitted(app, id, promotion_id, text, error);
        }
        TuiCommand::ShellPromotionStaged { result } => {
            app.apply_shell_promotion_staged(result);
        }
        TuiCommand::ShellPromotionsLoaded {
            session_id,
            workspace_id,
            promotions,
            error,
        } => {
            app.apply_shell_promotions_loaded(session_id, workspace_id, promotions, error);
        }
        TuiCommand::UserPromptQueueLoaded {
            session_id,
            entries,
            error,
        } => {
            app.apply_user_prompt_queue_loaded(session_id, entries, error);
        }
        TuiCommand::UserPromptQueueDeleteFinished {
            request_id,
            session_id,
            entries,
            code,
            error,
        } => {
            crate::commands::queue::apply_queue_delete_finished(
                app, request_id, session_id, entries, code, error,
            );
        }
        TuiCommand::UserPromptQueueAddFinished {
            request_id,
            session_id,
            entries,
            code,
            error,
            entry_id,
            text,
        } => {
            crate::commands::queue::apply_queue_add_finished(
                app, request_id, session_id, entries, code, error, entry_id, text,
            );
        }
        TuiCommand::UserPromptQueueEditFinished {
            request_id,
            session_id,
            entries,
            code,
            error,
            entry_id,
            text,
        } => {
            crate::commands::queue::apply_queue_edit_finished(
                app, request_id, session_id, entries, code, error, entry_id, text,
            );
        }
        TuiCommand::UserPromptQueueReorderFinished {
            request_id,
            session_id,
            entries,
            code,
            error,
        } => {
            crate::commands::queue::apply_queue_reorder_finished(
                app, request_id, session_id, entries, code, error,
            );
        }
        TuiCommand::UserPromptQueueSendNowFinished {
            request_id,
            session_id,
            entries,
            outcome,
            error,
        } => {
            crate::commands::queue::apply_queue_send_now_finished(
                app, request_id, session_id, entries, outcome, error,
            );
        }
        TuiCommand::SubagentSteerFinished {
            request_id,
            addressee,
            body,
            code,
            error,
        } => {
            crate::commands::subagent_steer::apply_subagent_steer_finished(
                app, request_id, addressee, body, code, error,
            );
        }
        TuiCommand::ShellPromotionsSubmitted { promotions, error } => {
            app.apply_shell_promotions_submitted(&promotions, error);
        }
        TuiCommand::TurnSubmissionFinished {
            request_id,
            generation,
            outcome,
        } => {
            // The daemon refused the submit, the socket is gone, or a turn was
            // already running. Every refusal is surfaced: a log-only record
            // left the composer pinned on `Working` with no output and no
            // error, and a refusal read as a turn that never started, which
            // nulled the identity and elapsed age of a turn still running.
            // for a session that was actively working.
            app.apply_turn_submission_finished(&request_id, generation, outcome);
        }
        TuiCommand::TurnCancelRequested {
            session_id,
            turn_id,
            error,
        } => {
            crate::commands::turn_control::apply_cancel_result(app, &session_id, &turn_id, error);
        }
        TuiCommand::TurnStartRequested { session_id, error } => {
            crate::commands::turn_control::apply_start_result(app, &session_id, error);
        }
        TuiCommand::TurnRetryRequested {
            session_id,
            turn_id,
            error,
        } => {
            crate::commands::turn_control::apply_retry_result(app, &session_id, turn_id, error);
        }
        TuiCommand::ShellExpand { id, stream, range } => {
            handle_shell_expand(app, id, stream, range);
        }
        TuiCommand::TerminalShow { handle } => {
            handle_terminal_show(app, handle);
        }
        TuiCommand::TerminalCreateFinished {
            request_id,
            handle,
            workspace_id,
            command_label,
            error,
        } => {
            apply_terminal_create_finished(
                app,
                request_id,
                handle,
                workspace_id,
                command_label,
                error,
            );
        }
        TuiCommand::TerminalListFinished {
            request_id,
            processes,
            error,
        } => {
            apply_terminal_list_finished(app, request_id, processes, error);
        }
        TuiCommand::TerminalAttachFinished {
            request_id,
            handle,
            attachment_id,
            chunk,
            resync,
            error,
        } => {
            apply_terminal_attach_finished(
                app,
                request_id,
                handle,
                attachment_id,
                chunk,
                resync,
                error,
            );
        }
        TuiCommand::TerminalResumeFinished {
            request,
            handle,
            chunk,
            resync,
            error,
        } => {
            apply_terminal_resume_finished(app, request, handle, chunk, resync, error);
        }
        TuiCommand::TerminalOpFinished {
            request_id,
            op,
            handle,
            exit_code,
            exit_signal,
            cols,
            rows,
            error,
        } => {
            apply_terminal_op_finished(
                app,
                request_id,
                op,
                handle,
                exit_code,
                exit_signal,
                cols,
                rows,
                error,
            );
        }
        TuiCommand::FileDiffStatsReady {
            path,
            generation,
            result,
        } => {
            handle_file_diff_stats_ready(app, path, generation, result);
        }
        TuiCommand::TuiStats => {
            let mut summary = app.ui_state.diagnostics.summary();
            let task_summary = app.task_registry.summary();
            summary.push('\n');
            summary.push_str(&task_summary);
            if !app.shell_handles.is_empty() {
                summary.push_str(&format!("\nShell handles: {}", app.shell_handles.len()));
            }

            summary.push_str("\n\nBackground Activity:");
            let mut has_activity = false;

            if app.dialog_state.session_reload_request.is_loading() {
                summary.push_str("\n  Session reload: loading");
                has_activity = true;
            }
            if app.dialog_state.import_request.is_loading() {
                summary.push_str("\n  Import preview: loading");
                has_activity = true;
            }
            if app.dialog_state.research_request.is_loading() {
                summary.push_str("\n  Research browser: loading");
                has_activity = true;
            }
            if app.dialog_state.session_messages_request.is_loading() {
                summary.push_str("\n  Session messages: loading");
                has_activity = true;
            }
            if app.dialog_state.session_mutation_request.is_loading() {
                summary.push_str("\n  Session mutation: loading");
                has_activity = true;
            }
            if app.dialog_state.task_list_request.is_loading() {
                summary.push_str("\n  Task list: loading");
                has_activity = true;
            }
            if app.dialog_state.template_create_request.is_loading() {
                summary.push_str("\n  Template create: loading");
                has_activity = true;
            }
            if app.dialog_state.terminal_request.is_loading() {
                summary.push_str("\n  Terminal operation: loading");
                has_activity = true;
            }
            if app.security_review_running.is_some() {
                summary.push_str("\n  Security review: running");
                has_activity = true;
            }
            if !app.shell_handles.is_empty() {
                summary.push_str(&format!(
                    "\n  Shell commands: {} running",
                    app.shell_handles.len()
                ));
                has_activity = true;
            }
            if !app.interactive_terminals.is_empty() {
                summary.push_str(&format!(
                    "\n  Interactive terminals: {} tracked",
                    app.interactive_terminals.len()
                ));
                has_activity = true;
            }

            let pending_diffs = app
                .session_state
                .changed_files
                .iter()
                .filter(|f| {
                    matches!(
                        f.diff_state,
                        crate::app::state::session::DiffStatsState::Pending { .. }
                    )
                })
                .count();
            if pending_diffs > 0 {
                summary.push_str(&format!("\n  Pending diffs: {pending_diffs}"));
                has_activity = true;
            }

            if !has_activity {
                summary.push_str("\n  (none)");
            }

            let lines: Vec<String> = summary.lines().map(|s| s.to_string()).collect();
            app.open_info_dialog(crate::components::dialogs::info::InfoType::Stats, lines);
        }
        TuiCommand::PluginCommandRun {
            spec,
            args,
            session_id,
            model,
            workspace_root,
        } => {
            start_plugin_command(app, spec, args, session_id, model, workspace_root);
        }
        TuiCommand::PluginCommandFinished {
            invocation_id,
            command,
            tab_id,
            session_id,
            active_view_epoch,
            response,
            stdout,
            stderr,
            error,
        } => {
            let current_tab_id = app.active_tab_id().map(|id| id.as_str().to_string());
            let current_session_id = app.active_session_id().map(str::to_string);
            if tab_id != current_tab_id
                || session_id != current_session_id
                || active_view_epoch != app.view_switch.active_view_epoch
            {
                return;
            }
            apply_plugin_command_finished(
                app,
                invocation_id,
                command,
                response,
                stdout,
                stderr,
                error,
            );
        }
        TuiCommand::PluginUiEffect { effect } => {
            apply_plugin_ui_effect(app, effect);
        }
        TuiCommand::PluginList => {
            crate::commands::plugin_management::show_plugins(app);
        }
        TuiCommand::PluginInfo { selector } => {
            crate::commands::plugin_management::show_plugin_info(app, &selector);
        }
        TuiCommand::PluginEnable { selector } => {
            crate::commands::plugin_management::enable_plugin(app, &selector);
        }
        TuiCommand::PluginDisable { selector } => {
            crate::commands::plugin_management::disable_plugin(app, &selector);
        }
        TuiCommand::PluginDoctor { selector } => {
            crate::commands::plugin_management::doctor_plugin(app, selector.as_deref());
        }
        TuiCommand::PluginRemove { selector } => {
            crate::commands::plugin_management::remove_plugin(app, &selector);
        }
        TuiCommand::PluginInstall { path } => {
            crate::commands::plugin_management::install_plugin(app, &path);
        }
        TuiCommand::PluginListFinished { lines, error } => {
            crate::commands::plugin_management::apply_plugin_list_finished(app, lines, error);
        }
        TuiCommand::PluginInfoFinished {
            plugin_id,
            lines,
            error,
        } => {
            crate::commands::plugin_management::apply_plugin_info_finished(
                app, plugin_id, lines, error,
            );
        }
        TuiCommand::PluginEnableFinished { plugin_id, error } => {
            crate::commands::plugin_management::apply_plugin_enable_finished(app, plugin_id, error);
        }
        TuiCommand::PluginDisableFinished { plugin_id, error } => {
            crate::commands::plugin_management::apply_plugin_disable_finished(
                app, plugin_id, error,
            );
        }
        TuiCommand::PluginDoctorFinished { lines, error } => {
            crate::commands::plugin_management::apply_plugin_doctor_finished(app, lines, error);
        }
        TuiCommand::PluginRemoveFinished {
            plugin_id,
            removed_files,
            install_path,
            warning,
            error,
        } => {
            crate::commands::plugin_management::apply_plugin_remove_finished(
                app,
                plugin_id,
                removed_files,
                install_path,
                warning,
                error,
            );
        }
        TuiCommand::PluginInstallFinished {
            source,
            lines,
            error,
        } => {
            crate::commands::plugin_management::apply_plugin_install_finished(
                app, source, lines, error,
            );
        }
        TuiCommand::StartGetProject {
            request_id,
            project_id,
            picker_generation,
            picker_request_id,
        } => {
            super::super::commands::project_picker::start_get_project(
                app,
                request_id,
                project_id,
                picker_generation,
                picker_request_id,
            );
        }
        TuiCommand::ProjectGetLoaded {
            request_id,
            target_project_id,
            picker_generation,
            picker_request_id,
            result,
            error,
        } => {
            super::super::commands::project_picker::apply_project_get_loaded(
                app,
                request_id,
                target_project_id,
                picker_generation,
                picker_request_id,
                result,
                error,
            );
        }
        TuiCommand::ProjectDestroyConfirmationLoaded {
            picker_request_id,
            project_id,
            display_name,
            session_count,
            error,
        } => {
            super::super::commands::project_picker::apply_project_destroy_confirmation_loaded(
                app,
                picker_request_id,
                project_id,
                display_name,
                session_count,
                error,
            );
        }
        TuiCommand::ProjectLifecycleFinished {
            picker_request_id,
            project_id,
            error,
        } => {
            super::super::commands::project_picker::apply_project_lifecycle_finished(
                app,
                picker_request_id,
                project_id,
                error,
            );
        }
        TuiCommand::ProjectDeleteFinished {
            picker_request_id,
            project_id,
            deleted_session_count,
            error,
        } => {
            super::super::commands::project_picker::apply_project_delete_finished(
                app,
                picker_request_id,
                project_id,
                deleted_session_count,
                error,
            );
        }
        TuiCommand::ProjectEditLoaded {
            picker_request_id,
            project_id,
            display_name,
            root,
            expected_updated_at,
            error,
        } => {
            super::super::commands::project_picker::apply_project_edit_loaded(
                app,
                picker_request_id,
                project_id,
                display_name,
                root,
                expected_updated_at,
                error,
            );
        }
        TuiCommand::ProjectUpdateFinished {
            picker_request_id,
            project,
            workspace,
            previous_display_name,
            previous_root,
            error,
        } => {
            super::super::commands::project_picker::apply_project_update_finished(
                app,
                picker_request_id,
                project,
                workspace,
                previous_display_name,
                previous_root,
                error,
            );
        }
        TuiCommand::StartListProjectSessions {
            tab_id,
            project_id,
            workspace_id,
        } => {
            super::super::commands::project_picker::start_list_project_sessions(
                app,
                tab_id,
                project_id,
                workspace_id,
            );
        }
        TuiCommand::ProjectSessionsLoaded {
            request_id,
            tab_id,
            project_id,
            workspace_id,
            sessions,
            error,
        } => {
            super::super::commands::project_picker::apply_project_sessions_loaded(
                app,
                request_id,
                tab_id,
                project_id,
                workspace_id,
                sessions,
                error,
            );
        }
        TuiCommand::StartRegisterWorkspace { path } => {
            super::super::commands::project_picker::start_register_workspace(app, path);
        }
        TuiCommand::ProjectRegistered {
            request_id,
            picker_request_id,
            workspace_id,
            workspace_root,
            project_id,
            error,
        } => {
            super::super::commands::project_picker::apply_project_registered(
                app,
                request_id,
                picker_request_id,
                workspace_id,
                workspace_root,
                project_id,
                error,
            );
        }
        TuiCommand::NextProjectTab => {
            super::super::commands::project_picker::next_project_tab(app);
        }
        TuiCommand::PreviousProjectTab => {
            super::super::commands::project_picker::previous_project_tab(app);
        }
        TuiCommand::CloseProjectTab => {
            super::super::commands::project_picker::close_active_project_tab(app);
        }
        TuiCommand::ManifestRestoreRequested => {
            super::super::commands::manifest_restore::apply_manifest_restore(app);
        }
        TuiCommand::ManifestRestoreProjectGetLoaded {
            request_id,
            project_id,
            result,
            error,
        } => {
            super::super::commands::manifest_restore::apply_manifest_project_get_loaded(
                app, request_id, project_id, result, error,
            );
        }
        TuiCommand::ManifestRestoreFinished { .. } => {
            // The restore pipeline is orchestrated from within the
            // commands module itself; the dispatch arm here is a
            // no-op marker so the enum can be matched.
        }
        TuiCommand::ManifestPersistenceDisable => {
            app.disable_manifest_persistence();
        }
        TuiCommand::ManifestPersistenceEnable => {
            app.enable_manifest_persistence();
        }
        TuiCommand::ManifestPersistenceReset => {
            if let Err(e) = app.reset_manifest_persistence() {
                tracing::warn!(
                    target: "codegg::tui::manifest",
                    error = %e,
                    "manifest reset failed"
                );
            }
        }
        TuiCommand::EditUndoLatest {
            session_id,
            workspace_id,
        } => {
            let core_client = app.core_client.clone();
            let sid = session_id.clone();
            let wid = workspace_id.clone();
            // The daemon owns the effect. The command named the
            // session and the workspace, so the scope carries those two
            // rather than the app's attached session.
            let mut scope = crate::command_route::scope_for(app);
            scope.session_id = Some(sid.clone());
            scope.workspace_id = wid.clone();
            let tx = app.tui_cmd_tx.clone();
            crate::async_cmd::spawn_tui_task(tx, "edit_undo_latest", async move {
                let Some(core_client) = core_client else {
                    return Some(TuiCommand::EditUndoFinished {
                        session_id: sid,
                        result: None,
                        error: Some("Core unavailable".into()),
                    });
                };
                // The undo is executed as the catalog's
                // `edit_undo` command; the response the presentation reads
                // is the one the daemon produced.
                let req = codegg::core::new_request(
                    format!("edit-undo-{}", uuid::Uuid::new_v4()),
                    crate::command_route::command_execute(scope, "edit", "undo", ""),
                );
                match crate::command_route::unwrap_inner_result(core_client.request(req).await) {
                    Ok(CoreResponse::EditCheckpointUndoResult { result }) => {
                        Some(TuiCommand::EditUndoFinished {
                            session_id: sid,
                            result: Some(result),
                            error: None,
                        })
                    }
                    Ok(CoreResponse::Error { code, message }) => {
                        Some(TuiCommand::EditUndoFinished {
                            session_id: sid,
                            result: None,
                            error: Some(format!("{code}: {message}")),
                        })
                    }
                    Ok(_) => Some(TuiCommand::EditUndoFinished {
                        session_id: sid,
                        result: None,
                        error: Some("Unexpected core response".into()),
                    }),
                    Err(e) => Some(TuiCommand::EditUndoFinished {
                        session_id: sid,
                        result: None,
                        error: Some(e.to_string()),
                    }),
                }
            });
        }
        TuiCommand::EditReapplyLatest {
            session_id,
            workspace_id,
        } => {
            let core_client = app.core_client.clone();
            let sid = session_id.clone();
            let wid = workspace_id.clone();
            // The daemon owns the effect. The command named the
            // session and the workspace, so the scope carries those two
            // rather than the app's attached session.
            let mut scope = crate::command_route::scope_for(app);
            scope.session_id = Some(sid.clone());
            scope.workspace_id = wid.clone();
            let tx = app.tui_cmd_tx.clone();
            crate::async_cmd::spawn_tui_task(tx, "edit_reapply_latest", async move {
                let Some(core_client) = core_client else {
                    return Some(TuiCommand::EditReapplyFinished {
                        session_id: sid,
                        result: None,
                        error: Some("Core unavailable".into()),
                    });
                };
                // The reapply is executed as the catalog's
                // `edit_reapply` command.
                let req = codegg::core::new_request(
                    format!("edit-reapply-{}", uuid::Uuid::new_v4()),
                    crate::command_route::command_execute(scope, "edit", "reapply", ""),
                );
                match crate::command_route::unwrap_inner_result(core_client.request(req).await) {
                    Ok(CoreResponse::EditCheckpointReapplyResult { result }) => {
                        Some(TuiCommand::EditReapplyFinished {
                            session_id: sid,
                            result: Some(result),
                            error: None,
                        })
                    }
                    Ok(CoreResponse::Error { code, message }) => {
                        Some(TuiCommand::EditReapplyFinished {
                            session_id: sid,
                            result: None,
                            error: Some(format!("{code}: {message}")),
                        })
                    }
                    Ok(_) => Some(TuiCommand::EditReapplyFinished {
                        session_id: sid,
                        result: None,
                        error: Some("Unexpected core response".into()),
                    }),
                    Err(e) => Some(TuiCommand::EditReapplyFinished {
                        session_id: sid,
                        result: None,
                        error: Some(e.to_string()),
                    }),
                }
            });
        }
        TuiCommand::EditUndo {
            checkpoint_id,
            session_id,
            workspace_id,
        } => {
            let core_client = app.core_client.clone();
            let sid = session_id.clone();
            let wid = workspace_id.clone();
            let cid = checkpoint_id.clone();
            let tx = app.tui_cmd_tx.clone();
            crate::async_cmd::spawn_tui_task(tx, "edit_undo", async move {
                let Some(core_client) = core_client else {
                    return Some(TuiCommand::EditUndoFinished {
                        session_id: sid,
                        result: None,
                        error: Some("Core unavailable".into()),
                    });
                };
                let req = codegg::core::new_request(
                    format!("edit-undo-{}", uuid::Uuid::new_v4()),
                    CoreRequest::EditCheckpointUndo {
                        checkpoint_id: cid,
                        workspace_id: wid,
                        session_id: sid.clone(),
                    },
                );
                match core_client.request(req).await {
                    Ok(CoreResponse::EditCheckpointUndoResult { result }) => {
                        Some(TuiCommand::EditUndoFinished {
                            session_id: sid,
                            result: Some(result),
                            error: None,
                        })
                    }
                    Ok(CoreResponse::Error { code, message }) => {
                        Some(TuiCommand::EditUndoFinished {
                            session_id: sid,
                            result: None,
                            error: Some(format!("{code}: {message}")),
                        })
                    }
                    Ok(_) => Some(TuiCommand::EditUndoFinished {
                        session_id: sid,
                        result: None,
                        error: Some("Unexpected core response".into()),
                    }),
                    Err(e) => Some(TuiCommand::EditUndoFinished {
                        session_id: sid,
                        result: None,
                        error: Some(e.to_string()),
                    }),
                }
            });
        }
        TuiCommand::EditReapply {
            checkpoint_id,
            session_id,
            workspace_id,
        } => {
            let core_client = app.core_client.clone();
            let sid = session_id.clone();
            let wid = workspace_id.clone();
            let cid = checkpoint_id.clone();
            let tx = app.tui_cmd_tx.clone();
            crate::async_cmd::spawn_tui_task(tx, "edit_reapply", async move {
                let Some(core_client) = core_client else {
                    return Some(TuiCommand::EditReapplyFinished {
                        session_id: sid,
                        result: None,
                        error: Some("Core unavailable".into()),
                    });
                };
                let req = codegg::core::new_request(
                    format!("edit-reapply-{}", uuid::Uuid::new_v4()),
                    CoreRequest::EditCheckpointReapply {
                        checkpoint_id: cid,
                        workspace_id: wid,
                        session_id: sid.clone(),
                    },
                );
                match core_client.request(req).await {
                    Ok(CoreResponse::EditCheckpointReapplyResult { result }) => {
                        Some(TuiCommand::EditReapplyFinished {
                            session_id: sid,
                            result: Some(result),
                            error: None,
                        })
                    }
                    Ok(CoreResponse::Error { code, message }) => {
                        Some(TuiCommand::EditReapplyFinished {
                            session_id: sid,
                            result: None,
                            error: Some(format!("{code}: {message}")),
                        })
                    }
                    Ok(_) => Some(TuiCommand::EditReapplyFinished {
                        session_id: sid,
                        result: None,
                        error: Some("Unexpected core response".into()),
                    }),
                    Err(e) => Some(TuiCommand::EditReapplyFinished {
                        session_id: sid,
                        result: None,
                        error: Some(e.to_string()),
                    }),
                }
            });
        }
        TuiCommand::EditCheckpointList {
            session_id,
            workspace_id,
        } => {
            let core_client = app.core_client.clone();
            let sid = session_id.clone();
            let wid = workspace_id.clone();
            let tx = app.tui_cmd_tx.clone();
            // The daemon owns the effect. The checkpoint listing
            // is the catalog's `/edit checkpoints` form, and the scope
            // names the workspace and the session it reads.
            let scope = crate::command_route::scope_for(app);
            let scope = codegg::protocol::core::CommandCatalogScopeDto {
                workspace_id: wid.clone(),
                session_id: Some(sid.clone()),
                ..scope
            };
            crate::async_cmd::spawn_tui_task(tx, "edit_checkpoint_list", async move {
                let Some(core_client) = core_client else {
                    return Some(TuiCommand::EditCheckpointListFinished {
                        session_id: sid,
                        checkpoints: vec![],
                        error: Some("Core unavailable".into()),
                    });
                };
                match crate::command_route::send_command(
                    &core_client,
                    scope,
                    "edit",
                    "checkpoints",
                    "",
                )
                .await
                {
                    Ok(CoreResponse::EditCheckpointList { checkpoints }) => {
                        Some(TuiCommand::EditCheckpointListFinished {
                            session_id: sid,
                            checkpoints,
                            error: None,
                        })
                    }
                    Ok(CoreResponse::Error { code, message }) => {
                        Some(TuiCommand::EditCheckpointListFinished {
                            session_id: sid,
                            checkpoints: vec![],
                            error: Some(format!("{code}: {message}")),
                        })
                    }
                    Ok(_) => Some(TuiCommand::EditCheckpointListFinished {
                        session_id: sid,
                        checkpoints: vec![],
                        error: Some("Unexpected core response".into()),
                    }),
                    Err(e) => Some(TuiCommand::EditCheckpointListFinished {
                        session_id: sid,
                        checkpoints: vec![],
                        error: Some(e.to_string()),
                    }),
                }
            });
        }
        TuiCommand::EditUndoFinished {
            session_id: _,
            result,
            error,
        } => {
            if let Some(err) = error {
                app.messages_state.toasts.error(&err);
                record_completion_message(app, &err);
            } else if let Some(res) = result {
                match res {
                    codegg::protocol::dto::EditRestoreResultDto::Applied { .. } => {}
                    codegg::protocol::dto::EditRestoreResultDto::Conflict {
                        stale_paths, ..
                    } => {
                        let bounded: Vec<&String> = stale_paths.iter().take(5).collect();
                        let paths = bounded
                            .iter()
                            .map(|s| s.as_str())
                            .collect::<Vec<_>>()
                            .join(", ");
                        let msg = if stale_paths.len() > 5 {
                            format!(
                                "Undo blocked: {} paths stale ({} ... and {} more)",
                                stale_paths.len(),
                                paths,
                                stale_paths.len() - 5
                            )
                        } else {
                            format!("Undo blocked: stale paths: {}", paths)
                        };
                        app.messages_state.toasts.warning(&msg);
                        record_completion_message(app, &msg);
                    }
                    codegg::protocol::dto::EditRestoreResultDto::NotFound { checkpoint_id } => {
                        let message = format!("No checkpoint found: {}", checkpoint_id);
                        app.messages_state.toasts.warning(&message);
                        record_completion_message(app, &message);
                    }
                    codegg::protocol::dto::EditRestoreResultDto::WrongWorkspace { .. } => {
                        let message = "Checkpoint belongs to another project";
                        app.messages_state.toasts.error(message);
                        record_completion_message(app, message);
                    }
                    codegg::protocol::dto::EditRestoreResultDto::WrongSession { .. } => {
                        let message = "Checkpoint belongs to another session";
                        app.messages_state.toasts.error(message);
                        record_completion_message(app, message);
                    }
                    codegg::protocol::dto::EditRestoreResultDto::PathValidationFailed {
                        invalid_paths,
                        reason,
                        ..
                    } => {
                        let bounded: Vec<&String> = invalid_paths.iter().take(3).collect();
                        let detail = bounded
                            .iter()
                            .map(|s| s.as_str())
                            .collect::<Vec<_>>()
                            .join("; ");
                        let message = format!("Path validation failed: {} ({})", reason, detail);
                        app.messages_state.toasts.error(&message);
                        record_completion_message(app, &message);
                    }
                    codegg::protocol::dto::EditRestoreResultDto::PartialFailure {
                        applied_paths,
                        failed_paths,
                        error,
                        ..
                    } => {
                        let message = format!(
                            "Partial failure: {} applied, {} failed: {} (applied: {}, failed: {})",
                            applied_paths.len(),
                            failed_paths.len(),
                            error,
                            applied_paths.join(", "),
                            failed_paths.join(", ")
                        );
                        app.messages_state.toasts.error(&message);
                        record_completion_message(app, &message);
                    }
                    other => {
                        let message = format!("Undo result: {:?}", other);
                        app.messages_state.toasts.info(&message);
                        record_completion_message(app, &message);
                    }
                }
            }
        }
        TuiCommand::EditReapplyFinished {
            session_id: _,
            result,
            error,
        } => {
            if let Some(err) = error {
                app.messages_state.toasts.error(&err);
                record_completion_message(app, &err);
            } else if let Some(res) = result {
                match res {
                    codegg::protocol::dto::EditRestoreResultDto::Applied { .. } => {}
                    codegg::protocol::dto::EditRestoreResultDto::Conflict {
                        stale_paths, ..
                    } => {
                        let bounded: Vec<&String> = stale_paths.iter().take(5).collect();
                        let paths = bounded
                            .iter()
                            .map(|s| s.as_str())
                            .collect::<Vec<_>>()
                            .join(", ");
                        let message = format!("Reapply blocked: stale paths: {}", paths);
                        app.messages_state.toasts.warning(&message);
                        record_completion_message(app, &message);
                    }
                    codegg::protocol::dto::EditRestoreResultDto::NotFound { checkpoint_id } => {
                        let message = format!("No checkpoint to reapply: {}", checkpoint_id);
                        app.messages_state.toasts.warning(&message);
                        record_completion_message(app, &message);
                    }
                    other => {
                        let message = format!("Reapply result: {:?}", other);
                        app.messages_state.toasts.info(&message);
                        record_completion_message(app, &message);
                    }
                }
            }
        }
        TuiCommand::EditCheckpointListFinished {
            session_id: _,
            checkpoints,
            error,
        } => {
            if let Some(err) = error {
                app.messages_state.toasts.error(&err);
                record_completion_message(app, &err);
            } else if checkpoints.is_empty() {
                app.show_short_or_info(
                    crate::components::dialogs::info::InfoType::Logs,
                    vec!["No checkpoints for this session".to_owned()],
                );
            } else {
                let mut lines: Vec<String> = checkpoints
                    .iter()
                    .take(10)
                    .map(|cp| {
                        format!(
                            "{} | {} | {} | {} paths",
                            &cp.id[..8.min(cp.id.len())],
                            cp.created_at,
                            cp.batch_seq,
                            cp.file_count
                        )
                    })
                    .collect();
                // Bounded, path-safe: only ids/timestamps/counts, no file bodies
                let footer = if checkpoints.len() > 10 {
                    format!("... and {} more", checkpoints.len() - 10)
                } else {
                    String::new()
                };
                if !footer.is_empty() {
                    lines.push(footer);
                }
                app.open_info_dialog(crate::components::dialogs::info::InfoType::Logs, lines);
            }
        }
        TuiCommand::ReposSnapshotLoaded {
            generation,
            snapshot,
            error,
        } => {
            super::super::commands::repos::apply_snapshot_loaded(app, generation, snapshot, error);
        }
        TuiCommand::ReposPinFinished {
            request_id,
            snapshot,
            error,
        } => {
            super::super::commands::repos::apply_pin_finished(app, request_id, snapshot, error);
        }
        TuiCommand::ReposRemoveFinished {
            request_id,
            snapshot,
            error,
        } => {
            super::super::commands::repos::apply_remove_finished(app, request_id, snapshot, error);
        }
        TuiCommand::ReposRegisterFinished {
            request_id,
            label,
            error,
        } => {
            super::super::commands::repos::apply_register_finished(app, request_id, label, error);
        }
        TuiCommand::ReposOptionsLoaded {
            generation,
            project_id,
            options,
            error,
        } => {
            super::super::commands::repos::apply_options_loaded(
                app, generation, project_id, options, error,
            );
        }
        TuiCommand::ReposNewSessionStarted {
            request_id,
            project_id,
            session,
            error,
        } => {
            super::super::commands::repos::apply_new_session_started(
                app, request_id, project_id, session, error,
            );
        }
        TuiCommand::ReposDirectoryLoaded {
            generation,
            listing,
            error,
        } => {
            super::super::commands::repos::apply_directory_loaded(app, generation, listing, error);
        }
        TuiCommand::ReposDirectoryCreated {
            request_id,
            host_id,
            parent,
            entry,
            error,
        } => {
            super::super::commands::repos::apply_directory_created(
                app, request_id, host_id, parent, entry, error,
            );
        }
        TuiCommand::SshHostsLoaded {
            generation,
            hosts,
            error,
        } => {
            super::super::commands::ssh::apply_hosts_loaded(app, generation, hosts, error);
        }
        TuiCommand::SshAddFinished {
            request_id,
            host,
            error,
        } => {
            super::super::commands::ssh::apply_add_finished(app, request_id, host, error);
        }
        TuiCommand::SshDeleteFinished {
            request_id,
            host_id,
            error,
        } => {
            super::super::commands::ssh::apply_delete_finished(app, request_id, host_id, error);
        }
        TuiCommand::SshConnectFinished {
            request_id,
            host_id,
            error,
        } => {
            super::super::commands::ssh::apply_connect_finished(app, request_id, host_id, error);
        }
        TuiCommand::GitChangesLoaded {
            generation,
            project_id,
            workspace_id,
            result,
            error,
        } => {
            super::super::commands::git_panel::apply_changes_loaded(
                app,
                generation,
                project_id,
                workspace_id,
                result,
                error,
            );
        }
        TuiCommand::GitHistoryLoaded {
            generation,
            project_id,
            workspace_id,
            result,
            error,
        } => {
            super::super::commands::git_panel::apply_history_loaded(
                app,
                generation,
                project_id,
                workspace_id,
                result,
                error,
            );
        }
        TuiCommand::GitStageFinished {
            request_id,
            paths,
            result,
            error,
        } => {
            super::super::commands::git_panel::apply_stage_finished(
                app, request_id, paths, result, error,
            );
        }
        TuiCommand::GitCommitFinished {
            request_id,
            result,
            error,
        } => {
            super::super::commands::git_panel::apply_commit_finished(
                app, request_id, result, error,
            );
        }
        TuiCommand::GitPushFinished {
            request_id,
            choice,
            result,
            error,
        } => {
            super::super::commands::git_panel::apply_push_finished(
                app, request_id, choice, result, error,
            );
        }
        TuiCommand::GitCommitMessageGenerated {
            generation,
            outcome,
            error,
        } => {
            super::super::commands::git_panel::apply_generated(app, generation, outcome, error);
        }
        TuiCommand::GitDiffFinished {
            request_id,
            response,
            error,
        } => {
            super::super::commands::diff_viewer::apply_diff_finished(
                app, request_id, response, error,
            );
        }
        TuiCommand::DebugLoaded {
            request_id,
            generation,
            result,
            error,
        } => {
            super::super::commands::debug_panel::apply_loaded(
                app, request_id, generation, result, error,
            );
        }
    }
}

/// Record an asynchronous completion in the transcript so it remains
/// available after its alert toast expires.
fn record_completion_message(app: &mut App, message: &str) {
    use crate::components::messages::{MessageRole, MsgPart, UIMessage};

    let was_at_bottom = app.messages_state.messages.is_at_bottom();
    app.messages_state.messages.messages.push(UIMessage {
        role: MessageRole::Assistant,
        parts: vec![MsgPart::Text {
            content: message.to_owned(),
        }],
        timestamp: Some(chrono::Local::now().timestamp()),
        is_plan_mode: None,
    });
    if was_at_bottom {
        app.messages_state.messages.scroll_to_bottom();
    }
}

/// Shared secret-safe error path for `/connect` provisioning completions.
/// Clears the in-flight operation, forgets any typed secret on both the
/// stored and live dialog copies, and surfaces a bounded daemon error.
fn apply_connect_error(app: &mut App, error: &str) {
    if let Some(dialog) = app.dialog_state.connect_dialog.as_mut() {
        dialog.operation_id = None;
        dialog.clear_secret();
        dialog.set_error(error.to_string());
    }
    app.focus_manager
        .with_dialog_mut::<crate::components::dialogs::connect::ConnectDialog, _>(
            crate::components::component::DialogType::Connect,
            |live| {
                live.operation_id = None;
                live.clear_secret();
                live.set_error(error.to_string());
            },
        );
}

#[cfg(test)]
mod stale_completion_tests {
    use super::dispatch_tui_command;
    use crate::app::{App, TuiCommand};
    use crate::components::dialogs::run_detail::RunDetailDialog;
    use codegg_core::run_store::{
        ContextPromotionState, RunCellView, RunDetailView, RunId, RunInvocationView, RunKind,
        RunPolicyView, RunStatus,
    };

    fn connection_summary(
        id: &str,
        provider_kind: &str,
        display_name: &str,
    ) -> codegg_protocol::provider::ProviderConnectionSummaryDto {
        codegg_protocol::provider::ProviderConnectionSummaryDto {
            id: id.to_string(),
            provider_kind: provider_kind.to_string(),
            display_name: display_name.to_string(),
            endpoint: "https://provider.test".to_string(),
            tls_policy: "required".to_string(),
            scope: "account".to_string(),
            state: "active".to_string(),
            revision: 1,
            model_count: 1,
            catalog_revision: Some("catalog-1".to_string()),
            health: None,
            credential_hint: None,
        }
    }

    fn selected_model(
        connection_id: &str,
        model_id: &str,
    ) -> codegg_protocol::provider::SelectedModelDto {
        codegg_protocol::provider::SelectedModelDto {
            connection_id: connection_id.to_string(),
            model_id: model_id.to_string(),
            model_name: model_id
                .split('/')
                .next_back()
                .unwrap_or(model_id)
                .to_string(),
            context_window: 128_000,
            max_output_tokens: None,
            supports_tools: true,
            supports_vision: false,
            catalog_revision: "catalog-1".to_string(),
            reasoning_capability: None,
        }
    }

    fn selected_selection(
        connection: &codegg_protocol::provider::ProviderConnectionSummaryDto,
        model: &codegg_protocol::provider::SelectedModelDto,
    ) -> codegg_protocol::provider::SessionSelectionDto {
        codegg_protocol::provider::SessionSelectionDto::Selected {
            connection: Box::new(connection.clone()),
            model: Box::new(model.clone()),
            connection_revision: connection.revision,
            catalog_revision: model.catalog_revision.clone(),
        }
    }

    fn run_detail_dialog() -> RunDetailDialog {
        RunDetailDialog::new(RunDetailView {
            cell: RunCellView {
                run_id: RunId("stale-run".into()),
                title: String::new(),
                kind: RunKind::RawShell,
                status: RunStatus::Running,
                backend_label: String::new(),
                duration: None,
                risk_label: String::new(),
                sandbox_label: None,
                summary: String::new(),
                changed_file_count: 0,
                artifact_count: 0,
                can_rerun: false,
                can_rollback: false,
                can_promote: false,
                can_view_artifact: false,
                context_state: ContextPromotionState::default(),
            },
            invocation: RunInvocationView {
                command: String::new(),
                argv: None,
                script_hash: None,
                cwd: std::path::PathBuf::new(),
                workspace_root: std::path::PathBuf::new(),
                backend_family: String::new(),
                backend_detail: None,
            },
            permissions: Vec::new(),
            policy: RunPolicyView {
                risk_level: String::new(),
                has_subprocess: false,
                has_git_mutation: false,
                has_destructive_mutation: false,
                os_isolation: false,
                network_isolation: false,
                read_roots: Vec::new(),
                write_roots: Vec::new(),
            },
            artifacts: Vec::new(),
            projection: None,
            changes: Vec::new(),
            parent_run_id: None,
            child_run_ids: Vec::new(),
        })
    }

    #[tokio::test]
    async fn superseded_run_detail_completion_does_not_mount_dialog() {
        let mut app = App::new_for_testing(std::env::temp_dir().to_string_lossy().into_owned());
        let stale_request = app.dialog_state.run_detail_request.begin();
        let _current_request = app.dialog_state.run_detail_request.begin();

        dispatch_tui_command(
            &mut app,
            TuiCommand::OpenRunDetailLoaded {
                request_id: stale_request,
                dialog: run_detail_dialog(),
            },
        )
        .await;

        assert!(
            !app.focus_manager.has_component::<RunDetailDialog>(),
            "a superseded run-detail completion must not mount its dialog"
        );
        assert!(
            app.dialog_state.run_detail_request.is_loading(),
            "the stale completion must not finish the current open request"
        );
    }

    #[tokio::test]
    async fn plugin_completion_with_moved_view_scope_is_rejected() {
        let mut app = App::new_for_testing(std::env::temp_dir().to_string_lossy().into_owned());
        let active_view_epoch = app.view_switch.active_view_epoch;
        let tab_id = app.active_tab_id().map(|id| id.as_str().to_string());
        let session_id = app.active_session_id().map(str::to_string);

        dispatch_tui_command(
            &mut app,
            TuiCommand::PluginCommandFinished {
                invocation_id: "stale-invocation".into(),
                command: "stale-plugin".into(),
                tab_id,
                session_id,
                active_view_epoch: active_view_epoch.wrapping_add(1),
                response: None,
                stdout: None,
                stderr: None,
                error: Some("stale plugin completion".into()),
            },
        )
        .await;

        assert!(
            !app.messages_state
                .toasts
                .iter()
                .any(|toast| toast.message.contains("stale plugin completion")),
            "a completion for a moved tab/session/view must not be applied"
        );
    }

    #[tokio::test]
    async fn mounted_model_dialog_repaints_when_published_levels_arrive() {
        use crate::components::component::DialogType;
        use crate::components::dialogs::model::ModelDialog;
        use codegg_protocol::provider::{
            ReasoningCapabilityAxis, ReasoningCapabilityDto, SelectedModelDto,
        };

        let mut app = App::new_for_testing("/tmp".into());
        let model = "opencode_go/deepseek-v4.1-flash";
        let mut dialog = ModelDialog::new(app.ui_state.theme.clone());
        dialog.set_models(vec![model.to_string()]);
        dialog.set_current(model);
        dialog.initialize_selection();
        app.focus_manager.push(Box::new(dialog));

        let capability = ReasoningCapabilityDto {
            effort: ReasoningCapabilityAxis::Supported,
            accepted_effort_labels: vec!["low".into(), "high".into(), "max".into()],
            ..ReasoningCapabilityDto::default()
        };
        dispatch_tui_command(
            &mut app,
            TuiCommand::SessionSelectionLoaded {
                session_id: "session-model-capability".into(),
                selection: None,
                connections: Vec::new(),
                models: vec![SelectedModelDto {
                    connection_id: "connection".into(),
                    model_id: "deepseek-v4.1-flash".into(),
                    model_name: "DeepSeek V4.1 Flash".into(),
                    context_window: 128_000,
                    max_output_tokens: None,
                    supports_tools: true,
                    supports_vision: false,
                    catalog_revision: "catalog-1".into(),
                    reasoning_capability: Some(capability),
                }],
                focused_connection_id: Some("connection".into()),
                error: None,
            },
        )
        .await;

        let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 40))
            .expect("test terminal");
        terminal
            .draw(|frame| app.render(frame))
            .expect("render the mounted model dialog");
        let buffer = terminal.backend().buffer();
        let text = (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");

        assert!(
            app.focus_manager.has_dialog(DialogType::Model),
            "the capability completion updates the already mounted box"
        );
        assert!(
            text.contains("max"),
            "the mounted row must repaint with the daemon's exact max label:\n{text}"
        );
        assert!(
            !text.contains("fallback"),
            "a row with published levels must no longer paint a fallback:\n{text}"
        );
    }

    #[tokio::test]
    async fn the_configured_catalog_delivers_the_levels_its_own_list_carries() {
        use crate::components::component::DialogType;
        use crate::components::dialogs::model::ModelDialog;
        use codegg_protocol::provider::{ReasoningCapabilityAxis, ReasoningCapabilityDto};

        let mut app = App::new_for_testing("/tmp".into());
        let model = "opencode_go/deepseek-v4.1-flash";
        let mut dialog = ModelDialog::new(app.ui_state.theme.clone());
        dialog.set_models(vec![model.to_string()]);
        dialog.set_current(model);
        dialog.initialize_selection();
        app.focus_manager.push(Box::new(dialog));

        dispatch_tui_command(
            &mut app,
            TuiCommand::UpdateModels {
                models: vec![model.to_string()],
                capabilities: vec![(
                    model.to_string(),
                    ReasoningCapabilityDto {
                        effort: ReasoningCapabilityAxis::Supported,
                        accepted_effort_labels: vec!["low".into(), "high".into(), "max".into()],
                        ..ReasoningCapabilityDto::default()
                    },
                )],
            },
        )
        .await;

        let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 40))
            .expect("test terminal");
        terminal
            .draw(|frame| app.render(frame))
            .expect("render the mounted model dialog");
        let buffer = terminal.backend().buffer();
        let text = (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");

        assert!(
            app.focus_manager.has_dialog(DialogType::Model),
            "the list completion updates the mounted box"
        );
        assert!(
            !text.contains("reasoning capability not returned"),
            "a list that published a level must not paint the missing-capability note:\n{text}"
        );
        assert!(
            text.contains("max"),
            "the row must paint the level the same list published:\n{text}"
        );
        assert!(
            !text.contains("fallback"),
            "a published level is not a fallback:\n{text}"
        );
    }

    #[tokio::test]
    async fn connect_success_notice_uses_returned_connection_name() {
        use codegg::protocol::provider::{
            CreateProviderConnectionResult, ProviderConnectionSummaryDto,
        };

        let mut app = App::new_for_testing("/tmp".into());
        let mut dialog = crate::components::dialogs::connect::ConnectDialog::new(
            Vec::new(),
            app.ui_state.theme.clone(),
        );
        dialog.operation_id = Some("operation-1".into());
        app.dialog_state.connect_dialog = Some(dialog);

        dispatch_tui_command(
            &mut app,
            TuiCommand::ProviderConnectionFinished {
                operation_id: "operation-1".into(),
                provider_id: "opencode_go".into(),
                display_name: "wizard name".into(),
                result: Ok(CreateProviderConnectionResult {
                    operation_id: "operation-1".into(),
                    connection: ProviderConnectionSummaryDto {
                        id: "connection-1".into(),
                        provider_kind: "opencode_go".into(),
                        display_name: "saved connection name".into(),
                        endpoint: "https://provider.test".into(),
                        tls_policy: "required".into(),
                        scope: "account".into(),
                        state: "active".into(),
                        revision: 1,
                        model_count: 0,
                        catalog_revision: Some("catalog-1".into()),
                        health: None,
                        credential_hint: None,
                    },
                    models: Vec::new(),
                    catalog_revision: "catalog-1".into(),
                }),
            },
        )
        .await;

        assert!(
            app.messages_state
                .toasts
                .iter()
                .any(|toast| toast.message.contains("saved connection name")),
            "the success notice must use the persisted display name"
        );
        assert!(
            !app.messages_state
                .toasts
                .iter()
                .any(|toast| toast.message.contains("wizard name")),
            "the request's earlier name is not authoritative"
        );
    }

    #[tokio::test]
    async fn selected_deepseek_flash_replaces_a_stale_glm_display_after_connection_context() {
        let mut app = App::new_for_testing("/tmp".into());
        app.set_session(codegg::session::Session {
            id: "sess-flash".into(),
            project_id: "/tmp".into(),
            directory: "/tmp".into(),
            ..Default::default()
        });
        app.set_models(vec![
            "zhipu/glm-5.3".to_string(),
            "deepseek/deepseek-v4.1-flash".to_string(),
        ]);
        app.agent_state.current_model = "zhipu/glm-5.3".to_string();

        let connection = connection_summary("conn-deepseek", "deepseek", "DeepSeek");
        let model = selected_model("conn-deepseek", "deepseek-v4.1-flash");
        let selection = selected_selection(&connection, &model);

        dispatch_tui_command(
            &mut app,
            TuiCommand::SessionSelectionLoaded {
                session_id: "sess-flash".into(),
                selection: Some(selection),
                connections: vec![connection],
                models: vec![model],
                focused_connection_id: Some("conn-deepseek".into()),
                error: None,
            },
        )
        .await;

        assert_eq!(
            app.agent_state.current_model, "deepseek/deepseek-v4.1-flash",
            "the selected model must replace the stale catalog display"
        );
        assert_eq!(app.active_model(), "deepseek/deepseek-v4.1-flash");
        assert_eq!(app.agent_state.model_idx, 1);
        assert_eq!(
            app.dialog_state.model_dialog.current,
            "deepseek/deepseek-v4.1-flash"
        );
        assert_eq!(
            app.agent_state
                .durable_selection
                .as_ref()
                .and_then(|selection| selection.connection_id.as_deref()),
            Some("conn-deepseek")
        );
    }

    #[tokio::test]
    async fn selection_loaded_resolves_the_bound_same_kind_connection() {
        let mut app = App::new_for_testing("/tmp".into());
        app.set_session(codegg::session::Session {
            id: "sess-beta".into(),
            project_id: "/tmp".into(),
            directory: "/tmp".into(),
            ..Default::default()
        });
        app.set_models(vec!["opencode_go/model".to_string()]);
        app.agent_state.current_model = "opencode_go/model".to_string();

        let alpha = connection_summary("conn-alpha", "opencode_go", "alpha");
        let beta = connection_summary("conn-beta", "opencode_go", "beta");
        let model = selected_model("conn-beta", "model");
        let selection = selected_selection(&beta, &model);

        dispatch_tui_command(
            &mut app,
            TuiCommand::SessionSelectionLoaded {
                session_id: "sess-beta".into(),
                selection: Some(selection),
                connections: vec![alpha, beta],
                models: vec![model],
                focused_connection_id: Some("conn-beta".into()),
                error: None,
            },
        )
        .await;

        assert_eq!(
            app.agent_state.current_model, "opencode_go:beta/model",
            "the display must name the bound connection, not the first sibling"
        );
        assert_eq!(app.active_model(), "opencode_go:beta/model");
    }

    #[tokio::test]
    async fn a_stale_session_selection_completion_leaves_the_active_display_alone() {
        let mut app = App::new_for_testing("/tmp".into());
        app.set_session(codegg::session::Session {
            id: "sess-active".into(),
            project_id: "/tmp".into(),
            directory: "/tmp".into(),
            ..Default::default()
        });
        app.set_models(vec![
            "deepseek/deepseek-v4.1-flash".to_string(),
            "opencode_go/mimo-v2.6-flash".to_string(),
        ]);
        app.agent_state.current_model = "deepseek/deepseek-v4.1-flash".to_string();
        app.agent_state.durable_selection = Some(crate::app::state::DurableModelSelection {
            session_id: Some("sess-active".into()),
            connection_id: None,
            connection_display_name: None,
            provider_kind: "deepseek".into(),
            model_id: "deepseek-v4.1-flash".into(),
        });

        let stale_connection = connection_summary("conn-opencode", "opencode_go", "opencode_go");
        let stale_model = selected_model("conn-opencode", "mimo-v2.6-flash");
        let stale_selection = selected_selection(&stale_connection, &stale_model);

        dispatch_tui_command(
            &mut app,
            TuiCommand::SessionSelectionLoaded {
                session_id: "sess-stale".into(),
                selection: Some(stale_selection),
                connections: vec![stale_connection],
                models: vec![stale_model],
                focused_connection_id: Some("conn-opencode".into()),
                error: None,
            },
        )
        .await;

        assert_eq!(
            app.agent_state.current_model, "deepseek/deepseek-v4.1-flash",
            "a completion for a session that is no longer active must not overwrite the display"
        );
        assert_eq!(
            app.agent_state
                .durable_selection
                .as_ref()
                .and_then(|selection| selection.session_id.as_deref()),
            Some("sess-active")
        );
    }

    #[tokio::test]
    async fn an_unselected_active_session_clears_its_stored_model_selection() {
        use codegg_protocol::provider::SessionSelectionDto;

        let mut app = App::new_for_testing("/tmp".into());
        app.set_session(codegg::session::Session {
            id: "sess-unselected".into(),
            project_id: "/tmp".into(),
            directory: "/tmp".into(),
            ..Default::default()
        });
        app.set_models(vec!["deepseek/deepseek-v4.1-flash".to_string()]);
        app.agent_state.current_model = "deepseek/deepseek-v4.1-flash".to_string();
        app.agent_state.durable_selection = Some(crate::app::state::DurableModelSelection {
            session_id: Some("sess-unselected".into()),
            connection_id: None,
            connection_display_name: None,
            provider_kind: "deepseek".into(),
            model_id: "deepseek-v4.1-flash".into(),
        });

        dispatch_tui_command(
            &mut app,
            TuiCommand::SessionSelectionLoaded {
                session_id: "sess-unselected".into(),
                selection: Some(SessionSelectionDto::Unselected {}),
                connections: Vec::new(),
                models: Vec::new(),
                focused_connection_id: None,
                error: None,
            },
        )
        .await;

        assert!(
            app.agent_state.durable_selection.is_none(),
            "an authoritative unselected state must drop the old durable binding"
        );
    }
}

#[cfg(test)]
mod model_favorites_tests {
    use super::dispatch_tui_command;
    use crate::app::{App, TuiCommand, TuiMsg};
    use crate::components::component::DialogType;
    use crate::components::dialogs::model::ModelDialog;
    use codegg_protocol::core::ModelFavoriteDto;

    fn favorite(connection_id: Option<&str>, model_id: &str) -> ModelFavoriteDto {
        ModelFavoriteDto {
            connection_id: connection_id.map(str::to_owned),
            model_id: model_id.to_string(),
            reasoning: None,
        }
    }

    fn dialog_app() -> (App, tokio::sync::mpsc::Receiver<TuiCommand>) {
        let mut app = App::new_for_testing("/tmp/model-favorites-dispatch".into());
        let (tx, mut rx) = tokio::sync::mpsc::channel(16);
        app.tui_cmd_tx = Some(tx);
        app.process_msg(TuiMsg::OpenModelDialog);
        // Drop the open-time read queued by the dialog; these tests inject
        // completions directly.
        while rx.try_recv().is_ok() {}
        (app, rx)
    }

    fn live_dialog_state(app: &App) -> (Vec<ModelFavoriteDto>, Option<String>) {
        app.focus_manager
            .with_dialog::<ModelDialog, _>(DialogType::Model, |dialog| {
                (
                    dialog.favorites().to_vec(),
                    dialog.notice().map(str::to_owned),
                )
            })
            .expect("the model dialog is mounted")
    }

    #[tokio::test]
    async fn opening_the_picker_requests_the_daemon_favorites() {
        let mut app = App::new_for_testing("/tmp/model-favorites-open".into());
        let (tx, mut rx) = tokio::sync::mpsc::channel(16);
        app.tui_cmd_tx = Some(tx);
        app.process_msg(TuiMsg::OpenModelDialog);
        let mut queued = Vec::new();
        while let Ok(cmd) = rx.try_recv() {
            queued.push(cmd);
        }
        assert!(
            queued
                .iter()
                .any(|cmd| matches!(cmd, TuiCommand::ModelFavoritesLoad)),
            "opening the picker must read the global favorites, got {queued:?}"
        );
        assert!(
            app.focus_manager.has_dialog(DialogType::Model),
            "the picker is mounted for the favorites read"
        );
    }

    #[tokio::test]
    async fn favorites_load_completion_updates_ui_state_and_both_dialog_copies() {
        let (mut app, _rx) = dialog_app();
        let toasts_before = app.messages_state.toasts.history_len();
        let favorites = vec![favorite(Some("conn-1"), "opencode/mimo")];

        dispatch_tui_command(
            &mut app,
            TuiCommand::ModelFavoritesLoaded {
                favorites: favorites.clone(),
                revision: Some(3),
                error: None,
            },
        )
        .await;

        assert_eq!(app.ui_state.model_favorites, favorites);
        assert_eq!(app.ui_state.model_favorites_revision, Some(3));
        assert!(app.ui_state.model_favorites_loaded);
        assert_eq!(
            app.dialog_state.model_dialog.favorites(),
            favorites.as_slice()
        );
        assert_eq!(app.dialog_state.model_dialog.notice(), None);
        assert_eq!(live_dialog_state(&app), (favorites, None));
        assert_eq!(
            app.messages_state.toasts.history_len(),
            toasts_before,
            "favorites feedback stays in the dialog, not the toast surface"
        );
    }

    #[tokio::test]
    async fn favorites_load_failure_preserves_the_previous_list_and_reports_a_dialog_notice() {
        let (mut app, _rx) = dialog_app();
        let previous = vec![favorite(Some("conn-1"), "opencode/mimo")];
        dispatch_tui_command(
            &mut app,
            TuiCommand::ModelFavoritesLoaded {
                favorites: previous.clone(),
                revision: Some(2),
                error: None,
            },
        )
        .await;
        let toasts_before = app.messages_state.toasts.history_len();

        dispatch_tui_command(
            &mut app,
            TuiCommand::ModelFavoritesLoaded {
                favorites: Vec::new(),
                revision: None,
                error: Some("daemon offline".to_string()),
            },
        )
        .await;

        assert_eq!(
            app.ui_state.model_favorites, previous,
            "a failed read must not erase the last daemon-confirmed list"
        );
        assert_eq!(app.ui_state.model_favorites_revision, Some(2));
        assert!(app.ui_state.model_favorites_loaded);
        assert_eq!(
            app.dialog_state.model_dialog.notice(),
            Some("Favorites unavailable: daemon offline")
        );
        let (live_favorites, live_notice) = live_dialog_state(&app);
        assert_eq!(live_favorites, previous);
        assert_eq!(
            live_notice.as_deref(),
            Some("Favorites unavailable: daemon offline")
        );
        assert_eq!(app.messages_state.toasts.history_len(), toasts_before);
    }

    #[tokio::test]
    async fn favorites_set_completion_applies_the_confirmed_list_and_revision() {
        let (mut app, _rx) = dialog_app();
        dispatch_tui_command(
            &mut app,
            TuiCommand::ModelFavoritesLoaded {
                favorites: Vec::new(),
                revision: Some(1),
                error: None,
            },
        )
        .await;
        let confirmed = vec![favorite(None, "deepseek/deepseek-v4.1-flash")];

        dispatch_tui_command(
            &mut app,
            TuiCommand::ModelFavoritesSetFinished {
                favorites: confirmed.clone(),
                revision: Some(2),
                error: None,
                conflict: false,
            },
        )
        .await;

        assert_eq!(app.ui_state.model_favorites, confirmed);
        assert_eq!(app.ui_state.model_favorites_revision, Some(2));
        assert!(app.ui_state.model_favorites_loaded);
        assert_eq!(
            app.dialog_state.model_dialog.favorites(),
            confirmed.as_slice()
        );
        assert_eq!(live_dialog_state(&app), (confirmed, None));
    }

    #[tokio::test]
    async fn favorites_set_conflict_reloads_instead_of_keeping_the_guessed_list() {
        let (mut app, mut rx) = dialog_app();
        let previous = vec![favorite(Some("conn-1"), "opencode/mimo")];
        dispatch_tui_command(
            &mut app,
            TuiCommand::ModelFavoritesLoaded {
                favorites: previous.clone(),
                revision: Some(3),
                error: None,
            },
        )
        .await;

        dispatch_tui_command(
            &mut app,
            TuiCommand::ModelFavoritesSetFinished {
                favorites: Vec::new(),
                revision: None,
                error: Some("expected 3, current 4".to_string()),
                conflict: true,
            },
        )
        .await;

        assert_eq!(
            app.ui_state.model_favorites, previous,
            "the conflict must keep the previous confirmed list until the reload"
        );
        assert_eq!(app.ui_state.model_favorites_revision, Some(3));
        assert_eq!(
            app.dialog_state.model_dialog.notice(),
            Some("Favorites not saved: expected 3, current 4")
        );
        assert!(
            matches!(rx.try_recv(), Ok(TuiCommand::ModelFavoritesLoad)),
            "a stale revision must enqueue an authoritative reload"
        );

        let authoritative = vec![favorite(None, "openai/gpt-4.1")];
        dispatch_tui_command(
            &mut app,
            TuiCommand::ModelFavoritesLoaded {
                favorites: authoritative.clone(),
                revision: Some(4),
                error: None,
            },
        )
        .await;
        assert_eq!(app.ui_state.model_favorites, authoritative);
        assert_eq!(app.ui_state.model_favorites_revision, Some(4));
        assert_eq!(live_dialog_state(&app), (authoritative, None));
    }

    #[tokio::test]
    async fn favorites_toggle_while_loading_requests_a_reload_and_signals_the_operator() {
        let (mut app, mut rx) = dialog_app();
        let favorite = favorite(None, "anthropic/claude");

        app.toggle_model_favorite(favorite);

        assert!(
            !app.ui_state.model_favorites_loaded,
            "the toggle must not optimistically mark favorites loaded"
        );
        assert!(app.ui_state.model_favorites.is_empty());
        assert_eq!(
            app.ui_state.model_favorites_revision, None,
            "no write happened, so no revision was adopted"
        );
        assert_eq!(
            app.dialog_state.model_dialog.notice(),
            Some("Favorites are still loading — try again")
        );
        assert_eq!(
            live_dialog_state(&app).1.as_deref(),
            Some("Favorites are still loading — try again")
        );
        assert!(
            matches!(rx.try_recv(), Ok(TuiCommand::ModelFavoritesLoad)),
            "a toggle before the initial read must request the read, not a write"
        );
    }
}
