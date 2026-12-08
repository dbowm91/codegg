//! TUI commands for milestone 4 manifest restore.
//!
//! The pipeline is implemented as a coordinator that runs on the TUI
//! command channel. The single entry point `apply_manifest_restore`
//! is dispatched on startup (or on explicit operator request) and
//! drives the following sequence:
//!
//! 1. Load the manifest if not already loaded. Records the
//!    `daemon_instance_hint` for diagnostic purposes.
//! 2. If the manifest is empty/rejected, leave the TUI in its
//!    compat single-tab mode and exit.
//! 3. Issue bounded `ProjectGet` requests for each persisted
//!    project in parallel (capped). Completions update an internal
//!    daemon snapshot.
//! 4. When all in-flight requests complete (or are cancelled), build
//!    a [`crate::app::state::restore::RestorePlan`] and apply
//!    it to `App::project_tabs`.
//! 5. The plan emits at most one `pending_heavy_load` tab; the
//!    heavy-load transaction reuses the existing milestone 3 view
//!    switch machinery.

use crate::app::state::manifest::{ManifestLoadOutcome, TuiWorkspaceManifest};
use crate::app::state::restore::{
    apply_restore_plan, preserve_launch_binding, CatalogEntry, DaemonLookupSnapshot, LaunchBinding,
    LaunchBindingOutcome, ProjectDetailSnapshot, RestorePlan,
};
use crate::app::App;
use crate::async_cmd::spawn_registered_tui_task;
use crate::task_lifecycle::TuiTaskKind;
use crate::TuiCommand;

/// Re-drive the restore after new daemon evidence lands.
///
/// Safe and idempotent: it re-reads the manifest, rebuilds the
/// snapshot from the catalog plus accumulated project details,
/// spawns `ProjectGet` only for projects with no detail yet, and
/// re-applies the resulting plan. Called when the project catalog
/// completes, since the initial restore request is dispatched before
/// that round-trip can return.
pub(crate) fn replay_manifest_restore(app: &mut App) {
    if app.manifest_restore_announced {
        // A plan already opened at least one tab; the remaining
        // evidence only refines it, and re-running would reset live
        // tab state the operator may already be looking at.
        return;
    }
    apply_manifest_restore(app);
}

/// Apply the manifest restore. Idempotent: subsequent calls after a
/// successful restore are no-ops. Logs the outcome to the operator
/// toast surface and persists the normalized manifest.
pub(crate) fn apply_manifest_restore(app: &mut App) {
    // 1. Load the manifest if not already done this session.
    let outcome = app.load_manifest();
    let manifest = match outcome {
        ManifestLoadOutcome::Loaded(m) => m,
        ManifestLoadOutcome::Absent => {
            tracing::debug!(
                target: "codegg::tui::manifest",
                "no persisted manifest; staying in compat mode"
            );
            return;
        }
        ManifestLoadOutcome::Rejected(diag) => {
            tracing::info!(
                target: "codegg::tui::manifest",
                message = diag.short_message(),
                "manifest rejected; staying in compat mode"
            );
            app.ui_state
                .diagnostics
                .record_restore_diagnostic(diag.short_message());
            return;
        }
    };

    // Record the daemon instance hint for diagnostic purposes.
    app.manifest_daemon_hint = manifest.daemon_instance_hint.clone();

    // The editor locator is examined once per run. A later restore replay
    // must not resurrect one this run already consumed or refused.
    if !app.manifest_editor_locator_loaded {
        app.retained_editor_locator = manifest
            .editor
            .clone()
            .filter(|locator| locator.has_safe_path());
        app.manifest_editor_locator_loaded = true;
    }

    if manifest.ordered_tabs.is_empty() {
        tracing::debug!(
            target: "codegg::tui::manifest",
            "manifest is empty; staying in compat mode"
        );
        return;
    }

    // 2. Build the daemon snapshot. The fast-path uses the cached
    // catalog when available; per-project detail lookups fall back
    // to `ProjectGet` results accumulated on `App`.
    let mut snapshot = build_daemon_snapshot(app);

    // The catalog is filled asynchronously by `refresh_project_catalog`.
    // On the very first pass it is still empty, and every persisted tab
    // would classify as `project_missing` — which drops the tab and
    // wipes `project_tabs` on a verdict the daemon had not actually
    // made yet. Wait for evidence instead: `ProjectCatalogRefreshed`
    // and the `ProjectGet` completions both re-drive the restore.
    if snapshot.catalog.is_empty() && snapshot.project_details.is_empty() {
        tracing::debug!(
            target: "codegg::tui::manifest",
            "daemon snapshot not populated yet; deferring restore until catalog or project detail arrives"
        );
        return;
    }

    // 3. Spawn per-project ProjectGet tasks for any project we
    // don't already have detail for. Bounded by
    // RESTORE_CONCURRENCY and the manifest's own cap.
    spawn_restore_project_gets(app, &manifest, &mut snapshot);

    // 4. Apply the plan synchronously using the snapshot built so
    // far. Subsequent completions update individual entries but
    // the TUI does not block waiting for them; the operator can
    // trigger a refresh.
    let plan = snapshot.build_restore_plan(&manifest);
    apply_plan(app, plan);
}

/// Assemble the daemon lookup snapshot the restore planner needs from
/// the catalog the TUI has cached plus every `ProjectGet` result that
/// has landed so far.
///
/// The detail map lives on `App` rather than being rebuilt per call:
/// each `ProjectGet` completion used to reconstruct the snapshot from
/// scratch and insert only its own project, so with several persisted
/// tabs every completion erased the evidence gathered by the previous
/// ones and the last one to land won.
fn build_daemon_snapshot(app: &App) -> DaemonLookupSnapshot {
    DaemonLookupSnapshot {
        catalog: app
            .project_catalog
            .entries
            .iter()
            .map(|e| CatalogEntry {
                project_id: e.project_id.clone(),
                archived: e.archived_at.is_some(),
            })
            .collect(),
        project_details: app.restore_project_details.clone(),
    }
}

/// Spawn bounded `ProjectGet` requests for any persisted project
/// not already covered by the snapshot's fast-path catalog entries.
/// Completions are sent through the TUI command channel and update
/// the snapshot incrementally; a follow-up `apply_manifest_restore`
/// call (or an explicit refresh) materializes the new state.
fn spawn_restore_project_gets(
    app: &mut App,
    manifest: &TuiWorkspaceManifest,
    snapshot: &mut DaemonLookupSnapshot,
) {
    let core_client = match app.core_client.clone() {
        Some(c) => c,
        None => return,
    };
    let mut needed: Vec<String> = Vec::new();
    for tab in &manifest.ordered_tabs {
        let Some(pid) = tab.project_id.as_deref() else {
            continue;
        };
        if snapshot.project_details.contains_key(pid) {
            continue;
        }
        if !needed.contains(&pid.to_string()) {
            needed.push(pid.to_string());
        }
    }
    if needed.is_empty() {
        return;
    }

    let tx = match app.tui_cmd_tx.clone() {
        Some(t) => t,
        None => return,
    };
    // Every needed project is requested. The previous code truncated
    // the list with `.take(RESTORE_CONCURRENCY)` and never fetched a
    // fifth project, so any manifest with more tabs than the cap
    // silently lost the tail to `project_missing`.
    for pid in needed {
        let client = core_client.clone();
        spawn_registered_tui_task(
            Some(tx.clone()),
            &mut app.task_registry,
            TuiTaskKind::Command,
            "manifest_project_get",
            async move {
                let req = codegg::core::new_request(
                    format!("manifest-restore-get-{}", uuid::Uuid::new_v4()),
                    codegg::protocol::core::CoreRequest::ProjectGet {
                        project_id: pid.clone(),
                    },
                );
                let request_id: u64 = 0;
                let response = client.request(req).await;
                match response {
                    Ok(codegg::protocol::core::CoreResponse::ProjectGet { project }) => {
                        Some(TuiCommand::ManifestRestoreProjectGetLoaded {
                            request_id,
                            project_id: pid,
                            result: Some(project),
                            error: None,
                        })
                    }
                    Ok(codegg::protocol::core::CoreResponse::Error { message, .. }) => {
                        Some(TuiCommand::ManifestRestoreProjectGetLoaded {
                            request_id,
                            project_id: pid,
                            result: None,
                            error: Some(message),
                        })
                    }
                    Ok(_) => Some(TuiCommand::ManifestRestoreProjectGetLoaded {
                        request_id,
                        project_id: pid,
                        result: None,
                        error: Some("Unexpected response".to_string()),
                    }),
                    Err(e) => Some(TuiCommand::ManifestRestoreProjectGetLoaded {
                        request_id,
                        project_id: pid,
                        result: None,
                        error: Some(e.to_string()),
                    }),
                }
            },
        );
    }
}

/// Surface a restore that disagreed with the launch directory.
///
/// A warning, never a silent correction: the user may have *meant* to resume
/// the older project, and silently discarding their restored tabs would be the
/// opposite mistake. What is never acceptable is the two disagreeing invisibly.
fn record_launch_override(app: &mut App, root: &std::path::Path) {
    let message = format!(
        "restored tabs did not include the directory you launched in ({}); kept the launch workspace instead",
        root.display()
    );
    tracing::info!(
        target: "codegg::tui::manifest",
        "launch workspace root not present in restore plan; launch binding preserved"
    );
    app.ui_state.diagnostics.record_restore_diagnostic(&message);
    app.messages_state.toasts.warning(&message);
}

/// Open the retained editor locator once its owning tab is active and its
/// workspace root is bound.
///
/// The locator is presentation intent, not authority: the path is passed to
/// the existing workspace-scope opener and the daemon's `DocumentOpen` decides
/// containment. A locator whose project/workspace is not the active tab is
/// retained and opens nothing; the user reaches it by activating that tab.
/// The open is asynchronous, so the window position rides
/// `App::pending_editor_presentation` and is applied after `reset_for_open`.
pub(crate) fn maybe_restore_editor(app: &mut App) {
    let Some(locator) = app.retained_editor_locator.clone() else {
        return;
    };
    let (Some(path), Some(project_id), Some(workspace_id)) = (
        locator.path.clone(),
        locator.project_id.clone(),
        locator.workspace_id.clone(),
    ) else {
        app.retained_editor_locator = None;
        return;
    };
    let Some(tab) = app.project_tabs.active() else {
        return;
    };
    if tab.project_id.as_deref() != Some(project_id.as_str())
        || tab.workspace_id.as_deref() != Some(workspace_id.as_str())
    {
        return;
    }
    // The binding is the daemon-resolved root, never the process cwd. Until
    // it lands, keep the locator and issue no request.
    if tab.workspace_root.is_none() {
        return;
    }

    app.retained_editor_locator = None;
    let pending = crate::app::state::EditorPendingPresentation {
        cursor_byte: locator.cursor_byte,
        viewport_line: locator.viewport_line,
        view_scroll: locator.view_scroll,
    };
    if app.editor_state.is_open()
        && app.editor_state.path.as_deref() == Some(path.as_str())
        && app.editor_state.scope == codegg_protocol::document::DocumentScope::Workspace
    {
        // The tab switch already brought this attachment back; apply the
        // window once rather than issuing a second open.
        app.pending_editor_presentation = Some(pending);
        crate::commands::editor::apply_pending_editor_presentation(app);
        return;
    }
    app.pending_editor_presentation = Some(pending);
    crate::commands::editor::open_editor(app, &path);
}

/// Apply a [`RestorePlan`] to the TUI. The plan's pending heavy
/// load is routed through the existing view-switch coordinator so
/// the heavy session view is loaded exactly once.
fn apply_plan(app: &mut App, plan: RestorePlan) {
    if plan.entries.is_empty() {
        return;
    }

    // Track diagnostics for the operator surface.
    for diag in &plan.diagnostics {
        let message = format!("{}: {}", diag.code, diag.message);
        tracing::info!(
            target: "codegg::tui::manifest",
            code = diag.code,
            message = %diag.message,
            "restore diagnostic"
        );
        app.ui_state.diagnostics.record_restore_diagnostic(&message);
    }

    // Materialize lightweight tabs.
    let launch_binding = LaunchBinding::capture(&app.project_tabs);

    let heavy_target = apply_restore_plan(&mut app.project_tabs, &plan);
    let (outcome, heavy_target) =
        preserve_launch_binding(&mut app.project_tabs, launch_binding, heavy_target);
    if outcome != LaunchBindingOutcome::Unchanged {
        // Read the root back off the tab the guard just focused or rebuilt, not
        // off `launch_workspace_root`: the guard acts on the root the session
        // actually held, which the daemon may have canonicalized differently
        // from the frontend's launch directory. Naming the other one would make
        // the diagnostic describe a path nothing was anchored to.
        let preserved = app
            .project_tabs
            .active()
            .and_then(|tab| tab.workspace_root.clone());
        if let Some(root) = preserved {
            record_launch_override(app, &root);
        }
    }
    // The restored tab carries the user's persisted `provider/model` choice;
    // adopt it as the active model so the next catalog refresh cannot decide
    // the session's model on the frontend's behalf.
    app.adopt_persisted_tab_model();
    app.refresh_project_command_registry();

    // Persist the normalized manifest. The TUI's existing save
    // scheduling will debounce and write.
    app.schedule_manifest_save();

    // The restored tab's workspace binding is now on the tab. Open the
    // editor before session activation takes the app into its loading state,
    // which `project_execution_context` refuses; if the root is not bound yet,
    // the activation completion retries.
    maybe_restore_editor(app);

    // Resolve the persisted session through the daemon before binding it.
    if let Some(session_id) = heavy_target
        .as_ref()
        .and_then(|tab_id| app.project_tabs.get(tab_id))
        .and_then(|tab| tab.session_id.clone())
    {
        crate::commands::sessions::start_activate_session(app, session_id);
    }

    // This nonempty plan has now been applied. Suppress a later catalog-driven
    // replay even when every entry was skipped; detail completions refine it.
    app.manifest_restore_announced = true;
}

/// Apply a `ManifestRestoreProjectGetLoaded` completion. Updates
/// the accumulated per-project detail map and re-applies the plan.
pub(crate) fn apply_manifest_project_get_loaded(
    app: &mut App,
    _request_id: u64,
    project_id: String,
    result: Option<codegg::protocol::dto::ProjectDetailsDto>,
    error: Option<String>,
) {
    if let Some(err) = error {
        tracing::debug!(
            target: "codegg::tui::manifest",
            project_id = %project_id,
            error = %err,
            "manifest ProjectGet failed"
        );
        return;
    }
    let Some(details) = result else {
        return;
    };

    // Build a per-project detail snapshot for the restore module.
    // `ProjectDetailsDto` does not embed a session list (only
    // session_count), so `sessions_known` stays `false`: the
    // coordinator must treat the session binding as unverifiable
    // rather than absent, otherwise a live session is dropped on
    // every restore. Per-session Rebound detection is owned by the
    // SessionSelection/Milestone 3 project-correct event routing.
    let archived = details.project.archived_at.is_some();
    let detail = ProjectDetailSnapshot {
        project_id: details.project.project_id.clone(),
        archived,
        workspaces: details
            .workspaces
            .iter()
            .map(|w| w.workspace_id.clone())
            .collect(),
        workspace_roots: details
            .workspaces
            .iter()
            .filter_map(|w| {
                w.canonical_root
                    .as_deref()
                    .map(|root| (w.workspace_id.clone(), std::path::PathBuf::from(root)))
            })
            .collect(),
        sessions: Vec::new(),
        sessions_known: false,
    };

    // Merge into the accumulated map instead of rebuilding the
    // snapshot from scratch. Rebuilding dropped every previously
    // fetched sibling, so only the last completion to land survived
    // and the other tabs regressed to `project_missing`.
    app.restore_project_details
        .insert(detail.project_id.clone(), detail);

    let outcome = app.load_manifest();
    let manifest = match outcome {
        ManifestLoadOutcome::Loaded(m) => m,
        _ => return,
    };

    let plan = build_daemon_snapshot(app).build_restore_plan(&manifest);
    apply_plan(app, plan);
}

#[cfg(test)]
mod launch_override_tests {
    use super::*;
    use crate::app::state::manifest::{PersistedProjectTab, TuiWorkspaceManifest};
    use crate::app::state::project_tabs::{ProjectTabId, ProjectTabState};

    fn launch_override_plan() -> RestorePlan {
        let mut snapshot = DaemonLookupSnapshot::default();
        snapshot.catalog.push(CatalogEntry {
            project_id: "restored-project".into(),
            archived: false,
        });
        let mut manifest = TuiWorkspaceManifest::default();
        manifest.ordered_tabs.push(PersistedProjectTab {
            project_id: Some("restored-project".into()),
            workspace_id: None,
            session_id: None,
            label_hint: None,
            selected_model_id: None,
            selected_agent: None,
            order_key: None,
        });
        snapshot.build_restore_plan(&manifest)
    }

    fn non_opening_plan() -> RestorePlan {
        let mut manifest = TuiWorkspaceManifest::default();
        manifest.ordered_tabs.push(PersistedProjectTab {
            project_id: Some("missing-project".into()),
            workspace_id: None,
            session_id: None,
            label_hint: None,
            selected_model_id: None,
            selected_agent: None,
            order_key: None,
        });
        DaemonLookupSnapshot::default().build_restore_plan(&manifest)
    }

    #[tokio::test]
    async fn restored_active_session_starts_daemon_confirmed_activation() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.project_tabs.clear_for_restore();

        let mut snapshot = DaemonLookupSnapshot::default();
        snapshot.catalog.push(CatalogEntry {
            project_id: "restored-project".into(),
            archived: false,
        });
        let mut manifest = TuiWorkspaceManifest {
            active_project_id: Some("restored-project".into()),
            ..Default::default()
        };
        manifest.ordered_tabs.push(PersistedProjectTab {
            project_id: Some("restored-project".into()),
            workspace_id: Some("restored-workspace".into()),
            session_id: Some("restored-session".into()),
            label_hint: None,
            selected_model_id: None,
            selected_agent: None,
            order_key: None,
        });
        let plan = snapshot.build_restore_plan(&manifest);
        assert!(plan.pending_heavy_load.is_some());

        apply_plan(&mut app, plan);

        assert!(
            app.dialog_state.session_activation_request.is_loading(),
            "manifest restore must start daemon-confirmed activation for its active session"
        );
    }

    #[test]
    fn an_applied_plan_gates_catalog_replay_even_when_no_entry_opens() {
        let mut app = App::new_for_testing("/tmp".to_string());
        let mut launch = ProjectTabState::empty(ProjectTabId::new(), "launch".into());
        launch.project_id = Some("launch-project".into());
        launch.workspace_root = Some(std::path::PathBuf::from("/launch"));
        app.project_tabs.add_and_activate(launch);

        let plan = non_opening_plan();
        assert!(plan.entries.iter().all(|entry| !entry.opens_tab()));
        apply_plan(&mut app, plan);

        assert!(app.manifest_restore_announced);
    }

    #[test]
    fn replaying_one_plan_keeps_one_live_warning_and_both_diagnostics() {
        let mut app = App::new_for_testing("/tmp".to_string());
        let mut launch = ProjectTabState::empty(ProjectTabId::new(), "launch".into());
        launch.project_id = Some("launch-project".into());
        launch.workspace_root = Some(std::path::PathBuf::from("/launch"));
        app.project_tabs.add_and_activate(launch);

        let plan = launch_override_plan();
        apply_plan(&mut app, plan.clone());
        apply_plan(&mut app, plan);

        assert_eq!(
            app.ui_state.diagnostics.recent_restore_diagnostics.len(),
            2,
            "both restore passes remain visible in diagnostics"
        );
        assert_eq!(
            app.messages_state.toasts.len(),
            1,
            "the same launch override has one live toast across plan replays"
        );
        assert_eq!(
            app.messages_state.toasts.history_len(),
            2,
            "toast history retains both replay records"
        );

        for width in [150u16, 240] {
            app.ui_state.theme = std::sync::Arc::new(crate::theme::Theme::dark());
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 45))
                    .expect("test terminal");
            terminal
                .draw(|frame| app.render(frame))
                .expect("render restored warning");

            let toast = app
                .frame_plan
                .toast
                .expect("the restored warning has a planned toast region");
            let prompt = app.frame_plan.prompt;
            assert!(
                toast.y + toast.height <= prompt.y || prompt.y + prompt.height <= toast.y,
                "{width}x45: the restored warning must not overlap the prompt"
            );
            let buffer = terminal.backend().buffer();
            let warning_visible = (toast.y..toast.y + toast.height).any(|y| {
                (toast.x..toast.x + toast.width)
                    .map(|x| buffer[(x, y)].symbol().chars().next().unwrap_or(' '))
                    .collect::<String>()
                    .contains("restored tabs did not include")
            });
            assert!(
                warning_visible,
                "{width}x45: the owner's one restored warning must be painted in its toast region"
            );
        }
    }
}
