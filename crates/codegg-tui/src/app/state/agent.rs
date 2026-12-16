use std::sync::Arc;

use codegg::agent::asset_snapshot::ProjectAssetSnapshot;
use codegg::agent::Agent;

/// The daemon's durable session selection, carrying the connection
/// identity needed to reconcile the displayed model without suffix guessing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DurableModelSelection {
    pub session_id: Option<String>,
    pub connection_id: Option<String>,
    pub connection_display_name: Option<String>,
    pub provider_kind: String,
    pub model_id: String,
}

impl DurableModelSelection {
    /// Project one daemon selection DTO into the identity the display and
    /// picker use. Unselected and unresolved selections produce `None`: the
    /// daemon owns the fallback in those states.
    pub fn from_dto(
        session_id: Option<&str>,
        selection: &codegg_protocol::provider::SessionSelectionDto,
    ) -> Option<Self> {
        use codegg_protocol::provider::SessionSelectionDto;
        match selection {
            SessionSelectionDto::Selected {
                connection, model, ..
            } => Some(Self {
                session_id: session_id.map(str::to_owned),
                connection_id: Some(connection.id.clone()),
                connection_display_name: Some(connection.display_name.clone()),
                provider_kind: connection.provider_kind.clone(),
                model_id: model.model_id.clone(),
            }),
            SessionSelectionDto::LegacyUnresolved {
                legacy_provider,
                legacy_model: Some(model_id),
                reason,
            } if reason == codegg::core::session_selection::CONFIG_BACKED_SELECTION_REASON => {
                Some(Self {
                    session_id: session_id.map(str::to_owned),
                    connection_id: None,
                    connection_display_name: None,
                    provider_kind: legacy_provider.clone(),
                    model_id: model_id.clone(),
                })
            }
            _ => None,
        }
    }

    /// Project the canonical runtime `<provider_kind>/<model_id>` form.
    pub fn from_runtime_model(runtime_model: &str) -> Self {
        let trimmed = runtime_model.trim();
        let (provider, model_id) = match trimmed.split_once('/') {
            Some((provider, model_id)) => (provider, model_id),
            None => ("", trimmed),
        };
        let provider_kind = provider
            .strip_prefix("other:")
            .unwrap_or(provider)
            .to_string();
        Self {
            session_id: None,
            connection_id: None,
            connection_display_name: None,
            provider_kind,
            model_id: model_id.to_string(),
        }
    }

    pub fn matches_session(&self, session_id: &str) -> bool {
        self.session_id
            .as_deref()
            .map_or(true, |bound| bound == session_id)
    }
}

pub struct AgentState {
    /// Immutable snapshot of effective agents, skills, and project
    /// instructions. Daemon-owned consumers of agent resolution should
    /// read from this snapshot rather than calling
    /// `AgentRegistry::load` or `resolve_agents` directly.
    pub snapshot: Option<Arc<ProjectAssetSnapshot>>,
    /// Cached `Vec<Agent>` for legacy consumers that have not yet
    /// migrated to the snapshot. New code MUST read `snapshot` first.
    pub agents: Vec<Agent>,
    pub current_agent: usize,
    pub current_model: String,
    pub models: Vec<String>,
    pub model_idx: usize,
    /// The daemon's durable session selection last reported for the bound
    /// session. Catalog refreshes and turn starts re-converge the display
    /// from this identity instead of suffix-matching a stale model.
    pub durable_selection: Option<DurableModelSelection>,
    pub plan_mode: bool,
    pub plan_topic: Option<String>,
}
