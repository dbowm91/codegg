//! Provider Connections Milestone 3: TUI command runner for session
//! connection/model selection.
//!
//! The runner reads from the daemon through the typed selection service
//! (`CoreRequest::SessionSelectionGet` / `List` / `Models` / `Update`).
//! It never constructs a provider, never stores a credential, and never
//! resolves a secret locally. The TUI receives redacted DTOs only.

use std::sync::Arc;

use codegg_protocol::core::{
    CoreRequest, CoreResponse, ModelFavoriteDto, RequestEnvelope, PROTOCOL_VERSION,
};
use codegg_protocol::provider::{SelectedModelDto, UpdateSessionSelectionRequest};

use crate::app::App;
use crate::app::TuiCommand;
use crate::async_cmd::spawn_registered_tui_task;
use crate::task_lifecycle::TuiTaskKind;

/// A model/reasoning choice made before a session exists, keyed by daemon project identity.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct ProjectModelDefault {
    pub model: String,
    pub reasoning: Option<codegg_protocol::core::ReasoningOverride>,
}

fn project_model_default_key(project_id: &str) -> String {
    format!("codegg.tui.project_model_default.{project_id}")
}

/// Persist a sessionless selection on the active project, not on its directory.
pub(crate) fn start_project_model_default_persist(
    app: &mut App,
    project_id: String,
    default: ProjectModelDefault,
) {
    if project_id.trim().is_empty() || default.model.trim().is_empty() {
        return;
    }
    let Some(preferences) = app.preferences.clone() else {
        return;
    };
    app.task_registry.spawn(
        TuiTaskKind::Other,
        "persist-project-model-default",
        async move {
            if let Err(error) =
                store_project_model_default(&preferences, &project_id, &default).await
            {
                tracing::warn!(project_id, %error, "failed to persist project model default");
            }
        },
    );
}

async fn store_project_model_default(
    preferences: &codegg::storage::UserPreferences,
    project_id: &str,
    default: &ProjectModelDefault,
) -> Result<(), String> {
    let value = serde_json::to_string(default).map_err(|error| error.to_string())?;
    preferences
        .set(&project_model_default_key(project_id), &value)
        .await
        .map_err(|error| error.to_string())
}

pub(crate) async fn load_project_model_default(
    preferences: Option<&codegg::storage::UserPreferences>,
    project_id: &str,
) -> Option<ProjectModelDefault> {
    let preferences = preferences?;
    if project_id.trim().is_empty() {
        return None;
    }
    match preferences
        .get(&project_model_default_key(project_id))
        .await
    {
        Ok(Some(value)) => match serde_json::from_str::<ProjectModelDefault>(&value) {
            Ok(default) if !default.model.trim().is_empty() => Some(default),
            Ok(_) => None,
            Err(error) => {
                tracing::warn!(project_id, %error, "failed to decode project model default");
                None
            }
        },
        Ok(None) => None,
        Err(error) => {
            tracing::warn!(project_id, %error, "failed to read project model default");
            None
        }
    }
}

/// Apply a project's pre-session default to its newly created session before its first turn.
pub(crate) async fn apply_project_model_default_to_session(
    client: &dyn codegg::core::CoreClient,
    session_id: &str,
    default: &ProjectModelDefault,
) -> bool {
    match client
        .request(envelope(CoreRequest::ModelSelect {
            session_id: session_id.to_string(),
            model: default.model.clone(),
            reasoning: default.reasoning.clone(),
            expected_revision: None,
        }))
        .await
    {
        Ok(CoreResponse::ModelPreference { .. })
        | Ok(CoreResponse::Ack)
        | Ok(CoreResponse::ModelsSnapshot { .. }) => true,
        Ok(CoreResponse::Error { code, message }) => {
            tracing::warn!(%code, %message, "project model default was refused for the new session");
            false
        }
        Ok(other) => {
            tracing::warn!(
                ?other,
                "unexpected response while applying project model default"
            );
            false
        }
        Err(error) => {
            tracing::warn!(%error, "failed to apply project model default to the new session");
            false
        }
    }
}

/// Spawn a refresh of the current session's connection/model selection.
/// Calls `SessionSelectionGet`, then `SessionSelectionList`, then (if a
/// connection is selected) `SessionSelectionModels`, and finally posts a
/// `SessionSelectionLoaded` command back to the TUI event loop.
pub(crate) fn start_selection_refresh(
    app: &mut App,
    session_id: String,
    focus_connection_id: Option<String>,
) {
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "session_selection_refresh",
        async move {
            let Some(client) = core_client else {
                return Some(TuiCommand::SessionSelectionLoaded {
                    session_id,
                    selection: None,
                    connections: Vec::new(),
                    models: Vec::new(),
                    focused_connection_id: None,
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                });
            };

            // 1. Current selection (optional).
            let selection = match client
                .request(envelope(CoreRequest::SessionSelectionGet {
                    session_id: session_id.clone(),
                }))
                .await
            {
                Ok(CoreResponse::SessionSelection { selection, .. }) => Some(selection),
                Ok(CoreResponse::Error { code, message }) => {
                    return Some(TuiCommand::SessionSelectionLoaded {
                        session_id,
                        selection: None,
                        connections: Vec::new(),
                        models: Vec::new(),
                        focused_connection_id: None,
                        error: Some(format!("Selection get failed ({code}): {message}")),
                    });
                }
                Ok(_) => {
                    return Some(TuiCommand::SessionSelectionLoaded {
                        session_id,
                        selection: None,
                        connections: Vec::new(),
                        models: Vec::new(),
                        focused_connection_id: None,
                        error: Some("Unexpected selection response".to_string()),
                    });
                }
                Err(e) => {
                    return Some(TuiCommand::SessionSelectionLoaded {
                        session_id,
                        selection: None,
                        connections: Vec::new(),
                        models: Vec::new(),
                        focused_connection_id: None,
                        error: Some(format!("Selection request failed: {e}")),
                    });
                }
            };

            // 2. Connections eligible for selection.
            let connections = match client
                .request(envelope(CoreRequest::SessionSelectionList {
                    session_id: session_id.clone(),
                }))
                .await
            {
                Ok(CoreResponse::ProviderConnections { connections }) => connections,
                Ok(CoreResponse::Error { code, message }) => {
                    return Some(TuiCommand::SessionSelectionLoaded {
                        session_id,
                        selection,
                        connections: Vec::new(),
                        models: Vec::new(),
                        focused_connection_id: None,
                        error: Some(format!("Connection list failed ({code}): {message}")),
                    });
                }
                Ok(_) => {
                    return Some(TuiCommand::SessionSelectionLoaded {
                        session_id,
                        selection,
                        connections: Vec::new(),
                        models: Vec::new(),
                        focused_connection_id: None,
                        error: Some("Unexpected connection list response".to_string()),
                    });
                }
                Err(e) => {
                    return Some(TuiCommand::SessionSelectionLoaded {
                        session_id,
                        selection,
                        connections: Vec::new(),
                        models: Vec::new(),
                        focused_connection_id: None,
                        error: Some(format!("Connection list failed: {e}")),
                    });
                }
            };

            // 3. Resolve which connection's catalog to show, then fetch it.
            //
            // The model pane is the only way to bind a session to a
            // connection, so it has to populate when nothing is bound yet.
            // Deriving the focus only from an existing selection made an
            // unbound session show a permanently empty model list — with no
            // model to pick, there was no way to bind one, which is the
            // deadlock this dialog is meant to resolve. Prefer an active
            // connection when the session is unbound, since a disabled row
            // cannot be selected anyway.
            let focused_connection_id = focus_connection_id
                .filter(|focused| connections.iter().any(|c| &c.id == focused))
                .or_else(|| match selection.as_ref() {
                    Some(codegg_protocol::provider::SessionSelectionDto::Selected {
                        connection,
                        ..
                    }) => Some(connection.id.clone()),
                    _ => connections
                        .iter()
                        .find(|connection| connection.state == "active")
                        .or_else(|| connections.first())
                        .map(|connection| connection.id.clone()),
                });
            let models = match focused_connection_id.as_deref() {
                Some(cid) => match fetch_models(&client, &session_id, cid).await {
                    Ok(models) => models,
                    Err(err) => {
                        return Some(TuiCommand::SessionSelectionLoaded {
                            session_id,
                            selection,
                            connections,
                            models: Vec::new(),
                            focused_connection_id: Some(cid.to_string()),
                            error: Some(err),
                        });
                    }
                },
                None => Vec::new(),
            };

            Some(TuiCommand::SessionSelectionLoaded {
                session_id,
                selection,
                connections,
                models,
                focused_connection_id,
                error: None,
            })
        },
    );
}

async fn fetch_models(
    client: &Arc<dyn codegg::core::CoreClient>,
    session_id: &str,
    connection_id: &str,
) -> Result<Vec<SelectedModelDto>, String> {
    let response = client
        .request(envelope(CoreRequest::SessionSelectionModels {
            session_id: session_id.to_string(),
            connection_id: connection_id.to_string(),
        }))
        .await
        .map_err(|e| e.to_string())?;
    match response {
        // The daemon's `catalog_revision` is the authority for this catalog:
        // it is the value `update_selection` compares `expected_catalog_revision`
        // against, and it is what the rendered model list must be able to prove
        // it came from. Discarding it for a literal `"0"` made every Enter a
        // guaranteed `selection_catalog_stale` — the dialog could list a
        // connection's models and then never bind one, because the placeholder
        // never equals the store's digest. A refresh or a daemon restart could
        // not help: the wrong value was minted locally, not observed stale.
        CoreResponse::ProviderConnectionModels {
            catalog_revision,
            models,
            ..
        } => {
            let catalog_revision = catalog_revision.unwrap_or_else(|| "0".to_string());
            Ok(models
                .into_iter()
                .map(|m| SelectedModelDto {
                    connection_id: connection_id.to_string(),
                    model_id: m.id,
                    model_name: m.name,
                    context_window: m.context_window,
                    max_output_tokens: m.max_output_tokens,
                    supports_tools: m.supports_tools,
                    supports_vision: m.supports_vision,
                    catalog_revision: catalog_revision.clone(),
                    // The capability rides along with the model: it is a
                    // property of the model, not of the request that
                    // listed it.
                    reasoning_capability: m.reasoning_capability,
                })
                .collect())
        }
        CoreResponse::Error { code, message } => Err(format!("{code}: {message}")),
        _ => Err("Unexpected models response".to_string()),
    }
}

/// Spawn a selection-update request to the daemon. The TUI never
/// computes or persists a credential; the daemon owns that path.
#[allow(clippy::too_many_arguments)]
pub(crate) fn start_selection_update(
    app: &mut App,
    session_id: String,
    connection_id: String,
    model_id: String,
    expected_connection_revision: Option<u64>,
    expected_catalog_revision: Option<String>,
) {
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "session_selection_update",
        async move {
            let Some(client) = core_client else {
                return Some(TuiCommand::SessionSelectionLoaded {
                    session_id,
                    selection: None,
                    connections: Vec::new(),
                    models: Vec::new(),
                    focused_connection_id: None,
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                });
            };
            let request = envelope(CoreRequest::SessionSelectionUpdate {
                request: Box::new(UpdateSessionSelectionRequest {
                    session_id: session_id.clone(),
                    connection_id,
                    model_id,
                    expected_connection_revision,
                    expected_catalog_revision,
                }),
            });
            match client.request(request).await {
                // The response carries the written selection and no
                // connection catalog. Completing with it as
                // `SessionSelectionLoaded` replaced the dialog's connection
                // list with an empty one, and every row of a kind that two
                // connections serve then fell back to the bare id: the write
                // landed and the picker stopped being able to address either
                // connection. The write's receipt is the write; what the
                // dialog must show next is the authoritative load.
                Ok(CoreResponse::SessionSelectionUpdated { preference, .. }) => {
                    Some(TuiCommand::SessionSelectionLoad {
                        session_id,
                        focus_connection_id: None,
                        preference,
                    })
                }
                Ok(CoreResponse::Error { code, message }) => {
                    Some(TuiCommand::SessionSelectionLoaded {
                        session_id,
                        selection: None,
                        connections: Vec::new(),
                        models: Vec::new(),
                        focused_connection_id: None,
                        error: Some(format!("Selection update failed ({code}): {message}")),
                    })
                }
                Ok(_) => Some(TuiCommand::SessionSelectionLoaded {
                    session_id,
                    selection: None,
                    connections: Vec::new(),
                    models: Vec::new(),
                    focused_connection_id: None,
                    error: Some("Unexpected update response".to_string()),
                }),
                Err(e) => Some(TuiCommand::SessionSelectionLoaded {
                    session_id,
                    selection: None,
                    connections: Vec::new(),
                    models: Vec::new(),
                    focused_connection_id: None,
                    error: Some(format!("Selection update failed: {e}")),
                }),
            }
        },
    );
}

fn envelope(payload: CoreRequest) -> RequestEnvelope<CoreRequest> {
    RequestEnvelope {
        protocol_version: PROTOCOL_VERSION,
        request_id: uuid::Uuid::new_v4().to_string(),
        payload,
    }
}

/// Persist a model chosen in the `/model` dialog to the daemon.
///
/// The daemon resolves every turn from its durable `SessionSelection`,
/// so a choice made in the UI is inert until it is stored there.
/// `ModelSelect` is the compatibility adapter that maps a
/// `provider/model` catalog id onto the explicit connection + model the
/// durable service stores; it performs the same authorization and audit
/// as a `SessionSelectionUpdate`.
pub(crate) fn start_model_select_persist(
    app: &mut App,
    session_id: String,
    model: String,
    reasoning: Option<codegg::protocol::core::ReasoningOverride>,
    expected_revision: Option<u64>,
) {
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    let Some(core_client) = core_client else {
        // No daemon attached: there is no session selection write to send.
        // Any pre-session project default was persisted by the App path.
        return;
    };
    let model_for_reply = model.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "model_select_persist",
        async move {
            // One request carries both dimensions. The response is the
            // row the daemon wrote, so the client adopts the new revision
            // instead of holding the one its own write just invalidated.
            let (preference, error) = match core_client
                .request(envelope(CoreRequest::ModelSelect {
                    session_id,
                    model,
                    reasoning,
                    expected_revision,
                }))
                .await
            {
                Ok(CoreResponse::ModelPreference { preference }) => (Some(preference), None),
                Ok(CoreResponse::Ack) | Ok(CoreResponse::ModelsSnapshot { .. }) => (None, None),
                Ok(CoreResponse::Error { message, .. }) => (None, Some(message)),
                Ok(other) => (None, Some(format!("unexpected response: {other:?}"))),
                Err(e) => (None, Some(format!("selection could not be saved: {e}"))),
            };
            Some(TuiCommand::ModelSelectPersisted {
                model: model_for_reply,
                preference,
                error,
            })
        },
    );
}

/// Load connection and model catalogs for a model dialog with no session.
///
/// Both provider requests are deliberately sessionless; this keeps a fresh
/// project picker usable without dispatching the `models refresh` command.
pub(crate) fn start_model_dialog_connections(app: &mut App) {
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    let Some(core_client) = core_client else {
        return;
    };
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "model_dialog_connections",
        async move {
            let (connections, error) = match core_client
                .request(envelope(CoreRequest::ProviderConnectionList))
                .await
            {
                Ok(CoreResponse::ProviderConnections { connections }) => (connections, None),
                Ok(CoreResponse::Error { message, .. }) => (Vec::new(), Some(message)),
                Ok(other) => (Vec::new(), Some(format!("unexpected response: {other:?}"))),
                Err(e) => (Vec::new(), Some(format!("connection list failed: {e}"))),
            };
            let mut models = Vec::new();
            if error.is_none() {
                for connection in connections
                    .iter()
                    .filter(|connection| connection.state == "active")
                {
                    match core_client
                        .request(envelope(CoreRequest::ProviderConnectionModels {
                            connection_id: connection.id.clone(),
                        }))
                        .await
                    {
                        Ok(CoreResponse::ProviderConnectionModels {
                            catalog_revision,
                            models: catalog,
                            ..
                        }) => {
                            let catalog_revision =
                                catalog_revision.unwrap_or_else(|| "0".to_string());
                            models.extend(catalog.into_iter().map(|model| SelectedModelDto {
                                connection_id: connection.id.clone(),
                                model_id: model.id,
                                model_name: model.name,
                                context_window: model.context_window,
                                max_output_tokens: model.max_output_tokens,
                                supports_tools: model.supports_tools,
                                supports_vision: model.supports_vision,
                                catalog_revision: catalog_revision.clone(),
                                reasoning_capability: model.reasoning_capability,
                            }));
                        }
                        Ok(CoreResponse::Error { code, message }) => {
                            tracing::warn!(
                                connection_id = %connection.id,
                                %code,
                                %message,
                                "model dialog catalog read failed"
                            );
                        }
                        Ok(other) => {
                            tracing::warn!(
                                connection_id = %connection.id,
                                response = ?other,
                                "model dialog catalog read returned an unexpected response"
                            );
                        }
                        Err(error) => {
                            tracing::warn!(
                                connection_id = %connection.id,
                                %error,
                                "model dialog catalog read failed"
                            );
                        }
                    }
                }
            }
            Some(TuiCommand::ModelDialogConnectionsLoaded {
                connections,
                models,
                error,
            })
        },
    );
}

/// Read the daemon-owned global favorites. The completion lands as
/// `TuiCommand::ModelFavoritesLoaded`.
pub(crate) fn start_model_favorites_load(app: &mut App) {
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    let Some(core_client) = core_client else {
        app.set_model_dialog_notice(Some(
            "Favorites unavailable: no daemon connection".to_string(),
        ));
        return;
    };
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "model_favorites_load",
        async move {
            let (favorites, revision, error) = match core_client
                .request(envelope(CoreRequest::ModelFavoritesGet))
                .await
            {
                Ok(CoreResponse::ModelFavorites {
                    favorites,
                    revision,
                }) => (favorites, Some(revision), None),
                Ok(CoreResponse::Error { code, message }) => (
                    Vec::new(),
                    None,
                    Some(format!("Favorites load failed ({code}): {message}")),
                ),
                Ok(other) => (
                    Vec::new(),
                    None,
                    Some(format!("unexpected response: {other:?}")),
                ),
                Err(e) => (
                    Vec::new(),
                    None,
                    Some(format!("Favorites load failed: {e}")),
                ),
            };
            Some(TuiCommand::ModelFavoritesLoaded {
                favorites,
                revision,
                error,
            })
        },
    );
}

/// Replace the daemon-owned global favorites under the revision last seen.
/// The completion lands as `TuiCommand::ModelFavoritesSetFinished`.
pub(crate) fn start_model_favorites_set(
    app: &mut App,
    favorites: Vec<ModelFavoriteDto>,
    expected_revision: Option<u64>,
) {
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    let Some(core_client) = core_client else {
        app.set_model_dialog_notice(Some(
            "Favorites unavailable: no daemon connection".to_string(),
        ));
        return;
    };
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "model_favorites_set",
        async move {
            let (favorites, revision, error, conflict) = match core_client
                .request(envelope(CoreRequest::ModelFavoritesSet {
                    favorites,
                    expected_revision,
                }))
                .await
            {
                Ok(CoreResponse::ModelFavorites {
                    favorites,
                    revision,
                }) => (favorites, Some(revision), None, false),
                Ok(CoreResponse::Error { code, message }) => {
                    let conflict = code == "preference_conflict";
                    (Vec::new(), None, Some(message), conflict)
                }
                Ok(other) => (
                    Vec::new(),
                    None,
                    Some(format!("unexpected response: {other:?}")),
                    false,
                ),
                Err(e) => (
                    Vec::new(),
                    None,
                    Some(format!("Favorites could not be saved: {e}")),
                    false,
                ),
            };
            Some(TuiCommand::ModelFavoritesSetFinished {
                favorites,
                revision,
                error,
                conflict,
            })
        },
    );
}

pub(crate) fn dispatch_models_refresh(app: &mut App) {
    app.refresh_models();
}

#[cfg(test)]
mod tests {
    use super::*;
    use codegg::core::CoreClient;
    use codegg::error::AppError;
    use codegg_protocol::core::{CoreEvent, EventEnvelope};
    use codegg_protocol::provider::ProviderModelDto;

    /// Replies to `SessionSelectionModels` with one model under a non-zero
    /// catalog revision, and records nothing else.
    struct CatalogDaemon {
        catalog_revision: Option<String>,
    }

    #[async_trait::async_trait]
    impl CoreClient for CatalogDaemon {
        async fn request(
            &self,
            _request: RequestEnvelope<CoreRequest>,
        ) -> Result<CoreResponse, AppError> {
            Ok(CoreResponse::ProviderConnectionModels {
                connection_id: "conn-1".to_string(),
                catalog_revision: self.catalog_revision.clone(),
                models: vec![ProviderModelDto {
                    id: "mimo-v2.6-flash".to_string(),
                    name: "Mimo v2.6 Flash".to_string(),
                    context_window: 200_000,
                    max_output_tokens: Some(8_192),
                    supports_tools: true,
                    supports_vision: false,
                    reasoning_capability: None,
                }],
            })
        }

        fn subscribe(&self) -> tokio::sync::mpsc::Receiver<EventEnvelope<CoreEvent>> {
            let (_tx, rx) = tokio::sync::mpsc::channel(1);
            rx
        }
    }

    /// The daemon's catalog revision must reach the model rows the dialog
    /// renders, because `pending_update` forwards it verbatim as
    /// `expected_catalog_revision` and `update_selection` refuses the bind
    /// when it disagrees with the store.
    ///
    /// A locally minted `"0"` here would make every Enter a guaranteed
    /// `selection_catalog_stale`: the dialog could list a connection's models
    /// and still bind none of them, and no refresh could clear it, because the
    /// disagreement is manufactured rather than observed.
    #[tokio::test]
    async fn fetched_models_carry_the_daemons_catalog_revision() {
        let client: Arc<dyn CoreClient> = Arc::new(CatalogDaemon {
            catalog_revision: Some(
                "821b5774ea14568654a16e19fe2b02eae16685db03a5dbda1ebf6bf33ff2b069".to_string(),
            ),
        });
        let models = fetch_models(&client, "sess-1", "conn-1")
            .await
            .expect("model fetch");
        assert_eq!(models.len(), 1);
        assert_eq!(
            models[0].catalog_revision,
            "821b5774ea14568654a16e19fe2b02eae16685db03a5dbda1ebf6bf33ff2b069"
        );
    }

    /// A connection with no catalog yet keeps the `"0"` placeholder rather
    /// than failing the fetch: an empty catalog is a legitimate state, and the
    /// store treats a missing revision and `"0"` alike.
    #[tokio::test]
    async fn a_connection_without_a_catalog_still_reports_a_revision() {
        let client: Arc<dyn CoreClient> = Arc::new(CatalogDaemon {
            catalog_revision: None,
        });
        let models = fetch_models(&client, "sess-1", "conn-1")
            .await
            .expect("model fetch");
        assert_eq!(models[0].catalog_revision, "0");
    }

    struct SessionlessPickerDaemon(std::sync::Mutex<Vec<CoreRequest>>);

    #[async_trait::async_trait]
    impl CoreClient for SessionlessPickerDaemon {
        async fn request(
            &self,
            request: RequestEnvelope<CoreRequest>,
        ) -> Result<CoreResponse, AppError> {
            self.0
                .lock()
                .expect("request lock")
                .push(request.payload.clone());
            match request.payload {
                CoreRequest::ProviderConnectionList => {
                    let connection =
                        |id: &str| codegg_protocol::provider::ProviderConnectionSummaryDto {
                            id: id.to_string(),
                            provider_kind: "provider".to_string(),
                            display_name: id.to_string(),
                            endpoint: "https://provider.test".to_string(),
                            tls_policy: "required".to_string(),
                            scope: "account".to_string(),
                            state: "active".to_string(),
                            revision: 1,
                            model_count: 1,
                            catalog_revision: Some(format!("catalog-{id}")),
                            health: None,
                            credential_hint: None,
                        };
                    Ok(CoreResponse::ProviderConnections {
                        connections: vec![connection("conn-a"), connection("conn-b")],
                    })
                }
                CoreRequest::ProviderConnectionModels { connection_id } => {
                    Ok(CoreResponse::ProviderConnectionModels {
                        connection_id: connection_id.clone(),
                        catalog_revision: Some(format!("catalog-{connection_id}")),
                        models: vec![ProviderModelDto {
                            id: format!("provider/model-{connection_id}"),
                            name: format!("Model {connection_id}"),
                            context_window: 128_000,
                            max_output_tokens: Some(8_192),
                            supports_tools: true,
                            supports_vision: false,
                            reasoning_capability: None,
                        }],
                    })
                }
                other => panic!("unexpected request: {other:?}"),
            }
        }

        fn subscribe(&self) -> tokio::sync::mpsc::Receiver<EventEnvelope<CoreEvent>> {
            let (_tx, rx) = tokio::sync::mpsc::channel(1);
            rx
        }
    }

    #[tokio::test]
    async fn sessionless_picker_reads_models_without_a_models_command() {
        let daemon = Arc::new(SessionlessPickerDaemon(std::sync::Mutex::new(Vec::new())));
        let mut app = App::new_for_testing("/tmp/model-picker".to_string());
        app.set_core_client(daemon.clone());
        let (tx, mut rx) = tokio::sync::mpsc::channel(4);
        app.tui_cmd_tx = Some(tx);

        start_model_dialog_connections(&mut app);

        let command = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
            .await
            .expect("the picker catalog read must finish")
            .expect("the picker load posts a completion");
        let (connections, models) = match command {
            TuiCommand::ModelDialogConnectionsLoaded {
                connections,
                models,
                error: None,
            } => (connections, models),
            other => panic!("unexpected picker load completion: {other:?}"),
        };
        assert_eq!(connections.len(), 2);
        assert_eq!(models.len(), 2);
        assert!(models.iter().any(|model| {
            model.connection_id == "conn-a"
                && model.model_id == "provider/model-conn-a"
                && model.catalog_revision == "catalog-conn-a"
        }));
        assert!(models.iter().any(|model| {
            model.connection_id == "conn-b"
                && model.model_id == "provider/model-conn-b"
                && model.catalog_revision == "catalog-conn-b"
        }));
        assert!(matches!(
            daemon.0.lock().expect("request lock").as_slice(),
            [
                CoreRequest::ProviderConnectionList,
                CoreRequest::ProviderConnectionModels { connection_id: first },
                CoreRequest::ProviderConnectionModels { connection_id: second },
            ] if first == "conn-a" && second == "conn-b"
        ));
    }

    fn updated_preference(revision: u64) -> codegg_protocol::core::RuntimePreferenceDto {
        codegg_protocol::core::RuntimePreferenceDto {
            principal_id: "local-owner".to_string(),
            approval_mode: codegg_protocol::core::ApprovalModeDto::Interactive,
            sandbox_profile: codegg_protocol::core::SandboxProfileDto::WorkspaceWrite,
            network_intent: codegg_protocol::core::NetworkIntentDto::LegacyUnrestricted,
            revision,
            updated_at_ms: 1,
            last_provider_connection_id: Some("conn-1".to_string()),
            last_model_id: Some("model-1".to_string()),
            last_task_provider_connection_id: None,
            last_task_model_id: None,
            reasoning_selection: None,
        }
    }

    /// Answers a selection write and nothing else, so the completion the task
    /// posts is the only thing a test can observe.
    struct UpdateDaemon;

    #[async_trait::async_trait]
    impl CoreClient for UpdateDaemon {
        async fn request(
            &self,
            request: RequestEnvelope<CoreRequest>,
        ) -> Result<CoreResponse, AppError> {
            match request.payload {
                CoreRequest::SessionSelectionUpdate { request } => {
                    Ok(CoreResponse::SessionSelectionUpdated {
                        session_id: request.session_id,
                        selection: codegg_protocol::provider::SessionSelectionDto::Unselected {},
                        preference: Some(updated_preference(9)),
                    })
                }
                other => panic!("unexpected request: {other:?}"),
            }
        }

        fn subscribe(&self) -> tokio::sync::mpsc::Receiver<EventEnvelope<CoreEvent>> {
            let (_tx, rx) = tokio::sync::mpsc::channel(1);
            rx
        }
    }

    /// A successful selection write asks for the catalog; it never hands the
    /// dialog an empty one.
    ///
    /// A write's receipt is the write, not a catalog. `SessionSelectionLoaded`
    /// applies whatever it carries, so a completion with `connections:
    /// Vec::new()` would empty the picker connection list: two rows collapse to
    /// one, both lose their qualified address, and the next turn resolves a
    /// bare ambiguous id. The dialog's next state has to be the authoritative
    /// load.
    #[tokio::test]
    async fn a_successful_selection_update_reloads_the_connection_catalog() {
        let mut app = App::new_for_testing("/tmp/a002-selection-update".to_string());
        app.set_core_client(Arc::new(UpdateDaemon));
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        app.tui_cmd_tx = Some(tx);

        start_selection_update(
            &mut app,
            "sess-1".to_string(),
            "conn-1".to_string(),
            "model-1".to_string(),
            None,
            None,
        );

        let command = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
            .await
            .expect("the write must complete")
            .expect("the completion is a command");
        match command {
            TuiCommand::SessionSelectionLoad {
                session_id,
                focus_connection_id,
                preference,
            } => {
                assert_eq!(session_id, "sess-1", "the reload names the written session");
                assert_eq!(
                    focus_connection_id, None,
                    "the reload derives its own focus from the durable selection"
                );
                assert_eq!(
                    preference.as_ref().map(|row| row.revision),
                    Some(9),
                    "the reload carries the preference row the write returned so its revision is adopted"
                );
            }
            other => panic!(
                "a write that listed no connection must ask for the catalog, got {}",
                std::any::type_name_of_val(&other)
            ),
        }
    }

    #[tokio::test]
    async fn project_model_default_round_trips_by_project_id() {
        use sqlx::sqlite::SqlitePoolOptions;

        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("in-memory preferences database");
        codegg::session::schema::migrate(&pool)
            .await
            .expect("storage migrations");
        let preferences = codegg::storage::UserPreferences::new(pool);
        let default = ProjectModelDefault {
            model: "provider/model-a".into(),
            reasoning: Some(codegg_protocol::core::ReasoningOverride::Effort {
                level: "high".into(),
            }),
        };

        store_project_model_default(&preferences, "project-a", &default)
            .await
            .expect("save project default");

        assert_eq!(
            load_project_model_default(Some(&preferences), "project-a").await,
            Some(default)
        );
        assert_eq!(
            load_project_model_default(Some(&preferences), "project-b").await,
            None,
            "a project's preference must not leak to a neighboring project"
        );
    }

    struct ProjectDefaultDaemon(
        std::sync::Mutex<
            Option<(
                String,
                String,
                Option<codegg_protocol::core::ReasoningOverride>,
            )>,
        >,
    );

    #[async_trait::async_trait]
    impl CoreClient for ProjectDefaultDaemon {
        async fn request(
            &self,
            request: RequestEnvelope<CoreRequest>,
        ) -> Result<CoreResponse, AppError> {
            match request.payload {
                CoreRequest::ModelSelect {
                    session_id,
                    model,
                    reasoning,
                    ..
                } => {
                    *self.0.lock().expect("selection lock") = Some((session_id, model, reasoning));
                    Ok(CoreResponse::Ack)
                }
                other => panic!("unexpected request: {other:?}"),
            }
        }

        fn subscribe(&self) -> tokio::sync::mpsc::Receiver<EventEnvelope<CoreEvent>> {
            let (_tx, rx) = tokio::sync::mpsc::channel(1);
            rx
        }
    }

    #[tokio::test]
    async fn project_default_is_applied_to_the_created_session() {
        let daemon = ProjectDefaultDaemon(std::sync::Mutex::new(None));
        let default = ProjectModelDefault {
            model: "provider/model-a".into(),
            reasoning: Some(codegg_protocol::core::ReasoningOverride::Budget { tokens: 2048 }),
        };

        assert!(apply_project_model_default_to_session(&daemon, "session-a", &default).await);
        assert_eq!(
            *daemon.0.lock().expect("selection lock"),
            Some((
                "session-a".into(),
                "provider/model-a".into(),
                default.reasoning,
            ))
        );
    }

    /// Serves the frozen favorites list and records each compare-and-set write.
    #[derive(Clone, Copy)]
    enum FavoritesReply {
        Store,
        Conflict,
        Rejected,
    }

    struct FavoritesDaemon {
        stored: std::sync::Mutex<Vec<ModelFavoriteDto>>,
        revision: u64,
        reply: FavoritesReply,
        writes: std::sync::Mutex<Vec<(Vec<ModelFavoriteDto>, Option<u64>)>>,
        reads: std::sync::atomic::AtomicUsize,
    }

    impl FavoritesDaemon {
        fn new(stored: Vec<ModelFavoriteDto>, revision: u64, reply: FavoritesReply) -> Self {
            Self {
                stored: std::sync::Mutex::new(stored),
                revision,
                reply,
                writes: std::sync::Mutex::new(Vec::new()),
                reads: std::sync::atomic::AtomicUsize::new(0),
            }
        }
    }

    #[async_trait::async_trait]
    impl CoreClient for FavoritesDaemon {
        async fn request(
            &self,
            request: RequestEnvelope<CoreRequest>,
        ) -> Result<CoreResponse, AppError> {
            match request.payload {
                CoreRequest::ModelFavoritesGet => {
                    self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    Ok(CoreResponse::ModelFavorites {
                        favorites: self.stored.lock().expect("favorites lock").clone(),
                        revision: self.revision,
                    })
                }
                CoreRequest::ModelFavoritesSet {
                    favorites,
                    expected_revision,
                } => {
                    self.writes
                        .lock()
                        .expect("favorites write log")
                        .push((favorites.clone(), expected_revision));
                    match self.reply {
                        FavoritesReply::Store => Ok(CoreResponse::ModelFavorites {
                            favorites: favorites.clone(),
                            revision: self.revision + 1,
                        }),
                        FavoritesReply::Conflict => Ok(CoreResponse::Error {
                            code: "preference_conflict".to_string(),
                            message: "expected 2, current 3".to_string(),
                        }),
                        FavoritesReply::Rejected => Ok(CoreResponse::Error {
                            code: "invalid_model_favorites".to_string(),
                            message: "favorites list is full".to_string(),
                        }),
                    }
                }
                other => panic!("unexpected favorites request: {other:?}"),
            }
        }

        fn subscribe(&self) -> tokio::sync::mpsc::Receiver<EventEnvelope<CoreEvent>> {
            let (_tx, rx) = tokio::sync::mpsc::channel(1);
            rx
        }
    }

    fn favorite(connection_id: Option<&str>, model_id: &str) -> ModelFavoriteDto {
        ModelFavoriteDto {
            connection_id: connection_id.map(str::to_owned),
            model_id: model_id.to_string(),
            reasoning: None,
        }
    }

    fn favorites_app(
        daemon: Arc<FavoritesDaemon>,
    ) -> (App, tokio::sync::mpsc::Receiver<TuiCommand>) {
        let mut app = App::new_for_testing("/tmp/favorites-command".to_string());
        app.set_core_client(daemon);
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        app.tui_cmd_tx = Some(tx);
        (app, rx)
    }

    async fn next_command(rx: &mut tokio::sync::mpsc::Receiver<TuiCommand>) -> TuiCommand {
        tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
            .await
            .expect("favorites task must complete")
            .expect("the completion is a command")
    }

    #[tokio::test]
    async fn favorites_load_returns_the_daemons_list_and_revision() {
        let daemon = Arc::new(FavoritesDaemon::new(
            vec![favorite(Some("conn-1"), "opencode/mimo")],
            7,
            FavoritesReply::Store,
        ));
        let (mut app, mut rx) = favorites_app(daemon.clone());

        start_model_favorites_load(&mut app);

        match next_command(&mut rx).await {
            TuiCommand::ModelFavoritesLoaded {
                favorites,
                revision,
                error,
            } => {
                assert_eq!(favorites, vec![favorite(Some("conn-1"), "opencode/mimo")]);
                assert_eq!(revision, Some(7));
                assert_eq!(error, None);
            }
            other => panic!("expected ModelFavoritesLoaded, got {other:?}"),
        }
        assert_eq!(
            daemon.reads.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "the load issues exactly one daemon read"
        );
    }

    #[tokio::test]
    async fn favorites_set_forwards_the_expected_revision_and_confirms_the_write() {
        let daemon = Arc::new(FavoritesDaemon::new(Vec::new(), 4, FavoritesReply::Store));
        let (mut app, mut rx) = favorites_app(daemon.clone());
        let favorites = vec![
            favorite(Some("conn-1"), "opencode/mimo"),
            favorite(None, "deepseek/deepseek-v4.1-flash"),
        ];

        start_model_favorites_set(&mut app, favorites.clone(), Some(4));

        match next_command(&mut rx).await {
            TuiCommand::ModelFavoritesSetFinished {
                favorites: confirmed,
                revision,
                error,
                conflict,
            } => {
                assert_eq!(confirmed, favorites, "the daemon confirms the stored list");
                assert_eq!(revision, Some(5), "the write advances the CAS revision");
                assert_eq!(error, None);
                assert!(!conflict);
            }
            other => panic!("expected ModelFavoritesSetFinished, got {other:?}"),
        }
        let writes = daemon.writes.lock().expect("favorites write log").clone();
        assert_eq!(writes, vec![(favorites, Some(4))]);
    }

    #[tokio::test]
    async fn favorites_set_distinguishes_a_revision_conflict_from_other_refusals() {
        let conflict = Arc::new(FavoritesDaemon::new(
            Vec::new(),
            3,
            FavoritesReply::Conflict,
        ));
        let (mut app, mut rx) = favorites_app(conflict);
        start_model_favorites_set(&mut app, vec![favorite(None, "openai/gpt-x")], Some(2));
        match next_command(&mut rx).await {
            TuiCommand::ModelFavoritesSetFinished {
                error,
                conflict,
                revision,
                ..
            } => {
                assert!(conflict, "preference_conflict must request a reload");
                assert_eq!(error.as_deref(), Some("expected 2, current 3"));
                assert_eq!(revision, None, "no revision is adopted from a refusal");
            }
            other => panic!("expected ModelFavoritesSetFinished, got {other:?}"),
        }

        let rejected = Arc::new(FavoritesDaemon::new(
            Vec::new(),
            1,
            FavoritesReply::Rejected,
        ));
        let (mut app, mut rx) = favorites_app(rejected);
        start_model_favorites_set(&mut app, vec![favorite(None, "openai/gpt-x")], Some(1));
        match next_command(&mut rx).await {
            TuiCommand::ModelFavoritesSetFinished {
                error, conflict, ..
            } => {
                assert!(!conflict, "a non-revision refusal is not a conflict reload");
                assert_eq!(error.as_deref(), Some("favorites list is full"));
            }
            other => panic!("expected ModelFavoritesSetFinished, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn favorites_without_a_daemon_connection_report_the_notice_inside_the_dialog() {
        let mut app = App::new_for_testing("/tmp/favorites-no-core".to_string());
        let (tx, mut rx) = tokio::sync::mpsc::channel(4);
        app.tui_cmd_tx = Some(tx);

        start_model_favorites_load(&mut app);
        assert!(
            app.dialog_state
                .model_dialog
                .notice()
                .is_some_and(|notice| notice.contains("no daemon connection")),
            "a missing connection must be explained inside the dialog"
        );
        start_model_favorites_set(&mut app, vec![favorite(None, "openai/gpt-x")], None);
        assert!(
            app.dialog_state
                .model_dialog
                .notice()
                .is_some_and(|notice| notice.contains("no daemon connection")),
            "a sessionless write must not claim the favorite was saved"
        );
        assert!(
            rx.try_recv().is_err(),
            "no completion may be fabricated without a daemon"
        );
    }
}
