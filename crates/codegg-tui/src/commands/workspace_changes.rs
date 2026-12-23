//! Request path for the daemon-owned workspace change projection.
//!
//! One request path serves every refresh trigger: files panel open/refresh,
//! focus entry, editor open/save, workspace file mutation completion, and the
//! existing bounded tick. The TUI never computes git facts locally; a missing
//! transport or a daemon refusal leaves the previous projection (or no
//! highlight) quietly.

use std::time::{Duration, Instant};

use codegg::protocol::core::{CoreRequest, CoreResponse};
use codegg::protocol::git::{
    GitReadOperationDto, GitReadRequestDto, GitReadResultDto, GitWorkspaceChangesDto,
};

use crate::app::state::workspace_changes::WORKSPACE_CHANGES_REFRESH_INTERVAL;
use crate::app::{App, Dialog, TuiCommand};

/// Whether a surface that displays workspace changes is currently open.
fn projection_surface_open(app: &App) -> bool {
    app.file_tree_state.visible
        || app.editor_state.path.is_some()
        || app.ui_state.dialog == Dialog::Files
        || crate::panels::PanelPlacement::ALL.iter().any(|placement| {
            app.panel_host.panel_at(*placement) == crate::panels::SidePanelId::Files
                && app.panel_host.is_visible_at(*placement)
        })
}

fn active_workspace_key(app: &App) -> Option<(String, String)> {
    let context = app.project_execution_context().ok()?;
    Some((context.project_id?, context.workspace_id?))
}

/// The idle-loop interval while a workspace and a change-bearing surface are
/// open; None when the tick has nothing to refresh.
pub(crate) fn tick_interval(app: &App) -> Option<Duration> {
    if active_workspace_key(app).is_none() || !projection_surface_open(app) {
        return None;
    }
    Some(WORKSPACE_CHANGES_REFRESH_INTERVAL)
}

/// Request a fresh projection for the active workspace, bypassing the tick
/// throttle. Returns true when a request was actually spawned.
pub(crate) fn refresh(app: &mut App) -> bool {
    refresh_at(app, Instant::now())
}

fn refresh_at(app: &mut App, now: Instant) -> bool {
    let Ok(context) = app.project_execution_context() else {
        app.workspace_changes_state.reset();
        return false;
    };
    let (Some(project_id), Some(workspace_id)) = (context.project_id, context.workspace_id) else {
        app.workspace_changes_state.reset();
        return false;
    };
    let key = (project_id.clone(), workspace_id.clone());
    let Some(tx) = app.tui_cmd_tx.clone() else {
        app.workspace_changes_state.sync_key(key);
        return false;
    };
    let Some(core_client) = app.core_client.clone() else {
        app.workspace_changes_state.sync_key(key);
        return false;
    };
    let Some(generation) = app.workspace_changes_state.begin_request(key, now) else {
        return false;
    };
    let tab_id = app.active_tab_id().map(|id| id.to_string());
    let request = codegg::core::new_request(
        format!("workspace-changes-{generation}"),
        CoreRequest::GitRead {
            request: GitReadRequestDto {
                project_id: project_id.clone(),
                operation: GitReadOperationDto::WorkspaceChanges,
                max_rows: None,
                workspace_id: Some(workspace_id.clone()),
            },
        },
    );
    let task_id = crate::async_cmd::spawn_scoped_registered_tui_task(
        Some(tx),
        &mut app.task_registry,
        crate::task_lifecycle::TuiTaskKind::FileTree,
        "workspace_changes",
        tab_id,
        None,
        None,
        async move {
            let (result, error) = match core_client.request(request).await {
                Ok(CoreResponse::GitRead { result }) => match result {
                    GitReadResultDto::WorkspaceChanges(changes) => (Some(changes), None),
                    _ => (
                        None,
                        Some("the workspace change read returned another shape".to_string()),
                    ),
                },
                Ok(CoreResponse::Error { code, message }) => {
                    (None, Some(format!("{message} ({code})")))
                }
                Ok(_) => (
                    None,
                    Some(
                        "unexpected daemon response; workspace changes are daemon-owned"
                            .to_string(),
                    ),
                ),
                Err(error) => (None, Some(error.to_string())),
            };
            Some(TuiCommand::WorkspaceChangesLoaded {
                generation,
                project_id,
                workspace_id,
                result,
                error,
            })
        },
    );
    if task_id.is_none() {
        app.workspace_changes_state.fail_request(generation);
        return false;
    }
    true
}

/// Tick service: request a fresh projection at most once per refresh interval
/// while a workspace and a change-bearing surface are open.
pub(crate) fn service_refresh(app: &mut App, now: Instant) -> bool {
    if tick_interval(app).is_none() {
        return false;
    }
    let Some(key) = active_workspace_key(app) else {
        return false;
    };
    app.workspace_changes_state.sync_key(key);
    if !app.workspace_changes_state.refresh_due(now) {
        return false;
    }
    refresh_at(app, now)
}

/// Apply one completed workspace change projection.
pub(crate) fn apply_loaded(
    app: &mut App,
    generation: u64,
    project_id: String,
    workspace_id: String,
    result: Option<GitWorkspaceChangesDto>,
    error: Option<String>,
) {
    let key = (project_id, workspace_id);
    let accepted = app
        .workspace_changes_state
        .apply_response(generation, &key, result, error);
    if accepted && app.workspace_changes_state.last_error().is_some() {
        tracing::debug!(
            target: "codegg::tui::workspace_changes",
            "workspace change projection read failed; keeping previous projection"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::{Arc, Mutex};

    use codegg::protocol::git::{
        GitChangeKindDto, GitLineRangeDto, GitReadConsistencyDto, GitWorkspaceChangedFileDto,
    };

    use crate::app::state::project_tabs::{ProjectTabId, ProjectTabState};
    use crate::app::{Dialog, TuiMsg};
    use crate::commands::{file_tree, panels};
    use crate::components::dialogs::files::FilesDialog;
    use crate::panels::{PanelPlacement, SidePanelId};
    use crate::route::Route;

    #[derive(Clone)]
    enum Answer {
        Changes(GitWorkspaceChangesDto),
        Refused(&'static str, &'static str),
    }

    struct FakeChangesClient {
        requests: Mutex<Vec<(String, GitReadRequestDto)>>,
        answer: Mutex<Answer>,
    }

    impl FakeChangesClient {
        fn new(answer: Answer) -> Self {
            Self {
                requests: Mutex::new(Vec::new()),
                answer: Mutex::new(answer),
            }
        }

        fn set_answer(&self, answer: Answer) {
            *self.answer.lock().expect("answer lock") = answer;
        }

        fn change_requests(&self) -> Vec<(String, GitReadRequestDto)> {
            self.requests
                .lock()
                .expect("requests lock")
                .iter()
                .filter(|(_, request)| request.operation == GitReadOperationDto::WorkspaceChanges)
                .cloned()
                .collect()
        }
    }

    #[async_trait::async_trait]
    impl codegg::core::CoreClient for FakeChangesClient {
        async fn request(
            &self,
            request: codegg_protocol::core::RequestEnvelope<codegg::protocol::core::CoreRequest>,
        ) -> Result<codegg::protocol::core::CoreResponse, codegg::error::AppError> {
            let request_id = request.request_id.clone();
            let CoreRequest::GitRead { request: git } = request.payload else {
                return Ok(CoreResponse::Error {
                    code: "unsupported_in_test".to_string(),
                    message: "fake workspace changes client".to_string(),
                });
            };
            self.requests
                .lock()
                .expect("requests lock")
                .push((request_id, git.clone()));
            let answer = self.answer.lock().expect("answer lock").clone();
            Ok(match answer {
                Answer::Changes(changes) => CoreResponse::GitRead {
                    result: GitReadResultDto::WorkspaceChanges(changes),
                },
                Answer::Refused(code, message) => CoreResponse::Error {
                    code: code.to_string(),
                    message: message.to_string(),
                },
            })
        }

        fn subscribe(
            &self,
        ) -> tokio::sync::mpsc::Receiver<
            codegg_protocol::core::EventEnvelope<codegg_protocol::core::CoreEvent>,
        > {
            let (_tx, rx) = tokio::sync::mpsc::channel(1);
            rx
        }
    }

    fn range(start: u32, end: u32) -> GitLineRangeDto {
        GitLineRangeDto { start, end }
    }

    fn changed_file(path: &str, ranges: Vec<GitLineRangeDto>) -> GitWorkspaceChangedFileDto {
        GitWorkspaceChangedFileDto {
            path: path.to_string(),
            kind: GitChangeKindDto::Modified,
            line_ranges: ranges,
            line_ranges_total: 1,
            line_ranges_truncated: false,
        }
    }

    fn changes(files: Vec<GitWorkspaceChangedFileDto>) -> GitWorkspaceChangesDto {
        let total_files = files.len();
        GitWorkspaceChangesDto {
            files,
            total_files,
            truncated: false,
            consistency: GitReadConsistencyDto::ImmutableGeneration,
        }
    }

    fn app_with_workspace(root: &std::path::Path) -> App {
        let mut app = App::new_for_testing(root.display().to_string());
        let mut tab = ProjectTabState::empty(ProjectTabId::new(), "project".into());
        tab.project_id = Some("project-test".into());
        tab.workspace_id = Some("workspace-test".into());
        tab.workspace_root = Some(root.to_path_buf());
        app.project_tabs.add_and_activate(tab);
        app
    }

    fn app_with_client(
        root: &std::path::Path,
        answer: Answer,
    ) -> (
        App,
        Arc<FakeChangesClient>,
        tokio::sync::mpsc::Receiver<TuiCommand>,
    ) {
        let mut app = app_with_workspace(root);
        let client = Arc::new(FakeChangesClient::new(answer));
        app.set_core_client(client.clone());
        let (tx, rx) = tokio::sync::mpsc::channel(64);
        app.tui_cmd_tx = Some(tx);
        (app, client, rx)
    }

    async fn next_changes_completion(
        rx: &mut tokio::sync::mpsc::Receiver<TuiCommand>,
    ) -> (
        u64,
        String,
        String,
        Option<GitWorkspaceChangesDto>,
        Option<String>,
    ) {
        loop {
            let command = tokio::time::timeout(Duration::from_secs(5), rx.recv())
                .await
                .expect("the change read completes")
                .expect("channel open");
            if let TuiCommand::WorkspaceChangesLoaded {
                generation,
                project_id,
                workspace_id,
                result,
                error,
            } = command
            {
                return (generation, project_id, workspace_id, result, error);
            }
        }
    }

    async fn settle_refresh(
        app: &mut App,
        rx: &mut tokio::sync::mpsc::Receiver<TuiCommand>,
    ) -> (u64, Option<GitWorkspaceChangesDto>, Option<String>) {
        let (generation, project_id, workspace_id, result, error) =
            next_changes_completion(rx).await;
        apply_loaded(
            app,
            generation,
            project_id,
            workspace_id,
            result.clone(),
            error.clone(),
        );
        (generation, result, error)
    }

    fn default_changes() -> Answer {
        Answer::Changes(changes(vec![changed_file("src/lib.rs", vec![range(2, 3)])]))
    }

    #[tokio::test]
    async fn refresh_emits_a_scoped_git_read_and_applies_the_projection() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) = app_with_client(root.path(), default_changes());
        assert!(refresh(&mut app));
        assert!(app.workspace_changes_state.is_in_flight());

        let (generation, result, error) = settle_refresh(&mut app, &mut rx).await;
        assert!(error.is_none());
        assert!(result.is_some());
        let requests = client.change_requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(
            requests[0].0,
            format!("workspace-changes-{generation}"),
            "the request id names the generation it fences"
        );
        assert_eq!(
            requests[0].1,
            GitReadRequestDto {
                project_id: "project-test".into(),
                operation: GitReadOperationDto::WorkspaceChanges,
                max_rows: None,
                workspace_id: Some("workspace-test".into()),
            }
        );
        assert!(app.workspace_changes_state.is_changed_file("src/lib.rs"));
        assert!(app.workspace_changes_state.is_changed_directory("src"));
        assert_eq!(
            app.workspace_changes_state.ranges_for("src/lib.rs"),
            &[range(2, 3)]
        );
        assert!(!app.workspace_changes_state.is_in_flight());
    }

    #[tokio::test]
    async fn same_workspace_requests_coalesce_until_the_answer_lands() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) = app_with_client(root.path(), default_changes());
        assert!(refresh(&mut app));
        assert!(app.workspace_changes_state.is_in_flight());
        assert!(!refresh(&mut app), "an in-flight request is coalesced");

        let (first_generation, _, _) = settle_refresh(&mut app, &mut rx).await;
        assert_eq!(client.change_requests().len(), 1);
        assert!(!app.workspace_changes_state.is_in_flight());
        assert!(refresh(&mut app));
        assert!(app.workspace_changes_state.is_in_flight());
        let (second_generation, _, _) = settle_refresh(&mut app, &mut rx).await;
        assert_eq!(client.change_requests().len(), 2);
        assert!(second_generation > first_generation);
    }

    #[tokio::test]
    async fn stale_and_foreign_workspace_answers_do_not_repaint() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, _client, mut rx) = app_with_client(root.path(), default_changes());
        assert!(refresh(&mut app));
        let (generation, project_id, workspace_id, result, error) =
            next_changes_completion(&mut rx).await;

        apply_loaded(
            &mut app,
            generation,
            project_id.clone(),
            "other-workspace".into(),
            result.clone(),
            error.clone(),
        );
        assert!(
            !app.workspace_changes_state.is_changed_file("src/lib.rs"),
            "an answer for another workspace must not paint"
        );

        apply_loaded(
            &mut app,
            generation,
            project_id,
            workspace_id,
            result,
            error,
        );
        assert!(app.workspace_changes_state.is_changed_file("src/lib.rs"));

        apply_loaded(
            &mut app,
            generation,
            "project-test".into(),
            "workspace-test".into(),
            Some(changes(vec![])),
            None,
        );
        assert!(
            app.workspace_changes_state.is_changed_file("src/lib.rs"),
            "a replayed stale generation must not clear the projection"
        );
    }

    #[tokio::test]
    async fn switching_project_tabs_clears_the_projection_and_drops_the_in_flight_answer() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, _client, mut rx) = app_with_client(root.path(), default_changes());
        assert!(refresh(&mut app));
        assert!(app.workspace_changes_state.is_in_flight());

        let mut other = ProjectTabState::empty(ProjectTabId::new(), "other".into());
        other.project_id = Some("project-other".into());
        other.workspace_id = Some("workspace-other".into());
        other.workspace_root = Some(root.path().to_path_buf());
        let target = other.tab_id.clone();
        app.project_tabs.add_tab(other);
        assert!(app.switch_active_tab(&target));

        let (generation, project_id, workspace_id, result, error) =
            next_changes_completion(&mut rx).await;
        apply_loaded(
            &mut app,
            generation,
            project_id,
            workspace_id,
            result,
            error,
        );
        assert!(
            !app.workspace_changes_state.is_changed_file("src/lib.rs"),
            "the old workspace's answer must not paint the new tab"
        );
        assert_eq!(app.workspace_changes_state.key(), None);
    }

    #[tokio::test]
    async fn a_refusal_keeps_the_previous_projection_and_records_the_error_quietly() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) = app_with_client(root.path(), default_changes());
        assert!(refresh(&mut app));
        settle_refresh(&mut app, &mut rx).await;
        assert!(app.workspace_changes_state.is_changed_file("src/lib.rs"));

        client.set_answer(Answer::Refused(
            "git_read_workspace_required",
            "workspace is required",
        ));
        assert!(refresh(&mut app));
        let (_generation, result, error) = settle_refresh(&mut app, &mut rx).await;
        assert!(result.is_none());
        assert!(error
            .as_deref()
            .is_some_and(|message| message.contains("git_read_workspace_required")));
        assert!(
            app.workspace_changes_state.is_changed_file("src/lib.rs"),
            "a failed read keeps the last good projection"
        );
        assert!(app
            .workspace_changes_state
            .last_error()
            .is_some_and(|message| message.contains("git_read_workspace_required")));
        assert!(!app.workspace_changes_state.is_in_flight());
    }

    #[tokio::test]
    async fn tick_service_refreshes_on_the_interval_without_overlapping_requests() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) = app_with_client(root.path(), default_changes());
        app.file_tree_state.visible = true;

        let start = Instant::now();
        assert!(service_refresh(&mut app, start));
        assert!(app.workspace_changes_state.is_in_flight());
        assert!(
            !service_refresh(&mut app, start),
            "in-flight work is not duplicated"
        );
        settle_refresh(&mut app, &mut rx).await;
        assert_eq!(client.change_requests().len(), 1);

        assert!(!service_refresh(
            &mut app,
            start + Duration::from_millis(999)
        ));
        assert!(!app.workspace_changes_state.is_in_flight());
        assert_eq!(client.change_requests().len(), 1);
        assert!(service_refresh(
            &mut app,
            start + Duration::from_millis(1000)
        ));
        assert!(app.workspace_changes_state.is_in_flight());
        settle_refresh(&mut app, &mut rx).await;
        assert_eq!(client.change_requests().len(), 2);
    }

    #[test]
    fn tick_interval_requires_a_bound_workspace_and_a_projection_surface() {
        let root = tempfile::tempdir().expect("tempdir");
        let fresh = App::new_for_testing(root.path().display().to_string());
        assert_eq!(tick_interval(&fresh), None, "no bound workspace, no tick");
        assert_eq!(crate::runtime::event_loop::animation_interval(&fresh), None);

        let mut app = app_with_workspace(root.path());
        assert_eq!(
            tick_interval(&app),
            None,
            "a workspace alone has no surface to paint"
        );
        app.file_tree_state.visible = true;
        assert_eq!(
            tick_interval(&app),
            Some(WORKSPACE_CHANGES_REFRESH_INTERVAL)
        );
        assert_eq!(
            crate::runtime::event_loop::animation_interval(&app),
            Some(WORKSPACE_CHANGES_REFRESH_INTERVAL)
        );

        app.file_tree_state.visible = false;
        app.editor_state.path = Some("src/lib.rs".into());
        assert_eq!(
            tick_interval(&app),
            Some(WORKSPACE_CHANGES_REFRESH_INTERVAL)
        );
        app.editor_state.path = None;

        app.ui_state.dialog = Dialog::Files;
        assert_eq!(
            tick_interval(&app),
            Some(WORKSPACE_CHANGES_REFRESH_INTERVAL)
        );
        app.ui_state.dialog = Dialog::None;

        app.panel_host
            .dock(SidePanelId::Files, PanelPlacement::Right);
        app.panel_host.set_visible_at(PanelPlacement::Right, true);
        assert_eq!(
            tick_interval(&app),
            Some(WORKSPACE_CHANGES_REFRESH_INTERVAL)
        );
        app.panel_host.set_visible_at(PanelPlacement::Right, false);
        assert_eq!(tick_interval(&app), None);
    }

    #[tokio::test]
    async fn files_panel_open_refresh_tree_and_focus_triggers_request_the_projection() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) = app_with_client(root.path(), default_changes());
        let mut expected = 0usize;

        app.open_file_picker();
        expected += 1;
        assert!(app.workspace_changes_state.is_in_flight());
        settle_refresh(&mut app, &mut rx).await;
        assert_eq!(
            client.change_requests().len(),
            expected,
            "opening the files dialog refreshes the projection"
        );

        app.process_msg(TuiMsg::FilesRefresh);
        expected += 1;
        assert!(app.workspace_changes_state.is_in_flight());
        settle_refresh(&mut app, &mut rx).await;
        assert_eq!(
            client.change_requests().len(),
            expected,
            "Ctrl+r / FilesRefresh refreshes the projection"
        );

        assert!(!app.file_tree_state.visible);
        file_tree::toggle_tree(&mut app);
        expected += 1;
        assert!(app.workspace_changes_state.is_in_flight());
        settle_refresh(&mut app, &mut rx).await;
        assert_eq!(
            client.change_requests().len(),
            expected,
            "showing the tree pane refreshes the projection"
        );

        file_tree::set_focus(&mut app, true);
        expected += 1;
        assert!(app.workspace_changes_state.is_in_flight());
        settle_refresh(&mut app, &mut rx).await;
        assert_eq!(
            client.change_requests().len(),
            expected,
            "focus entry into the tree refreshes the projection"
        );

        app.panel_host
            .dock(SidePanelId::Files, PanelPlacement::Right);
        app.panel_host.set_visible_at(PanelPlacement::Right, true);
        assert!(app.panel_host.adopt(
            SidePanelId::Files,
            Box::new(FilesDialog::new(Arc::clone(&app.ui_state.theme))),
        ));
        assert!(panels::focus_panel(&mut app));
        expected += 1;
        assert!(app.workspace_changes_state.is_in_flight());
        settle_refresh(&mut app, &mut rx).await;
        assert_eq!(
            client.change_requests().len(),
            expected,
            "focus entry into the docked Files panel refreshes the projection"
        );

        panels::blur_panel(&mut app);
        assert!(!app.workspace_changes_state.is_in_flight());
        assert_eq!(
            client.change_requests().len(),
            expected,
            "leaving a panel to a non-editor view does not refresh"
        );
        app.ui_state.routes.navigate_to(Route::Editor);
        panels::blur_panel(&mut app);
        expected += 1;
        assert!(app.workspace_changes_state.is_in_flight());
        settle_refresh(&mut app, &mut rx).await;
        assert_eq!(
            client.change_requests().len(),
            expected,
            "returning from a panel to the editor refreshes the projection"
        );

        panels::focus_panel_at(&mut app, PanelPlacement::Right);
        expected += 1;
        assert!(app.workspace_changes_state.is_in_flight());
        settle_refresh(&mut app, &mut rx).await;
        assert_eq!(
            client.change_requests().len(),
            expected,
            "pointer focus on the Files panel refreshes the projection"
        );
    }
}
