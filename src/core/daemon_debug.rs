use crate::protocol::core::{CoreRequest, CoreResponse};
use crate::protocol::debug::{DebugOperationDto, DebugResultDto};

use super::daemon::CoreDaemon;

fn result_error(code: &str, message: &str) -> DebugResultDto {
    DebugResultDto::Error {
        code: code.to_owned(),
        message: message.to_owned(),
    }
}

fn operation_matches_half(is_read: bool, operation: &DebugOperationDto) -> bool {
    is_read != operation.is_control()
}

impl CoreDaemon {
    pub(crate) async fn handle_debug_request(
        &self,
        request: CoreRequest,
        client_id: &str,
    ) -> Result<CoreResponse, crate::error::AppError> {
        let (is_read, request) = match request {
            CoreRequest::DebugRead { request } => (true, request),
            CoreRequest::DebugControl { request } => (false, request),
            _ => {
                return Ok(CoreResponse::Debug {
                    result: result_error(
                        "debug_operation_mismatch",
                        "request does not belong to the debug family",
                    ),
                })
            }
        };
        if !operation_matches_half(is_read, &request.operation) {
            return Ok(CoreResponse::Debug {
                result: result_error(
                    "debug_operation_mismatch",
                    "debug operation does not match its authority",
                ),
            });
        }
        let Some(workspace_id) = request.workspace_id.as_deref() else {
            return Ok(CoreResponse::Debug {
                result: result_error(
                    "debug_workspace_not_found",
                    "debug workspace is not available",
                ),
            });
        };
        let (workspace_root, _) = match self
            .resolve_workspace_git_root(&request.project_id, workspace_id)
            .await
        {
            Ok(roots) => roots,
            Err(_) => {
                return Ok(CoreResponse::Debug {
                    result: result_error(
                        "debug_workspace_not_found",
                        "debug workspace is not available",
                    ),
                })
            }
        };
        let result = self
            .debug
            .handle_operation(
                &request.project_id,
                workspace_id,
                &workspace_root,
                request.operation,
                client_id,
            )
            .await;
        Ok(CoreResponse::Debug { result })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::daemon::CoreDaemon;
    use crate::core::new_request;

    fn request(operation: DebugOperationDto) -> CoreRequest {
        CoreRequest::DebugRead {
            request: crate::protocol::debug::DebugRequestDto {
                project_id: "missing-project".into(),
                workspace_id: None,
                operation,
            },
        }
    }

    #[test]
    fn operation_halves_are_structurally_separate() {
        assert!(!operation_matches_half(
            true,
            &DebugOperationDto::SessionStop {
                debug_session_id: "s".into()
            }
        ));
        assert!(!operation_matches_half(
            false,
            &DebugOperationDto::AdapterList
        ));
        assert!(operation_matches_half(
            true,
            &DebugOperationDto::AdapterList
        ));
        assert!(operation_matches_half(
            false,
            &DebugOperationDto::SessionStop {
                debug_session_id: "s".into()
            }
        ));
    }

    #[tokio::test]
    async fn omitted_workspace_is_refused_without_project_fallback() {
        let daemon = CoreDaemon::new(None, None, None);
        let response = daemon
            .handle_request(new_request(
                "debug-no-workspace".into(),
                request(DebugOperationDto::AdapterList),
            ))
            .await
            .expect("not-found response");
        assert!(
            matches!(response, CoreResponse::Debug { result: DebugResultDto::Error { code, .. } } if code == "debug_workspace_not_found")
        );
    }

    #[tokio::test]
    async fn mismatched_read_is_refused_before_workspace_resolution() {
        let daemon = CoreDaemon::new(None, None, None);
        let response = daemon
            .handle_request(new_request(
                "debug-mismatch".into(),
                request(DebugOperationDto::SessionLaunch {
                    configuration: crate::protocol::debug::DebugConfigurationDto {
                        label: "test".into(),
                        adapter: "lldb-dap".into(),
                        request: crate::protocol::debug::DebugLaunchKindDto::Launch,
                        program: Some("app".into()),
                        args: Vec::new(),
                        cwd: None,
                        env: Default::default(),
                        stop_on_entry: false,
                        port: None,
                    },
                }),
            ))
            .await
            .expect("mismatch response");
        assert!(
            matches!(response, CoreResponse::Debug { result: DebugResultDto::Error { code, .. } } if code == "debug_operation_mismatch")
        );
    }

    #[tokio::test]
    async fn pooled_debug_authority_allows_viewer_read_and_contributor_control() {
        use codegg_core::project_catalog::{ProjectCatalog, RegisterLocalProject};
        use codegg_core::team::{PrincipalKind, ProjectRole, TeamStore};
        use codegg_core::transport_auth::{AuthMethod, AuthenticatedPrincipal, TransportClass};
        use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
        use std::str::FromStr;

        let temp = tempfile::tempdir().expect("workspace");
        // execution-ownership: test_only
        let initialized = std::process::Command::new("git")
            .args(["init", "--quiet"])
            .current_dir(temp.path())
            .status()
            .expect("initialize test workspace Git repository");
        assert!(initialized.success());
        let url = format!(
            "file:debug_auth_{}?mode=memory&cache=shared",
            uuid::Uuid::new_v4().simple()
        );
        let options = SqliteConnectOptions::from_str(&url)
            .expect("sqlite options")
            .create_if_missing(true)
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .expect("sqlite pool");
        crate::session::schema::migrate(&pool)
            .await
            .expect("schema");
        let daemon = CoreDaemon::new(Some(pool.clone()), None, None);
        let workspace = daemon
            .workspaces
            .get_or_register(temp.path())
            .await
            .expect("workspace registration");
        let project = ProjectCatalog::new(pool.clone())
            .register_local_project(
                RegisterLocalProject {
                    display_name: "Debug authorization".into(),
                    description: None,
                    tags: Vec::new(),
                    primary_repository_id: None,
                },
                &workspace.id,
                "debug-auth-test",
            )
            .await
            .expect("project registration");
        let team = TeamStore::new(pool);
        let viewer = team
            .create_principal(PrincipalKind::Human, "Debug viewer")
            .await
            .expect("viewer principal");
        let contributor = team
            .create_principal(PrincipalKind::Human, "Debug contributor")
            .await
            .expect("contributor principal");
        team.create_membership(&project.project_id, &viewer.id, ProjectRole::Viewer)
            .await
            .expect("viewer membership");
        team.create_membership(
            &project.project_id,
            &contributor.id,
            ProjectRole::Contributor,
        )
        .await
        .expect("contributor membership");
        for (client, principal) in [
            ("viewer-client", viewer.id),
            ("contributor-client", contributor.id),
        ] {
            daemon.clients.register_with_principal(
                client.to_owned(),
                principal.as_str().to_owned(),
                None,
                AuthenticatedPrincipal::reconstructed(
                    principal,
                    PrincipalKind::Human,
                    AuthMethod::PersonalToken,
                    TransportClass::AuthenticatedRemote,
                    client,
                ),
            );
        }

        let debug_request = |control: bool| {
            let request = crate::protocol::debug::DebugRequestDto {
                project_id: project.project_id.as_str().to_owned(),
                workspace_id: Some(workspace.id.as_str().to_owned()),
                operation: if control {
                    DebugOperationDto::SessionStop {
                        debug_session_id: "missing-session".into(),
                    }
                } else {
                    DebugOperationDto::AdapterList
                },
            };
            if control {
                CoreRequest::DebugControl { request }
            } else {
                CoreRequest::DebugRead { request }
            }
        };
        let viewer_read = daemon
            .handle_request_for_client(
                new_request("viewer-debug-read".into(), debug_request(false)),
                "viewer-client",
            )
            .await
            .expect("viewer read response");
        assert!(
            matches!(
                &viewer_read,
                CoreResponse::Debug {
                    result: DebugResultDto::Adapters { .. }
                }
            ),
            "viewer debug read response: {viewer_read:?}"
        );

        let viewer_control = daemon
            .handle_request_for_client(
                new_request("viewer-debug-control".into(), debug_request(true)),
                "viewer-client",
            )
            .await
            .expect("viewer control denial");
        assert!(matches!(viewer_control, CoreResponse::Error { .. }));

        let contributor_control = daemon
            .handle_request_for_client(
                new_request("contributor-debug-control".into(), debug_request(true)),
                "contributor-client",
            )
            .await
            .expect("contributor control response");
        assert!(matches!(
            contributor_control,
            CoreResponse::Debug {
                result: DebugResultDto::Error { code, .. }
            } if code == "debug_session_not_found"
        ));
    }
}
