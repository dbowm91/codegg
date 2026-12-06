//! The `/skill` command: the effective skill registry, its precedence and its diagnostics.

use crate::app::App;
use crate::commands::close_command_mode;

/// Rows the report will paint. The listing is capped at twelve skills of two
/// rows each, so this only bites on a report that grew unexpectedly.
const MAX_SKILL_REPORT_ROWS: usize = 64;

pub(crate) fn dispatch_skills(app: &mut App, argument: &str) {
    let query = argument.chars().take(128).collect::<String>();
    let report = if let Some(snapshot) = app.agent_state.snapshot.as_deref() {
        let registry = &snapshot.skills;
        let skipped = registry
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == codegg::skills::Severity::Error)
            .count();
        let result = if query.is_empty() {
            if registry.effective.is_empty() {
                "No effective skills".to_string()
            } else {
                let mut entries = registry
                    .effective
                    .iter()
                    .take(12)
                    .map(|skill| {
                        format!(
                            "▸ {} · {}\nrank {} · depth {} · {} shadowed",
                            skill.name,
                            skill.source_kind.directory_name(),
                            skill.precedence_rank,
                            skill.workspace_depth,
                            skill.shadowed_alternatives.len()
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n");
                let remaining = registry.effective.len().saturating_sub(12);
                if remaining > 0 {
                    entries.push_str(&format!(
                        "\n\n{remaining} more · /skill <name> inspects one by name"
                    ));
                }
                entries
            }
        } else if let Some(skill) = registry.get(&query) {
            format!(
                "▸ {}\n{}\nsource: {} · rank {} · depth {} · {} resources · shadowed: {}",
                skill.name,
                skill.description,
                skill.source_kind.directory_name(),
                skill.precedence_rank,
                skill.workspace_depth,
                skill.resources.len(),
                skill
                    .shadowed_alternatives
                    .iter()
                    .map(|alternative| alternative.source_kind.directory_name())
                    .collect::<Vec<_>>()
                    .join(",")
            )
        } else {
            format!("No effective skill named '{query}'")
        };
        format!("{result}\n\n{skipped} invalid candidates · /reload refreshes")
    } else if let Some((total, skills)) = app.sidebar.skill_catalogue() {
        if query.is_empty() {
            if skills.is_empty() {
                format!("No effective skills ({total} total)")
            } else {
                let mut entries = skills
                    .iter()
                    .map(|skill| {
                        format!("▸ {} · {}\n{}", skill.name, skill.source, skill.description)
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n");
                let remaining = total.saturating_sub(skills.len());
                if remaining > 0 {
                    entries.push_str(&format!(
                        "\n\n{remaining} more · /skill <name> inspects one by name"
                    ));
                }
                format!("Skills ({total} total)\n\n{entries}")
            }
        } else if let Some(skill) = skills.iter().find(|skill| skill.name == query) {
            format!("▸ {} · {}\n{}", skill.name, skill.source, skill.description)
        } else {
            format!("No effective skill named '{query}'")
        }
    } else {
        crate::commands::skills_sidebar::start_skills_catalogue_read(app, true);
        "Skills catalogue is loading; run /skill again.".to_string()
    };
    // One row per fact. Joining every skill into one paragraph is what made
    // this report unreadable; the box already wraps and scrolls rows.
    let rows: Vec<String> = report
        .lines()
        .take(MAX_SKILL_REPORT_ROWS)
        .map(str::to_string)
        .collect();
    // A `Stats` box for docking and plumbing; a skills report to its reader.
    app.open_titled_info_dialog(
        crate::components::dialogs::info::InfoType::Stats,
        Some(" Skills ".to_string()),
        rows,
    );
    close_command_mode(app);
}

#[cfg(test)]
mod tests {
    use super::*;
    use codegg::core::CoreClient;
    use codegg::error::AppError;
    use codegg::protocol::core::{CoreRequest, CoreResponse, RequestEnvelope};
    use codegg::protocol::skill::{SkillCatalogueDto, SkillSourceDto, SkillSummaryDto};
    use std::sync::{Arc, Mutex};

    fn catalogue_app() -> App {
        let mut app = App::new_for_testing("/tmp".into());
        app.sidebar.set_skills_catalogue(Some(SkillCatalogueDto {
            project_id: "project-a".into(),
            skills: vec![SkillSummaryDto {
                name: "guide".into(),
                description: "Builds a project".into(),
                source: SkillSourceDto::Project,
                content_digest: "digest".into(),
                resource_count: 2,
            }],
            total: 3,
            truncated: true,
        }));
        app
    }

    fn info_title(app: &mut App) -> String {
        app.focus_manager
            .dialog_mut_any::<crate::components::dialogs::info::InfoDialog>()
            .expect("/skill opens its info dialog")
            .title()
            .to_string()
    }

    fn info_text(app: &mut App) -> String {
        app.focus_manager
            .dialog_mut_any::<crate::components::dialogs::info::InfoDialog>()
            .expect("/skill opens its info dialog")
            .content_lines()
            .join("\n")
    }

    #[test]
    fn dispatch_skills_reports_loaded_sidebar_catalogue_without_snapshot() {
        let mut app = catalogue_app();
        assert!(app.agent_state.snapshot.is_none());

        dispatch_skills(&mut app, "");

        assert_eq!(info_title(&mut app), " Skills ");
        let text = info_text(&mut app);
        assert!(text.contains("▸ guide · project"), "{text}");
        assert!(text.contains("Builds a project"), "{text}");
        assert!(text.contains("Skills (3 total)"), "{text}");
        assert!(
            !text.contains("No active asset snapshot is available"),
            "{text}"
        );

        let mut app = catalogue_app();
        dispatch_skills(&mut app, "guide");
        let text = info_text(&mut app);
        assert!(text.contains("▸ guide · project"), "{text}");
        assert!(text.contains("Builds a project"), "{text}");
        assert!(!text.contains("Skills ("), "{text}");

        let mut app = catalogue_app();
        dispatch_skills(&mut app, "missing");
        assert_eq!(info_text(&mut app), "No effective skill named 'missing'");
    }

    #[derive(Default)]
    struct RecordingDaemon {
        requests: Mutex<Vec<CoreRequest>>,
    }

    #[async_trait::async_trait]
    impl CoreClient for RecordingDaemon {
        async fn request(
            &self,
            request: RequestEnvelope<CoreRequest>,
        ) -> Result<CoreResponse, AppError> {
            self.requests
                .lock()
                .expect("request recorder is not poisoned")
                .push(request.payload);
            Ok(CoreResponse::Error {
                code: "unknown_request".into(),
                message: "unsupported SkillCatalogueList request".into(),
            })
        }

        fn subscribe(
            &self,
        ) -> tokio::sync::mpsc::Receiver<
            codegg::protocol::core::EventEnvelope<codegg::protocol::core::CoreEvent>,
        > {
            let (_tx, rx) = tokio::sync::mpsc::channel(1);
            rx
        }
    }

    #[tokio::test]
    async fn dispatch_skills_requests_unloaded_catalogue_and_reports_loading() {
        let mut app = App::new_for_testing("/tmp".into());
        app.project_tabs
            .active_mut()
            .expect("test App has an active project tab")
            .project_id = Some("project-a".into());
        app.project_tabs
            .active_mut()
            .expect("test App has an active project tab")
            .session_id = Some("session-a".into());
        let daemon = Arc::new(RecordingDaemon::default());
        app.set_core_client(daemon.clone());
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        app.tui_cmd_tx = Some(tx);
        assert!(app.agent_state.snapshot.is_none());

        dispatch_skills(&mut app, "");

        let text = info_text(&mut app);
        assert!(text.contains("catalogue is loading"), "{text}");
        assert!(text.contains("run /skill again"), "{text}");
        assert!(app
            .sidebar
            .skills_catalogue_read_is_for_binding(Some("session-a"), Some("project-a")));
        let completion = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
            .await
            .expect("the catalogue read completes")
            .expect("the catalogue read sends a completion");
        assert!(matches!(
            completion,
            crate::app::TuiCommand::SkillCatalogueLoaded { .. }
        ));
        let requests = daemon
            .requests
            .lock()
            .expect("request recorder is not poisoned");
        assert!(matches!(
            requests.as_slice(),
            [CoreRequest::SkillCatalogueList { request }] if request.project_id == "project-a"
        ));
    }
}
