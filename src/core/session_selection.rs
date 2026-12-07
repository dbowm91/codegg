//! Daemon-owned session selection service.
//!
//! This module exposes the typed operations that the protocol uses to
//! read, list, and update a session's connection + model selection. The
//! service is owned by the daemon; the TUI and remote clients never
//! construct providers or resolve secrets — they only call into this
//! module.
//!
//! Convergence: `CoreRequest::ModelSelect` is a compatibility
//! adapter over [`update_selection`]. The runtime `selected_model`
//! cache is only a projection of the durable row, and the principal's
//! last-used preference is only a convenience default for otherwise
//! unselected sessions.
//!
//! ## Invariants
//!
//! - A session resolves only the selected connection ID and model
//!   revision; it never receives a different credentialed endpoint.
//! - Stale selection updates return a typed conflict and leave the stored
//!   selection unchanged.
//! - A missing, disabled, or credential-missing connection returns a
//!   typed diagnostic; it never chooses another connection.
//! - The TUI never constructs providers or resolves secrets.
//! - An explicit durable session selection always wins over the
//!   last-used preference; the preference never reroutes an established
//!   binding or silently falls back to another model.

use std::sync::Arc;

use codegg_core::identity::ProviderConnectionId;
use codegg_core::provider_connections::{
    ProviderConnection, ProviderConnectionReferenceKind, ProviderConnectionState,
    ProviderConnectionStore, ProviderKind, ProviderScope,
};
use codegg_core::session::{
    legacy_resolution, LegacyResolution, Session, SessionStore, UpdateSession,
};
use codegg_protocol::provider::{
    ProviderConnectionSummaryDto, ReasoningCapabilityAxis, ReasoningCapabilityDto,
    SelectedModelDto, SessionSelectionDto,
};

use crate::core::eggpool::EggpoolProvisioner;

const CONFIG_BACKED_SELECTION_REASON: &str =
    "Selected config-backed provider without a stored connection.";

/// Outcome of a session selection update.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
pub enum SelectionUpdateOutcome {
    Updated(SessionSelectionDto),
    /// The supplied `expected_connection_revision` did not match the
    /// stored value. The stored selection is unchanged.
    StaleRevision {
        current_connection_id: String,
        current_revision: u64,
        current_selected_model_id: Option<String>,
    },
    /// The supplied `expected_catalog_revision` did not match the
    /// catalog at the current revision. The stored selection is
    /// unchanged.
    StaleCatalog {
        current_revision: u64,
        current_catalog_revision: Option<String>,
        current_selected_model_id: Option<String>,
    },
    StaleSessionSelection,
    /// The targeted connection is not active (disabled, credential
    /// missing, or deleted). The stored selection is unchanged.
    ConnectionNotSelectable {
        connection_id: String,
        state: String,
    },
    /// The targeted model is not in the connection's bounded catalog.
    UnknownModel {
        connection_id: String,
        model_id: String,
    },
}

/// Errors raised by the selection service that are not the typed
/// outcomes above. These map to `CoreResponse::Error` with a stable code.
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

/// Result of resolving a session's effective selection, including the
/// bounded catalog row used.
#[derive(Debug, Clone)]
struct ResolvedSelection {
    connection: ProviderConnection,
    catalog_revision: Option<String>,
    model: SelectedModelDto,
}

/// Resolve the current selection for `session_id` against the durable
/// connection store. Returns a typed [`SessionSelectionDto`] suitable
/// for direct protocol projection.
///
/// The resolver is intentionally read-only and never mutates the session
/// or connection tables.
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

/// Resolve the selection for a session that is already in memory.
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
                // Preserve the durable selection as an explicit lifecycle
                // diagnostic. Never reinterpret it through the legacy
                // provider/model resolver, which could silently choose a
                // different credentialed endpoint.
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

    // Legacy compatibility path: resolve the stored `provider/model`
    // string against the connection catalog.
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
    // Look up the catalog at the connection's current revision.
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

/// The reasoning capability of one model, as the wire payload.
///
/// Resolved from the **effective** record: the compiled adapter baseline,
/// narrowed by the operator's override (the profile resolver applies it
/// first). Use the overlay-aware form where a catalog published a contract.
///
/// The provider segment is the connection's provider kind. An endpoint that
/// is not the vendor itself matches no adapter contract, so its capability
/// is **not established**: whether it honours `reasoning_effort` is a
/// deployment fact, not a compiled-in universal.
///
/// The payload is always produced. An **absent** payload on the wire means
/// the peer predates the capability; a present payload whose axes are all
/// `unknown` means this peer publishes capabilities and this model has none
/// established.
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

/// Resolve one model's capability, narrowed by what its own catalog published.
/// The overlay is untrusted: one that widens is rejected whole, as everywhere.
pub fn reasoning_capability_dto_with_overlay(
    config: &crate::config::schema::Config,
    model: &str,
    overlay: Option<&codegg_config::schema::ReasoningCapabilityRecord>,
) -> ReasoningCapabilityDto {
    let profile = codegg_core::model_profile::ModelProfileResolver::new(config).resolve(model);
    // A model with no published record has no established dimension. The
    // record's own default is exactly that: every axis unknown.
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

/// Every discovered model's capability, each narrowed by its own published
/// record, keyed by the `provider/model` name the picker lists.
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

/// Map one capability status onto the wire axis.
///
/// The wire axis keeps the five statuses distinct so a frontend can tell
/// "nobody published this dimension" from "the model refuses it".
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

/// Load the bounded catalog row set for a connection at its current
/// revision. Returns tuples of `(model_id, model_name, context_window,
/// max_output_tokens, supports_tools, supports_vision)`.
async fn list_models(
    connection_store: &ProviderConnectionStore,
    connection_id: &ProviderConnectionId,
) -> Result<Vec<(String, String, u64, Option<u64>, bool, bool)>, SelectionError> {
    let store = connection_store.clone();
    let id_string = connection_id.as_str().to_string();
    let pool = store.pool().clone();
    let _ = id_string;
    let _ = pool;
    // Use the existing read seam directly via the store's pool so we
    // don't have to depend on the eggpool provisioner for read paths.
    codegg_core::session::selection_catalog::list_models_for_connection(&store, connection_id)
        .await
        .map_err(|e| SelectionError::ConnectionStore(e.to_string()))
}

/// Fetch the catalog revision string for a connection revision, when
/// present. Reads the `provider_connection_health` table.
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
            // Caller should already have applied the selection via a
            // selection update. This branch surfaces as Unselected to
            // avoid implying persistence.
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

/// Build a redacted [`ProviderConnectionSummaryDto`] for a connection.
/// The summary never includes credential material.
///
/// `credential_hint` is therefore absent here: this path has no credential
/// store — decryption belongs to the provisioning service — so it reports no
/// discriminator rather than reaching for the secret. The connections list,
/// which is what the picker renders, is built by the provisioning service and
/// does carry the bounded tail.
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

/// List connections available for selection for the supplied session
/// scope. The list is always redacted; credentials never appear. Personal
/// scope returns all connections; project/deployment scope filters by
/// matching scope.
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

/// List the bounded model catalog for a connection at its current
/// revision, scoped to the session's authoritative context. The catalog
/// revision is returned so stale revisions are detected.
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
    // The capability is a property of the model *and* of the provider it is
    // served by, so it is resolved against the connection's provider kind.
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

/// Apply a session selection update with optimistic revision checks.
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

/// Adapter that exposes a typed selection service over an `Arc<CoreDaemon>`-style
/// façade. The protocol layer can call this without holding a direct
/// reference to the daemon struct.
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

    /// Classify the session's durable model selection against the live
    /// connection catalog. The turn path uses this to reject a stale model
    /// before it reaches a provider.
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

/// Durable config-provider identity: canonical `provider/model` plus an explicit model id.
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

/// `True` when the session row already carries an explicit durable
/// connection-backed or config-backed selection. Explicit selections are
/// authoritative over the last-used preference.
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

/// Canonical runtime cache form for a durable selection:
/// `provider_kind/model_id` (e.g. `openai/gpt-4o`). The runtime cache
/// is a projection of this string, never an independent source.
pub fn canonical_runtime_model(provider_kind: &str, model_id: &str) -> String {
    format!("{provider_kind}/{model_id}")
}

/// Project the runtime cache value for a durable selection DTO.
/// Returns `None` for unselected/legacy-unresolved states so callers
/// keep the prior cache instead of inventing a model.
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

/// Typed failure resolving a legacy `ModelSelect` model string
/// (`provider/model`) to an explicit connection + model pair. No
/// variant ever selects a different credentialed endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelSelectResolveError {
    EmptyModel,
    ModelRequired {
        provider_kind: String,
    },
    UnknownProvider {
        provider_kind: String,
    },
    AmbiguousProvider {
        provider_kind: String,
        count: usize,
    },
    ConnectionNotSelectable {
        connection_id: String,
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
            Self::ModelRequired { .. } => "model_required",
            Self::UnknownProvider { .. } => "unknown_provider",
            Self::AmbiguousProvider { .. } => "ambiguous_provider",
            Self::ConnectionNotSelectable { .. } => "connection_not_selectable",
            Self::Store(_) => "connection_store_error",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::EmptyModel => "Model must be specified as 'provider/model'.".to_string(),
            Self::ModelRequired { provider_kind } => format!(
                "Model is required: '{provider_kind}' names a provider but no model. Use 'provider/model'."
            ),
            Self::UnknownProvider { provider_kind } => format!(
                "Provider '{provider_kind}' is neither registered from configuration nor available through an active connection. Configure it or open /connect."
            ),
            Self::AmbiguousProvider {
                provider_kind,
                count,
            } => format!(
                "Multiple connections match provider '{provider_kind}' ({count}). Choose one explicitly via SessionSelectionUpdate."
            ),
            Self::ConnectionNotSelectable {
                connection_id,
                state,
            } => format!(
                "Connection '{connection_id}' is in state '{state}' and cannot be selected."
            ),
            Self::Store(detail) => format!("connection store error: {detail}"),
        }
    }
}

/// Resolve a `ModelSelect` model string to a connection-backed or
/// config-backed target. Connections remain authoritative when present.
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

pub async fn resolve_model_select_target(
    connection_store: &ProviderConnectionStore,
    model: &str,
    config: &crate::config::schema::Config,
) -> Result<ModelSelectTarget, ModelSelectResolveError> {
    let trimmed = model.trim();
    if trimmed.is_empty() {
        return Err(ModelSelectResolveError::EmptyModel);
    }
    let normalized = match trimmed.split_once('/') {
        Some((_, model_id)) => format!("{}/{}", runtime_model_provider_segment(trimmed), model_id),
        None => trimmed.to_string(),
    };
    let resolution =
        legacy_resolution::resolve_legacy_model_string(connection_store, Some(&normalized))
            .await
            .map_err(|e| ModelSelectResolveError::Store(e.to_string()))?;
    match resolution {
        LegacyResolution::Unset => Err(ModelSelectResolveError::EmptyModel),
        LegacyResolution::Resolved {
            connection_id,
            model_id: Some(model_id),
            ..
        } => {
            let connection_id = ProviderConnectionId::parse(&connection_id)
                .map_err(|_| ModelSelectResolveError::Store("invalid connection id".to_string()))?;
            if model_id.trim().is_empty() {
                return Err(ModelSelectResolveError::ModelRequired {
                    provider_kind: runtime_model_provider_segment(&normalized).to_string(),
                });
            }
            Ok(ModelSelectTarget::Connection {
                connection_id,
                model_id,
            })
        }
        LegacyResolution::Resolved { model_id: None, .. } => {
            Err(ModelSelectResolveError::ModelRequired {
                provider_kind: runtime_model_provider_segment(&normalized).to_string(),
            })
        }
        LegacyResolution::UnresolvedLegacyProvider { provider_kind } => {
            config_backed_target(config, &provider_kind, &normalized)?
                .ok_or(ModelSelectResolveError::UnknownProvider { provider_kind })
        }
        LegacyResolution::AmbiguousLegacyProvider {
            provider_kind,
            candidates,
        } => Err(ModelSelectResolveError::AmbiguousProvider {
            provider_kind,
            count: candidates.len(),
        }),
        LegacyResolution::DisabledLegacyConnection { connection_id, .. } => {
            Err(ModelSelectResolveError::ConnectionNotSelectable {
                connection_id,
                state: "disabled".to_string(),
            })
        }
        LegacyResolution::MissingCredentialLegacyConnection { connection_id, .. } => {
            Err(ModelSelectResolveError::ConnectionNotSelectable {
                connection_id,
                state: "credential_missing".to_string(),
            })
        }
    }
}

/// Storage-key prefix [`codegg_core::provider_connections::ProviderKind`]
/// writes for `ProviderKind::Other(id)`. A durable row keeps the exact
/// catalog implementation identity (`other:opencode_go`), while
/// [`ProviderKind::as_str`] — the registry provider id, and the value the
/// legacy resolver matches on — is the bare `opencode_go`.
const PROVIDER_KIND_OTHER_PREFIX: &str = "other:";

/// Provider implementation id for a canonical `<provider>/<model>` runtime
/// model string.
///
/// This is the *string* half of provider identity and is only correct when
/// no durable connection speaks for the session: a durable model id is
/// built by [`canonical_runtime_model`] from the connection-scoped
/// [`codegg_core::provider_connections::ProviderKind`], so the connection
/// row — not this string — is the authority. Callers holding a live durable
/// selection must resolve through [`resolve_turn_provider`] instead.
///
/// A storage-key segment (`other:opencode_go`) is normalised to the bare
/// registry id, matching [`ProviderKind::from_storage_key`] in reverse.
pub fn runtime_model_provider_segment(model: &str) -> &str {
    let segment = match model.trim().split_once('/') {
        Some((provider, _)) => provider,
        None => model.trim(),
    };
    segment
        .strip_prefix(PROVIDER_KIND_OTHER_PREFIX)
        .unwrap_or(segment)
}

/// Resolve the registry provider id for one concrete turn model.
///
/// The typed legacy resolver owns the `provider/model` grammar, so a
/// caller cannot "resolve" a provider by splitting a string: every
/// [`ModelSelectResolveError`] variant carries its own wire code
/// ([`ModelSelectResolveError::code`]) because *provider not installed*,
/// *provider name ambiguous across connections* and *no model given* are
/// three different user-facing failures. An unresolvable provider must
/// never be reported as a generic `provider_not_found`, and never silently
/// substituted with another provider.
pub async fn resolve_turn_provider(
    connection_store: &ProviderConnectionStore,
    model: &str,
) -> Result<String, ModelSelectResolveError> {
    let trimmed = model.trim();
    if trimmed.is_empty() {
        return Err(ModelSelectResolveError::EmptyModel);
    }
    let normalized = match trimmed.split_once('/') {
        Some((_, model_id)) => format!("{}/{}", runtime_model_provider_segment(trimmed), model_id),
        None => trimmed.to_string(),
    };
    let config = super::load_config_or_default();
    match resolve_model_select_target(connection_store, &normalized, &config).await? {
        ModelSelectTarget::Config { provider_kind, .. } => Ok(provider_kind),
        ModelSelectTarget::Connection { connection_id, .. } => {
            let connection = connection_store
                .get(&connection_id)
                .await
                .map_err(|error| ModelSelectResolveError::Store(error.to_string()))?
                .ok_or_else(|| {
                    ModelSelectResolveError::Store(format!(
                        "resolved connection {} is no longer present",
                        connection_id.as_str()
                    ))
                })?;
            Ok(connection.provider_kind.as_str().to_string())
        }
    }
}

/// The credential locator for a turn whose session carries **no** durable model
/// selection, resolved from the provider connections themselves.
///
/// A session is not bound to a provider connection until the user picks a model
/// in `/connections`, but that is not the same as having *no* connection
/// authority: the user connected this provider, and that connection names the
/// exact credential-store account the turn must authenticate with. Without this
/// the turn passes `None` down to the credential-store fallback, which counts
/// every usable record for the provider and refuses when more than one exists.
/// A rotated connection therefore made its own store permanently unusable: the
/// live record sat beside the orphan the rotation replaced, the count reached
/// two, and *every* turn for that provider died with `provider_credential_ambiguous`
/// while the connection carrying the working key sat `active` in the database.
///
/// The rule is deliberately narrow, and it is the same rule the credential-store
/// fallback already applies to unbound records — one usable answer, otherwise a
/// typed refusal rather than a guess:
///
/// - Only [`ProviderConnectionState::Active`] connections speak. A disabled,
///   tombstoned, error, or credential-missing row is not authority for a turn.
/// - Only connections whose [`ProviderKind::as_str`] equals the turn's registry
///   provider id, so `other:opencode_go` matches the `opencode_go` registry entry.
/// - Exactly one such connection, and it must carry a secret binding. Two active
///   connections for one provider is a genuine ambiguity and returns `None`,
///   leaving the existing refusal in place rather than picking a winner.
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

/// Every provider that has exactly one `Active` connection with a secret binding,
/// paired with the credential-store account that connection speaks for.
///
/// This is the single implementation of "a connection is the authority for its
/// own provider". [`unbound_turn_credential_locator`] reads one entry out of it
/// for a turn; the process-wide registration path feeds the whole map in so
/// `codegg exec`, `codegg models`, and the model pickers stop depending on
/// credential-store *file order* the moment a rotation leaves an orphan behind.
///
/// The exclusion rules are the turn's rules, unchanged: only `Active`
/// connections speak, and two active connections for one provider stay a
/// genuine ambiguity that yields no entry rather than a coin flip.
pub async fn connection_credential_locators(
    connection_store: &ProviderConnectionStore,
) -> Vec<(String, crate::provider::TurnCredentialLocator)> {
    let Ok(connections) = connection_store.list().await else {
        return Vec::new();
    };
    let mut by_provider: std::collections::BTreeMap<
        String,
        Vec<crate::provider::TurnCredentialLocator>,
    > = std::collections::BTreeMap::new();
    for connection in connections {
        if connection.state != ProviderConnectionState::Active {
            continue;
        }
        let Some(binding) = connection.secret_binding else {
            continue;
        };
        by_provider
            .entry(connection.provider_kind.as_str().to_string())
            .or_default()
            .push(crate::provider::TurnCredentialLocator {
                provider_ref: binding.provider_ref,
                account_ref: binding.account_ref,
            });
    }
    let mut locators = Vec::new();
    for (provider, mut candidates) in by_provider {
        if candidates.len() != 1 {
            tracing::debug!(
                target: "codegg::core::session_selection",
                provider = %provider,
                count = candidates.len(),
                "several active connections speak for this provider; its credential resolves without connection authority"
            );
            continue;
        }
        locators.push((provider, candidates.remove(0)));
    }
    locators
}

/// Read connection locators from a pool the caller already holds.
///
/// Preferred over [`user_connection_credential_locators`] whenever a pool is
/// already in hand — the daemon, and the in-process core — because it reuses
/// the existing connection instead of opening a second one against a database
/// another process is actively writing.
pub async fn pool_connection_credential_locators(
    pool: &sqlx::SqlitePool,
) -> Vec<(String, crate::provider::TurnCredentialLocator)> {
    let store = codegg_core::provider_connections::ProviderConnectionStore::new(pool.clone());
    connection_credential_locators(&store).await
}

/// The credential locator a delegated child inherits from its originating
/// session's durable provider connection.
///
/// A subagent is not a new user decision: it is the *same* turn's delegation.
/// The parent turn already resolved its credential through this exact chain
/// (`session.provider_connection_id` → connection → `secret_binding`,
/// `daemon_turns.rs`), so the child must resolve the same row or it silently
/// falls back to the ambient registry — where a provider with several stored
/// accounts is permanently ambiguous and the turn dies at
/// `AmbiguousCredential` before a request is ever built.
///
/// `parent_session_id` is the *originating* session (`agent_task.
/// originating_session_id`), which stays stable across nesting depth, so a
/// grandchild inherits the root user's connection rather than the child
/// session's empty one.
///
/// Best-effort by design, like [`unbound_turn_credential_locator`]: every
/// failure degrades to `None`, which leaves registration on the existing
/// ambiguity-checked store fallback. That is the same authority an unbound
/// parent turn gets, so a missing row can never be worse than not looking.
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
        Ok(Some(connection)) => {
            connection
                .secret_binding
                .map(|binding| crate::provider::TurnCredentialLocator {
                    provider_ref: binding.provider_ref,
                    account_ref: binding.account_ref,
                })
        }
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

/// Read connection locators straight from the user-scoped daemon catalog.
///
/// Process-wide paths — `codegg exec`, `/models`, `codegg models` — have no
/// session, no turn, and no pool handed to them, yet they still need the same
/// connection authority a turn already has. This opens the catalog **read-only**
/// and never migrates or writes it: the daemon owns those rows, and a CLI read
/// that took a write lock would contend with the daemon actually serving the
/// user.
///
/// Every failure here degrades to "no locators", which is exactly the
/// pre-existing unbound resolution order. Read-only means it cannot make
/// anything worse than it found.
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

/// Turn-path classification of a session's durable model selection.
///
/// [`get_selection`] reports a persisted `selected_model_id` that is absent
/// from the connection's bounded catalog as a fully populated
/// [`SessionSelectionDto::Selected`] whose model row is *synthesised*
/// (`context_window: 0`, no tool or vision support). That projection is
/// correct for display and fatal for execution: the turn path would send a
/// model the connection cannot serve and the user would only ever see the
/// provider's upstream 404. This classification keeps the two failure modes
/// apart so a gone model is never reported as a gone connection.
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

/// Classify a session's durable model selection against the live
/// connection catalog. Read-only: it never mutates the session row or
/// substitutes another model.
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

/// Error applying a last-used preference. Preference-store
/// failures are distinct from selection-store failures so callers can
/// report "preference unavailable" without implying the session is
/// broken.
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

/// Apply a principal's last-used connection/model preference to
/// an otherwise unselected session.
///
/// Contract:
/// 1. load the session; an explicit durable selection wins immediately
///    (`ExplicitSelectionPresent`);
/// 2. load the principal preference; absent/incomplete rows yield
///    `NoPreference`;
/// 3. resolve the exact remembered connection (active + credential
///    state via the selection service path);
/// 4. verify the remembered model exists in the current bounded
///    catalog;
/// 5. apply the durable selection with current revisions (CAS against
///    the just-read connection/catalog revision so a concurrent bump
///    surfaces `StaleCatalog` instead of overwriting);
/// 6. on any invalid state keep the session unselected/legacy and
///    return the bounded diagnostic.
///
/// Project/admin/model restrictions, when present, override the
/// preference (hook point: check before `update_selection`).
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

/// Stable error code for [`SelectionError`]. Returned alongside
/// `CoreResponse::Error` so callers can branch on the failure type.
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

/// Stable outcome code for [`SelectionUpdateOutcome`]. Returned in the
/// `code` field of `CoreResponse::Error` when the variant is not `Updated`.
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
            current_revision,
            current_selected_model_id,
        } => format!(
            "Connection '{current_connection_id}' is at revision {current_revision} with selected model {:?}; reload and retry.",
            current_selected_model_id
        ),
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
    //! Pure-resolution seams the turn path depends on. The database-backed
    //! behaviour of `resolve_turn_provider` and
    //! `classify_durable_model_selection` is covered end to end through the
    //! turn path in `crate::core::daemon_turns::tests`.

    use super::{runtime_model_provider_segment, ModelSelectResolveError};

    /// A durable model id carries the connection-scoped provider kind, whose
    /// storage-key form (`other:{id}`) is not a registry id. Both spellings
    /// must read as the same provider.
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

    /// There is no "fall back to openai" default: a model with no provider
    /// segment names no provider, and must not silently borrow one.
    #[test]
    fn provider_segment_never_invents_a_default() {
        assert_eq!(runtime_model_provider_segment("gpt-4o"), "gpt-4o");
        assert_eq!(runtime_model_provider_segment(""), "");
        assert_eq!(runtime_model_provider_segment("   "), "");
    }

    /// "Provider not installed", "provider name ambiguous across
    /// connections" and "no model given" are three different failures, so
    /// each keeps its own wire code and none collapses into the
    /// registry-miss `provider_not_found`.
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
                    state: "disabled".to_string(),
                },
                "connection_not_selectable",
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
}
