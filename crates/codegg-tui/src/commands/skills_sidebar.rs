use crate::app::{App, TuiCommand};
use crate::async_cmd::spawn_registered_tui_task;
use crate::task_lifecycle::TuiTaskKind;
use codegg::protocol::core::{CoreRequest, CoreResponse};
use codegg::protocol::skill::{SkillCatalogueDto, SkillCatalogueRequestDto};

pub(crate) fn start_skills_catalogue_read(app: &mut App, force: bool) {
    let session_id = app.active_session_id().map(str::to_owned);
    let project_id = app.active_project_id().map(str::to_owned);
    refresh_for_binding(app, session_id, project_id, force);
}

pub(crate) fn refresh_for_binding(
    app: &mut App,
    session_id: Option<String>,
    project_id: Option<String>,
    force: bool,
) {
    if !force
        && app
            .sidebar
            .skills_catalogue_read_is_for_binding(session_id.as_deref(), project_id.as_deref())
    {
        return;
    }
    let request_id = uuid::Uuid::new_v4().to_string();
    app.sidebar.begin_skills_catalogue_read(
        session_id.clone(),
        project_id.clone(),
        request_id.clone(),
    );
    let (Some(session_id), Some(project_id)) = (session_id, project_id) else {
        return;
    };
    let Some(core_client) = app.core_client.clone() else {
        return;
    };

    let request_id_for_task = request_id.clone();
    let project_id_for_task = project_id.clone();
    let _ = spawn_registered_tui_task(
        app.tui_cmd_tx.clone(),
        &mut app.task_registry,
        TuiTaskKind::Command,
        "skills_catalogue_list",
        async move {
            let request = codegg::core::new_request(
                request_id_for_task.clone(),
                CoreRequest::SkillCatalogueList {
                    request: SkillCatalogueRequestDto {
                        project_id: project_id_for_task.clone(),
                        max_entries: Some(crate::components::sidebar::MAX_SIDEBAR_SKILL_ROWS),
                    },
                },
            );
            let catalogue =
                catalogue_from_response(core_client.request(request).await, &project_id_for_task);
            Some(TuiCommand::SkillCatalogueLoaded {
                request_id: request_id_for_task,
                session_id,
                project_id: project_id_for_task,
                catalogue,
            })
        },
    );
}

fn catalogue_from_response(
    response: Result<CoreResponse, codegg::error::AppError>,
    project_id: &str,
) -> Option<SkillCatalogueDto> {
    let Ok(CoreResponse::SkillCatalogueList { result }) = response else {
        return None;
    };
    (result.project_id == project_id).then_some(result)
}

pub(crate) fn apply_skills_catalogue_loaded(
    app: &mut App,
    request_id: String,
    session_id: String,
    project_id: String,
    catalogue: Option<SkillCatalogueDto>,
) {
    app.sidebar
        .apply_skills_catalogue_read(&session_id, &project_id, &request_id, catalogue);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::sidebar::SidebarWidget;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    #[test]
    fn old_daemon_refusal_renders_skills_unavailable_not_empty() {
        let response = Ok(CoreResponse::Error {
            code: "unknown_request".into(),
            message: "unsupported SkillCatalogueList request".into(),
        });
        let catalogue = catalogue_from_response(response, "project-a");
        let mut sidebar = SidebarWidget::default();
        sidebar.begin_skills_catalogue_read(
            Some("session-a".into()),
            Some("project-a".into()),
            "request-a".into(),
        );
        assert!(sidebar.apply_skills_catalogue_read(
            "session-a",
            "project-a",
            "request-a",
            catalogue,
        ));

        let mut terminal = Terminal::new(TestBackend::new(100, 45)).expect("test terminal");
        terminal
            .draw(|frame| frame.render_widget(&sidebar, frame.area()))
            .expect("draw sidebar");
        let buffer = terminal.backend().buffer();
        let text = (0..45)
            .map(|y| {
                (0..100)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("Skills unavailable"), "{text}");
        assert!(!text.contains("No skills"), "{text}");
        assert!(!text.contains("Skills (0)"), "{text}");
    }
}
