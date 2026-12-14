//! S007 regression: Workspace submission follows the selected tab-less project.

use codegg::protocol::dto::ProjectWorkspaceSummaryDto;
use codegg::protocol::work_order::ProjectActivitySummaryDto;
use codegg_tui::app::state::{ProjectTabId, ProjectTabState, ProjectTabs, WorkspaceDashboardState};
use codegg_tui::app::{TuiCommand, TuiMsg};
use codegg_tui::route::Route;

fn dashboard_row(project_id: &str, display_name: &str) -> ProjectActivitySummaryDto {
    ProjectActivitySummaryDto {
        project_id: project_id.to_string(),
        display_name: display_name.to_string(),
        lifecycle: "active".to_string(),
        running_session_count: 0,
        running_work_order_count: 0,
        waiting_work_order_count: 0,
        future_work_order_count: 0,
        needs_attention_count: 0,
        pending_permission_count: 0,
        pending_question_count: 0,
        last_activity_at: None,
        coarse_status_code: "idle".to_string(),
        counts_visible: true,
    }
}

#[tokio::test(flavor = "current_thread")]
async fn selected_tabless_project_uses_its_binding_while_prior_session_is_hidden() {
    let temp = tempfile::tempdir().unwrap();
    let root_a = temp.path().join("project-a");
    let root_b = temp.path().join("project-b");
    std::fs::create_dir_all(&root_a).unwrap();
    std::fs::create_dir_all(&root_b).unwrap();

    let mut app = codegg_tui::app::App::new_for_testing(root_a.display().to_string());
    app.project_tabs = ProjectTabs::new();
    let mut tab_a = ProjectTabState::empty(ProjectTabId::new(), "Alpha".to_string());
    tab_a.project_id = Some("project-a".to_string());
    tab_a.workspace_id = Some("workspace-a".to_string());
    tab_a.workspace_root = Some(root_a.clone());
    app.project_tabs.add_tab(tab_a);
    let tab_a_id = app.project_tabs.ordered()[0].tab_id.clone();
    app.project_tabs.set_active(&tab_a_id);
    app.session_state.session = Some(codegg::session::models::Session {
        id: "session-a".to_string(),
        title: "Alpha session".to_string(),
        project_id: "project-a".to_string(),
        workspace_id: Some("workspace-a".to_string()),
        directory: root_a.display().to_string(),
        ..Default::default()
    });
    let (tx, _rx) = tokio::sync::mpsc::channel::<TuiCommand>(4);
    app.tui_cmd_tx = Some(tx);

    let mut dashboard =
        WorkspaceDashboardState::new(Some(tab_a_id), app.routing_registry.reconnect_epoch);
    let generation = dashboard.begin_refresh();
    assert!(dashboard.apply_loaded(
        generation,
        vec![
            dashboard_row("project-a", "Alpha"),
            dashboard_row("project-b", "Beta")
        ],
        false,
        None,
    ));
    dashboard.view.workspaces.insert(
        "project-b".to_string(),
        vec![ProjectWorkspaceSummaryDto {
            workspace_id: "workspace-b".to_string(),
            display_name: "Beta workspace".to_string(),
            canonical_root: Some(root_b.display().to_string()),
        }],
    );
    dashboard
        .view
        .workspace_generations
        .insert("project-b".to_string(), generation);
    app.dialog_state.workspace_dashboard = Some(dashboard);
    app.ui_state.routes.navigate_to(Route::Workspace);

    assert_eq!(app.active_project_id(), Some("project-a"));
    assert!(app.project_tabs.find_by_project("project-b").is_none());
    app.process_msg(TuiMsg::WorkspaceDashboardMove { delta: 1 });
    {
        let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
        assert_eq!(dashboard.view.selected, 1);
        assert_eq!(
            dashboard.rows[dashboard.view.selected].summary.project_id,
            "project-b"
        );
    }
    assert_eq!(app.active_project_id(), Some("project-a"));
    assert!(app.project_tabs.find_by_project("project-b").is_none());

    app.prompt_state
        .prompt
        .set_text("send this to Beta".to_string());
    app.process_msg(TuiMsg::SubmitPrompt);

    let tab_b = app
        .project_tabs
        .find_by_project("project-b")
        .expect("the selected project's fresh workspace binding materializes its tab");
    assert_eq!(tab_b.workspace_id.as_deref(), Some("workspace-b"));
    assert_eq!(tab_b.workspace_root.as_deref(), Some(root_b.as_path()));
    assert_eq!(app.active_project_id(), Some("project-b"));

    let pending = app
        .prompt_state
        .pending_session_submit
        .as_ref()
        .expect("session creation is captured for selected project B");
    assert_eq!(pending.prompt, "send this to Beta");
    assert_eq!(pending.context.project_id.as_deref(), Some("project-b"));
    assert_eq!(pending.context.workspace_id.as_deref(), Some("workspace-b"));
    assert_eq!(pending.context.workspace_root, root_b);
}
