//! The Git panel diff viewer command path.
//!
//! Working-tree files open in the editor route and ask the daemon for the
//! baseline bytes, rendering them read-only beside the live editable
//! document. Aggregate and historical diffs are read-only and dock into the
//! hosted Diff panel.

use codegg::protocol::core::{CoreRequest, CoreResponse};
use codegg::protocol::document::DocumentScope;
use codegg::protocol::git::{GitDiffRequestDto, GitDiffResultDto};

use crate::app::state::diff_view::DiffRequestKind;
use crate::app::state::editor::EditorNotice;
use crate::app::{App, Dialog, TuiCommand};
use crate::async_cmd::spawn_registered_tui_task;
use crate::panels::{PanelPlacement, SidePanelId};
use crate::task_lifecycle::TuiTaskKind;

/// Open the diff for a selected working-tree file, all changes, or a commit.
pub(crate) fn open_diff(app: &mut App, path: Option<String>, commit: Option<String>) {
    match (path, commit) {
        (Some(path), None) => open_working_file(app, path),
        (None, None) => open_browser(app, None, None, DiffRequestKind::Aggregate),
        (None, Some(oid)) => open_browser(
            app,
            None,
            Some(oid.clone()),
            DiffRequestKind::Commit { oid },
        ),
        (Some(path), Some(oid)) => open_commit_file(app, path, oid),
    }
}

fn open_commit_file(app: &mut App, raw_path: String, oid: String) {
    let path = match crate::commands::editor::normalize_relative_path(&raw_path) {
        Ok(path) => path,
        Err(error) => {
            app.git_panel_state
                .set_notice(format!("Git diff unavailable: {error}"));
            return;
        }
    };
    open_browser(
        app,
        Some(path.clone()),
        Some(oid.clone()),
        DiffRequestKind::CommitFile { oid, path },
    );
}

fn open_working_file(app: &mut App, raw_path: String) {
    let path = match crate::commands::editor::normalize_relative_path(&raw_path) {
        Ok(path) => path,
        Err(error) => {
            app.git_panel_state
                .set_notice(format!("Git diff unavailable: {error}"));
            return;
        }
    };
    let Some((project_id, workspace_id, session_id)) = crate::commands::git_panel::scope_key(app)
    else {
        app.git_panel_state
            .set_notice("Git diff needs an active project and checkout");
        return;
    };
    if app.ui_state.dialog == Dialog::Git {
        app.close_dialog();
    }
    app.panel_host.clear_hosted_panel(SidePanelId::Diff);
    crate::commands::editor::open_editor_in(app, &path, DocumentScope::Workspace);
    let open = app.editor_state.is_open()
        && app.editor_state.path.as_deref() == Some(path.as_str())
        && app.editor_state.scope == DocumentScope::Workspace;
    if !open {
        app.git_panel_state
            .set_notice("Git diff unavailable: the document did not open");
        return;
    }
    let Some(core_client) = app.core_client.clone() else {
        app.git_panel_state
            .set_notice("Git diff unavailable: daemon unavailable — check /doctor");
        return;
    };
    let Some(tx) = app.tui_cmd_tx.clone() else {
        app.git_panel_state
            .set_notice("Git diff unavailable: TUI command channel unavailable");
        return;
    };
    let editor_generation = app.editor_state.generation;
    let request_id = app.diff_view_state.begin_working_file_request(
        path.clone(),
        DocumentScope::Workspace,
        editor_generation,
        true,
    );
    let request = codegg::core::new_request(
        format!("git-diff-{request_id}"),
        CoreRequest::GitDiff {
            request: GitDiffRequestDto {
                project_id,
                workspace_id,
                session_id,
                path: Some(path),
                commit: None,
                staged: false,
            },
        },
    );
    let task_id = spawn_registered_tui_task(
        Some(tx),
        &mut app.task_registry,
        TuiTaskKind::Command,
        "git_diff_working_file",
        async move {
            let (response, error) = match core_client.request(request).await {
                Ok(response) => (Some(response), None),
                Err(error) => (None, Some(error.to_string())),
            };
            Some(TuiCommand::GitDiffFinished {
                request_id,
                response,
                error,
            })
        },
    );
    if task_id.is_none() {
        app.diff_view_state
            .fail_request(request_id, "TUI command channel unavailable".to_string());
        app.git_panel_state
            .set_notice("Git diff unavailable: TUI command channel unavailable");
    }
}

fn open_browser(
    app: &mut App,
    path: Option<String>,
    commit: Option<String>,
    kind: DiffRequestKind,
) {
    let Some((project_id, workspace_id, session_id)) = crate::commands::git_panel::scope_key(app)
    else {
        app.git_panel_state
            .set_notice("Git diff needs an active project and checkout");
        return;
    };
    if app.ui_state.dialog == Dialog::Git {
        app.close_dialog();
    }
    let Some(core_client) = app.core_client.clone() else {
        app.git_panel_state
            .set_notice("Git diff unavailable: daemon unavailable — check /doctor");
        return;
    };
    let Some(tx) = app.tui_cmd_tx.clone() else {
        app.git_panel_state
            .set_notice("Git diff unavailable: TUI command channel unavailable");
        return;
    };
    let request_id = app.diff_view_state.begin_browser_request(kind);
    let request = codegg::core::new_request(
        format!("git-diff-{request_id}"),
        CoreRequest::GitDiff {
            request: GitDiffRequestDto {
                project_id,
                workspace_id,
                session_id,
                path,
                commit,
                staged: false,
            },
        },
    );
    let task_id = spawn_registered_tui_task(
        Some(tx),
        &mut app.task_registry,
        TuiTaskKind::Command,
        "git_diff_browser",
        async move {
            let (response, error) = match core_client.request(request).await {
                Ok(response) => (Some(response), None),
                Err(error) => (None, Some(error.to_string())),
            };
            Some(TuiCommand::GitDiffFinished {
                request_id,
                response,
                error,
            })
        },
    );
    if task_id.is_none() {
        app.diff_view_state
            .fail_request(request_id, "TUI command channel unavailable".to_string());
        app.git_panel_state
            .set_notice("Git diff unavailable: TUI command channel unavailable");
    }
}

/// Apply one daemon diff completion, fencing stale answers.
pub(crate) fn apply_diff_finished(
    app: &mut App,
    request_id: u64,
    response: Option<CoreResponse>,
    error: Option<String>,
) {
    let Some(kind) = app.diff_view_state.take_request(request_id) else {
        return;
    };
    let outcome = match (response, error) {
        (_, Some(error)) => Err(error),
        (Some(CoreResponse::GitDiff { result }), None) => Ok(result),
        (Some(CoreResponse::Error { code, message }), None) => Err(
            crate::commands::git_panel::format_git_error(&code, &message),
        ),
        (None, None) => Err("the diff request returned no answer".to_string()),
        (Some(_), None) => Err("the diff returned an unexpected response".to_string()),
    };
    match kind {
        DiffRequestKind::WorkingFile {
            path,
            scope,
            editor_generation,
        } => apply_editable_finished(app, request_id, &path, scope, editor_generation, outcome),
        other => apply_browser_finished(app, other.title(), outcome),
    }
}

fn apply_editable_finished(
    app: &mut App,
    request_id: u64,
    path: &str,
    scope: DocumentScope,
    editor_generation: u64,
    outcome: Result<GitDiffResultDto, String>,
) {
    let fenced = {
        let editor = &app.editor_state;
        let split_bound = app.diff_view_state.editable.as_ref().is_some_and(|split| {
            split.pending_request == Some(request_id)
                && split.path == path
                && split.scope == scope
                && split.editor_generation == editor_generation
        });
        split_bound
            && editor.is_open()
            && editor.path.as_deref() == Some(path)
            && editor.scope == scope
            && editor.generation == editor_generation
    };
    if !fenced {
        app.diff_view_state.close_editable();
        return;
    }
    match outcome {
        Ok(result) => {
            if let Some(split) = app.diff_view_state.editable.as_mut() {
                split.apply_result(&result);
            }
            if matches!(
                &app.editor_state.notice,
                Some(EditorNotice::Note(text)) if text.starts_with("Git diff failed: ")
            ) {
                app.editor_state.clear_notice();
            }
        }
        Err(message) => {
            if let Some(split) = app.diff_view_state.editable.as_mut() {
                split.pending_request = None;
                split.error = Some(message.clone());
            }
            let text = format!("Git diff failed: {message}");
            app.editor_state
                .set_notice(EditorNotice::Note(text.clone()));
            app.messages_state.toasts.warning(&text);
            app.git_panel_state.set_notice(text);
        }
    }
}

fn apply_browser_finished(app: &mut App, title: String, outcome: Result<GitDiffResultDto, String>) {
    use crate::components::dialogs::diff::DiffBrowserDialog;

    let dialog = match outcome {
        Ok(result) => {
            if result.files.is_empty() && result.old_content == result.new_content {
                let result_title = if result.title.is_empty() {
                    title
                } else {
                    result.title
                };
                DiffBrowserDialog::from_message(result_title, "No changes in this diff.", true)
            } else {
                DiffBrowserDialog::from_result(result, true)
            }
        }
        Err(message) => {
            DiffBrowserDialog::from_message(title, format!("Git diff failed: {message}"), true)
        }
    };
    let placement = git_placement(app);
    app.panel_host.adopt(SidePanelId::Diff, Box::new(dialog));
    app.panel_host.dock(SidePanelId::Diff, placement);
    app.panel_host.set_visible_at(placement, true);
    crate::commands::panels::focus_panel_at(app, placement);
}

fn git_placement(app: &App) -> PanelPlacement {
    PanelPlacement::ALL
        .iter()
        .copied()
        .find(|placement| {
            app.panel_host.panel_at(*placement) == SidePanelId::Git
                && app.panel_host.is_visible_at(*placement)
        })
        .unwrap_or_else(|| app.panel_host.placement())
}

/// Leave the hosted Diff content and return focus to the Git panel.
pub(crate) fn return_to_git_panel(app: &mut App) {
    app.panel_host.clear_hosted_panel(SidePanelId::Diff);
    let placement = git_placement(app);
    app.panel_host.dock(SidePanelId::Git, placement);
    app.panel_host.set_visible_at(placement, true);
    if app.panel_host.hosted_panel_has_content(SidePanelId::Git) == Some(true) {
        crate::commands::panels::focus_panel_at(app, placement);
    } else {
        app.open_git_dialog();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    use codegg::core::CoreClient;
    use codegg::protocol::core::{CoreEvent, EventEnvelope, RequestEnvelope};
    use codegg::protocol::git::GitDiffFileDto;
    use tokio::sync::mpsc;

    use crate::app::state::project_tabs::{ProjectTabId, ProjectTabState};
    use codegg::protocol::document::DocumentSnapshotDto;
    use codegg_client::DocumentState;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    use crate::app::state::editor::{EditorOperation, EditorStatus};
    use crate::components::dialogs::diff::DiffBrowserDialog;
    use crate::components::dialogs::git::GitDialog;
    use crate::input::InputMode;
    use crate::route::Route;

    const WORKING_PATCH: &str = "@@ -1,2 +1,2 @@\n one\n-two\n+TWO\n";

    struct DiffClient {
        requests: Mutex<Vec<CoreRequest>>,
        replies: Mutex<VecDeque<Result<CoreResponse, String>>>,
    }

    impl DiffClient {
        fn new(replies: Vec<Result<CoreResponse, String>>) -> Arc<Self> {
            Arc::new(Self {
                requests: Mutex::new(Vec::new()),
                replies: Mutex::new(VecDeque::from(replies)),
            })
        }

        fn take_requests(&self) -> Vec<CoreRequest> {
            std::mem::take(&mut *self.requests.lock().expect("requests lock"))
        }
    }

    #[async_trait::async_trait]
    impl CoreClient for DiffClient {
        async fn request(
            &self,
            request: RequestEnvelope<CoreRequest>,
        ) -> Result<CoreResponse, codegg::error::AppError> {
            let payload = request.payload.clone();
            self.requests.lock().expect("requests lock").push(payload);
            match self
                .replies
                .lock()
                .expect("replies lock")
                .pop_front()
                .expect("scripted reply")
            {
                Ok(response) => Ok(response),
                Err(error) => Err(codegg::error::AppError::Other(anyhow::anyhow!(error))),
            }
        }

        fn subscribe(&self) -> mpsc::Receiver<EventEnvelope<CoreEvent>> {
            let (_tx, rx) = mpsc::channel(1);
            rx
        }
    }

    fn snapshot(path: &str, text: &str, revision: u64) -> CoreResponse {
        CoreResponse::DocumentSnapshot {
            snapshot: codegg::protocol::document::DocumentSnapshotDto {
                document_id: "doc-1".into(),
                project_id: "project-test".into(),
                workspace_id: "workspace-test".into(),
                relative_path: path.into(),
                revision,
                text: text.to_string(),
                dirty: false,
                conflicted: false,
                writer: true,
                disk_base_digest: "digest".into(),
                scope: DocumentScope::Workspace,
            },
            writer_lease: Some("lease-1".into()),
            lsp_degraded: false,
            lsp_sync: codegg::protocol::core::DocumentLspSync::Synced,
        }
    }

    fn diff_result(old: &str, new: &str, title: &str) -> CoreResponse {
        CoreResponse::GitDiff {
            result: GitDiffResultDto {
                project_id: "project-test".into(),
                workspace_id: "workspace-test".into(),
                path: None,
                old_content: old.to_string(),
                new_content: new.to_string(),
                title: title.to_string(),
                files: Vec::new(),
                truncated: false,
            },
        }
    }

    fn app_with_diff(
        replies: Vec<Result<CoreResponse, String>>,
    ) -> (App, Arc<DiffClient>, mpsc::Receiver<TuiCommand>) {
        let root = tempfile::tempdir().expect("tempdir");
        let mut app = App::new_for_testing(root.path().display().to_string());
        let mut tab = ProjectTabState::empty(ProjectTabId::new(), "project".into());
        tab.project_id = Some("project-test".into());
        tab.workspace_id = Some("workspace-test".into());
        tab.workspace_root = Some(root.path().to_path_buf());
        app.project_tabs.add_and_activate(tab);
        let client = DiffClient::new(replies);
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

    async fn pump(mut app: &mut App, rx: &mut mpsc::Receiver<TuiCommand>) {
        loop {
            let command = next_command(rx).await;
            match command {
                TuiCommand::EditorOpened { .. } => continue,
                TuiCommand::GitDiffFinished {
                    request_id,
                    response,
                    error,
                } => {
                    apply_diff_finished(&mut app, request_id, response, error);
                    return;
                }
                other => panic!("unexpected command: {other:?}"),
            }
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn opening_a_working_file_asks_the_daemon_for_old_and_new_bytes() {
        let (mut app, client, mut rx) = app_with_diff(vec![
            Ok(snapshot("src/lib.rs", "one\nTWO\n", 2)),
            Ok(diff_result("one\ntwo\n", "one\nTWO\n", "Diff: src/lib.rs")),
        ]);
        open_diff(&mut app, Some("src/lib.rs".into()), None);
        pump(&mut app, &mut rx).await;

        let requests = client.take_requests();
        assert!(
            matches!(requests.first(), Some(CoreRequest::DocumentOpen { relative_path, .. }) if relative_path == "src/lib.rs"),
            "the editor opened the working-tree document: {requests:?}"
        );
        let Some(CoreRequest::GitDiff { request }) = requests.last() else {
            panic!("expected a Git diff request");
        };
        assert_eq!(request.path.as_deref(), Some("src/lib.rs"));
        assert_eq!(request.commit, None);
        assert!(!request.staged);
        let split = app.diff_view_state.editable.as_ref().expect("split");
        assert!(split.loaded, "the baseline landed");
        assert_eq!(split.baseline, "one\ntwo\n");
        assert_eq!(
            split.old_changed,
            vec![codegg::protocol::git::GitLineRangeDto { start: 2, end: 2 }]
        );
        assert_eq!(
            split.new_changed,
            vec![codegg::protocol::git::GitLineRangeDto { start: 2, end: 2 }]
        );
        assert!(app.diff_view_state.editable_split_active(&app.editor_state));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_stale_working_file_completion_is_dropped_by_request_id() {
        let (mut app, _client, _rx) = app_with_diff(vec![]);
        let first = app.diff_view_state.begin_working_file_request(
            "src/lib.rs".into(),
            DocumentScope::Workspace,
            9,
            true,
        );
        app.diff_view_state.close_editable();
        apply_diff_finished(
            &mut app,
            first,
            Some(diff_result("one\n", "two\n", "Diff: src/lib.rs")),
            None,
        );
        assert!(
            app.diff_view_state.editable.is_none(),
            "stale split stays closed"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_working_file_error_surfaces_in_the_editor_notice() {
        let (mut app, _client, mut rx) = app_with_diff(vec![
            Ok(snapshot("src/lib.rs", "one\n", 1)),
            Ok(CoreResponse::Error {
                code: "git_unavailable".into(),
                message: "no checkout is bound".into(),
            }),
        ]);
        open_diff(&mut app, Some("src/lib.rs".into()), None);
        pump(&mut app, &mut rx).await;
        let split = app.diff_view_state.editable.as_ref().expect("split");
        assert!(!split.loaded);
        assert_eq!(
            split.error.as_deref(),
            Some("no checkout is bound (git_unavailable)")
        );
        assert!(matches!(
            &app.editor_state.notice,
            Some(EditorNotice::Note(text)) if text.contains("Git diff failed")
        ));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn aggregate_diff_adopts_a_read_only_browser_into_the_diff_panel() {
        let (mut app, client, mut rx) = app_with_diff(vec![Ok(CoreResponse::GitDiff {
            result: GitDiffResultDto {
                project_id: "project-test".into(),
                workspace_id: "workspace-test".into(),
                path: None,
                old_content: String::new(),
                new_content: String::new(),
                title: "Repository Diff".into(),
                files: vec![GitDiffFileDto {
                    path: "src/lib.rs".into(),
                    patch: WORKING_PATCH.to_string(),
                    binary: false,
                    truncated: false,
                }],
                truncated: false,
            },
        })]);
        open_diff(&mut app, None, None);
        pump(&mut app, &mut rx).await;

        let requests = client.take_requests();
        let Some(CoreRequest::GitDiff { request }) = requests.last() else {
            panic!("expected a Git diff request");
        };
        assert_eq!(request.path, None);
        assert_eq!(request.commit, None);
        assert_eq!(
            app.panel_host.hosted_panel_has_content(SidePanelId::Diff),
            Some(true)
        );
        let (len, title) = app
            .panel_host
            .with_hosted_mut::<DiffBrowserDialog, _>(SidePanelId::Diff, |dialog| {
                (dialog.len(), dialog.title().to_string())
            })
            .expect("diff browser adopted");
        assert_eq!(len, 1);
        assert_eq!(title, "Repository Diff");
        assert!(
            !app.editor_state.is_open(),
            "an aggregate diff never attaches a document"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_commit_file_diff_uses_a_single_read_only_viewer() {
        let (mut app, client, mut rx) = app_with_diff(vec![Ok(diff_result(
            "one\ntwo\n",
            "one\nTWO\n",
            "Commit abcdef1: src/lib.rs",
        ))]);
        open_diff(
            &mut app,
            Some("src/lib.rs".into()),
            Some("abcdef1234567890".into()),
        );
        pump(&mut app, &mut rx).await;
        let requests = client.take_requests();
        let Some(CoreRequest::GitDiff { request }) = requests.last() else {
            panic!("expected a Git diff request");
        };
        assert_eq!(request.path.as_deref(), Some("src/lib.rs"));
        assert_eq!(request.commit.as_deref(), Some("abcdef1234567890"));
        let (title, message) = app
            .panel_host
            .with_hosted_mut::<DiffBrowserDialog, _>(SidePanelId::Diff, |dialog| {
                (
                    dialog.title().to_string(),
                    dialog.message().map(str::to_string),
                )
            })
            .expect("diff browser adopted");
        assert_eq!(title, "Commit abcdef1: src/lib.rs");
        assert_eq!(message, None);
        assert!(
            !app.editor_state.is_open(),
            "a commit diff never attaches a document"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn returning_to_git_reopens_the_box_when_no_hosted_git_content_exists() {
        let (mut app, _client, mut rx) = app_with_diff(vec![Ok(CoreResponse::GitDiff {
            result: GitDiffResultDto {
                project_id: "project-test".into(),
                workspace_id: "workspace-test".into(),
                path: None,
                old_content: String::new(),
                new_content: String::new(),
                title: "Repository Diff".into(),
                files: Vec::new(),
                truncated: false,
            },
        })]);
        open_diff(&mut app, None, None);
        pump(&mut app, &mut rx).await;
        assert_eq!(
            app.panel_host.hosted_panel_has_content(SidePanelId::Diff),
            Some(true)
        );
        return_to_git_panel(&mut app);
        assert_eq!(
            app.panel_host.hosted_panel_has_content(SidePanelId::Diff),
            Some(false),
            "the hosted diff content is reset"
        );
        assert_eq!(app.ui_state.dialog, Dialog::Git);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn returning_to_git_focuses_a_hosted_git_panel() {
        let (mut app, _client, mut rx) = app_with_diff(vec![Ok(CoreResponse::GitDiff {
            result: GitDiffResultDto {
                project_id: "project-test".into(),
                workspace_id: "workspace-test".into(),
                path: None,
                old_content: String::new(),
                new_content: String::new(),
                title: "Repository Diff".into(),
                files: Vec::new(),
                truncated: false,
            },
        })]);
        app.panel_host
            .adopt(SidePanelId::Git, Box::new(GitDialog::new()));
        app.panel_host.dock(SidePanelId::Git, PanelPlacement::Right);
        app.panel_host.set_visible_at(PanelPlacement::Right, true);
        open_diff(&mut app, None, None);
        pump(&mut app, &mut rx).await;
        return_to_git_panel(&mut app);
        assert_eq!(
            app.panel_host.panel_at(PanelPlacement::Right),
            SidePanelId::Git
        );
        assert!(app.panel_host.is_focused());
        assert!(app.panel_host.is_visible_at(PanelPlacement::Right));
    }

    struct EditableState {
        text: String,
        revision: u64,
        save_count: usize,
        saved_text: Option<String>,
    }

    struct EditableClient {
        state: Mutex<EditableState>,
    }

    impl EditableClient {
        fn new(text: &str) -> Arc<Self> {
            Arc::new(Self {
                state: Mutex::new(EditableState {
                    text: text.to_string(),
                    revision: 1,
                    save_count: 0,
                    saved_text: None,
                }),
            })
        }

        fn text(&self) -> String {
            self.state.lock().expect("state lock").text.clone()
        }

        fn save_count(&self) -> usize {
            self.state.lock().expect("state lock").save_count
        }

        fn saved_text(&self) -> Option<String> {
            self.state.lock().expect("state lock").saved_text.clone()
        }
    }

    #[async_trait::async_trait]
    impl CoreClient for EditableClient {
        async fn request(
            &self,
            request: RequestEnvelope<CoreRequest>,
        ) -> Result<CoreResponse, codegg::error::AppError> {
            match request.payload {
                CoreRequest::DocumentOpen { relative_path, .. } => {
                    let state = self.state.lock().expect("state lock");
                    Ok(CoreResponse::DocumentSnapshot {
                        snapshot: DocumentSnapshotDto {
                            document_id: "doc-1".into(),
                            project_id: "project-test".into(),
                            workspace_id: "workspace-test".into(),
                            relative_path,
                            revision: state.revision,
                            text: state.text.clone(),
                            dirty: false,
                            conflicted: false,
                            writer: true,
                            disk_base_digest: "digest".into(),
                            scope: DocumentScope::Workspace,
                        },
                        writer_lease: Some("lease-1".into()),
                        lsp_degraded: false,
                        lsp_sync: codegg::protocol::core::DocumentLspSync::Synced,
                    })
                }
                CoreRequest::DocumentChange { transaction, .. } => {
                    let mut state = self.state.lock().expect("state lock");
                    for edit in transaction.edits.iter().rev() {
                        state
                            .text
                            .replace_range(edit.range.start..edit.range.end, &edit.insert);
                    }
                    state.revision += 1;
                    Ok(CoreResponse::DocumentChanged {
                        revision: state.revision,
                        lsp_degraded: false,
                    })
                }
                CoreRequest::DocumentSave { .. } => {
                    let mut state = self.state.lock().expect("state lock");
                    state.save_count += 1;
                    state.saved_text = Some(state.text.clone());
                    Ok(CoreResponse::DocumentSaved {
                        revision: state.revision,
                        disk_base_digest: "saved".into(),
                        lsp_degraded: false,
                    })
                }
                CoreRequest::DocumentClose { .. } => Ok(CoreResponse::Ack),
                CoreRequest::GitDiff { request } => Ok(CoreResponse::GitDiff {
                    result: GitDiffResultDto {
                        project_id: "project-test".into(),
                        workspace_id: "workspace-test".into(),
                        path: request.path.clone(),
                        old_content: "one\ntwo\n".into(),
                        new_content: "one\nTWO\n".into(),
                        title: match request.path.as_deref() {
                            Some(path) => format!("Diff: {path}"),
                            None => "Repository Diff".to_string(),
                        },
                        files: Vec::new(),
                        truncated: false,
                    },
                }),
                _ => Ok(CoreResponse::Error {
                    code: "unscripted".into(),
                    message: "unscripted request".into(),
                }),
            }
        }

        fn subscribe(&self) -> mpsc::Receiver<EventEnvelope<CoreEvent>> {
            let (_tx, rx) = mpsc::channel(1);
            rx
        }
    }

    fn app_with_editable_client(
        text: &str,
    ) -> (App, Arc<EditableClient>, mpsc::Receiver<TuiCommand>) {
        let root = tempfile::tempdir().expect("tempdir");
        let mut app = App::new_for_testing(root.path().display().to_string());
        let mut tab = ProjectTabState::empty(ProjectTabId::new(), "project".into());
        tab.project_id = Some("project-test".into());
        tab.workspace_id = Some("workspace-test".into());
        tab.workspace_root = Some(root.path().to_path_buf());
        app.project_tabs.add_and_activate(tab);
        let client = EditableClient::new(text);
        app.set_core_client(client.clone());
        let (tx, rx) = mpsc::channel(64);
        app.tui_cmd_tx = Some(tx);
        (app, client, rx)
    }

    async fn pump_editable_open(app: &mut App, rx: &mut mpsc::Receiver<TuiCommand>) {
        let mut opened = false;
        let mut diffed = false;
        while !(opened && diffed) {
            match next_command(rx).await {
                TuiCommand::EditorOpened {
                    request_id,
                    generation,
                    result,
                    state,
                } => {
                    crate::commands::editor::apply_editor_opened(
                        app, request_id, generation, result, state,
                    );
                    opened = true;
                }
                TuiCommand::GitDiffFinished {
                    request_id,
                    response,
                    error,
                } => {
                    apply_diff_finished(app, request_id, response, error);
                    diffed = true;
                }
                other => panic!("unexpected command: {other:?}"),
            }
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn editing_the_right_pane_dirties_and_saves_through_the_document_pipeline() {
        let (mut app, client, mut rx) = app_with_editable_client("one\nTWO\n");
        open_diff(&mut app, Some("src/lib.rs".into()), None);
        pump_editable_open(&mut app, &mut rx).await;
        assert_eq!(app.editor_state.status, EditorStatus::Synced);

        let insert = KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE);
        assert!(crate::commands::editor::handle_editor_key(&mut app, insert));
        assert_eq!(app.ui_state.input_mode, InputMode::Insert);
        let typed = KeyEvent::new(KeyCode::Char('X'), KeyModifiers::NONE);
        assert!(crate::commands::editor::handle_editor_key(&mut app, typed));

        let live = app
            .editor_state
            .session
            .as_ref()
            .expect("session")
            .try_snapshot()
            .expect("snapshot");
        assert_eq!(
            live.read_bytes(0, live.len_bytes()).expect("bytes"),
            "Xone\nTWO\n"
        );
        let split = app.diff_view_state.editable.as_ref().expect("split");
        assert_eq!(
            split.baseline, "one\ntwo\n",
            "the baseline keeps the old bytes"
        );

        let controller = app
            .editor_state
            .session
            .as_ref()
            .expect("session")
            .controller();
        controller.flush().await.expect("flush");
        assert_eq!(controller.state().await, DocumentState::DirtyLocal);
        assert_eq!(client.text(), "Xone\nTWO\n", "the daemon accepted the edit");

        crate::commands::editor::save_editor(&mut app);
        loop {
            match next_command(&mut rx).await {
                TuiCommand::EditorOperationFinished {
                    request_id,
                    generation,
                    operation,
                    error,
                    state,
                } => {
                    assert_eq!(operation, EditorOperation::Save);
                    assert!(error.is_none(), "the save failed: {error:?}");
                    crate::commands::editor::apply_editor_operation_finished(
                        &mut app, request_id, generation, operation, error, state,
                    );
                    break;
                }
                TuiCommand::WorkspaceChangesLoaded { .. }
                | TuiCommand::EditorOpened { .. }
                | TuiCommand::EditorDiagnosticsFinished { .. }
                | TuiCommand::EditorDiagnosticsStreamUpdated { .. }
                | TuiCommand::EditorLspSyncSettled { .. }
                | TuiCommand::EditorLspReadFinished { .. } => continue,
                other => panic!("unexpected command: {other:?}"),
            }
        }
        assert_eq!(client.save_count(), 1);
        assert_eq!(client.saved_text().as_deref(), Some("Xone\nTWO\n"));
        assert_eq!(app.editor_state.status, EditorStatus::Synced);
        assert!(app.diff_view_state.editable_split_active(&app.editor_state));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn insert_esc_leaves_the_editable_split_open() {
        let (mut app, _client, mut rx) = app_with_editable_client("one\nTWO\n");
        open_diff(&mut app, Some("src/lib.rs".into()), None);
        pump_editable_open(&mut app, &mut rx).await;
        let insert = KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE);
        assert!(crate::commands::editor::handle_editor_key(&mut app, insert));
        let esc = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
        assert!(crate::commands::editor::handle_editor_key(&mut app, esc));
        assert_eq!(app.ui_state.input_mode, InputMode::Normal);
        assert!(app.diff_view_state.editable_split_active(&app.editor_state));
        assert_eq!(app.ui_state.dialog, Dialog::None);
        assert!(matches!(app.ui_state.routes.current(), Route::Editor));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn normal_esc_closes_the_editable_split_and_reopens_the_git_box() {
        let (mut app, _client, mut rx) = app_with_editable_client("one\nTWO\n");
        open_diff(&mut app, Some("src/lib.rs".into()), None);
        pump_editable_open(&mut app, &mut rx).await;
        assert!(app.diff_view_state.editable_split_active(&app.editor_state));
        let esc = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
        assert!(crate::commands::editor::handle_editor_key(&mut app, esc));
        assert!(app.diff_view_state.editable.is_none());
        assert_eq!(app.ui_state.dialog, Dialog::Git);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_split_paints_the_baseline_beside_the_live_editor_and_hides_the_tree() {
        let (mut app, _client, mut rx) = app_with_editable_client("one\nTWO\n");
        open_diff(&mut app, Some("src/lib.rs".into()), None);
        pump_editable_open(&mut app, &mut rx).await;
        app.file_tree_state.visible = true;

        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 30)).expect("terminal");
        terminal.draw(|frame| app.render(frame)).expect("draw");
        let rows: Vec<String> = {
            let buffer = terminal.backend().buffer();
            (0..30)
                .map(|y| {
                    (0..120)
                        .map(|x| buffer[(x, y)].symbol().to_string())
                        .collect::<String>()
                })
                .collect()
        };
        let painted = rows.join("\n");
        assert!(
            painted.contains("Baseline · src/lib.rs (read-only)"),
            "the baseline pane is titled: {painted}"
        );
        assert!(
            painted.contains("-    2 │ two"),
            "the removed line is marked: {painted}"
        );
        assert!(
            painted.contains("baseline is read-only"),
            "the baseline hint is painted: {painted}"
        );
        assert!(
            painted.contains("TWO"),
            "the live editor paints its text: {painted}"
        );
        assert_eq!(
            app.file_tree_state.viewport_rows, 0,
            "the split hides the tree"
        );

        for (width, height) in [(24, 8), (8, 4), (3, 2), (1, 1)] {
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height))
                    .expect("terminal");
            terminal
                .draw(|frame| app.render(frame))
                .expect("narrow draw");
        }

        app.diff_view_state.close_editable();
        terminal.draw(|frame| app.render(frame)).expect("draw");
        assert!(
            app.file_tree_state.viewport_rows > 0,
            "the tree returns with the split closed"
        );
    }
}
