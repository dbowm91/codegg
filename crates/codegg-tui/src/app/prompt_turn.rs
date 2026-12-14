//! Prompt submission and turn-start lifecycle.
//!
//! This module captures immutable route/session context before a turn starts
//! and leaves asynchronous session creation to the existing command/runtime
//! continuation. It owns no daemon truth and never crosses an await boundary
//! with a mutable App reference.

use super::{send_tui, App, TuiCommand};
use crate::app::state::AppMode;
use crate::app::types::{HistoryEntry, SessionStatus};
use crate::route::Route;
use codegg::protocol::tui::TuiMessage as RemoteTuiMessage;

fn session_matches_target(
    app: &App,
    context: &crate::app::state::ProjectExecutionContext,
    tab_id: &crate::app::state::ProjectTabId,
) -> bool {
    if app.active_tab_id().as_ref() != Some(tab_id) {
        return false;
    }
    let Some(tab) = app.project_tabs.get(tab_id) else {
        return false;
    };
    if tab.project_id != context.project_id
        || tab.workspace_id != context.workspace_id
        || tab.session_id != context.session_id
    {
        return false;
    }
    let Some(session) = app
        .session_state
        .session
        .as_ref()
        .filter(|session| !session.id.trim().is_empty())
    else {
        return false;
    };
    let session_project_id =
        (!session.project_id.is_empty()).then_some(session.project_id.as_str());
    context.session_id.as_deref() == Some(session.id.as_str())
        && tab.session_id.as_deref() == Some(session.id.as_str())
        && context.project_id.as_deref() == session_project_id
        && context.workspace_id.as_deref() == session.workspace_id.as_deref()
}

impl App {
    pub(crate) fn send_prompt(&mut self) {
        self.send_prompt_with_target(None);
    }

    pub(crate) fn send_prompt_with_target(
        &mut self,
        resolved_target: Option<(
            crate::app::state::ProjectExecutionContext,
            crate::app::state::ProjectTabId,
        )>,
    ) {
        let text = self.prompt_state.prompt.get_text();
        let trimmed_text = text.trim().to_string();
        tracing::debug!(target: "codegg::tui::app",
            "send_prompt: text='{}', trimmed='{}', pending_send={}",
            text,
            trimmed_text,
            self.prompt_state.pending_send
        );

        if trimmed_text.is_empty() {
            tracing::debug!(target: "codegg::tui::app", "send_prompt: returning - trimmed text is empty");
            return;
        }
        // `[CHAT]` is armed: the composer is delivering to the project chat,
        // not to the agent. This is checked before every other branch so a
        // chat-armed composer can never fall through into a turn — and when
        // the target is armed but unbound the text is dropped rather than
        // silently rerouted to the agent, because that is the exact mistake
        // the target badge exists to prevent.
        // A shell detail-panel ask uses the next composer submission as the
        // question, rather than routing it as a new model turn or chat message.
        if let Some(id) = self.prompt_state.pending_shell_ask {
            if self.prompt_state.pending_send {
                self.messages_state
                    .toasts
                    .warning("Still waiting for previous prompt to finish");
                return;
            }
            self.prompt_state.pending_shell_ask = None;
            self.prompt_state.prompt.clear();
            self.prompt_state.show_completions = false;
            crate::commands::shell::handle_shell_ask(self, id, trimmed_text);
            return;
        }
        if self.input_target() == crate::panels::InputTarget::Chat {
            if trimmed_text.starts_with('/') {
                // Slash input stays a command: posting "/help" into a shared
                // channel would be worse than ignoring it.
                if self.handle_slash_command(&text) {
                    self.prompt_state.prompt.clear();
                    self.prompt_state.show_completions = false;
                    return;
                }
            } else if crate::commands::chat::route_composer_to_chat(self, &text) {
                return;
            } else {
                self.messages_state
                    .toasts
                    .warning("Chat target has no project bound — not sending");
                self.prompt_state.prompt.clear();
                self.prompt_state.show_completions = false;
            }
            return;
        }
        if self.prompt_state.pending_send {
            tracing::debug!(target: "codegg::tui::app", "send_prompt: returning - pending_send already true");
            return;
        }
        // Observer mode is explicitly read-only. Slash
        // commands route to the allowlisted dispatcher; bare insert-mode
        // input (chat, human-shell `!`) routes to project chat via the
        // Collaboration seam and is never sent as a turn.
        if self.observer.blocks_prompt_submit() {
            if trimmed_text.starts_with('/') {
                if self.handle_slash_command(&text) {
                    tracing::debug!(target: "codegg::tui::app", "send_prompt: handled slash command, clearing prompt");
                    self.prompt_state.prompt.clear();
                    self.prompt_state.show_completions = false;
                    return;
                }
                self.messages_state.toasts.warning(
                    &crate::app::state::observe::observer_blocked_message(&trimmed_text),
                );
                self.prompt_state.prompt.clear();
                self.prompt_state.show_completions = false;
                return;
            }
            // Observer insert-mode text targets the observed
            // project's chat. Zero turn steering/control flows through
            // this path — only `Chat*` core requests are issued.
            if self.route_observer_text_to_chat(&text) {
                tracing::debug!(target: "codegg::tui::app", "send_prompt: routed observer input to project chat");
                return;
            }
            if let Some(placeholder) = self.observer.collaboration_input_placeholder() {
                self.messages_state.toasts.warning(placeholder.as_str());
            }
            self.prompt_state.prompt.clear();
            self.prompt_state.show_completions = false;
            return;
        }
        // The composer is addressed to one subagent.
        //
        // Placed after the observer branch — which returns unconditionally, so
        // an observer provably cannot reach here, and arming is an
        // `AgentInvoke` capability an observer does not hold — and *before*
        // `pending_send`, so an armed composer always answers in the steering
        // vocabulary instead of the generic submit one.
        //
        // The property that matters is the fall-through. Past this `if`, an
        // armed composer can never reach `TurnSubmit`: a reply written for a
        // subagent that silently started a new turn would look to the user
        // exactly like one that worked, and the run it was about would receive
        // nothing.
        if self.prompt_state.subagent_addressee.is_some() {
            // Slash input stays a command, mirroring the chat-armed branch
            // above. Typing `/queue` while addressed must open the queue, not
            // hand the literal string "/queue" to the parent agent.
            if trimmed_text.starts_with('/') && self.handle_slash_command(&text) {
                self.prompt_state.prompt.clear();
                self.prompt_state.show_completions = false;
                return;
            }
            // The prompt is cleared inside the sender, and only once its
            // pre-flight has passed, so a refused steer leaves the user's
            // words in the composer.
            crate::commands::subagent_steer::start_subagent_reply(self, trimmed_text);
            return;
        }
        if self.handle_slash_command(&text) {
            tracing::debug!(target: "codegg::tui::app", "send_prompt: handled slash command, clearing prompt");
            self.prompt_state.prompt.clear();
            self.prompt_state.show_completions = false;
            return;
        }

        let workspace_active = crate::commands::workspace_dashboard::is_workspace_view_active(self);
        let mut resolved_target = resolved_target;
        if workspace_active && resolved_target.is_none() {
            match crate::commands::workspace_dashboard::begin_composer_target_resolution(self) {
                crate::commands::workspace_dashboard::ComposerTargetStart::Ready {
                    context,
                    tab_id,
                } => resolved_target = Some((context, tab_id)),
                crate::commands::workspace_dashboard::ComposerTargetStart::Pending(request_id) => {
                    let stored = crate::commands::workspace_dashboard::defer_composer_target_intent(
                        self,
                        request_id,
                        crate::app::state::workspace_view::PendingComposerTargetIntent::PromptSubmit {
                            prompt: trimmed_text.clone(),
                        },
                    );
                    if stored {
                        self.prompt_state.pending_send = true;
                        self.prompt_state.prompt.set_waiting(true);
                    } else {
                        crate::commands::workspace_dashboard::cancel_composer_target_request(
                            self, request_id,
                        );
                        self.messages_state
                            .toasts
                            .error("Could not retain the pending prompt");
                    }
                    return;
                }
                crate::commands::workspace_dashboard::ComposerTargetStart::Refused(refusal) => {
                    self.messages_state.toasts.error(&refusal.to_string());
                    return;
                }
            }
        }

        match codegg::shell::classify_prompt_submission(&trimmed_text) {
            codegg::shell::types::PromptSubmissionKind::HumanShell {
                command,
                promote_after,
            } => {
                tracing::debug!(target: "codegg::tui::app", "send_prompt: intercepted human shell command: {}", command);
                self.prompt_state.prompt.clear();
                self.prompt_state.show_completions = false;
                if !self.shell_enabled {
                    self.messages_state
                        .toasts
                        .error("Human shell is disabled by configuration");
                    return;
                }
                // A resolved Workspace selection is authoritative. Otherwise
                // the explicit active-tab execution root is used, never cwd.
                let cwd = if let Some((context, _)) = resolved_target.as_ref() {
                    context.workspace_root.clone()
                } else {
                    match crate::commands::workspace_dashboard::composer_execution_context(self) {
                        Ok(context) => context.workspace_root,
                        Err(error) => {
                            self.messages_state.toasts.error(&error);
                            return;
                        }
                    }
                };
                if let Some(ref tx) = self.tui_cmd_tx {
                    let _ = send_tui(
                        tx,
                        TuiCommand::RunHumanShell {
                            command,
                            promote_after,
                            cwd,
                            confirmed_dangerous: false,
                        },
                    );
                }
                return;
            }
            codegg::shell::types::PromptSubmissionKind::Slash(s) => {
                let _ = &s;
                tracing::debug!(target: "codegg::tui::app", "send_prompt: slash command via classify: {}", s);
            }
            codegg::shell::types::PromptSubmissionKind::Chat(_) => {}
        }

        // Task composer mode opens the
        // scheduling sheet instead of submitting a turn. The prompt
        // text stays editable until `WorkOrderCreate` succeeds; slash
        // commands and human-shell input were handled above and keep
        // their normal meaning in Task mode.
        if self.prompt_state.composer_mode.is_task() {
            crate::commands::work_orders::open_task_sheet_for_prompt(self, trimmed_text.clone());
            return;
        }

        // Capture the project/workspace route before mutating the visible
        // message state.  A no-session prompt must never fall back to the tab
        // that happens to be active when SessionCreate completes.
        //
        // While the Workspace view is active, the selected project
        // owns routing. The hidden prior session must never silently
        // receive the submit when the selection points elsewhere: a
        // mismatched existing session forces creation of an ordinary
        // session for the selected project (daemon work keeps running;
        // only the frontend binding changes). Ambiguous context fails
        // visibly; never cwd or prior-session fallback.
        let target_context =
            match crate::commands::workspace_dashboard::composer_execution_context(self) {
                Ok(context) => context,
                Err(error) => {
                    self.messages_state.toasts.error(&error);
                    return;
                }
            };
        let Some(target_tab_id) = crate::commands::workspace_dashboard::composer_tab_id(self)
        else {
            self.messages_state.toasts.error(
                &crate::commands::workspace_dashboard::ComposerRefusal::NoProject.to_string(),
            );
            return;
        };
        if resolved_target
            .as_ref()
            .is_some_and(|(context, tab_id)| context != &target_context || tab_id != &target_tab_id)
        {
            self.messages_state
                .toasts
                .error("The prompt target changed before submission; select the workspace again");
            return;
        }
        if workspace_active && self.active_tab_id().as_ref() != Some(&target_tab_id) {
            if !self.switch_active_tab(&target_tab_id) {
                self.messages_state.toasts.error(
                    "The prompt target changed before submission; select the workspace again",
                );
                return;
            }
        }
        let session_matches_selection =
            session_matches_target(self, &target_context, &target_tab_id);
        let ws_attach = self.is_ws_attach_transport();
        if (ws_attach || target_context.session_id.is_some()) && !session_matches_selection {
            self.messages_state
                .toasts
                .error("The selected session does not match the selected project and workspace; prompt not sent");
            return;
        }
        // Explicit submit focuses the selected project's tab so the
        // tab/session/composer stay aligned. Daemon work for the hidden
        // prior session is untouched; only the frontend binding changes.
        // Session creation is suppressed ONLY for the WebSocket attach
        // transport. See `App::is_ws_attach_transport`: gating on the mode
        // alone left a brand-new repo with no way to ever submit a prompt.
        let needs_session_create = !ws_attach && !session_matches_selection;
        let pending_session_route = if needs_session_create {
            let (context, tab_id) = match resolved_target.take() {
                Some(target) => target,
                None => (target_context.clone(), target_tab_id.clone()),
            };
            let request_id = self.prompt_state.session_submit_request.begin();
            // Token carries the composer target (selected project
            // while Workspace is active), never the hidden prior session.
            let token_project = context.project_id.clone();
            let token_workspace = context.workspace_id.clone();
            let token_session = context.session_id.clone();
            Some((
                context,
                crate::app::state::UiRouteToken::new(
                    Some(tab_id),
                    token_project,
                    token_workspace,
                    token_session,
                    self.view_switch.active_view_epoch,
                    self.routing_registry.reconnect_epoch,
                    request_id,
                ),
                request_id,
            ))
        } else {
            None
        };

        if let Some(pos) = self
            .session_state
            .history
            .iter()
            .position(|e| e.text == trimmed_text)
        {
            self.session_state.history[pos].touch();
        } else {
            if self.session_state.history.len() >= 1000 {
                self.session_state.history.pop_front();
            }
            self.session_state
                .history
                .push_back(HistoryEntry::new(trimmed_text.clone()));
        }
        let history_vec: Vec<HistoryEntry> = self.session_state.history.iter().cloned().collect();
        let mut sorted = history_vec;
        sorted.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        self.session_state.history = sorted.into();
        self.session_state.history_pos = None;

        let is_retry = self.prompt_state.take_retry_without_message(&trimmed_text);
        if !is_retry {
            self.messages_state
                .messages
                .add_user_message(trimmed_text.clone(), Some(self.agent_state.plan_mode));
        }
        self.prompt_state.prompt.clear();
        self.prompt_state.show_completions = false;
        // Transport selection follows what the app actually holds, not
        // `AppMode` alone. `RemoteCore` covers two different frontends: the
        // WebSocket attach path (a TUI served over `/tui`, which owns
        // `remote_send_tx`) and the socket-daemon path, which owns only
        // `core_client` and leaves `remote_send_tx` unset. Treating the latter
        // as "remote" pushed the prompt into an absent channel — a silent
        // no-op that pinned the session in `Working` forever, for every model
        // and provider.
        let remote_transport = matches!(self.ui_state.mode, AppMode::RemoteCore { .. })
            && self.remote_send_tx.is_some();
        let socket_daemon = matches!(self.ui_state.mode, AppMode::RemoteCore { .. })
            && self.remote_send_tx.is_none();
        // Whether anything actually took this prompt. The optimistic `Working`
        // stamp below must not be applied when it did not: the release that
        // already happened inside the dispatch would be overwritten, leaving
        // the session pinned on `Working` for a turn that never existed.
        let mut dispatch_failed = false;
        if remote_transport {
            self.send_remote_message(RemoteTuiMessage::Input {
                text: text.trim().to_string(),
            });
            self.prompt_state.pending_send = false;
        } else if socket_daemon {
            if session_matches_selection {
                dispatch_failed = !self.dispatch_turn_submit_request(trimmed_text.clone());
                self.prompt_state.pending_send = false;
            } else if let Some((context, route, request_id)) = pending_session_route {
                // No session yet on the socket path: create one through the
                // shared continuation, which submits the captured prompt
                // exactly once after a route-validated completion.
                self.prompt_state.pending_session_submit =
                    Some(crate::app::state::PendingSessionSubmit {
                        request_id,
                        prompt: trimmed_text.clone(),
                        context,
                        route,
                    });
                self.prompt_state.pending_send = true;
                self.prompt_state.prompt.set_waiting(true);
            } else {
                // Nothing can carry this prompt. Surface the failure instead of
                // leaving the composer spinning — and hand the text back,
                // because the optimistic clear above already took the user's
                // only editable copy.
                self.prompt_state.pending_send = false;
                self.prompt_state.restore_prompt_with_stash(&trimmed_text);
                self.set_session_status(SessionStatus::Error);
                self.messages_state
                    .toasts
                    .error("The daemon connection has no project route for this prompt");
                return;
            }
        } else {
            self.prompt_state.pending_send = true;
            if let Some((context, route, request_id)) = pending_session_route {
                self.prompt_state.pending_session_submit =
                    Some(crate::app::state::PendingSessionSubmit {
                        request_id,
                        prompt: trimmed_text.clone(),
                        context,
                        route,
                    });
                self.prompt_state.prompt.set_waiting(true);
            }
        }
        if !dispatch_failed {
            // Skipped when the dispatch already released the turn: stamping
            // `Working` here would overwrite the error it set and pin the
            // session on a turn that was never attempted, which is the exact
            // stall this release exists to prevent.
            self.set_session_status(SessionStatus::Working);
        }
        self.reset_live_token_estimate();

        // Navigate to session view when user sends a prompt
        let session_id = self.session_state.session.as_ref().map(|s| s.id.clone());
        if let Some(ref sid) = session_id {
            self.ui_state
                .routes
                .navigate_to(Route::Session(sid.clone()));
        } else {
            // Navigate to a placeholder session route - will be updated when real session is created
            self.ui_state
                .routes
                .navigate_to(Route::Session("pending".to_string()));
        }

        tracing::debug!(target: "codegg::tui::app", "send_prompt: completed - pending_send set to true, status=Working");
    }
}
