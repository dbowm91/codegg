//! `/snippet`: the box, its forms, and the one literal insertion path.
//! The store is the daemon's; an unknown answer is never an empty list.

use crate::app::{App, Dialog, TuiCommand};
use crate::async_cmd::spawn_registered_tui_task;
use crate::components::component::DialogType;
use crate::components::dialogs::snippet::{SnippetDialog, SnippetRecord};
use crate::task_lifecycle::TuiTaskKind;
use codegg::core::{SnippetClientResult, SnippetLibraryClientResult};
use codegg::protocol::core::{
    SnippetDeleteDto, SnippetErrorDto, SnippetExportDto, SnippetImportDto, SnippetUpsertDto,
};

const SNIPPET_LIST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnippetIntent {
    Refresh,
    Insert {
        body: String,
    },
    InsertTitle {
        title: String,
    },
    Upsert {
        id: Option<String>,
        title: String,
        body: String,
        expected_revision: Option<u64>,
    },
    Delete {
        id: String,
        expected_revision: u64,
    },
    ImportLibrary {
        path: std::path::PathBuf,
    },
    ExportLibrary {
        path: std::path::PathBuf,
        overwrite: bool,
    },
    Close,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnippetListPurpose {
    Open,
    Refresh,
    PanelSection,
    InsertTitle { title: String },
    EditTitle { title: String },
    DeleteTitle { title: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnippetWriteOutcome {
    Upserted(SnippetRecord),
    Deleted(SnippetRecord),
    Conflict { id: String },
    Refused(String),
    Unavailable(String),
}

/// The answer to one library import or export, as the box paints it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnippetLibraryOutcome {
    Imported {
        summary: String,
        refusals: Vec<String>,
    },
    Exported {
        summary: String,
    },
    Failed {
        code: String,
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TitleResolution {
    One(SnippetRecord),
    Missing,
    Ambiguous(Vec<String>),
}

pub fn resolve_title(records: &[SnippetRecord], title: &str) -> TitleResolution {
    let title = title.trim();
    let matches: Vec<&SnippetRecord> = records
        .iter()
        .filter(|record| record.title == title)
        .collect();
    match matches.as_slice() {
        [] => TitleResolution::Missing,
        [one] => TitleResolution::One((*one).clone()),
        many => {
            let mut ids: Vec<String> = many.iter().map(|record| record.id.clone()).collect();
            ids.sort();
            TitleResolution::Ambiguous(ids)
        }
    }
}

pub fn insert_body(app: &mut App, body: &str) {
    if body.is_empty() {
        return;
    }
    app.prompt_state.prompt.paste(body.to_string());
}

pub fn unavailable_sentence() -> String {
    crate::components::dialogs::snippet::SNIPPETS_UNAVAILABLE.to_string()
}

fn describe_refusal(error: &SnippetErrorDto) -> String {
    match error {
        SnippetErrorDto::DescriptionBound { max_bytes } => {
            format!("the title may be at most {max_bytes} bytes")
        }
        SnippetErrorDto::CommandBound { max_bytes } => {
            format!("the body may be at most {max_bytes} bytes")
        }
        SnippetErrorDto::TagCountBound { max_tags } => {
            format!("a snippet may carry at most {max_tags} tags")
        }
        SnippetErrorDto::TagBound { max_bytes } => {
            format!("a tag may be at most {max_bytes} bytes")
        }
        SnippetErrorDto::RecordCountBound { max_records } => {
            format!("at most {max_records} snippets may be stored")
        }
        SnippetErrorDto::TotalCommandBytesBound { max_bytes } => {
            format!("the store holds at most {max_bytes} bytes of snippet bodies")
        }
        SnippetErrorDto::RevisionConflict { id, .. } => {
            format!("snippet {id} changed while you were editing it")
        }
        SnippetErrorDto::CreateWithRevision => "a new snippet cannot carry a revision".to_string(),
        SnippetErrorDto::RevisionOutOfRange => "the revision is out of range".to_string(),
        SnippetErrorDto::RevisionExhausted => "the revision range is exhausted".to_string(),
        SnippetErrorDto::NotFound { id } => format!("no snippet with id {id}"),
        SnippetErrorDto::AlreadyDeleted { id } => format!("snippet {id} is already deleted"),
        SnippetErrorDto::AmbiguousDescription { description, ids } => format!(
            "{} snippets are titled {description}: {}",
            ids.len(),
            ids.join(", ")
        ),
        SnippetErrorDto::Unavailable { message } => message.clone(),
    }
}

fn outcome_of_upsert(
    result: SnippetClientResult<codegg::protocol::core::SnippetDto>,
) -> SnippetWriteOutcome {
    match result {
        SnippetClientResult::Success(dto) => {
            SnippetWriteOutcome::Upserted(SnippetRecord::from_dto(&dto))
        }
        SnippetClientResult::Refused(error) => match &error {
            SnippetErrorDto::RevisionConflict { id, .. } => {
                SnippetWriteOutcome::Conflict { id: id.clone() }
            }
            SnippetErrorDto::Unavailable { message } => {
                SnippetWriteOutcome::Unavailable(message.clone())
            }
            other => SnippetWriteOutcome::Refused(describe_refusal(other)),
        },
        SnippetClientResult::Unavailable { message, .. } => {
            SnippetWriteOutcome::Unavailable(message)
        }
    }
}

fn outcome_of_delete(
    result: SnippetClientResult<codegg::protocol::core::SnippetDto>,
) -> SnippetWriteOutcome {
    match result {
        SnippetClientResult::Success(dto) => {
            SnippetWriteOutcome::Deleted(SnippetRecord::from_dto(&dto))
        }
        SnippetClientResult::Refused(error) => match &error {
            SnippetErrorDto::RevisionConflict { id, .. } => {
                SnippetWriteOutcome::Conflict { id: id.clone() }
            }
            SnippetErrorDto::Unavailable { message } => {
                SnippetWriteOutcome::Unavailable(message.clone())
            }
            other => SnippetWriteOutcome::Refused(describe_refusal(other)),
        },
        SnippetClientResult::Unavailable { message, .. } => {
            SnippetWriteOutcome::Unavailable(message)
        }
    }
}

pub fn open_box(app: &mut App, purpose: SnippetListPurpose) {
    ensure_box(app);
    start_list(app, purpose);
}

fn ensure_box(app: &mut App) {
    if !app.focus_manager.has_dialog(DialogType::Snippets) {
        let dialog = SnippetDialog::new(std::sync::Arc::clone(&app.ui_state.theme));
        app.push_dialog(Dialog::Snippets, Box::new(dialog));
    }
    if let Some(dialog) = app.focus_manager.dialog_mut_any::<SnippetDialog>() {
        dialog.clear_notice();
    }
}

pub fn dispatch_snippet(app: &mut App, argument: &str) {
    let argument = argument.trim();
    if argument.is_empty() {
        open_box(app, SnippetListPurpose::Open);
        return;
    }
    match argument {
        "add" => {
            open_box(app, SnippetListPurpose::Open);
            if let Some(dialog) = app.focus_manager.dialog_mut_any::<SnippetDialog>() {
                dialog.begin_add();
            }
        }
        "edit" => open_box(app, SnippetListPurpose::Open),
        "delete" => open_box(app, SnippetListPurpose::Open),
        other => {
            let (form, rest) = other.split_once(' ').unwrap_or((other, ""));
            let rest = rest.trim();
            match (form, rest.is_empty()) {
                ("edit", false) => start_list(
                    app,
                    SnippetListPurpose::EditTitle {
                        title: rest.to_string(),
                    },
                ),
                ("delete", false) => start_list(
                    app,
                    SnippetListPurpose::DeleteTitle {
                        title: rest.to_string(),
                    },
                ),
                ("add", true) | ("edit", true) | ("delete", true) => {
                    open_box(app, SnippetListPurpose::Open)
                }
                ("import", false) => {
                    if let Some(path) = library_path(app, rest, "import") {
                        start_import(app, path);
                    }
                }
                ("export", false) => {
                    let (path, overwrite) = split_overwrite(rest);
                    if let Some(path) = library_path(app, path, "export") {
                        start_export(app, path, overwrite);
                    }
                }
                _ => start_list(
                    app,
                    SnippetListPurpose::InsertTitle {
                        title: other.to_string(),
                    },
                ),
            }
        }
    }
}

pub fn start_list(app: &mut App, purpose: SnippetListPurpose) {
    let Some(core_client) = app.core_client.clone() else {
        apply_snippets_loaded(app, purpose, Err("no daemon connection".to_string()));
        return;
    };
    let Some(command_tx) = app.tui_cmd_tx.clone() else {
        apply_snippets_loaded(
            app,
            purpose,
            Err("TUI command channel unavailable".to_string()),
        );
        return;
    };
    app.sidebar.set_snippets_loading();
    let request_id = uuid::Uuid::new_v4().to_string();
    let _ = spawn_registered_tui_task(
        Some(command_tx),
        &mut app.task_registry,
        TuiTaskKind::Command,
        "snippets_list",
        async move {
            let result =
                tokio::time::timeout(SNIPPET_LIST_TIMEOUT, core_client.list_snippets(request_id))
                    .await;
            let result = match result {
                Ok(Ok(SnippetClientResult::Success(snippets))) => {
                    Ok(snippets.iter().map(SnippetRecord::from_dto).collect())
                }
                Ok(Ok(SnippetClientResult::Refused(error))) => Err(describe_refusal(&error)),
                Ok(Ok(SnippetClientResult::Unavailable { message, .. })) => Err(message),
                Ok(Err(error)) => Err(error.to_string()),
                Err(_) => Err(format!(
                    "snippet list request timed out after {} seconds",
                    SNIPPET_LIST_TIMEOUT.as_secs()
                )),
            };
            Some(TuiCommand::SnippetsLoaded { purpose, result })
        },
    );
}

pub fn apply_snippets_loaded(
    app: &mut App,
    purpose: SnippetListPurpose,
    result: Result<Vec<SnippetRecord>, String>,
) {
    let records = match &result {
        Ok(records) => {
            app.sidebar.set_snippets(
                records
                    .iter()
                    .map(|record| crate::components::sidebar::SidebarSnippet {
                        id: record.id.clone(),
                        title: record.title.clone(),
                    })
                    .collect(),
            );
            records.clone()
        }
        Err(reason) => {
            app.sidebar.set_snippets_unavailable(reason.clone());
            app.messages_state
                .toasts
                .warning(&format!("Snippet list unavailable: {reason}"));
            Vec::new()
        }
    };

    let box_wanted = matches!(
        purpose,
        SnippetListPurpose::Open
            | SnippetListPurpose::Refresh
            | SnippetListPurpose::EditTitle { .. }
            | SnippetListPurpose::DeleteTitle { .. }
    );
    if box_wanted {
        if !app.focus_manager.has_dialog(DialogType::Snippets) {
            let dialog = SnippetDialog::new(std::sync::Arc::clone(&app.ui_state.theme));
            app.push_dialog(Dialog::Snippets, Box::new(dialog));
        }
        if let Some(dialog) = app.focus_manager.dialog_mut_any::<SnippetDialog>() {
            match &result {
                Ok(_) => dialog.set_records(records.clone()),
                Err(reason) => dialog.set_unavailable(reason.clone()),
            }
        }
    }

    match purpose {
        SnippetListPurpose::Open
        | SnippetListPurpose::Refresh
        | SnippetListPurpose::PanelSection => {}
        SnippetListPurpose::InsertTitle { title } => match &result {
            Ok(_) => apply_resolution(app, resolve_title(&records, &title), &title),
            Err(_) => report(app, unavailable_sentence()),
        },
        SnippetListPurpose::EditTitle { title } => match &result {
            Ok(_) => match resolve_title(&records, &title) {
                TitleResolution::One(record) => {
                    if let Some(dialog) = app.focus_manager.dialog_mut_any::<SnippetDialog>() {
                        dialog.begin_edit(Some(&record.id));
                    }
                }
                TitleResolution::Missing => report(app, format!("no snippet is titled {title}")),
                TitleResolution::Ambiguous(ids) => report(
                    app,
                    format!(
                        "{} snippets are titled {title}: {}",
                        ids.len(),
                        ids.join(", ")
                    ),
                ),
            },
            Err(_) => report(app, unavailable_sentence()),
        },
        SnippetListPurpose::DeleteTitle { title } => match &result {
            Ok(_) => match resolve_title(&records, &title) {
                TitleResolution::One(record) => {
                    if let Some(dialog) = app.focus_manager.dialog_mut_any::<SnippetDialog>() {
                        dialog.begin_delete(Some(&record.id));
                    }
                }
                TitleResolution::Missing => report(app, format!("no snippet is titled {title}")),
                TitleResolution::Ambiguous(ids) => report(
                    app,
                    format!(
                        "{} snippets are titled {title}: {}",
                        ids.len(),
                        ids.join(", ")
                    ),
                ),
            },
            Err(_) => report(app, unavailable_sentence()),
        },
    }
}

fn apply_resolution(app: &mut App, resolution: TitleResolution, title: &str) {
    match resolution {
        TitleResolution::One(record) => insert_body(app, &record.body),
        TitleResolution::Missing => report(app, format!("no snippet is titled {title}")),
        TitleResolution::Ambiguous(ids) => report(
            app,
            format!(
                "{} snippets are titled {title}: {}",
                ids.len(),
                ids.join(", ")
            ),
        ),
    }
}

fn report(app: &mut App, sentence: String) {
    app.show_short_or_info(
        crate::components::dialogs::info::InfoType::Usage,
        vec![sentence],
    );
}

pub fn start_upsert(
    app: &mut App,
    id: Option<String>,
    title: String,
    body: String,
    expected_revision: Option<u64>,
) {
    let Some(core_client) = app.core_client.clone() else {
        apply_write_finished(
            app,
            SnippetWriteOutcome::Unavailable("no daemon connection".to_string()),
        );
        return;
    };
    let request_id = uuid::Uuid::new_v4().to_string();
    let request = SnippetUpsertDto {
        id,
        description: title,
        command: body,
        tag: Vec::new(),
        output: String::new(),
        folders: Vec::new(),
        favorite: false,
        expected_revision,
    };
    let _ = spawn_registered_tui_task(
        app.tui_cmd_tx.clone(),
        &mut app.task_registry,
        TuiTaskKind::Command,
        "snippets_upsert",
        async move {
            let outcome = match core_client.upsert_snippet(request_id, request).await {
                Ok(result) => outcome_of_upsert(result),
                Err(error) => SnippetWriteOutcome::Unavailable(error.to_string()),
            };
            Some(TuiCommand::SnippetWriteFinished { outcome })
        },
    );
}

pub fn start_delete(app: &mut App, id: String, expected_revision: u64) {
    let Some(core_client) = app.core_client.clone() else {
        apply_write_finished(
            app,
            SnippetWriteOutcome::Unavailable("no daemon connection".to_string()),
        );
        return;
    };
    let request_id = uuid::Uuid::new_v4().to_string();
    let request = SnippetDeleteDto {
        id,
        expected_revision,
    };
    let _ = spawn_registered_tui_task(
        app.tui_cmd_tx.clone(),
        &mut app.task_registry,
        TuiTaskKind::Command,
        "snippets_delete",
        async move {
            let outcome = match core_client.delete_snippet(request_id, request).await {
                Ok(result) => outcome_of_delete(result),
                Err(error) => SnippetWriteOutcome::Unavailable(error.to_string()),
            };
            Some(TuiCommand::SnippetWriteFinished { outcome })
        },
    );
}

/// Split the explicit overwrite confirmation from an export argument.
fn split_overwrite(rest: &str) -> (&str, bool) {
    let trimmed = rest.trim_end();
    if let Some(prefix) = trimmed.strip_suffix("--overwrite") {
        if prefix.ends_with(char::is_whitespace) {
            return (prefix.trim_end(), true);
        }
    }
    (rest, false)
}

/// The daemon never resolves a library path, so the box never sends one that
/// is relative or empty: both are refused here with a sentence.
fn library_path(app: &mut App, text: &str, form: &str) -> Option<std::path::PathBuf> {
    let text = text.trim();
    if text.is_empty() {
        report(
            app,
            format!("a snippet {form} needs a file path; no default library is read"),
        );
        return None;
    }
    let path = std::path::PathBuf::from(text);
    if !path.is_absolute() {
        report(
            app,
            format!("a snippet {form} needs an absolute file path; {text:?} is relative"),
        );
        return None;
    }
    Some(path)
}

fn library_name(path: &std::path::Path) -> String {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())
        .unwrap_or("imported")
        .to_string()
}

fn import_summary(report: &codegg::protocol::core::SnippetImportReportDto) -> String {
    let mut summary = format!(
        "imported {}, skipped {}, refused {}",
        report.imported, report.skipped, report.refused
    );
    if report.omitted_refusals > 0 {
        summary.push_str(&format!(
            "; {} more refused records not listed",
            report.omitted_refusals
        ));
    }
    summary
}

fn describe_refusal_row(row: &codegg::protocol::core::SnippetImportRefusalDto) -> String {
    format!("{} ({}): {}", row.name, row.field, row.message)
}

fn notice_or_report(app: &mut App, sentence: String) {
    if let Some(dialog) = app.focus_manager.dialog_mut_any::<SnippetDialog>() {
        dialog.set_notice(sentence);
    } else {
        report(app, sentence);
    }
}

pub fn start_import(app: &mut App, path: std::path::PathBuf) {
    ensure_box(app);
    let Some(core_client) = app.core_client.clone() else {
        apply_library_finished(
            app,
            SnippetLibraryOutcome::Failed {
                code: "unavailable".to_string(),
                message: "no daemon connection".to_string(),
            },
        );
        return;
    };
    let request_id = uuid::Uuid::new_v4().to_string();
    let request = SnippetImportDto {
        path: path.display().to_string(),
        origin_library: library_name(&path),
    };
    let _ = spawn_registered_tui_task(
        app.tui_cmd_tx.clone(),
        &mut app.task_registry,
        TuiTaskKind::Command,
        "snippets_import",
        async move {
            let outcome = match core_client
                .import_snippet_library(request_id, request)
                .await
            {
                Ok(SnippetLibraryClientResult::Success(report)) => {
                    SnippetLibraryOutcome::Imported {
                        summary: import_summary(&report),
                        refusals: report.refusals.iter().map(describe_refusal_row).collect(),
                    }
                }
                Ok(SnippetLibraryClientResult::Failed { code, message }) => {
                    SnippetLibraryOutcome::Failed { code, message }
                }
                Err(error) => SnippetLibraryOutcome::Failed {
                    code: "transport".to_string(),
                    message: error.to_string(),
                },
            };
            Some(TuiCommand::SnippetLibraryFinished { outcome })
        },
    );
}

pub fn start_export(app: &mut App, path: std::path::PathBuf, overwrite: bool) {
    ensure_box(app);
    let Some(core_client) = app.core_client.clone() else {
        apply_library_finished(
            app,
            SnippetLibraryOutcome::Failed {
                code: "unavailable".to_string(),
                message: "no daemon connection".to_string(),
            },
        );
        return;
    };
    let request_id = uuid::Uuid::new_v4().to_string();
    let request = SnippetExportDto {
        path: path.display().to_string(),
        overwrite,
    };
    let _ = spawn_registered_tui_task(
        app.tui_cmd_tx.clone(),
        &mut app.task_registry,
        TuiTaskKind::Command,
        "snippets_export",
        async move {
            let outcome = match core_client
                .export_snippet_library(request_id, request)
                .await
            {
                Ok(SnippetLibraryClientResult::Success(report)) => {
                    SnippetLibraryOutcome::Exported {
                        summary: format!(
                            "exported {} records and {} folders to {}",
                            report.records, report.folders, report.path
                        ),
                    }
                }
                Ok(SnippetLibraryClientResult::Failed { code, message }) => {
                    SnippetLibraryOutcome::Failed { code, message }
                }
                Err(error) => SnippetLibraryOutcome::Failed {
                    code: "transport".to_string(),
                    message: error.to_string(),
                },
            };
            Some(TuiCommand::SnippetLibraryFinished { outcome })
        },
    );
}

/// Paint one library answer. A failure leaves the listed corpus untouched:
/// a refused file is never rendered as an empty library.
pub fn apply_library_finished(app: &mut App, outcome: SnippetLibraryOutcome) {
    match outcome {
        SnippetLibraryOutcome::Imported { summary, refusals } => {
            notice_or_report(app, summary.clone());
            if !refusals.is_empty() {
                let mut lines = vec![summary];
                lines.extend(refusals);
                app.show_short_or_info(crate::components::dialogs::info::InfoType::Usage, lines);
            }
            start_list(app, SnippetListPurpose::Refresh);
        }
        SnippetLibraryOutcome::Exported { summary } => notice_or_report(app, summary),
        SnippetLibraryOutcome::Failed { code, message } => {
            let sentence = if code == "overwrite_refused" {
                format!("{message}; rerun with `export <path> --overwrite` to replace it")
            } else {
                message
            };
            notice_or_report(app, sentence);
        }
    }
}

pub fn apply_write_finished(app: &mut App, outcome: SnippetWriteOutcome) {
    match outcome {
        SnippetWriteOutcome::Upserted(record) => {
            if let Some(dialog) = app.focus_manager.dialog_mut_any::<SnippetDialog>() {
                dialog.end_editor();
                dialog.set_notice(format!("saved {}", record.title));
            }
            start_list(app, SnippetListPurpose::Refresh);
        }
        SnippetWriteOutcome::Deleted(record) => {
            if let Some(dialog) = app.focus_manager.dialog_mut_any::<SnippetDialog>() {
                dialog.end_delete();
                dialog.remove_record(&record.id);
                dialog.set_notice(format!("deleted {}", record.title));
            }
            start_list(app, SnippetListPurpose::Refresh);
        }
        SnippetWriteOutcome::Conflict { .. } => {
            if let Some(dialog) = app.focus_manager.dialog_mut_any::<SnippetDialog>() {
                dialog.set_notice("snippet changed elsewhere; reloaded".to_string());
            }
            start_list(app, SnippetListPurpose::Refresh);
        }
        SnippetWriteOutcome::Refused(sentence) => {
            if let Some(dialog) = app.focus_manager.dialog_mut_any::<SnippetDialog>() {
                dialog.set_notice(sentence);
            }
        }
        SnippetWriteOutcome::Unavailable(reason) => {
            if let Some(dialog) = app.focus_manager.dialog_mut_any::<SnippetDialog>() {
                dialog.set_unavailable(reason.clone());
            }
            app.sidebar.set_snippets_unavailable(reason);
        }
    }
}

pub fn handle_intent(app: &mut App, intent: SnippetIntent) {
    match intent {
        SnippetIntent::Refresh => start_list(app, SnippetListPurpose::PanelSection),
        SnippetIntent::Insert { body } => insert_body(app, &body),
        SnippetIntent::InsertTitle { title } => {
            start_list(app, SnippetListPurpose::InsertTitle { title })
        }
        SnippetIntent::Upsert {
            id,
            title,
            body,
            expected_revision,
        } => start_upsert(app, id, title, body, expected_revision),
        SnippetIntent::Delete {
            id,
            expected_revision,
        } => start_delete(app, id, expected_revision),
        SnippetIntent::ImportLibrary { path } => start_import(app, path),
        SnippetIntent::ExportLibrary { path, overwrite } => start_export(app, path, overwrite),
        SnippetIntent::Close => {
            app.close_dialog();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(id: &str, title: &str, body: &str) -> SnippetRecord {
        SnippetRecord {
            id: id.to_string(),
            title: title.to_string(),
            body: body.to_string(),
            revision: 1,
        }
    }

    fn app() -> App {
        App::new_for_testing(std::env::temp_dir().to_string_lossy().into_owned())
    }

    fn rendered_sidebar(app: &App) -> String {
        let area = ratatui::layout::Rect::new(0, 0, 100, 80);
        let mut buffer = ratatui::buffer::Buffer::empty(area);
        ratatui::widgets::Widget::render(&app.sidebar, area, &mut buffer);
        buffer.content.iter().map(|cell| cell.symbol()).collect()
    }

    struct OfflineClient;

    #[async_trait::async_trait]
    impl codegg::core::CoreClient for OfflineClient {
        async fn request(
            &self,
            _request: codegg::protocol::core::RequestEnvelope<codegg::protocol::core::CoreRequest>,
        ) -> Result<codegg::protocol::core::CoreResponse, codegg::error::AppError> {
            Err(codegg::error::AppError::Tui("offline".to_string()))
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

    struct SnippetListClient {
        snippet: codegg::protocol::core::SnippetDto,
        list_calls: std::sync::atomic::AtomicUsize,
    }

    impl SnippetListClient {
        fn new(title: &str, body: &str) -> Self {
            Self {
                snippet: codegg::protocol::core::SnippetDto {
                    id: "snippet-1".to_string(),
                    description: title.to_string(),
                    command: body.to_string(),
                    tag: Vec::new(),
                    output: String::new(),
                    folders: Vec::new(),
                    favorite: false,
                    created_at: 1,
                    updated_at: 1,
                    device_id: String::new(),
                    deleted: false,
                    revision: 1,
                },
                list_calls: std::sync::atomic::AtomicUsize::new(0),
            }
        }
    }

    #[async_trait::async_trait]
    impl codegg::core::CoreClient for SnippetListClient {
        async fn request(
            &self,
            request: codegg::protocol::core::RequestEnvelope<codegg::protocol::core::CoreRequest>,
        ) -> Result<codegg::protocol::core::CoreResponse, codegg::error::AppError> {
            match request.payload {
                codegg::protocol::core::CoreRequest::SnippetList => {
                    self.list_calls
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    Ok(codegg::protocol::core::CoreResponse::SnippetList {
                        snippets: vec![self.snippet.clone()],
                    })
                }
                other => Err(codegg::error::AppError::Tui(format!(
                    "unexpected request: {other:?}"
                ))),
            }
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

    async fn type_snippet_command_and_apply_result(title: &str) {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        let body = format!("body for {title} <name=prod>\n");
        let client = std::sync::Arc::new(SnippetListClient::new(title, &body));
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        let mut app = app();
        app.tui_cmd_tx = Some(tx);
        app.tui_cmd_rx = Some(rx);
        app.core_client = Some(client.clone());

        for character in format!("/snippet {title}").chars() {
            app.on_key(KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE));
        }
        assert!(
            app.ui_state.command_mode,
            "typing slash at cursor 0 enters command mode"
        );
        assert_eq!(app.prompt_state.prompt.text(), format!("/snippet {title}"));

        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let completion = tokio::time::timeout(
            std::time::Duration::from_millis(250),
            app.tui_cmd_rx
                .as_mut()
                .expect("the test command channel exists")
                .recv(),
        )
        .await
        .ok()
        .flatten();
        let completion =
            completion.expect("Enter on a typed snippet title must send its list completion");
        assert!(
            matches!(
                &completion,
                TuiCommand::SnippetsLoaded {
                    purpose: SnippetListPurpose::InsertTitle { title: requested },
                    ..
                } if requested == title
            ),
            "the slash resolver must preserve the complete title through dispatch: {completion:?}"
        );
        crate::runtime::command_dispatch::dispatch_tui_command(&mut app, completion).await;

        assert_eq!(
            client.list_calls.load(std::sync::atomic::Ordering::Relaxed),
            1,
            "the typed title dispatches one snippet list request"
        );
        assert_eq!(
            app.prompt_state.prompt.text(),
            body,
            "Enter on /snippet {title} should insert the matching stored body"
        );
    }

    async fn apply_sidebar_list(app: &mut App) {
        let mut rx = app.tui_cmd_rx.take().expect("channel was initialized");
        loop {
            let command = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
                .await
                .ok()
                .flatten()
                .expect("the snippet list completion arrives on the shared command channel");
            match command {
                TuiCommand::SnippetsLoaded { purpose, result } => {
                    apply_snippets_loaded(app, purpose, result);
                    return;
                }
                TuiCommand::GitSidebarRefreshFinished { .. } => {}
                other => panic!("expected snippet list completion, got {other:?}"),
            }
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn sidebar_refresh_waits_for_both_client_and_command_channel() {
        let mut client_first = app();
        client_first.set_core_client(std::sync::Arc::new(OfflineClient));
        assert!(!client_first.sidebar.snippets_loading());
        client_first.ensure_tui_cmd_channel();
        assert!(client_first.sidebar.snippets_loading());
        apply_sidebar_list(&mut client_first).await;
        assert_eq!(
            client_first.sidebar.snippets_unavailable(),
            Some("tui error: offline")
        );

        let mut channel_first = app();
        channel_first.ensure_tui_cmd_channel();
        assert!(!channel_first.sidebar.snippets_loading());
        channel_first.set_core_client(std::sync::Arc::new(OfflineClient));
        assert!(channel_first.sidebar.snippets_loading());
        apply_sidebar_list(&mut channel_first).await;
        assert_eq!(
            channel_first.sidebar.snippets_unavailable(),
            Some("tui error: offline")
        );
    }

    #[test]
    fn a_sender_only_test_channel_does_not_trigger_the_sidebar_refresh() {
        let mut app = app();
        let (tx, _rx) = tokio::sync::mpsc::channel(1);
        app.tui_cmd_tx = Some(tx);

        app.set_core_client(std::sync::Arc::new(OfflineClient));

        assert!(!app.sidebar.snippets_loading());
    }

    #[test]
    fn a_body_reaches_the_composer_verbatim_with_its_placeholder() {
        let mut app = app();
        app.prompt_state.prompt.set_text("echo ".to_string());
        insert_body(&mut app, "deploy <name=prod>\n");
        assert_eq!(
            app.prompt_state.prompt.text(),
            "echo deploy <name=prod>\n",
            "the body is inserted at the caret with no expansion"
        );
    }

    #[test]
    fn insertion_submits_nothing_and_leaves_the_turn_unstarted() {
        let mut app = app();
        insert_body(&mut app, "make test");
        assert_eq!(app.prompt_state.prompt.text(), "make test");
        assert!(
            !app.prompt_state.pending_send,
            "an insertion must not queue a submission"
        );
    }

    #[test]
    fn an_empty_body_inserts_nothing() {
        let mut app = app();
        app.prompt_state.prompt.set_text("kept".to_string());
        insert_body(&mut app, "");
        assert_eq!(
            app.prompt_state.prompt.text(),
            "kept",
            "an empty body cannot exist in the store and inserts nothing"
        );
    }

    #[test]
    fn two_records_under_one_title_refuse_with_the_count_and_every_id() {
        let records = vec![
            record("id-b", "daily", "b"),
            record("id-a", "daily", "a"),
            record("other", "weekly", "c"),
        ];
        assert_eq!(
            resolve_title(&records, "daily"),
            TitleResolution::Ambiguous(vec!["id-a".to_string(), "id-b".to_string()])
        );
    }

    #[test]
    fn a_title_no_record_carries_resolves_to_missing() {
        let records = vec![record("id-a", "daily", "a")];
        assert_eq!(resolve_title(&records, "weekly"), TitleResolution::Missing);
        assert_eq!(
            resolve_title(&records, "daily"),
            TitleResolution::One(record("id-a", "daily", "a"))
        );
    }

    #[test]
    fn every_bound_refusal_names_its_own_number() {
        assert_eq!(
            describe_refusal(&SnippetErrorDto::CommandBound { max_bytes: 16_384 }),
            "the body may be at most 16384 bytes"
        );
        assert_eq!(
            describe_refusal(&SnippetErrorDto::RecordCountBound { max_records: 1_000 }),
            "at most 1000 snippets may be stored"
        );
    }

    #[test]
    fn an_over_bound_body_refusal_keeps_content_and_names_the_limit() {
        use crate::components::component::Component;
        use crossterm::event::{KeyCode, KeyEvent};

        let mut app = app();
        ensure_box(&mut app);
        let body = "x".repeat(16_385);
        {
            let dialog = app
                .focus_manager
                .dialog_mut_any::<SnippetDialog>()
                .expect("the snippet box is open");
            dialog.begin_add();
            for ch in "Build".chars() {
                dialog.handle_key(KeyEvent::from(KeyCode::Char(ch)));
            }
            dialog.handle_key(KeyEvent::from(KeyCode::Tab));
            for ch in body.chars() {
                dialog.handle_key(KeyEvent::from(KeyCode::Char(ch)));
            }
            assert_eq!(dialog.editor().unwrap().body, body);
        }

        let refused = outcome_of_upsert(SnippetClientResult::Refused(
            SnippetErrorDto::CommandBound { max_bytes: 16_384 },
        ));
        apply_write_finished(&mut app, refused);

        let dialog = app
            .focus_manager
            .dialog_mut_any::<SnippetDialog>()
            .expect("the refused editor remains open");
        assert_eq!(dialog.notice(), Some("the body may be at most 16384 bytes"));
        assert_eq!(
            dialog.editor().unwrap().body,
            body,
            "the body is not truncated"
        );
    }

    #[test]
    fn an_unknown_tag_refusal_is_the_unavailable_sentence() {
        let outcome = outcome_of_upsert(SnippetClientResult::Unavailable {
            code: "unknown_request_tag".to_string(),
            message: "unknown request tag".to_string(),
        });
        assert!(
            matches!(outcome, SnippetWriteOutcome::Unavailable(_)),
            "an older daemon's refusal is not a typed bound: {outcome:?}"
        );
        assert_eq!(unavailable_sentence(), "snippets unavailable");
    }

    #[test]
    fn an_import_path_never_falls_through_to_a_title_insertion() {
        let mut app = app();
        dispatch_snippet(&mut app, "import /tmp/library.toml");
        let dialog = app
            .focus_manager
            .dialog_mut_any::<SnippetDialog>()
            .expect("the path form opens the box");
        assert_eq!(
            dialog.notice(),
            Some("no daemon connection"),
            "the import is dispatched, not read as a title"
        );
        assert!(
            app.prompt_state.prompt.text().is_empty(),
            "an import inserts no snippet body"
        );
    }

    #[test]
    fn an_export_path_is_dispatched_and_parses_the_explicit_overwrite() {
        let mut app = app();
        dispatch_snippet(&mut app, "export /tmp/library.toml --overwrite");
        let dialog = app
            .focus_manager
            .dialog_mut_any::<SnippetDialog>()
            .expect("the path form opens the box");
        assert_eq!(dialog.notice(), Some("no daemon connection"));
        assert_eq!(
            split_overwrite("/tmp/library.toml --overwrite"),
            ("/tmp/library.toml", true)
        );
        assert_eq!(
            split_overwrite("/tmp/library--overwrite"),
            ("/tmp/library--overwrite", false),
            "a suffix that is part of the name is not a confirmation"
        );
        assert_eq!(
            split_overwrite("/tmp/library.toml"),
            ("/tmp/library.toml", false)
        );
    }

    #[test]
    fn a_relative_or_missing_library_path_is_refused_before_the_daemon() {
        let mut app = app();
        assert!(library_path(&mut app, "", "import").is_none());
        assert!(library_path(&mut app, "library.toml", "export").is_none());
        assert_eq!(
            library_path(&mut app, "/tmp/library.toml", "import"),
            Some(std::path::PathBuf::from("/tmp/library.toml"))
        );
    }

    #[test]
    fn a_refused_library_leaves_the_listed_corpus_untouched() {
        let mut app = app();
        ensure_box(&mut app);
        if let Some(dialog) = app.focus_manager.dialog_mut_any::<SnippetDialog>() {
            dialog.set_records(vec![record("id-a", "daily", "a")]);
        }
        apply_library_finished(
            &mut app,
            SnippetLibraryOutcome::Failed {
                code: "mixed_container".to_string(),
                message: "the file mixes container spellings".to_string(),
            },
        );
        let dialog = app
            .focus_manager
            .dialog_mut_any::<SnippetDialog>()
            .expect("the box stays open");
        assert_eq!(dialog.notice(), Some("the file mixes container spellings"));
        assert_eq!(
            dialog.selected_record().map(|record| record.id.as_str()),
            Some("id-a"),
            "a refused file is never rendered as an empty corpus"
        );
    }

    #[test]
    fn an_import_report_names_each_refused_record_by_field() {
        let row = codegg::protocol::core::SnippetImportRefusalDto {
            name: "huge command record".to_string(),
            field: "command".to_string(),
            message: "a command may be at most 16384 bytes".to_string(),
        };
        let line = describe_refusal_row(&row);
        assert!(line.contains("huge command record"), "{line}");
        assert!(line.contains("command"), "{line}");
        assert!(line.contains("16384"), "{line}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn single_word_snippet_title_dispatches_and_inserts_body() {
        type_snippet_command_and_apply_result("weekly").await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn multi_word_snippet_title_dispatches_and_inserts_body() {
        type_snippet_command_and_apply_result("weekly report").await;
    }

    #[test]
    fn insert_title_ambiguity_reports_count_and_ids_without_inserting() {
        let mut app = app();
        app.prompt_state.prompt.set_text("draft".to_string());
        apply_snippets_loaded(
            &mut app,
            SnippetListPurpose::InsertTitle {
                title: "daily".to_string(),
            },
            Ok(vec![
                record("id-b", "daily", "b"),
                record("id-a", "daily", "a"),
            ]),
        );

        let report = app
            .focus_manager
            .with_component::<crate::components::dialogs::info::InfoDialog, _>(|dialog| {
                dialog.content_lines().join("\n")
            })
            .expect("title ambiguity opens the persistent usage dialog");
        assert!(
            report.contains("2 snippets are titled daily: id-a, id-b"),
            "got: {report}"
        );
        assert!(
            app.messages_state.toasts.is_empty(),
            "the ambiguity report belongs in the dialog, not a toast"
        );
        assert_eq!(app.prompt_state.prompt.text(), "draft");
        assert!(!app.prompt_state.pending_send);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn failed_and_older_daemon_lists_render_unavailable_in_the_box_and_sidebar() {
        struct UnknownTagClient;

        #[async_trait::async_trait]
        impl codegg::core::CoreClient for UnknownTagClient {
            async fn request(
                &self,
                _request: codegg::protocol::core::RequestEnvelope<
                    codegg::protocol::core::CoreRequest,
                >,
            ) -> Result<codegg::protocol::core::CoreResponse, codegg::error::AppError> {
                Ok(codegg::protocol::core::CoreResponse::Error {
                    code: "unknown_request_tag".to_string(),
                    message: "unknown request tag".to_string(),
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

        let clients: Vec<(std::sync::Arc<dyn codegg::core::CoreClient>, &str)> = vec![
            (std::sync::Arc::new(OfflineClient), "tui error: offline"),
            (std::sync::Arc::new(UnknownTagClient), "unknown request tag"),
        ];
        for (client, expected) in clients {
            let (tx, rx) = tokio::sync::mpsc::channel(8);
            let mut app = app();
            app.tui_cmd_tx = Some(tx);
            app.tui_cmd_rx = Some(rx);
            app.core_client = Some(client);
            start_list(&mut app, SnippetListPurpose::Open);
            apply_sidebar_list(&mut app).await;

            assert_eq!(app.sidebar.snippets_unavailable(), Some(expected));
            assert!(
                app.messages_state
                    .toasts
                    .iter()
                    .any(|toast| toast.message.contains(expected)),
                "the retained notification log includes the list failure reason"
            );
            let dialog = app
                .focus_manager
                .dialog_mut_any::<SnippetDialog>()
                .expect("the failed list keeps the box open");
            assert!(matches!(
                dialog.state(),
                crate::components::dialogs::snippet::SnippetListState::Unavailable(reason)
                    if reason == expected
            ));
            assert_ne!(
                dialog.state(),
                &crate::components::dialogs::snippet::SnippetListState::Ready(Vec::new()),
                "a failure must not be reported as an empty corpus"
            );
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_unanswered_snippet_list_resolves_to_unavailable() {
        struct UnansweredClient;

        #[async_trait::async_trait]
        impl codegg::core::CoreClient for UnansweredClient {
            async fn request(
                &self,
                request: codegg::protocol::core::RequestEnvelope<
                    codegg::protocol::core::CoreRequest,
                >,
            ) -> Result<codegg::protocol::core::CoreResponse, codegg::error::AppError> {
                assert!(matches!(
                    request.payload,
                    codegg::protocol::core::CoreRequest::SnippetList
                ));
                std::future::pending().await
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

        let (tx, rx) = tokio::sync::mpsc::channel(8);
        let mut app = app();
        app.tui_cmd_tx = Some(tx);
        app.tui_cmd_rx = Some(rx);
        app.core_client = Some(std::sync::Arc::new(UnansweredClient));

        dispatch_snippet(&mut app, "");
        assert!(app.sidebar.snippets_loading());
        assert!(matches!(
            app.focus_manager
                .dialog_mut_any::<SnippetDialog>()
                .unwrap()
                .state(),
            crate::components::dialogs::snippet::SnippetListState::Reading
        ));

        let completion = tokio::time::timeout(
            SNIPPET_LIST_TIMEOUT + std::time::Duration::from_secs(1),
            app.tui_cmd_rx.as_mut().unwrap().recv(),
        )
        .await
        .expect("an unanswered request still produces a bounded completion")
        .expect("the TUI command receiver remains open");
        crate::runtime::command_dispatch::dispatch_tui_command(&mut app, completion).await;

        let expected = format!(
            "snippet list request timed out after {} seconds",
            SNIPPET_LIST_TIMEOUT.as_secs()
        );
        assert_eq!(app.sidebar.snippets_unavailable(), Some(expected.as_str()));
        assert!(!app.sidebar.snippets_loading());
        let rendered = rendered_sidebar(&app);
        assert!(rendered.contains("snippets unavailable"), "{rendered}");
        assert!(rendered.contains(&expected), "{rendered}");
        assert!(matches!(
            app.focus_manager.dialog_mut_any::<SnippetDialog>().unwrap().state(),
            crate::components::dialogs::snippet::SnippetListState::Unavailable(reason)
                if reason == &expected
        ));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_snippet_list_response_renders_the_box_and_sidebar_rows() {
        let client = std::sync::Arc::new(SnippetListClient::new(
            "Weekly report",
            "deploy <name=prod>",
        ));
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        let mut app = app();
        app.tui_cmd_tx = Some(tx);
        app.tui_cmd_rx = Some(rx);
        app.core_client = Some(client.clone());

        dispatch_snippet(&mut app, "");
        let completion = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            app.tui_cmd_rx.as_mut().unwrap().recv(),
        )
        .await
        .expect("the successful list request completes")
        .expect("the TUI command receiver remains open");
        crate::runtime::command_dispatch::dispatch_tui_command(&mut app, completion).await;

        assert_eq!(
            client.list_calls.load(std::sync::atomic::Ordering::Relaxed),
            1
        );
        assert_eq!(
            app.focus_manager
                .dialog_mut_any::<SnippetDialog>()
                .unwrap()
                .state(),
            &crate::components::dialogs::snippet::SnippetListState::Ready(vec![record(
                "snippet-1",
                "Weekly report",
                "deploy <name=prod>"
            )])
        );
        let rendered = rendered_sidebar(&app);
        assert!(rendered.contains("Snippets (1)"), "{rendered}");
        assert!(rendered.contains("Weekly report"), "{rendered}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_write_conflict_relists_and_preserves_the_surviving_record() {
        let client = std::sync::Arc::new(SnippetListClient::new("daily", "fresh body"));
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        let mut app = app();
        app.core_client = Some(client.clone());
        app.tui_cmd_tx = Some(tx);
        app.tui_cmd_rx = Some(rx);
        ensure_box(&mut app);
        app.focus_manager
            .dialog_mut_any::<SnippetDialog>()
            .expect("the box is open")
            .set_records(vec![record("snippet-1", "daily", "stale body")]);

        apply_write_finished(
            &mut app,
            SnippetWriteOutcome::Conflict {
                id: "snippet-1".to_string(),
            },
        );
        assert_eq!(
            client.list_calls.load(std::sync::atomic::Ordering::Relaxed),
            0
        );
        apply_sidebar_list(&mut app).await;

        assert_eq!(
            client.list_calls.load(std::sync::atomic::Ordering::Relaxed),
            1
        );
        let dialog = app
            .focus_manager
            .dialog_mut_any::<SnippetDialog>()
            .expect("the conflicted box remains open");
        assert_eq!(dialog.notice(), Some("snippet changed elsewhere; reloaded"));
        assert_eq!(
            dialog.selected_record().map(|record| record.body.as_str()),
            Some("fresh body"),
            "the canonical re-list retains the daemon's surviving record"
        );
    }

    #[test]
    fn an_import_summary_counts_what_the_report_omits() {
        let report = codegg::protocol::core::SnippetImportReportDto {
            path: "/tmp/library.toml".to_string(),
            imported: 2,
            skipped: 1,
            refused: 20,
            refusals: Vec::new(),
            omitted_refusals: 4,
        };
        assert_eq!(
            import_summary(&report),
            "imported 2, skipped 1, refused 20; 4 more refused records not listed"
        );
    }
}
