//! The Workspace whole view.
//!
//! One route-owned surface: a project -> workspace -> worktree tree on the
//! left, a chat viewer on the right, its own NOR/INS mode, an inline detail,
//! and the new-session sheet. Everything it reads is an existing daemon
//! answer: `ProjectGet` for a project's workspaces, `ManagedWorktreeList` for
//! a workspace's worktrees, `GitRead(Branches)` for the launch base, and
//! `SessionLaunch` for the session itself. It never resolves a path, never
//! mints a branch name, and never spawns `git`.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::app::state::workspace_view::{
    LaunchSheet, LaunchStep, LifecycleArm, TreeKind, TreeRow, WorkspaceMode, MAX_TREE_ROWS,
};
use crate::app::{App, TuiCommand, WorkspaceLaunchOutcome};
use crate::async_cmd::spawn_registered_tui_task;
use crate::commands::project_picker::ProjectLifecycleEntry;
use crate::task_lifecycle::TuiTaskKind;
use codegg::protocol::core::{CoreRequest, CoreResponse};

const WORKSPACE_PROJECT_GET_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

// -- The tree ---------------------------------------------------------

/// The rows the view currently paints and navigates.
pub(crate) fn visible_rows(app: &App) -> Vec<TreeRow> {
    let Some(dashboard) = app.dialog_state.workspace_dashboard.as_ref() else {
        return Vec::new();
    };
    let view = &dashboard.view;
    let query = view.filter.trim();
    let mut rows: Vec<TreeRow> = Vec::new();
    for row in dashboard.rows.iter() {
        let project_id = row.summary.project_id.clone();
        if !query.is_empty() {
            let score = codegg::util::fuzzy::fuzzy_score(query, &row.summary.display_name)
                .max(codegg::util::fuzzy::fuzzy_score(query, &project_id));
            if score == 0 {
                continue;
            }
        }
        let expanded = view.expanded.contains(&project_id);
        rows.push(TreeRow {
            kind: TreeKind::Project,
            id: project_id.clone(),
            project_id: project_id.clone(),
            workspace_id: None,
            depth: 0,
            label: row.summary.display_name.clone(),
            note: crate::app::state::dashboard_row_badge(row),
            expandable: true,
            expanded,
        });
        if !expanded {
            continue;
        }
        let Some(workspaces) = view
            .workspaces
            .get(&project_id)
            .filter(|_| view.workspace_generations.get(&project_id) == Some(&dashboard.generation))
        else {
            rows.push(note_row(
                TreeKind::Workspace,
                &project_id,
                &project_id,
                None,
                1,
                if view.workspaces_loading.contains(&project_id) {
                    "loading workspaces..."
                } else {
                    "workspaces not loaded - l to load"
                },
            ));
            continue;
        };
        if workspaces.is_empty() {
            rows.push(note_row(
                TreeKind::Workspace,
                &project_id,
                &project_id,
                None,
                1,
                "no registered workspaces",
            ));
            continue;
        }
        for workspace in workspaces {
            let workspace_expanded = view.expanded.contains(&workspace.workspace_id);
            rows.push(TreeRow {
                kind: TreeKind::Workspace,
                id: workspace.workspace_id.clone(),
                project_id: project_id.clone(),
                workspace_id: Some(workspace.workspace_id.clone()),
                depth: 1,
                label: workspace.display_name.clone(),
                note: workspace.canonical_root.clone().unwrap_or_default(),
                expandable: true,
                expanded: workspace_expanded,
            });
            if !workspace_expanded {
                continue;
            }
            match view.worktrees.get(&workspace.workspace_id) {
                None => rows.push(note_row(
                    TreeKind::Workspace,
                    &project_id,
                    &workspace.workspace_id,
                    Some(workspace.workspace_id.clone()),
                    2,
                    if view.worktrees_loading.contains(&workspace.workspace_id) {
                        "loading worktrees..."
                    } else {
                        "worktrees not loaded - l to load"
                    },
                )),
                Some(worktrees) if worktrees.is_empty() => rows.push(note_row(
                    TreeKind::Workspace,
                    &project_id,
                    &workspace.workspace_id,
                    Some(workspace.workspace_id.clone()),
                    2,
                    "no managed worktrees",
                )),
                Some(worktrees) => {
                    for worktree in worktrees {
                        let branch = worktree
                            .branch
                            .clone()
                            .unwrap_or_else(|| "detached".to_string());
                        rows.push(TreeRow {
                            kind: TreeKind::Worktree,
                            id: worktree.worktree_id.clone(),
                            project_id: project_id.clone(),
                            workspace_id: Some(workspace.workspace_id.clone()),
                            depth: 2,
                            label: branch,
                            note: format!("{} - {}", worktree.state, worktree.path),
                            expandable: false,
                            expanded: false,
                        });
                    }
                }
            }
        }
        if rows.len() >= MAX_TREE_ROWS {
            break;
        }
    }
    rows.truncate(MAX_TREE_ROWS);
    rows
}

fn note_row(
    kind: TreeKind,
    project_id: &str,
    id: &str,
    workspace_id: Option<String>,
    depth: u8,
    note: &str,
) -> TreeRow {
    TreeRow {
        kind,
        id: id.to_string(),
        project_id: project_id.to_string(),
        workspace_id,
        depth,
        label: String::new(),
        note: note.to_string(),
        expandable: false,
        expanded: false,
    }
}

/// The row under the cursor, if the tree is not empty.
pub(crate) fn selected_row(app: &App) -> Option<TreeRow> {
    let rows = visible_rows(app);
    let selected = app
        .dialog_state
        .workspace_dashboard
        .as_ref()
        .map(|dashboard| dashboard.view.selected)
        .unwrap_or(0);
    rows.get(selected.min(rows.len().saturating_sub(1)))
        .cloned()
}

fn clamp_selection(app: &mut App, len: usize) {
    if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
        dashboard.view.selected = if len == 0 {
            0
        } else {
            dashboard.view.selected.min(len - 1)
        };
    }
}

#[derive(Clone, Copy)]
pub(crate) enum WorkspaceSectionKind {
    Detail,
    Team,
}

/// Clear the competing inline section before opening one. These remain two
/// independent option fields in the view state; this seam keeps their openers
/// mutually exclusive.
pub(crate) fn prepare_workspace_section(app: &mut App, opening: WorkspaceSectionKind) {
    let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() else {
        return;
    };
    match opening {
        WorkspaceSectionKind::Detail => {
            dashboard.view.reveal_workspace_id = None;
            dashboard.view.team_project_id = None;
            dashboard.view.team_memberships = None;
            dashboard.view.team_loading = false;
            dashboard.view.team_error = None;
            dashboard.view.team_notice = None;
            dashboard.view.member_form = false;
            dashboard.view.detail_loading = false;
            dashboard.view.detail_error = None;
        }
        WorkspaceSectionKind::Team => {
            dashboard.view.detail = None;
            dashboard.view.detail_loading = false;
            dashboard.view.detail_error = None;
        }
    }
}

fn workspace_section_is_open(app: &App) -> bool {
    app.dialog_state
        .workspace_dashboard
        .as_ref()
        .is_some_and(|dashboard| {
            dashboard.view.detail.is_some()
                || dashboard.view.reveal_workspace_id.is_some()
                || dashboard.view.team_project_id.is_some()
        })
}

fn move_selection(app: &mut App, delta: isize) {
    if workspace_section_is_open(app) {
        return;
    }
    let len = visible_rows(app).len();
    if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
        let current = dashboard.view.selected as isize;
        let next = (current + delta).clamp(0, len.saturating_sub(1) as isize);
        dashboard.view.selected = next as usize;
    }
    sync_selected_project(app);
    // Keep the dashboard cursor on the same project (project rows map 1:1).
    let project_id = selected_row(app).map(|row| row.project_id);
    if let Some(project_id) = project_id {
        if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
            let indices = dashboard.filtered_indices();
            if let Some(pos) = indices.iter().position(|&i| {
                dashboard
                    .rows
                    .get(i)
                    .is_some_and(|row| row.summary.project_id == project_id)
            }) {
                dashboard.selected_row = pos;
            }
        }
    }
}

fn select_edge(app: &mut App, last: bool) {
    if workspace_section_is_open(app) {
        return;
    }
    let len = visible_rows(app).len();
    if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
        dashboard.view.selected = if last { len.saturating_sub(1) } else { 0 };
    }
    sync_selected_project(app);
}

/// The project the Workspace view is pointing at, when the route is open.
pub(crate) fn selected_project_id(app: &App) -> Option<String> {
    let dashboard = app.dialog_state.workspace_dashboard.as_ref()?;
    dashboard
        .view
        .detail
        .clone()
        .or_else(|| selected_row(app).map(|row| row.project_id))
}

/// Point the chat pane at the selected row's project.
fn sync_selected_project(app: &mut App) {
    crate::commands::workspace_dashboard::sync_workspace_chat_panel(app);
}

// -- Expansion and detail ---------------------------------------------

fn toggle_expand(app: &mut App, row: &TreeRow) {
    match row.kind {
        TreeKind::Project => {
            let expanded = app
                .dialog_state
                .workspace_dashboard
                .as_ref()
                .is_some_and(|dashboard| dashboard.view.expanded.contains(&row.id));
            if expanded {
                if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                    dashboard.view.expanded.remove(&row.id);
                }
            } else {
                let known =
                    app.dialog_state
                        .workspace_dashboard
                        .as_ref()
                        .is_some_and(|dashboard| {
                            dashboard.view.workspaces.contains_key(&row.id)
                                && dashboard.view.workspace_generations.get(&row.id)
                                    == Some(&dashboard.generation)
                        });
                if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                    dashboard.view.expanded.insert(row.id.clone());
                }
                if !known {
                    fetch_project_workspaces(app, row.project_id.clone());
                }
            }
        }
        TreeKind::Workspace => {
            let expanded = app
                .dialog_state
                .workspace_dashboard
                .as_ref()
                .is_some_and(|dashboard| dashboard.view.expanded.contains(&row.id));
            if expanded {
                if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                    dashboard.view.expanded.remove(&row.id);
                }
            } else {
                let known = app
                    .dialog_state
                    .workspace_dashboard
                    .as_ref()
                    .is_some_and(|dashboard| dashboard.view.worktrees.contains_key(&row.id));
                if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                    dashboard.view.expanded.insert(row.id.clone());
                }
                if !known {
                    fetch_worktrees(app, row.id.clone());
                }
            }
        }
        TreeKind::Worktree => {
            if let Some(parent) = row.workspace_id.clone() {
                if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                    dashboard.view.expanded.remove(&parent);
                }
            }
        }
    }
}

fn collapse_selected(app: &mut App, row: &TreeRow) {
    match row.kind {
        TreeKind::Project | TreeKind::Workspace => {
            if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                dashboard.view.expanded.remove(&row.id);
            }
        }
        TreeKind::Worktree => {
            let parent = row.workspace_id.clone().unwrap_or_default();
            let rows = visible_rows(app);
            if let Some(index) = rows.iter().rposition(|candidate| candidate.id == parent) {
                if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                    dashboard.view.selected = index;
                }
            }
        }
    }
}

fn open_detail(app: &mut App, row: &TreeRow) {
    prepare_workspace_section(app, WorkspaceSectionKind::Detail);
    if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
        dashboard.view.detail = Some(row.project_id.clone());
        dashboard.view.detail_loading = true;
        dashboard.view.detail_error = None;
        let known = dashboard.view.workspaces.contains_key(&row.project_id)
            && dashboard.view.workspace_generations.get(&row.project_id)
                == Some(&dashboard.generation);
        if known {
            dashboard.view.detail_data = None;
        }
        let _ = known;
    }
    fetch_project_workspaces(app, row.project_id.clone());
}

fn open_project(app: &mut App, project_id: &str) {
    let tab_id = app
        .project_tabs
        .find_by_project(project_id)
        .map(|tab| tab.tab_id.clone());
    if let Some(tab_id) = tab_id {
        app.switch_active_tab(&tab_id);
    }
    crate::commands::workspace_dashboard::leave_workspace_view(app);
}

// -- Requests ---------------------------------------------------------

fn next_request(app: &mut App) -> u64 {
    if app.dialog_state.workspace_dashboard.is_none() {
        return 0;
    }
    let id = app
        .dialog_state
        .workspace_project_request_sequence
        .wrapping_add(1)
        .max(1);
    app.dialog_state.workspace_project_request_sequence = id;
    if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
        dashboard.view.next_request = id;
    }
    id
}

fn fetch_project_workspaces(app: &mut App, project_id: String) {
    let _ = start_project_workspaces_load(app, project_id);
}

/// Start or reuse this generation's ProjectGet for a project; returns its view-local id.
pub(crate) fn start_project_workspaces_load(app: &mut App, project_id: String) -> Option<u64> {
    let dashboard = app.dialog_state.workspace_dashboard.as_ref()?;
    if dashboard.view.workspaces_loading.contains(&project_id) {
        if let Some(request_id) = dashboard.view.project_request_ids.get(&project_id) {
            return Some(*request_id);
        }
    }

    let request_id = next_request(app);
    let (view_instance_id, generation, reconnect_epoch) = {
        let dashboard = app.dialog_state.workspace_dashboard.as_mut()?;
        dashboard.view.workspaces_loading.insert(project_id.clone());
        dashboard
            .view
            .project_request_ids
            .insert(project_id.clone(), request_id);
        (
            dashboard.view_instance_id,
            dashboard.generation,
            dashboard.reconnect_epoch,
        )
    };
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    let tracked_project_id = project_id.clone();
    let task_id = spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Workspace,
        "workspace_project_workspaces",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::WorkspaceProjectLoaded {
                    request_id,
                    view_instance_id,
                    generation,
                    reconnect_epoch,
                    project_id,
                    project: None,
                    error: Some("no daemon connection".to_string()),
                });
            };
            let request = codegg::core::new_request(
                format!("workspace-project-{view_instance_id}-{request_id}"),
                CoreRequest::ProjectGet {
                    project_id: project_id.clone(),
                },
            );
            let (project, error) = match tokio::time::timeout(
                WORKSPACE_PROJECT_GET_TIMEOUT,
                core_client.request(request),
            )
            .await
            {
                Ok(Ok(CoreResponse::ProjectGet { project })) => (Some(Box::new(project)), None),
                Ok(Ok(CoreResponse::Error { code, message })) => {
                    (None, Some(format!("{code}: {message}")))
                }
                Ok(Ok(other)) => (None, Some(format!("unexpected response: {other:?}"))),
                Ok(Err(error)) => (None, Some(error.to_string())),
                Err(_) => (
                    None,
                    Some(format!(
                        "ProjectGet timed out after {} seconds",
                        WORKSPACE_PROJECT_GET_TIMEOUT.as_secs()
                    )),
                ),
            };
            Some(TuiCommand::WorkspaceProjectLoaded {
                request_id,
                view_instance_id,
                generation,
                reconnect_epoch,
                project_id,
                project,
                error,
            })
        },
    );
    if task_id.is_none() {
        if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
            if dashboard.view.project_request_ids.get(&tracked_project_id) == Some(&request_id) {
                dashboard
                    .view
                    .project_request_ids
                    .remove(&tracked_project_id);
                dashboard
                    .view
                    .workspaces_loading
                    .remove(&tracked_project_id);
            }
        }
        return None;
    }
    Some(request_id)
}

fn fetch_worktrees(app: &mut App, workspace_id: String) {
    let request_id = next_request(app);
    if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
        dashboard
            .view
            .worktrees_loading
            .insert(workspace_id.clone());
    }
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Workspace,
        "workspace_worktrees",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::WorkspaceWorktreesLoaded {
                    request_id,
                    workspace_id,
                    worktrees: Vec::new(),
                    error: Some("no daemon connection".to_string()),
                });
            };
            let request = codegg::core::new_request(
                format!("workspace-worktrees-{request_id}"),
                CoreRequest::ManagedWorktreeList {
                    workspace_id: Some(workspace_id.clone()),
                    repository_id: None,
                    run_id: None,
                    include_removed: false,
                },
            );
            let (worktrees, error) = match core_client.request(request).await {
                Ok(CoreResponse::ManagedWorktrees { worktrees }) => (worktrees, None),
                Ok(CoreResponse::Error { code, message }) => {
                    (Vec::new(), Some(format!("{code}: {message}")))
                }
                Ok(other) => (Vec::new(), Some(format!("unexpected response: {other:?}"))),
                Err(error) => (Vec::new(), Some(error.to_string())),
            };
            Some(TuiCommand::WorkspaceWorktreesLoaded {
                request_id,
                workspace_id,
                worktrees,
                error,
            })
        },
    );
}

fn fetch_branches(app: &mut App, project_id: String) {
    let request_id = next_request(app);
    if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
        if let Some(launch) = dashboard.view.launch.as_mut() {
            launch.branches_loading = true;
            launch.branches_request_id = Some(request_id);
            launch.error = None;
        }
    }
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Workspace,
        "workspace_branches",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::WorkspaceBranchesLoaded {
                    request_id,
                    branches: Vec::new(),
                    error: Some("no daemon connection".to_string()),
                });
            };
            let request = codegg::core::new_request(
                format!("workspace-branches-{request_id}"),
                CoreRequest::GitRead {
                    request: codegg::protocol::git::GitReadRequestDto {
                        project_id,
                        operation: codegg::protocol::git::GitReadOperationDto::Branches,
                        max_rows: Some(64),
                        workspace_id: None,
                    },
                },
            );
            let (branches, error) = match core_client.request(request).await {
                Ok(CoreResponse::GitRead { result }) => match result {
                    codegg::protocol::git::GitReadResultDto::Branches(list) => (
                        list.branches
                            .into_iter()
                            .map(|branch| branch.name)
                            .collect(),
                        None,
                    ),
                    _ => (
                        Vec::new(),
                        Some("the branch read returned another shape".to_string()),
                    ),
                },
                Ok(CoreResponse::Error { code, message }) => {
                    (Vec::new(), Some(format!("{code}: {message}")))
                }
                Ok(other) => (Vec::new(), Some(format!("unexpected response: {other:?}"))),
                Err(error) => (Vec::new(), Some(error.to_string())),
            };
            Some(TuiCommand::WorkspaceBranchesLoaded {
                request_id,
                branches,
                error,
            })
        },
    );
}

fn submit_launch(app: &mut App) {
    let planned = {
        let Some(dashboard) = app.dialog_state.workspace_dashboard.as_ref() else {
            return;
        };
        let Some(launch) = dashboard.view.launch.as_ref() else {
            return;
        };
        if launch.submitting {
            return;
        }
        let placement = match launch.step {
            LaunchStep::Placement => {
                if launch.selected == 0 {
                    None
                } else {
                    launch
                        .ready_worktrees()
                        .nth(launch.selected.saturating_sub(1))
                        .map(|worktree| {
                            codegg::protocol::core::SessionLaunchPlacementDto::ExistingManagedWorktree {
                                worktree_id: worktree.worktree_id.clone(),
                            }
                        })
                }
            }
            LaunchStep::Base => None,
            LaunchStep::Branch => {
                let base_ref = launch.branches.get(launch.base_selected).cloned();
                let target_branch =
                    Some(launch.branch_input.trim().to_string()).filter(|name| !name.is_empty());
                Some(
                    codegg::protocol::core::SessionLaunchPlacementDto::NewManagedCheckout {
                        base_ref,
                        target_branch,
                    },
                )
            }
        };
        placement.map(|placement| {
            (
                launch.project_id.clone(),
                placement,
                launch.idempotency_key.clone(),
            )
        })
    };
    let Some((project_id, placement, idempotency_key)) = planned else {
        return;
    };
    let request_id = next_request(app);
    if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
        if let Some(launch) = dashboard.view.launch.as_mut() {
            launch.submitting = true;
            launch.launch_request_id = Some(request_id);
            launch.error = None;
        }
    }
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Workspace,
        "workspace_session_launch",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::WorkspaceLaunchFinished {
                    request_id,
                    session_id: None,
                    workspace_id: None,
                    branch: None,
                    stage: "accepted".to_string(),
                    converged: false,
                    outcome: WorkspaceLaunchOutcome::Unknown,
                    error: Some("no daemon connection".to_string()),
                });
            };
            let request = codegg::core::new_request(
                format!("workspace-launch-{request_id}"),
                CoreRequest::SessionLaunch {
                    project_id,
                    intent: codegg::protocol::core::SessionLaunchIntentDto::New,
                    parent_session_id: None,
                    placement,
                    idempotency_key,
                },
            );
            // The CoreResponse does not echo this correlation id (including on
            // older daemons), so this task attaches the captured local id to
            // every completion instead of dropping an otherwise valid answer.
            match core_client.request(request).await {
                Ok(CoreResponse::SessionLaunch {
                    session_id,
                    workspace_id,
                    branch,
                    stage,
                    converged,
                    ..
                }) => Some(TuiCommand::WorkspaceLaunchFinished {
                    request_id,
                    session_id: Some(session_id),
                    workspace_id: Some(workspace_id),
                    branch,
                    stage,
                    converged,
                    outcome: WorkspaceLaunchOutcome::Succeeded,
                    error: None,
                }),
                Ok(CoreResponse::Error { code, message }) => {
                    Some(TuiCommand::WorkspaceLaunchFinished {
                        request_id,
                        session_id: None,
                        workspace_id: None,
                        branch: None,
                        stage: code,
                        converged: false,
                        outcome: WorkspaceLaunchOutcome::Refused,
                        error: Some(message),
                    })
                }
                Ok(other) => Some(TuiCommand::WorkspaceLaunchFinished {
                    request_id,
                    session_id: None,
                    workspace_id: None,
                    branch: None,
                    stage: "error".to_string(),
                    converged: false,
                    outcome: WorkspaceLaunchOutcome::Unknown,
                    error: Some(format!("unexpected response: {other:?}")),
                }),
                Err(error) => Some(TuiCommand::WorkspaceLaunchFinished {
                    request_id,
                    session_id: None,
                    workspace_id: None,
                    branch: None,
                    stage: "error".to_string(),
                    converged: false,
                    outcome: WorkspaceLaunchOutcome::Unknown,
                    error: Some(error.to_string()),
                }),
            }
        },
    );
}

fn reveal_workspace(app: &mut App, row: &TreeRow) {
    let workspace_id = match row.kind {
        TreeKind::Workspace => row.workspace_id.clone(),
        TreeKind::Worktree => row.workspace_id.clone(),
        TreeKind::Project => None,
    };
    let Some(workspace_id) = workspace_id else {
        return;
    };
    let project_id = row.project_id.clone();
    prepare_workspace_section(app, WorkspaceSectionKind::Team);
    let worktrees_loaded = {
        let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() else {
            return;
        };
        dashboard.view.reveal_workspace_id = Some(workspace_id.clone());
        dashboard.view.team_project_id = Some(project_id.clone());
        dashboard.view.team_memberships = None;
        dashboard.view.team_loading = false;
        dashboard.view.team_error = None;
        dashboard.view.team_notice = None;
        dashboard.view.member_form = false;
        dashboard.view.mode = WorkspaceMode::Normal;
        dashboard.view.input_focus = crate::app::state::workspace_view::WorkspaceInputFocus::Tree;
        dashboard.view.expanded.insert(workspace_id.clone());
        dashboard.view.worktrees.contains_key(&workspace_id)
    };
    if !worktrees_loaded {
        fetch_worktrees(app, workspace_id);
    }
    crate::commands::team::start_show_team(app, project_id);
}

fn open_inline_team(app: &mut App, row: &TreeRow) {
    if row.kind != TreeKind::Project {
        reveal_workspace(app, row);
        return;
    }
    prepare_workspace_section(app, WorkspaceSectionKind::Team);
    if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
        dashboard.view.reveal_workspace_id = None;
        dashboard.view.team_project_id = Some(row.project_id.clone());
        dashboard.view.team_memberships = None;
        dashboard.view.team_loading = false;
        dashboard.view.team_error = None;
        dashboard.view.team_notice = None;
    }
    crate::commands::team::start_show_team(app, row.project_id.clone());
}

fn begin_member_form(app: &mut App) {
    let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() else {
        return;
    };
    if dashboard.view.team_project_id.is_none() {
        dashboard.view.notice =
            Some("Reveal a workspace or open its team section first".to_string());
        return;
    }
    dashboard.view.member_form = true;
    dashboard.view.member_principal.clear();
    dashboard.view.member_role = "contributor".to_string();
    dashboard.view.mode = WorkspaceMode::Insert;
    dashboard.view.input_focus = crate::app::state::workspace_view::WorkspaceInputFocus::MemberForm;
    dashboard.view.team_notice = None;
}

fn handle_member_form_key(app: &mut App, key: KeyEvent) -> bool {
    use crate::app::state::workspace_view::WorkspaceInputFocus;
    match key.code {
        KeyCode::Esc => {
            if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                dashboard.view.member_form = false;
                dashboard.view.member_principal.clear();
                dashboard.view.mode = WorkspaceMode::Normal;
                dashboard.view.input_focus = WorkspaceInputFocus::Tree;
            }
        }
        KeyCode::Backspace if key.modifiers.is_empty() => {
            if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                dashboard.view.member_principal.pop();
            }
        }
        KeyCode::Tab => {
            if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                dashboard.view.member_role = match dashboard.view.member_role.as_str() {
                    "viewer" => "contributor".to_string(),
                    "contributor" => "maintainer".to_string(),
                    _ => "viewer".to_string(),
                };
            }
        }
        KeyCode::Enter => {
            let (project_id, principal, role) = app
                .dialog_state
                .workspace_dashboard
                .as_mut()
                .map(|dashboard| {
                    dashboard.view.member_form = false;
                    dashboard.view.mode = WorkspaceMode::Normal;
                    dashboard.view.input_focus = WorkspaceInputFocus::Tree;
                    (
                        dashboard.view.team_project_id.clone(),
                        dashboard.view.member_principal.trim().to_string(),
                        dashboard.view.member_role.clone(),
                    )
                })
                .unwrap_or_default();
            if principal.is_empty() {
                if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                    dashboard.view.team_notice =
                        Some("Enter a principal id before adding a member".to_string());
                }
            } else if let Some(project_id) = project_id {
                crate::commands::team::start_workspace_member_add(app, project_id, principal, role);
            }
        }
        KeyCode::Char(ch) if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT => {
            if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                if dashboard.view.member_principal.chars().count() < 256 {
                    dashboard.view.member_principal.push(ch);
                }
            }
        }
        _ => {}
    }
    true
}

// -- Launch sheet keys ------------------------------------------------

fn begin_launch(app: &mut App, row: &TreeRow) {
    let (project_id, workspace_id) = match row.kind {
        TreeKind::Workspace => (row.project_id.clone(), row.id.clone()),
        TreeKind::Worktree => (
            row.project_id.clone(),
            row.workspace_id.clone().unwrap_or_default(),
        ),
        TreeKind::Project => {
            let single = app
                .dialog_state
                .workspace_dashboard
                .as_ref()
                .and_then(|dashboard| dashboard.view.workspaces.get(&row.id))
                .filter(|workspaces| workspaces.len() == 1)
                .map(|workspaces| workspaces[0].workspace_id.clone());
            match single {
                Some(workspace_id) => (row.id.clone(), workspace_id),
                None => {
                    toggle_expand(app, row);
                    if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                        dashboard.view.notice =
                            Some("select a workspace or worktree, then n".to_string());
                    }
                    return;
                }
            }
        }
    };
    let sheet = LaunchSheet::new(project_id, workspace_id.clone());
    if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
        dashboard.view.launch = Some(sheet);
        dashboard.view.notice = None;
    }
    fetch_worktrees(app, workspace_id);
}

fn handle_launch_key(app: &mut App, key: KeyEvent) -> bool {
    let step = app
        .dialog_state
        .workspace_dashboard
        .as_ref()
        .and_then(|dashboard| dashboard.view.launch.as_ref())
        .map(|launch| launch.step)
        .unwrap_or(LaunchStep::Placement);
    match key.code {
        KeyCode::Esc => {
            if step == LaunchStep::Placement {
                if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                    dashboard.view.launch = None;
                }
            } else if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                if let Some(launch) = dashboard.view.launch.as_mut() {
                    launch.step = LaunchStep::Placement;
                    launch.error = None;
                }
            }
        }
        KeyCode::Char('j') | KeyCode::Down if key.modifiers.is_empty() => {
            if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                if let Some(launch) = dashboard.view.launch.as_mut() {
                    match launch.step {
                        LaunchStep::Placement => {
                            launch.selected =
                                (launch.selected + 1).min(launch.placement_len().saturating_sub(1));
                        }
                        LaunchStep::Base => {
                            launch.base_selected = (launch.base_selected + 1)
                                .min(launch.branches.len().saturating_sub(1));
                        }
                        LaunchStep::Branch => {}
                    }
                }
            }
        }
        KeyCode::Char('k') | KeyCode::Up if key.modifiers.is_empty() => {
            if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                if let Some(launch) = dashboard.view.launch.as_mut() {
                    match launch.step {
                        LaunchStep::Placement => {
                            launch.selected = launch.selected.saturating_sub(1);
                        }
                        LaunchStep::Base => {
                            launch.base_selected = launch.base_selected.saturating_sub(1);
                        }
                        LaunchStep::Branch => {}
                    }
                }
            }
        }
        KeyCode::Enter => {
            let mut fetch_base = None;
            let mut submit = false;
            if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                if let Some(launch) = dashboard.view.launch.as_mut() {
                    match launch.step {
                        LaunchStep::Placement => {
                            if launch.selected == 0 {
                                launch.step = LaunchStep::Base;
                                fetch_base = Some(launch.project_id.clone());
                            } else {
                                submit = true;
                            }
                        }
                        LaunchStep::Base => {
                            if !launch.branches.is_empty() {
                                launch.step = LaunchStep::Branch;
                            }
                        }
                        LaunchStep::Branch => submit = true,
                    }
                }
            }
            if let Some(project_id) = fetch_base {
                fetch_branches(app, project_id);
            }
            if submit {
                submit_launch(app);
            }
        }
        KeyCode::Char('t') if key.modifiers.is_empty() && step == LaunchStep::Branch => {
            if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                if let Some(launch) = dashboard.view.launch.as_mut() {
                    launch.branch_input.clear();
                }
            }
        }
        KeyCode::Backspace if step == LaunchStep::Branch => {
            if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                if let Some(launch) = dashboard.view.launch.as_mut() {
                    launch.branch_input.pop();
                }
            }
        }
        KeyCode::Char(ch)
            if step == LaunchStep::Branch
                && (key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT) =>
        {
            if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                if let Some(launch) = dashboard.view.launch.as_mut() {
                    if launch.branch_input.chars().count() < 128 {
                        launch.branch_input.push(ch);
                    }
                }
            }
        }
        _ => {}
    }
    true
}

// -- Key routing ------------------------------------------------------

fn activate_selected_row(app: &mut App) {
    let Some(row) = selected_row(app) else {
        return;
    };
    match row.kind {
        TreeKind::Project => open_project(app, &row.project_id),
        TreeKind::Workspace | TreeKind::Worktree => {
            if row.workspace_id.is_some() {
                reveal_workspace(app, &row);
            } else {
                toggle_expand(app, &row);
            }
        }
    }
}

pub(crate) fn handle_workspace_view_key(app: &mut App, key: KeyEvent) -> bool {
    let Some(dashboard) = app.dialog_state.workspace_dashboard.as_ref() else {
        return false;
    };
    let focus = dashboard.view.input_focus;
    let mode = dashboard.view.mode;
    let detail_open = dashboard.view.detail.is_some();
    let member_form_open = dashboard.view.member_form;

    use crate::app::state::workspace_view::WorkspaceInputFocus;
    match (key.code, key.modifiers) {
        // Global Project Picker hotkeys stay reachable from Workspace.
        (KeyCode::Char('F'), KeyModifiers::SHIFT)
        | (KeyCode::Char('\\'), KeyModifiers::CONTROL) => return false,
        _ => {}
    }

    if focus == WorkspaceInputFocus::Tree
        && mode == WorkspaceMode::Normal
        && crate::input::handle_key_with_bindings(
            key,
            Some(&app.ui_state.bindings),
            crate::input::InputMode::Normal,
        ) == Some(crate::input::InputAction::OpenPanelManager)
    {
        return false;
    }

    if app
        .dialog_state
        .project_picker
        .as_ref()
        .is_some_and(|picker| {
            picker.workspace_inline && picker.phase != crate::app::state::PickerPhase::Catalog
        })
    {
        app.handle_workspace_picker_key(key);
        return true;
    }
    if member_form_open || focus == WorkspaceInputFocus::MemberForm {
        return handle_member_form_key(app, key);
    }
    if app
        .dialog_state
        .workspace_dashboard
        .as_ref()
        .is_some_and(|dashboard| dashboard.view.launch.is_some())
    {
        return handle_launch_key(app, key);
    }

    if focus == WorkspaceInputFocus::Panel || focus == WorkspaceInputFocus::Composer {
        if key.code == KeyCode::Esc {
            if focus == WorkspaceInputFocus::Panel {
                crate::commands::workspace_dashboard::focus_workspace_composer(app);
            } else {
                crate::commands::workspace_dashboard::leave_workspace_view(app);
            }
            return true;
        }
        return false;
    }

    // ADR-0042: in Insert a printable is text, in Normal a bare character is a
    // claimable app action -- and a claim belongs to the surface that owns the
    // keyboard. These three capitals are tree claims. They sit below every
    // text-owning branch (inline picker, member form, launch sheet, composer,
    // panel draft) so a shifted letter reaches the input the user is typing
    // into instead of performing a route verb behind it.
    if focus == WorkspaceInputFocus::Tree && mode == WorkspaceMode::Normal {
        match key.code {
            KeyCode::Char('X') if key.modifiers == KeyModifiers::SHIFT => {
                crate::commands::workspace_dashboard::leave_workspace_view(app);
                return true;
            }
            KeyCode::Char('H') if key.modifiers == KeyModifiers::SHIFT => {
                crate::commands::workspace_dashboard::focus_workspace_model_composer(app);
                return true;
            }
            KeyCode::Char('L') if key.modifiers == KeyModifiers::SHIFT => {
                crate::commands::workspace_dashboard::focus_workspace_chat(app);
                return true;
            }
            _ => {}
        }
    }

    if mode == WorkspaceMode::Insert {
        match key.code {
            KeyCode::Esc => {
                if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                    dashboard.view.mode = WorkspaceMode::Normal;
                    dashboard.view.input_focus = WorkspaceInputFocus::Tree;
                }
            }
            KeyCode::Backspace if key.modifiers.is_empty() => {
                if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                    dashboard.view.pop_filter();
                }
                let len = visible_rows(app).len();
                clamp_selection(app, len);
                sync_selected_project(app);
            }
            KeyCode::Enter if key.modifiers.is_empty() => activate_selected_row(app),
            KeyCode::Up => move_selection(app, -1),
            KeyCode::Down => move_selection(app, 1),
            KeyCode::Char(ch)
                if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT =>
            {
                if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                    dashboard.view.push_filter(ch);
                }
                let len = visible_rows(app).len();
                clamp_selection(app, len);
                sync_selected_project(app);
            }
            _ => return false,
        }
        return true;
    }

    if key.code == KeyCode::Char('r') && key.modifiers == KeyModifiers::CONTROL {
        app.process_msg(crate::app::TuiMsg::WorkspaceDashboardRefresh);
        return true;
    }
    if key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
    {
        return false;
    }
    let archive_key = key.code == KeyCode::Char('s') && key.modifiers.is_empty();
    if !archive_key {
        if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
            dashboard.view.lifecycle_arm = None;
            dashboard.view.notice = None;
        }
    }
    match key.code {
        KeyCode::Esc => {
            let filtered = app
                .dialog_state
                .workspace_dashboard
                .as_ref()
                .is_some_and(|dashboard| !dashboard.view.filter.is_empty());
            let revealed = app
                .dialog_state
                .workspace_dashboard
                .as_ref()
                .is_some_and(|dashboard| {
                    dashboard.view.reveal_workspace_id.is_some()
                        || dashboard.view.team_project_id.is_some()
                });
            if detail_open {
                if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                    dashboard.view.detail = None;
                }
            } else if revealed {
                if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                    dashboard.view.reveal_workspace_id = None;
                    dashboard.view.team_project_id = None;
                    dashboard.view.team_memberships = None;
                    dashboard.view.team_error = None;
                    dashboard.view.team_notice = None;
                    dashboard.view.member_form = false;
                }
            } else if filtered {
                if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                    dashboard.view.filter.clear();
                    dashboard.view.selected = 0;
                }
                sync_selected_project(app);
            } else {
                crate::commands::workspace_dashboard::leave_workspace_view(app);
            }
        }
        KeyCode::Char('i') if key.modifiers.is_empty() => {
            if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                dashboard.view.mode = WorkspaceMode::Insert;
                dashboard.view.input_focus = WorkspaceInputFocus::Filter;
            }
        }
        KeyCode::Char('j') | KeyCode::Down if key.modifiers.is_empty() => move_selection(app, 1),
        KeyCode::Char('k') | KeyCode::Up if key.modifiers.is_empty() => move_selection(app, -1),
        KeyCode::PageDown => move_selection(app, 10),
        KeyCode::PageUp => move_selection(app, -10),
        KeyCode::Char('g') | KeyCode::Home if key.modifiers.is_empty() => select_edge(app, false),
        KeyCode::Char('G') | KeyCode::End if key.modifiers.is_empty() => select_edge(app, true),
        KeyCode::Char(' ') if key.modifiers.is_empty() => {
            if let Some(row) = selected_row(app) {
                toggle_expand(app, &row);
            }
        }
        KeyCode::Enter | KeyCode::Char('l') | KeyCode::Right
            if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT =>
        {
            activate_selected_row(app);
        }
        KeyCode::Char('h') | KeyCode::Left | KeyCode::Backspace => {
            if let Some(row) = selected_row(app) {
                collapse_selected(app, &row);
            }
        }
        KeyCode::Char('n') if key.modifiers.is_empty() => {
            if let Some(row) = selected_row(app) {
                begin_launch(app, &row);
            }
        }
        KeyCode::Char('d') if key.modifiers.is_empty() => {
            if let Some(row) = selected_row(app) {
                open_detail(app, &row);
            }
        }
        KeyCode::Char('r') if key.modifiers == KeyModifiers::CONTROL => {
            app.process_msg(crate::app::TuiMsg::WorkspaceDashboardRefresh);
        }
        KeyCode::Char('a') if key.modifiers.is_empty() => {
            let revealed = app
                .dialog_state
                .workspace_dashboard
                .as_ref()
                .is_some_and(|dashboard| {
                    dashboard.view.reveal_workspace_id.is_some()
                        || dashboard.view.team_project_id.is_some()
                });
            if revealed {
                begin_member_form(app);
            } else {
                begin_lifecycle(app, ProjectLifecycleEntry::Register, None);
            }
        }
        KeyCode::Char('e') if key.modifiers.is_empty() => {
            if let Some(row) = selected_row(app) {
                begin_lifecycle(app, ProjectLifecycleEntry::Edit, Some(row.project_id));
            }
        }
        KeyCode::Char('s') if key.modifiers.is_empty() => {
            if let Some(row) = selected_row(app) {
                arm_or_run_archive(app, &row);
            }
        }
        KeyCode::Char('x') if key.modifiers.is_empty() => {
            if let Some(row) = selected_row(app) {
                begin_lifecycle(app, ProjectLifecycleEntry::Destroy, Some(row.project_id));
            }
        }
        KeyCode::Char('t') if key.modifiers.is_empty() => {
            if let Some(row) = selected_row(app) {
                open_inline_team(app, &row);
            }
        }
        _ if !key.modifiers.is_empty() => return false,
        _ => {}
    }
    true
}

/// Start a lifecycle action, saying why when there is nothing to act on.
fn begin_lifecycle(
    app: &mut App,
    entry: ProjectLifecycleEntry,
    project_id: Option<String>,
) -> bool {
    if entry == ProjectLifecycleEntry::Destroy {
        if let Some(project_id) = project_id.as_deref() {
            let project_name = app
                .dialog_state
                .workspace_dashboard
                .as_ref()
                .and_then(|dashboard| {
                    dashboard
                        .rows
                        .iter()
                        .find(|row| row.summary.project_id == project_id)
                        .map(|row| row.summary.display_name.clone())
                })
                .unwrap_or_else(|| project_id.to_string());
            if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                dashboard.view.notice = Some(format!(
                    "press s to archive {project_name} first; destroy it from the project \
                     picker (Tab shows archived)"
                ));
            }
            // This route lists active projects and refuses its own "x"; destroy is the picker's "d".
            return true;
        }
    }
    let started = crate::commands::project_picker::begin_lifecycle_from(app, entry, project_id);
    if !started {
        if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
            dashboard.view.notice = Some("Select a project row first".to_string());
        }
    }
    started
}

fn project_is_archived(app: &App, project_id: &str) -> bool {
    app.project_catalog
        .entries
        .iter()
        .find(|entry| entry.project_id == project_id)
        .is_some_and(|entry| entry.archived_at.is_some())
}

/// Arm archive/restore on the first press, perform it on the second.
fn arm_or_run_archive(app: &mut App, row: &TreeRow) {
    let restore = project_is_archived(app, &row.project_id);
    let already_armed = app
        .dialog_state
        .workspace_dashboard
        .as_ref()
        .and_then(|dashboard| dashboard.view.lifecycle_arm.clone())
        .is_some_and(|arm| arm.project_id == row.project_id && arm.restore == restore);
    if already_armed {
        if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
            dashboard.view.lifecycle_arm = None;
            dashboard.view.notice = None;
        }
        begin_lifecycle(
            app,
            if restore {
                ProjectLifecycleEntry::Restore
            } else {
                ProjectLifecycleEntry::Archive
            },
            Some(row.project_id.clone()),
        );
        return;
    }
    let verb = if restore { "restore" } else { "archive" };
    if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
        dashboard.view.lifecycle_arm = Some(LifecycleArm {
            project_id: row.project_id.clone(),
            restore,
        });
        dashboard.view.notice = Some(format!("press s again to {verb} {}", row.label));
    }
}

// -- Completion appliers ----------------------------------------------

pub(crate) fn apply_project_loaded(
    app: &mut App,
    request_id: u64,
    view_instance_id: uuid::Uuid,
    generation: u64,
    reconnect_epoch: u64,
    project_id: String,
    project: Option<Box<codegg::protocol::dto::ProjectDetailsDto>>,
    error: Option<String>,
) {
    let current_reconnect_epoch = app.routing_registry.reconnect_epoch;
    let request_is_current =
        app.dialog_state
            .workspace_dashboard
            .as_ref()
            .is_some_and(|dashboard| {
                dashboard.view_instance_id == view_instance_id
                    && dashboard.generation == generation
                    && dashboard.reconnect_epoch == reconnect_epoch
                    && current_reconnect_epoch == reconnect_epoch
                    && dashboard.view.project_request_ids.get(&project_id) == Some(&request_id)
                    && dashboard.view.workspaces_loading.contains(&project_id)
            });
    if !request_is_current {
        tracing::debug!(
            request_id,
            project_id,
            "dropping stale workspace ProjectGet completion"
        );
        crate::commands::workspace_dashboard::cancel_composer_target_request(app, request_id);
        return;
    }

    let (project, error) = match project {
        Some(project) if project.project.project_id == project_id && error.is_none() => {
            (Some(project), None)
        }
        Some(project) if project.project.project_id != project_id => (
            None,
            Some("ProjectGet returned a different project identity".to_string()),
        ),
        Some(_) => (None, error),
        None => (None, error),
    };
    let error = error.or_else(|| {
        project
            .is_none()
            .then(|| "project lookup returned no data".to_string())
    });
    let pending = app
        .dialog_state
        .workspace_dashboard
        .as_ref()
        .and_then(|dashboard| dashboard.view.pending_composer_target.as_ref())
        .filter(|pending| pending.request_id == request_id)
        .cloned();

    {
        let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() else {
            return;
        };
        dashboard.view.workspaces_loading.remove(&project_id);
        dashboard.view.project_request_ids.remove(&project_id);
        match project {
            Some(project) => {
                dashboard
                    .view
                    .workspaces
                    .insert(project_id.clone(), project.workspaces.clone());
                dashboard
                    .view
                    .workspace_generations
                    .insert(project_id.clone(), generation);
                if dashboard.view.detail.as_deref() == Some(project_id.as_str()) {
                    dashboard.view.detail_data = Some(*project);
                    dashboard.view.detail_loading = false;
                    dashboard.view.detail_error = None;
                }
            }
            None => {
                if dashboard.view.detail.as_deref() == Some(project_id.as_str()) {
                    dashboard.view.detail_loading = false;
                    dashboard.view.detail_error = error.clone();
                }
                dashboard.view.notice = error.clone();
            }
        }
    }

    let Some(pending) = pending else {
        return;
    };
    let selection_is_current = pending.view_id == view_instance_id
        && pending.generation == generation
        && pending.reconnect_epoch == reconnect_epoch
        && pending.selection.project_id == project_id
        && crate::commands::workspace_dashboard::composer_selection_snapshot(app).as_ref()
            == Some(&pending.selection);
    let outcome = if !selection_is_current {
        crate::app::state::workspace_view::ComposerTargetOutcome::Cancelled
    } else if let Some(error) = error {
        crate::app::state::workspace_view::ComposerTargetOutcome::Refused(error)
    } else {
        match crate::commands::workspace_dashboard::resolve_composer_target(app) {
            Ok((context, tab_id)) => {
                crate::app::state::workspace_view::ComposerTargetOutcome::Ready { context, tab_id }
            }
            Err(refusal) => crate::app::state::workspace_view::ComposerTargetOutcome::Refused(
                refusal.to_string(),
            ),
        }
    };
    let _ =
        crate::commands::workspace_dashboard::complete_composer_target(app, request_id, outcome);
}

pub(crate) fn apply_worktrees_loaded(
    app: &mut App,
    workspace_id: String,
    worktrees: Vec<codegg::protocol::dto::ManagedWorktreeDto>,
    error: Option<String>,
) {
    {
        let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() else {
            return;
        };
        dashboard.view.worktrees_loading.remove(&workspace_id);
        if let Some(launch) = dashboard.view.launch.as_mut() {
            if launch.workspace_id == workspace_id {
                launch.worktrees_loading = false;
            }
        }
        if let Some(error) = error {
            dashboard.view.notice = Some(error);
        } else {
            if let Some(launch) = dashboard.view.launch.as_mut() {
                if launch.workspace_id == workspace_id {
                    launch.worktrees = worktrees.clone();
                }
            }
            dashboard.view.worktrees.insert(workspace_id, worktrees);
        }
    }
}

pub(crate) fn apply_branches_loaded(
    app: &mut App,
    request_id: u64,
    branches: Vec<String>,
    error: Option<String>,
) {
    let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() else {
        return;
    };
    let Some(launch) = dashboard.view.launch.as_mut() else {
        return;
    };
    if launch.branches_request_id != Some(request_id) {
        tracing::debug!(
            request_id,
            current_request_id = ?launch.branches_request_id,
            "dropping stale workspace branch completion"
        );
        return;
    }
    launch.branches_request_id = None;
    launch.branches_loading = false;
    match error {
        Some(error) => launch.error = Some(error),
        None => {
            launch.branches = branches;
            launch.base_selected = 0;
            if launch.branches.is_empty() {
                launch.error = Some("this repository has no local branches".to_string());
            }
        }
    }
}

pub(crate) fn apply_launch_finished(
    app: &mut App,
    request_id: u64,
    outcome: WorkspaceLaunchOutcome,
    session_id: Option<String>,
    branch: Option<String>,
    stage: String,
    converged: bool,
    error: Option<String>,
) {
    let notice = {
        let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() else {
            return;
        };
        let Some(launch) = dashboard.view.launch.as_mut() else {
            return;
        };
        if launch.launch_request_id != Some(request_id) {
            tracing::debug!(
                request_id,
                current_request_id = ?launch.launch_request_id,
                "dropping stale workspace launch completion"
            );
            return;
        }
        launch.launch_request_id = None;
        launch.submitting = false;
        launch.stage = stage.clone();
        if let Some(error) = error {
            if outcome == WorkspaceLaunchOutcome::Refused {
                // A definitive refusal starts a new key; an uncertain result
                // keeps the key so retry can converge on the same launch.
                launch.idempotency_key = uuid::Uuid::new_v4().to_string();
            }
            launch.error = Some(format!("{stage}: {error}"));
            return;
        }
        let Some(session_id) = session_id else {
            launch.error = Some("the launch returned no session".to_string());
            return;
        };
        let _ = converged;
        let branch = branch.unwrap_or_default();
        dashboard.view.launch = None;
        Some((
            session_id,
            if branch.is_empty() {
                "Session launched".to_string()
            } else {
                format!("Session launched on {branch}")
            },
        ))
    };
    let Some((session_id, notice)) = notice else {
        return;
    };
    if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
        dashboard.view.notice = Some(notice);
    }
    crate::commands::sessions::start_activate_session(app, session_id);
}

#[cfg(test)]
mod tests {
    use super::{apply_project_loaded, start_project_workspaces_load};
    use crate::app::{App, TuiCommand};
    use async_trait::async_trait;
    use codegg::core::CoreClient;
    use codegg::protocol::core::{
        CoreEvent, CoreRequest, CoreResponse, EventEnvelope, RequestEnvelope,
    };
    use tokio::sync::mpsc;

    struct SilentProjectGetClient(mpsc::UnboundedSender<String>);

    #[async_trait]
    impl CoreClient for SilentProjectGetClient {
        async fn request(
            &self,
            request: RequestEnvelope<CoreRequest>,
        ) -> Result<CoreResponse, codegg::error::AppError> {
            let CoreRequest::ProjectGet { project_id } = request.payload else {
                return Err(codegg::error::AppError::Tui(
                    "workspace fixture expected ProjectGet".to_string(),
                ));
            };
            let _ = self.0.send(project_id);
            std::future::pending().await
        }

        fn subscribe(&self) -> mpsc::Receiver<EventEnvelope<CoreEvent>> {
            let (_tx, rx) = mpsc::channel(1);
            rx
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn workspace_project_get_timeout_clears_loading_and_reports_error() {
        let (started_tx, mut started_rx) = mpsc::unbounded_channel();
        let mut app = App::new_for_testing("/tmp".to_string());
        let return_tab = app.project_tabs.active_tab_id().cloned();
        app.dialog_state.workspace_dashboard = Some(
            crate::app::state::workspace_dashboard::WorkspaceDashboardState::new(
                return_tab,
                app.routing_registry.reconnect_epoch,
            ),
        );
        app.set_core_client(std::sync::Arc::new(SilentProjectGetClient(started_tx)));
        let (tx, mut rx) = mpsc::channel(8);
        app.tui_cmd_tx = Some(tx);

        let request_id = start_project_workspaces_load(&mut app, "project-timeout".to_string())
            .expect("dashboard state and command channel start ProjectGet");
        assert!(app
            .dialog_state
            .workspace_dashboard
            .as_ref()
            .unwrap()
            .view
            .workspaces_loading
            .contains("project-timeout"));
        assert_eq!(
            started_rx.recv().await.expect("ProjectGet request started"),
            "project-timeout"
        );

        let command = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
            .await
            .expect("the local ProjectGet deadline should win")
            .expect("the TUI command sender remains open");
        let TuiCommand::WorkspaceProjectLoaded {
            request_id: completion_id,
            view_instance_id,
            generation,
            reconnect_epoch,
            project_id,
            project,
            error,
        } = command
        else {
            panic!("silent ProjectGet must complete with WorkspaceProjectLoaded");
        };
        assert_eq!(completion_id, request_id);
        assert_eq!(project_id, "project-timeout");
        assert!(error
            .as_deref()
            .is_some_and(|message| message.contains("ProjectGet timed out")));

        apply_project_loaded(
            &mut app,
            completion_id,
            view_instance_id,
            generation,
            reconnect_epoch,
            project_id,
            project,
            error,
        );

        let dashboard = app
            .dialog_state
            .workspace_dashboard
            .as_ref()
            .expect("dashboard remains open after failed lookup");
        assert!(!dashboard
            .view
            .workspaces_loading
            .contains("project-timeout"));
        assert!(!dashboard
            .view
            .project_request_ids
            .contains_key("project-timeout"));
        assert!(dashboard
            .view
            .notice
            .as_deref()
            .is_some_and(|message| message.contains("ProjectGet timed out")));
    }
}
