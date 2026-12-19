use axum::{
    extract::{Extension, Query, State},
    http::StatusCode,
    Json,
};
use serde::{Deserialize, Serialize};

use super::super::authz;
use super::super::scope::{context_error, require_explicit_project, resolve_context, ScopeQuery};
use super::super::state::ServerState;
use super::file::sanitize_path_from_root;
use crate::error::{AppError, AxumAppError};
use codegg_core::authorization::Capability;
use codegg_core::project_catalog::ProjectCatalog;
use codegg_core::transport_auth::AuthenticatedPrincipal;

#[derive(Serialize)]
pub struct WorkspaceInfo {
    pub id: String,
    pub name: String,
    pub path: String,
    pub is_worktree: bool,
}

#[derive(Serialize)]
pub struct WorkspaceListResponse {
    pub workspaces: Vec<WorkspaceInfo>,
}

#[derive(Deserialize)]
pub struct CreateWorkspaceRequest {
    pub name: String,
    pub path: String,
    pub project_id: Option<String>,
    pub workspace_id: Option<String>,
}

pub async fn get_workspace(
    Extension(principal): Extension<AuthenticatedPrincipal>,
    State(state): State<ServerState>,
    Query(scope): Query<ScopeQuery>,
) -> Result<Json<WorkspaceInfo>, AxumAppError> {
    let context = resolve_context(&state.pool, &scope, None)
        .await
        .map_err(|_| authz::denial_not_found())?;
    authz::authorize_project(
        &state.pool,
        &principal,
        &context.project_id,
        Capability::ProjectRead,
        "workspace_snapshot_request",
    )
    .await?;
    let name = context.workspace_display_name.clone();
    let path = context.workspace_root.to_string_lossy().into_owned();
    let is_wt = crate::worktree::is_git_file(&context.workspace_root.join(".git"));

    Ok(Json(WorkspaceInfo {
        id: context.workspace_id.to_string(),
        name,
        path,
        is_worktree: is_wt,
    }))
}

pub async fn list_workspaces(
    Extension(principal): Extension<AuthenticatedPrincipal>,
    State(state): State<ServerState>,
    Query(scope): Query<ScopeQuery>,
) -> Result<Json<WorkspaceListResponse>, AxumAppError> {
    let project = if scope.project_id.is_some() {
        require_explicit_project(&state.pool, &scope)
            .await
            .map_err(|_| authz::denial_not_found())?
    } else {
        resolve_context(&state.pool, &scope, None)
            .await
            .map_err(|_| authz::denial_not_found())?
            .project_id
    };
    authz::authorize_project(
        &state.pool,
        &principal,
        &project,
        Capability::ProjectRead,
        "workspace_list",
    )
    .await?;
    let summaries = ProjectCatalog::new(state.pool.clone())
        .list_workspaces_for_project(&project)
        .await
        .map_err(|e| context_error("project_context_unavailable", e.to_string()))?;
    let workspaces = summaries
        .into_iter()
        .map(|workspace| {
            let is_local = workspace.target.is_local();
            WorkspaceInfo {
                id: workspace.workspace_id.to_string(),
                name: workspace.display_name,
                is_worktree: is_local
                    && crate::worktree::is_git_file(&workspace.canonical_root.join(".git")),
                path: if is_local {
                    workspace.canonical_root.to_string_lossy().into_owned()
                } else {
                    String::new()
                },
            }
        })
        .collect();
    Ok(Json(WorkspaceListResponse { workspaces }))
}

pub async fn create_workspace(
    Extension(principal): Extension<AuthenticatedPrincipal>,
    State(state): State<ServerState>,
    Json(req): Json<CreateWorkspaceRequest>,
) -> Result<(StatusCode, Json<WorkspaceInfo>), AxumAppError> {
    let scope = ScopeQuery {
        project_id: req.project_id.clone(),
        workspace_id: req.workspace_id.clone(),
        directory: None,
    };
    let context = resolve_context(&state.pool, &scope, None)
        .await
        .map_err(|_| authz::denial_not_found())?;
    // Workspace creation is a project mutation: same `project.configure`
    // gate as the Core workspace-archive family. No cwd inference; the
    // canonical project/workspace context is explicit.
    authz::authorize_project(
        &state.pool,
        &principal,
        &context.project_id,
        Capability::ProjectConfigure,
        "workspace_register",
    )
    .await?;
    // Creating a directory inside a checkout is a
    // checkout write. Refuse it while the checkout is reserved by a live
    // agent-run group, before the directory is created.
    //
    // A missing daemon is a **refusal**, not a skip.
    // Mediated this route only when a daemon was present, so a server
    // without one created the directory ungated — the exact failure the
    // gate exists to prevent. The route now requires the mediation
    // authority: without it the write is refused with the same conflict
    // disposition the daemon side uses.
    let daemon = state.daemon.as_ref().ok_or_else(|| {
        crate::error::AppError::Storage(crate::error::StorageError::Conflict(
            "checkout mediation is unavailable: the server has no daemon, so the checkout \
             reservation cannot be established"
                .to_owned(),
        ))
    })?;
    daemon
        .mediate_http_checkout_write(
            &principal,
            Some(context.project_id.clone()),
            &context.workspace_root,
            crate::core::checkout_mediation::CheckoutWriterSink::HttpWorkspaceCreate,
        )
        .await
        .map_err(|conflict| {
            crate::error::AppError::Storage(crate::error::StorageError::Conflict(
                conflict.to_string(),
            ))
        })?;
    let validated = sanitize_path_from_root(&context.workspace_root, &req.path)?;

    if !validated.exists() {
        tokio::fs::create_dir_all(&validated)
            .await
            .map_err(AppError::Io)?;
    }

    let is_wt = crate::worktree::is_git_worktree(&validated);

    Ok((
        StatusCode::CREATED,
        Json(WorkspaceInfo {
            id: validated.to_string_lossy().into_owned(),
            name: req.name,
            path: req.path,
            is_worktree: is_wt,
        }),
    ))
}
