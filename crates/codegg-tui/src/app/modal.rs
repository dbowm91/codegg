//! Modal and focus lifecycle integration.
//!
//! Modal construction, project-picker opening, and info-surface promotion all
//! use the FocusManager owner. The compatibility Dialog discriminator is
//! updated only as a projection of that live modal stack.

use super::{App, Dialog};
use crate::components::dialogs::confirm::ConfirmDialog;
use crate::components::dialogs::import::ImportDialog;
use crate::components::dialogs::keybind::KeybindDialog;
use crate::components::dialogs::theme::ThemePickerDialog;
use crate::theme_projection::ThemeRegistryTuiExt;
use codegg::config::schema::SessionTemplate;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;

/// Upper bound on bytes read from the tail of the daemon log. The daemon
/// rotates that file at 10 MB; this read is one bounded `seek` + `take`
/// regardless of how large the file grows, so no unbounded read is
/// reachable from the TUI event loop.
const LOG_TAIL_MAX_BYTES: u64 = 256 * 1024;
const LOG_TAIL_MAX_LINES: usize = 400;
/// Upper bound on bytes kept per rendered log line, so one pathological
/// line cannot dominate the window.
const LOG_LINE_MAX_BYTES: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LogsView {
    All,
    Notifications,
}

/// Read at most [`LOG_TAIL_MAX_BYTES`] from the end of `path` and return
/// the lines it contains, oldest first.
///
/// A read that starts mid-file can cut the first record in half, so that
/// fragment is dropped; undecodable bytes are replaced rather than rejecting
/// the whole tail. Opening the surface paints `Pending` and reads off the
/// event loop; completion replaces it with the read's outcome.
#[derive(Clone)]
enum LogTail {
    Pending,
    Loaded(Result<Vec<String>, String>),
}

fn read_log_tail(path: &Path) -> std::io::Result<Vec<String>> {
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let start = len.saturating_sub(LOG_TAIL_MAX_BYTES);
    file.seek(SeekFrom::Start(start))?;
    let mut buf = Vec::with_capacity((len - start) as usize);
    file.take(len - start).read_to_end(&mut buf)?;

    let text = String::from_utf8_lossy(&buf);
    let lines: Vec<&str> = text.lines().collect();
    let body: &[&str] = if start > 0 {
        lines.get(1..).unwrap_or(&[])
    } else {
        &lines[..]
    };
    Ok(body
        .iter()
        .take(LOG_TAIL_MAX_LINES)
        .map(|line| codegg::util::truncate_prefix(line, LOG_LINE_MAX_BYTES).to_string())
        .collect())
}

impl App {
    pub(crate) fn open_info_dialog(
        &mut self,
        info_type: crate::components::dialogs::info::InfoType,
        lines: Vec<String>,
    ) {
        self.open_titled_info_dialog(info_type, None, lines);
    }

    /// Open a report under a name of its own. The plumbing type still decides
    /// where the box docks; `title` decides what its reader sees at the top.
    pub(crate) fn open_titled_info_dialog(
        &mut self,
        info_type: crate::components::dialogs::info::InfoType,
        title: Option<String>,
        lines: Vec<String>,
    ) {
        use crate::components::dialogs::info::InfoDialog;
        let mut dialog = InfoDialog::new(Arc::clone(&self.ui_state.theme), info_type, lines);
        dialog.set_custom_title(title);
        let dialog_type = dialog.dialog_type_for_info_type();
        if self.focus_manager.dialog_mut_any::<InfoDialog>().is_some() {
            let _ = self
                .focus_manager
                .dialog_mut_any::<InfoDialog>()
                .map(|live| {
                    live.set_info_type(dialog.info_type());
                    live.set_content(dialog.content_lines().to_vec());
                    live.set_custom_title(dialog.custom_title().map(str::to_string));
                    live.set_theme(&self.ui_state.theme);
                });
            self.ui_state.dialog = Dialog::from(dialog_type);
        } else {
            self.push_dialog(Dialog::from(dialog_type), Box::new(dialog));
        }
    }

    /// Show data-dependent command output (lists, reports, structured results)
    /// in the scrollable info dialog rather than a transient toast.
    pub(crate) fn show_short_or_info(
        &mut self,
        info_type: crate::components::dialogs::info::InfoType,
        lines: Vec<String>,
    ) {
        self.open_info_dialog(info_type, lines);
    }

    /// Open the Logs surface with the requested body view. A one-shot view
    /// queued by `/toast` takes precedence and is cleared as it is consumed.
    pub(crate) fn open_logs_window(&mut self, view: LogsView) {
        use crate::components::dialogs::info::InfoDialog;
        let view = self.pending_logs_view.take().unwrap_or(view);
        let request_id = self.dialog_state.logs_tail_request.begin();
        let reads_tail = view == LogsView::All;
        let lines = self.logs_window_lines(view, LogTail::Pending);
        self.open_info_dialog(crate::components::dialogs::info::InfoType::Logs, lines);
        // The window is append-only; land on its newest entry so the
        // most recent log line is visible without scrolling.
        self.focus_manager
            .with_component_mut::<InfoDialog, _>(|dialog| dialog.scroll_to_end());

        if !reads_tail {
            self.dialog_state.logs_tail_request.cancel();
            return;
        }
        let Some(tx) = self.tui_cmd_tx.clone() else {
            let lines = self.logs_window_lines(
                LogsView::All,
                LogTail::Loaded(Err("no command channel".to_string())),
            );
            self.open_info_dialog(crate::components::dialogs::info::InfoType::Logs, lines);
            return;
        };
        let path = codegg_client::LocalDaemonPaths::resolve().log_path;
        let log_path = path.display().to_string();
        crate::async_cmd::spawn_registered_tui_task(
            Some(tx),
            &mut self.task_registry,
            crate::task_lifecycle::TuiTaskKind::Command,
            "logs_tail_read",
            async move {
                let read = tokio::task::spawn_blocking(move || read_log_tail(&path)).await;
                let tail = match read {
                    Ok(Ok(lines)) => Ok(lines),
                    Ok(Err(error)) => Err(error.to_string()),
                    Err(error) => Err(error.to_string()),
                };
                Some(crate::app::TuiCommand::LogsTailLoaded {
                    request_id,
                    log_path,
                    tail,
                })
            },
        );
    }

    /// Fill in the daemon log tail once the registered read finishes.
    ///
    /// The completion is dropped when a newer Logs open has started, so a slow
    /// read cannot overwrite the body the user is looking at.
    pub(crate) fn apply_logs_tail_loaded(
        &mut self,
        request_id: u64,
        _log_path: String,
        tail: Result<Vec<String>, String>,
    ) {
        if !self.dialog_state.logs_tail_request.finish(request_id) {
            return;
        }
        let lines = self.logs_window_lines(LogsView::All, LogTail::Loaded(tail));
        self.open_info_dialog(crate::components::dialogs::info::InfoType::Logs, lines);
        self.focus_manager
            .with_component_mut::<crate::components::dialogs::info::InfoDialog, _>(|dialog| {
                dialog.scroll_to_end()
            });
    }

    /// Build the Logs body, optionally omitting the bounded daemon log tail.
    fn logs_window_lines(&self, view: LogsView, tail: LogTail) -> Vec<String> {
        use crate::components::toast::MAX_TOAST_HISTORY;

        let mut lines: Vec<String> = Vec::new();
        if view == LogsView::All {
            let log_path = codegg_client::LocalDaemonPaths::resolve().log_path;
            lines.push(format!("== Daemon log: {} ==", log_path.display()));
            match tail {
                LogTail::Pending => {
                    lines.push("(reading the daemon log)".to_string());
                }
                LogTail::Loaded(Ok(tail)) if tail.is_empty() => {
                    lines.push("(log file is empty)".to_string());
                }
                LogTail::Loaded(Ok(tail)) => {
                    lines.push(format!(
                        "(last {} line{} of at most {} KiB)",
                        tail.len(),
                        if tail.len() == 1 { "" } else { "s" },
                        LOG_TAIL_MAX_BYTES / 1024
                    ));
                    lines.extend(tail);
                }
                LogTail::Loaded(Err(err)) => {
                    lines.push(format!("(daemon log unavailable: {err})"));
                }
            }

            lines.push(String::new());
        }

        lines.push(format!(
            "== Notifications (newest last, at most {MAX_TOAST_HISTORY} retained) =="
        ));
        let history: Vec<_> = self.messages_state.toasts.history().collect();
        if history.is_empty() {
            lines.push("(no notifications yet this session)".to_string());
        }
        for record in history.into_iter().rev() {
            let age = record.created_at.elapsed().as_secs();
            lines.push(format!(
                "[{} · {age}s ago] {}",
                record.level.label(),
                codegg::util::truncate_prefix(&record.message, LOG_LINE_MAX_BYTES)
            ));
        }
        lines
    }

    pub(crate) fn open_ui_node_dialog(&mut self, title: String, body: codegg_protocol::ui::UiNode) {
        use crate::components::dialogs::ui_node::UiNodeDialog;
        if self.focus_manager.has_component::<UiNodeDialog>() {
            let _ = self
                .focus_manager
                .with_component_mut::<UiNodeDialog, _>(|dialog| {
                    dialog.update_content(body);
                    dialog.set_title(title);
                });
        } else {
            let dialog = UiNodeDialog::new("stats".into(), title, body);
            self.push_dialog(Dialog::Stats, Box::new(dialog));
        }
    }

    /// Open the `/stats` window from the current cached state.
    ///
    /// Shared by the `/stats` slash command and the side-panel manager's
    /// single-step loader so the two cannot drift into different snapshots.
    pub(crate) fn open_stats_dialog(&mut self) {
        self.ui_state.command_mode = false;
        let mut by_kind: Vec<(String, usize)> = self
            .task_registry
            .iter()
            .fold(
                std::collections::HashMap::<String, usize>::new(),
                |mut acc, (_id, rec)| {
                    *acc.entry(rec.kind.to_string()).or_insert(0) += 1;
                    acc
                },
            )
            .into_iter()
            .collect();
        by_kind.sort_by(|a, b| a.0.cmp(&b.0));
        let oldest = self
            .task_registry
            .iter()
            .min_by_key(|(_id, rec)| rec.started_at)
            .map(|(_id, rec)| rec.name.to_string());
        let task_summary = crate::ui_builders::stats::TaskSummaryView {
            active: self.task_registry.active_count(),
            completed: self.task_registry.completed_count(),
            cancelled: self.task_registry.cancelled_count(),
            panicked: self.task_registry.panicked_count(),
            by_kind,
            oldest,
        };
        let node = crate::ui_builders::stats::stats_node(
            &self.ui_state.diagnostics,
            &task_summary,
            self.shell_handles.len(),
        );
        self.open_ui_node_dialog("TUI Stats".into(), node);
    }

    /// Open the project picker dialog. Creates a fresh picker state
    /// scoped to the current catalog snapshot. Does not require the
    /// catalog to be loaded — the picker shows an explicit loading or
    /// unsupported state until the first refresh completes.
    pub fn open_project_picker(&mut self) {
        let transport_local = !self.is_ws_attach_transport();
        let catalog_generation = self.project_catalog.list_request.request_id();
        let mut picker =
            crate::app::state::ProjectPickerState::new(transport_local, catalog_generation);
        picker.input_mode = self.ui_state.input_mode;
        self.dialog_state.project_picker = Some(picker);
        self.push_dialog(
            Dialog::ProjectPicker,
            Box::new(
                crate::components::dialogs::project_picker::ProjectPickerDialog::new(Arc::clone(
                    &self.ui_state.theme,
                )),
            ),
        );

        // Trigger a fresh catalog refresh so the picker has current data.
        if self.core_client.is_some() {
            self.refresh_project_catalog();
        }
    }

    /// Switch the active project tab to the one at the given visible
    /// index in the bounded tab strip. Indices wrap. No-op when the
    /// visible tab count differs from the underlying tab count (only
    /// possible during rapid switch transitions).
    pub fn select_project_tab_by_visible_index(&mut self, visible_index: usize) {
        let visible_count = self.project_tabs.ordered().len();
        if visible_count == 0 || visible_index >= visible_count {
            return;
        }
        let ordered = self.project_tabs.ordered();
        let Some(target) = ordered.get(visible_index) else {
            return;
        };
        let target_id = target.tab_id.clone();
        crate::commands::project_picker::switch_active_tab(self, &target_id);
    }

    /// Open the workspace file browser.
    ///
    /// The one place that knows how to seed the box, so `/files` and the
    /// editor's `space f` agree about what it shows.
    ///
    /// The box is seeded from the shared tree state rather than building its
    /// own listing, so it opens where a previous browse left off and both
    /// surfaces agree about the current workspace.
    ///
    /// The listing itself is daemon-owned — the TUI never
    /// walks its own filesystem.
    /// Open the repositories-and-sessions box.
    ///
    /// The box adopts the app-owned snapshot and request fences each frame;
    /// opening it starts one daemon snapshot query so the first frame is not
    /// empty for a tick.
    pub fn open_repos_picker(&mut self) {
        use crate::components::dialogs::repos::ReposDialog;
        let dialog = ReposDialog::new(Arc::clone(&self.ui_state.theme), &mut self.repos_state);
        self.focus_manager.push(Box::new(dialog));
        crate::commands::repos::refresh(self);
    }

    /// Open the remote SSH host manager (`/ssh`).
    ///
    /// Opening starts one generation-fenced daemon host-list query so the
    /// first frame is not empty for a tick. The box adopts the app-owned
    /// host cache and request fences each frame.
    pub fn open_ssh_dialog(&mut self) {
        use crate::components::dialogs::ssh::SshDialog;
        if self
            .focus_manager
            .has_dialog(crate::components::component::DialogType::Ssh)
        {
            self.ui_state.dialog = Dialog::Ssh;
            crate::commands::ssh::refresh(self);
            return;
        }
        let dialog = SshDialog::new();
        self.push_dialog(Dialog::Ssh, Box::new(dialog));
        crate::commands::ssh::refresh(self);
    }

    /// Open the Git panel (`/git`).
    ///
    /// Mounting the box starts one generation-fenced Changes read so the
    /// first frame is not empty before the tick; the box adopts the
    /// app-owned state and display projection each frame.
    pub fn open_git_dialog(&mut self) {
        use crate::components::dialogs::git::GitDialog;
        if self
            .focus_manager
            .has_dialog(crate::components::component::DialogType::Git)
        {
            self.ui_state.dialog = Dialog::Git;
            crate::commands::git_panel::refresh(self);
            return;
        }
        let dialog = GitDialog::new();
        self.push_dialog(Dialog::Git, Box::new(dialog));
        crate::commands::git_panel::refresh(self);
    }

    /// Open the Debug panel (`/debug`).
    ///
    /// Mounting the box starts one generation-fenced snapshot read so the
    /// first frame is not empty before the tick; the box adopts the
    /// app-owned state each frame.
    pub fn open_debug_dialog(&mut self) {
        use crate::components::dialogs::debug::DebugDialog;
        if self
            .focus_manager
            .has_dialog(crate::components::component::DialogType::Debug)
        {
            self.ui_state.dialog = Dialog::Debug;
            crate::commands::debug_panel::refresh(self);
            return;
        }
        let dialog = DebugDialog::new();
        self.push_dialog(Dialog::Debug, Box::new(dialog));
        crate::commands::debug_panel::refresh(self);
    }

    pub fn open_file_picker(&mut self) {
        use crate::components::dialogs::files::FilesDialog;
        let active_root = self.active_workspace_root();
        let belongs_to_another_workspace = match &active_root {
            Some(root) => self.file_tree_state.root.as_deref() != Some(root.as_path()),
            None => false,
        };
        if self.file_tree_state.nodes.is_empty() || belongs_to_another_workspace {
            crate::commands::file_tree::rebuild(self);
        }
        let mut dialog = FilesDialog::new(Arc::clone(&self.ui_state.theme));
        // The box is mounted with the authority's current structure, through
        // the same adoption the frame pass uses.
        let revision = self.file_tree_state.revision;
        let structure = self.file_tree_state.structure();
        dialog.adopt_structure(revision, &|| structure.clone());
        dialog.adopt_changes(
            self.workspace_changes_state.revision(),
            &self.workspace_changes_state,
        );
        crate::commands::workspace_changes::refresh(self);
        self.focus_manager.push(Box::new(dialog));
    }

    /// Reuse the session-selection load to acquire published model metadata.
    fn ensure_model_capabilities(&mut self) {
        let complete = !self.agent_state.models.is_empty()
            && self.agent_state.models.iter().all(|model| {
                let model_id = crate::components::dialogs::model::bare_model_id(model);
                self.ui_state.reasoning_capabilities.contains_key(model_id)
                    || self
                        .dialog_state
                        .model_dialog
                        .has_capability_catalog_entry(model_id)
            });
        if complete {
            return;
        }
        let Some(session_id) = self.session_state.session.as_ref().map(|s| s.id.clone()) else {
            self.dialog_state.model_dialog.set_capabilities_loading();
            // The capability catalog is provider metadata, not session state;
            // `ModelsRefresh` carries no session identity.
            // Naming the connection a row belongs to is not a session fact,
            // so the connection catalog is asked for directly: without it the
            // box lists bare provider ids and a kind with two connections
            // cannot be selected at all.
            self.enqueue_tui_command(crate::app::TuiCommand::ModelDialogConnectionsLoad);
            self.refresh_models();
            return;
        };
        self.dialog_state.model_dialog.set_capabilities_loading();
        self.enqueue_tui_command(crate::app::TuiCommand::SessionSelectionLoad {
            session_id,
            focus_connection_id: None,
            preference: None,
        });
        // The load answers per connection; a configured repo has none, so
        // the refresh carries the level.
        self.refresh_models();
    }

    pub fn open_dialog(&mut self, dialog: Dialog) {
        self.close_space_menu();
        match dialog {
            Dialog::Session => {
                self.load_sessions_dialog();
                let project_context = self.active_project_display_context();
                // Both instances get the live sections, in the same order the
                // session rows are filled below. `open_dialog` pushes a
                // *clone* onto the focus manager and `render_dialog` paints
                // whichever instance is on that stack, so filling only the
                // App-owned field would ship a dialog that every App-owned
                // test passes and the user sees with no subagents and no jobs.
                let pending = self.session_dialog_pending_rows();
                self.dialog_state
                    .session_dialog
                    .set_pending_rows(pending.0, pending.1);
                self.dialog_state
                    .session_dialog
                    .set_projection_status(self.session_dialog_projection_status());
                self.dialog_state
                    .session_dialog
                    .set_project_context(project_context);
                self.focus_manager
                    .push(Box::new(self.dialog_state.session_dialog.clone()));
            }
            Dialog::Model => {
                // Supply the levels before the box takes its snapshot: a row
                // with no capability is a fallback, but a row whose model
                // *did* publish one must not be drawn as a fallback.
                self.ensure_model_capabilities();
                self.dialog_state
                    .model_dialog
                    .set_current(&self.agent_state.current_model);
                // The per-model thinking levels the daemon published.
                self.dialog_state
                    .model_dialog
                    .set_capabilities(self.ui_state.reasoning_capabilities.clone());
                self.dialog_state
                    .model_dialog
                    .set_current_level(self.ui_state.reasoning_mode.clone());
                self.dialog_state.model_dialog.set_favorites(
                    self.ui_state.model_favorites.clone(),
                    self.ui_state.model_favorites_loaded,
                );
                self.dialog_state.model_dialog.initialize_selection();
                // The caller's target travels on the clone; the seed resets to the
                // session default so a later `/models` cannot open in advisor mode.
                let dialog = self.dialog_state.model_dialog.clone();
                self.dialog_state
                    .model_dialog
                    .set_target(crate::components::dialogs::model::ModelTarget::Session);
                self.focus_manager.push(Box::new(dialog));
                self.enqueue_tui_command(crate::app::TuiCommand::ModelFavoritesLoad);
            }
            Dialog::Help(route) => {
                // Always recreate to reflect current input mode
                let help_dialog = crate::components::dialogs::help::HelpDialog::new_with_mode(
                    Arc::clone(&self.ui_state.theme),
                    self.ui_state.vim_mode,
                    self.ui_state.input_mode,
                )
                .with_route(route);
                let help_dialog = help_dialog.with_keymap(&self.editor_state.keymap);
                self.dialog_state.help_dialog = Some(help_dialog);
                if let Some(ref mut help_dialog) = self.dialog_state.help_dialog {
                    self.focus_manager.push(Box::new(help_dialog.clone()));
                }
            }
            Dialog::Context | Dialog::Cost | Dialog::Usage => {
                let info_type = match dialog {
                    Dialog::Context => crate::components::dialogs::info::InfoType::Context,
                    Dialog::Cost => crate::components::dialogs::info::InfoType::Cost,
                    Dialog::Usage => crate::components::dialogs::info::InfoType::Usage,
                    _ => crate::components::dialogs::info::InfoType::Context,
                };
                let lines = self.get_info_dialog_lines();
                self.open_info_dialog(info_type, lines);
            }
            Dialog::Tree => {
                self.focus_manager
                    .push(Box::new(self.dialog_state.tree_dialog.clone()));
            }
            Dialog::Files => {
                self.open_file_picker();
            }
            Dialog::Repos => {
                self.open_repos_picker();
            }
            Dialog::Ssh => {
                self.open_ssh_dialog();
            }
            Dialog::Git => {
                self.open_git_dialog();
            }
            Dialog::Debug => {
                self.open_debug_dialog();
            }
            Dialog::Agents => {
                // An empty roster on purpose: `open_agents_box` loads it before
                // the push returns, so a route that mounts the box directly
                // gets an empty list rather than a stale roster.
                let dialog = crate::components::dialogs::agents::AgentsDialog::new(Arc::clone(
                    &self.ui_state.theme,
                ));
                self.focus_manager.push(Box::new(dialog));
            }
            Dialog::Theme => {
                if self.dialog_state.theme_picker.is_none() {
                    let picker = ThemePickerDialog::with_themes(
                        Arc::clone(&self.ui_state.theme),
                        self.theme_registry.all_tui_themes(),
                    );
                    self.dialog_state.theme_picker = Some(picker);
                }
                if let Some(ref mut picker) = self.dialog_state.theme_picker {
                    picker.set_theme(&self.ui_state.theme);
                    picker.initialize_selection();
                    self.focus_manager.push(Box::new(picker.clone()));
                }
            }
            Dialog::StatusLine => {
                // The box needs the facts and the selection at the moment it
                // opens, so it is built here rather than rebuilt from a dialog
                // discriminator: a second read of the same state is a second
                // answer to the same question, and the two could disagree.
                let facts = self.build_status_summary();
                let selection = self.status_bar.selection().clone();
                let dialog = crate::components::dialogs::status_line::StatusLineDialog::new(
                    Arc::clone(&self.ui_state.theme),
                    facts,
                    selection,
                );
                self.focus_manager.push(Box::new(dialog));
            }
            Dialog::Question => {
                if let Some(ref mut qd) = self.dialog_state.question_dialog {
                    self.focus_manager.push(Box::new((*qd).clone()));
                }
            }
            Dialog::Permission => {
                if let Some(ref mut pd) = self.dialog_state.permission_dialog {
                    self.focus_manager.push(Box::new((*pd).clone()));
                }
            }
            Dialog::Mcp => {
                if self.dialog_state.mcp_dialog.is_none() {
                    self.dialog_state.mcp_dialog =
                        Some(crate::components::dialogs::mcp::McpDialog::new());
                }
                if let Some(ref mut mcp_dialog) = self.dialog_state.mcp_dialog {
                    mcp_dialog.set_server_list(self.sidebar.mcp_server_list());
                    self.focus_manager.push(Box::new((*mcp_dialog).clone()));
                }
            }
            Dialog::Keybind => {
                if self.dialog_state.keybind_dialog.is_none() {
                    let mut dialog = KeybindDialog::new(Arc::clone(&self.ui_state.theme));
                    if let Some(keybinds) = &self.ui_state.keybinds {
                        dialog.set_bindings(keybinds.bindings.clone());
                    }
                    self.dialog_state.keybind_dialog = Some(dialog);
                }
                if let Some(ref kd) = self.dialog_state.keybind_dialog {
                    self.focus_manager.push(Box::new(kd.clone()));
                }
            }
            Dialog::Share => {
                if let Some(ref dialog) = self.dialog_state.share_dialog {
                    self.focus_manager.push(Box::new(dialog.clone()));
                }
            }
            Dialog::ProjectPicker => {
                self.open_project_picker();
            }
            Dialog::WorktreePicker => {
                crate::commands::worktree_picker::open(self);
            }
            Dialog::Import => {
                if self.dialog_state.import_dialog.is_none() {
                    self.dialog_state.import_dialog =
                        Some(ImportDialog::new(Arc::clone(&self.ui_state.theme)));
                }
                if let Some(ref mut import) = self.dialog_state.import_dialog {
                    self.focus_manager.push(Box::new(import.clone()));
                }
            }
            Dialog::Template => {
                if self.dialog_state.template_dialog.is_none() {
                    self.dialog_state.template_dialog =
                        Some(crate::components::dialogs::template::TemplateDialog::new(
                            Arc::clone(&self.ui_state.theme),
                        ));
                }
                if let Some(config_watcher) = self.config_watcher.as_ref() {
                    if let Ok(config) = config_watcher.reload_now() {
                        self.apply_config_notifications(&config);
                        if let Some(templates) = config.templates.as_ref() {
                            let template_list: Vec<(String, SessionTemplate)> = templates
                                .iter()
                                .map(|(k, v)| (k.clone(), v.clone()))
                                .collect();
                            if let Some(ref mut dialog) = self.dialog_state.template_dialog {
                                dialog.set_templates(template_list);
                            }
                        }
                    }
                }
                if let Some(ref mut dialog) = self.dialog_state.template_dialog {
                    self.focus_manager.push(Box::new(dialog.clone()));
                }
            }
            Dialog::Connect => {
                if self.dialog_state.connect_dialog.is_none() {
                    self.open_connect_dialog();
                    return;
                }
                if let Some(ref mut connect_dialog) = self.dialog_state.connect_dialog {
                    connect_dialog.set_theme(&self.ui_state.theme);
                    self.focus_manager.push(Box::new(connect_dialog.clone()));
                }
            }
            Dialog::Diff => {
                if let Some(ref mut diff_dialog) = self.dialog_state.diff_dialog {
                    self.focus_manager.push(Box::new(diff_dialog.clone()));
                }
            }
            Dialog::Goto => {
                if self.dialog_state.goto_dialog.is_none() {
                    self.dialog_state.goto_dialog =
                        Some(crate::components::dialogs::goto::GotoDialog::new(
                            self.messages_state.messages.messages.len(),
                        ));
                }
                if let Some(ref mut goto_dialog) = self.dialog_state.goto_dialog {
                    goto_dialog.set_theme(&self.ui_state.theme);
                    self.focus_manager.push(Box::new(goto_dialog.clone()));
                }
            }
            Dialog::Plan => {
                if let Some(ref mut plan_dialog) = self.dialog_state.plan_dialog {
                    self.focus_manager.push(Box::new(plan_dialog.clone()));
                }
            }
            Dialog::Review => {
                let changed_files = self.session_state.changed_files.clone();
                let items: Vec<crate::components::dialogs::review::ReviewItem> = changed_files
                    .iter()
                    .map(|f| crate::components::dialogs::review::ReviewItem {
                        path: f.path.to_string_lossy().into_owned(),
                        kind: f.action.clone(),
                        additions: 0,
                        deletions: 0,
                    })
                    .collect();
                if self.dialog_state.review_dialog.is_none() {
                    self.dialog_state.review_dialog =
                        Some(crate::components::dialogs::review::ReviewDialog::new());
                }
                if let Some(ref mut review_dialog) = self.dialog_state.review_dialog {
                    review_dialog.set_items(items);
                    self.focus_manager.push(Box::new(review_dialog.clone()));
                }
            }
            Dialog::Confirm => {
                self.focus_manager.push(Box::new(ConfirmDialog::new(
                    "Confirm".to_string(),
                    "Are you sure?".to_string(),
                )));
            }
            Dialog::ProjectAgentTrust => {}
            Dialog::ResearchBrowser => {
                if self.dialog_state.research_browser.is_none() {
                    self.dialog_state.research_browser =
                        Some(crate::components::dialogs::research::ResearchBrowserDialog::new());
                }
                if let Some(ref mut browser) = self.dialog_state.research_browser {
                    self.focus_manager.push(Box::new(browser.clone()));
                }
            }
            Dialog::SecurityReview => {
                if self.dialog_state.security_review_dialog.is_none() {
                    let mut dialog =
                        crate::components::dialogs::security_review::SecurityReviewDialog::new();
                    if let Some(ref receipt) = self.latest_security_review {
                        dialog.set_receipt(Some(receipt.clone()));
                    }
                    self.dialog_state.security_review_dialog = Some(dialog);
                } else if let Some(ref mut dialog) = self.dialog_state.security_review_dialog {
                    if let Some(ref receipt) = self.latest_security_review {
                        dialog.set_receipt(Some(receipt.clone()));
                    }
                }
                if let Some(ref mut dialog) = self.dialog_state.security_review_dialog {
                    self.focus_manager.push(Box::new(dialog.clone()));
                }
            }
            Dialog::SourcePreview => {}
            Dialog::RunDetail => {}
            Dialog::TestRunHistory => {}
            Dialog::TaskSchedule => {
                // Mounted directly by the sheet-prefetch completion with
                // a seeded snapshot; reopening here without a draft
                // would show a stale sheet, so this arm stays a no-op.
            }
            Dialog::TaskView => {
                // Mounted directly by `open_task_view`/`refresh_task_view`
                // with the live projection; see `work_orders.rs`.
            }
            Dialog::WorkspaceDashboard => {
                // Mounted directly by `open_workspace_dashboard` with a
                // fresh generation; see `workspace_dashboard.rs`.
            }
            Dialog::Queue => {
                // Mounted directly by `queue::open_queue_box`, which also
                // issues the read-on-open. Re-entering here would push a
                // second copy the FocusManager then refuses, leaving the
                // caller looking at a box that never appeared.
            }
            Dialog::ConnectionSelection => {
                if let Some(ref dialog) = self.dialog_state.connection_selection_dialog {
                    self.focus_manager.push(Box::new(dialog.clone()));
                }
            }
            Dialog::PolicySelector => {
                if let Some(ref mut selector) = self.dialog_state.policy_selector {
                    selector.set_theme(&self.ui_state.theme);
                    self.focus_manager.push(Box::new(selector.clone()));
                }
            }
            Dialog::Plugin => {
                if let Some(spec) = self.plugin_ui_state.get_dialog("active") {
                    let lines = crate::components::ui_node_renderer::UiNodeRenderer::node_to_lines(
                        &spec.body,
                    );
                    let dialog = crate::components::dialogs::plugin::PluginDialog::new(
                        spec.id.clone(),
                        spec.title.clone(),
                        lines,
                    );
                    self.focus_manager.push(Box::new(dialog));
                }
            }
            _ => {}
        }
        self.ui_state.dialog = dialog;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::dialogs::info::InfoDialog;

    fn dialog_body(app: &App) -> Vec<String> {
        let mut body = Vec::new();
        app.focus_manager
            .with_component::<InfoDialog, _>(|dialog| body = dialog.content_lines().to_vec());
        body
    }

    fn test_app() -> App {
        App::new_for_testing(std::env::temp_dir().to_string_lossy().into_owned())
    }

    #[test]
    fn the_pending_logs_body_names_the_read_that_has_not_finished() {
        let app = test_app();
        let pending = app.logs_window_lines(LogsView::All, LogTail::Pending);
        assert!(
            pending
                .iter()
                .any(|line| line.contains("reading the daemon log")),
            "the open body names the read that has not finished: {pending:?}"
        );
        assert!(
            !pending.iter().any(|line| line.starts_with("(last ")),
            "the open body must not claim a tail it has not read: {pending:?}"
        );
    }

    #[tokio::test]
    async fn opening_the_logs_surface_mounts_the_placeholder_before_the_read_finishes() {
        let mut app = test_app();
        app.ensure_tui_cmd_channel();

        app.open_logs_window(LogsView::All);

        let body = dialog_body(&app);
        assert!(
            body.iter()
                .any(|line| line.contains("reading the daemon log")),
            "opening must paint the placeholder, not wait for the read: {body:?}"
        );
        assert!(
            !body.iter().any(|line| line.starts_with("(last ")),
            "opening cannot already know the tail it has not read: {body:?}"
        );
        assert!(
            !body.iter().any(|line| line.contains("no command channel")),
            "the channel is installed, so the read is in flight rather than refused: {body:?}"
        );
    }

    #[test]
    fn a_log_tail_completion_replaces_the_placeholder() {
        let mut app = test_app();
        let request_id = app.dialog_state.logs_tail_request.begin();

        app.apply_logs_tail_loaded(
            request_id,
            String::new(),
            Ok(vec!["first daemon line".to_string()]),
        );

        let body = dialog_body(&app);
        assert!(
            body.iter().any(|line| line == "first daemon line"),
            "the read's lines reach the body: {body:?}"
        );
        assert!(
            !body
                .iter()
                .any(|line| line.contains("reading the daemon log")),
            "the placeholder is gone once the read lands: {body:?}"
        );
    }

    #[test]
    fn a_superseded_log_tail_completion_is_dropped() {
        let mut app = test_app();
        let stale_request = app.dialog_state.logs_tail_request.begin();
        let current_request = app.dialog_state.logs_tail_request.begin();

        app.apply_logs_tail_loaded(
            stale_request,
            String::new(),
            Ok(vec!["stale daemon line".to_string()]),
        );

        assert!(
            !dialog_body(&app)
                .iter()
                .any(|line| line == "stale daemon line"),
            "a superseded read must not overwrite the current body"
        );

        app.apply_logs_tail_loaded(
            current_request,
            String::new(),
            Ok(vec!["current daemon line".to_string()]),
        );
        assert!(
            dialog_body(&app)
                .iter()
                .any(|line| line == "current daemon line"),
            "the current read still lands"
        );
    }
}
