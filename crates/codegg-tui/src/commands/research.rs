//! Research handler functions for the TUI.

use crate::app::send_tui;
use crate::app::App;
use crate::app::Dialog;
use crate::app::TuiCommand;
use crate::async_cmd::spawn_registered_tui_task;
use crate::task_lifecycle::TuiTaskKind;

/// Render `items` as a newline-joined `"  - {item}"` bullet list without
/// the intermediate `Vec<String>` allocation of `collect().join()`.
fn bullet_list(items: &[String]) -> String {
    let mut out = String::new();
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str("  - ");
        out.push_str(item);
    }
    out
}

fn report_research_failure(app: &mut App, message: &str) {
    app.messages_state.toasts.error(message);
}

fn report_section_failure(app: &mut App, message: &str) {
    app.messages_state.toasts.warning(message);
}

fn report_missing_research_section(app: &mut App) {
    report_section_failure(app, "Could not load section content");
}

#[allow(dead_code)]
#[cfg(test)]
pub(crate) async fn handle_research_list_runs(app: &mut App) {
    let project_dir = app.active_workspace_root().unwrap_or_default();
    let service = codegg::research::service::ResearchService::new(project_dir);
    match service.list_runs().await {
        Ok(runs) => {
            if let Some(ref mut browser) = app.dialog_state.research_browser {
                browser.loading = false;
                browser.set_runs(runs);
            }
        }
        Err(e) => {
            report_research_failure(app, &format!("Failed to list research runs: {}", e));
            if let Some(ref mut browser) = app.dialog_state.research_browser {
                browser.loading = false;
            }
        }
    }
}

#[allow(dead_code)]
#[cfg(test)]
pub(crate) async fn handle_research_load_run(app: &mut App, run_id: String) {
    let project_dir = app.active_workspace_root().unwrap_or_default();
    let service = codegg::research::service::ResearchService::new(project_dir);
    match service.load_run(&run_id).await {
        Ok(bundle) => {
            if let Some(ref mut browser) = app.dialog_state.research_browser {
                browser.loading = false;
                browser.set_bundle(bundle);
            }
        }
        Err(e) => {
            report_research_failure(app, &format!("Failed to load research run: {}", e));
            if let Some(ref mut browser) = app.dialog_state.research_browser {
                browser.loading = false;
            }
        }
    }
}

#[allow(dead_code)]
#[cfg(test)]
pub(crate) async fn handle_research_load_section(app: &mut App, run_id: String, section: String) {
    let project_dir = app.active_workspace_root().unwrap_or_default();
    let service = codegg::research::service::ResearchService::new(project_dir);

    let result = match section.as_str() {
        "Research Plan" => {
            if let Ok(bundle) = service.load_run(&run_id).await {
                if let Some(ref plan) = bundle.plan {
                    let content = format!(
                        "Scope: {}\n\nComparison Axes:\n{}\n\nSource Classes:\n{}\n\nExclusion Criteria:\n{}\n\nStopping Conditions:\n{}\n\nExpected Outputs:\n{}",
                        plan.scope,
                        bullet_list(&plan.comparison_axes),
                        bullet_list(&plan.source_classes),
                        bullet_list(&plan.exclusion_criteria),
                        bullet_list(&plan.stopping_conditions),
                        bullet_list(&plan.expected_outputs),
                    );
                    Some((
                        crate::components::dialogs::research::ReportSection::Report,
                        content,
                    ))
                } else {
                    None
                }
            } else {
                None
            }
        }
        "Sources" => {
            if let Ok(bundle) = service.load_run(&run_id).await {
                if bundle.sources.is_empty() {
                    Some((
                        crate::components::dialogs::research::ReportSection::Brief,
                        "No sources collected.".to_string(),
                    ))
                } else {
                    let lines: Vec<String> = bundle
                        .sources
                        .iter()
                        .enumerate()
                        .map(|(i, src)| {
                            let title = src.title.as_deref().unwrap_or(&src.uri);
                            format!(
                                "{}. {} [{:?}]\n   URI: {}",
                                i + 1,
                                title,
                                src.source_type,
                                src.uri
                            )
                        })
                        .collect();
                    Some((
                        crate::components::dialogs::research::ReportSection::Brief,
                        lines.join("\n\n"),
                    ))
                }
            } else {
                None
            }
        }
        "Claims" => {
            if let Ok(bundle) = service.load_run(&run_id).await {
                if bundle.claims.is_empty() {
                    Some((
                        crate::components::dialogs::research::ReportSection::AgentAnswer,
                        "No claims derived.".to_string(),
                    ))
                } else {
                    let lines: Vec<String> = bundle.claims.iter().map(|claim| {
                        format!("[{}] {} (confidence: {:?})\n   Evidence: {} sources\n   Caveats: {}",
                            claim.claim_type.as_str(), claim.text, claim.confidence,
                            claim.evidence_ids.len(),
                            if claim.caveats.is_empty() { "none".to_string() } else { claim.caveats.join("; ") })
                    }).collect();
                    Some((
                        crate::components::dialogs::research::ReportSection::AgentAnswer,
                        lines.join("\n\n"),
                    ))
                }
            } else {
                None
            }
        }
        "Contradictions" => {
            if let Ok(bundle) = service.load_run(&run_id).await {
                if bundle.contradictions.is_empty() {
                    Some((
                        crate::components::dialogs::research::ReportSection::Handoff,
                        "No contradictions detected.".to_string(),
                    ))
                } else {
                    let lines: Vec<String> = bundle
                        .contradictions
                        .iter()
                        .map(|c| {
                            format!(
                                "[{:?}] {}\n   Claims: {}",
                                c.severity,
                                c.description,
                                c.claim_ids.join(", ")
                            )
                        })
                        .collect();
                    Some((
                        crate::components::dialogs::research::ReportSection::Handoff,
                        lines.join("\n\n"),
                    ))
                }
            } else {
                None
            }
        }
        _ => None,
    };

    if let Some(ref mut browser) = app.dialog_state.research_browser {
        if let Some((section, content)) = result {
            browser.set_report_content(section, content);
        } else {
            report_missing_research_section(app);
        }
    }
}

pub(crate) fn start_research_list_runs(app: &mut App) {
    let request_id = app.dialog_state.research_request.begin();

    if let Some(ref mut browser) = app.dialog_state.research_browser {
        browser.loading = true;
    }

    let project_dir = app.active_workspace_root().unwrap_or_default();
    let tx = app.tui_cmd_tx.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Research,
        "research_list_runs",
        async move {
            let service = codegg::research::service::ResearchService::new(project_dir.clone());
            match service.list_runs().await {
                Ok(runs) => Some(TuiCommand::ResearchRunsLoaded {
                    request_id,
                    runs,
                    error: None,
                }),
                Err(e) => Some(TuiCommand::ResearchRunsLoaded {
                    request_id,
                    runs: Vec::new(),
                    error: Some(format!("Failed to list research runs: {}", e)),
                }),
            }
        },
    );
}

pub(crate) fn apply_research_runs_loaded(
    app: &mut App,
    request_id: u64,
    runs: Vec<codegg::research::service::ResearchRunSummary>,
    error: Option<String>,
) {
    if let Some(err) = error {
        if !app
            .dialog_state
            .research_request
            .fail(request_id, err.clone())
        {
            return;
        }
        report_research_failure(app, &err);
        if let Some(ref mut browser) = app.dialog_state.research_browser {
            browser.loading = false;
        }
        return;
    }

    if !app.dialog_state.research_request.finish(request_id) {
        return;
    }
    if let Some(ref mut browser) = app.dialog_state.research_browser {
        browser.loading = false;
        browser.set_runs(runs);
    }
}

pub(crate) fn start_research_load_run(app: &mut App, run_id: String) {
    let request_id = app.dialog_state.research_request.begin();

    if let Some(ref mut browser) = app.dialog_state.research_browser {
        browser.loading = true;
    }

    let project_dir = app.active_workspace_root().unwrap_or_default();
    let tx = app.tui_cmd_tx.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Research,
        "research_load_run",
        async move {
            let service = codegg::research::service::ResearchService::new(project_dir.clone());
            match service.load_run(&run_id).await {
                Ok(bundle) => Some(TuiCommand::ResearchRunLoaded {
                    request_id,
                    run_id,
                    bundle: Some(Box::new(bundle)),
                    error: None,
                }),
                Err(e) => Some(TuiCommand::ResearchRunLoaded {
                    request_id,
                    run_id,
                    bundle: None,
                    error: Some(format!("Failed to load research run: {}", e)),
                }),
            }
        },
    );
}

pub(crate) fn apply_research_run_loaded(
    app: &mut App,
    request_id: u64,
    _run_id: String,
    bundle: Option<Box<codegg::research::types::ResearchBundle>>,
    error: Option<String>,
) {
    if let Some(err) = error {
        if !app
            .dialog_state
            .research_request
            .fail(request_id, err.clone())
        {
            return;
        }
        report_research_failure(app, &err);
        if let Some(ref mut browser) = app.dialog_state.research_browser {
            browser.loading = false;
        }
        return;
    }

    if !app.dialog_state.research_request.finish(request_id) {
        return;
    }
    if let Some(ref mut browser) = app.dialog_state.research_browser {
        browser.loading = false;
        if let Some(bundle) = bundle {
            browser.set_bundle(*bundle);
        }
    }
}

pub(crate) fn start_research_load_section(app: &mut App, run_id: String, section: String) {
    let request_id = app.dialog_state.research_request.begin();

    let project_dir = app.active_workspace_root().unwrap_or_default();
    let tx = app.tui_cmd_tx.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Research,
        "research_load_section",
        async move {
            let service = codegg::research::service::ResearchService::new(project_dir.clone());

            let result = match section.as_str() {
                "Research Plan" => {
                    if let Ok(bundle) = service.load_run(&run_id).await {
                        if let Some(ref plan) = bundle.plan {
                            let content = format!(
                            "Scope: {}\n\nComparison Axes:\n{}\n\nSource Classes:\n{}\n\nExclusion Criteria:\n{}\n\nStopping Conditions:\n{}\n\nExpected Outputs:\n{}",
                            plan.scope,
                            bullet_list(&plan.comparison_axes),
                            bullet_list(&plan.source_classes),
                            bullet_list(&plan.exclusion_criteria),
                            bullet_list(&plan.stopping_conditions),
                            bullet_list(&plan.expected_outputs),
                        );
                            Some((
                                crate::components::dialogs::research::ReportSection::Report,
                                content,
                            ))
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                }
                "Sources" => {
                    if let Ok(bundle) = service.load_run(&run_id).await {
                        if bundle.sources.is_empty() {
                            Some((
                                crate::components::dialogs::research::ReportSection::Brief,
                                "No sources collected.".to_string(),
                            ))
                        } else {
                            let lines: Vec<String> = bundle
                                .sources
                                .iter()
                                .enumerate()
                                .map(|(i, src)| {
                                    let title = src.title.as_deref().unwrap_or(&src.uri);
                                    format!(
                                        "{}. {} [{:?}]\n   URI: {}",
                                        i + 1,
                                        title,
                                        src.source_type,
                                        src.uri
                                    )
                                })
                                .collect();
                            Some((
                                crate::components::dialogs::research::ReportSection::Brief,
                                lines.join("\n\n"),
                            ))
                        }
                    } else {
                        None
                    }
                }
                "Claims" => {
                    if let Ok(bundle) = service.load_run(&run_id).await {
                        if bundle.claims.is_empty() {
                            Some((
                                crate::components::dialogs::research::ReportSection::AgentAnswer,
                                "No claims derived.".to_string(),
                            ))
                        } else {
                            let lines: Vec<String> = bundle.claims.iter().map(|claim| {
                            format!("[{}] {} (confidence: {:?})\n   Evidence: {} sources\n   Caveats: {}",
                                claim.claim_type.as_str(), claim.text, claim.confidence,
                                claim.evidence_ids.len(),
                                if claim.caveats.is_empty() { "none".to_string() } else { claim.caveats.join("; ") })
                        }).collect();
                            Some((
                                crate::components::dialogs::research::ReportSection::AgentAnswer,
                                lines.join("\n\n"),
                            ))
                        }
                    } else {
                        None
                    }
                }
                "Contradictions" => {
                    if let Ok(bundle) = service.load_run(&run_id).await {
                        if bundle.contradictions.is_empty() {
                            Some((
                                crate::components::dialogs::research::ReportSection::Handoff,
                                "No contradictions detected.".to_string(),
                            ))
                        } else {
                            let lines: Vec<String> = bundle
                                .contradictions
                                .iter()
                                .map(|c| {
                                    format!(
                                        "[{:?}] {}\n   Claims: {}",
                                        c.severity,
                                        c.description,
                                        c.claim_ids.join(", ")
                                    )
                                })
                                .collect();
                            Some((
                                crate::components::dialogs::research::ReportSection::Handoff,
                                lines.join("\n\n"),
                            ))
                        }
                    } else {
                        None
                    }
                }
                _ => None,
            };

            Some(TuiCommand::ResearchSectionLoaded {
                request_id,
                section,
                content: result,
                error: None,
            })
        },
    );
}

pub(crate) fn apply_research_section_loaded(
    app: &mut App,
    request_id: u64,
    _section: String,
    content: Option<(crate::components::dialogs::research::ReportSection, String)>,
    error: Option<String>,
) {
    if let Some(err) = error {
        if !app
            .dialog_state
            .research_request
            .fail(request_id, err.clone())
        {
            return;
        }
        if let Some(ref mut browser) = app.dialog_state.research_browser {
            browser.loading = false;
        }
        report_section_failure(app, &err);
        return;
    }

    if !app.dialog_state.research_request.finish(request_id) {
        return;
    }
    if let Some(ref mut browser) = app.dialog_state.research_browser {
        browser.loading = false;
        if let Some((section_type, content)) = content {
            browser.set_report_content(section_type, content);
        } else {
            report_missing_research_section(app);
        }
    }
}

pub(crate) fn dispatch_research(app: &mut App, argument: &str) {
    let args = argument;
    app.ui_state.command_mode = false;
    if args.is_empty() {
        app.open_info_dialog(
            crate::components::dialogs::info::InfoType::Usage,
            vec!["Usage: /research <question> [--mode <mode>] [--depth <depth>]".to_string()],
        );
    } else {
        app.handle_research_command(args);
    }
}

pub(crate) fn dispatch_research_runs(app: &mut App) {
    app.ui_state.command_mode = false;
    app.handle_research_runs_command();
}

pub(crate) fn dispatch_research_open(app: &mut App, argument: &str) {
    let run_id = argument;
    app.ui_state.command_mode = false;
    if run_id.is_empty() {
        app.open_info_dialog(
            crate::components::dialogs::info::InfoType::Usage,
            vec!["Usage: /research open <run_id>".to_string()],
        );
    } else {
        app.handle_research_open_command(run_id);
    }
}

pub(crate) fn dispatch_research_show(app: &mut App, argument: &str) {
    let rest = argument;
    app.ui_state.command_mode = false;
    if rest.is_empty() {
        app.handle_research_runs_command();
    } else {
        let parts: Vec<&str> = rest.splitn(2, ' ').collect();
        let section = parts[0];
        let run_id = parts.get(1).copied().unwrap_or("").trim();
        if run_id.is_empty() {
            app.open_info_dialog(
                crate::components::dialogs::info::InfoType::Usage,
                vec![
                    "Usage: /research show <section> <run_id> (section: report, brief, claims, handoff)"
                        .to_string(),
                ],
            );
        } else {
            app.open_dialog(Dialog::ResearchBrowser);
            if let Some(ref mut browser) = app.dialog_state.research_browser {
                browser.loading = true;
            }
            let run_id_owned = run_id.to_string();
            let section_owned = section.to_string();
            if let Some(ref tx) = app.tui_cmd_tx {
                let _ = send_tui(
                    tx,
                    TuiCommand::ResearchLoadRun {
                        run_id: run_id_owned.clone(),
                    },
                );
                let _ = send_tui(
                    tx,
                    TuiCommand::ResearchLoadSection {
                        run_id: run_id_owned,
                        section: section_owned,
                    },
                );
            }
        }
    }
}
