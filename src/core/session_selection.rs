//! Daemon-owned typed service for session connection/model selection.
//!
//! Clients read and update durable selection through the protocol; frontends do not
//! construct providers or resolve secrets. Updates are revision-checked, and missing,
//! disabled, or credentialless connections return typed diagnostics without fallback.
//!
//! Explicit durable selection wins; the principal's last-used preference defaults only
//! unselected sessions.

use std::sync::Arc;

use codegg_core::identity::ProviderConnectionId;
use codegg_core::provider_connections::{
    ProviderConnection, ProviderConnectionReferenceKind, ProviderConnectionState,
    ProviderConnectionStore, ProviderKind, ProviderScope,
};
use codegg_core::session::qualified_model::{
    self, ModelAddress, QualifiedModelError, QualifiedResolution,
};
use codegg_core::session::{
    legacy_resolution, LegacyResolution, Session, SessionStore, UpdateSession,
};
use codegg_protocol::provider::{
    ProviderConnectionSummaryDto, ReasoningCapabilityAxis, ReasoningCapabilityDto,
    SelectedModelDto, SessionSelectionDto,
};

use crate::core::eggpool::EggpoolProvisioner;

pub const CONFIG_BACKED_SELECTION_REASON: &str =
    "Selected config-backed provider without a stored connection.";

#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
pub enum SelectionUpdateOutcome {
    Updated(SessionSelectionDto),
    StaleRevision {
        current_connection_id: String,
        /// Operator-facing connection name, empty when none was published.
        current_connection_name: String,
        current_revision: u64,
        current_selected_model_id: Option<String>,
    },
    StaleCatalog {
        current_revision: u64,
        current_catalog_revision: Option<String>,
        current_selected_model_id: Option<String>,
    },
    StaleSessionSelection,
    ConnectionNotSelectable {
        connection_id: String,
        state: String,
    },
    UnknownModel {
        connection_id: String,
        model_id: String,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum SelectionError {
    #[error("session not found: {0}")]
    SessionNotFound(String),
    #[error("connection store error: {0}")]
    ConnectionStore(String),
    #[error("invalid connection id: {0}")]
    InvalidConnectionId(String),
    #[error("session store error: {0}")]
    SessionStore(String),
    #[error("missing project context")]
    MissingProjectContext,
}

#[derive(Debug, Clone)]
struct ResolvedSelection {
    connection: ProviderConnection,
    catalog_revision: Option<String>,
    model: SelectedModelDto,
}

pub async fn get_selection(
    session_store: &SessionStore,
    connection_store: &ProviderConnectionStore,
    session_id: &str,
) -> Result<SessionSelectionDto, SelectionError> {
    let session = session_store
        .get(session_id)
        .await
        .map_err(|e| SelectionError::SessionStore(e.to_string()))?
        .ok_or_else(|| SelectionError::SessionNotFound(session_id.to_string()))?;

    resolve_for_session(session_store, connection_store, &session).await
}

async fn resolve_for_session(
    session_store: &SessionStore,
    connection_store: &ProviderConnectionStore,
    session: &Session,
) -> Result<SessionSelectionDto, SelectionError> {
    if let (Some(connection_id), Some(revision), Some(model_id)) = (
        session.provider_connection_id.as_ref(),
        session.provider_connection_revision,
        session.selected_model_id.as_ref(),
    ) {
        let connection_id = ProviderConnectionId::parse(connection_id)
            .map_err(|_| SelectionError::InvalidConnectionId(connection_id.clone()))?;
        match resolve_selection_by_connection(
            session_store,
            connection_store,
            session.id.as_str(),
            &connection_id,
            revision,
            model_id,
        )
        .await?
        {
            Some(resolved) => {
                let summary = summary_dto_for(&resolved.connection, connection_store).await?;
                return Ok(SessionSelectionDto::Selected {
                    connection: Box::new(summary),
                    model: Box::new(resolved.model),
                    connection_revision: resolved.connection.revision,
                    catalog_revision: resolved.catalog_revision.unwrap_or_else(|| "0".to_string()),
                });
            }
            None => {
                // Preserve the pinned endpoint; legacy resolution must not substitute credentials.
                if let Some(connection) = connection_store
                    .get(&connection_id)
                    .await
                    .map_err(|e| SelectionError::ConnectionStore(e.to_string()))?
                {
                    let summary = summary_dto_for(&connection, connection_store).await?;
                    let catalog_revision = session
                        .model_catalog_revision
                        .clone()
                        .unwrap_or_else(|| "0".to_string());
                    return Ok(SessionSelectionDto::Selected {
                        connection: Box::new(summary),
                        model: Box::new(SelectedModelDto {
                            connection_id: connection.id.to_string(),
                            model_id: model_id.clone(),
                            model_name: model_id.clone(),
                            context_window: 0,
                            max_output_tokens: None,
                            supports_tools: false,
                            supports_vision: false,
                            catalog_revision: catalog_revision.clone(),
                            reasoning_capability: Some(reasoning_capability_dto(
                                &super::load_config_or_default(),
                                &connection.provider_kind,
                                model_id,
                            )),
                        }),
                        connection_revision: connection.revision,
                        catalog_revision,
                    });
                }
                return Ok(SessionSelectionDto::LegacyUnresolved {
                    legacy_provider: "provider_connection".to_string(),
                    legacy_model: Some(model_id.clone()),
                    reason: "selected provider connection is no longer present".to_string(),
                });
            }
        }
    }

    if let Some((provider_kind, model_id)) = config_selection_identity(session) {
        return Ok(SessionSelectionDto::LegacyUnresolved {
            legacy_provider: provider_kind,
            legacy_model: Some(model_id),
            reason: CONFIG_BACKED_SELECTION_REASON.to_string(),
        });
    }

    let resolution =
        legacy_resolution::resolve_legacy_model_string(connection_store, session.model.as_deref())
            .await
            .map_err(|e| SelectionError::ConnectionStore(e.to_string()))?;
    Ok(legacy_resolution_to_dto(session.id.as_str(), &resolution))
}

async fn resolve_selection_by_connection(
    _session_store: &SessionStore,
    connection_store: &ProviderConnectionStore,
    _session_id: &str,
    connection_id: &ProviderConnectionId,
    expected_revision: u64,
    expected_model_id: &str,
) -> Result<Option<ResolvedSelection>, SelectionError> {
    let Some(connection) = connection_store
        .get(connection_id)
        .await
        .map_err(|e| SelectionError::ConnectionStore(e.to_string()))?
    else {
        return Ok(None);
    };
    if connection.state != ProviderConnectionState::Active {
        return Ok(None);
    }
    if connection.revision != expected_revision {
        return Ok(None);
    }
    let models = list_models(connection_store, connection_id).await?;
    let Some(model_row) = models.into_iter().find(|m| m.0 == expected_model_id) else {
        return Ok(None);
    };
    let catalog_revision =
        catalog_revision_for(connection_store, connection_id, connection.revision).await?;
    let reasoning_capability = reasoning_capability_dto(
        &super::load_config_or_default(),
        &connection.provider_kind,
        &model_row.0,
    );
    Ok(Some(ResolvedSelection {
        connection,
        catalog_revision: catalog_revision.clone(),
        model: SelectedModelDto {
            connection_id: connection_id.as_str().to_string(),
            model_id: model_row.0.clone(),
            model_name: model_row.1.clone(),
            context_window: model_row.2,
            max_output_tokens: model_row.3,
            supports_tools: model_row.4,
            supports_vision: model_row.5,
            catalog_revision: catalog_revision.unwrap_or_else(|| "0".to_string()),
            reasoning_capability: Some(reasoning_capability),
        },
    }))
}

/// Published reasoning capabilities are narrowed by operator override and catalog contract.
/// An unknown provider/model remains `unknown`, never inferred from another adapter.
pub fn reasoning_capability_dto(
    config: &crate::config::schema::Config,
    provider_kind: &ProviderKind,
    model_id: &str,
) -> ReasoningCapabilityDto {
    let model = format!("{provider}/{model_id}", provider = provider_kind.as_str());
    reasoning_capability_dto_for_model(config, &model)
}

pub fn reasoning_capability_dto_for_model(
    config: &crate::config::schema::Config,
    model: &str,
) -> ReasoningCapabilityDto {
    reasoning_capability_dto_with_overlay(config, model, None)
}

/// Resolve one model's capability; reject an untrusted catalog overlay that widens it.
pub fn reasoning_capability_dto_with_overlay(
    config: &crate::config::schema::Config,
    model: &str,
    overlay: Option<&codegg_config::schema::ReasoningCapabilityRecord>,
) -> ReasoningCapabilityDto {
    let profile = codegg_core::model_profile::ModelProfileResolver::new(config).resolve(model);
    let baseline = profile.reasoning_capability;
    let record = codegg_core::model_profile::capability::resolve_reasoning_capability(
        baseline.as_ref(),
        None,
        overlay,
    )
    .effective;
    ReasoningCapabilityDto {
        effort: capability_axis(record.effort_status),
        accepted_effort_labels: record.accepted_effort_labels.unwrap_or_default(),
        disable: capability_axis(record.disable_status),
        budget: capability_axis(record.budget_status),
        min_budget_tokens: record.min_thinking_budget.map(|tokens| tokens as u64),
        max_budget_tokens: record.max_thinking_budget.map(|tokens| tokens as u64),
        always_reasons: record.always_reasons,
    }
}

pub fn discovered_model_capabilities(
    config: &crate::config::schema::Config,
    models: &[crate::provider::ModelInfo],
) -> Vec<(String, ReasoningCapabilityDto)> {
    models
        .iter()
        .map(|model| {
            let name = format!("{}/{}", model.provider, model.id);
            (
                name.clone(),
                reasoning_capability_dto_with_overlay(
                    config,
                    &name,
                    model.reasoning_capability.as_ref(),
                ),
            )
        })
        .collect()
}

/// Keep unknown and unsupported capabilities distinct on the wire.
fn capability_axis(
    status: codegg_config::schema::ReasoningCapabilityStatus,
) -> ReasoningCapabilityAxis {
    use codegg_config::schema::ReasoningCapabilityStatus;
    match status {
        ReasoningCapabilityStatus::Supported => ReasoningCapabilityAxis::Supported,
        ReasoningCapabilityStatus::Unsupported => ReasoningCapabilityAxis::Unsupported,
        ReasoningCapabilityStatus::Unknown => ReasoningCapabilityAxis::Unknown,
        ReasoningCapabilityStatus::Mixed => ReasoningCapabilityAxis::Mixed,
        ReasoningCapabilityStatus::Conflicting => ReasoningCapabilityAxis::Conflicting,
    }
}

async fn list_models(
    connection_store: &ProviderConnectionStore,
    connection_id: &ProviderConnectionId,
) -> Result<Vec<(String, String, u64, Option<u64>, bool, bool)>, SelectionError> {
    let store = connection_store.clone();
    let id_string = connection_id.as_str().to_string();
    let pool = store.pool().clone();
    let _ = id_string;
    let _ = pool;
    codegg_core::session::selection_catalog::list_models_for_connection(&store, connection_id)
        .await
        .map_err(|e| SelectionError::ConnectionStore(e.to_string()))
}

async fn catalog_revision_for(
    connection_store: &ProviderConnectionStore,
    connection_id: &ProviderConnectionId,
    revision: u64,
) -> Result<Option<String>, SelectionError> {
    codegg_core::session::selection_catalog::catalog_revision_for(
        connection_store,
        connection_id,
        revision,
    )
    .await
    .map_err(|e| SelectionError::ConnectionStore(e.to_string()))
}

fn legacy_resolution_to_dto(
    _session_id: &str,
    resolution: &LegacyResolution,
) -> SessionSelectionDto {
    match resolution {
        LegacyResolution::Unset => SessionSelectionDto::Unselected {},
        LegacyResolution::Resolved { .. } => {
            // Do not project this as selected without a durable row.
            SessionSelectionDto::Unselected {}
        }
        LegacyResolution::UnresolvedLegacyProvider { provider_kind } => {
            SessionSelectionDto::LegacyUnresolved {
                legacy_provider: provider_kind.clone(),
                legacy_model: None,
                reason: format!(
                    "No active connection matches legacy provider '{provider_kind}'. Open /connect to create one, or select an existing connection explicitly."
                ),
            }
        }
        LegacyResolution::AmbiguousLegacyProvider {
            provider_kind,
            candidates,
        } => SessionSelectionDto::LegacyUnresolved {
            legacy_provider: provider_kind.clone(),
            legacy_model: None,
            reason: format!(
                "Multiple connections match legacy provider '{provider_kind}' ({}). Choose one explicitly.",
                candidates.len()
            ),
        },
        LegacyResolution::DisabledLegacyConnection {
            provider_kind,
            connection_id,
        } => SessionSelectionDto::LegacyUnresolved {
            legacy_provider: provider_kind.clone(),
            legacy_model: None,
            reason: format!(
                "Connection '{connection_id}' for provider '{provider_kind}' is disabled."
            ),
        },
        LegacyResolution::MissingCredentialLegacyConnection {
            provider_kind,
            connection_id,
        } => SessionSelectionDto::LegacyUnresolved {
            legacy_provider: provider_kind.clone(),
            legacy_model: None,
            reason: format!(
                "Connection '{connection_id}' for provider '{provider_kind}' has no usable credential."
            ),
        },
    }
}

/// Build a redacted connection summary; credential material is owned by provisioning.
async fn summary_dto_for(
    connection: &ProviderConnection,
    connection_store: &ProviderConnectionStore,
) -> Result<ProviderConnectionSummaryDto, SelectionError> {
    let health =
        codegg_core::session::selection_catalog::health_for(connection_store, &connection.id)
            .await
            .map_err(|e| SelectionError::ConnectionStore(e.to_string()))?;

    let model_count =
        codegg_core::session::selection_catalog::model_count_for(connection_store, &connection.id)
            .await
            .map_err(|e| SelectionError::ConnectionStore(e.to_string()))? as usize;

    Ok(ProviderConnectionSummaryDto {
        id: connection.id.as_str().to_string(),
        provider_kind: connection.provider_kind.as_str().to_string(),
        display_name: connection.display_name.clone(),
        endpoint: connection.endpoint.as_str().to_string(),
        tls_policy: format!("{:?}", connection.tls_policy).to_lowercase(),
        scope: scope_label(&connection.scope),
        state: connection.state.storage_key().to_string(),
        revision: connection.revision,
        model_count,
        catalog_revision: health.as_ref().and_then(|h| h.4.clone()),
        health: health.map(
            |(status, reason_code, checked_at, duration_ms, _, credential_status)| {
                codegg_protocol::provider::ConnectionHealthDto {
                    status,
                    reason_code,
                    checked_at,
                    duration_ms: duration_ms as u64,
                    credential_status,
                }
            },
        ),
        credential_hint: None,
    })
}

fn scope_label(scope: &ProviderScope) -> String {
    match scope {
        ProviderScope::Personal { .. } => "personal".to_string(),
        ProviderScope::Project { .. } => "project".to_string(),
        ProviderScope::Deployment { .. } => "deployment".to_string(),
    }
}

/// List redacted connections available in the session's scope.
pub async fn list_selection(
    session_store: &SessionStore,
    connection_store: &ProviderConnectionStore,
    session_id: &str,
) -> Result<Vec<ProviderConnectionSummaryDto>, SelectionError> {
    let session = session_store
        .get(session_id)
        .await
        .map_err(|e| SelectionError::SessionStore(e.to_string()))?
        .ok_or_else(|| SelectionError::SessionNotFound(session_id.to_string()))?;
    let connections = connection_store
        .list()
        .await
        .map_err(|e| SelectionError::ConnectionStore(e.to_string()))?;
    let mut out = Vec::with_capacity(connections.len());
    for connection in &connections {
        let in_scope = match &connection.scope {
            ProviderScope::Personal { .. } => true,
            ProviderScope::Project { project_id } => project_id.as_str() == session.project_id,
            ProviderScope::Deployment { .. } => false,
        };
        if !in_scope {
            continue;
        }
        out.push(summary_dto_for(connection, connection_store).await?);
    }
    Ok(out)
}

/// List the bounded model catalog and its current revision for stale-update checks.
pub async fn list_selection_models(
    session_store: &SessionStore,
    connection_store: &ProviderConnectionStore,
    session_id: &str,
    connection_id: &ProviderConnectionId,
) -> Result<
    (
        Option<String>,
        Vec<codegg_protocol::provider::ProviderModelDto>,
    ),
    SelectionError,
> {
    let _ = session_store
        .get(session_id)
        .await
        .map_err(|e| SelectionError::SessionStore(e.to_string()))?
        .ok_or_else(|| SelectionError::SessionNotFound(session_id.to_string()))?;
    let revision: u64 = connection_store
        .get(connection_id)
        .await
        .map_err(|e| SelectionError::ConnectionStore(e.to_string()))?
        .map(|c| c.revision)
        .ok_or_else(|| SelectionError::ConnectionStore("connection missing".to_string()))?;
    let catalog_revision = catalog_revision_for(connection_store, connection_id, revision).await?;
    let rows = list_models(connection_store, connection_id).await?;
    let provider_kind = connection_store
        .get(connection_id)
        .await
        .map_err(|e| SelectionError::ConnectionStore(e.to_string()))?
        .map(|connection| connection.provider_kind);
    let config = super::load_config_or_default();
    let models = rows
        .into_iter()
        .map(|(id, name, context, max, tools, vision)| {
            let reasoning_capability = provider_kind
                .as_ref()
                .map(|provider_kind| reasoning_capability_dto(&config, provider_kind, &id));
            codegg_protocol::provider::ProviderModelDto {
                id,
                name,
                context_window: context,
                max_output_tokens: max,
                supports_tools: tools,
                supports_vision: vision,
                reasoning_capability,
            }
        })
        .collect();
    Ok((catalog_revision, models))
}

pub async fn update_selection(
    session_store: &SessionStore,
    connection_store: &ProviderConnectionStore,
    session_id: &str,
    connection_id: &ProviderConnectionId,
    model_id: &str,
    expected_connection_revision: Option<u64>,
    expected_catalog_revision: Option<String>,
) -> Result<SelectionUpdateOutcome, SelectionError> {
    let session = session_store
        .get(session_id)
        .await
        .map_err(|e| SelectionError::SessionStore(e.to_string()))?
        .ok_or_else(|| SelectionError::SessionNotFound(session_id.to_string()))?;

    let connection = connection_store
        .get(connection_id)
        .await
        .map_err(|e| SelectionError::ConnectionStore(e.to_string()))?
        .ok_or_else(|| SelectionError::ConnectionStore("connection missing".to_string()))?;

    if connection.state != ProviderConnectionState::Active {
        return Ok(SelectionUpdateOutcome::ConnectionNotSelectable {
            connection_id: connection_id.as_str().to_string(),
            state: connection.state.storage_key().to_string(),
        });
    }

    if let Some(expected) = expected_connection_revision {
        if connection.revision != expected {
            return Ok(SelectionUpdateOutcome::StaleRevision {
                current_connection_id: connection_id.as_str().to_string(),
                current_connection_name: connection.display_name.clone(),
                current_revision: connection.revision,
                current_selected_model_id: session.selected_model_id.clone(),
            });
        }
    }

    let models = list_models(connection_store, connection_id).await?;
    let Some(model_row) = models.into_iter().find(|m| m.0 == model_id) else {
        return Ok(SelectionUpdateOutcome::UnknownModel {
            connection_id: connection_id.as_str().to_string(),
            model_id: model_id.to_string(),
        });
    };

    let catalog_revision =
        catalog_revision_for(connection_store, connection_id, connection.revision).await?;

    if let Some(expected) = expected_catalog_revision.as_deref() {
        if catalog_revision.as_deref() != Some(expected) {
            return Ok(SelectionUpdateOutcome::StaleCatalog {
                current_revision: connection.revision,
                current_catalog_revision: catalog_revision,
                current_selected_model_id: session.selected_model_id.clone(),
            });
        }
    }

    let catalog_revision_str = catalog_revision.clone().unwrap_or_else(|| "0".to_string());

    let update = UpdateSession {
        provider_connection_id: Some(Some(connection_id.as_str().to_string())),
        provider_connection_revision: Some(Some(connection.revision)),
        model_catalog_revision: Some(Some(catalog_revision_str.clone())),
        selected_model_id: Some(Some(model_id.to_string())),
        ..UpdateSession::default()
    };
    session_store
        .update(&session.id, update)
        .await
        .map_err(|e| SelectionError::SessionStore(e.to_string()))?;
    if let Some(previous_connection_id) = session.provider_connection_id.as_deref() {
        if previous_connection_id != connection_id.as_str() {
            if let Ok(previous_connection_id) = ProviderConnectionId::parse(previous_connection_id)
            {
                let _ = connection_store
                    .remove_reference(
                        &previous_connection_id,
                        ProviderConnectionReferenceKind::SelectedSession,
                        session.id.as_str(),
                    )
                    .await;
            }
        }
    }
    let _ = connection_store
        .add_reference(
            connection_id,
            ProviderConnectionReferenceKind::SelectedSession,
            session.id.as_str(),
        )
        .await;

    let summary = summary_dto_for(&connection, connection_store).await?;
    let reasoning_capability = reasoning_capability_dto(
        &super::load_config_or_default(),
        &connection.provider_kind,
        &model_row.0,
    );
    let selected_model = SelectedModelDto {
        connection_id: connection_id.as_str().to_string(),
        model_id: model_row.0.clone(),
        model_name: model_row.1.clone(),
        context_window: model_row.2,
        max_output_tokens: model_row.3,
        supports_tools: model_row.4,
        supports_vision: model_row.5,
        catalog_revision: catalog_revision_str.clone(),
        reasoning_capability: Some(reasoning_capability),
    };
    Ok(SelectionUpdateOutcome::Updated(
        SessionSelectionDto::Selected {
            connection: Box::new(summary),
            model: Box::new(selected_model),
            connection_revision: connection.revision,
            catalog_revision: catalog_revision_str,
        },
    ))
}

async fn update_config_selection(
    session_store: &SessionStore,
    connection_store: &ProviderConnectionStore,
    session_id: &str,
    provider_kind: &str,
    model_id: &str,
) -> Result<SelectionUpdateOutcome, SelectionError> {
    let session = session_store
        .get(session_id)
        .await
        .map_err(|e| SelectionError::SessionStore(e.to_string()))?
        .ok_or_else(|| SelectionError::SessionNotFound(session_id.to_string()))?;
    let model = canonical_runtime_model(provider_kind, model_id);
    let result = sqlx::query(
        "UPDATE session SET model = ?, provider_connection_id = NULL, provider_connection_revision = NULL, model_catalog_revision = NULL, selected_model_id = ?, time_updated = ? WHERE id = ? AND provider_connection_id IS ? AND provider_connection_revision IS ? AND model_catalog_revision IS ? AND selected_model_id IS ? AND model IS ?",
    )
    .bind(&model)
    .bind(model_id)
    .bind(chrono::Utc::now().timestamp_millis())
    .bind(session_id)
    .bind(session.provider_connection_id.as_deref())
    .bind(session.provider_connection_revision.map(|revision| revision as i64))
    .bind(session.model_catalog_revision.as_deref())
    .bind(session.selected_model_id.as_deref())
    .bind(session.model.as_deref())
    .execute(&session_store.pool())
    .await
    .map_err(|e| SelectionError::SessionStore(e.to_string()))?;
    if result.rows_affected() == 0 {
        return Ok(SelectionUpdateOutcome::StaleSessionSelection);
    }
    if let Some(previous_connection_id) = session.provider_connection_id.as_deref() {
        if let Ok(previous_connection_id) = ProviderConnectionId::parse(previous_connection_id) {
            let _ = connection_store
                .remove_reference(
                    &previous_connection_id,
                    ProviderConnectionReferenceKind::SelectedSession,
                    session.id.as_str(),
                )
                .await;
        }
    }
    Ok(SelectionUpdateOutcome::Updated(
        SessionSelectionDto::LegacyUnresolved {
            legacy_provider: provider_kind.to_string(),
            legacy_model: Some(model_id.to_string()),
            reason: "Config-backed provider selected without a stored connection.".to_string(),
        },
    ))
}

#[derive(Clone)]
pub struct SelectionService {
    pub session_store: Arc<SessionStore>,
    pub connection_store: Arc<ProviderConnectionStore>,
    pub eggpool: Option<Arc<EggpoolProvisioner>>,
}

impl SelectionService {
    pub fn new(
        session_store: Arc<SessionStore>,
        connection_store: Arc<ProviderConnectionStore>,
        eggpool: Option<Arc<EggpoolProvisioner>>,
    ) -> Self {
        Self {
            session_store,
            connection_store,
            eggpool,
        }
    }

    pub async fn get(&self, session_id: &str) -> Result<SessionSelectionDto, SelectionError> {
        get_selection(
            self.session_store.as_ref(),
            self.connection_store.as_ref(),
            session_id,
        )
        .await
    }

    pub async fn list(
        &self,
        session_id: &str,
    ) -> Result<Vec<ProviderConnectionSummaryDto>, SelectionError> {
        list_selection(
            self.session_store.as_ref(),
            self.connection_store.as_ref(),
            session_id,
        )
        .await
    }

    pub async fn models(
        &self,
        session_id: &str,
        connection_id: &ProviderConnectionId,
    ) -> Result<
        (
            Option<String>,
            Vec<codegg_protocol::provider::ProviderModelDto>,
        ),
        SelectionError,
    > {
        list_selection_models(
            self.session_store.as_ref(),
            self.connection_store.as_ref(),
            session_id,
            connection_id,
        )
        .await
    }

    pub async fn update(
        &self,
        session_id: &str,
        connection_id: &ProviderConnectionId,
        model_id: &str,
        expected_connection_revision: Option<u64>,
        expected_catalog_revision: Option<String>,
    ) -> Result<SelectionUpdateOutcome, SelectionError> {
        update_selection(
            self.session_store.as_ref(),
            self.connection_store.as_ref(),
            session_id,
            connection_id,
            model_id,
            expected_connection_revision,
            expected_catalog_revision,
        )
        .await
    }

    pub async fn update_config(
        &self,
        session_id: &str,
        provider_kind: &str,
        model_id: &str,
    ) -> Result<SelectionUpdateOutcome, SelectionError> {
        update_config_selection(
            self.session_store.as_ref(),
            self.connection_store.as_ref(),
            session_id,
            provider_kind,
            model_id,
        )
        .await
    }

    /// Reject stale or unknown durable models before provider dispatch.
    pub async fn classify_model(
        &self,
        session_id: &str,
    ) -> Result<DurableModelSelection, SelectionError> {
        classify_durable_model_selection(
            self.session_store.as_ref(),
            self.connection_store.as_ref(),
            session_id,
        )
        .await
    }
}

fn config_selection_identity(session: &Session) -> Option<(String, String)> {
    if session
        .provider_connection_id
        .as_deref()
        .is_some_and(|value| !value.trim().is_empty())
        || session.provider_connection_revision.is_some()
        || session.model_catalog_revision.is_some()
    {
        return None;
    }
    let model_id = session.selected_model_id.as_deref()?.trim().to_string();
    if model_id.is_empty() {
        return None;
    }
    let model = session.model.as_deref()?.trim();
    let (_, persisted_model_id) = model.split_once('/')?;
    if persisted_model_id.trim() != model_id {
        return None;
    }
    let provider_kind = runtime_model_provider_segment(model).trim();
    (!provider_kind.is_empty()).then(|| (provider_kind.to_string(), model_id))
}

/// Explicit durable selections take precedence over the last-used preference.
pub fn has_explicit_selection(session: &Session) -> bool {
    session
        .provider_connection_id
        .as_deref()
        .is_some_and(|value| !value.trim().is_empty())
        && session
            .selected_model_id
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty())
        || config_selection_identity(session).is_some()
}

/// Runtime cache projection of durable `provider_kind/model_id` selection.
pub fn canonical_runtime_model(provider_kind: &str, model_id: &str) -> String {
    format!("{provider_kind}/{model_id}")
}

/// Return no cache value for unresolved states; never invent a model.
pub fn durable_selected_runtime_model(
    selection: &codegg_protocol::provider::SessionSelectionDto,
) -> Option<String> {
    match selection {
        codegg_protocol::provider::SessionSelectionDto::Selected {
            connection, model, ..
        } => Some(canonical_runtime_model(
            &connection.provider_kind,
            &model.model_id,
        )),
        codegg_protocol::provider::SessionSelectionDto::LegacyUnresolved {
            legacy_provider,
            legacy_model: Some(model_id),
            reason,
        } if reason == CONFIG_BACKED_SELECTION_REASON => {
            Some(canonical_runtime_model(legacy_provider, model_id))
        }
        _ => None,
    }
}

/// Legacy resolution refusal; no variant selects a different credentialed endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelSelectResolveError {
    EmptyModel,
    /// `KIND:/MODEL` — a colon was written with no name after it.
    EmptyConnectionName {
        provider_kind: String,
    },
    ModelRequired {
        provider_kind: String,
    },
    UnknownProvider {
        provider_kind: String,
    },
    /// `KIND:NAME/MODEL` where no row of KIND carries that name.
    UnknownConnectionName {
        provider_kind: String,
        name: String,
        /// The names of KIND that do exist, sorted. Empty when the kind itself
        /// has no rows, because then the provider is the missing piece.
        available: Vec<String>,
    },
    AmbiguousProvider {
        provider_kind: String,
        count: usize,
    },
    /// `KIND:NAME/MODEL` where two active rows carry one name. Provisioning
    /// refuses this, so it can only be legacy data — and it still never picks.
    NameNotUnique {
        provider_kind: String,
        name: String,
        count: usize,
    },
    ConnectionNotSelectable {
        connection_id: String,
        /// The connection's own name, empty when the address carried none. The
        /// refusal names it because a UUID is not something a user selected.
        name: String,
        state: String,
    },
    Store(String),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelSelectTarget {
    Connection {
        connection_id: ProviderConnectionId,
        model_id: String,
    },
    Config {
        provider_kind: String,
        model_id: String,
    },
}

impl ModelSelectTarget {
    pub fn model_id(&self) -> &str {
        match self {
            Self::Connection { model_id, .. } | Self::Config { model_id, .. } => model_id,
        }
    }

    pub fn connection_id(&self) -> Option<&ProviderConnectionId> {
        match self {
            Self::Connection { connection_id, .. } => Some(connection_id),
            Self::Config { .. } => None,
        }
    }
}

impl ModelSelectResolveError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::EmptyModel => "model_not_specified",
            Self::EmptyConnectionName { .. } => "connection_name_required",
            Self::ModelRequired { .. } => "model_required",
            Self::UnknownProvider { .. } => "unknown_provider",
            Self::UnknownConnectionName { .. } => "unknown_connection_name",
            Self::AmbiguousProvider { .. } => "ambiguous_provider",
            Self::NameNotUnique { .. } => "ambiguous_connection_name",
            Self::ConnectionNotSelectable { .. } => "connection_not_selectable",
            Self::Store(_) => "connection_store_error",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::EmptyModel => "Model must be specified as 'provider/model'.".to_string(),
            Self::EmptyConnectionName { provider_kind } => format!(
                "Connection name is empty: write '{provider_kind}:name/model' or '{provider_kind}/model'."
            ),
            Self::ModelRequired { provider_kind } => format!(
                "Model is required: '{provider_kind}' names a provider but no model. Use 'provider/model' or 'provider:name/model'."
            ),
            Self::UnknownProvider { provider_kind } => format!(
                "Provider '{provider_kind}' is neither registered from configuration nor available through an active connection. Configure it or open /connect."
            ),
            Self::UnknownConnectionName {
                provider_kind,
                name,
                available,
            } => {
                if available.is_empty() {
                    format!(
                        "Provider '{provider_kind}' has no connection named '{name}' and no connection at all. Open /connect to add one."
                    )
                } else {
                    format!(
                        "Provider '{provider_kind}' has no connection named '{name}'. Named connections: {}.",
                        available.join(", ")
                    )
                }
            }
            Self::AmbiguousProvider {
                provider_kind,
                count,
            } => format!(
                "Multiple connections match provider '{provider_kind}' ({count}). Name one: 'provider:name/model', or choose one in /connections."
            ),
            Self::NameNotUnique {
                provider_kind,
                name,
                count,
            } => format!(
                "Provider '{provider_kind}' has {count} active connections named '{name}'. Rename one in /connections before selecting it by name."
            ),
            Self::ConnectionNotSelectable {
                connection_id,
                name,
                state,
            } => {
                if name.is_empty() {
                    format!(
                        "Connection '{connection_id}' is in state '{state}' and cannot be selected."
                    )
                } else {
                    format!(
                        "Connection '{name}' ('{connection_id}') is in state '{state}' and cannot be selected."
                    )
                }
            }
            Self::Store(detail) => format!("connection store error: {detail}"),
        }
    }
}

/// Resolve a model string without substituting a connection when one is named.
fn config_backed_provider_id(
    config: &crate::config::schema::Config,
    provider_kind: &str,
) -> Option<String> {
    let definition = crate::provider::provider_setup_catalog()
        .iter()
        .find(|definition| definition.id.eq_ignore_ascii_case(provider_kind))?;
    let mut registry = crate::provider::ProviderRegistry::new();
    crate::provider::register_builtin_with_config_connections(&mut registry, config, &[], None);
    registry.get(definition.id)?;
    Some(definition.id.to_string())
}

fn config_backed_target(
    config: &crate::config::schema::Config,
    provider_kind: &str,
    model: &str,
) -> Result<Option<ModelSelectTarget>, ModelSelectResolveError> {
    let Some(provider_kind) = config_backed_provider_id(config, provider_kind) else {
        return Ok(None);
    };
    let Some((_, model_id)) = model.split_once('/') else {
        return Err(ModelSelectResolveError::ModelRequired { provider_kind });
    };
    let model_id = model_id.trim();
    if model_id.is_empty() {
        return Err(ModelSelectResolveError::ModelRequired { provider_kind });
    }
    Ok(Some(ModelSelectTarget::Config {
        provider_kind,
        model_id: model_id.to_string(),
    }))
}

/// Qualified addresses require the named connection; only legacy forms allow config fallback.
async fn target_from_resolution(
    resolution: QualifiedResolution,
    address: &ModelAddress,
    raw: &str,
    config: &crate::config::schema::Config,
) -> Result<ModelSelectTarget, ModelSelectResolveError> {
    match resolution {
        QualifiedResolution::Unset => Err(ModelSelectResolveError::EmptyModel),
        QualifiedResolution::Resolved {
            connection_id,
            model,
            ..
        } => {
            let model_id = model.trim().to_string();
            if model_id.is_empty() {
                return Err(ModelSelectResolveError::ModelRequired {
                    provider_kind: address.provider_key().to_string(),
                });
            }
            let connection_id = ProviderConnectionId::parse(&connection_id)
                .map_err(|_| ModelSelectResolveError::Store("invalid connection id".to_string()))?;
            Ok(ModelSelectTarget::Connection {
                connection_id,
                model_id,
            })
        }
        QualifiedResolution::Ambiguous {
            provider_kind,
            count,
        } => Err(ModelSelectResolveError::AmbiguousProvider {
            provider_kind,
            count,
        }),
        QualifiedResolution::UnknownProvider { provider_kind } => {
            if let Some(name) = address.connection_name() {
                return Err(ModelSelectResolveError::UnknownConnectionName {
                    provider_kind,
                    name: name.to_string(),
                    available: Vec::new(),
                });
            }
            config_backed_target(config, &provider_kind, raw)?
                .ok_or(ModelSelectResolveError::UnknownProvider { provider_kind })
        }
        QualifiedResolution::UnknownConnectionName {
            provider_kind,
            name,
            available,
        } => Err(ModelSelectResolveError::UnknownConnectionName {
            provider_kind,
            name,
            available,
        }),
        QualifiedResolution::NotSelectable {
            connection_id,
            name,
            state,
            ..
        } => Err(ModelSelectResolveError::ConnectionNotSelectable {
            connection_id,
            name,
            state: state.storage_key().to_string(),
        }),
        QualifiedResolution::NameNotUnique {
            provider_kind,
            name,
            count,
        } => Err(ModelSelectResolveError::NameNotUnique {
            provider_kind,
            name,
            count,
        }),
    }
}

fn qualified_model_error(error: QualifiedModelError) -> ModelSelectResolveError {
    match error {
        QualifiedModelError::EmptyModel | QualifiedModelError::EmptyProvider => {
            ModelSelectResolveError::EmptyModel
        }
        QualifiedModelError::EmptyConnectionName { provider_kind } => {
            ModelSelectResolveError::EmptyConnectionName { provider_kind }
        }
        QualifiedModelError::ModelRequired { provider_key } => {
            ModelSelectResolveError::ModelRequired {
                provider_kind: provider_key,
            }
        }
        QualifiedModelError::Store(detail) => ModelSelectResolveError::Store(detail),
    }
}

pub async fn resolve_model_select_target(
    connection_store: &ProviderConnectionStore,
    model: &str,
    config: &crate::config::schema::Config,
) -> Result<ModelSelectTarget, ModelSelectResolveError> {
    let address = ModelAddress::parse(model).map_err(qualified_model_error)?;
    let resolution = qualified_model::resolve_qualified_model(connection_store, model)
        .await
        .map_err(qualified_model_error)?;
    target_from_resolution(resolution, &address, model, config).await
}

/// Convert a durable provider storage key to the registry id used by legacy resolution.
const PROVIDER_KIND_OTHER_PREFIX: &str = "other:";

/// Extract the registry provider id only when no durable connection supplies authority.
pub fn runtime_model_provider_segment(model: &str) -> &str {
    let segment = match model.trim().split_once('/') {
        Some((provider, _)) => provider,
        None => model.trim(),
    };
    segment
        .strip_prefix(PROVIDER_KIND_OTHER_PREFIX)
        .unwrap_or(segment)
}

pub fn runtime_provider_key(model: &str) -> &str {
    qualified_model::provider_segment(model)
}

/// A pin names only its own provider kind, avoiding collisions with other connections.
pub fn pinned_registration_key(
    locators: &[(String, crate::provider::TurnCredentialLocator)],
    provider_kind: &str,
    display_name: &str,
) -> String {
    let bare = locators.iter().any(|(key, _)| key == provider_kind);
    let named_prefix = format!("{provider_kind}:");
    let speaks_by_name = locators
        .iter()
        .any(|(key, _)| key.starts_with(&named_prefix));
    if !display_name.is_empty() && speaks_by_name && !bare {
        return qualified_model::qualify(provider_kind, display_name);
    }
    provider_kind.to_string()
}

/// Resolve the grammar's provider key against the registry; never guess a fallback key.
pub async fn pool_resolved_provider_key(pool: &sqlx::SqlitePool, model: &str) -> String {
    let store = codegg_core::provider_connections::ProviderConnectionStore::new(pool.clone());
    resolve_turn_provider(&store, model)
        .await
        .unwrap_or_else(|_| runtime_provider_key(model).to_string())
}

/// Read the user-scoped provider catalog without taking a write lock against the daemon.
pub async fn user_resolved_provider_key(model: &str) -> String {
    let db_path = codegg_core::storage::DaemonPaths::default().catalog_db_path();
    if !db_path.exists() {
        return runtime_provider_key(model).to_string();
    }
    let url = format!("sqlite:file:{}?mode=ro", db_path.display());
    let Ok(pool) = sqlx::SqlitePool::connect(&url).await else {
        return runtime_provider_key(model).to_string();
    };
    let key = pool_resolved_provider_key(&pool, model).await;
    pool.close().await;
    key
}

/// Resolve a grammar-owned registry key; an ambiguous or missing provider is never substituted.
pub async fn resolve_turn_provider(
    connection_store: &ProviderConnectionStore,
    model: &str,
) -> Result<String, ModelSelectResolveError> {
    let address = ModelAddress::parse(model).map_err(qualified_model_error)?;
    let resolution = qualified_model::resolve_qualified_model(connection_store, model)
        .await
        .map_err(qualified_model_error)?;
    let config = super::load_config_or_default();
    match target_from_resolution(resolution, &address, model, &config).await? {
        ModelSelectTarget::Config { provider_kind, .. } => Ok(provider_kind),
        ModelSelectTarget::Connection { connection_id, .. } => {
            let connections = connection_store
                .list()
                .await
                .map_err(|error| ModelSelectResolveError::Store(error.to_string()))?;
            let connection = connections
                .iter()
                .find(|connection| connection.id == connection_id)
                .ok_or_else(|| {
                    ModelSelectResolveError::Store(format!(
                        "resolved connection {} is no longer present",
                        connection_id.as_str()
                    ))
                })?;
            let kind = connection.provider_kind.as_str();
            let active_siblings = connections
                .iter()
                .filter(|sibling| {
                    sibling.provider_kind.as_str() == kind
                        && sibling.state == ProviderConnectionState::Active
                })
                .count();
            Ok(qualified_model::registration_key(
                kind,
                &connection.display_name,
                active_siblings,
            ))
        }
    }
}

/// Select one active credential binding for an unpinned provider; ambiguity stays a refusal.
pub async fn unbound_turn_credential_locator(
    connection_store: &ProviderConnectionStore,
    provider_name: &str,
) -> Option<crate::provider::TurnCredentialLocator> {
    connection_credential_locators(connection_store)
        .await
        .into_iter()
        .find(|(provider, _)| provider == provider_name)
        .map(|(_, locator)| locator)
}

/// Active, uniquely bound credentials are the only provider-registration authority.
pub fn connection_route(connection: &ProviderConnection) -> crate::provider::TurnConnectionRoute {
    crate::provider::TurnConnectionRoute {
        provider_id: connection.provider_kind.as_str().to_string(),
        display_name: connection.display_name.clone(),
        base_url: Some(connection.endpoint.as_str().to_string()),
    }
}

pub fn connection_credential_locator(
    connection: &ProviderConnection,
) -> Option<crate::provider::TurnCredentialLocator> {
    let binding = connection.secret_binding.as_ref()?;
    Some(crate::provider::TurnCredentialLocator {
        provider_ref: binding.provider_ref.clone(),
        account_ref: binding.account_ref.clone(),
        connection: Some(connection_route(connection)),
    })
}

pub async fn connection_credential_locators(
    connection_store: &ProviderConnectionStore,
) -> Vec<(String, crate::provider::TurnCredentialLocator)> {
    let Ok(connections) = connection_store.list().await else {
        return Vec::new();
    };
    let active = connections
        .into_iter()
        .filter(|connection| {
            connection.state == ProviderConnectionState::Active
                && connection.secret_binding.is_some()
        })
        .collect::<Vec<ProviderConnection>>();
    let mut locators = Vec::with_capacity(active.len());
    for connection in &active {
        let Some(binding) = connection.secret_binding.as_ref() else {
            continue;
        };
        let kind = connection.provider_kind.as_str().to_string();
        // A binding for another provider kind cannot choose this kind's registry key.
        let active_siblings = if binding.provider_ref == kind {
            active
                .iter()
                .filter(|sibling| {
                    sibling.provider_kind.as_str() == kind
                        && sibling
                            .secret_binding
                            .as_ref()
                            .is_some_and(|binding| binding.provider_ref == kind)
                })
                .count()
        } else {
            1
        };
        locators.push((
            qualified_model::registration_key(&kind, &connection.display_name, active_siblings),
            crate::provider::TurnCredentialLocator {
                provider_ref: binding.provider_ref.clone(),
                account_ref: binding.account_ref.clone(),
                connection: Some(connection_route(connection)),
            },
        ));
    }
    locators
}

/// Reuse the caller's pool for connection locators instead of opening another database handle.
pub async fn pool_connection_credential_locators(
    pool: &sqlx::SqlitePool,
) -> Vec<(String, crate::provider::TurnCredentialLocator)> {
    let store = codegg_core::provider_connections::ProviderConnectionStore::new(pool.clone());
    connection_credential_locators(&store).await
}

/// Delegated children inherit the originating session's pinned credential; failures use the bounded fallback.
pub async fn session_connection_credential_locator(
    pool: &sqlx::SqlitePool,
    parent_session_id: &str,
) -> Option<crate::provider::TurnCredentialLocator> {
    if parent_session_id.is_empty() {
        return None;
    }
    let session_store = codegg_core::session::SessionStore::new(pool.clone());
    let session = match session_store.get(parent_session_id).await {
        Ok(Some(session)) => session,
        Ok(None) => return None,
        Err(error) => {
            tracing::debug!(
                target: "codegg::core::session_selection",
                error = %error,
                %parent_session_id,
                "originating session unreadable; the delegated run resolves its credential without connection authority"
            );
            return None;
        }
    };
    let connection_id = session.provider_connection_id.as_deref()?;
    let connection_id = match codegg_core::identity::ProviderConnectionId::parse(connection_id) {
        Ok(id) => id,
        Err(_) => return None,
    };
    let connection_store =
        codegg_core::provider_connections::ProviderConnectionStore::new(pool.clone());
    match connection_store.get(&connection_id).await {
        Ok(Some(connection)) => connection_credential_locator(&connection),
        Ok(None) => None,
        Err(error) => {
            tracing::debug!(
                target: "codegg::core::session_selection",
                error = %error,
                %connection_id,
                "originating session's provider connection binding unreadable; the delegated run resolves its credential without connection authority"
            );
            None
        }
    }
}

/// Process-wide reads use the user-scoped catalog read-only; failures preserve fallback resolution.
pub async fn user_connection_credential_locators(
) -> Vec<(String, crate::provider::TurnCredentialLocator)> {
    let db_path = codegg_core::storage::DaemonPaths::default().catalog_db_path();
    if !db_path.exists() {
        return Vec::new();
    }
    let url = format!("sqlite:file:{}?mode=ro", db_path.display());
    let Ok(pool) = sqlx::SqlitePool::connect(&url).await else {
        return Vec::new();
    };
    let store = codegg_core::provider_connections::ProviderConnectionStore::new(pool.clone());
    let locators = connection_credential_locators(&store).await;
    pool.close().await;
    locators
}

/// Turn admission distinguishes an unknown pinned model from a missing connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DurableModelSelection {
    /// The session carries no durable connection/model selection. The
    /// client-supplied model string is the only identity available.
    Unselected,
    /// The session explicitly selected a config-registered provider/model
    /// without inventing a provider-connection identity.
    Config {
        provider_kind: String,
        model_id: String,
    },
    /// The connection is active at the revision the selection pinned and
    /// the selected model is present in its bounded catalog.
    Live {
        connection_id: String,
        model_id: String,
    },
    /// The selected connection row is gone. No claim is made about the
    /// model: there is no catalog left to check it against.
    ConnectionMissing { connection_id: String },
    /// The connection exists but is not selectable (disabled, credential
    /// missing, tombstoned, …).
    ConnectionNotSelectable {
        connection_id: String,
        state: String,
    },
    /// The connection revision moved past the revision the selection
    /// pinned, so this read cannot speak for the catalog the selection was
    /// written against.
    RevisionMoved {
        connection_id: String,
        current_revision: u64,
    },
    /// The connection is live and the persisted model is not in its
    /// bounded catalog. Surfaces as the existing `unknown_model` wire
    /// error; never replaced by a different model.
    UnknownModel {
        connection_id: String,
        model_id: String,
    },
}

/// Classify durable selection without mutating or substituting a model.
pub async fn classify_durable_model_selection(
    session_store: &SessionStore,
    connection_store: &ProviderConnectionStore,
    session_id: &str,
) -> Result<DurableModelSelection, SelectionError> {
    let session = session_store
        .get(session_id)
        .await
        .map_err(|e| SelectionError::SessionStore(e.to_string()))?
        .ok_or_else(|| SelectionError::SessionNotFound(session_id.to_string()))?;

    if let Some((provider_kind, model_id)) = config_selection_identity(&session) {
        return Ok(DurableModelSelection::Config {
            provider_kind,
            model_id,
        });
    }

    let persisted = |value: Option<&String>| -> Option<String> {
        value
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    let (Some(connection_id), Some(model_id)) = (
        persisted(session.provider_connection_id.as_ref()),
        persisted(session.selected_model_id.as_ref()),
    ) else {
        return Ok(DurableModelSelection::Unselected);
    };
    let connection_id = ProviderConnectionId::parse(&connection_id)
        .map_err(|_| SelectionError::InvalidConnectionId(connection_id.clone()))?;
    let connection = match connection_store
        .get(&connection_id)
        .await
        .map_err(|e| SelectionError::ConnectionStore(e.to_string()))?
    {
        Some(connection) => connection,
        None => {
            return Ok(DurableModelSelection::ConnectionMissing {
                connection_id: connection_id.as_str().to_string(),
            })
        }
    };
    if connection.state != ProviderConnectionState::Active {
        return Ok(DurableModelSelection::ConnectionNotSelectable {
            connection_id: connection_id.as_str().to_string(),
            state: connection.state.storage_key().to_string(),
        });
    }
    if session.provider_connection_revision != Some(connection.revision) {
        return Ok(DurableModelSelection::RevisionMoved {
            connection_id: connection_id.as_str().to_string(),
            current_revision: connection.revision,
        });
    }
    if !list_models(connection_store, &connection_id)
        .await?
        .iter()
        .any(|row| row.0 == model_id)
    {
        return Ok(DurableModelSelection::UnknownModel {
            connection_id: connection_id.as_str().to_string(),
            model_id,
        });
    }
    Ok(DurableModelSelection::Live {
        connection_id: connection_id.as_str().to_string(),
        model_id,
    })
}

/// Preference-store failures are distinct from session-selection failures.
#[derive(Debug, thiserror::Error)]
pub enum ApplyPreferenceError {
    #[error("selection error: {0}")]
    Selection(#[from] SelectionError),
    #[error("preference error: {0}")]
    Preference(#[from] codegg_core::approval::PreferenceError),
}

pub fn apply_preference_error_code(error: &ApplyPreferenceError) -> &'static str {
    match error {
        ApplyPreferenceError::Selection(inner) => selection_error_code(inner),
        ApplyPreferenceError::Preference(inner) => match inner {
            codegg_core::approval::PreferenceError::Validation(_) => "preference_invalid",
            codegg_core::approval::PreferenceError::Conflict { .. } => "preference_conflict",
            codegg_core::approval::PreferenceError::CeilingExceeded(_) => "preference_ceiling",
            codegg_core::approval::PreferenceError::Storage(_) => "preference_unavailable",
        },
    }
}

/// Apply the remembered connection/model only to an unselected session, with current revisions.
pub async fn apply_last_used_preference(
    session_store: &SessionStore,
    connection_store: &ProviderConnectionStore,
    preference_store: &codegg_core::approval::RuntimePreferenceStore,
    session_id: &str,
    principal_id: &str,
) -> Result<codegg_core::approval::PreferenceApplicationOutcome, ApplyPreferenceError> {
    use codegg_core::approval::PreferenceApplicationOutcome;

    let session = session_store
        .get(session_id)
        .await
        .map_err(|e| SelectionError::SessionStore(e.to_string()))?
        .ok_or_else(|| SelectionError::SessionNotFound(session_id.to_string()))?;
    if has_explicit_selection(&session) {
        return Ok(PreferenceApplicationOutcome::ExplicitSelectionPresent);
    }
    let preference = preference_store.get(principal_id).await?;
    let Some(preference) = preference else {
        return Ok(PreferenceApplicationOutcome::NoPreference);
    };
    if !preference.has_model_preference() {
        return Ok(PreferenceApplicationOutcome::NoPreference);
    }
    let connection_id_str = preference
        .last_provider_connection_id
        .clone()
        .unwrap_or_default();
    let model_id = preference.last_model_id.clone().unwrap_or_default();
    let Ok(connection_id) = ProviderConnectionId::parse(&connection_id_str) else {
        return Ok(PreferenceApplicationOutcome::UnavailableConnection {
            reason: "remembered provider connection id is invalid".to_string(),
        });
    };
    let Some(connection) = connection_store
        .get(&connection_id)
        .await
        .map_err(|e| SelectionError::ConnectionStore(e.to_string()))?
    else {
        return Ok(PreferenceApplicationOutcome::UnavailableConnection {
            reason: "remembered provider connection no longer exists".to_string(),
        });
    };
    if connection.state != ProviderConnectionState::Active {
        return Ok(PreferenceApplicationOutcome::UnavailableConnection {
            reason: format!(
                "remembered provider connection {} is {}",
                connection_id.as_str(),
                connection.state.storage_key()
            ),
        });
    }
    let models = list_models(connection_store, &connection_id).await?;
    if !models.iter().any(|m| m.0 == model_id) {
        return Ok(PreferenceApplicationOutcome::UnknownModel {
            connection_id: connection_id.as_str().to_string(),
            model_id,
        });
    }
    let catalog_revision =
        catalog_revision_for(connection_store, &connection_id, connection.revision).await?;
    match update_selection(
        session_store,
        connection_store,
        session_id,
        &connection_id,
        &model_id,
        Some(connection.revision),
        catalog_revision.clone(),
    )
    .await?
    {
        SelectionUpdateOutcome::Updated(_) => Ok(PreferenceApplicationOutcome::Applied {
            connection_id: connection_id.as_str().to_string(),
            model_id,
        }),
        SelectionUpdateOutcome::StaleRevision { .. }
        | SelectionUpdateOutcome::StaleCatalog { .. } => {
            Ok(PreferenceApplicationOutcome::StaleCatalog {
                detail: format!(
                    "connection revision {} catalog {:?} moved during apply",
                    connection.revision, catalog_revision
                ),
            })
        }
        SelectionUpdateOutcome::StaleSessionSelection => {
            Ok(PreferenceApplicationOutcome::StaleCatalog {
                detail: "session selection changed during preference application".to_string(),
            })
        }
        SelectionUpdateOutcome::ConnectionNotSelectable { state, .. } => {
            Ok(PreferenceApplicationOutcome::UnavailableConnection {
                reason: format!("connection became {state} during apply"),
            })
        }
        SelectionUpdateOutcome::UnknownModel { .. } => {
            Ok(PreferenceApplicationOutcome::UnknownModel {
                connection_id: connection_id.as_str().to_string(),
                model_id,
            })
        }
    }
}

pub fn selection_error_code(error: &SelectionError) -> &'static str {
    match error {
        SelectionError::SessionNotFound(_) => "session_not_found",
        SelectionError::ConnectionStore(_) => "connection_store_error",
        SelectionError::InvalidConnectionId(_) => "invalid_connection_id",
        SelectionError::SessionStore(_) => "session_store_error",
        SelectionError::MissingProjectContext => "missing_project_context",
    }
}

pub fn selection_error_message(error: &SelectionError) -> String {
    error.to_string()
}

/// Name the operator-selected connection in inactive-pin refusals.
pub fn pinned_connection_state_message(
    connection_id: &str,
    display_name: &str,
    state: &str,
) -> String {
    if display_name.is_empty() {
        format!("selected provider connection {connection_id} is {state}")
    } else {
        format!("selected provider connection '{display_name}' ('{connection_id}') is {state}")
    }
}

/// State that a missing connection row is absent, not broken.
pub fn pinned_connection_missing_message(connection_id: &str) -> String {
    format!("selected provider connection {connection_id} is no longer present")
}

pub fn selection_outcome_code(outcome: &SelectionUpdateOutcome) -> &'static str {
    match outcome {
        SelectionUpdateOutcome::Updated(_) => "selection_updated",
        SelectionUpdateOutcome::StaleRevision { .. } => "selection_revision_conflict",
        SelectionUpdateOutcome::StaleCatalog { .. } => "selection_catalog_stale",
        SelectionUpdateOutcome::StaleSessionSelection => "selection_revision_conflict",
        SelectionUpdateOutcome::ConnectionNotSelectable { .. } => "connection_not_selectable",
        SelectionUpdateOutcome::UnknownModel { .. } => "unknown_model",
    }
}

pub fn selection_outcome_message(outcome: &SelectionUpdateOutcome) -> String {
    match outcome {
        SelectionUpdateOutcome::Updated(_) => "Selection updated".to_string(),
        SelectionUpdateOutcome::StaleRevision {
            current_connection_id,
            current_connection_name,
            current_revision,
            current_selected_model_id,
        } => {
            let subject = if current_connection_name.is_empty() {
                format!("'{current_connection_id}'")
            } else {
                format!("'{current_connection_name}' ('{current_connection_id}')")
            };
            format!(
                "Connection {subject} is at revision {current_revision} with selected model {:?}; reload and retry.",
                current_selected_model_id
            )
        }
        SelectionUpdateOutcome::StaleCatalog {
            current_revision,
            current_catalog_revision,
            current_selected_model_id,
        } => format!(
            "Catalog for connection revision {current_revision} is at revision {:?} with selected model {:?}; reload and retry.",
            current_catalog_revision, current_selected_model_id
        ),
        SelectionUpdateOutcome::StaleSessionSelection => {
            "Session selection changed concurrently; reload and retry.".to_string()
        }
        SelectionUpdateOutcome::ConnectionNotSelectable {
            connection_id,
            state,
        } => format!(
            "Connection '{connection_id}' is in state '{state}' and cannot be selected."
        ),
        SelectionUpdateOutcome::UnknownModel {
            connection_id,
            model_id,
        } => format!(
            "Model '{model_id}' is not in the bounded catalog of connection '{connection_id}'."
        ),
    }
}

#[cfg(test)]
mod tests {

    use super::{runtime_model_provider_segment, ModelSelectResolveError};

    #[test]
    fn provider_segment_is_the_registry_id_not_the_storage_key() {
        assert_eq!(
            runtime_model_provider_segment("opencode_go/minimax-m3"),
            "opencode_go",
        );
        assert_eq!(
            runtime_model_provider_segment("other:opencode_go/minimax-m3"),
            "opencode_go",
        );
        assert_eq!(runtime_model_provider_segment("openai/gpt-4o"), "openai",);
    }

    #[test]
    fn provider_segment_never_invents_a_default() {
        assert_eq!(runtime_model_provider_segment("gpt-4o"), "gpt-4o");
        assert_eq!(runtime_model_provider_segment(""), "");
        assert_eq!(runtime_model_provider_segment("   "), "");
    }

    #[test]
    fn resolve_failures_keep_distinct_codes() {
        let cases = [
            (ModelSelectResolveError::EmptyModel, "model_not_specified"),
            (
                ModelSelectResolveError::UnknownProvider {
                    provider_kind: "nope".to_string(),
                },
                "unknown_provider",
            ),
            (
                ModelSelectResolveError::AmbiguousProvider {
                    provider_kind: "openai".to_string(),
                    count: 2,
                },
                "ambiguous_provider",
            ),
            (
                ModelSelectResolveError::ModelRequired {
                    provider_kind: "openai".to_string(),
                },
                "model_required",
            ),
            (
                ModelSelectResolveError::ConnectionNotSelectable {
                    connection_id: "conn-a".to_string(),
                    name: "work".to_string(),
                    state: "disabled".to_string(),
                },
                "connection_not_selectable",
            ),
            (
                ModelSelectResolveError::UnknownConnectionName {
                    provider_kind: "openai".to_string(),
                    name: "gone".to_string(),
                    available: vec!["work".to_string()],
                },
                "unknown_connection_name",
            ),
            (
                ModelSelectResolveError::NameNotUnique {
                    provider_kind: "openai".to_string(),
                    name: "work".to_string(),
                    count: 2,
                },
                "ambiguous_connection_name",
            ),
        ];
        let mut codes: Vec<&str> = cases.iter().map(|(error, _)| error.code()).collect();
        for (error, expected) in &cases {
            assert_eq!(error.code(), *expected, "unexpected code for {error:?}");
            assert!(
                !error.message().is_empty(),
                "every resolve failure must carry a diagnostic: {error:?}",
            );
        }
        codes.sort_unstable();
        let unique = codes.len();
        codes.dedup();
        assert_eq!(
            codes.len(),
            unique,
            "resolve failure codes must be distinct"
        );
        assert!(
            !codes.contains(&"provider_not_found"),
            "a resolver failure is never a registry-miss report",
        );
    }

    #[test]
    fn a_configured_model_string_resolves_its_own_published_ladder() {
        use codegg_protocol::provider::ReasoningCapabilityAxis;

        let config = crate::config::schema::Config::default();

        let flash =
            super::reasoning_capability_dto_for_model(&config, "opencode_go/deepseek-v4.1-flash");
        assert_eq!(flash.effort, ReasoningCapabilityAxis::Supported);
        assert_eq!(flash.accepted_effort_labels, vec!["low", "high", "max"]);

        let unestablished =
            super::reasoning_capability_dto_for_model(&config, "opencode_go/some-unpublished");
        assert_eq!(unestablished.effort, ReasoningCapabilityAxis::Unknown);
        assert!(
            unestablished.accepted_effort_labels.is_empty(),
            "a model nobody published a contract for must offer no label",
        );
    }

    #[test]
    fn an_openscale_model_publishes_its_published_ladder() {
        use codegg_protocol::provider::ReasoningCapabilityAxis;

        let config = crate::config::schema::Config::default();
        for model in [
            "openscale/deepseek/deepseek-v4.1-flash",
            "openscale:live/deepseek/deepseek-v4.1-flash",
        ] {
            let capability = super::reasoning_capability_dto_for_model(&config, model);
            assert_eq!(
                capability.effort,
                ReasoningCapabilityAxis::Supported,
                "{model}"
            );
            assert_eq!(
                capability.accepted_effort_labels,
                vec!["low", "high", "max"],
                "{model}"
            );
            assert_eq!(
                capability.disable,
                ReasoningCapabilityAxis::Supported,
                "{model}"
            );
            assert_eq!(
                capability.budget,
                ReasoningCapabilityAxis::Unknown,
                "{model}"
            );
        }
    }

    #[test]
    fn a_published_record_narrows_the_baseline_and_never_widens_it() {
        use codegg_config::schema::{ReasoningCapabilityRecord, ReasoningCapabilityStatus};
        use codegg_protocol::provider::ReasoningCapabilityAxis;

        fn published(labels: &[&str]) -> ReasoningCapabilityRecord {
            ReasoningCapabilityRecord {
                effort_status: ReasoningCapabilityStatus::Supported,
                accepted_effort_labels: Some(labels.iter().map(|l| (*l).to_string()).collect()),
                ..ReasoningCapabilityRecord::default()
            }
        }

        let config = crate::config::schema::Config::default();
        let model = "opencode_go/deepseek-v4.1-flash";

        let narrowed = super::reasoning_capability_dto_with_overlay(
            &config,
            model,
            Some(&published(&["high", "max"])),
        );
        assert_eq!(
            narrowed.accepted_effort_labels,
            vec!["high", "max"],
            "a narrower published ladder must remove the label it stopped declaring",
        );
        assert_eq!(narrowed.effort, ReasoningCapabilityAxis::Supported);

        let refused = super::reasoning_capability_dto_with_overlay(
            &config,
            model,
            Some(&published(&["xhigh"])),
        );
        assert_eq!(
            refused.accepted_effort_labels,
            vec!["low", "high", "max"],
            "a label the baseline does not declare must be refused, not added",
        );
        assert_eq!(refused.effort, ReasoningCapabilityAxis::Supported);
    }

    #[test]
    fn a_discovered_catalog_is_published_with_its_own_narrowed_ladders() {
        use codegg_config::schema::{ReasoningCapabilityRecord, ReasoningCapabilityStatus};

        fn discovered(id: &str, published: Option<&[&str]>) -> crate::provider::ModelInfo {
            crate::provider::ModelInfo {
                id: id.to_string(),
                name: id.to_string(),
                provider: "opencode_go".to_string(),
                context_window: 0,
                max_output_tokens: None,
                supports_tools: false,
                supports_vision: false,
                variants: Vec::new(),
                reasoning_capability: published.map(|labels| ReasoningCapabilityRecord {
                    effort_status: ReasoningCapabilityStatus::Supported,
                    accepted_effort_labels: Some(labels.iter().map(|l| (*l).to_string()).collect()),
                    ..ReasoningCapabilityRecord::default()
                }),
            }
        }

        let config = crate::config::schema::Config::default();
        let models = vec![
            discovered("deepseek-v4.1-flash", Some(&["high"])),
            discovered("deepseek-v4-pro", None),
        ];
        let published = super::discovered_model_capabilities(&config, &models);

        let flash = published
            .iter()
            .find(|(name, _)| name == "opencode_go/deepseek-v4.1-flash")
            .map(|(_, capability)| capability)
            .expect("the model is published");
        assert_eq!(
            flash.accepted_effort_labels,
            vec!["high"],
            "the catalog's narrower ladder must be the one offered",
        );

        let pro = published
            .iter()
            .find(|(name, _)| name == "opencode_go/deepseek-v4-pro")
            .map(|(_, capability)| capability)
            .expect("the model is published");
        assert_eq!(
            pro.accepted_effort_labels,
            vec!["high", "max"],
            "a model that published nothing keeps its compiled ladder",
        );
    }

    #[test]
    fn a_disabled_pin_is_refused_by_the_connection_name() {
        let message = super::pinned_connection_state_message(
            "05d23444-f8ca-40b6-8a4c-9990966bef8f",
            "alpha",
            "disabled",
        );
        assert!(
            message.contains("'alpha'"),
            "the sentence must name the connection: {message}"
        );
        assert!(
            message.contains("05d23444-f8ca-40b6-8a4c-9990966bef8f"),
            "the id stays as the detail: {message}"
        );
        assert!(
            message.contains("disabled"),
            "the state is what says whether it can come back: {message}"
        );
    }

    #[test]
    fn a_pin_with_no_name_is_refused_by_the_id_once() {
        let message = super::pinned_connection_state_message(
            "05d23444-f8ca-40b6-8a4c-9990966bef8f",
            "",
            "disabled",
        );
        assert_eq!(
            message,
            "selected provider connection 05d23444-f8ca-40b6-8a4c-9990966bef8f is disabled",
            "an empty name must not print the id twice"
        );
    }

    #[test]
    fn a_missing_pin_says_the_row_is_absent() {
        let message = super::pinned_connection_missing_message("conn-7");
        assert_eq!(
            message, "selected provider connection conn-7 is no longer present",
            "no row means no name to read"
        );
    }

    #[test]
    fn a_moved_revision_is_refused_by_the_connection_name() {
        let outcome = super::SelectionUpdateOutcome::StaleRevision {
            current_connection_id: "05d23444-f8ca-40b6-8a4c-9990966bef8f".to_string(),
            current_connection_name: "alpha".to_string(),
            current_revision: 3,
            current_selected_model_id: Some("gpt-4o-mini".to_string()),
        };
        let message = super::selection_outcome_message(&outcome);
        assert!(
            message.contains("'alpha'"),
            "the sentence must name the connection: {message}"
        );
        assert!(
            message.contains("05d23444-f8ca-40b6-8a4c-9990966bef8f"),
            "the id stays as the detail: {message}"
        );
        assert!(
            message.contains("revision 3"),
            "the revision the store holds is part of the answer: {message}"
        );
    }
}
