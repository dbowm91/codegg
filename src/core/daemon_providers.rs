//! `Providers` request family for `CoreDaemon`.

use crate::error::AppError;
use crate::protocol::core::{CoreEvent, CoreRequest, CoreResponse};

use super::daemon::CoreDaemon;
use super::daemon::{
    connection_detail_dto, connection_lifecycle_response, eggpool_error_code,
    eggpool_error_message, purge_blocker_dto, purge_blocker_summary,
};

impl CoreDaemon {
    pub(crate) async fn handle_providers_request(
        &self,
        request: CoreRequest,
        request_id: &str,
        trusted_client_id: &str,
        authority: codegg_core::transport_auth::RequestAuthorityContext,
        authz_decision: codegg_core::authorization::AuthorizationDecision,
    ) -> Result<CoreResponse, AppError> {
        let _ = (request_id, trusted_client_id, &authority, &authz_decision);
        match request {
            CoreRequest::EggpoolConnectionCreate { request } => {
                let Some(provisioner) = self.eggpool_provisioner.as_ref() else {
                    return Ok(CoreResponse::Error {
                        code: "provider_connections_unavailable".to_string(),
                        message: "Provider connections require a daemon SQLite catalog".to_string(),
                    });
                };
                match provisioner.create(request).await {
                    Ok(result) => Ok(CoreResponse::EggpoolConnectionCreated { result }),
                    Err(error) => Ok(CoreResponse::Error {
                        code: eggpool_error_code(&error).to_string(),
                        message: eggpool_error_message(&error).to_string(),
                    }),
                }
            }
            CoreRequest::ProviderConnectionCreate { request } => {
                let Some(provisioner) = self.eggpool_provisioner.as_ref() else {
                    return Ok(CoreResponse::Error {
                        code: "provider_connections_unavailable".to_string(),
                        message: "Provider connections require a daemon SQLite catalog".to_string(),
                    });
                };
                match provisioner.create_connection(request).await {
                    Ok(result) => Ok(CoreResponse::ProviderConnectionCreated { result }),
                    Err(error) => Ok(CoreResponse::Error {
                        code: eggpool_error_code(&error).to_string(),
                        message: eggpool_error_message(&error).to_string(),
                    }),
                }
            }
            CoreRequest::ProviderConnectionImport { dry_run } => {
                let Some(provisioner) = self.eggpool_provisioner.as_ref() else {
                    return Ok(CoreResponse::Error {
                        code: "provider_connections_unavailable".to_string(),
                        message: "Provider connections require a daemon SQLite catalog".to_string(),
                    });
                };
                match provisioner.import_declarations(dry_run).await {
                    Ok(report) => Ok(CoreResponse::ProviderConnectionImported {
                        report: report.to_dto(),
                    }),
                    Err(error) => Ok(CoreResponse::Error {
                        code: eggpool_error_code(&error).to_string(),
                        message: eggpool_error_message(&error).to_string(),
                    }),
                }
            }
            CoreRequest::ProviderSetupList => Ok(CoreResponse::ProviderSetupList {
                providers: provider_setup_catalog_dtos(),
            }),
            CoreRequest::ProviderOAuthBegin {
                provider_id,
                display_name,
                scope,
                flow_id,
            } => {
                let Some(service) = self.oauth_flows.as_ref() else {
                    return Ok(CoreResponse::Error {
                        code: "provider_connections_unavailable".to_string(),
                        message: "OAuth sign-in requires the daemon credential store".to_string(),
                    });
                };
                match erase_future(service.begin(flow_id, &provider_id, display_name, scope)).await
                {
                    Ok(flow) => Ok(CoreResponse::ProviderOAuthFlow {
                        flow: flow.to_dto(),
                    }),
                    Err(error) => Ok(CoreResponse::Error {
                        code: error.code().to_string(),
                        message: error.message(),
                    }),
                }
            }
            CoreRequest::ProviderOAuthStatus { flow_id } => {
                let Some(service) = self.oauth_flows.as_ref() else {
                    return Ok(CoreResponse::Error {
                        code: "provider_connections_unavailable".to_string(),
                        message: "OAuth sign-in requires the daemon credential store".to_string(),
                    });
                };
                match service.status(&flow_id) {
                    Ok(flow) => Ok(CoreResponse::ProviderOAuthFlow {
                        flow: flow.to_dto(),
                    }),
                    Err(error) => Ok(CoreResponse::Error {
                        code: error.code().to_string(),
                        message: error.message(),
                    }),
                }
            }
            CoreRequest::ProviderOAuthCancel { flow_id } => {
                let Some(service) = self.oauth_flows.as_ref() else {
                    return Ok(CoreResponse::Error {
                        code: "provider_connections_unavailable".to_string(),
                        message: "OAuth sign-in requires the daemon credential store".to_string(),
                    });
                };
                match service.cancel(&flow_id) {
                    Ok(flow) => Ok(CoreResponse::ProviderOAuthFlow {
                        flow: flow.to_dto(),
                    }),
                    Err(error) => Ok(CoreResponse::Error {
                        code: error.code().to_string(),
                        message: error.message(),
                    }),
                }
            }
            CoreRequest::EggpoolConnectionCancel { operation_id } => {
                let Some(provisioner) = self.eggpool_provisioner.as_ref() else {
                    return Ok(CoreResponse::Error {
                        code: "provider_connections_unavailable".to_string(),
                        message: "Provider connections require a daemon SQLite catalog".to_string(),
                    });
                };
                if provisioner.cancel(&operation_id) {
                    Ok(CoreResponse::EggpoolConnectionCancelled { operation_id })
                } else {
                    Ok(CoreResponse::Error {
                        code: "connection_not_in_flight".to_string(),
                        message: "Connection operation is not in flight".to_string(),
                    })
                }
            }
            CoreRequest::EggpoolConnectionStatus { operation_id } => {
                let Some(provisioner) = self.eggpool_provisioner.as_ref() else {
                    return Ok(CoreResponse::Error {
                        code: "provider_connections_unavailable".to_string(),
                        message: "Provider connections require a daemon SQLite catalog".to_string(),
                    });
                };
                match provisioner.status(&operation_id).await {
                    Ok(status) => Ok(CoreResponse::EggpoolConnectionStatus { status }),
                    Err(error) => Ok(CoreResponse::Error {
                        code: eggpool_error_code(&error).to_string(),
                        message: eggpool_error_message(&error).to_string(),
                    }),
                }
            }
            CoreRequest::ProviderConnectionList => {
                let Some(provisioner) = self.eggpool_provisioner.as_ref() else {
                    return Ok(CoreResponse::Error {
                        code: "provider_connections_unavailable".to_string(),
                        message: "Provider connections require a daemon SQLite catalog".to_string(),
                    });
                };
                match provisioner.list().await {
                    Ok(connections) => Ok(CoreResponse::ProviderConnections { connections }),
                    Err(error) => Ok(CoreResponse::Error {
                        code: eggpool_error_code(&error).to_string(),
                        message: eggpool_error_message(&error).to_string(),
                    }),
                }
            }
            CoreRequest::ProviderConnectionModels { connection_id } => {
                let Some(provisioner) = self.eggpool_provisioner.as_ref() else {
                    return Ok(CoreResponse::Error {
                        code: "provider_connections_unavailable".to_string(),
                        message: "Provider connections require a daemon SQLite catalog".to_string(),
                    });
                };
                let Ok(connection_id) =
                    codegg_core::identity::ProviderConnectionId::parse(&connection_id)
                else {
                    return Ok(CoreResponse::Error {
                        code: "invalid_connection_id".to_string(),
                        message: "Provider connection ID is invalid".to_string(),
                    });
                };
                match provisioner.models(&connection_id).await {
                    Ok((catalog_revision, models)) => Ok(CoreResponse::ProviderConnectionModels {
                        connection_id: connection_id.to_string(),
                        catalog_revision,
                        models,
                    }),
                    Err(error) => Ok(CoreResponse::Error {
                        code: eggpool_error_code(&error).to_string(),
                        message: eggpool_error_message(&error).to_string(),
                    }),
                }
            }
            CoreRequest::ConnectionGet { connection_id } => {
                let Some(provisioner) = self.eggpool_provisioner.as_ref() else {
                    return Ok(CoreResponse::Error {
                        code: "provider_connections_unavailable".to_string(),
                        message: "Provider connections require a daemon SQLite catalog".to_string(),
                    });
                };
                let summaries = match provisioner.list().await {
                    Ok(summaries) => summaries,
                    Err(error) => {
                        return Ok(CoreResponse::Error {
                            code: "provider_connections_unavailable".to_string(),
                            message: error.to_string(),
                        });
                    }
                };
                let Some(summary) = summaries
                    .into_iter()
                    .find(|summary| summary.id == connection_id)
                else {
                    return Ok(CoreResponse::Error {
                        code: "connection_not_found".to_string(),
                        message: "Provider connection was not found".to_string(),
                    });
                };
                Ok(CoreResponse::ConnectionDetail {
                    detail: connection_detail_dto(&summary),
                })
            }
            CoreRequest::ConnectionListDetail => {
                let Some(provisioner) = self.eggpool_provisioner.as_ref() else {
                    return Ok(CoreResponse::Error {
                        code: "provider_connections_unavailable".to_string(),
                        message: "Provider connections require a daemon SQLite catalog".to_string(),
                    });
                };
                let summaries = match provisioner.list().await {
                    Ok(summaries) => summaries,
                    Err(error) => {
                        return Ok(CoreResponse::Error {
                            code: "provider_connections_unavailable".to_string(),
                            message: error.to_string(),
                        });
                    }
                };
                let details = summaries.iter().map(connection_detail_dto).collect();
                Ok(CoreResponse::ConnectionDetails { details })
            }
            CoreRequest::ConnectionRotateSecretStage { request_id, secret } => {
                let Some(provisioner) = self.eggpool_provisioner.as_ref() else {
                    return Ok(CoreResponse::Error {
                        code: "provider_connections_unavailable".to_string(),
                        message: "Provider connections require a daemon SQLite catalog".to_string(),
                    });
                };
                let handle = match codegg_protocol::provider::SecretInputRef::new(format!(
                    "rot-secret-{}",
                    uuid::Uuid::new_v4()
                )) {
                    Ok(handle) => handle,
                    Err(reason) => {
                        return Ok(CoreResponse::Error {
                            code: "connection_rotation_secret_rejected".to_string(),
                            message: format!("Generated rotation secret handle rejected: {reason}"),
                        });
                    }
                };
                if !provisioner.register_rotation_secret(handle.clone(), secret.expose().to_owned())
                {
                    return Ok(CoreResponse::Error {
                        code: "connection_rotation_secret_rejected".to_string(),
                        message: "Rotation secret was rejected by the bounded local secret buffer"
                            .to_string(),
                    });
                }
                Ok(CoreResponse::ConnectionRotateSecretStaged {
                    request_id,
                    secret: handle,
                })
            }
            CoreRequest::ConnectionRotateBegin {
                request_id,
                connection_id,
                expected_revision,
                change,
                secret,
            } => {
                let Some(provisioner) = self.eggpool_provisioner.as_ref() else {
                    return Ok(CoreResponse::Error {
                        code: "provider_connections_unavailable".to_string(),
                        message: "Provider connections require a daemon SQLite catalog".to_string(),
                    });
                };
                let Ok(connection_id) =
                    codegg_core::identity::ProviderConnectionId::parse(&connection_id)
                else {
                    return Ok(CoreResponse::Error {
                        code: "invalid_connection_id".to_string(),
                        message: "Provider connection ID is invalid".to_string(),
                    });
                };
                let delete_previous = matches!(
                    change,
                    codegg_protocol::provider::ConnectionRotateChange::CredentialOnly
                        | codegg_protocol::provider::ConnectionRotateChange::CredentialAndEndpoint { .. }
                );
                match provisioner
                    .rotate(
                        &request_id,
                        &connection_id,
                        expected_revision,
                        change,
                        secret,
                        delete_previous,
                    )
                    .await
                {
                    Ok(result) => {
                        if let Some(manager) = self.deps.connection_manager.as_ref() {
                            manager.rotate(
                                &connection_id,
                                result
                                    .new_revision
                                    .unwrap_or(expected_revision)
                                    .saturating_sub(1),
                            );
                        }
                        self.event_log
                            .publish(
                                None,
                                None,
                                CoreEvent::ConnectionRotated {
                                    connection_id: connection_id.to_string(),
                                    new_revision: result.new_revision.unwrap_or(expected_revision),
                                    catalog_revision: result.catalog_revision.clone(),
                                    actor_seam: "local_operator".to_string(),
                                },
                            )
                            .await;
                        Ok(CoreResponse::ConnectionRotateStatus { result })
                    }
                    Err(error) => Ok(CoreResponse::Error {
                        code: "connection_rotation_failed".to_string(),
                        message: error.to_string(),
                    }),
                }
            }
            CoreRequest::ConnectionRotateCancel { request_id } => {
                let Some(provisioner) = self.eggpool_provisioner.as_ref() else {
                    return Ok(CoreResponse::Error {
                        code: "provider_connections_unavailable".to_string(),
                        message: "Provider connections require a daemon SQLite catalog".to_string(),
                    });
                };
                let cancelled = provisioner.cancel(&request_id);
                let result = provisioner.rotation_status(&request_id).unwrap_or(
                    codegg_protocol::provider::ConnectionRotateStatusDto {
                        request_id,
                        connection_id: String::new(),
                        state: if cancelled { "cancelling" } else { "unknown" }.to_string(),
                        new_revision: None,
                        catalog_revision: None,
                        error_code: (!cancelled).then(|| "operation_not_found".to_string()),
                    },
                );
                Ok(CoreResponse::ConnectionRotateStatus { result })
            }
            CoreRequest::ConnectionRotateStatus { request_id } => {
                let result = self
                    .eggpool_provisioner
                    .as_ref()
                    .and_then(|provisioner| provisioner.rotation_status(&request_id))
                    .unwrap_or(codegg_protocol::provider::ConnectionRotateStatusDto {
                        request_id,
                        connection_id: String::new(),
                        state: "unknown".to_string(),
                        new_revision: None,
                        catalog_revision: None,
                        error_code: Some("operation_not_found".to_string()),
                    });
                Ok(CoreResponse::ConnectionRotateStatus { result })
            }
            CoreRequest::ConnectionRefreshBegin {
                connection_id,
                expected_revision,
            } => {
                let Some(provisioner) = self.eggpool_provisioner.as_ref() else {
                    return Ok(CoreResponse::Error {
                        code: "provider_connections_unavailable".to_string(),
                        message: "Provider connections require a daemon SQLite catalog".to_string(),
                    });
                };
                let Ok(connection_id) =
                    codegg_core::identity::ProviderConnectionId::parse(&connection_id)
                else {
                    return Ok(CoreResponse::Error {
                        code: "invalid_connection_id".to_string(),
                        message: "Provider connection ID is invalid".to_string(),
                    });
                };
                let operation_id = format!("refresh-{}", uuid::Uuid::new_v4());
                match provisioner
                    .refresh_with_operation(&operation_id, &connection_id, expected_revision)
                    .await
                {
                    Ok(result) => {
                        if let Some(manager) = self.deps.connection_manager.as_ref() {
                            manager.refresh(&connection_id);
                        }
                        Ok(CoreResponse::ConnectionRefreshResult { result })
                    }
                    Err(error) => Ok(CoreResponse::Error {
                        code: "connection_refresh_failed".to_string(),
                        message: error.to_string(),
                    }),
                }
            }
            CoreRequest::ConnectionRefreshCancel { operation_id } => {
                let Some(provisioner) = self.eggpool_provisioner.as_ref() else {
                    return Ok(CoreResponse::Error {
                        code: "provider_connections_unavailable".to_string(),
                        message: "Provider connections require a daemon SQLite catalog".to_string(),
                    });
                };
                let cancelled = provisioner.cancel(&operation_id);
                let result = provisioner.refresh_status(&operation_id).unwrap_or(
                    codegg_protocol::provider::ConnectionRefreshStatusDto {
                        operation_id,
                        connection_id: String::new(),
                        state: if cancelled { "cancelling" } else { "unknown" }.to_string(),
                        revision: None,
                        catalog_revision: None,
                        error_code: (!cancelled).then(|| "operation_not_found".to_string()),
                    },
                );
                Ok(CoreResponse::ConnectionRefreshStatus { result })
            }
            CoreRequest::ConnectionRefreshStatus { operation_id } => {
                let result = self
                    .eggpool_provisioner
                    .as_ref()
                    .and_then(|provisioner| provisioner.refresh_status(&operation_id))
                    .unwrap_or(codegg_protocol::provider::ConnectionRefreshStatusDto {
                        operation_id,
                        connection_id: String::new(),
                        state: "unknown".to_string(),
                        revision: None,
                        catalog_revision: None,
                        error_code: Some("operation_not_found".to_string()),
                    });
                Ok(CoreResponse::ConnectionRefreshStatus { result })
            }
            CoreRequest::ConnectionEnable {
                connection_id,
                expected_revision,
                require_probe: _,
            } => {
                connection_lifecycle_response(
                    self.pool.clone(),
                    connection_id,
                    expected_revision,
                    "enable",
                )
                .await
            }
            CoreRequest::ConnectionDisable {
                connection_id,
                expected_revision,
            } => {
                connection_lifecycle_response(
                    self.pool.clone(),
                    connection_id,
                    expected_revision,
                    "disable",
                )
                .await
            }
            CoreRequest::ConnectionDelete {
                connection_id,
                expected_revision,
            } => {
                // `d` removes the row. It goes through the provisioner (not
                // the store) so the deleted connection's credential binding is
                // dropped exactly like `p` does, and a blocked delete reports
                // the concrete references instead of silently tombstoning.
                let Some(_pool) = self.pool.clone() else {
                    return Ok(CoreResponse::Error {
                        code: "provider_connections_unavailable".to_string(),
                        message: "Provider connections require a daemon SQLite catalog".to_string(),
                    });
                };
                let Ok(id) = codegg_core::identity::ProviderConnectionId::parse(&connection_id)
                else {
                    return Ok(CoreResponse::Error {
                        code: "invalid_connection_id".to_string(),
                        message: "Provider connection ID is invalid".to_string(),
                    });
                };
                let provisioner = self.eggpool_provisioner.as_ref().ok_or_else(|| {
                    anyhow::anyhow!("Eggpool provisioner is unavailable for delete")
                });
                let Ok(provisioner) = provisioner else {
                    return Ok(CoreResponse::Error {
                        code: "provider_connections_unavailable".to_string(),
                        message: "Provider connection delete requires the daemon provisioner"
                            .to_string(),
                    });
                };
                let secret_context = erase_future(provisioner.connection_secret_context(&id)).await;
                match provisioner.delete(&id, expected_revision).await {
                    Ok(codegg_core::provider_connections::PurgeOutcome::Purged) => {
                        if let Some((provider_ref, credentials)) = secret_context {
                            erase_future(self.cleanup_oauth_connection(
                                &provider_ref,
                                credentials.as_ref(),
                            ))
                            .await;
                        }
                        Ok(CoreResponse::Ack)
                    }
                    Ok(codegg_core::provider_connections::PurgeOutcome::Blocked(blockers)) => {
                        Ok(CoreResponse::Error {
                            code: "connection_delete_blocked".to_string(),
                            message: format!(
                                "Connection was not removed; it stays tombstoned until the references clear: {}. Run purge to finish.",
                                purge_blocker_summary(&blockers)
                            ),
                        })
                    }
                    Err(error) => Ok(CoreResponse::Error {
                        code: "connection_delete_failed".to_string(),
                        message: error.to_string(),
                    }),
                }
            }
            CoreRequest::ConnectionRestore {
                connection_id,
                expected_revision,
            } => {
                connection_lifecycle_response(
                    self.pool.clone(),
                    connection_id,
                    expected_revision,
                    "restore",
                )
                .await
            }
            CoreRequest::ConnectionPurge {
                connection_id,
                expected_revision,
            } => {
                let Some(_pool) = self.pool.clone() else {
                    return Ok(CoreResponse::Error {
                        code: "provider_connections_unavailable".to_string(),
                        message: "Provider connections require a daemon SQLite catalog".to_string(),
                    });
                };
                let Ok(id) = codegg_core::identity::ProviderConnectionId::parse(&connection_id)
                else {
                    return Ok(CoreResponse::Error {
                        code: "invalid_connection_id".to_string(),
                        message: "Provider connection ID is invalid".to_string(),
                    });
                };
                let provisioner = self
                    .eggpool_provisioner
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("Eggpool provisioner is unavailable for purge"));
                let Ok(provisioner) = provisioner else {
                    return Ok(CoreResponse::Error {
                        code: "provider_connections_unavailable".to_string(),
                        message: "Provider connection purge requires the daemon provisioner"
                            .to_string(),
                    });
                };
                let secret_context = erase_future(provisioner.connection_secret_context(&id)).await;
                match provisioner.purge(&id, expected_revision).await {
                    Ok(codegg_core::provider_connections::PurgeOutcome::Purged) => {
                        if let Some((provider_ref, credentials)) = secret_context {
                            erase_future(
                                self.cleanup_oauth_connection(&provider_ref, credentials.as_ref()),
                            )
                            .await;
                        }
                        Ok(CoreResponse::ConnectionPurge {
                            outcome: codegg_protocol::provider::PurgeOutcome::Purged,
                        })
                    }
                    Ok(codegg_core::provider_connections::PurgeOutcome::Blocked(blockers)) => {
                        Ok(CoreResponse::ConnectionPurge {
                            outcome: codegg_protocol::provider::PurgeOutcome::Blocked(
                                blockers.into_iter().map(purge_blocker_dto).collect(),
                            ),
                        })
                    }
                    Err(error) => Ok(CoreResponse::Error {
                        code: "connection_purge_failed".to_string(),
                        message: error.to_string(),
                    }),
                }
            }
            _ => {
                tracing::warn!("Unhandled CoreRequest variant");
                Ok(CoreResponse::Error {
                    code: "unimplemented".to_string(),
                    message: "This request type is not yet implemented".to_string(),
                })
            }
        }
    }

    /// Cancel pending OAuth flows and best-effort revoke any stored OAuth
    /// credential after a connection's metadata has been purged.
    async fn cleanup_oauth_connection(
        &self,
        provider_id: &str,
        credentials: Option<&eggpass_auth::Credentials>,
    ) {
        let Some(service) = self.oauth_flows.as_ref() else {
            return;
        };
        service.cancel_pending_for_provider(provider_id);
        if let Some(credentials) = credentials {
            service.revoke_credentials(provider_id, credentials).await;
        }
    }
}

/// Type-erase one awaited future so the large provider-request future does
/// not lengthen the compiler's recursive Send obligation chain.
fn erase_future<'a, T: 'a>(
    future: impl std::future::Future<Output = T> + Send + 'a,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>> {
    Box::pin(future)
}

/// Secret-free daemon-owned setup catalog projection for selection surfaces.
///
/// Sourced from the canonical pre-credential definitions in
/// `codegg-providers`; carries no secrets and grants no authorization.
fn provider_setup_catalog_dtos() -> Vec<codegg_protocol::provider::ProviderSetupEntryDto> {
    use codegg_providers::{
        setup_catalog::{SetupAuthFlow, SetupEndpointPolicy},
        CredentialCapability,
    };

    codegg_providers::provider_setup_catalog()
        .iter()
        .map(|definition| {
            let credential_kinds = match definition.credential_capability {
                CredentialCapability::ApiKeyOnly => vec!["api_key".to_string()],
                CredentialCapability::ApiKeyOrBearer => {
                    vec!["api_key".to_string(), "bearer".to_string()]
                }
                CredentialCapability::BearerOnly => vec!["bearer".to_string()],
            };
            let auth_flow = match definition.auth_flow {
                SetupAuthFlow::Credential => "credential",
                SetupAuthFlow::OAuthDevice => "oauth_device",
                SetupAuthFlow::OAuthLoopback => "oauth_loopback",
            };
            let (endpoint_policy, default_endpoint) = match definition.endpoint_policy {
                SetupEndpointPolicy::Fixed { base_url } => {
                    ("fixed".to_string(), Some(base_url.to_string()))
                }
                SetupEndpointPolicy::OptionalOverride { default_base_url } => (
                    "optional_override".to_string(),
                    default_base_url.map(str::to_string),
                ),
                SetupEndpointPolicy::RequiredEndpoint => ("required".to_string(), None),
                SetupEndpointPolicy::ProxyPreset { .. } => ("proxy_preset".to_string(), None),
            };
            codegg_protocol::provider::ProviderSetupEntryDto {
                id: definition.id.to_string(),
                display_name: definition.display_name.to_string(),
                description: definition.description.to_string(),
                connectable: definition.connectable,
                credential_kinds,
                auth_flow: auth_flow.to_string(),
                endpoint_policy,
                default_endpoint,
                requires_endpoint: definition.requires_endpoint(),
                env_var: definition.env_var.map(str::to_string),
                credential_required: definition.credential_required,
            }
        })
        .collect()
}
