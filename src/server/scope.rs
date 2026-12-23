//! Request-scoped project/workspace resolution for server adapters.
//!
//! A server process deliberately has no default project.  The only legacy
//! compatibility supported here is resolving a directory that already maps
//! to exactly one active project/workspace binding.

use serde::Deserialize;
use sqlx::SqlitePool;
use std::sync::Arc;

use crate::error::{AppError, AxumAppError, StorageError};
use codegg_core::context::{ProjectContext, ProjectContextRequest, ProjectContextResolver};
use codegg_core::identity::ProjectId;
use codegg_core::project_catalog::ProjectCatalog;
use codegg_core::project_storage::{ProjectLifecycle, ProjectStorage};
use codegg_core::workspace::{SqliteWorkspaceStore, WorkspaceStore};

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ScopeQuery {
    pub project_id: Option<String>,
    pub workspace_id: Option<String>,
    /// Legacy compatibility locator. It is never an identity and must map
    /// uniquely to an existing active binding.
    pub directory: Option<String>,
}

impl ScopeQuery {
    pub(crate) fn from_json(params: &serde_json::Value) -> Self {
        params
            .as_object()
            .map(|params| Self {
                project_id: params
                    .get("project_id")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned),
                workspace_id: params
                    .get("workspace_id")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned),
                directory: params
                    .get("directory")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned),
            })
            .unwrap_or_default()
    }
}

pub(crate) fn context_error(code: &str, message: impl Into<String>) -> AxumAppError {
    AppError::Storage(StorageError::NotFound(format!(
        "{code}: {}",
        message.into()
    )))
    .into()
}

pub(crate) fn resolver(pool: SqlitePool) -> ProjectContextResolver {
    let store: Arc<dyn WorkspaceStore> = Arc::new(SqliteWorkspaceStore::new(pool.clone()));
    ProjectContextResolver::new(
        ProjectStorage::new(pool.clone()),
        ProjectCatalog::new(pool),
        store,
    )
}

/// A blank identity is an absent one. An adapter that serialises an unset
/// scope as an empty string names nothing; reading that as a malformed
/// identity would report a caller error the caller did not make.
fn present(value: Option<&str>) -> Option<&str> {
    value.filter(|value| !value.trim().is_empty())
}

pub(crate) async fn resolve_context(
    pool: &SqlitePool,
    scope: &ScopeQuery,
    session_id: Option<&str>,
) -> Result<ProjectContext, AxumAppError> {
    match (
        present(scope.project_id.as_deref()),
        present(scope.workspace_id.as_deref()),
        present(scope.directory.as_deref()),
    ) {
        (Some(project_id), Some(workspace_id), _) => resolver(pool.clone())
            .resolve(
                ProjectContextRequest::from_raw(project_id, workspace_id, session_id)
                    .map_err(|e| context_error("invalid_project_context", e.to_string()))?,
            )
            .await
            .map_err(|e| context_error(context_error_code(&e), e.to_string())),
        (None, None, Some(directory)) => {
            let context = resolver(pool.clone())
                .resolve_directory(directory)
                .await
                .map_err(|e| context_error(context_error_code(&e), e.to_string()))?;
            if let Some(session_id) = session_id {
                resolver(pool.clone())
                    .resolve(
                        ProjectContextRequest::new(
                            context.project_id.clone(),
                            context.workspace_id.clone(),
                        )
                        .with_session_id(
                            codegg_core::context::SessionId::parse(session_id).map_err(|e| {
                                context_error("invalid_session_context", e.to_string())
                            })?,
                        ),
                    )
                    .await
                    .map_err(|e| context_error(context_error_code(&e), e.to_string()))
            } else {
                Ok(context)
            }
        }
        (Some(_), None, _) | (None, Some(_), _) => Err(context_error(
            "project_context_required",
            "project_id and workspace_id must be provided together",
        )),
        (None, None, None) => Err(context_error(
            "project_context_required",
            "provide project_id and workspace_id, or a unique directory locator",
        )),
    }
}

fn context_error_code(error: &codegg_core::context::ContextResolutionError) -> &'static str {
    use codegg_core::context::ContextResolutionError;
    match error {
        ContextResolutionError::DirectoryNotFound => "project_context_required",
        ContextResolutionError::DirectoryAmbiguous(_) => "ambiguous_project_context",
        ContextResolutionError::ProjectNotFound | ContextResolutionError::WorkspaceNotFound => {
            "project_context_not_found"
        }
        ContextResolutionError::ProjectArchived | ContextResolutionError::WorkspaceArchived => {
            "project_context_archived"
        }
        ContextResolutionError::BindingProjectMismatch
        | ContextResolutionError::SessionBindingMismatch => "project_context_mismatch",
        ContextResolutionError::BindingMissing
        | ContextResolutionError::BindingNotResolved { .. }
        | ContextResolutionError::SessionBindingMissing
        | ContextResolutionError::SessionBindingNotResolved { .. } => "project_context_unresolved",
        ContextResolutionError::InvalidInput(_) => "invalid_project_context",
        ContextResolutionError::CatalogFailure(_)
        | ContextResolutionError::StorageFailure(_)
        | ContextResolutionError::WorkspaceStoreFailure(_) => "project_context_unavailable",
    }
}

/// Name the project a project-scoped route may act on.
///
/// A caller bound to a project/workspace names both identities, and a chat
/// session is not part of that binding, so none is required here. Only a
/// genuinely ambiguous caller is refused: one that names a workspace without
/// its project, one that names nothing, or one whose identities do not resolve
/// through the daemon's own binding. Every refusal carries a typed code, and
/// the identity returned is the durable project identity — the caller's
/// directory locator is never promoted into one.
pub(crate) async fn require_explicit_project(
    pool: &SqlitePool,
    scope: &ScopeQuery,
) -> Result<ProjectId, AxumAppError> {
    match (
        present(scope.project_id.as_deref()),
        present(scope.workspace_id.as_deref()),
    ) {
        // Bound: both identities resolve through the same binding the command
        // scope names. A pair the daemon did not bind fails with the
        // resolver's typed reason instead of being trusted as identity.
        (Some(_), Some(_)) => Ok(resolve_context(pool, scope, None).await?.project_id),
        // Project-only: the project must exist and be active. Nothing is
        // claimed about a workspace the caller did not name.
        (Some(project_id), None) => {
            let project_id = ProjectId::parse(project_id).map_err(|_| {
                context_error(
                    "invalid_project_context",
                    "project_id is not a valid project identity",
                )
            })?;
            let project = ProjectCatalog::new(pool.clone())
                .get_project(&project_id)
                .await
                .map_err(|error| {
                    let code = match error {
                        codegg_core::project_catalog::CatalogError::NotFound(_) => {
                            "project_context_not_found"
                        }
                        codegg_core::project_catalog::CatalogError::InvalidValue(_) => {
                            "invalid_project_context"
                        }
                        codegg_core::project_catalog::CatalogError::Conflict(_)
                        | codegg_core::project_catalog::CatalogError::AlreadyExists(_)
                        | codegg_core::project_catalog::CatalogError::Database(_) => {
                            "project_context_unavailable"
                        }
                    };
                    context_error(code, error.to_string())
                })?;
            if project.lifecycle != ProjectLifecycle::Active {
                return Err(context_error(
                    "project_context_archived",
                    "project is archived",
                ));
            }
            Ok(project_id)
        }
        (None, Some(_)) => Err(context_error(
            "project_context_required",
            "workspace_id requires its project_id",
        )),
        (None, None) => Err(context_error(
            "project_context_required",
            "project_id is required for this project-scoped operation",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codegg_core::project_catalog::RegisterLocalProject;
    use codegg_core::project_storage::BindingStatus;
    use codegg_core::workspace::WorkspaceRegistry;

    async fn test_pool() -> SqlitePool {
        let pool = SqlitePool::connect("sqlite::memory:")
            .await
            .expect("in-memory pool");
        codegg_core::session::schema::migrate(&pool)
            .await
            .expect("migrate test pool");
        pool
    }

    /// One project bound to the first workspace, plus a second registered
    /// workspace no project is bound to. Every value produced here is a
    /// durable identity; no caller supplies a path as identity.
    struct Fixture {
        pool: SqlitePool,
        project_id: ProjectId,
        bound_workspace_id: String,
        unbound_workspace_id: String,
    }

    async fn bound_fixture() -> Fixture {
        let pool = test_pool().await;
        let dir = tempfile::tempdir().expect("a temporary directory");
        let bound_root = dir.path().join("bound");
        let unbound_root = dir.path().join("unbound");
        std::fs::create_dir_all(&bound_root).expect("the bound root");
        std::fs::create_dir_all(&unbound_root).expect("the unbound root");
        let store: Arc<dyn WorkspaceStore> = Arc::new(SqliteWorkspaceStore::new(pool.clone()));
        let registry = WorkspaceRegistry::new_for_tests(store);
        let bound = registry
            .get_or_register(&bound_root)
            .await
            .expect("register the bound workspace");
        let unbound = registry
            .get_or_register(&unbound_root)
            .await
            .expect("register the unbound workspace");
        let project = ProjectCatalog::new(pool.clone())
            .register_local_project(
                RegisterLocalProject {
                    display_name: "C002 scope".to_string(),
                    description: None,
                    tags: Vec::new(),
                    primary_repository_id: None,
                },
                &bound.id,
                "c002_scope_test",
            )
            .await
            .expect("register the project");
        Fixture {
            pool,
            project_id: project.project_id,
            bound_workspace_id: bound.id.as_str().to_string(),
            unbound_workspace_id: unbound.id.as_str().to_string(),
        }
    }

    /// The typed code a scope refusal carries. The context error helper
    /// renders it as the leading segment of the not-found message.
    fn code_of(error: &AxumAppError) -> String {
        match &error.0 {
            AppError::Storage(StorageError::NotFound(message)) => message
                .split(':')
                .next()
                .unwrap_or_default()
                .trim()
                .to_string(),
            other => panic!("a scope refusal must be a typed not-found, got {other:?}"),
        }
    }

    /// The sessions-list route resolution seam: the daemon-assigned pair
    /// resolves with no chat session, and the identity the route acts on is
    /// the durable one it resolved.
    #[tokio::test]
    async fn a_bound_project_and_workspace_resolve_without_a_session() {
        let fixture = bound_fixture().await;
        let scope = ScopeQuery {
            project_id: Some(fixture.project_id.as_str().to_string()),
            workspace_id: Some(fixture.bound_workspace_id.clone()),
            directory: None,
        };
        let context = resolve_context(&fixture.pool, &scope, None)
            .await
            .expect("a bound pair must resolve with no session");
        assert_eq!(context.project_id, fixture.project_id);
        assert!(
            context.session_id.is_none(),
            "no session was named, so none may be invented"
        );
        assert_eq!(
            context.binding_status,
            BindingStatus::Resolved,
            "the route may only serve a resolved binding"
        );
        let named = require_explicit_project(&fixture.pool, &scope)
            .await
            .expect("a bound caller naming both identities must be served");
        assert_eq!(named, fixture.project_id);
    }

    /// The refusal this change removes: naming the workspace alongside its
    /// project was read as a workspace without its project. Only the
    /// genuinely ambiguous shapes are refused now.
    #[tokio::test]
    async fn only_an_ambiguous_scope_is_refused() {
        let fixture = bound_fixture().await;
        let workspace_only = ScopeQuery {
            project_id: None,
            workspace_id: Some(fixture.bound_workspace_id.clone()),
            directory: None,
        };
        assert_eq!(
            code_of(
                &require_explicit_project(&fixture.pool, &workspace_only)
                    .await
                    .expect_err("a workspace without its project is ambiguous")
            ),
            "project_context_required"
        );
        assert_eq!(
            code_of(
                &require_explicit_project(&fixture.pool, &ScopeQuery::default())
                    .await
                    .expect_err("an empty scope names no project")
            ),
            "project_context_required"
        );
        let project_only = ScopeQuery {
            project_id: Some(fixture.project_id.as_str().to_string()),
            workspace_id: None,
            directory: None,
        };
        assert_eq!(
            require_explicit_project(&fixture.pool, &project_only)
                .await
                .expect("an active catalog project is a scope"),
            fixture.project_id
        );
    }

    /// Both halves existing in the catalog is not a binding. A workspace the
    /// daemon never bound to the named project must not become an identity.
    #[tokio::test]
    async fn an_unbound_workspace_does_not_become_an_identity() {
        let fixture = bound_fixture().await;
        let scope = ScopeQuery {
            project_id: Some(fixture.project_id.as_str().to_string()),
            workspace_id: Some(fixture.unbound_workspace_id.clone()),
            directory: None,
        };
        assert_eq!(
            code_of(
                &require_explicit_project(&fixture.pool, &scope)
                    .await
                    .expect_err("an unbound workspace is not the project workspace")
            ),
            "project_context_unresolved"
        );
    }

    /// An unknown project is refused as unknown, never served as an empty
    /// list, and a malformed identity is distinguished from a missing one.
    #[tokio::test]
    async fn an_unknown_project_identity_is_refused() {
        let pool = test_pool().await;
        let unknown = ScopeQuery {
            project_id: Some(ProjectId::new().as_str().to_string()),
            workspace_id: None,
            directory: None,
        };
        assert_eq!(
            code_of(
                &require_explicit_project(&pool, &unknown)
                    .await
                    .expect_err("an unregistered project is refused")
            ),
            "project_context_not_found"
        );
        // An unset scope serialised as an empty string names nothing, so the
        // refusal must name the missing scope rather than a malformed value.
        let blank = ScopeQuery {
            project_id: Some(String::new()),
            workspace_id: None,
            directory: None,
        };
        assert_eq!(
            code_of(
                &require_explicit_project(&pool, &blank)
                    .await
                    .expect_err("a blank identity names no project")
            ),
            "project_context_required"
        );
        // A path is a locator and never an identity.
        let path_like = ScopeQuery {
            project_id: Some("bad/project".to_string()),
            workspace_id: None,
            directory: None,
        };
        assert_eq!(
            code_of(
                &require_explicit_project(&pool, &path_like)
                    .await
                    .expect_err("a path is not a project identity")
            ),
            "invalid_project_context"
        );
    }
}
