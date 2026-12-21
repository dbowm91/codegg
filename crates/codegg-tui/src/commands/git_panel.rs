//! Request path and commit-message lifecycle for the hosted Git panel.
//!
//! Every Git fact and the commit-message document are daemon-owned. This
//! module issues generation-fenced reads, stage/commit/push mutations and
//! one-shot commit-message generation; it owns the single commit-message
//! editor tab's lifecycle (open in background, retain on close, undoable
//! whole-document replacement) and projects bounded display rows for the
//! panel without retaining document text.

use std::time::Instant;

use codegg::protocol::core::{CoreRequest, CoreResponse, ReasoningMode};
use codegg::protocol::document::DocumentScope;
use codegg::protocol::git::{
    GitChangesDto, GitCommitMessageGenerateRequestDto, GitCommitMessageOutcome,
    GitCommitRequestDto, GitCommitResultDto, GitHistoryDto, GitPushRequestDto, GitPushResultDto,
    GitReadOperationDto, GitReadRequestDto, GitReadResultDto, GitStageRequestDto,
    GitStageResultDto, COMMIT_MESSAGE_VIRTUAL_PATH,
};

use crate::app::state::center_tabs::{CenterTabRef, FileTabId};
use crate::app::state::editor::{EditorOperation, EditorState, EditorStatus};
use crate::app::state::git_panel::{
    GitPanelOverlay, GitPanelView, GitPushChoice, PendingCommitAction,
};
use crate::app::{App, Dialog, TuiCommand};
use crate::components::component::DialogType;
use crate::document_session::TuiDocumentSession;
use crate::editor::EditorMode;
use crate::input::InputMode;
use crate::panels::{PanelPlacement, SidePanelId};
use crate::task_lifecycle::TuiTaskKind;

/// Row ceiling requested for a Changes read.
const GIT_PANEL_MAX_ROWS: usize = 500;
/// Row ceiling requested for a History read.
const GIT_PANEL_HISTORY_ROWS: usize = 200;
/// Byte bound read for the panel's commit-message preview.
const MAX_PREVIEW_BYTES: usize = 4096;
/// Rows shown in the Insert/expanded commit box.
const MAX_PREVIEW_ROWS: usize = 6;
/// Character bound per preview row.
const MAX_PREVIEW_LINE_CHARS: usize = 120;

/// Bounded per-frame projection of the commit-message document and model
/// labels. Owned, short-lived, and never retained as message authority.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct GitPanelDisplay {
    pub rows: Vec<String>,
    pub summary: String,
    pub has_message: bool,
    pub ready: bool,
    pub insert_mode: bool,
    pub pending_candidate: bool,
    pub candidate_rows: Vec<String>,
    pub candidate_summary: String,
    pub model: String,
    pub reasoning: String,
}

/// Whether a surface that displays the Git panel is currently open.
pub(crate) fn surface_open(app: &App) -> bool {
    app.ui_state.dialog == Dialog::Git
        || app.focus_manager.has_dialog(DialogType::Git)
        || PanelPlacement::ALL.iter().any(|placement| {
            app.panel_host.panel_at(*placement) == SidePanelId::Git
                && app.panel_host.is_visible_at(*placement)
        })
}

/// The idle-loop interval while a Git surface is open.
///
/// Normal cadence is once a second; when commit-message generation is
/// debouncing, the next tick wakes at the earlier of the deadline and the
/// refresh cadence so the request is sent promptly and still bounded.
pub(crate) fn tick_interval(app: &App) -> Option<std::time::Duration> {
    if !surface_open(app) {
        return None;
    }
    let now = Instant::now();
    let interval = app
        .git_panel_state
        .debounce_remaining(now)
        .map(|remaining| remaining.min(crate::app::state::git_panel::GIT_PANEL_REFRESH_INTERVAL))
        .unwrap_or(crate::app::state::git_panel::GIT_PANEL_REFRESH_INTERVAL);
    Some(interval)
}

pub(crate) fn scope_key(app: &App) -> Option<(String, String, Option<String>)> {
    let context = app.project_execution_context().ok()?;
    Some((
        context.project_id?,
        context.workspace_id?,
        context.session_id,
    ))
}

/// Serve `/git [form] [args]`.
///
/// Every form is a frontend effect: it opens or focuses the panel and asks the
/// panel's existing workflow to act. The daemon still owns every read and
/// mutation, and the commit preview and push options stay the panel's own boxes.
pub(crate) fn dispatch_git(app: &mut App, argument: &str) {
    app.ui_state.command_mode = false;
    let (form, rest) = crate::command_route::split_form("git", argument);
    match form {
        "" if rest.is_empty() => app.open_git_dialog(),
        "changes" => {
            app.open_git_dialog();
            set_view(app, GitPanelView::Changes);
        }
        "history" => {
            app.open_git_dialog();
            set_view(app, GitPanelView::History);
        }
        "diff" => {
            app.open_git_dialog();
            let path = (!rest.is_empty()).then(|| rest.to_string());
            crate::commands::diff_viewer::open_diff(app, path, None);
        }
        "stage" | "unstage" => {
            if rest.is_empty() {
                app.open_git_dialog();
                app.git_panel_state
                    .set_notice(format!("Usage: /git {form} <path>"));
                return;
            }
            app.open_git_dialog();
            set_view(app, GitPanelView::Changes);
            toggle_stage(app, vec![rest.to_string()], form == "stage");
        }
        "commit" => {
            if !rest.is_empty() {
                app.open_git_dialog();
                app.git_panel_state.set_notice("Usage: /git commit");
                return;
            }
            app.open_git_dialog();
            set_view(app, GitPanelView::Changes);
            app.git_panel_state
                .request_overlay(GitPanelOverlay::CommitPreview);
        }
        "push" => {
            if !rest.is_empty() {
                app.open_git_dialog();
                app.git_panel_state.set_notice("Usage: /git push");
                return;
            }
            app.open_git_dialog();
            app.git_panel_state
                .request_overlay(GitPanelOverlay::PushOptions);
        }
        _ => {
            app.open_git_dialog();
            app.git_panel_state.set_notice(
                "Usage: /git [changes|history|diff [path]|stage <path>|unstage <path>|commit|push]",
            );
        }
    }
}

pub(crate) fn format_git_error(code: &str, message: &str) -> String {
    if code == "daemon_unavailable" {
        format!("daemon unavailable: {message}")
    } else {
        format!("{message} ({code})")
    }
}

fn truncate_chars(value: &str, max: usize) -> String {
    if value.chars().count() <= max {
        return value.to_string();
    }
    let mut out = value
        .chars()
        .take(max.saturating_sub(1))
        .collect::<String>();
    out.push('…');
    out
}

fn preview_from_text(text: &str) -> (Vec<String>, String, bool) {
    let rows: Vec<String> = text
        .lines()
        .take(MAX_PREVIEW_ROWS)
        .map(|line| truncate_chars(line, MAX_PREVIEW_LINE_CHARS))
        .collect();
    let summary = text
        .lines()
        .next()
        .map(|line| truncate_chars(line, MAX_PREVIEW_LINE_CHARS))
        .unwrap_or_default();
    let has_message = !text.trim().is_empty();
    (rows, summary, has_message)
}

/// Bounded per-frame view used by the panel renderer.
pub(crate) fn compute_display(app: &App) -> GitPanelDisplay {
    let mut display = GitPanelDisplay::default();
    let (model, reasoning) = app
        .git_panel_state
        .display_labels(&app.agent_state.current_model, &app.ui_state.reasoning_mode);
    display.model = model;
    display.reasoning = reasoning;
    display.insert_mode = app.git_panel_state.insert_mode();
    display.pending_candidate = app.git_panel_state.pending_generated().is_some();
    if let Some(pending) = app.git_panel_state.pending_generated() {
        let (rows, summary, _) = preview_from_text(&pending.message);
        display.candidate_rows = rows;
        display.candidate_summary = summary;
    }

    let mut message_text: Option<String> = None;
    if let Some(state) = commit_editor_state(app) {
        if state.is_open() {
            display.ready = !state.is_busy() && !state.status.blocks_edits();
            if let Some(session) = state.session.as_ref() {
                if let Some(snapshot) = session.try_snapshot() {
                    let len = snapshot.len_bytes();
                    let mut end = len.min(MAX_PREVIEW_BYTES);
                    while end > 0 && !snapshot.is_byte_boundary(end) {
                        end -= 1;
                    }
                    if let Ok(text) = snapshot.read_bytes(0, end) {
                        message_text = Some(text);
                    }
                }
            }
        }
    }
    if message_text
        .as_deref()
        .is_none_or(|text| text.trim().is_empty())
    {
        match app.git_panel_state.pending_commit_action() {
            Some(PendingCommitAction::Activate(candidate)) => {
                message_text = Some(candidate.message.clone());
                display.ready = true;
            }
            Some(PendingCommitAction::Blank) => {
                message_text = Some(String::new());
                display.ready = true;
            }
            None => {}
        }
    }
    if let Some(text) = message_text {
        let (rows, summary, has_message) = preview_from_text(&text);
        display.rows = rows;
        display.summary = summary;
        display.has_message = has_message;
    }
    display
}

// ── Read / refresh ───────────────────────────────────────────────────────────

/// Request a fresh Changes read, bypassing the tick throttle.
pub(crate) fn refresh(app: &mut App) -> bool {
    refresh_at(app, Instant::now())
}

pub(crate) fn refresh_at(app: &mut App, now: Instant) -> bool {
    let Some((project_id, workspace_id, _)) = scope_key(app) else {
        app.git_panel_state
            .set_notice("Git panel needs an active project and checkout");
        return false;
    };
    let key = (project_id.clone(), workspace_id.clone());
    let previous_key = app.git_panel_state.key().cloned();
    let Some(generation) = app.git_panel_state.begin_changes_request(key.clone(), now) else {
        return false;
    };
    if previous_key.is_some() && previous_key.as_ref() != Some(&key) {
        discard_commit_document(app);
    }
    let Some(core_client) = app.core_client.clone() else {
        app.git_panel_state.fail_changes_request(generation);
        app.git_panel_state
            .set_notice("Git panel unavailable: daemon unavailable — check /doctor");
        return false;
    };
    let Some(tx) = app.tui_cmd_tx.clone() else {
        app.git_panel_state.fail_changes_request(generation);
        app.git_panel_state
            .set_notice("Git panel unavailable: TUI command channel unavailable");
        return false;
    };
    let request = codegg::core::new_request(
        format!("git-panel-changes-{generation}"),
        CoreRequest::GitRead {
            request: GitReadRequestDto {
                project_id: project_id.clone(),
                operation: GitReadOperationDto::Changes,
                max_rows: Some(GIT_PANEL_MAX_ROWS),
                workspace_id: Some(workspace_id.clone()),
            },
        },
    );
    let task_id = crate::async_cmd::spawn_registered_tui_task(
        Some(tx),
        &mut app.task_registry,
        TuiTaskKind::Command,
        "git_panel_changes",
        async move {
            let (result, error) = match core_client.request(request).await {
                Ok(CoreResponse::GitRead {
                    result: GitReadResultDto::Changes(changes),
                }) => (Some(changes), None),
                Ok(CoreResponse::GitRead { result }) => (
                    None,
                    Some(format!("unexpected Git read result: {result:?}")),
                ),
                Ok(CoreResponse::Error { code, message }) => {
                    (None, Some(format_git_error(&code, &message)))
                }
                Ok(_) => (
                    None,
                    Some("unexpected daemon response for Git changes".to_string()),
                ),
                Err(error) => (None, Some(error.to_string())),
            };
            Some(TuiCommand::GitChangesLoaded {
                generation,
                project_id,
                workspace_id,
                result,
                error,
            })
        },
    );
    if task_id.is_none() {
        app.git_panel_state.fail_changes_request(generation);
        app.git_panel_state
            .set_notice("Git panel unavailable: TUI command channel unavailable");
        return false;
    }
    true
}

/// Request a fresh History read.
pub(crate) fn refresh_history(app: &mut App) -> bool {
    let Some((project_id, workspace_id, _)) = scope_key(app) else {
        app.git_panel_state
            .set_notice("Git panel needs an active project and checkout");
        return false;
    };
    let key = (project_id.clone(), workspace_id.clone());
    let Some(generation) = app.git_panel_state.begin_history_request(key) else {
        return false;
    };
    let Some(core_client) = app.core_client.clone() else {
        app.git_panel_state.fail_history_request(generation);
        app.git_panel_state
            .set_notice("Git panel unavailable: daemon unavailable — check /doctor");
        return false;
    };
    let Some(tx) = app.tui_cmd_tx.clone() else {
        app.git_panel_state.fail_history_request(generation);
        app.git_panel_state
            .set_notice("Git panel unavailable: TUI command channel unavailable");
        return false;
    };
    let request = codegg::core::new_request(
        format!("git-panel-history-{generation}"),
        CoreRequest::GitRead {
            request: GitReadRequestDto {
                project_id: project_id.clone(),
                operation: GitReadOperationDto::History,
                max_rows: Some(GIT_PANEL_HISTORY_ROWS),
                workspace_id: Some(workspace_id.clone()),
            },
        },
    );
    let task_id = crate::async_cmd::spawn_registered_tui_task(
        Some(tx),
        &mut app.task_registry,
        TuiTaskKind::Command,
        "git_panel_history",
        async move {
            let (result, error) = match core_client.request(request).await {
                Ok(CoreResponse::GitRead {
                    result: GitReadResultDto::History(history),
                }) => (Some(history), None),
                Ok(CoreResponse::GitRead { result }) => (
                    None,
                    Some(format!("unexpected Git read result: {result:?}")),
                ),
                Ok(CoreResponse::Error { code, message }) => {
                    (None, Some(format_git_error(&code, &message)))
                }
                Ok(_) => (
                    None,
                    Some("unexpected daemon response for Git history".to_string()),
                ),
                Err(error) => (None, Some(error.to_string())),
            };
            Some(TuiCommand::GitHistoryLoaded {
                generation,
                project_id,
                workspace_id,
                result,
                error,
            })
        },
    );
    if task_id.is_none() {
        app.git_panel_state.fail_history_request(generation);
        app.git_panel_state
            .set_notice("Git panel unavailable: TUI command channel unavailable");
        return false;
    }
    true
}

pub(crate) fn apply_changes_loaded(
    app: &mut App,
    generation: u64,
    project_id: String,
    workspace_id: String,
    result: Option<GitChangesDto>,
    error: Option<String>,
) {
    let key = (project_id, workspace_id);
    let _ = app
        .git_panel_state
        .apply_changes(generation, &key, result, error, Instant::now());
}

pub(crate) fn apply_history_loaded(
    app: &mut App,
    generation: u64,
    project_id: String,
    workspace_id: String,
    result: Option<GitHistoryDto>,
    error: Option<String>,
) {
    let key = (project_id, workspace_id);
    let _ = app
        .git_panel_state
        .apply_history(generation, &key, result, error);
}

/// Tick service: refresh changes and fire debounced commit-message generation
/// while a Git surface is open. Returns true when a request was spawned or a
/// debounce deadline fired so a frame repaints.
pub(crate) fn service_refresh(app: &mut App, now: Instant) -> bool {
    if !surface_open(app) {
        return false;
    }
    let mut repaint = false;
    if app.git_panel_state.refresh_due(now) && refresh_at(app, now) {
        repaint = true;
    }
    if app.git_panel_state.debounce_reached(now) && !app.git_panel_state.generation_in_flight() {
        if let Some(generation) = app.git_panel_state.begin_generate(now) {
            let _ = spawn_generation(app, generation);
        }
        repaint = true;
    }
    repaint
}

/// Called when a Git surface takes the keyboard: the panel is always Normal.
pub(crate) fn on_panel_focused(app: &mut App) {
    app.git_panel_state.set_insert_mode(false);
    let _ = refresh(app);
    if app.git_panel_state.view() == GitPanelView::History {
        let _ = refresh_history(app);
    }
}

// ── Commit-message generation ───────────────────────────────────────────────

fn spawn_generation(app: &mut App, generation: u64) -> bool {
    let Some((project_id, workspace_id, session_id)) = scope_key(app) else {
        app.git_panel_state.fail_generate_spawn(generation);
        app.git_panel_state
            .set_notice("Commit message needs an active project and checkout");
        return false;
    };
    let Some(core_client) = app.core_client.clone() else {
        app.git_panel_state.fail_generate_spawn(generation);
        app.git_panel_state
            .set_notice("Commit message unavailable: daemon unavailable");
        return false;
    };
    let Some(tx) = app.tui_cmd_tx.clone() else {
        app.git_panel_state.fail_generate_spawn(generation);
        app.git_panel_state
            .set_notice("Commit message unavailable: TUI command channel unavailable");
        return false;
    };
    let fallback_model = if app.agent_state.current_model.is_empty() {
        None
    } else {
        Some(app.agent_state.current_model.clone())
    };
    let fallback_reasoning = crate::commands::reasoning::override_for(&app.ui_state.reasoning_mode);
    let request = codegg::core::new_request(
        format!("git-commit-message-{generation}"),
        CoreRequest::GitCommitMessageGenerate {
            request: GitCommitMessageGenerateRequestDto {
                project_id,
                workspace_id,
                session_id,
                model: app.git_panel_state.commit_model().map(str::to_string),
                reasoning: app
                    .git_panel_state
                    .commit_reasoning()
                    .and_then(crate::commands::reasoning::override_for),
                fallback_model,
                fallback_reasoning,
            },
        },
    );
    let task_id = crate::async_cmd::spawn_registered_tui_task(
        Some(tx),
        &mut app.task_registry,
        TuiTaskKind::Command,
        "git_commit_message_generate",
        async move {
            let (outcome, error) = match core_client.request(request).await {
                Ok(CoreResponse::GitCommitMessageGenerated { outcome }) => (Some(outcome), None),
                Ok(CoreResponse::Error { code, message }) => {
                    (None, Some(format_git_error(&code, &message)))
                }
                Ok(_) => (
                    None,
                    Some("unexpected daemon response for commit message generation".to_string()),
                ),
                Err(error) => (None, Some(error.to_string())),
            };
            Some(TuiCommand::GitCommitMessageGenerated {
                generation,
                outcome,
                error,
            })
        },
    );
    if task_id.is_none() {
        app.git_panel_state.fail_generate_spawn(generation);
        app.git_panel_state
            .set_notice("Commit message unavailable: TUI command channel unavailable");
        return false;
    }
    true
}

pub(crate) fn apply_generated(
    app: &mut App,
    generation: u64,
    outcome: Option<GitCommitMessageOutcome>,
    error: Option<String>,
) {
    match outcome {
        Some(GitCommitMessageOutcome::Generated {
            text,
            model,
            reasoning,
        }) => {
            if app
                .git_panel_state
                .apply_generated(generation, text, model, reasoning)
            {
                // Open (but do not focus) the commit document so a later Tab
                // activates the candidate without a round-trip wait.
                let _ = ensure_commit_document(app);
            }
        }
        Some(GitCommitMessageOutcome::Refused { code }) => {
            let _ = app
                .git_panel_state
                .apply_generated_refused(generation, &code);
        }
        None => {
            let message = error.unwrap_or_else(|| "unexpected generation response".to_string());
            let _ = app
                .git_panel_state
                .apply_generated_error(generation, &message);
        }
    }
}

/// Model picker selection for the commit message; never touches session state.
pub(crate) fn set_commit_model(app: &mut App, model: String, reasoning: Option<ReasoningMode>) {
    app.git_panel_state.set_commit_model(model, reasoning);
    if app.git_panel_state.has_staged_changes() {
        app.git_panel_state
            .set_notice("Commit message model updated — regenerating");
    } else {
        app.git_panel_state
            .set_notice("Commit message model updated");
    }
}

// ── Stage / commit / push ───────────────────────────────────────────────────

pub(crate) fn toggle_stage(app: &mut App, paths: Vec<String>, stage: bool) {
    if paths.is_empty() {
        return;
    }
    let Some((project_id, workspace_id, session_id)) = scope_key(app) else {
        app.git_panel_state
            .set_notice("Stage change needs an active project and checkout");
        return;
    };
    let Some(request_id) = app.git_panel_state.begin_stage(&paths, stage) else {
        return;
    };
    let Some(core_client) = app.core_client.clone() else {
        app.git_panel_state.fail_stage_spawn(request_id, &paths);
        app.git_panel_state
            .set_notice("Stage change failed: daemon unavailable — check /doctor");
        return;
    };
    let Some(tx) = app.tui_cmd_tx.clone() else {
        app.git_panel_state.fail_stage_spawn(request_id, &paths);
        app.git_panel_state
            .set_notice("Stage change failed: TUI command channel unavailable");
        return;
    };
    let request_paths = paths.clone();
    let request = codegg::core::new_request(
        format!("git-stage-{request_id}"),
        CoreRequest::GitStage {
            request: GitStageRequestDto {
                project_id,
                workspace_id,
                session_id,
                paths: request_paths,
                stage,
            },
        },
    );
    let task_paths = paths.clone();
    let task_id = crate::async_cmd::spawn_registered_tui_task(
        Some(tx),
        &mut app.task_registry,
        TuiTaskKind::Command,
        "git_panel_stage",
        async move {
            let (result, error) = match core_client.request(request).await {
                Ok(CoreResponse::GitStage { result }) => (Some(result), None),
                Ok(CoreResponse::Error { code, message }) => {
                    (None, Some(format_git_error(&code, &message)))
                }
                Ok(_) => (
                    None,
                    Some("unexpected daemon response for Git stage".to_string()),
                ),
                Err(error) => (None, Some(error.to_string())),
            };
            Some(TuiCommand::GitStageFinished {
                request_id,
                paths: task_paths,
                result,
                error,
            })
        },
    );
    if task_id.is_none() {
        app.git_panel_state.fail_stage_spawn(request_id, &paths);
        app.git_panel_state
            .set_notice("Stage change failed: TUI command channel unavailable");
    }
}

pub(crate) fn apply_stage_finished(
    app: &mut App,
    request_id: u64,
    paths: Vec<String>,
    result: Option<GitStageResultDto>,
    error: Option<String>,
) {
    let failure = error.or_else(|| {
        if result.is_none() {
            Some("unexpected daemon response for stage request".to_string())
        } else {
            None
        }
    });
    let accepted = app
        .git_panel_state
        .finish_stage(request_id, &paths, failure.clone());
    if !accepted {
        return;
    }
    if failure.is_some() {
        return;
    }
    if let Some(result) = result {
        app.git_panel_state
            .set_notice(format!("Git index updated: {}", result.outcome));
    }
    let _ = refresh_at(app, Instant::now());
}

pub(crate) fn confirm_commit(app: &mut App) {
    if app.git_panel_state.commit_in_flight() {
        app.git_panel_state
            .set_notice("A commit is already in progress");
        return;
    }
    let Some((project_id, workspace_id, session_id)) = scope_key(app) else {
        app.git_panel_state
            .set_notice("Commit needs an active project and checkout");
        return;
    };
    let message = commit_message_text(app);
    let checked = app.git_panel_state.checked_paths();
    let paths = if checked.is_empty() {
        None
    } else {
        Some(checked)
    };
    if !app.git_panel_state.begin_commit() {
        return;
    }
    let request_id = app.git_panel_state.next_action_id();
    let Some(core_client) = app.core_client.clone() else {
        app.git_panel_state.finish_commit();
        app.git_panel_state
            .set_notice("Commit failed: daemon unavailable — check /doctor");
        return;
    };
    let Some(tx) = app.tui_cmd_tx.clone() else {
        app.git_panel_state.finish_commit();
        app.git_panel_state
            .set_notice("Commit failed: TUI command channel unavailable");
        return;
    };
    let request = codegg::core::new_request(
        format!("git-commit-{request_id}"),
        CoreRequest::GitCommit {
            request: GitCommitRequestDto {
                project_id,
                workspace_id,
                session_id,
                message,
                paths,
                amend: false,
                allow_empty: false,
            },
        },
    );
    let task_id = crate::async_cmd::spawn_registered_tui_task(
        Some(tx),
        &mut app.task_registry,
        TuiTaskKind::Command,
        "git_panel_commit",
        async move {
            let (result, error) = match core_client.request(request).await {
                Ok(CoreResponse::GitCommit { result }) => (Some(result), None),
                Ok(CoreResponse::Error { code, message }) => {
                    (None, Some(format_git_error(&code, &message)))
                }
                Ok(_) => (
                    None,
                    Some("unexpected daemon response for Git commit".to_string()),
                ),
                Err(error) => (None, Some(error.to_string())),
            };
            Some(TuiCommand::GitCommitFinished {
                request_id,
                result,
                error,
            })
        },
    );
    if task_id.is_none() {
        app.git_panel_state.finish_commit();
        app.git_panel_state
            .set_notice("Commit failed: TUI command channel unavailable");
    }
}

pub(crate) fn apply_commit_finished(
    app: &mut App,
    _request_id: u64,
    result: Option<GitCommitResultDto>,
    error: Option<String>,
) {
    app.git_panel_state.finish_commit();
    let failure = error.or_else(|| {
        if result.is_none() {
            Some("unexpected daemon response for Git commit".to_string())
        } else {
            None
        }
    });
    if let Some(message) = failure {
        app.git_panel_state
            .set_notice(format!("Commit failed: {message}"));
        let _ = refresh_at(app, Instant::now());
        return;
    }
    if let Some(result) = result {
        let short = result
            .oid
            .as_deref()
            .map(|oid| &oid[..oid.len().min(7)])
            .unwrap_or("");
        let label = if short.is_empty() {
            result.outcome.clone()
        } else {
            format!("{} {short}", result.outcome)
        };
        app.git_panel_state.set_notice(format!("Committed {label}"));
    }
    app.git_panel_state.cancel_generation();
    let _ = app.git_panel_state.take_pending_generated();
    let _ = refresh_at(app, Instant::now());
    if app.git_panel_state.history_loaded() || app.git_panel_state.view() == GitPanelView::History {
        let _ = refresh_history(app);
    }
}

pub(crate) fn execute_push(app: &mut App, choice: GitPushChoice) {
    if app.git_panel_state.push_in_flight() {
        app.git_panel_state
            .set_notice("A push is already in progress");
        return;
    }
    let Some((project_id, workspace_id, session_id)) = scope_key(app) else {
        app.git_panel_state
            .set_notice("Push needs an active project and checkout");
        return;
    };
    if !app.git_panel_state.begin_push() {
        return;
    }
    let request_id = app.git_panel_state.next_action_id();
    let (set_upstream, force_with_lease) = match choice {
        GitPushChoice::Normal => (false, false),
        GitPushChoice::SetUpstream => (true, false),
        GitPushChoice::ForceWithLease => (false, true),
        GitPushChoice::PullRequest => (true, false),
    };
    let Some(core_client) = app.core_client.clone() else {
        app.git_panel_state.finish_push();
        app.git_panel_state
            .set_notice("Push failed: daemon unavailable — check /doctor");
        return;
    };
    let Some(tx) = app.tui_cmd_tx.clone() else {
        app.git_panel_state.finish_push();
        app.git_panel_state
            .set_notice("Push failed: TUI command channel unavailable");
        return;
    };
    let request = codegg::core::new_request(
        format!("git-push-{request_id}"),
        CoreRequest::GitPush {
            request: GitPushRequestDto {
                project_id,
                workspace_id,
                session_id,
                remote: None,
                branch: None,
                set_upstream,
                tags: false,
                force_with_lease,
            },
        },
    );
    let task_id = crate::async_cmd::spawn_registered_tui_task(
        Some(tx),
        &mut app.task_registry,
        TuiTaskKind::Command,
        "git_panel_push",
        async move {
            let (result, error) = match core_client.request(request).await {
                Ok(CoreResponse::GitPush { result }) => (Some(result), None),
                Ok(CoreResponse::Error { code, message }) => {
                    (None, Some(format_git_error(&code, &message)))
                }
                Ok(_) => (
                    None,
                    Some("unexpected daemon response for Git push".to_string()),
                ),
                Err(error) => (None, Some(error.to_string())),
            };
            Some(TuiCommand::GitPushFinished {
                request_id,
                choice,
                result,
                error,
            })
        },
    );
    if task_id.is_none() {
        app.git_panel_state.finish_push();
        app.git_panel_state
            .set_notice("Push failed: TUI command channel unavailable");
    }
}

pub(crate) fn apply_push_finished(
    app: &mut App,
    _request_id: u64,
    choice: GitPushChoice,
    result: Option<GitPushResultDto>,
    error: Option<String>,
) {
    app.git_panel_state.finish_push();
    let failure = error.or_else(|| {
        if result.is_none() {
            Some("unexpected daemon response for Git push".to_string())
        } else {
            None
        }
    });
    if let Some(message) = failure {
        app.git_panel_state
            .set_notice(format!("Push failed: {message}"));
        return;
    }
    if let Some(result) = result {
        let notice = if choice == GitPushChoice::PullRequest {
            "Pushed branch; open a pull request on the remote host (PR automation is not available)"
                .to_string()
        } else {
            format!("Push complete: {}", result.outcome)
        };
        app.git_panel_state.set_notice(notice);
    }
    let _ = refresh_at(app, Instant::now());
    if app.git_panel_state.history_loaded() || app.git_panel_state.view() == GitPanelView::History {
        let _ = refresh_history(app);
    }
}

// ── Commit-message document lifecycle ───────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CommitDocPresence {
    Ready,
    Opening,
    Unavailable,
}

fn commit_file_tab_id() -> FileTabId {
    FileTabId::new(COMMIT_MESSAGE_VIRTUAL_PATH, DocumentScope::CommitMessage)
}

fn is_commit_editor(state: &EditorState) -> bool {
    state.path.as_deref() == Some(COMMIT_MESSAGE_VIRTUAL_PATH)
        && state.scope == DocumentScope::CommitMessage
}

/// The one commit-message editor state, wherever it currently lives.
pub(crate) fn commit_editor_state(app: &App) -> Option<&EditorState> {
    if is_commit_editor(&app.editor_state) {
        return Some(&app.editor_state);
    }
    let id = commit_file_tab_id();
    if let Some(state) = app
        .ui_state
        .files
        .get(&id)
        .and_then(|tab| tab.parked.as_ref())
    {
        if is_commit_editor(state) {
            return Some(state);
        }
    }
    app.git_panel_state.retained_commit_editor()
}

fn next_editor_generation(app: &App, extra: Option<&EditorState>) -> u64 {
    let mut max = app.editor_state.generation;
    for tab in app.ui_state.files.ordered() {
        if let Some(state) = tab.parked.as_ref() {
            max = max.max(state.generation);
        }
    }
    if let Some(state) = app.git_panel_state.retained_commit_editor() {
        max = max.max(state.generation);
    }
    if let Some(state) = extra {
        max = max.max(state.generation);
    }
    max.wrapping_add(1)
}

fn fresh_commit_editor_state(app: &App) -> EditorState {
    let mut state = EditorState::default();
    state.keymap = app.editor_state.keymap.clone();
    state.vim_mode = app.editor_state.vim_mode;
    state.path = Some(COMMIT_MESSAGE_VIRTUAL_PATH.to_string());
    state.scope = DocumentScope::CommitMessage;
    state
}

fn start_commit_open_task(app: &mut App, state: &mut EditorState) -> bool {
    let context = match app.project_execution_context() {
        Ok(context) => context,
        Err(error) => {
            app.git_panel_state
                .set_notice(format!("Commit message editor unavailable: {error}"));
            return false;
        }
    };
    let (Some(project_id), Some(workspace_id)) = (context.project_id, context.workspace_id) else {
        app.git_panel_state.set_notice(
            "Commit message editor unavailable: the selected project has no bound checkout",
        );
        return false;
    };
    let Some(core_client) = app.core_client.clone() else {
        app.git_panel_state
            .set_notice("Commit message editor unavailable: daemon unavailable — check /doctor");
        return false;
    };
    let generation = next_editor_generation(app, Some(state));
    state.path = Some(COMMIT_MESSAGE_VIRTUAL_PATH.to_string());
    state.scope = DocumentScope::CommitMessage;
    state.generation = generation;
    if state.is_open() {
        state.detach();
    }
    state.operation = Some(EditorOperation::Open);
    state.status = EditorStatus::Opening;
    state.clear_notice();
    state.wants_writer = true;
    state.provisional_create = false;
    state.close_after_save = false;
    state.locator_suppressed = false;
    let request_id = state.request.begin();
    let session = TuiDocumentSession::new(core_client);
    let controller = session.controller();
    state.session = Some(session);

    let tx = app.tui_cmd_tx.clone();
    let scope_tab_id = app.active_tab_id().map(|tab_id| tab_id.to_string());
    let task_id = crate::async_cmd::spawn_scoped_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Editor,
        "editor_commit_open",
        scope_tab_id,
        None,
        None,
        async move {
            let result = controller
                .open(
                    project_id,
                    workspace_id,
                    COMMIT_MESSAGE_VIRTUAL_PATH.to_string(),
                    true,
                    DocumentScope::CommitMessage,
                )
                .await;
            Some(TuiCommand::EditorOpened {
                request_id,
                generation,
                result: match result {
                    Ok(()) => None,
                    Err(error) => Some(super::editor::describe_error(&error)),
                },
                state: controller.state().await,
            })
        },
    );
    if task_id.is_none() {
        let _ = state
            .request
            .fail(request_id, "TUI command channel unavailable".to_string());
        state.operation = None;
        state.status = EditorStatus::Closed;
        state.detach();
        app.git_panel_state
            .set_notice("Commit message editor unavailable: TUI command channel unavailable");
        return false;
    }
    true
}

/// Ensure the single commit-message document exists and has an open (or
/// opening) attachment, creating its tab without activating it.
fn ensure_commit_document(app: &mut App) -> CommitDocPresence {
    let id = commit_file_tab_id();
    if is_commit_editor(&app.editor_state) && app.editor_state.path.is_some() {
        if app.editor_state.is_open() {
            return if app.editor_state.operation == Some(EditorOperation::Open) {
                CommitDocPresence::Opening
            } else {
                CommitDocPresence::Ready
            };
        }
        let mut state = std::mem::take(&mut app.editor_state);
        let started = start_commit_open_task(app, &mut state);
        app.editor_state = state;
        return if started {
            CommitDocPresence::Opening
        } else {
            CommitDocPresence::Unavailable
        };
    }
    if app.ui_state.files.get(&id).is_some() {
        if let Some(mut state) = app
            .ui_state
            .files
            .get_mut(&id)
            .and_then(|tab| tab.parked.take())
        {
            if state.is_open() {
                let opening = state.operation == Some(EditorOperation::Open);
                if let Some(tab) = app.ui_state.files.get_mut(&id) {
                    tab.parked = Some(state);
                }
                return if opening {
                    CommitDocPresence::Opening
                } else {
                    CommitDocPresence::Ready
                };
            }
            let started = start_commit_open_task(app, &mut state);
            if let Some(tab) = app.ui_state.files.get_mut(&id) {
                tab.parked = Some(state);
            }
            return if started {
                CommitDocPresence::Opening
            } else {
                CommitDocPresence::Unavailable
            };
        }
        let mut state = fresh_commit_editor_state(app);
        let started = start_commit_open_task(app, &mut state);
        if let Some(tab) = app.ui_state.files.get_mut(&id) {
            tab.parked = Some(state);
        }
        return if started {
            CommitDocPresence::Opening
        } else {
            CommitDocPresence::Unavailable
        };
    }
    let (mut state, existed) = match app.git_panel_state.take_retained_commit_editor() {
        Some(state) => (state, true),
        None => (fresh_commit_editor_state(app), false),
    };
    let Some(tab_id) = app
        .ui_state
        .files
        .ensure_tab(COMMIT_MESSAGE_VIRTUAL_PATH, DocumentScope::CommitMessage)
    else {
        app.git_panel_state
            .set_notice("Cannot open commit message: the file tab limit is reached");
        app.git_panel_state.set_retained_commit_editor(Some(state));
        return CommitDocPresence::Unavailable;
    };
    let needs_open = !existed || !state.is_open();
    if needs_open {
        let started = start_commit_open_task(app, &mut state);
        if let Some(tab) = app.ui_state.files.get_mut(&tab_id) {
            tab.parked = Some(state);
        }
        return if started {
            CommitDocPresence::Opening
        } else {
            CommitDocPresence::Unavailable
        };
    }
    let opening = state.operation == Some(EditorOperation::Open);
    if let Some(tab) = app.ui_state.files.get_mut(&tab_id) {
        tab.parked = Some(state);
    }
    if opening {
        CommitDocPresence::Opening
    } else {
        CommitDocPresence::Ready
    }
}

fn enter_commit_insert(app: &mut App) {
    if !app.editor_state.is_open()
        || app.editor_state.operation == Some(EditorOperation::Open)
        || app.editor_state.status == EditorStatus::Opening
    {
        app.git_panel_state.set_insert_after_open(true);
        return;
    }
    super::editor::enter_editor_normal(app);
    let (len, lines) = app
        .editor_state
        .session
        .as_ref()
        .and_then(|session| session.try_snapshot())
        .map(|snapshot| (snapshot.len_bytes(), snapshot.len_lines()))
        .unwrap_or((0, 1));
    if let Some(session) = app.editor_state.session.as_mut() {
        let presentation = session.presentation_mut();
        presentation.mode = EditorMode::Insert;
        presentation.cursor_byte = len;
        presentation.viewport_line = lines.saturating_sub(1);
        presentation.desired_column = None;
        presentation.clear_selections();
    }
    app.ui_state.input_mode = InputMode::Insert;
    app.git_panel_state.set_insert_after_open(false);
    app.git_panel_state.set_insert_mode(true);
}

fn focus_commit_document(app: &mut App, insert: bool) {
    let Some(tab_id) = app
        .ui_state
        .files
        .ensure_tab(COMMIT_MESSAGE_VIRTUAL_PATH, DocumentScope::CommitMessage)
    else {
        app.git_panel_state
            .set_notice("Cannot open commit message: the file tab limit is reached");
        return;
    };
    let active_is_commit = is_commit_editor(&app.editor_state) && app.editor_state.path.is_some();
    if !active_is_commit {
        app.activate_center_tab(CenterTabRef::File(tab_id));
    }
    if app.ui_state.dialog == Dialog::Git {
        app.close_dialog();
    }
    super::file_tree::hand_off_to_editor(app);
    if insert {
        enter_commit_insert(app);
    }
}

/// Apply a complete-message replacement as one undoable transaction.
fn replace_in_state(state: &mut EditorState, new_message: &str) -> bool {
    if !super::editor::editable(state) {
        return false;
    }
    let Some(session) = state.session.as_ref() else {
        return false;
    };
    let Some(snapshot) = session.try_snapshot() else {
        return false;
    };
    let len = snapshot.len_bytes();
    let old = match snapshot.read_bytes(0, len) {
        Ok(text) => text,
        Err(_) => return false,
    };
    if old == new_message {
        return true;
    }
    let forward = codegg_document::TextTransaction::new(vec![codegg_document::TextEdit::new(
        0..len,
        new_message.to_string(),
    )]);
    let inverse = codegg_document::TextTransaction::new(vec![codegg_document::TextEdit::new(
        0..new_message.len(),
        old,
    )]);
    let edit = crate::editor::EditorEdit {
        transaction: forward,
        inverse,
        bytes: new_message.len(),
        cursor_after: new_message.len(),
        stay_insert: false,
    };
    super::editor::submit_edit(state, edit)
}

fn replace_commit_message_now(app: &mut App, message: &str) -> bool {
    if is_commit_editor(&app.editor_state) {
        return replace_in_state(&mut app.editor_state, message);
    }
    let id = commit_file_tab_id();
    if let Some(state) = app
        .ui_state
        .files
        .get_mut(&id)
        .and_then(|tab| tab.parked.as_mut())
    {
        if is_commit_editor(state) {
            return replace_in_state(state, message);
        }
    }
    if let Some(state) = app.git_panel_state.retained_commit_editor_mut() {
        if is_commit_editor(state) {
            return replace_in_state(state, message);
        }
    }
    false
}

/// Full current commit message text, read transiently from the controller or
/// a queued activation. Empty when no message exists yet.
pub(crate) fn commit_message_text(app: &App) -> String {
    if let Some(state) = commit_editor_state(app) {
        if state.is_open() {
            if let Some(session) = state.session.as_ref() {
                if let Some(snapshot) = session.try_snapshot() {
                    let len = snapshot.len_bytes();
                    if let Ok(text) = snapshot.read_bytes(0, len) {
                        if !text.trim().is_empty() {
                            return text;
                        }
                    }
                }
            }
        }
    }
    if let Some(PendingCommitAction::Activate(candidate)) =
        app.git_panel_state.pending_commit_action()
    {
        return candidate.message.clone();
    }
    String::new()
}

/// After a commit-message DocumentOpen completes (active or parked):
/// apply any queued Activate/Blank transaction, then honor a deferred
/// focus-into-Insert request.
pub(crate) fn after_commit_document_opened(app: &mut App) {
    let action = app.git_panel_state.take_pending_commit_action();
    if let Some(action) = action {
        match action {
            PendingCommitAction::Activate(candidate) => {
                if replace_commit_message_now(app, &candidate.message) {
                    app.git_panel_state
                        .set_notice("Commit message ready — Enter commits, e edits");
                } else {
                    app.git_panel_state.set_notice(
                        "Commit message opened, but the generated message could not be applied",
                    );
                }
            }
            PendingCommitAction::Blank => {
                let _ = replace_commit_message_now(app, "");
            }
        }
    }
    if app.git_panel_state.insert_after_open() {
        app.git_panel_state.set_insert_after_open(false);
        focus_commit_document(app, true);
    }
}

/// A failed commit-message open clears deferred work and reports through the
/// panel's status line.
pub(crate) fn on_commit_open_failed(app: &mut App, message: &str) {
    app.git_panel_state.take_pending_commit_action();
    app.git_panel_state.set_insert_after_open(false);
    app.git_panel_state.set_insert_mode(false);
    app.git_panel_state
        .set_notice(format!("Commit message editor unavailable: {message}"));
}

/// Tab: activate the pending generated message (or open the preview of the
/// current message) without moving the keyboard out of the panel.
pub(crate) fn activate_generated_preview(app: &mut App) {
    let candidate = app.git_panel_state.pending_generated().cloned();
    let Some(candidate) = candidate else {
        let _ = ensure_commit_document(app);
        return;
    };
    if ensure_commit_document(app) == CommitDocPresence::Unavailable {
        return;
    }
    let _ = app.git_panel_state.take_pending_generated();
    if replace_commit_message_now(app, &candidate.message) {
        app.git_panel_state
            .set_notice("Commit message ready — Enter commits, e edits");
    } else {
        app.git_panel_state
            .set_pending_commit_action(PendingCommitAction::Activate(candidate));
    }
}

/// n: blank the commit message as an undoable edit and open the editor in
/// Insert mode.
pub(crate) fn blank_commit_message(app: &mut App) {
    app.git_panel_state.cancel_generation();
    let _ = app.git_panel_state.take_pending_generated();
    let presence = ensure_commit_document(app);
    if presence == CommitDocPresence::Unavailable {
        return;
    }
    if !replace_commit_message_now(app, "") {
        app.git_panel_state
            .set_pending_commit_action(PendingCommitAction::Blank);
    }
    focus_commit_document(app, true);
}

/// e / i: open (or reuse) the commit-message tab and put the cursor in Insert
/// mode at the end of the current message.
pub(crate) fn edit_commit_message(app: &mut App) {
    let presence = ensure_commit_document(app);
    if presence == CommitDocPresence::Unavailable {
        return;
    }
    focus_commit_document(app, true);
}

/// Retained commit-message state for a tab the user closed: the attachment
/// and undo history stay alive so a later open shows the same message.
pub(crate) fn retain_commit_state(app: &mut App, state: EditorState) {
    app.git_panel_state.set_retained_commit_editor(Some(state));
}

/// Close the commit tab into retained state after removing its tab entry.
pub(crate) fn retain_commit_tab(app: &mut App, id: &FileTabId) {
    if app.ui_state.files.active_id() == Some(id) {
        app.swap_editor_state(None);
    }
    let Some(tab) = app.ui_state.files.remove_tab(id) else {
        return;
    };
    app.schedule_manifest_save();
    if let Some(state) = tab.parked {
        retain_commit_state(app, state);
    }
}

fn close_commit_state_detached(app: &mut App, state: EditorState) {
    let Some(session) = state.session else {
        return;
    };
    let controller = session.controller();
    let tx = app.tui_cmd_tx.clone();
    let scope_tab_id = app.active_tab_id().map(|tab_id| tab_id.to_string());
    let _ = crate::async_cmd::spawn_scoped_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Editor,
        "editor_commit_close",
        scope_tab_id,
        None,
        None,
        async move {
            let _ = controller.close().await;
            None
        },
    );
}

/// Drop the commit-message document when the workspace identity moves.
pub(crate) fn discard_commit_document(app: &mut App) {
    let id = commit_file_tab_id();
    if is_commit_editor(&app.editor_state) && app.editor_state.path.is_some() {
        if app.ui_state.files.active_id() == Some(&id) {
            app.activate_center_tab(CenterTabRef::Main);
        } else {
            let state = std::mem::take(&mut app.editor_state);
            let _ = app.ui_state.files.remove_tab(&id);
            close_commit_state_detached(app, state);
        }
    }
    if let Some(tab) = app.ui_state.files.remove_tab(&id) {
        if let Some(state) = tab.parked {
            close_commit_state_detached(app, state);
        }
    }
    if let Some(state) = app.git_panel_state.take_retained_commit_editor() {
        close_commit_state_detached(app, state);
    }
    app.schedule_manifest_save();
}

// ── Panel view / selection intents ──────────────────────────────────────────

pub(crate) fn set_view(app: &mut App, view: GitPanelView) {
    app.git_panel_state.set_view(view);
    match view {
        GitPanelView::Changes => {
            let _ = refresh(app);
        }
        GitPanelView::History => {
            let _ = refresh_history(app);
        }
    }
}

pub(crate) fn open_model_picker(app: &mut App) {
    app.dialog_state
        .model_dialog
        .set_target(crate::components::dialogs::model::ModelTarget::CommitMessage);
    app.open_dialog(Dialog::Model);
}

pub(crate) fn close_panel(app: &mut App) {
    if app.ui_state.dialog == Dialog::Git {
        app.close_dialog();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    use codegg::protocol::core::{CoreEvent, EventEnvelope, RequestEnvelope};
    use codegg::protocol::document::DocumentScope;
    use codegg::protocol::git::{
        GitChangeKindDto, GitChangeRowDto, GitChangesDto, GitCommitDto, GitHistoryDto,
        GitReadConsistencyDto, GitReadResultDto,
    };
    use tokio::sync::mpsc;

    use crate::app::state::git_panel::{
        GitPanelView, PendingCommitAction, PendingCommitMessage, GIT_COMMIT_DEBOUNCE,
    };
    use crate::app::state::project_tabs::{ProjectTabId, ProjectTabState};

    struct GitClient {
        requests: Mutex<Vec<CoreRequest>>,
        replies: Mutex<VecDeque<CoreResponse>>,
    }

    impl GitClient {
        fn new(replies: Vec<CoreResponse>) -> Self {
            Self {
                requests: Mutex::new(Vec::new()),
                replies: Mutex::new(VecDeque::from(replies)),
            }
        }

        fn take_requests(&self) -> Vec<CoreRequest> {
            std::mem::take(&mut *self.requests.lock().expect("requests lock"))
        }
    }

    #[async_trait::async_trait]
    impl codegg::core::CoreClient for GitClient {
        async fn request(
            &self,
            request: RequestEnvelope<CoreRequest>,
        ) -> Result<CoreResponse, codegg::error::AppError> {
            self.requests
                .lock()
                .expect("requests lock")
                .push(request.payload);
            Ok(self
                .replies
                .lock()
                .expect("replies lock")
                .pop_front()
                .unwrap_or(CoreResponse::Ack))
        }

        fn subscribe(&self) -> mpsc::Receiver<EventEnvelope<CoreEvent>> {
            let (_tx, rx) = mpsc::channel(1);
            rx
        }
    }

    fn row(path: &str, staged: bool) -> GitChangeRowDto {
        GitChangeRowDto {
            path: path.to_string(),
            old_path: None,
            kind: GitChangeKindDto::Modified,
            staged,
            unstaged: !staged,
            conflicted: false,
        }
    }

    fn changes(tracked: Vec<GitChangeRowDto>, untracked: Vec<GitChangeRowDto>) -> GitChangesDto {
        GitChangesDto {
            branch: Some("main".to_string()),
            head: Some("abc1234".to_string()),
            detached: false,
            upstream: None,
            ahead: None,
            behind: None,
            tracked,
            untracked,
            staged_count: 0,
            unstaged_count: 0,
            untracked_count: 0,
            conflicted_count: 0,
            total_files: 0,
            truncated: false,
            consistency: GitReadConsistencyDto::LiveMutable,
        }
    }

    fn history(subject: &str) -> GitHistoryDto {
        GitHistoryDto {
            commits: vec![GitCommitDto {
                oid: "abcdef1234567890".to_string(),
                short_oid: "abcdef1".to_string(),
                parents: Vec::new(),
                author_name: "A".to_string(),
                author_email: "a@example.com".to_string(),
                author_time: 1,
                committer_name: "A".to_string(),
                committer_email: "a@example.com".to_string(),
                committer_time: 1,
                subject: subject.to_string(),
                body: String::new(),
                decorations: None,
            }],
            total: 1,
            truncated: false,
            consistency: GitReadConsistencyDto::LiveMutable,
        }
    }

    fn snapshot(text: &str) -> CoreResponse {
        CoreResponse::DocumentSnapshot {
            snapshot: codegg_protocol::document::DocumentSnapshotDto {
                document_id: "doc-commit".into(),
                project_id: "project-test".into(),
                workspace_id: "workspace-test".into(),
                relative_path: COMMIT_MESSAGE_VIRTUAL_PATH.into(),
                revision: 1,
                text: text.to_string(),
                dirty: false,
                conflicted: false,
                writer: true,
                disk_base_digest: "digest".into(),
                scope: DocumentScope::CommitMessage,
            },
            writer_lease: Some("lease-1".to_string()),
            lsp_degraded: false,
            lsp_sync: codegg::protocol::core::DocumentLspSync::Synced,
        }
    }

    fn app_with_git(
        root: &std::path::Path,
        replies: Vec<CoreResponse>,
    ) -> (App, Arc<GitClient>, mpsc::Receiver<TuiCommand>) {
        let mut app = App::new_for_testing(root.display().to_string());
        // Open before installing the channel so the opening refresh does
        // not consume a scripted reply.
        app.open_git_dialog();
        let mut tab = ProjectTabState::empty(ProjectTabId::new(), "project".into());
        tab.project_id = Some("project-test".into());
        tab.workspace_id = Some("workspace-test".into());
        tab.workspace_root = Some(root.to_path_buf());
        app.project_tabs.add_and_activate(tab);
        // The panel already saw this workspace when it first opened; a key
        // change would reset the view and clear the notice.
        app.git_panel_state
            .sync_key(("project-test".to_string(), "workspace-test".to_string()));
        let client = Arc::new(GitClient::new(replies));
        app.set_core_client(client.clone());
        let (tx, rx) = mpsc::channel(64);
        app.tui_cmd_tx = Some(tx);
        (app, client, rx)
    }

    async fn next_command(rx: &mut mpsc::Receiver<TuiCommand>) -> TuiCommand {
        tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
            .await
            .expect("command completes")
            .expect("channel remains open")
    }

    #[tokio::test(flavor = "current_thread")]
    async fn refresh_emits_a_changes_read_and_a_stale_completion_is_dropped() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) = app_with_git(
            root.path(),
            vec![CoreResponse::GitRead {
                result: GitReadResultDto::Changes(changes(vec![row("src/lib.rs", false)], vec![])),
            }],
        );
        assert!(refresh(&mut app));
        assert!(!refresh(&mut app), "an in-flight changes read coalesces");
        let command = next_command(&mut rx).await;
        let requests = client.take_requests();
        let CoreRequest::GitRead { request } = &requests[0] else {
            panic!("expected a Git read request");
        };
        assert_eq!(request.operation, GitReadOperationDto::Changes);
        assert_eq!(request.max_rows, Some(GIT_PANEL_MAX_ROWS));
        assert_eq!(request.workspace_id.as_deref(), Some("workspace-test"));
        let TuiCommand::GitChangesLoaded {
            generation,
            project_id,
            workspace_id,
            result,
            error,
        } = command
        else {
            panic!("expected a changes completion");
        };
        assert!(error.is_none());
        apply_changes_loaded(
            &mut app,
            generation,
            project_id.clone(),
            workspace_id.clone(),
            result,
            error,
        );
        assert!(app.git_panel_state.changes_loaded());
        assert_eq!(
            app.git_panel_state.changes().expect("loaded").tracked[0].path,
            "src/lib.rs"
        );
        assert!(
            !apply_changes_loaded_is_accepted(&mut app, generation, project_id, workspace_id),
            "a duplicate completion for the same generation is ignored"
        );
    }

    fn apply_changes_loaded_is_accepted(
        app: &mut App,
        generation: u64,
        project_id: String,
        workspace_id: String,
    ) -> bool {
        let before = app.git_panel_state.changes_revision();
        apply_changes_loaded(
            app,
            generation,
            project_id,
            workspace_id,
            Some(changes(vec![row("stale.rs", false)], vec![])),
            None,
        );
        app.git_panel_state.changes_revision() != before
    }

    #[tokio::test(flavor = "current_thread")]
    async fn tick_requires_an_open_surface_and_throttles_between_refreshes() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) = app_with_git(root.path(), vec![]);
        assert!(surface_open(&app));
        assert!(tick_interval(&app).is_some());
        app.close_dialog();
        assert!(!surface_open(&app));
        assert!(tick_interval(&app).is_none());
        assert!(!service_refresh(&mut app, Instant::now()));

        app.open_git_dialog();
        // Opening the box already started one changes read; let it land.
        let command = next_command(&mut rx).await;
        let TuiCommand::GitChangesLoaded {
            generation,
            project_id,
            workspace_id,
            result,
            error,
        } = command
        else {
            panic!("expected a changes completion");
        };
        apply_changes_loaded(
            &mut app,
            generation,
            project_id,
            workspace_id,
            result,
            error,
        );
        let now = Instant::now();
        assert!(
            !service_refresh(&mut app, now),
            "a fresh refresh is not duplicated"
        );
        assert_eq!(client.take_requests().len(), 1);
        assert!(service_refresh(
            &mut app,
            now + crate::app::state::git_panel::GIT_PANEL_REFRESH_INTERVAL
                + std::time::Duration::from_millis(1)
        ));
        let _ = next_command(&mut rx).await;
        assert_eq!(client.take_requests().len(), 1);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn toggle_stage_emits_git_stage_and_refreshes_after_completion() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) = app_with_git(
            root.path(),
            vec![
                CoreResponse::GitStage {
                    result: GitStageResultDto {
                        project_id: "project-test".into(),
                        workspace_id: "workspace-test".into(),
                        paths: vec!["src/lib.rs".into()],
                        staged: true,
                        outcome: "staged".into(),
                    },
                },
                CoreResponse::GitRead {
                    result: GitReadResultDto::Changes(changes(
                        vec![row("src/lib.rs", true)],
                        vec![],
                    )),
                },
            ],
        );
        toggle_stage(&mut app, vec!["src/lib.rs".to_string()], true);
        assert!(app.git_panel_state.is_pending_stage("src/lib.rs"));
        let command = next_command(&mut rx).await;
        let requests = client.take_requests();
        let CoreRequest::GitStage { request } = &requests[0] else {
            panic!("expected a Git stage request");
        };
        assert_eq!(request.paths, vec!["src/lib.rs".to_string()]);
        assert!(request.stage);
        assert_eq!(request.project_id, "project-test");
        assert_eq!(request.workspace_id, "workspace-test");
        let TuiCommand::GitStageFinished {
            request_id,
            paths,
            result,
            error,
        } = command
        else {
            panic!("expected a stage completion");
        };
        apply_stage_finished(&mut app, request_id, paths, result, error);
        assert_eq!(
            app.git_panel_state.notice(),
            Some("Git index updated: staged")
        );
        let command = next_command(&mut rx).await;
        let TuiCommand::GitChangesLoaded {
            generation,
            project_id,
            workspace_id,
            result,
            error,
        } = command
        else {
            panic!("expected a post-stage refresh");
        };
        apply_changes_loaded(
            &mut app,
            generation,
            project_id,
            workspace_id,
            result,
            error,
        );
        assert_eq!(
            app.git_panel_state.checked_paths(),
            vec!["src/lib.rs".to_string()]
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn commit_sends_the_buffer_and_checked_paths_and_reports_a_refusal() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) = app_with_git(
            root.path(),
            vec![
                CoreResponse::GitCommit {
                    result: GitCommitResultDto {
                        project_id: "project-test".into(),
                        workspace_id: "workspace-test".into(),
                        oid: Some("abcdef1234567890".into()),
                        amended: false,
                        outcome: "committed".into(),
                    },
                },
                CoreResponse::GitRead {
                    result: GitReadResultDto::Changes(changes(
                        vec![row("src/lib.rs", true)],
                        vec![],
                    )),
                },
                CoreResponse::Error {
                    code: "git_commit_invalid_message".into(),
                    message: "commit message is empty".into(),
                },
            ],
        );
        let now = Instant::now();
        let key = ("project-test".to_string(), "workspace-test".to_string());
        let first = app
            .git_panel_state
            .begin_changes_request(key.clone(), now)
            .expect("changes request");
        app.git_panel_state.apply_changes(
            first,
            &key,
            Some(changes(vec![row("src/lib.rs", true)], vec![])),
            None,
            now,
        );
        app.git_panel_state
            .set_pending_commit_action(PendingCommitAction::Activate(PendingCommitMessage {
                message: "Add the Git panel".to_string(),
                model: "model-a".to_string(),
                reasoning: None,
            }));
        confirm_commit(&mut app);
        let command = next_command(&mut rx).await;
        let requests = client.take_requests();
        let request = requests
            .iter()
            .find_map(|request| match request {
                CoreRequest::GitCommit { request } => Some(request),
                _ => None,
            })
            .expect("expected a Git commit request");
        assert_eq!(request.message, "Add the Git panel");
        assert_eq!(request.paths, Some(vec!["src/lib.rs".to_string()]));
        assert!(!request.amend);
        assert!(!request.allow_empty);
        let TuiCommand::GitCommitFinished {
            request_id,
            result,
            error,
        } = command
        else {
            panic!("expected a commit completion");
        };
        apply_commit_finished(&mut app, request_id, result, error);
        assert!(
            app.git_panel_state
                .notice()
                .is_some_and(|notice| notice.starts_with("Committed committed abcdef1")),
            "commit notice names the outcome and short oid: {:?}",
            app.git_panel_state.notice()
        );
        assert!(!app.git_panel_state.commit_in_flight());

        app.git_panel_state
            .set_pending_commit_action(PendingCommitAction::Activate(PendingCommitMessage {
                message: String::new(),
                model: "model-a".to_string(),
                reasoning: None,
            }));
        confirm_commit(&mut app);
        let command = loop {
            let command = next_command(&mut rx).await;
            if matches!(command, TuiCommand::GitCommitFinished { .. }) {
                break command;
            }
        };
        let requests = client.take_requests();
        let request = requests
            .iter()
            .find_map(|request| match request {
                CoreRequest::GitCommit { request } => Some(request),
                _ => None,
            })
            .expect("expected the second Git commit request");
        assert_eq!(request.message, "");
        let TuiCommand::GitCommitFinished {
            request_id,
            result,
            error,
        } = command
        else {
            unreachable!();
        };
        apply_commit_finished(&mut app, request_id, result, error);
        assert!(
            app.git_panel_state
                .notice()
                .is_some_and(|notice| notice.contains("git_commit_invalid_message")),
            "the daemon refusal is shown typed and the panel stays usable"
        );
        assert!(!app.git_panel_state.commit_in_flight());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn generation_request_carries_the_panel_model_and_opens_the_commit_document() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) = app_with_git(
            root.path(),
            vec![
                CoreResponse::GitCommitMessageGenerated {
                    outcome: GitCommitMessageOutcome::Generated {
                        text: "Add the Git panel".to_string(),
                        model: "panel-model".to_string(),
                        reasoning: Some("high".to_string()),
                    },
                },
                snapshot("Add the Git panel"),
            ],
        );
        app.agent_state.current_model = "session-model".to_string();
        app.ui_state.reasoning_mode = ReasoningMode::Effort("low".to_string());
        let now = Instant::now();
        let key = ("project-test".to_string(), "workspace-test".to_string());
        let first = app
            .git_panel_state
            .begin_changes_request(key.clone(), now)
            .expect("first changes request");
        app.git_panel_state.apply_changes(
            first,
            &key,
            Some(changes(vec![row("src/lib.rs", true)], vec![])),
            None,
            now,
        );
        let second = app
            .git_panel_state
            .begin_changes_request(key.clone(), now)
            .expect("second changes request");
        app.git_panel_state.apply_changes(
            second,
            &key,
            Some(changes(
                vec![row("src/lib.rs", true), row("src/main.rs", true)],
                vec![],
            )),
            None,
            now,
        );
        app.git_panel_state.set_commit_model(
            "panel-model".to_string(),
            Some(ReasoningMode::Effort("high".to_string())),
        );
        let generation = app
            .git_panel_state
            .begin_generate(Instant::now() + GIT_COMMIT_DEBOUNCE)
            .expect("generation starts");
        assert!(spawn_generation(&mut app, generation));
        let command = next_command(&mut rx).await;
        let requests = client.take_requests();
        let CoreRequest::GitCommitMessageGenerate { request } = &requests[0] else {
            panic!("expected a commit message generate request");
        };
        assert_eq!(request.model.as_deref(), Some("panel-model"));
        assert_eq!(
            request.reasoning,
            Some(codegg::protocol::core::ReasoningOverride::Effort {
                level: "high".to_string(),
            })
        );
        assert_eq!(request.fallback_model.as_deref(), Some("session-model"));
        assert_eq!(
            request.fallback_reasoning,
            Some(codegg::protocol::core::ReasoningOverride::Effort {
                level: "low".to_string(),
            })
        );
        let TuiCommand::GitCommitMessageGenerated {
            generation,
            outcome,
            error,
        } = command
        else {
            panic!("expected a generation completion");
        };
        apply_generated(&mut app, generation, outcome, error);
        assert_eq!(
            app.git_panel_state
                .pending_generated()
                .expect("candidate")
                .message,
            "Add the Git panel"
        );
        assert!(
            app.git_panel_state.has_retained_commit_editor() || commit_editor_state(&app).is_some()
        );
        let display = compute_display(&app);
        assert!(display.pending_candidate);
        assert_eq!(display.candidate_summary, "Add the Git panel");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn push_choice_sets_flags_and_pull_request_names_the_missing_automation() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) = app_with_git(
            root.path(),
            vec![
                CoreResponse::GitPush {
                    result: GitPushResultDto {
                        project_id: "project-test".into(),
                        workspace_id: "workspace-test".into(),
                        remote: Some("origin".into()),
                        branch: Some("main".into()),
                        set_upstream: false,
                        tags: false,
                        force_with_lease: true,
                        outcome: "pushed".into(),
                    },
                },
                CoreResponse::GitRead {
                    result: GitReadResultDto::Changes(changes(vec![], vec![])),
                },
                CoreResponse::GitPush {
                    result: GitPushResultDto {
                        project_id: "project-test".into(),
                        workspace_id: "workspace-test".into(),
                        remote: Some("origin".into()),
                        branch: Some("main".into()),
                        set_upstream: true,
                        tags: false,
                        force_with_lease: false,
                        outcome: "pushed".into(),
                    },
                },
            ],
        );
        execute_push(&mut app, GitPushChoice::ForceWithLease);
        assert!(app.git_panel_state.push_in_flight());
        let command = next_command(&mut rx).await;
        let requests = client.take_requests();
        let request = requests
            .iter()
            .find_map(|request| match request {
                CoreRequest::GitPush { request } => Some(request),
                _ => None,
            })
            .expect("expected a Git push request");
        assert!(request.force_with_lease);
        assert!(!request.set_upstream);
        assert!(!request.tags);
        let TuiCommand::GitPushFinished {
            request_id,
            choice,
            result,
            error,
        } = command
        else {
            panic!("expected a push completion");
        };
        assert_eq!(choice, GitPushChoice::ForceWithLease);
        apply_push_finished(&mut app, request_id, choice, result, error);
        assert_eq!(app.git_panel_state.notice(), Some("Push complete: pushed"));
        assert!(!app.git_panel_state.push_in_flight());

        execute_push(&mut app, GitPushChoice::PullRequest);
        let command = loop {
            let command = next_command(&mut rx).await;
            if matches!(command, TuiCommand::GitPushFinished { .. }) {
                break command;
            }
        };
        let requests = client.take_requests();
        let request = requests
            .iter()
            .find_map(|request| match request {
                CoreRequest::GitPush { request } => Some(request),
                _ => None,
            })
            .expect("expected the second Git push request");
        assert!(request.set_upstream);
        assert!(!request.force_with_lease);
        let TuiCommand::GitPushFinished {
            request_id,
            choice,
            result,
            error,
        } = command
        else {
            panic!("expected the second push completion");
        };
        apply_push_finished(&mut app, request_id, choice, result, error);
        assert!(
            app.git_panel_state
                .notice()
                .is_some_and(|notice| notice.contains("PR automation is not available")),
            "pull request choice names the automation gap: {:?}",
            app.git_panel_state.notice()
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn history_refresh_emits_a_history_read_and_applies_the_rows() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) = app_with_git(
            root.path(),
            vec![CoreResponse::GitRead {
                result: GitReadResultDto::History(history("first commit")),
            }],
        );
        assert!(refresh_history(&mut app));
        let command = next_command(&mut rx).await;
        let requests = client.take_requests();
        let CoreRequest::GitRead { request } = &requests[0] else {
            panic!("expected a Git history read");
        };
        assert_eq!(request.operation, GitReadOperationDto::History);
        assert_eq!(request.max_rows, Some(GIT_PANEL_HISTORY_ROWS));
        let TuiCommand::GitHistoryLoaded {
            generation,
            project_id,
            workspace_id,
            result,
            error,
        } = command
        else {
            panic!("expected a history completion");
        };
        apply_history_loaded(
            &mut app,
            generation,
            project_id,
            workspace_id,
            result,
            error,
        );
        assert_eq!(
            app.git_panel_state.history().expect("loaded").commits[0].subject,
            "first commit"
        );
        assert!(app.git_panel_state.history_loaded());
    }

    #[test]
    fn commit_model_choice_stays_in_the_panel_and_shows_in_the_footer() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, _client, _rx) = app_with_git(root.path(), vec![]);
        app.agent_state.current_model = "session-model".to_string();
        app.ui_state.reasoning_mode = ReasoningMode::Effort("low".to_string());
        set_commit_model(
            &mut app,
            "panel-model".to_string(),
            Some(ReasoningMode::Effort("high".to_string())),
        );
        assert_eq!(app.agent_state.current_model, "session-model");
        assert_eq!(
            app.ui_state.reasoning_mode,
            ReasoningMode::Effort("low".to_string())
        );
        assert_eq!(app.git_panel_state.commit_model(), Some("panel-model"));
        let display = compute_display(&app);
        assert_eq!(display.model, "panel-model");
        assert_eq!(display.reasoning, "high");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn view_switch_requests_the_matching_read() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) = app_with_git(root.path(), vec![]);
        set_view(&mut app, GitPanelView::History);
        assert_eq!(app.git_panel_state.view(), GitPanelView::History);
        let _ = next_command(&mut rx).await;
        let requests = client.take_requests();
        assert!(matches!(
            &requests[0],
            CoreRequest::GitRead { request } if request.operation == GitReadOperationDto::History
        ));
    }

    #[test]
    fn git_forms_open_the_panel_and_choose_their_views() {
        let mut app = App::new_for_testing("/tmp".to_string());
        dispatch_git(&mut app, "");
        assert_eq!(app.ui_state.dialog, Dialog::Git);
        assert_eq!(app.git_panel_state.view(), GitPanelView::Changes);

        let mut app = App::new_for_testing("/tmp".to_string());
        dispatch_git(&mut app, "history");
        assert_eq!(app.ui_state.dialog, Dialog::Git);
        assert_eq!(app.git_panel_state.view(), GitPanelView::History);
    }

    #[test]
    fn commit_and_push_request_the_panels_own_overlays() {
        let mut app = App::new_for_testing("/tmp".to_string());
        dispatch_git(&mut app, "commit");
        assert_eq!(app.ui_state.dialog, Dialog::Git);
        assert_eq!(
            app.git_panel_state.take_overlay_request(),
            Some(GitPanelOverlay::CommitPreview)
        );
        assert_eq!(app.git_panel_state.view(), GitPanelView::Changes);

        let mut app = App::new_for_testing("/tmp".to_string());
        dispatch_git(&mut app, "push");
        assert_eq!(app.ui_state.dialog, Dialog::Git);
        assert_eq!(
            app.git_panel_state.take_overlay_request(),
            Some(GitPanelOverlay::PushOptions)
        );
    }

    #[test]
    fn stage_without_a_path_reports_the_usage_in_the_panel() {
        let mut app = App::new_for_testing("/tmp".to_string());
        dispatch_git(&mut app, "stage");
        assert_eq!(app.ui_state.dialog, Dialog::Git);
        assert!(
            app.git_panel_state
                .notice()
                .is_some_and(|notice| notice.contains("/git stage <path>")),
            "the panel must say what the form requires"
        );
    }
}
