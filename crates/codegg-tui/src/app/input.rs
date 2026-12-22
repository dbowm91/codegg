//! Synchronous component and user-intent routing.
//!
//! process_msg is the adapter from component/user intent (TuiMsg) to
//! immediate UI state changes or explicit runtime effects (TuiCommand).
//! Async completions never enter through this path; they are applied by the
//! runtime dispatch boundary.

use super::*;

impl App {
    /// Send one session launch. The placement decides whether the daemon
    /// reuses a checkout or mints one; every creation and every switch in the
    /// worktree line arrives here, so there is one launch construction and not
    /// one per caller.
    fn launch_placement(
        &mut self,
        parent_session_id: Option<String>,
        placement: codegg::protocol::core::SessionLaunchPlacementDto,
    ) {
        let Some(project_id) = self
            .active_project_id()
            .map(str::to_string)
            .or_else(|| self.active_project_key())
        else {
            self.show_short_or_info(
                crate::components::dialogs::info::InfoType::Usage,
                vec!["No project is active — pick one before launching a session".to_string()],
            );
            return;
        };
        let intent = if parent_session_id.is_some() {
            codegg::protocol::core::SessionLaunchIntentDto::Fork
        } else {
            codegg::protocol::core::SessionLaunchIntentDto::New
        };
        if let Some(ref tx) = self.tui_cmd_tx {
            let _ = send_tui(
                tx,
                TuiCommand::SessionLaunch {
                    project_id,
                    intent,
                    parent_session_id,
                    placement,
                    idempotency_key: format!("tui-launch-{}", uuid::Uuid::new_v4()),
                },
            );
        }
    }

    pub fn process_msg(&mut self, msg: TuiMsg) {
        tracing::debug!(target: "codegg::tui::app", "process_msg: {:?}", msg);
        match msg {
            TuiMsg::SubmitPrompt => self.send_prompt(),
            TuiMsg::NavigateUp => self.navigate_up(),
            TuiMsg::NavigateDown => self.navigate_down(),
            TuiMsg::CycleAgent => self.cycle_agent(),
            TuiMsg::OpenModelDialog => self.open_dialog(Dialog::Model),
            // `/agents` manages; it does not select: the message lands on the one key map `/panels` uses.
            TuiMsg::OpenAgentDialog => {
                if let Some(error) = crate::commands::agent_editor::open_agents_box(self) {
                    self.messages_state.toasts.error(&error);
                }
            }
            TuiMsg::OpenSessionDialog => self.open_dialog(Dialog::Session),
            // `?` opens the read-only help box (ADR-0100). The composer's
            // copy verb lives in the composer's contextual space menu.
            TuiMsg::OpenHelpDialog => self.open_dialog(Dialog::Help(HelpRoute::Command)),
            TuiMsg::CopyComposerSelection => self.copy_composer_selection(),
            TuiMsg::OpenTreeDialog => {
                self.enqueue_tui_command(TuiCommand::OpenTreeDialog);
            }
            TuiMsg::OpenThemeDialog => self.open_dialog(Dialog::Theme),
            // The footer's element picker. The commit owns both halves - the row repaint and the fire-and-forget preference write.
            TuiMsg::StatusLineCommit { segments } => {
                crate::commands::appearance::commit_status_line(self, &segments);
                self.close_dialog();
            }
            TuiMsg::StatusLineRevert { segments } => {
                crate::commands::appearance::revert_status_line(self, &segments);
                self.close_dialog();
            }
            TuiMsg::OpenSessionPanelSections => {
                crate::commands::appearance::dispatch_session_panel_sections(self);
            }
            TuiMsg::OpenMcpDialog => self.open_dialog(Dialog::Mcp),
            TuiMsg::SessionPanelSectionsPreview { sections } => {
                self.sidebar.set_sections(
                    crate::components::session_sections::SessionPanelSelection::from_ids(&sections),
                );
            }
            TuiMsg::SessionPanelSectionsCommit { sections } => {
                crate::commands::appearance::commit_session_panel_sections(self, &sections);
                self.close_dialog();
            }
            TuiMsg::SessionPanelSectionsRevert { sections } => {
                crate::commands::appearance::revert_session_panel_sections(self, &sections);
                self.close_dialog();
            }
            TuiMsg::OpenShareDialog => {
                if let Some(ref session) = self.session_state.session {
                    let session_id = session.id.clone();
                    self.enqueue_tui_command(TuiCommand::ShareSession { session_id });
                }
            }

            TuiMsg::OpenImportDialog => self.open_dialog(Dialog::Import),
            TuiMsg::OpenDiffDialog {
                old_content,
                new_content,
                title,
            } => {
                self.enqueue_tui_command(TuiCommand::OpenDiffDialog {
                    old_content,
                    new_content,
                    title,
                });
            }
            TuiMsg::SelectModel {
                model,
                reasoning,
                target,
            } => {
                if target == crate::components::dialogs::model::ModelTarget::CommitMessage {
                    // The commit-message model belongs to the Git panel, not
                    // the session: a pick here must not change what the next
                    // turn runs.
                    crate::commands::git_panel::set_commit_model(self, model, reasoning);
                    self.close_dialog();
                    return;
                }
                if target == crate::components::dialogs::model::ModelTarget::Advisor {
                    // The advisor's model belongs to the checkout, not the session: an `/advisor` pick must not change what the next turn runs.
                    crate::commands::diagnostics::dispatch_advisor_model(self, &model);
                    self.close_dialog();
                    return;
                }
                self.agent_state.current_model = model.clone();
                self.dialog_state
                    .model_dialog
                    .set_current(&self.agent_state.current_model);
                if let Some(idx) = self.agent_state.models.iter().position(|m| m == &model) {
                    self.agent_state.model_idx = idx;
                }
                if let Some(tab) = self.project_tabs.active_mut() {
                    tab.model = model.clone();
                }
                // The level picked in the box travels in the *same*
                // durable request as the model. Writing it separately bumped
                // the preference row before the reasoning write compared its
                // own cached revision, so the user's selection conflicted
                // with itself. Five writes became one.
                let reasoning_override = reasoning
                    .as_ref()
                    .and_then(crate::commands::reasoning::override_for);
                self.persist_model_selection(&model);
                // `persist_model_selection` writes only the last-used
                // *preference*. The daemon resolves turns from its durable
                // `SessionSelection`, so without this the box, the tab and
                // the status line agreed while the turn ran the stored model.
                self.persist_durable_model_selection_with(model.clone(), reasoning_override);
                self.close_dialog();
            }
            TuiMsg::ToggleModelFavorite { favorite } => {
                self.toggle_model_favorite(favorite);
            }
            TuiMsg::SelectSession(session) => {
                // Cancel research and memory tasks from the previous session.
                use crate::task_lifecycle::TuiTaskKind;
                self.task_registry.cancel_kind(TuiTaskKind::Research);
                self.task_registry.cancel_kind(TuiTaskKind::Memory);
                self.task_registry.cancel_kind(TuiTaskKind::GitStatus);
                // Close first: `close_dialog` cancels the `Command` task kind
                // and the session request tokens, so activating first aborted
                // the request whose completion binds the session and loads
                // its transcript — the row opened to an empty buffer.
                self.close_dialog();
                crate::commands::sessions::start_activate_session(self, session.id);
                // Refresh sidebar git status for the new project.
                crate::commands::git_sidebar::start_refresh_git_sidebar(self);
            }
            TuiMsg::SubmitConnect => {
                self.handle_connect_send();
            }
            TuiMsg::CancelOAuthConnect { flow_id } => {
                self.cancel_oauth_connect(flow_id);
            }
            TuiMsg::CloseDialog => {
                let _ = self.dialog_state.project_init_draft.take();
                if self.ui_state.dialog == Dialog::Confirm {
                    self.dialog_state.pending_delete_session = None;
                    self.dialog_state.pending_archive_session = None;
                    self.dialog_state.pending_bulk_delete = None;
                    self.dialog_state.pending_bulk_delete_ids = None;
                    self.dialog_state.pending_bulk_archive = None;
                    self.dialog_state.pending_bulk_archive_ids = None;
                    self.dialog_state.pending_shell_command = None;
                    self.dialog_state.pending_connection_lifecycle = None;
                    self.dialog_state.pending_workspace_file_delete = None;
                    self.dialog_state.pending_repos_action = None;
                    let _ = self.dialog_state.pending_policy_confirm.take();
                }
                self.close_dialog();
            }
            // ── Project chat window intents ──────────────────────────
            TuiMsg::ChatSend { body, reply_to } => {
                if let Some(project_id) = self.chat_panel_project.clone() {
                    crate::commands::chat::start_chat_send(self, project_id, body, reply_to);
                }
            }
            TuiMsg::ChatEdit { message_id, body } => {
                if let Some(project_id) = self.chat_panel_project.clone() {
                    crate::commands::chat::start_chat_edit(self, project_id, message_id, body);
                }
            }
            TuiMsg::ChatRedact { message_id } => {
                if let Some(project_id) = self.chat_panel_project.clone() {
                    crate::commands::chat::start_chat_redact(self, project_id, message_id, None);
                }
            }
            TuiMsg::ChatMarkRead => {
                if let Some(project_id) = self.chat_panel_project.clone() {
                    crate::commands::chat::start_chat_read(self, project_id);
                }
            }
            TuiMsg::ChatLoadOlder => {
                if let Some(project_id) = self.chat_panel_project.clone() {
                    crate::commands::chat::start_chat_load_older(self, project_id);
                }
            }
            TuiMsg::ChatRefresh => {
                if let Some(project_id) = self.chat_panel_project.clone() {
                    crate::commands::chat::start_chat_history(self, project_id);
                }
            }
            TuiMsg::ChatSwitchChannel { channel_id } => {
                if let Some(project_id) = self.chat_panel_project.clone() {
                    crate::commands::chat::start_chat_switch_channel(self, project_id, channel_id);
                }
            }
            TuiMsg::ChatPagingUnsupported => {
                self.messages_state
                    .toasts
                    .warning("This daemon does not support loading older chat history");
            }
            TuiMsg::ChatComposerSeed(seed) => {
                self.arm_chat_composer(seed);
            }
            TuiMsg::CancelChatComposer => {
                // `Esc` inside a panel is the **mode switch**, not a panel
                // exit: it backs out of the armed compose context and leaves
                // the keyboard where it was. With no context armed there is
                // nothing to cancel, so the key is a no-op rather than a
                // silent focus move.
                self.cancel_chat_composer();
            }
            TuiMsg::AgentAction { selection, name } => {
                crate::commands::agent_editor::apply_agent_selection(self, selection, &name);
            }
            TuiMsg::AgentsClose => {
                crate::commands::agent_editor::close_agents_box(self);
            }
            TuiMsg::AgentScopeChosen {
                purpose,
                name,
                scope,
            } => {
                crate::commands::agent_editor::apply_agent_scope_choice(
                    self, purpose, &name, scope,
                );
            }
            TuiMsg::ProjectInitApprove => {
                let Some(draft) = self.dialog_state.project_init_draft.take() else {
                    return;
                };
                let context = self.project_execution_context();
                if let Ok(context) = context {
                    if context.project_id.as_deref() == Some(draft.project_id.as_str())
                        && context.workspace_id.as_deref() == Some(draft.workspace_id.as_str())
                    {
                        if let Some(token) = draft.draft_token {
                            self.close_dialog();
                            self.enqueue_tui_command(TuiCommand::ProjectInitPublish {
                                project_id: draft.project_id,
                                workspace_id: draft.workspace_id,
                                draft_token: token,
                            });
                        } else {
                            self.close_dialog();
                            self.show_short_or_info(
                                crate::components::dialogs::info::InfoType::ProjectInit,
                                vec!["AGENTS.md already matches the generated proposal".to_string()],
                            );
                        }
                    } else {
                        self.messages_state
                            .toasts
                            .error("Active project changed; preview cancelled without writing");
                        self.close_dialog();
                    }
                } else {
                    self.messages_state
                        .toasts
                        .error("Active project unavailable; preview cancelled without writing");
                    self.close_dialog();
                }
            }
            TuiMsg::ProjectAgentTrustAnswer { allowed } => {
                crate::commands::agent_trust::start_project_agent_trust_record(self, allowed);
            }
            TuiMsg::ConfirmResult(confirmed) => {
                self.close_dialog();
                if confirmed == Some(true) {
                    if crate::commands::policy::apply_policy_confirm_result(self, true) {
                        return;
                    }
                    if let Some(pending) = self.dialog_state.pending_workspace_file_delete.take() {
                        crate::commands::file_tree::apply_pending_delete_confirmation(
                            self, pending,
                        );
                    } else if let Some(action) = self.dialog_state.pending_repos_action.take() {
                        crate::commands::repos::apply_confirmed_action(self, action);
                    } else if let Some((action, connection_id, expected_revision)) =
                        self.dialog_state.pending_connection_lifecycle.take()
                    {
                        let _ = self.enqueue_tui_command(TuiCommand::ConnectionLifecycle {
                            action,
                            connection_id,
                            expected_revision,
                        });
                    } else if let Some(session_id) = self.dialog_state.pending_delete_session.take()
                    {
                        let undo_id = session_id.clone();
                        if self.enqueue_tui_command(TuiCommand::DeleteSession { session_id }) {
                            self.undo_session_id = Some(undo_id);
                            self.undo_until =
                                Some(Instant::now() + std::time::Duration::from_secs(30));
                            self.status_bar
                                .set_undo_message("Session deleted — press U to undo");
                        }
                    } else if let Some((session_id, unarchive)) =
                        self.dialog_state.pending_archive_session.take()
                    {
                        self.enqueue_tui_command(TuiCommand::ArchiveSession {
                            session_id,
                            unarchive,
                        });
                    } else if let Some(_count) = self.dialog_state.pending_bulk_delete.take() {
                        let ids = self
                            .dialog_state
                            .pending_bulk_delete_ids
                            .take()
                            .unwrap_or_default();
                        if self.enqueue_tui_command(TuiCommand::BulkDelete { session_ids: ids }) {
                            self.dialog_state.session_dialog.toggle_bulk_mode();
                        }
                    } else if let Some((_count, unarchive)) =
                        self.dialog_state.pending_bulk_archive.take()
                    {
                        let ids = self
                            .dialog_state
                            .pending_bulk_archive_ids
                            .take()
                            .unwrap_or_default();
                        if self.enqueue_tui_command(TuiCommand::BulkArchive {
                            session_ids: ids,
                            unarchive,
                        }) {
                            self.dialog_state.session_dialog.toggle_bulk_mode();
                        }
                    } else if let Some((command, promote_after, cwd)) =
                        self.dialog_state.pending_shell_command.take()
                    {
                        self.enqueue_tui_command(TuiCommand::RunHumanShell {
                            command,
                            promote_after,
                            cwd,
                            confirmed_dangerous: true,
                        });
                    }
                } else {
                    self.dialog_state.pending_delete_session = None;
                    self.dialog_state.pending_archive_session = None;
                    self.dialog_state.pending_bulk_delete = None;
                    self.dialog_state.pending_bulk_delete_ids = None;
                    self.dialog_state.pending_bulk_archive = None;
                    self.dialog_state.pending_bulk_archive_ids = None;
                    self.dialog_state.pending_shell_command = None;
                    self.dialog_state.pending_connection_lifecycle = None;
                    self.dialog_state.pending_workspace_file_delete = None;
                    self.dialog_state.pending_repos_action = None;
                    // Cancelling a mode-change dialog changes nothing.
                    let _ = self.dialog_state.pending_policy_confirm.take();
                }
            }
            TuiMsg::McpAction {
                server_name,
                action,
            } => {
                match action.as_str() {
                    "Configure OAuth" => {
                        self.close_dialog();
                        self.show_short_or_info(
                            crate::components::dialogs::info::InfoType::Usage,
                            vec![format!(
                                "OAuth for {} - configure in .codegg/mcp.json",
                                server_name
                            )],
                        );
                    }
                    "Browse Resources" => {
                        if let Some(ref mut mcp) = self.dialog_state.mcp_dialog {
                            mcp.browse_mode = BrowseMode::Resources { selected: 0 };
                            mcp.action_mode = false;
                        }
                        self.close_dialog();
                    }
                    "Wait" => {
                        self.close_dialog();
                        self.show_short_or_info(
                            crate::components::dialogs::info::InfoType::Usage,
                            vec!["Server is connecting, please wait...".to_string()],
                        );
                    }
                    "Configure" => {
                        self.close_dialog();
                        self.show_short_or_info(
                            crate::components::dialogs::info::InfoType::Usage,
                            vec![format!("Configure {} - edit .codegg/mcp.json", server_name)],
                        );
                    }
                    "Disconnect" | "Reconnect" | "Connect" | "Remove" => {
                        // The action's state is reflected by the server list; do not toast its click.
                        self.close_dialog();
                    }
                    _ => {
                        self.close_dialog();
                    }
                }
            }
            TuiMsg::KeybindChanged {
                action: _,
                binding: _,
            } => {
                if let Some(ref kd) = self.dialog_state.keybind_dialog {
                    if let Some(keybinds) = &mut self.ui_state.keybinds {
                        keybinds.bindings = kd.bindings.clone();
                    } else {
                        self.ui_state.keybinds = Some(crate::input::KeybindConfig {
                            bindings: kd.bindings.clone(),
                        });
                    }
                }
                self.close_dialog();
            }
            TuiMsg::ConfirmDeleteSession { session_id } => {
                let msg = "Delete this session? This cannot be undone.".to_string();
                self.dialog_state.pending_delete_session = Some(session_id.clone());
                self.push_dialog(
                    Dialog::Confirm,
                    Box::new(ConfirmDialog::new("Delete Session".to_string(), msg)),
                );
            }
            TuiMsg::ConfirmArchiveSession {
                session_id,
                unarchive,
            } => {
                let (title, msg) = if unarchive {
                    ("Unarchive Session", "Unarchive this session?")
                } else {
                    ("Archive Session", "Archive this session?")
                };
                self.dialog_state.pending_archive_session = Some((session_id.clone(), unarchive));
                self.push_dialog(
                    Dialog::Confirm,
                    Box::new(ConfirmDialog::new(title.to_string(), msg.to_string())),
                );
            }
            TuiMsg::ConfirmBulkDelete { count, session_ids } => {
                let msg = format!("Delete {} selected sessions? This cannot be undone.", count);
                self.dialog_state.pending_bulk_delete = Some(count);
                self.dialog_state.pending_bulk_delete_ids = Some(session_ids);
                self.push_dialog(
                    Dialog::Confirm,
                    Box::new(ConfirmDialog::new("Delete Sessions".to_string(), msg)),
                );
            }
            TuiMsg::ConfirmBulkArchive {
                count,
                unarchive,
                session_ids,
            } => {
                let (title, msg) = if unarchive {
                    (
                        "Unarchive Sessions",
                        format!("Unarchive {} selected sessions?", count),
                    )
                } else {
                    (
                        "Archive Sessions",
                        format!("Archive {} selected sessions?", count),
                    )
                };
                self.dialog_state.pending_bulk_archive = Some((count, unarchive));
                self.dialog_state.pending_bulk_archive_ids = Some(session_ids);
                self.push_dialog(
                    Dialog::Confirm,
                    Box::new(ConfirmDialog::new(title.to_string(), msg)),
                );
            }
            TuiMsg::SelectTheme { theme_name } => {
                if let Some(theme) = self.theme_registry.get_tui(&theme_name) {
                    self.ui_state.theme = Arc::new(theme);
                    self.persist_theme_selection(&theme_name);
                } else {
                    self.show_short_or_info(
                        crate::components::dialogs::info::InfoType::Usage,
                        vec![format!("Unknown theme: {}", theme_name)],
                    );
                }
                self.dialog_state.theme_picker = None;
                self.close_dialog();
            }
            TuiMsg::ThemePreviewChanged { theme_id } => {
                // Live preview only. Don't persist; don't change the
                // picker's `original_id` (already captured on the first
                // navigation). Don't close anything.
                if let Some(theme) = self.theme_registry.get_tui(&theme_id) {
                    self.ui_state.theme = Arc::new(theme);
                }
            }
            TuiMsg::ThemeCommit { theme_id } => {
                if let Some(theme) = self.theme_registry.get_tui(&theme_id) {
                    self.ui_state.theme = Arc::new(theme);
                    self.persist_theme_selection(&theme_id);
                } else {
                    self.show_short_or_info(
                        crate::components::dialogs::info::InfoType::Usage,
                        vec![format!("Unknown theme: {}", theme_id)],
                    );
                }
                self.dialog_state.theme_picker = None;
                self.close_dialog();
            }
            TuiMsg::ThemeRevert => {
                // Revert the live theme to the one that was active when
                // the picker opened. Falls back to the default id if the
                // picker's `original_id` is somehow missing.
                let target = self
                    .dialog_state
                    .theme_picker
                    .as_ref()
                    .and_then(|p| p.preview_original_id())
                    .unwrap_or_else(|| codegg::theme::registry::DEFAULT_THEME_ID.to_string());
                if let Some(theme) = self.theme_registry.get_tui(&target) {
                    self.ui_state.theme = Arc::new(theme);
                }
                self.dialog_state.theme_picker = None;
                self.close_dialog();
            }
            TuiMsg::SelectTreeSession { session_id: _ } => {
                self.close_dialog();
            }
            TuiMsg::ForkTreeSession { session_id } => {
                self.close_dialog();
                if let Some(ref tx) = self.tui_cmd_tx {
                    let _ = send_tui(tx, TuiCommand::ForkSession { session_id });
                }
            }
            TuiMsg::ForkSession { session_id } => {
                self.close_dialog();
                if let Some(ref tx) = self.tui_cmd_tx {
                    let _ = send_tui(tx, TuiCommand::ForkSession { session_id });
                }
            }
            // Launch a session into an isolated checkout.
            TuiMsg::LaunchSession {
                parent_session_id,
                worktree_id,
            } => {
                let placement = match worktree_id {
                    Some(worktree_id) => {
                        codegg::protocol::core::SessionLaunchPlacementDto::ExistingManagedWorktree {
                            worktree_id,
                        }
                    }
                    None => codegg::protocol::core::SessionLaunchPlacementDto::NewManagedCheckout {
                        base_ref: None,
                        target_branch: None,
                    },
                };
                self.launch_placement(parent_session_id, placement);
            }
            // `/Worktree new [name]`. The same launch path, with the
            // placement chosen for the caller — one creation path, not two.
            TuiMsg::WorktreeCreate { name } => {
                let placement =
                    codegg::protocol::core::SessionLaunchPlacementDto::NewManagedCheckout {
                        base_ref: None,
                        target_branch: name,
                    };
                self.launch_placement(None, placement);
            }
            TuiMsg::LaunchNeedsCheckout => {
                self.show_short_or_info(
                    crate::components::dialogs::info::InfoType::Usage,
                    vec!["This session runs in the project's own root — it has no managed checkout to reuse".to_string()],
                );
            }
            TuiMsg::SubmitImportPreview => {
                self.handle_import_send();
            }
            TuiMsg::ConfirmImport => {
                self.handle_import_send();
            }
            TuiMsg::SubmitSelectionUpdate {
                session_id,
                connection_id,
                connection_revision,
                model_id,
                catalog_revision,
            } => {
                crate::commands::session_selection::start_selection_update(
                    self,
                    session_id,
                    connection_id,
                    model_id,
                    connection_revision,
                    catalog_revision,
                );
            }
            TuiMsg::OpenConnectionRotation {
                connection_id,
                expected_revision,
            } => {
                self.open_connection_rotation_dialog(connection_id, expected_revision);
            }
            TuiMsg::ConnectionFocusChanged { connection_id } => {
                // The model pane is scoped to one connection, so a highlight
                // move has to refetch that connection's catalog. Dispatching
                // this as a command (not doing the read inline) keeps the
                // key handler off the daemon round-trip, which is the same
                // boundary every other dialog read respects.
                if let Some(tx) = self.tui_cmd_tx.clone() {
                    let _ = send_tui(
                        &tx,
                        TuiCommand::SessionSelectionRefresh {
                            focus_connection_id: Some(connection_id),
                        },
                    );
                }
            }
            TuiMsg::ConnectionLifecycle {
                action,
                connection_id,
                expected_revision,
            } => {
                if matches!(
                    action,
                    ConnectionLifecycleAction::Delete | ConnectionLifecycleAction::Purge
                ) {
                    let (title, message) = match action {
                        ConnectionLifecycleAction::Delete => (
                            "Delete Provider Connection",
                            "Delete this connection and its history? A row still in use is kept.",
                        ),
                        ConnectionLifecycleAction::Purge => (
                            "Purge Provider Connection",
                            "Permanently purge this tombstoned connection and its history?",
                        ),
                        other => {
                            tracing::warn!(
                                ?other,
                                "unexpected ConnectionLifecycleAction in match arm"
                            );
                            return;
                        }
                    };
                    self.dialog_state.pending_connection_lifecycle =
                        Some((action, connection_id, expected_revision));
                    self.push_dialog(
                        Dialog::Confirm,
                        Box::new(ConfirmDialog::new(title.to_string(), message.to_string())),
                    );
                } else {
                    let _ = self.enqueue_tui_command(TuiCommand::ConnectionLifecycle {
                        action,
                        connection_id,
                        expected_revision,
                    });
                }
            }
            TuiMsg::SubmitPermission { choice_index } => {
                let choice = match choice_index {
                    0 => codegg::permission::PermissionChoice::AllowOnce,
                    1 => codegg::permission::PermissionChoice::AlwaysAllow,
                    2 => codegg::permission::PermissionChoice::DenyOnce,
                    3 => codegg::permission::PermissionChoice::AlwaysDeny,
                    _ => return,
                };
                if let Some(ref perm_id) = self.dialog_state.permission_perm_id {
                    let perm_id = perm_id.clone();
                    // Transport selection must follow what the app actually
                    // holds, not `AppMode` alone — same rule as
                    // `prompt_turn.rs`. `RemoteCore` covers both the
                    // WebSocket attach frontend (owns `remote_send_tx`) and
                    // the socket-daemon frontend (owns only `core_client`,
                    // `remote_send_tx` is `None`). Gating on the mode alone
                    // sent the socket-daemon approval into the absent
                    // channel: `send_remote_message` hit its `None` arm and
                    // dropped the message after only a `tracing::warn!`. The
                    // daemon-side waiter stayed parked on an unbounded human
                    // wait with the dialog already torn down, so approving
                    // hung the turn forever with no visible error.
                    if self.is_ws_attach_transport() {
                        let choice = match choice {
                            codegg::permission::PermissionChoice::AllowOnce => "allow",
                            codegg::permission::PermissionChoice::AlwaysAllow => "always_allow",
                            codegg::permission::PermissionChoice::DenyOnce => "deny",
                            codegg::permission::PermissionChoice::AlwaysDeny => "always_deny",
                        };
                        self.send_remote_message(RemoteTuiMessage::PermissionResponse {
                            id: perm_id,
                            choice: choice.to_string(),
                        });
                    } else {
                        self.send_local_permission_response(perm_id, choice);
                    }
                }
                self.dialog_state.permission_dialog = None;
                self.dialog_state.permission_perm_id = None;
                self.close_dialog();
                // A batch can raise several approvals; each one that is
                // answered hands the screen to the next rather than leaving it
                // queued with no visible way back to it.
                self.promote_next_permission();
            }
            TuiMsg::PolicyOptionSelected {
                approval_mode,
                sandbox_profile,
            } => {
                // `resolve_policy_selection` tears the selector down and
                // returns the parsed target; `request_policy_change` then
                // owns the warning matrix, any extra confirmation, and the
                // daemon CAS. Neither step can be skipped from here.
                if let Some((mode, profile)) = crate::commands::policy::resolve_policy_selection(
                    self,
                    approval_mode,
                    sandbox_profile,
                ) {
                    crate::commands::policy::request_policy_change(self, mode, profile);
                }
            }
            TuiMsg::QueueDeleteSelected { entry_id } => {
                // The box is **not** closed here. Delete is not a commit: the
                // user is pruning a list, and unmounting the box after each
                // one would turn "remove these three" into three open/close
                // cycles. Closing here would also requeue whatever was still
                // mounted at close time, and the box outlives the keystroke.
                crate::commands::queue::start_queue_delete(self, entry_id);
            }
            TuiMsg::QueueRefreshRequested => {
                crate::commands::queue::refresh_queue_box(self);
            }
            TuiMsg::QueueAddCommitted { text, run_at_ms } => {
                crate::commands::queue::start_queue_add(self, text, run_at_ms);
            }
            TuiMsg::QueueEditCommitted {
                entry_id,
                text,
                run_at_ms,
            } => {
                crate::commands::queue::start_queue_edit(self, entry_id, text, run_at_ms);
            }
            // Refused in the box, so the user is still sitting in the
            // duration step with their input intact. Keep the usage result in
            // the retained history rather than making it a transient alert.
            TuiMsg::QueueScheduleRejected { input } => {
                self.show_short_or_info(
                    crate::components::dialogs::info::InfoType::Usage,
                    vec![format!(
                        "\"{input}\" is not a delay this queue understands. \
                         Use a number with a unit: 30s, 5min, 2h, or 1d."
                    )],
                );
            }
            TuiMsg::QueueReorderSelected { entry_ids } => {
                crate::commands::queue::start_queue_reorder(self, entry_ids);
            }
            // A refusal changes nothing on screen, so the sentence is the
            // whole outcome: the box cannot move the row, and the operator
            // pressed the key. It stays in the retained history.
            TuiMsg::QueueReorderUnavailable { reason } => {
                self.messages_state
                    .toasts
                    .warning(crate::commands::queue::reorder_refusal_message(reason));
            }
            // The one refusal this layer makes for itself is "nothing is
            // running": `active_turn_id` is a snapshot of the session's turn
            // state, and pressing `s` into a definite no would be a round trip to
            // learn what the box already knows. A *stale* snapshot is the safe
            // direction — it sends a request the daemon can refuse truthfully —
            // so the check is a fast path, never an authority.
            TuiMsg::QueueSendNowSelected { entry_id } => {
                if self.session_state.active_turn_id.is_some() {
                    crate::commands::queue::start_queue_send_now(self, entry_id);
                } else {
                    // Nothing is running, so the prompt stays where it is.
                    // That is a fact about the session, not about the row:
                    // nothing else on screen says it, so say it here.
                    self.messages_state.toasts.warning(
                        crate::commands::queue::send_now_refusal_message(
                            crate::components::dialogs::queue::QueueSendRefusal::NoActiveTurn,
                        ),
                    );
                }
            }
            TuiMsg::QueueSendNowUnavailable { reason } => {
                self.messages_state
                    .toasts
                    .warning(crate::commands::queue::send_now_refusal_message(reason));
            }
            TuiMsg::SubmitQuestionAnswers { answers_json } => {
                if let Some(session_id) = self.dialog_state.question_session_id.take() {
                    let answers = answers_json.clone();
                    // Same transport rule as `SubmitPermission`: the
                    // socket-daemon frontend is `RemoteCore` with no
                    // `remote_send_tx`, so a mode-only gate would drop the
                    // answer into the absent channel and orphan the waiter.
                    if self.is_ws_attach_transport() {
                        let answers = serde_json::from_str::<serde_json::Value>(&answers)
                            .unwrap_or(serde_json::Value::String(answers));
                        self.send_remote_message(RemoteTuiMessage::QuestionResponse {
                            id: session_id,
                            answers,
                        });
                    } else {
                        self.send_local_question_response(session_id, answers);
                    }
                }
                self.dialog_state.question_dialog = None;
                self.dialog_state.question_session_id = None;
                self.close_dialog();
            }
            TuiMsg::SelectTemplate { key, template } => {
                self.apply_template(key, *template);
                self.dialog_state.template_dialog = None;
                self.close_dialog();
            }
            TuiMsg::GotoMessage { index } => {
                self.messages_state.messages.select_index(index);
                self.dialog_state.goto_dialog = None;
                self.close_dialog();
            }
            TuiMsg::CopyShareUrl => {
                if let Some(ref mut share) = self.dialog_state.share_dialog {
                    if !share.copy_url() {
                        self.messages_state.toasts.error("Failed to copy URL");
                    }
                }
                self.dialog_state.share_dialog = None;
                self.close_dialog();
            }
            TuiMsg::ToggleSidebar => self.toggle_sidebar(),
            TuiMsg::MoveDirection(dir) => crate::commands::panels::move_directionally(self, dir),
            TuiMsg::FocusPanelAt { placement } => {
                crate::commands::panels::focus_panel_at(self, placement)
            }
            TuiMsg::TerminalPanelFocus { handle } => {
                crate::commands::interactive_terminal::focus_terminal_panel(self, &handle)
            }
            TuiMsg::TerminalPanelBlur { handle } => {
                crate::commands::interactive_terminal::blur_terminal_panel(self, &handle)
            }
            TuiMsg::TerminalPanelInput { handle, bytes } => {
                crate::commands::interactive_terminal::queue_terminal_input(self, handle, bytes)
            }
            TuiMsg::TerminalPanelClear { handle } => {
                crate::commands::interactive_terminal::clear_terminal(self, &handle)
            }
            TuiMsg::StartTerminal => {
                crate::commands::interactive_terminal::spawn_default_terminal_for_panel(self)
            }
            TuiMsg::SelectPanel { panel } => {
                // Focus follows the pick: the manager exists to get the user
                // *to* a panel, and landing there without the keyboard would
                // make the choice look inert.
                self.close_dialog();
                if crate::commands::panels::select_panel(self, panel)
                    == crate::commands::panels::SelectOutcome::Selected
                {
                    crate::commands::panels::focus_panel(self);
                }
            }
            TuiMsg::SetPanelPlacement { placement } => {
                // The manager stays open: moving the panel does not end the
                // box, and closing it would throw away a half-typed filter
                // over a change the user may want to undo with the next key.
                crate::commands::panels::set_panel_placement(self, placement);
                crate::commands::panels::sync_manager_placement(self);
            }
            TuiMsg::CyclePanelPlacement => {
                crate::commands::panels::cycle_manager_placement(self);
            }
            TuiMsg::MovePanelTo { panel, placement } => {
                crate::commands::panels::move_manager_panel(self, panel, placement);
            }
            TuiMsg::SavePanelHotkey { digit, panel } => {
                crate::commands::panels::save_panel_hotkey(self, digit, panel)
            }
            TuiMsg::ToggleTasksList => self.toggle_tasks_list(),
            TuiMsg::ToggleFullscreen => self.toggle_fullscreen(),
            TuiMsg::ToggleReasoning => self.toggle_reasoning(),
            TuiMsg::ToggleTts => self.toggle_tts(),
            TuiMsg::CycleModelForward => self.cycle_model_forward(),
            TuiMsg::CycleModelBackward => self.cycle_model_backward(),
            TuiMsg::ClearSession => self.clear_session(),
            TuiMsg::ToggleSessionScope => self.toggle_session_scope(),
            TuiMsg::ToggleSessionShowEmpty => self.toggle_session_show_empty(),
            TuiMsg::CleanupEmptySessions => {
                crate::commands::sessions::start_empty_cleanup(self);
            }
            TuiMsg::NewSession => self.new_session(),
            TuiMsg::CloseSession => self.close_session(),
            TuiMsg::CharInput(c) => self.on_char(c),
            TuiMsg::Backspace => self.prompt_state.prompt.backspace(),
            TuiMsg::Delete => self.prompt_state.prompt.delete(),
            TuiMsg::CursorLeft => self.prompt_state.prompt.cursor_left(),
            TuiMsg::CursorRight => self.prompt_state.prompt.cursor_right(),
            TuiMsg::CursorHome => self.prompt_state.prompt.cursor_home(),
            TuiMsg::CursorEnd => self.prompt_state.prompt.cursor_end(),
            TuiMsg::PageUp => self.messages_state.messages.scroll_page_up(),
            TuiMsg::PageDown => self.messages_state.messages.scroll_page_down(),
            TuiMsg::Search => {
                if self.messages_state.messages.is_searching() {
                    self.messages_state.messages.clear_search();
                } else {
                    self.ui_state.command_mode = true;
                    self.prompt_state.prompt.insert_char('/');
                    self.prompt_state.prompt.set_cursor(1);
                    self.dialog_state.command_palette.set_query("/search ");
                    self.messages_state.messages.search_visible = true;
                }
            }
            TuiMsg::SearchNext => self.messages_state.messages.search_next(),
            TuiMsg::SearchPrev => self.messages_state.messages.search_prev(),
            TuiMsg::ClearSearch => self.messages_state.messages.clear_search(),
            TuiMsg::StashPrompt => self.stash_prompt(),
            TuiMsg::RestorePrompt => self.restore_prompt(),
            TuiMsg::CopyMessage => self.copy_message(),
            TuiMsg::Quit => self.quit(),
            TuiMsg::ExternalEditor => self.open_external_editor(),
            TuiMsg::OpenProjectPicker => self.open_project_picker(),
            TuiMsg::NextProjectTab => {
                if let Some(tx) = self.tui_cmd_tx.clone() {
                    let _ = send_tui(&tx, TuiCommand::NextProjectTab);
                }
            }
            TuiMsg::PreviousProjectTab => {
                if let Some(tx) = self.tui_cmd_tx.clone() {
                    let _ = send_tui(&tx, TuiCommand::PreviousProjectTab);
                }
            }
            TuiMsg::CloseProjectTab => {
                if let Some(tx) = self.tui_cmd_tx.clone() {
                    let _ = send_tui(&tx, TuiCommand::CloseProjectTab);
                }
            }
            TuiMsg::SelectProjectTabByIndex { index } => {
                self.select_project_tab_by_visible_index(index);
            }
            // Subagent tabs are frontend-local view state over projection
            // rows, so they dispatch straight to `App` rather than over the
            // `tui_cmd_tx` command channel the project-tab arms use: there is
            // no daemon-side tab to keep in step, and routing a pure view
            // change through the command transport would invent a message the
            // core has no business handling.
            TuiMsg::OpenSubagentTab { task_id } => {
                self.open_subagent_tab(&task_id);
            }
            TuiMsg::NextCenterTab => self.next_center_tab(),
            TuiMsg::PreviousCenterTab => self.previous_center_tab(),
            TuiMsg::CloseCenterTab => self.close_center_tab(),
            TuiMsg::ToggleComposerMode => {
                crate::commands::work_orders::toggle_composer_mode(self);
            }
            TuiMsg::TaskScheduleConfirm {
                delay_text,
                not_before_text,
                repeat_text,
                sequential,
                lane_id,
                queue_insert_position,
                queue_expected_revision,
                external_trigger,
                gate_join_all,
                model,
            } => {
                crate::commands::work_orders::confirm_task_schedule(
                    self,
                    delay_text,
                    not_before_text,
                    repeat_text,
                    sequential,
                    lane_id,
                    queue_insert_position,
                    queue_expected_revision,
                    external_trigger,
                    gate_join_all,
                    model,
                );
            }
            TuiMsg::TaskScheduleMove { delta } => {
                crate::commands::work_orders::move_sheet_selection(self, delta);
            }
            TuiMsg::TaskViewMove { delta } => {
                crate::commands::work_orders::move_task_view_selection(self, delta);
            }
            TuiMsg::TaskViewReorder { delta } => {
                crate::commands::work_orders::start_lane_reorder(self, delta);
            }
            TuiMsg::TaskViewOpen => {
                crate::commands::work_orders::open_selected_task(self);
            }
            TuiMsg::TaskViewRefresh => {
                crate::commands::work_orders::refresh_task_view(self);
            }
            TuiMsg::TaskViewCancel => {
                crate::commands::work_orders::cancel_selected_task(self);
            }
            TuiMsg::TaskViewResume => {
                crate::commands::work_orders::resume_selected_task(self);
            }
            TuiMsg::TaskViewDetail => {
                crate::commands::work_orders::fetch_selected_task_detail(self);
            }
            TuiMsg::TriggerSecretClose => {
                crate::commands::work_orders::close_trigger_secret(self);
            }
            TuiMsg::TeamTokenSecretClose => {
                crate::commands::team::close_team_token_secret(self);
            }
            TuiMsg::TaskTriggerSetup => {
                crate::commands::work_orders::setup_trigger_for_selected(self);
            }
            TuiMsg::TaskTriggerRevoke => {
                crate::commands::work_orders::revoke_trigger_for_selected(self);
            }
            TuiMsg::TaskTriggerRotate => {
                crate::commands::work_orders::rotate_trigger_for_selected(self);
            }
            TuiMsg::TaskTriggerRefresh => {
                crate::commands::work_orders::refresh_trigger_for_selected(self);
            }
            TuiMsg::OpenWorkspaceDashboard => {
                crate::commands::workspace_dashboard::open_workspace_dashboard(self);
            }
            TuiMsg::WorkspaceDashboardMove { delta } => {
                crate::commands::workspace_dashboard::move_dashboard_selection(self, delta);
            }
            TuiMsg::WorkspaceDashboardOpen => {
                crate::commands::workspace_dashboard::open_selected_dashboard_project(self);
            }
            TuiMsg::WorkspacePickerOpen { project_id } => {
                let display_name = self
                    .project_catalog
                    .entries
                    .iter()
                    .find(|entry| entry.project_id == project_id)
                    .map(|entry| entry.display_name.clone());
                crate::commands::project_picker::open_or_focus_project(
                    self,
                    project_id,
                    None,
                    display_name,
                    None,
                );
            }
            TuiMsg::WorkspaceDashboardRefresh => {
                crate::commands::workspace_dashboard::refresh_workspace_dashboard(self);
            }
            TuiMsg::WorkspaceDashboardToggleExpand => {
                crate::commands::workspace_dashboard::toggle_dashboard_expand(self);
            }
            TuiMsg::FilesOpenSelected { path } => {
                // The `/files` box is a navigator: it names a workspace-relative
                // row and `open_editor` owns everything that must be true
                // before it becomes an attachment.
                crate::commands::file_tree::open_file(self, &path);
            }
            TuiMsg::FilesClose => {
                crate::commands::file_tree::close_files_box(self);
            }
            TuiMsg::FilesRefresh => {
                crate::commands::file_tree::rebuild(self);
                crate::commands::workspace_changes::refresh(self);
            }
            TuiMsg::FilesNewFile => {
                crate::commands::file_tree::start_new_file(self);
            }
            TuiMsg::FilesNewDirectory => {
                crate::commands::file_tree::start_new_directory(self);
            }
            TuiMsg::FilesRename => {
                crate::commands::file_tree::start_rename(self);
            }
            TuiMsg::FilesUndo => {
                crate::commands::file_tree::undo_file_change(self);
            }
            TuiMsg::FilesRedo => {
                crate::commands::file_tree::redo_file_change(self);
            }
            TuiMsg::FilesDuplicate => {
                crate::commands::file_tree::duplicate_selected(self);
            }
            TuiMsg::FilesCopyName => {
                crate::commands::file_tree::copy_selected_name(self);
            }
            TuiMsg::FilesPaste => {
                crate::commands::file_tree::paste_into_selected(self);
            }
            TuiMsg::FilesTrashSelected => {
                crate::commands::file_tree::confirm_trash_selected(self);
            }
            TuiMsg::FilesDeletePermanent => {
                crate::commands::file_tree::confirm_permanent_delete_selected(self);
            }
            TuiMsg::FilesInlineChar { ch } => {
                crate::commands::file_tree::inline_edit_push(self, ch);
            }
            TuiMsg::FilesInlineBackspace => {
                crate::commands::file_tree::inline_edit_backspace(self);
            }
            TuiMsg::FilesInlineSubmit => {
                crate::commands::file_tree::submit_inline_edit(self);
            }
            TuiMsg::FilesInlineCancel => {
                crate::commands::file_tree::cancel_inline_edit(self);
            }
            TuiMsg::FilesToggle { path } => {
                crate::commands::file_tree::toggle_path(self, &path);
            }
            TuiMsg::FilesDescend { path } => {
                // The pane's root moves and the walk follows: a scope change
                // without a listing would leave the box showing the directory
                // the user just walked out of.
                crate::commands::file_tree::descend_to(self, &path);
            }
            TuiMsg::FilesAscend { path } => {
                // The authority resolves "one level up" against the unfiltered rows.
                crate::commands::file_tree::ascend_one_level(self, &path);
            }
            TuiMsg::ReposActivateSession { session_id } => {
                crate::commands::repos::activate_session(self, session_id);
            }
            TuiMsg::ReposQuickSwitch { label } => {
                crate::commands::repos::quick_switch(self, label);
            }
            TuiMsg::ReposClose => {
                crate::commands::repos::close_repos_box(self);
            }
            TuiMsg::ReposRefresh => {
                crate::commands::repos::refresh(self);
            }
            TuiMsg::ReposPinToggle { session_id } => {
                crate::commands::repos::toggle_pin(self, session_id);
            }
            TuiMsg::ReposRenameSession {
                session_id,
                new_title,
            } => {
                crate::commands::repos::rename_session(self, session_id, new_title);
            }
            TuiMsg::ReposRequestRemove { project_id, label } => {
                crate::commands::repos::request_remove_confirmation(self, project_id, label);
            }
            TuiMsg::ReposForkSession { session_id } => {
                crate::commands::repos::fork_same_worktree(self, session_id);
            }
            TuiMsg::ReposForkNewWorktree {
                session_id,
                project_id,
            } => {
                crate::commands::repos::fork_new_worktree(self, session_id, project_id);
            }
            TuiMsg::ReposNewSessionOpen { project_id } => {
                let resolved = {
                    let active = self.active_project_id();
                    let current = project_id.as_deref().or(active);
                    self.repos_state.resolve_default_project_id(current)
                };
                if let Some(resolved) = resolved {
                    crate::commands::repos::request_new_session_options(self, resolved);
                }
            }
            TuiMsg::ReposNewSessionOptions { project_id } => {
                crate::commands::repos::request_new_session_options(self, project_id);
            }
            TuiMsg::ReposStartNewSession {
                project_id,
                worktree_kind,
                worktree_id,
                base_branch,
                target_branch,
            } => {
                crate::commands::repos::start_new_session(
                    self,
                    project_id,
                    worktree_kind,
                    worktree_id,
                    base_branch,
                    target_branch,
                );
            }
            TuiMsg::ReposAddRemoteHost => {
                crate::commands::repos::open_add_remote_host(self);
            }
            TuiMsg::ReposDirectoryRequest { host_id, path } => {
                crate::commands::repos::request_directory(self, host_id, path);
            }
            TuiMsg::ReposDirectoryCreate {
                host_id,
                parent,
                name,
            } => {
                crate::commands::repos::create_directory(self, host_id, parent, name);
            }
            TuiMsg::ReposDirectorySelect {
                host_id,
                path,
                label,
            } => {
                crate::commands::repos::request_directory_selection(self, host_id, path, label);
            }
            TuiMsg::SshRefresh => {
                crate::commands::ssh::refresh(self);
            }
            TuiMsg::SshConnect { host_id } => {
                crate::commands::ssh::connect_host(self, host_id);
            }
            TuiMsg::SshDelete { host_id } => {
                crate::commands::ssh::delete_host(self, host_id);
            }
            TuiMsg::SshAddSubmit { request } => {
                crate::commands::ssh::add_host(self, request);
            }
            TuiMsg::SshClose => {
                crate::commands::ssh::close_ssh_box(self);
            }
            TuiMsg::GitPanelRefresh => {
                let history = self.git_panel_state.view()
                    == crate::app::state::git_panel::GitPanelView::History;
                crate::commands::git_panel::refresh(self);
                if history {
                    crate::commands::git_panel::refresh_history(self);
                }
            }
            TuiMsg::GitPanelSetView { view } => {
                crate::commands::git_panel::set_view(self, view);
            }
            TuiMsg::GitPanelToggleStage { paths, stage } => {
                crate::commands::git_panel::toggle_stage(self, paths, stage);
            }
            TuiMsg::GitPanelOpenDiff { path, commit } => {
                crate::commands::diff_viewer::open_diff(self, path, commit);
            }
            TuiMsg::GitDiffReturnToPanel => {
                crate::commands::diff_viewer::return_to_git_panel(self);
            }
            TuiMsg::GitPanelActivatePreview => {
                crate::commands::git_panel::activate_generated_preview(self);
            }
            TuiMsg::GitPanelBlankMessage => {
                crate::commands::git_panel::blank_commit_message(self);
            }
            TuiMsg::GitPanelEditMessage => {
                crate::commands::git_panel::edit_commit_message(self);
            }
            TuiMsg::GitPanelConfirmCommit => {
                crate::commands::git_panel::confirm_commit(self);
            }
            TuiMsg::GitPanelPush { choice } => {
                crate::commands::git_panel::execute_push(self, choice);
            }
            TuiMsg::GitPanelModelPicker => {
                crate::commands::git_panel::open_model_picker(self);
            }
            TuiMsg::GitPanelClose => {
                crate::commands::git_panel::close_panel(self);
            }
            TuiMsg::DebugPanelRefresh => {
                crate::commands::debug_panel::refresh(self);
            }
            TuiMsg::DebugPanelLaunch { kind, label } => {
                crate::commands::debug_panel::launch(self, kind, label);
            }
            TuiMsg::DebugPanelSelectSession(id) => {
                crate::commands::debug_panel::select_session(self, id);
            }
            TuiMsg::DebugPanelSelectThread(id) => {
                crate::commands::debug_panel::select_thread(self, id);
            }
            TuiMsg::DebugPanelSelectFrame(id) => {
                crate::commands::debug_panel::select_frame(self, id);
            }
            TuiMsg::DebugPanelControl(action) => {
                crate::commands::debug_panel::control(self, action);
            }
            TuiMsg::DebugPanelStop => {
                crate::commands::debug_panel::stop(self);
            }
            TuiMsg::DebugPanelAddWatch(expression) => {
                crate::commands::debug_panel::add_watch(self, expression);
            }
            TuiMsg::DebugPanelRemoveWatch(index) => {
                crate::commands::debug_panel::remove_watch(self, index);
            }
            TuiMsg::DebugPanelConsoleInput(command) => {
                crate::commands::debug_panel::console_input(self, command);
            }
            TuiMsg::DebugPanelEditConfig => {
                crate::commands::editor::open_editor_in(
                    self,
                    ".codegg/debug.json",
                    codegg::protocol::document::DocumentScope::Workspace,
                );
            }
            TuiMsg::DebugPanelDocs => {
                self.debug_panel_state
                    .set_notice("Debugger docs: docs/debug.md".into());
            }
            TuiMsg::DebugPanelClose => {
                crate::commands::debug_panel::close_panel(self);
            }
            TuiMsg::Snippet(intent) => {
                crate::commands::snippet::handle_intent(self, intent);
            }
            TuiMsg::Skill { name } => {
                crate::commands::skills::dispatch_skills(self, &name);
            }
            TuiMsg::FilesSelect { path } => {
                // The surface names the row; the authority records it.
                crate::commands::file_tree::select_path(self, &path);
            }
            TuiMsg::UndoDelete => {
                if let Some(session_id) = self.undo_session_id.take() {
                    if let Some(ref tx) = self.tui_cmd_tx {
                        let _ = send_tui(tx, TuiCommand::UndoDelete { session_id });
                    }
                    self.undo_until = None;
                }
            }
            TuiMsg::ReviewOpenDiff { path } => {
                // The daemon owns the diff read.
                crate::commands::diff::start_diff(self, path);
            }
            TuiMsg::ResearchOpenRun { run_id } => {
                if let Some(ref tx) = self.tui_cmd_tx {
                    let _ = send_tui(tx, TuiCommand::ResearchLoadRun { run_id });
                }
            }
            TuiMsg::ResearchRefreshRuns => {
                if let Some(ref tx) = self.tui_cmd_tx {
                    let _ = send_tui(tx, TuiCommand::ResearchListRuns);
                }
            }
            TuiMsg::ResearchLoadSection { run_id, section } => {
                if let Some(ref tx) = self.tui_cmd_tx {
                    let _ = send_tui(tx, TuiCommand::ResearchLoadSection { run_id, section });
                }
            }
            TuiMsg::OpenSourcePreview {
                path,
                line,
                origin_label,
            } => {
                use crate::components::dialogs::source_preview::SourcePreviewDialog;
                let dialog = match origin_label {
                    Some(label) => SourcePreviewDialog::with_origin(path, line, label),
                    None => SourcePreviewDialog::new(path, line),
                };
                self.push_dialog(Dialog::SourcePreview, Box::new(dialog));
            }
            TuiMsg::OpenRunDetail { run_id } => {
                use crate::components::dialogs::run_detail::RunDetailDialog;
                use codegg_core::run_store::RunDetailView;
                let Some(run_store) = self.run_store.clone() else {
                    self.messages_state.toasts.error("Run store not available");
                    return;
                };
                let Some(tx) = self.tui_cmd_tx.clone() else {
                    self.messages_state
                        .toasts
                        .error("TUI command channel unavailable; run detail was not requested");
                    return;
                };
                let request_id = self.dialog_state.run_detail_request.begin();
                let run_id_val = codegg_core::run_store::RunId(run_id.clone());
                crate::async_cmd::spawn_registered_tui_task(
                    Some(tx),
                    &mut self.task_registry,
                    crate::task_lifecycle::TuiTaskKind::RunDetail,
                    "run_detail_load",
                    async move {
                        match run_store.get_run(&run_id_val).await {
                            Ok(Some(manifest)) => {
                                let detail = RunDetailView::from_manifest(&manifest);
                                Some(TuiCommand::OpenRunDetailLoaded {
                                    request_id,
                                    dialog: RunDetailDialog::new(detail),
                                })
                            }
                            Ok(None) => Some(TuiCommand::OpenRunDetailError {
                                request_id,
                                error: format!("Run not found: {}", run_id),
                            }),
                            Err(error) => Some(TuiCommand::OpenRunDetailError {
                                request_id,
                                error: format!("Failed to load run: {}", error),
                            }),
                        }
                    },
                );
            }
            TuiMsg::OpenJobDetail { job_id } => {
                use crate::components::dialogs::job_detail::JobDetailDialog;
                let Some(tx) = self.tui_cmd_tx.clone() else {
                    self.messages_state
                        .toasts
                        .error("TUI command channel unavailable; job detail was not requested");
                    return;
                };
                let request_id = self.dialog_state.job_detail_request.begin();
                let core_client = self.core_client.clone();
                let mut dialog = JobDetailDialog::loading(job_id.clone());
                dialog.can_cancel = !self.is_observing();
                self.push_dialog(Dialog::JobDetail, Box::new(dialog));
                crate::async_cmd::spawn_tui_task(Some(tx), "job_detail_load", async move {
                    let Some(client) = core_client else {
                        return Some(TuiCommand::OpenJobDetailLoaded {
                            request_id,
                            job_id,
                            job: None,
                            attempts: Vec::new(),
                            error: Some("Core unavailable — reconnect and retry".into()),
                            notice: None,
                        });
                    };
                    let get = codegg::core::new_request(
                        format!("job-get-{}", uuid::Uuid::new_v4()),
                        codegg::protocol::core::CoreRequest::JobGet {
                            job_id: job_id.clone(),
                        },
                    );
                    let attempts = codegg::core::new_request(
                        format!("job-attempts-{}", uuid::Uuid::new_v4()),
                        codegg::protocol::core::CoreRequest::JobAttempts {
                            job_id: job_id.clone(),
                        },
                    );
                    let (job_result, attempts_result) =
                        tokio::join!(client.request(get), client.request(attempts));
                    let mut error = None;
                    let job = match job_result {
                        Ok(codegg::protocol::core::CoreResponse::JobGet { job }) => job,
                        Ok(codegg::protocol::core::CoreResponse::Error { .. }) => {
                            error = Some("Job unavailable in this session".into());
                            None
                        }
                        Ok(_) => {
                            error = Some("Unexpected response while loading job".into());
                            None
                        }
                        Err(_) => {
                            error = Some("Could not reach daemon while loading job".into());
                            None
                        }
                    };
                    let attempts = match attempts_result {
                        Ok(codegg::protocol::core::CoreResponse::JobAttempts {
                            attempts, ..
                        }) => attempts,
                        _ => Vec::new(),
                    };
                    Some(TuiCommand::OpenJobDetailLoaded {
                        request_id,
                        job_id,
                        job,
                        attempts,
                        error,
                        notice: None,
                    })
                });
            }
            TuiMsg::CancelJob { job_id } => {
                let Some(tx) = self.tui_cmd_tx.clone() else {
                    self.focus_manager.with_dialog_mut::<
                        crate::components::dialogs::job_detail::JobDetailDialog,
                        _,
                    >(
                        crate::components::component::DialogType::JobDetail,
                        |dialog| {
                            dialog.cancel_pending = false;
                            dialog.error = Some(
                                "TUI command channel unavailable; cancel was not sent".into(),
                            );
                        },
                    );
                    return;
                };
                let request_id = self.dialog_state.job_detail_request.begin();
                let core_client = self.core_client.clone();
                crate::async_cmd::spawn_tui_task(Some(tx), "job_cancel", async move {
                    let Some(client) = core_client else {
                        return Some(TuiCommand::OpenJobDetailLoaded {
                            request_id,
                            job_id,
                            job: None,
                            attempts: Vec::new(),
                            error: Some("Core unavailable — cancel was not sent".into()),
                            notice: None,
                        });
                    };
                    let request = codegg::core::new_request(
                        format!("job-cancel-{}", uuid::Uuid::new_v4()),
                        codegg::protocol::core::CoreRequest::JobCancel {
                            job_id: job_id.clone(),
                            reason: Some("requested from TUI job detail".into()),
                        },
                    );
                    let notice = match client.request(request).await {
                        Ok(codegg::protocol::core::CoreResponse::JobCancelResult { result }) => {
                            Some(format!(
                                "Cancellation {} for job {}",
                                result.outcome, job_id
                            ))
                        }
                        Ok(codegg::protocol::core::CoreResponse::Error { .. }) => {
                            Some("The daemon refused the cancellation request".into())
                        }
                        _ => Some(
                            "Cancellation outcome unavailable; refresh to reconcile daemon state"
                                .into(),
                        ),
                    };
                    let get = codegg::core::new_request(
                        format!("job-get-{}", uuid::Uuid::new_v4()),
                        codegg::protocol::core::CoreRequest::JobGet {
                            job_id: job_id.clone(),
                        },
                    );
                    let attempts = codegg::core::new_request(
                        format!("job-attempts-{}", uuid::Uuid::new_v4()),
                        codegg::protocol::core::CoreRequest::JobAttempts {
                            job_id: job_id.clone(),
                        },
                    );
                    let (job_result, attempts_result) =
                        tokio::join!(client.request(get), client.request(attempts));
                    let job = match job_result {
                        Ok(codegg::protocol::core::CoreResponse::JobGet { job }) => job,
                        _ => None,
                    };
                    let attempts = match attempts_result {
                        Ok(codegg::protocol::core::CoreResponse::JobAttempts {
                            attempts, ..
                        }) => attempts,
                        _ => Vec::new(),
                    };
                    Some(TuiCommand::OpenJobDetailLoaded {
                        request_id,
                        job_id,
                        job,
                        attempts,
                        error: None,
                        notice,
                    })
                });
            }
            TuiMsg::SecurityReviewJump { path, line } => {
                let mut text = path.clone();
                if let Some(l) = line {
                    text.push_str(&format!(":{l}"));
                }
                if codegg::util::clipboard::copy_to_clipboard(&text).is_err() {
                    self.messages_state
                        .toasts
                        .error(&format!("Jump: {text} (clipboard unavailable)"));
                }
            }
            TuiMsg::ShellInclude { id, mode } => {
                if let Some(ref tx) = self.tui_cmd_tx {
                    let _ = send_tui(
                        tx,
                        TuiCommand::ShellInclude {
                            id: id.parse().unwrap_or(0),
                            mode,
                            question: None,
                        },
                    );
                }
            }
            TuiMsg::ShellAsk { id } => {
                crate::commands::shell::begin_shell_ask(self, id.parse().unwrap_or(0));
            }
            TuiMsg::ShellRerun { id } => {
                self.enqueue_tui_command(TuiCommand::ShellRerun {
                    id: id.parse().unwrap_or(0),
                });
            }
            TuiMsg::ShellKill { id } => {
                self.enqueue_tui_command(TuiCommand::ShellKill {
                    id: id.parse().unwrap_or(0),
                });
            }
            TuiMsg::RunRerun {
                run_id,
                workspace_id,
            } => {
                if crate::commands::run_rerun::start_run_rerun(self, run_id, workspace_id)
                    && self.focus_manager.active_dialog_type()
                        == crate::components::component::DialogType::TestRunHistory
                {
                    self.close_dialog();
                }
            }
            TuiMsg::RunPromote { run_id } => {
                self.show_short_or_info(
                    crate::components::dialogs::info::InfoType::Usage,
                    vec![format!("Run {} promoted to context", run_id)],
                );
            }
            TuiMsg::RunCopyId { run_id } => {
                #[cfg(feature = "arboard")]
                {
                    if let Ok(mut clipboard) = arboard::Clipboard::new() {
                        if clipboard.set_text(run_id.clone()).is_err() {
                            self.show_short_or_info(
                                crate::components::dialogs::info::InfoType::Usage,
                                vec![format!("Run ID: {}", run_id)],
                            );
                        }
                    } else {
                        self.show_short_or_info(
                            crate::components::dialogs::info::InfoType::Usage,
                            vec![format!("Run ID: {}", run_id)],
                        );
                    }
                }
                #[cfg(not(feature = "arboard"))]
                {
                    self.show_short_or_info(
                        crate::components::dialogs::info::InfoType::Usage,
                        vec![format!("Run ID: {}", run_id)],
                    );
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod select_session_activation_tests {
    use super::*;

    #[tokio::test(flavor = "current_thread")]
    async fn selecting_a_session_does_not_cancel_the_activation_it_starts() {
        let mut app = App::new_for_testing("/tmp".into());
        let (tx, _rx) = tokio::sync::mpsc::channel(8);
        app.tui_cmd_tx = Some(tx);
        app.open_dialog(Dialog::Session);
        let cancelled_before = app.task_registry.cancelled_count();
        let session = Session {
            id: "s-activation".to_string(),
            ..Default::default()
        };

        app.process_msg(TuiMsg::SelectSession(Box::new(session)));

        assert_eq!(
            app.task_registry.cancelled_count(),
            cancelled_before,
            "closing the Session dialog must not cancel the activation it starts"
        );
        assert!(
            app.task_registry.active_count() >= 1,
            "the activation task must stay registered"
        );
    }
}

#[cfg(test)]
mod agent_axis_tests {
    use super::*;

    use codegg::agent::asset_context::{AssetContextBuilder, ProjectId};
    use codegg::agent::registry::AgentRegistry;
    use codegg::config::schema::Config;

    #[test]
    fn project_selectable_agent_is_available_in_cycle_and_management() {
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
        std::fs::write(
            agents_dir.join("project-spawn-only.toml"),
            r#"name = "project-spawn-only"
mode = "subagent"
selectable = false
subagent = true
default = false
"#,
        )
        .unwrap();
        let context = AssetContextBuilder::new()
            .with_synthetic_project_id(ProjectId::new())
            .with_workspace_root(tmp.path())
            .build()
            .unwrap();
        let registry = AgentRegistry::load_for_context(&Config::default(), &context).unwrap();
        // The projections are the contract: the panel reads `list_managed`, the cycle and picker read `list_selectable`, `task` reads `list_spawnable`, so a spawn-only agent must be visible to the panel and invisible to the other two.
        let managed: Vec<&str> = registry
            .list_managed()
            .iter()
            .map(|resolved| resolved.agent.name.as_str())
            .collect();
        let selectable: Vec<&str> = registry
            .list_selectable()
            .iter()
            .map(|resolved| resolved.agent.name.as_str())
            .collect();
        let spawnable: Vec<&str> = registry
            .list_spawnable()
            .iter()
            .map(|resolved| resolved.agent.name.as_str())
            .collect();
        assert!(managed.contains(&"project-selectable"), "{managed:?}");
        assert!(
            managed.contains(&"project-spawn-only"),
            "management must list the agent the picker refuses: {managed:?}"
        );
        assert!(selectable.contains(&"project-selectable"), "{selectable:?}");
        assert!(
            !selectable.contains(&"project-spawn-only"),
            "a spawn-only agent is not selectable: {selectable:?}"
        );
        assert!(spawnable.contains(&"project-spawn-only"), "{spawnable:?}");
        assert!(
            !spawnable.contains(&"project-selectable"),
            "a selectable agent that is not a subagent is not spawnable: {spawnable:?}"
        );

        let agents = registry.into_agents();

        let selectable_index = agents
            .iter()
            .position(|agent| agent.name == "project-selectable")
            .expect("project selectable agent is loaded");
        let spawn_only_index = agents
            .iter()
            .position(|agent| agent.name == "project-spawn-only")
            .expect("project spawn-only agent is loaded");
        assert!(agents[selectable_index].resolved_axes().0);
        assert!(agents[spawn_only_index].resolved_axes().1);

        let selectable_indices: Vec<usize> = agents
            .iter()
            .enumerate()
            .filter(|(_, agent)| agent.resolved_axes().0)
            .map(|(index, _)| index)
            .collect();
        let position = selectable_indices
            .iter()
            .position(|index| *index == selectable_index)
            .expect("project selectable agent participates in the cycle");
        let previous = selectable_indices
            [(position + selectable_indices.len() - 1) % selectable_indices.len()];
        assert!(!selectable_indices.contains(&spawn_only_index));

        let mut app = App::new_for_testing(tmp.path().to_string_lossy().into_owned());
        app.set_agents(agents);
        app.agent_state.current_agent = previous;
        app.process_msg(TuiMsg::CycleAgent);
        assert_eq!(app.agent_state.current_agent, selectable_index);
        assert_eq!(
            app.agent_state.agents[app.agent_state.current_agent].name,
            "project-selectable"
        );
    }
}
