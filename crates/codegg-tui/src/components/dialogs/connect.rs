use crossterm::event::KeyEvent;
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, ListState, Paragraph, Wrap};
use std::sync::Arc;

use super::super::component::{Component, DialogType};
use super::super::section::Section;
use crate::app::TuiMsg;
use crate::components::hint_line::HintLine;
use crate::components::list_filter::{KeyOutcome, ListFilter};
use crate::input::InputMode;
use crate::theme::Theme;
use codegg_protocol::provider::{
    EggpoolTlsPolicy, OAuthFlowStateDto, ProviderCredentialKind, ProviderOAuthFlowDto,
    ProviderSetupEntryDto,
};

/// Auth modes a provider can support. `OAuthDevice` and `ExternalCommand`
/// are reserved for future, officially-supported flows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderAuthMode {
    ApiKey,
    OAuthDevice,
    OAuthLoopback,
    ExternalCommand,
    None,
}

#[derive(Clone, Default)]
pub struct ProviderInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    /// Kept for backward compatibility. New code should consult
    /// `auth_modes` instead.
    pub requires_api_key: bool,
    /// Auth modes the provider supports. The first pass defaults this to
    /// `[ApiKey]` (or `[None]`) to match `requires_api_key`.
    pub auth_modes: Vec<ProviderAuthMode>,
    pub env_var_name: Option<String>,
    pub base_url_example: Option<String>,
    /// Setup-catalog endpoint policy (`fixed`, `optional_override`,
    /// `required`, `proxy_preset`). Drives the typed form; never a
    /// TUI-maintained provider-name allowlist.
    pub endpoint_policy: String,
    /// Accepted credential kinds from the setup catalog
    /// (`api_key` and/or `bearer`).
    pub credential_kinds: Vec<String>,
    /// Setup-catalog auth flow: `credential`, `oauth_device`, or
    /// `oauth_loopback`. OAuth entries skip the static credential
    /// steps and run a daemon-owned sign-in flow instead.
    pub auth_flow: String,
    pub requires_endpoint: bool,
    /// Non-secret default endpoint/origin when the catalog pins one.
    pub default_endpoint: Option<String>,
    pub connectable: bool,
    /// Whether provisioning requires a credential. Local and custom
    /// endpoints accept a blank credential.
    pub credential_required: bool,
}

/// Typed `/connect` form selected from the daemon-owned setup catalog.
/// Exhaustive rendering/validation branches on this enum; there is no
/// remote JSON-schema form engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectFormKind {
    /// Fixed-endpoint provider: secret (+ credential-kind choice when the
    /// catalog admits both) plus optional display label. No endpoint fields.
    Fixed,
    /// Provider works without an endpoint; caller may supply an override.
    OptionalOverride,
    /// Caller must supply a full base URL (custom/compatible, Azure).
    RequiredEndpoint,
    /// Eggpool-style host + port + TLS preset plus secret and scope.
    EggpoolProxy,
}

impl ProviderInfo {
    /// Convert one secret-free setup-catalog DTO into presentation metadata.
    /// The DTO is the authority; the TUI never hard-codes provider names.
    pub fn from_setup_dto(dto: &ProviderSetupEntryDto) -> Self {
        let requires_api_key = dto.credential_kinds.iter().any(|kind| kind == "api_key");
        let auth_flow = if dto.auth_flow.is_empty() {
            "credential".to_string()
        } else {
            dto.auth_flow.clone()
        };
        let auth_modes = match auth_flow.as_str() {
            "oauth_device" => vec![ProviderAuthMode::OAuthDevice],
            "oauth_loopback" => vec![ProviderAuthMode::OAuthLoopback],
            _ if dto.credential_kinds.is_empty() || requires_api_key => {
                vec![ProviderAuthMode::ApiKey]
            }
            // Credential kinds without API key (e.g. bearer-only): the typed
            // credential-kind flow carries the secret, so legacy metadata
            // stays consistent with `requires_api_key == false`.
            _ => vec![ProviderAuthMode::None],
        };
        Self {
            id: dto.id.clone(),
            name: dto.display_name.clone(),
            description: dto.description.clone(),
            requires_api_key,
            auth_modes,
            env_var_name: dto.env_var.clone(),
            base_url_example: dto.default_endpoint.clone(),
            endpoint_policy: dto.endpoint_policy.clone(),
            credential_kinds: dto.credential_kinds.clone(),
            auth_flow,
            requires_endpoint: dto.requires_endpoint,
            default_endpoint: dto.default_endpoint.clone(),
            connectable: dto.connectable,
            credential_required: dto.credential_required,
        }
    }

    /// Typed form for this provider, derived from the catalog endpoint
    /// policy. Unknown policies fall back to the fixed secret-only form so
    /// a new catalog policy cannot silently enable an endpoint free-for-all.
    pub fn form_kind(&self) -> ConnectFormKind {
        match self.endpoint_policy.as_str() {
            "proxy_preset" => ConnectFormKind::EggpoolProxy,
            "required" => ConnectFormKind::RequiredEndpoint,
            "optional_override" => ConnectFormKind::OptionalOverride,
            _ => ConnectFormKind::Fixed,
        }
    }

    pub fn is_selectable(&self) -> bool {
        self.connectable
    }

    /// Whether the provider admits both API-key and bearer credentials and
    /// therefore needs an explicit credential-kind choice.
    pub fn needs_credential_choice(&self) -> bool {
        let has_api_key = self.credential_kinds.iter().any(|k| k == "api_key");
        let has_bearer = self.credential_kinds.iter().any(|k| k == "bearer");
        has_api_key && has_bearer
    }

    /// Whether this provider's form collects an endpoint value (required or
    /// optional override). Fixed providers never do; proxy presets use the
    /// host/port/TLS fields instead.
    pub fn collects_endpoint(&self) -> bool {
        matches!(
            self.form_kind(),
            ConnectFormKind::RequiredEndpoint | ConnectFormKind::OptionalOverride
        )
    }
}

impl ProviderInfo {
    pub fn api_key(
        id: impl Into<String>,
        name: impl Into<String>,
        description: impl Into<String>,
        env_var_name: Option<String>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            description: description.into(),
            requires_api_key: true,
            auth_modes: vec![ProviderAuthMode::ApiKey],
            env_var_name,
            base_url_example: None,
            endpoint_policy: "fixed".to_string(),
            credential_kinds: vec!["api_key".to_string()],
            auth_flow: "credential".to_string(),
            requires_endpoint: false,
            default_endpoint: None,
            connectable: true,
            credential_required: true,
        }
    }

    pub fn no_auth(
        id: impl Into<String>,
        name: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            description: description.into(),
            requires_api_key: false,
            auth_modes: vec![ProviderAuthMode::None],
            env_var_name: None,
            base_url_example: None,
            endpoint_policy: "fixed".to_string(),
            credential_kinds: Vec::new(),
            auth_flow: "credential".to_string(),
            requires_endpoint: false,
            default_endpoint: None,
            connectable: true,
            credential_required: false,
        }
    }

    pub fn supports_api_key(&self) -> bool {
        self.auth_modes
            .iter()
            .any(|m| matches!(m, ProviderAuthMode::ApiKey))
    }

    /// Whether `/connect` runs a daemon-owned OAuth sign-in for this
    /// provider instead of collecting a static credential.
    pub fn is_oauth(&self) -> bool {
        matches!(self.auth_flow.as_str(), "oauth_device" | "oauth_loopback")
    }

    /// Whether the OAuth sign-in redirects back to a localhost listener
    /// (browser authorization-code) rather than a device code.
    pub fn oauth_loopback(&self) -> bool {
        self.auth_flow == "oauth_loopback"
    }
}

pub struct ConnectDialog {
    pub providers: Vec<ProviderInfo>,
    pub selected: usize,
    pub scroll: usize,
    pub theme: Arc<Theme>,
    pub step: ConnectStep,
    pub api_key_input: String,
    /// Non-secret form input. The API key remains isolated in
    /// `api_key_input` and is never placed in a generic TUI message.
    pub form_input: String,
    pub host: String,
    pub port: String,
    /// Generic endpoint value for `required` / `optional_override` forms.
    /// Proxy presets keep using `host`/`port`/`tls_policy` instead.
    pub endpoint: String,
    /// Credential kind for the generic create request. Selected via the
    /// `SelectCredentialKind` step when the catalog admits both.
    pub credential_kind: ProviderCredentialKind,
    pub display_name: String,
    pub tls_policy: EggpoolTlsPolicy,
    pub scope_personal: bool,
    pub operation_id: Option<String>,
    /// Active (or last reported) daemon-owned OAuth sign-in flow. Present
    /// while the dialog is on `ConnectStep::OAuthWaiting`; carries only
    /// non-secret presentation state.
    pub oauth_flow: Option<ProviderOAuthFlowDto>,
    /// When true the dialog is waiting for the daemon-owned setup catalog.
    /// The provider list stays empty until the response populates it; the
    /// dialog never falls back to an Eggpool-only list.
    pub loading: bool,
    /// Bounded actionable error when the setup catalog fails to load.
    pub load_error: Option<String>,
    /// When set, the dialog is the masked credential editor for an existing
    /// connection rather than a new provisioning flow.
    pub rotation_target: Option<(String, u64)>,
    pub cursor_pos: usize,
    pub error_message: Option<String>,
    pub list_state: ListState,
    filter: ListFilter,
}

impl Clone for ConnectDialog {
    fn clone(&self) -> Self {
        Self {
            providers: self.providers.clone(),
            selected: self.selected,
            scroll: self.scroll,
            theme: Arc::clone(&self.theme),
            step: self.step.clone(),
            // Focus/render clones never receive the plaintext API key.
            api_key_input: String::new(),
            form_input: self.form_input.clone(),
            host: self.host.clone(),
            port: self.port.clone(),
            endpoint: self.endpoint.clone(),
            credential_kind: self.credential_kind,
            display_name: self.display_name.clone(),
            tls_policy: self.tls_policy,
            scope_personal: self.scope_personal,
            operation_id: self.operation_id.clone(),
            oauth_flow: self.oauth_flow.clone(),
            loading: self.loading,
            load_error: self.load_error.clone(),
            rotation_target: self.rotation_target.clone(),
            cursor_pos: self.cursor_pos,
            error_message: self.error_message.clone(),
            list_state: self.list_state,
            filter: self.filter.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ConnectStep {
    SelectProvider,
    EnterEndpoint,
    SelectCredentialKind,
    EnterHost,
    EnterPort,
    SelectTls,
    EnterApiKey,
    EnterDisplayName,
    SelectScope,
    Review,
    /// Started OAuth sign-in awaiting the browser or device approval.
    OAuthWaiting,
}

impl ConnectDialog {
    pub fn new(providers: Vec<ProviderInfo>, theme: Arc<Theme>) -> Self {
        let mut list_state = ListState::default();
        list_state.select(Some(0));
        Self {
            providers,
            selected: 0,
            scroll: 0,
            theme,
            step: ConnectStep::SelectProvider,
            api_key_input: String::new(),
            form_input: String::new(),
            host: String::new(),
            port: "11300".to_string(),
            endpoint: String::new(),
            credential_kind: ProviderCredentialKind::ApiKey,
            display_name: String::new(),
            tls_policy: EggpoolTlsPolicy::Optional,
            scope_personal: true,
            operation_id: None,
            oauth_flow: None,
            loading: false,
            load_error: None,
            rotation_target: None,
            cursor_pos: 0,
            error_message: None,
            list_state,
            filter: ListFilter::new(),
        }
    }

    pub fn new_loading(theme: Arc<Theme>) -> Self {
        let mut dialog = Self::new(Vec::new(), theme);
        dialog.loading = true;
        dialog.load_error = None;
        dialog.list_state.select(None);
        dialog
    }

    /// Populate the provider list from the secret-free setup catalog.
    /// Catalog order is preserved; selection resets to the first row.
    pub fn set_setup_entries(&mut self, dtos: &[ProviderSetupEntryDto]) {
        self.providers = dtos.iter().map(ProviderInfo::from_setup_dto).collect();
        self.filter = ListFilter::new();
        self.loading = false;
        self.load_error = None;
        self.selected = 0;
        self.scroll = 0;
        if self.providers.is_empty() {
            self.list_state.select(None);
        } else {
            self.list_state.select(Some(0));
        }
        self.error_message = None;
    }

    /// Record a bounded actionable catalog-load failure. The list stays
    /// empty; callers must not substitute an Eggpool-only list.
    pub fn set_setup_error(&mut self, error: String) {
        const MAX_ERROR: usize = 300;
        let mut bounded = error;
        if bounded.len() > MAX_ERROR {
            bounded.truncate(MAX_ERROR);
        }
        bounded.retain(|c| !c.is_control() || c == '\n');
        self.loading = false;
        self.load_error = Some(bounded);
        self.error_message = None;
    }

    pub fn is_loading(&self) -> bool {
        self.loading
    }

    pub fn selected_entry(&self) -> Option<&ProviderInfo> {
        self.providers.get(self.selected)
    }

    pub fn selected_form_kind(&self) -> Option<ConnectFormKind> {
        self.selected_entry().map(|entry| entry.form_kind())
    }

    pub fn credential_kind_label(&self) -> &'static str {
        match self.credential_kind {
            ProviderCredentialKind::ApiKey => "API key",
            ProviderCredentialKind::Bearer => "Bearer token",
        }
    }

    /// Whether a blank credential is admissible for the selected provider.
    /// Rotation editors always edit an existing credential and stay required.
    fn credential_is_optional(&self) -> bool {
        self.rotation_target.is_none()
            && self
                .selected_entry()
                .is_some_and(|entry| !entry.credential_required)
    }

    pub fn set_theme(&mut self, theme: &Arc<Theme>) {
        self.theme = Arc::clone(theme);
    }

    pub fn cursor_up(&mut self) {
        let visible = self.visible_provider_indices();
        let Some(position) = visible.iter().position(|index| *index == self.selected) else {
            return;
        };
        if position > 0 {
            let next_position = position - 1;
            self.selected = visible[next_position];
            self.list_state.select(Some(next_position));
            self.clamp_scroll(next_position);
        }
    }

    pub fn cursor_down(&mut self) {
        let visible = self.visible_provider_indices();
        let Some(position) = visible.iter().position(|index| *index == self.selected) else {
            return;
        };
        if position + 1 < visible.len() {
            let next_position = position + 1;
            self.selected = visible[next_position];
            self.list_state.select(Some(next_position));
            self.clamp_scroll(next_position);
        }
    }

    fn visible_provider_indices(&self) -> Vec<usize> {
        self.providers
            .iter()
            .enumerate()
            .filter(|(_, provider)| {
                self.filter.matches(&[
                    provider.name.as_str(),
                    provider.id.as_str(),
                    provider.description.as_str(),
                ])
            })
            .map(|(index, _)| index)
            .collect()
    }

    fn sync_provider_selection(&mut self) {
        let visible = self.visible_provider_indices();
        if let Some(position) = visible.iter().position(|index| *index == self.selected) {
            self.list_state.select(Some(position));
            self.clamp_scroll(position);
        } else if let Some(first) = visible.first().copied() {
            self.selected = first;
            self.list_state.select(Some(0));
            self.scroll = 0;
        } else {
            self.list_state.select(None);
            self.scroll = 0;
        }
    }

    fn clamp_scroll(&mut self, selected_visible: usize) {
        let max_visible = 10usize;
        if selected_visible >= self.scroll.saturating_add(max_visible) {
            self.scroll = selected_visible.saturating_sub(max_visible.saturating_sub(1));
        }
        if selected_visible < self.scroll {
            self.scroll = selected_visible;
        }
    }

    pub fn select_provider(&mut self) -> Option<&ProviderInfo> {
        if self.selected < self.providers.len() {
            Some(&self.providers[self.selected])
        } else {
            None
        }
    }

    pub fn move_to_api_key_step(&mut self) {
        self.step = ConnectStep::EnterApiKey;
        self.api_key_input.clear();
        self.cursor_pos = 0;
        self.error_message = None;
    }

    pub fn move_to_host_step(&mut self) {
        self.step = ConnectStep::EnterHost;
        self.form_input = self.host.clone();
        self.cursor_pos = self.form_input.len();
        self.error_message = None;
    }

    pub fn move_to_endpoint_step(&mut self) {
        self.step = ConnectStep::EnterEndpoint;
        self.form_input = self.endpoint.clone();
        self.cursor_pos = self.form_input.len();
        self.error_message = None;
    }

    pub fn move_to_credential_kind_step(&mut self) {
        // Default to the first catalog-admitted kind so a stale selection
        // cannot leak across providers.
        let entry = self.selected_entry().cloned();
        if let Some(entry) = entry {
            if entry.credential_kinds.iter().any(|k| k == "api_key") {
                self.credential_kind = ProviderCredentialKind::ApiKey;
            } else if entry.credential_kinds.iter().any(|k| k == "bearer") {
                self.credential_kind = ProviderCredentialKind::Bearer;
            }
        }
        self.step = ConnectStep::SelectCredentialKind;
        self.error_message = None;
    }

    /// Advance from provider selection into the typed form for the chosen
    /// catalog entry. Ordinary providers never traverse Eggpool host/port/TLS
    /// steps. Returns false when selection cannot advance (loading, load
    /// error, empty list, or disabled row) after recording a bounded error.
    pub fn advance_from_provider_selection(&mut self) -> bool {
        if self.loading {
            return false;
        }
        if let Some(error) = self.load_error.clone() {
            self.error_message = Some(format!("Providers unavailable: {error}"));
            return false;
        }
        let entry = match self.selected_entry().cloned() {
            Some(entry) => entry,
            None => {
                self.error_message = Some("Select a provider".to_string());
                return false;
            }
        };
        if !entry.is_selectable() {
            self.error_message = Some(format!("{} is not yet supported in /connect", entry.name));
            return false;
        }
        self.error_message = None;
        if entry.is_oauth() {
            // OAuth entries collect no static credential and no endpoint;
            // go straight to the optional display label.
            self.form_input = self.display_name.clone();
            self.cursor_pos = self.form_input.len();
            self.step = ConnectStep::EnterDisplayName;
            return true;
        }
        match entry.form_kind() {
            ConnectFormKind::EggpoolProxy => {
                self.move_to_host_step();
            }
            ConnectFormKind::RequiredEndpoint | ConnectFormKind::OptionalOverride => {
                self.move_to_endpoint_step();
            }
            ConnectFormKind::Fixed => {
                // Single admitted kind advances straight into secret entry;
                // only a genuine two-kind catalog row costs a choice step.
                self.advance_to_credential_step(&entry);
            }
        }
        true
    }

    /// Advance from the endpoint step into credential-kind selection (when
    /// the catalog admits both) or directly into secret entry.
    pub fn next_after_endpoint(&mut self) -> bool {
        let entry = match self.selected_entry().cloned() {
            Some(entry) => entry,
            None => {
                self.error_message = Some("Select a provider".to_string());
                return false;
            }
        };
        let trimmed = self.form_input.trim().to_owned();
        if entry.requires_endpoint && trimmed.is_empty() {
            self.error_message = Some("Endpoint is required".to_string());
            return false;
        }
        self.endpoint = trimmed;
        self.error_message = None;
        self.advance_to_credential_step(&entry);
        true
    }

    pub fn next_after_credential_kind(&mut self) {
        self.move_to_api_key_step();
    }

    pub fn is_text_input_step(&self) -> bool {
        matches!(
            self.step,
            ConnectStep::EnterHost
                | ConnectStep::EnterPort
                | ConnectStep::EnterEndpoint
                | ConnectStep::EnterApiKey
                | ConnectStep::EnterDisplayName
        )
    }

    pub fn is_secret_input_step(&self) -> bool {
        self.step == ConnectStep::EnterApiKey
    }

    pub fn cycle_tls_policy(&mut self, forward: bool) {
        if self.step != ConnectStep::SelectTls {
            return;
        }
        self.tls_policy = match (self.tls_policy, forward) {
            (EggpoolTlsPolicy::Required, true) => EggpoolTlsPolicy::Optional,
            (EggpoolTlsPolicy::Optional, true) => EggpoolTlsPolicy::Disabled,
            (EggpoolTlsPolicy::Disabled, true) => EggpoolTlsPolicy::Required,
            (EggpoolTlsPolicy::Required, false) => EggpoolTlsPolicy::Disabled,
            (EggpoolTlsPolicy::Optional, false) => EggpoolTlsPolicy::Required,
            (EggpoolTlsPolicy::Disabled, false) => EggpoolTlsPolicy::Optional,
        };
    }

    pub fn cycle_credential_kind(&mut self, forward: bool) {
        if self.step != ConnectStep::SelectCredentialKind {
            return;
        }
        let entry = match self.selected_entry() {
            Some(entry) => entry,
            None => return,
        };
        if !entry.needs_credential_choice() {
            return;
        }
        let _ = forward;
        self.credential_kind = match self.credential_kind {
            ProviderCredentialKind::ApiKey => ProviderCredentialKind::Bearer,
            ProviderCredentialKind::Bearer => ProviderCredentialKind::ApiKey,
        };
    }

    /// Step back through the typed form. The path is derived from the
    /// selected catalog entry so skipped steps (e.g. endpoint for fixed
    /// providers) are never revisited. Rotation editors close from secret
    /// entry instead of entering the provisioning form.
    pub fn back_step(&mut self) -> bool {
        if self.rotation_target.is_some() && self.step == ConnectStep::EnterApiKey {
            self.clear_secret();
            self.form_input.clear();
            return false;
        }
        match self.step {
            ConnectStep::SelectProvider => false,
            ConnectStep::EnterEndpoint => {
                self.step = ConnectStep::SelectProvider;
                self.form_input.clear();
                true
            }
            ConnectStep::SelectCredentialKind => {
                let collects_endpoint = self
                    .selected_entry()
                    .is_some_and(|entry| entry.collects_endpoint());
                if collects_endpoint {
                    self.step = ConnectStep::EnterEndpoint;
                    self.form_input = self.endpoint.clone();
                    self.cursor_pos = self.form_input.len();
                } else {
                    self.step = ConnectStep::SelectProvider;
                    self.form_input.clear();
                }
                true
            }
            ConnectStep::EnterHost => {
                self.step = ConnectStep::SelectProvider;
                self.form_input.clear();
                true
            }
            ConnectStep::EnterPort => {
                self.step = ConnectStep::EnterHost;
                self.form_input = self.host.clone();
                self.cursor_pos = self.form_input.len();
                true
            }
            ConnectStep::SelectTls => {
                self.step = ConnectStep::EnterPort;
                self.form_input = self.port.clone();
                self.cursor_pos = self.form_input.len();
                true
            }
            ConnectStep::EnterApiKey => {
                let kind = self.selected_form_kind();
                let needs_choice = self
                    .selected_entry()
                    .is_some_and(|entry| entry.needs_credential_choice());
                if needs_choice {
                    self.step = ConnectStep::SelectCredentialKind;
                    self.form_input.clear();
                    self.cursor_pos = 0;
                } else if kind == Some(ConnectFormKind::EggpoolProxy) {
                    self.step = ConnectStep::SelectTls;
                    self.form_input.clear();
                    self.cursor_pos = 0;
                } else if kind == Some(ConnectFormKind::RequiredEndpoint)
                    || kind == Some(ConnectFormKind::OptionalOverride)
                {
                    self.step = ConnectStep::EnterEndpoint;
                    self.form_input = self.endpoint.clone();
                    self.cursor_pos = self.form_input.len();
                } else {
                    self.step = ConnectStep::SelectProvider;
                    self.form_input.clear();
                    self.cursor_pos = 0;
                }
                self.clear_secret();
                true
            }
            ConnectStep::EnterDisplayName => {
                if self.selected_entry().is_some_and(|entry| entry.is_oauth()) {
                    self.step = ConnectStep::SelectProvider;
                } else {
                    self.step = ConnectStep::EnterApiKey;
                }
                self.form_input.clear();
                self.cursor_pos = 0;
                true
            }
            ConnectStep::SelectScope => {
                self.step = ConnectStep::EnterDisplayName;
                self.form_input = self.display_name.clone();
                self.cursor_pos = self.form_input.len();
                true
            }
            ConnectStep::Review => {
                self.step = ConnectStep::SelectScope;
                true
            }
            ConnectStep::OAuthWaiting => false,
        }
    }

    pub fn clear_secret(&mut self) {
        self.api_key_input.replace_range(.., "");
        self.api_key_input.shrink_to_fit();
    }

    pub fn set_rotation_target(&mut self, connection_id: String, expected_revision: u64) {
        self.rotation_target = Some((connection_id, expected_revision));
        self.step = ConnectStep::EnterApiKey;
        self.form_input.clear();
        self.cursor_pos = 0;
        self.error_message = None;
    }

    pub fn back_to_provider_selection(&mut self) {
        self.step = ConnectStep::SelectProvider;
        self.form_input.clear();
        self.host.clear();
        self.port = "11300".to_string();
        self.endpoint.clear();
        self.credential_kind = ProviderCredentialKind::ApiKey;
        self.display_name.clear();
        self.api_key_input.clear();
        self.oauth_flow = None;
        self.cursor_pos = 0;
        self.error_message = None;
    }

    /// Mouse hit-test row for one visible provider. The filter occupies the
    /// first body row, followed by each provider's name, optional description
    /// and credential status.
    pub fn hit_test_provider_row(&self, rel_y: usize) -> Option<usize> {
        if self.step != ConnectStep::SelectProvider || self.loading || self.load_error.is_some() {
            return None;
        }
        // rel_y is dialog-relative, including the top border and filter row.
        let mut content_row = rel_y.checked_sub(2)?;
        for index in self
            .visible_provider_indices()
            .into_iter()
            .skip(self.scroll)
        {
            let provider = self.providers.get(index)?;
            let row_count = 2 + usize::from(!provider.description.is_empty());
            if content_row < row_count {
                return Some(index);
            }
            content_row -= row_count;
        }
        None
    }

    pub fn insert_char(&mut self, c: char) {
        let input = if self.is_secret_input_step() {
            &mut self.api_key_input
        } else {
            &mut self.form_input
        };
        input.insert(self.cursor_pos, c);
        self.cursor_pos += c.len_utf8();
    }

    pub fn backspace(&mut self) {
        if self.cursor_pos > 0 {
            let input = if self.is_secret_input_step() {
                &mut self.api_key_input
            } else {
                &mut self.form_input
            };
            let before = &input[..self.cursor_pos];
            let ch_len = before
                .chars()
                .next_back()
                .map(|c| c.len_utf8())
                .unwrap_or(1);
            let new_cursor = self.cursor_pos - ch_len;
            input.drain(new_cursor..self.cursor_pos);
            self.cursor_pos = new_cursor;
        }
    }

    pub fn get_api_key(&self) -> String {
        self.api_key_input.clone()
    }

    pub fn commit_form_input(&mut self) {
        match self.step {
            ConnectStep::EnterHost => self.host = self.form_input.trim().to_owned(),
            ConnectStep::EnterPort => self.port = self.form_input.trim().to_owned(),
            ConnectStep::EnterEndpoint => self.endpoint = self.form_input.trim().to_owned(),
            ConnectStep::EnterDisplayName => self.display_name = self.form_input.trim().to_owned(),
            _ => {}
        }
    }

    /// Credential kind pinned for an entry that admits exactly one kind.
    /// Entries admitting no kind at all fall back to API key, the only
    /// kind the create request can carry.
    fn pin_unambiguous_credential_kind(&mut self, entry: &ProviderInfo) {
        self.credential_kind = if entry.credential_kinds.iter().any(|k| k == "bearer") {
            ProviderCredentialKind::Bearer
        } else {
            ProviderCredentialKind::ApiKey
        };
    }

    /// Step reached after the endpoint/host/TLS phases: the credential-kind
    /// choice only when the catalog admits more than one kind, otherwise
    /// straight into secret entry. A provider with a single admitted kind
    /// must never cost the user an extra Enter.
    fn advance_to_credential_step(&mut self, entry: &ProviderInfo) {
        if entry.needs_credential_choice() {
            self.move_to_credential_kind_step();
        } else {
            self.pin_unambiguous_credential_kind(entry);
            self.move_to_api_key_step();
        }
    }

    /// Paste boundary for the single-line form fields.
    ///
    /// A terminal paste carries whatever the source line carried, commonly a
    /// trailing newline. Those bytes are never valid input: `SecretInput::new`
    /// rejects any control character, so a credential pasted with its trailing
    /// `\n` failed submission with a misleading "API key is invalid" even
    /// though the key itself was correct. Strip control characters and
    /// surrounding whitespace here so the field holds exactly what the user
    /// copied.
    fn sanitize_paste(text: &str) -> String {
        text.chars()
            .filter(|c| !c.is_control())
            .collect::<String>()
            .trim()
            .to_owned()
    }

    pub fn set_error(&mut self, error: String) {
        self.error_message = Some(error);
    }

    pub fn clear_error(&mut self) {
        self.error_message = None;
    }

    /// Enter the OAuth waiting state with the non-secret flow snapshot.
    pub fn move_to_oauth_waiting(&mut self, flow: ProviderOAuthFlowDto) {
        self.oauth_flow = Some(flow);
        self.step = ConnectStep::OAuthWaiting;
        self.cursor_pos = 0;
        self.error_message = None;
    }

    /// Apply a daemon-reported flow snapshot to this dialog. Ignore snapshots
    /// for another flow or when the dialog is not waiting.
    pub fn apply_oauth_flow(&mut self, flow: ProviderOAuthFlowDto) {
        if self.step != ConnectStep::OAuthWaiting {
            return;
        }
        if self
            .oauth_flow
            .as_ref()
            .is_none_or(|current| current.flow_id != flow.flow_id)
        {
            return;
        }
        self.oauth_flow = Some(flow);
        self.error_message = None;
    }

    /// Whether the OAuth flow is still awaiting user approval.
    pub fn oauth_flow_pending(&self) -> bool {
        self.oauth_flow.as_ref().is_some_and(|flow| {
            matches!(
                flow.state,
                OAuthFlowStateDto::Starting | OAuthFlowStateDto::Pending
            )
        })
    }

    /// Reflect a user cancellation immediately; the daemon is asked to
    /// cancel the flow through TuiMsg::CancelOAuthConnect.
    pub fn cancel_oauth(&mut self) {
        if let Some(flow) = self.oauth_flow.as_mut() {
            if matches!(
                flow.state,
                OAuthFlowStateDto::Starting | OAuthFlowStateDto::Pending
            ) {
                flow.state = OAuthFlowStateDto::Cancelled;
                flow.error_code = None;
                flow.error_message = None;
            }
        }
    }

    fn oauth_waiting_lines(&self, theme: &Theme) -> Vec<Line<'static>> {
        let mut lines: Vec<Line<'static>> = vec![Line::from("")];
        let Some(flow) = self.oauth_flow.as_ref() else {
            lines.push(Line::from(Span::styled(
                "Waiting for sign-in…".to_string(),
                Style::default().fg(theme.foreground),
            )));
            return lines;
        };
        let mut push = |text: String, style: Style| {
            lines.push(Line::from(Span::styled(text, style)));
        };
        match flow.state {
            OAuthFlowStateDto::Starting => {
                push(
                    "Starting sign-in with the provider…".to_string(),
                    Style::default().fg(theme.foreground),
                );
            }
            OAuthFlowStateDto::Pending => {
                if let Some(url) = flow.authorization_url.as_ref() {
                    push(
                        "Open this URL in your browser to finish signing in:".to_string(),
                        Style::default().fg(theme.foreground),
                    );
                    push(url.clone(), Style::default().fg(theme.primary));
                }
                if let Some(uri) = flow.verification_uri.as_ref() {
                    if flow.authorization_url.as_deref() != Some(uri.as_str()) {
                        push(
                            format!("Verification URL: {uri}"),
                            Style::default().fg(theme.primary),
                        );
                    }
                }
                if let Some(code) = flow.user_code.as_ref() {
                    push(
                        format!("Code: {code}"),
                        Style::default().fg(theme.foreground),
                    );
                }
                if let Some(instructions) = flow.instructions.as_ref() {
                    push(String::new(), Style::default());
                    push(instructions.clone(), Style::default().fg(theme.muted));
                }
                push(String::new(), Style::default());
                push(
                    "Waiting for sign-in to complete…".to_string(),
                    Style::default().fg(theme.muted),
                );
            }
            OAuthFlowStateDto::Completed => {
                push(
                    "Sign-in complete. The provider connection is ready.".to_string(),
                    Style::default().fg(theme.foreground),
                );
                if let Some(connection_id) = flow.connection_id.as_ref() {
                    push(
                        format!("Connection: {connection_id}"),
                        Style::default().fg(theme.muted),
                    );
                }
                push(String::new(), Style::default());
                push(
                    "Press Esc to close.".to_string(),
                    Style::default().fg(theme.muted),
                );
            }
            OAuthFlowStateDto::Failed => {
                push(
                    "Sign-in failed.".to_string(),
                    Style::default().fg(theme.error),
                );
                if let Some(message) = flow.error_message.as_ref() {
                    push(message.clone(), Style::default().fg(theme.error));
                }
                if let Some(code) = flow.error_code.as_ref() {
                    push(format!("Code: {code}"), Style::default().fg(theme.muted));
                }
                push(String::new(), Style::default());
                push(
                    "Press Esc to close, then start /connect again.".to_string(),
                    Style::default().fg(theme.muted),
                );
            }
            OAuthFlowStateDto::Cancelled => {
                push(
                    "Sign-in cancelled. No connection was created.".to_string(),
                    Style::default().fg(theme.muted),
                );
                push(String::new(), Style::default());
                push(
                    "Press Esc to close.".to_string(),
                    Style::default().fg(theme.muted),
                );
            }
            OAuthFlowStateDto::Expired => {
                push(
                    "Sign-in expired. Start a new sign-in from /connect.".to_string(),
                    Style::default().fg(theme.error),
                );
                if let Some(message) = flow.error_message.as_ref() {
                    push(message.clone(), Style::default().fg(theme.muted));
                }
                push(String::new(), Style::default());
                push(
                    "Press Esc to close.".to_string(),
                    Style::default().fg(theme.muted),
                );
            }
        }
        lines
    }
    fn handle_oauth_waiting_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        if key.code != crossterm::event::KeyCode::Esc {
            return None;
        }
        if self.oauth_flow_pending() {
            let flow_id = self
                .oauth_flow
                .as_ref()
                .map(|flow| flow.flow_id.clone())
                .unwrap_or_default();
            self.cancel_oauth();
            return Some(TuiMsg::CancelOAuthConnect { flow_id });
        }
        Some(TuiMsg::CloseDialog)
    }

    /// Provider filter keys and selection; Enter confirms only in Normal.
    fn handle_provider_list_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        use crossterm::event::KeyCode;

        if self.loading && key.code != KeyCode::Esc {
            return None;
        }
        if self.filter.mode() == InputMode::Normal && key.code == KeyCode::Enter {
            if self.load_error.is_some() {
                return None;
            }
            if self.filter.filtering() && self.visible_provider_indices().is_empty() {
                self.set_error("No providers match the filter".to_string());
            } else {
                self.advance_from_provider_selection();
            }
            return None;
        }

        let previous_query = self.filter.query().to_string();
        let outcome = self.filter.handle_key(key);
        if self.filter.query() != previous_query {
            self.error_message = None;
        }
        self.sync_provider_selection();
        match outcome {
            KeyOutcome::Handled => None,
            KeyOutcome::Step(direction) => {
                self.navigate(direction > 0);
                None
            }
            KeyOutcome::Page(direction) => {
                for _ in 0..10 {
                    self.navigate(direction > 0);
                }
                None
            }
            KeyOutcome::Exit => {
                self.clear_secret();
                Some(TuiMsg::CloseDialog)
            }
        }
    }

    /// Move the active selection one row on the list/choice steps. Steps
    /// with no selection — every text-input step, and `Review` — leave
    /// state untouched.
    fn navigate(&mut self, forward: bool) {
        match self.step {
            ConnectStep::SelectProvider => {
                if forward {
                    self.cursor_down();
                } else {
                    self.cursor_up();
                }
            }
            ConnectStep::SelectTls => self.cycle_tls_policy(forward),
            ConnectStep::SelectCredentialKind => self.cycle_credential_kind(forward),
            ConnectStep::SelectScope => self.scope_personal = !self.scope_personal,
            _ => {}
        }
    }
}

impl ConnectDialog {
    /// The verbs this step advertises, as the one row the frame paints.
    ///
    /// Chrome, not a body row: the border owns it, so no step can paint it over
    /// the form and no clipped body line can swallow it. The two steps that
    /// only wait for the daemon keep the exit alone.
    fn step_hint(&self) -> HintLine {
        match self.step {
            ConnectStep::OAuthWaiting if self.oauth_flow_pending() => {
                HintLine::from_items(&[("Esc", "cancel sign-in")])
            }
            ConnectStep::OAuthWaiting => HintLine::from_items(&[("Esc", "close")]),
            ConnectStep::SelectProvider if self.filter.mode() == InputMode::Insert => {
                HintLine::from_items(&[("Esc", "normal"), ("Backspace", "delete")])
            }
            ConnectStep::SelectProvider => HintLine::from_items(&[
                ("Esc", "close"),
                ("i", "filter"),
                ("j/k/↑/↓", "select"),
                ("Enter", "choose"),
            ]),
            _ => HintLine::from_items(&[
                ("Esc", "back"),
                ("Enter", "continue"),
                ("Backspace", "delete"),
            ]),
        }
    }
}

impl Component for ConnectDialog {
    fn dialog_esc_disposition(&self) -> crate::components::component::DialogEscDisposition {
        if self.step == ConnectStep::OAuthWaiting
            || self.is_text_input_step()
            || (self.step == ConnectStep::SelectProvider && self.filter.mode() == InputMode::Insert)
        {
            crate::components::component::DialogEscDisposition::PreserveInsert
        } else {
            crate::components::component::DialogEscDisposition::CloseInNormal
        }
    }

    fn handle_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        if self.step == ConnectStep::OAuthWaiting {
            return self.handle_oauth_waiting_key(key);
        }
        if self.step == ConnectStep::SelectProvider {
            return self.handle_provider_list_key(key);
        }
        if self.loading && !matches!(key.code, crossterm::event::KeyCode::Esc) {
            return None;
        }
        match key.code {
            crossterm::event::KeyCode::Esc => {
                if self.back_step() {
                    None
                } else {
                    // Dismissing from selection or secret entry forgets any
                    // typed secret so cancellation leaves no credential behind.
                    self.clear_secret();
                    Some(TuiMsg::CloseDialog)
                }
            }
            crossterm::event::KeyCode::Up => {
                self.navigate(false);
                None
            }
            crossterm::event::KeyCode::Down => {
                self.navigate(true);
                None
            }
            // `j`/`k` are vim-style movement on the *selection* steps only.
            // On a text-input step they are ordinary characters — a display
            // name or host may legitimately contain them — so they must fall
            // through to `insert_char` instead of being swallowed here.
            crossterm::event::KeyCode::Char('k') if !self.is_text_input_step() => {
                self.navigate(false);
                None
            }
            crossterm::event::KeyCode::Char('j') if !self.is_text_input_step() => {
                self.navigate(true);
                None
            }
            crossterm::event::KeyCode::Enter => match self.step {
                ConnectStep::SelectProvider => {
                    if self.load_error.is_some() {
                        None
                    } else {
                        self.advance_from_provider_selection();
                        None
                    }
                }
                ConnectStep::EnterEndpoint => {
                    self.next_after_endpoint();
                    None
                }
                ConnectStep::SelectCredentialKind => {
                    self.next_after_credential_kind();
                    None
                }
                ConnectStep::EnterHost => {
                    if self.form_input.trim().is_empty() {
                        self.set_error("Host cannot be empty".to_string());
                    } else {
                        self.commit_form_input();
                        self.form_input = self.port.clone();
                        self.cursor_pos = self.form_input.len();
                        self.step = ConnectStep::EnterPort;
                    }
                    None
                }
                ConnectStep::EnterPort => {
                    if self
                        .form_input
                        .trim()
                        .parse::<u16>()
                        .ok()
                        .filter(|port| *port > 0)
                        .is_none()
                    {
                        self.set_error("Port must be between 1 and 65535".to_string());
                    } else {
                        self.commit_form_input();
                        self.form_input.clear();
                        self.cursor_pos = 0;
                        self.step = ConnectStep::SelectTls;
                    }
                    None
                }
                ConnectStep::SelectTls => {
                    // Eggpool-class presets with both credential kinds choose
                    // explicitly; single-kind presets continue directly.
                    match self.selected_entry().cloned() {
                        Some(entry) => self.advance_to_credential_step(&entry),
                        None => self.move_to_api_key_step(),
                    }
                    None
                }
                ConnectStep::EnterApiKey => {
                    let api_key = self.get_api_key();
                    if api_key.trim().is_empty() && !self.credential_is_optional() {
                        let label = match self.credential_kind {
                            ProviderCredentialKind::Bearer => "Bearer token",
                            ProviderCredentialKind::ApiKey => "API key",
                        };
                        self.set_error(format!("{label} cannot be empty"));
                    } else if self.rotation_target.is_some() {
                        return Some(TuiMsg::SubmitConnect);
                    } else {
                        self.form_input = self.display_name.clone();
                        self.cursor_pos = self.form_input.len();
                        self.step = ConnectStep::EnterDisplayName;
                    }
                    None
                }
                ConnectStep::EnterDisplayName => {
                    self.commit_form_input();
                    self.step = ConnectStep::SelectScope;
                    None
                }
                ConnectStep::SelectScope => {
                    self.step = ConnectStep::Review;
                    None
                }
                ConnectStep::Review => Some(TuiMsg::SubmitConnect),
                ConnectStep::OAuthWaiting => None,
            },
            crossterm::event::KeyCode::Backspace => {
                if self.is_text_input_step() {
                    self.backspace();
                }
                None
            }
            crossterm::event::KeyCode::Char(c) => {
                if self.is_text_input_step() {
                    self.insert_char(c);
                }
                None
            }
            _ => None,
        }
    }

    fn handle_paste(&mut self, text: String) -> Option<TuiMsg> {
        if self.is_text_input_step() {
            let cleaned = Self::sanitize_paste(&text);
            if !cleaned.is_empty() {
                let input = if self.is_secret_input_step() {
                    &mut self.api_key_input
                } else {
                    &mut self.form_input
                };
                input.insert_str(self.cursor_pos, &cleaned);
                self.cursor_pos += cleaned.len();
            }
        }
        None
    }

    fn update(&mut self, msg: TuiMsg) -> Option<TuiMsg> {
        match msg {
            TuiMsg::CloseDialog => Some(TuiMsg::CloseDialog),
            _ => None,
        }
    }

    fn hit_test(&self, rel_y: usize) -> Option<usize> {
        self.hit_test_provider_row(rel_y)
    }

    fn set_selected(&mut self, idx: usize) {
        let visible = self.visible_provider_indices();
        if let Some(position) = visible
            .iter()
            .position(|provider_index| *provider_index == idx)
        {
            self.selected = idx;
            self.list_state.select(Some(position));
            self.clamp_scroll(position);
        }
    }

    fn render(&mut self, frame: &mut ratatui::Frame, area: Rect, theme: &Arc<Theme>) {
        match self.step {
            ConnectStep::SelectProvider => {
                let inner_area = Section::new("Connect to Provider", theme)
                    .focused(true)
                    .hint(&self.step_hint().render(0))
                    .draw(area, frame.buffer_mut());

                if self.loading {
                    let loading = Paragraph::new(vec![
                        Line::from(""),
                        Line::from(Span::styled(
                            "Loading providers from daemon…",
                            Style::default().fg(theme.foreground),
                        )),
                    ])
                    .alignment(Alignment::Left)
                    .wrap(Wrap { trim: true });
                    frame.render_widget(loading, inner_area);
                    return;
                }

                if let Some(error) = self.load_error.as_ref() {
                    let failed = Paragraph::new(vec![
                        Line::from(""),
                        Line::from(Span::styled(
                            format!("Failed to load providers: {error}"),
                            Style::default().fg(theme.error),
                        )),
                        Line::from(""),
                        Line::from(Span::styled(
                            "Press Esc and retry /connect.",
                            Style::default().fg(theme.muted),
                        )),
                    ])
                    .alignment(Alignment::Left)
                    .wrap(Wrap { trim: true });
                    frame.render_widget(failed, inner_area);
                    return;
                }

                let filter_area = Rect::new(
                    inner_area.x,
                    inner_area.y,
                    inner_area.width,
                    inner_area.height.min(1),
                );
                let list_area = Rect::new(
                    inner_area.x,
                    inner_area.y.saturating_add(1),
                    inner_area.width,
                    inner_area.height.saturating_sub(1),
                );
                frame.render_widget(
                    Paragraph::new(Line::from(self.filter.filter_row(theme, "providers"))),
                    filter_area,
                );

                let visible = self.visible_provider_indices();
                self.list_state.select(
                    visible
                        .iter()
                        .position(|provider_index| *provider_index == self.selected),
                );
                let mut list_items: Vec<ListItem> = Vec::new();
                for i in visible.iter().copied() {
                    let provider = &self.providers[i];
                    let is_selected = i == self.selected;
                    let style = if is_selected {
                        Style::default()
                            .fg(theme.background)
                            .bg(theme.primary)
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(theme.foreground)
                    };

                    let name = if provider.is_selectable() {
                        provider.name.clone()
                    } else {
                        format!("{} (not supported)", provider.name)
                    };
                    let mut lines = vec![Line::from(Span::styled(name, style))];

                    if !provider.description.is_empty() {
                        lines.push(Line::from(Span::styled(
                            &provider.description,
                            Style::default().fg(theme.muted),
                        )));
                    }

                    let api_key_status = if !provider.is_selectable() {
                        "Not yet supported in /connect".to_string()
                    } else if provider.auth_flow == "oauth_loopback" {
                        "OAuth: browser sign-in".to_string()
                    } else if provider.auth_flow == "oauth_device" {
                        "OAuth: device code".to_string()
                    } else if provider.credential_kinds.iter().any(|k| k == "bearer")
                        && provider.credential_kinds.iter().any(|k| k == "api_key")
                    {
                        let optional = if provider.credential_required {
                            ""
                        } else {
                            " (optional)"
                        };
                        if let Some(env_var) = &provider.env_var_name {
                            format!("Credential: API key or bearer{optional} (or {env_var})")
                        } else {
                            format!("Credential: API key or bearer{optional}")
                        }
                    } else if provider.requires_api_key {
                        if !provider.credential_required {
                            "API Key: Optional".to_string()
                        } else if let Some(env_var) = &provider.env_var_name {
                            format!("API Key: {} environment variable", env_var)
                        } else {
                            "API Key: Required".to_string()
                        }
                    } else {
                        "API Key: Not required".to_string()
                    };

                    lines.push(Line::from(Span::styled(
                        api_key_status,
                        Style::default().fg(theme.muted),
                    )));

                    list_items.push(ListItem::new(lines));
                }

                if visible.is_empty() {
                    let empty_message = if self.filter.filtering() {
                        "No providers match this filter"
                    } else {
                        "No providers available"
                    };
                    list_items.push(ListItem::new(Line::from(Span::styled(
                        empty_message,
                        Style::default().fg(theme.muted),
                    ))));
                }

                // A refused `Enter` has no other visible effect, so its reason is
                // a row of the list rather than a line the frame never draws.
                if let Some(error) = self.error_message.as_ref() {
                    list_items.push(ListItem::new(Line::from(Span::styled(
                        format!(" Error: {error} "),
                        Style::default().fg(theme.error),
                    ))));
                }

                let list = List::new(list_items);
                frame.render_stateful_widget(list, list_area, &mut self.list_state);
            }
            ConnectStep::OAuthWaiting => {
                let provider_name = self
                    .providers
                    .get(self.selected)
                    .map(|provider| provider.name.clone())
                    .unwrap_or_else(|| "Provider".to_string());
                let title = format!("Connect to {provider_name}");
                let inner_area = Section::verbatim(&title, theme)
                    .focused(true)
                    .hint(&self.step_hint().render(0))
                    .draw(area, frame.buffer_mut());
                let paragraph = Paragraph::new(self.oauth_waiting_lines(theme))
                    .alignment(Alignment::Left)
                    .wrap(Wrap { trim: false });
                frame.render_widget(paragraph, inner_area);
            }
            ConnectStep::EnterEndpoint
            | ConnectStep::SelectCredentialKind
            | ConnectStep::EnterHost
            | ConnectStep::EnterPort
            | ConnectStep::SelectTls
            | ConnectStep::EnterApiKey
            | ConnectStep::EnterDisplayName
            | ConnectStep::SelectScope
            | ConnectStep::Review => {
                let Some(provider) = self.providers.get(self.selected) else {
                    Section::new("Connect", theme)
                        .focused(true)
                        .hint(&self.step_hint().render(0))
                        .draw(area, frame.buffer_mut());
                    let msg = Paragraph::new("Selected provider is invalid. Press Esc to go back.")
                        .alignment(Alignment::Center)
                        .wrap(Wrap { trim: true });
                    frame.render_widget(msg, area);
                    return;
                };

                let title = format!("Connect to {}", provider.name);
                let inner_area = Section::verbatim(&title, theme)
                    .focused(true)
                    .hint(&self.step_hint().render(0))
                    .draw(area, frame.buffer_mut());

                let mut lines = vec![];
                let (label, value) = match self.step {
                    ConnectStep::EnterHost => {
                        ("Eggpool host or HTTP(S) origin:", self.form_input.as_str())
                    }
                    ConnectStep::EnterPort => ("Port (default 11300):", self.form_input.as_str()),
                    ConnectStep::EnterEndpoint => {
                        let label = if provider.requires_endpoint {
                            "Endpoint (required, full base URL):"
                        } else {
                            "Endpoint override (optional, blank for default):"
                        };
                        (label, self.form_input.as_str())
                    }
                    ConnectStep::SelectCredentialKind => {
                        ("Credential kind: choose with ↑/↓, press Enter", "")
                    }
                    ConnectStep::EnterApiKey => {
                        let optional = self.credential_is_optional();
                        let label = match self.credential_kind {
                            codegg_protocol::provider::ProviderCredentialKind::Bearer => {
                                if optional {
                                    "Bearer token (masked, optional):"
                                } else {
                                    "Bearer token (masked):"
                                }
                            }
                            codegg_protocol::provider::ProviderCredentialKind::ApiKey => {
                                if optional {
                                    "API key (masked, optional):"
                                } else {
                                    "API key (masked):"
                                }
                            }
                        };
                        (label, self.api_key_input.as_str())
                    }
                    ConnectStep::EnterDisplayName => {
                        ("Display name (optional):", self.form_input.as_str())
                    }
                    ConnectStep::SelectTls => {
                        ("TLS policy: choose with ↑/↓, press Enter to continue", "")
                    }
                    ConnectStep::SelectScope => (
                        "Scope: Personal (project scope requires explicit context)",
                        "",
                    ),
                    ConnectStep::Review => ("Review and press Enter to connect:", ""),
                    ConnectStep::OAuthWaiting => ("", ""),
                    ConnectStep::SelectProvider => ("Select a provider:", ""),
                };

                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(
                    label,
                    Style::default().fg(theme.foreground),
                )));

                if let Some(env_var) = &provider.env_var_name {
                    lines.push(Line::from(""));
                    lines.push(Line::from(Span::styled(
                        format!("Or set {} environment variable", env_var),
                        Style::default().fg(theme.muted),
                    )));
                }

                if self.step == ConnectStep::EnterEndpoint {
                    if let Some(default) = provider.default_endpoint.as_ref() {
                        if !default.is_empty() {
                            lines.push(Line::from(""));
                            lines.push(Line::from(Span::styled(
                                format!("Default: {default}"),
                                Style::default().fg(theme.muted),
                            )));
                        }
                    }
                }

                if self.step == ConnectStep::Review {
                    if self.rotation_target.is_some() && self.operation_id.is_some() {
                        // Same state as the buffer renderer above: the wait
                        // for the daemon is carried by the dialog, not a toast.
                        lines.push(Line::from(Span::styled(
                            format!("Rotating {} credential (probe in progress)…", provider.name),
                            Style::default().fg(theme.muted),
                        )));
                    }
                    lines.push(Line::from(""));
                    lines.push(Line::from(Span::styled(
                        format!("Provider: {}", provider.name),
                        Style::default().fg(theme.muted),
                    )));
                    match provider.form_kind() {
                        ConnectFormKind::EggpoolProxy => {
                            lines.push(Line::from(Span::styled(
                                format!("Host: {} Port: {}", self.host, self.port),
                                Style::default().fg(theme.muted),
                            )));
                        }
                        ConnectFormKind::RequiredEndpoint | ConnectFormKind::OptionalOverride => {
                            let endpoint = if self.endpoint.trim().is_empty() {
                                provider.default_endpoint.clone().unwrap_or_default()
                            } else {
                                self.endpoint.clone()
                            };
                            if !endpoint.is_empty() {
                                lines.push(Line::from(Span::styled(
                                    format!("Endpoint: {endpoint}"),
                                    Style::default().fg(theme.muted),
                                )));
                            }
                        }
                        ConnectFormKind::Fixed => {}
                    }
                    if provider.is_oauth() {
                        let flow_label = if provider.oauth_loopback() {
                            "OAuth (browser sign-in)"
                        } else {
                            "OAuth (device code)"
                        };
                        lines.push(Line::from(Span::styled(
                            format!("Auth: {flow_label}"),
                            Style::default().fg(theme.muted),
                        )));
                    } else {
                        let credential_label = if self.credential_is_optional()
                            && self.api_key_input.trim().is_empty()
                        {
                            "none (optional)".to_string()
                        } else {
                            self.credential_kind_label().to_string()
                        };
                        lines.push(Line::from(Span::styled(
                            format!("Credential: {credential_label}"),
                            Style::default().fg(theme.muted),
                        )));
                    }
                    if !self.display_name.trim().is_empty() {
                        lines.push(Line::from(Span::styled(
                            format!("Display name: {}", self.display_name.trim()),
                            Style::default().fg(theme.muted),
                        )));
                    }
                }

                lines.push(Line::from(""));

                let input_text = if matches!(
                    self.step,
                    ConnectStep::SelectTls
                        | ConnectStep::SelectCredentialKind
                        | ConnectStep::SelectScope
                        | ConnectStep::Review
                ) {
                    format!(
                        "> {}",
                        match self.step {
                            ConnectStep::SelectTls => match self.tls_policy {
                                EggpoolTlsPolicy::Required => "Required TLS; press Enter",
                                EggpoolTlsPolicy::Optional => "Optional TLS; press Enter",
                                EggpoolTlsPolicy::Disabled => "TLS disabled; press Enter",
                            },
                            ConnectStep::SelectCredentialKind => match self.credential_kind {
                                codegg_protocol::provider::ProviderCredentialKind::ApiKey => {
                                    "API key; press Enter"
                                }
                                codegg_protocol::provider::ProviderCredentialKind::Bearer => {
                                    "Bearer token; press Enter"
                                }
                            },
                            ConnectStep::SelectScope => "Personal; press Enter",
                            ConnectStep::Review => "submit",
                            _ => "continue",
                        }
                    )
                } else if value.is_empty() {
                    format!("> {}_", " ".repeat(60))
                } else if self.step == ConnectStep::EnterApiKey {
                    let mask = codegg::auth::mask_secret(value);
                    let length_hint = format!(" ({} chars)", value.chars().count());
                    format!("> {}{}{}", mask, length_hint, " ".repeat(8))
                } else {
                    format!("> {}_", value)
                };

                lines.push(Line::from(Span::styled(
                    input_text,
                    Style::default().fg(theme.foreground),
                )));

                lines.push(Line::from(""));

                if let Some(ref error) = self.error_message {
                    lines.push(Line::from(Span::styled(
                        format!("Error: {}", error),
                        Style::default().fg(theme.error),
                    )));
                }

                let paragraph = Paragraph::new(lines)
                    .alignment(Alignment::Left)
                    .wrap(Wrap { trim: true });
                frame.render_widget(paragraph, inner_area);
            }
        }
    }

    fn dialog_type(&self) -> DialogType {
        DialogType::Connect
    }
}

/// Build the operator-visible completion message for a freshly provisioned
/// provider connection.
///
/// A single unqualified "connected" message asserts credential validity
/// that catalog discovery never established. The message therefore states
/// which of the two independent facts actually holds — the catalog is usable,
/// and whether an *authenticated* operation accepted the credential. For most
/// providers the second half is only established by the first real request,
/// so the wording says so instead of implying success.
pub fn connect_success_message(
    display_name: &str,
    endpoint: &str,
    model_count: usize,
    credential_status: Option<&str>,
) -> String {
    let models = if model_count == 1 {
        "1 model".to_string()
    } else {
        format!("{model_count} models")
    };
    match credential_status {
        Some("verified") => {
            format!("{display_name} connected on {endpoint} — credential verified ({models})")
        }
        Some("no_credential_required") => {
            format!("{display_name} connected on {endpoint} — no credential required ({models})")
        }
        // Default branch is the honest majority case: the catalog is usable,
        // but nothing has authenticated the credential yet.
        _ => format!(
            "{display_name} connected on {endpoint} — catalog loaded ({models}); \
             credential not yet verified, the first request will confirm it"
        ),
    }
}

#[cfg(test)]
mod connect_message_tests {
    use super::connect_success_message;

    #[test]
    fn unverified_connections_are_not_reported_as_verified() {
        let message = connect_success_message("Anthropic", "https://api.anthropic.com", 4, None);
        assert!(message.contains("catalog loaded"), "{message}");
        assert!(message.contains("credential not yet verified"), "{message}");
        assert!(
            !message.contains("verified (") && !message.contains("credential verified"),
            "an unverified connection must never read as verified: {message}"
        );
    }

    #[test]
    fn explicit_unverified_is_treated_like_absent() {
        let message = connect_success_message(
            "Anthropic",
            "https://api.anthropic.com",
            4,
            Some("unverified"),
        );
        assert!(message.contains("credential not yet verified"), "{message}");
        assert!(!message.contains("credential verified"), "{message}");
    }

    #[test]
    fn authenticated_connections_say_so() {
        let message =
            connect_success_message("Custom", "https://proxy.internal", 7, Some("verified"));
        assert!(message.contains("credential verified"), "{message}");
        assert!(message.contains("7 models"), "{message}");
        assert!(!message.contains("not yet verified"), "{message}");
    }

    #[test]
    fn credential_free_connections_say_so() {
        let message = connect_success_message(
            "Local",
            "http://localhost:1234",
            1,
            Some("no_credential_required"),
        );
        assert!(message.contains("no credential required"), "{message}");
        assert!(message.contains("1 model"), "{message}");
    }
}

#[cfg(test)]
mod connect_restoration_tests {
    use super::*;
    use crate::components::component::Component;
    use codegg_protocol::provider::ProviderSetupEntryDto;

    fn dto(
        id: &str,
        endpoint_policy: &str,
        credential_kinds: &[&str],
        requires_endpoint: bool,
    ) -> ProviderSetupEntryDto {
        ProviderSetupEntryDto {
            id: id.to_string(),
            display_name: format!("{id} display"),
            description: format!("{id} description"),
            connectable: true,
            credential_kinds: credential_kinds.iter().map(|k| k.to_string()).collect(),
            endpoint_policy: endpoint_policy.to_string(),
            default_endpoint: None,
            requires_endpoint,
            env_var: None,
            credential_required: true,
            auth_flow: "credential".to_string(),
        }
    }

    fn dialog_with(dtos: &[ProviderSetupEntryDto]) -> ConnectDialog {
        let theme = Arc::new(Theme::dark());
        let mut dialog = ConnectDialog::new_loading(Arc::clone(&theme));
        dialog.set_setup_entries(dtos);
        dialog
    }

    fn rendered_text(dialog: &mut ConnectDialog, height: u16) -> String {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        let theme = Arc::clone(&dialog.theme);
        let mut terminal = Terminal::new(TestBackend::new(120, height)).expect("test terminal");
        terminal
            .draw(|frame| dialog.render(frame, frame.area(), &theme))
            .expect("draw connect dialog");
        terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol().to_string())
            .collect()
    }

    #[test]
    fn loading_state_has_no_eggpool_fallback() {
        let dialog = ConnectDialog::new_loading(Arc::new(Theme::dark()));
        assert!(dialog.is_loading());
        assert!(dialog.providers.is_empty());
        assert!(dialog.load_error.is_none());
        assert!(dialog.selected_entry().is_none());
    }

    #[test]
    fn setup_entries_come_from_the_catalog() {
        let dtos = vec![
            dto("openai", "optional_override", &["api_key"], false),
            dto("eggpool", "proxy_preset", &["api_key", "bearer"], true),
        ];
        let dialog = dialog_with(&dtos);
        assert!(!dialog.is_loading());
        assert_eq!(dialog.providers.len(), 2);
        assert_eq!(dialog.providers[0].id, "openai");
        assert_eq!(dialog.providers[1].id, "eggpool");
        assert_eq!(
            dialog.providers[0].form_kind(),
            ConnectFormKind::OptionalOverride
        );
        assert_eq!(
            dialog.providers[1].form_kind(),
            ConnectFormKind::EggpoolProxy
        );

        let mut new_entries = vec![
            dto("orcarouter", "fixed", &["api_key", "bearer"], false),
            dto("openscale", "fixed", &["api_key", "bearer"], false),
            dto("fireworks", "fixed", &["api_key", "bearer"], false),
            dto("neuralwatt", "fixed", &["api_key", "bearer"], false),
            dto("ollama", "optional_override", &["api_key", "bearer"], false),
            dto(
                "lm_studio",
                "optional_override",
                &["api_key", "bearer"],
                false,
            ),
            dto("custom", "required", &["api_key", "bearer"], true),
        ];
        let names = [
            ("orcarouter", "OrcaRouter"),
            ("openscale", "OpenScale"),
            ("fireworks", "Fireworks"),
            ("neuralwatt", "Neuralwatt"),
            ("ollama", "Ollama"),
            ("lm_studio", "LM Studio"),
            ("custom", "Custom OpenAI-compatible"),
        ];
        for (entry, (id, display)) in new_entries.iter_mut().zip(names) {
            assert_eq!(entry.id, id);
            entry.display_name = display.to_string();
            entry.description = format!("{display} description");
            if id == "orcarouter" {
                entry.env_var = Some("ORCAROUTER_API_KEY".to_string());
            }
        }
        for entry in new_entries.iter_mut().skip(4) {
            entry.credential_required = false;
        }
        let optional_ids = ["ollama", "lm_studio", "custom"];
        for (entry, id) in new_entries.iter().zip([
            "orcarouter",
            "openscale",
            "fireworks",
            "neuralwatt",
            "ollama",
            "lm_studio",
            "custom",
        ]) {
            assert_eq!(
                entry.credential_required,
                !optional_ids.contains(&id),
                "credential requirement mapping for {id}"
            );
        }
        let mut catalog_dialog = dialog_with(&new_entries);
        assert_eq!(
            catalog_dialog.providers[4].form_kind(),
            ConnectFormKind::OptionalOverride
        );
        assert_eq!(
            catalog_dialog.providers[5].form_kind(),
            ConnectFormKind::OptionalOverride
        );
        assert_eq!(
            catalog_dialog.providers[6].form_kind(),
            ConnectFormKind::RequiredEndpoint
        );
        let text = rendered_text(&mut catalog_dialog, 44);
        for (_, display) in names {
            assert!(text.contains(display), "provider {display} renders: {text}");
        }
        assert!(
            text.contains("Credential: API key or bearer (or ORCAROUTER_API_KEY)"),
            "cloud provider renders its env-var hint: {text}"
        );
        assert!(
            text.contains("Credential: API key or bearer (optional)"),
            "local/custom providers render optional credentials: {text}"
        );
    }

    #[test]
    fn ordinary_fixed_provider_skips_eggpool_fields() {
        let dtos = vec![dto("openai", "fixed", &["api_key"], false)];
        let mut dialog = dialog_with(&dtos);
        assert!(dialog.advance_from_provider_selection());
        // Fixed single-kind providers go straight to secret entry: no host,
        // port, TLS, or endpoint steps.
        assert_eq!(dialog.step, ConnectStep::EnterApiKey);
        assert_eq!(dialog.credential_kind, ProviderCredentialKind::ApiKey);
    }

    #[test]
    fn fixed_dual_kind_provider_requires_credential_choice() {
        let dtos = vec![dto("mistral", "fixed", &["api_key", "bearer"], false)];
        let mut dialog = dialog_with(&dtos);
        assert!(dialog.advance_from_provider_selection());
        assert_eq!(dialog.step, ConnectStep::SelectCredentialKind);
        dialog.cycle_credential_kind(true);
        assert_eq!(dialog.credential_kind, ProviderCredentialKind::Bearer);
        dialog.next_after_credential_kind();
        assert_eq!(dialog.step, ConnectStep::EnterApiKey);
        // Back from secret returns to the kind choice, never to TLS.
        assert!(dialog.back_step());
        assert_eq!(dialog.step, ConnectStep::SelectCredentialKind);
    }

    #[test]
    fn required_endpoint_provider_validates_without_preset_port() {
        let dtos = vec![dto("custom", "required", &["api_key", "bearer"], true)];
        let mut dialog = dialog_with(&dtos);
        assert!(dialog.advance_from_provider_selection());
        assert_eq!(dialog.step, ConnectStep::EnterEndpoint);
        assert!(!dialog.next_after_endpoint());
        assert_eq!(dialog.step, ConnectStep::EnterEndpoint);
        dialog.form_input = "https://models.example/v1".to_string();
        dialog.cursor_pos = dialog.form_input.len();
        assert!(dialog.next_after_endpoint());
        assert_eq!(dialog.step, ConnectStep::SelectCredentialKind);

        // The custom endpoint admits optional credentials: choosing the
        // default kind and pressing Enter on an empty key advances.
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        dialog.providers[0].credential_required = false;
        dialog.next_after_credential_kind();
        assert_eq!(dialog.step, ConnectStep::EnterApiKey);
        dialog.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(dialog.step, ConnectStep::EnterDisplayName);
        assert_eq!(dialog.error_message, None);
    }

    #[test]
    fn optional_override_accepts_blank_endpoint() {
        let dtos = vec![dto("openai", "optional_override", &["api_key"], false)];
        let mut dialog = dialog_with(&dtos);
        assert!(dialog.advance_from_provider_selection());
        assert_eq!(dialog.step, ConnectStep::EnterEndpoint);
        assert!(dialog.next_after_endpoint());
        assert_eq!(dialog.step, ConnectStep::EnterApiKey);
        assert!(dialog.endpoint.is_empty());

        // A local provider entry needs no credential: a blank key advances
        // the form instead of refusing it, and the review names the absence.
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let mut local = dto("ollama", "optional_override", &["api_key", "bearer"], false);
        local.credential_required = false;
        local.display_name = "Ollama".to_string();
        local.default_endpoint = Some("http://127.0.0.1:11434/v1".to_string());
        let mut local_dialog = dialog_with(&[local]);
        assert!(local_dialog.advance_from_provider_selection());
        assert_eq!(local_dialog.step, ConnectStep::EnterEndpoint);
        assert!(local_dialog.next_after_endpoint());
        assert_eq!(local_dialog.step, ConnectStep::SelectCredentialKind);
        local_dialog.next_after_credential_kind();
        assert_eq!(local_dialog.step, ConnectStep::EnterApiKey);
        let key_text = rendered_text(&mut local_dialog, 30);
        assert!(
            key_text.contains("API key (masked, optional):"),
            "the optional label is visible: {key_text}"
        );
        local_dialog.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(
            local_dialog.step,
            ConnectStep::EnterDisplayName,
            "a blank credential advances for an optional provider"
        );
        assert_eq!(local_dialog.error_message, None);
        local_dialog.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(local_dialog.step, ConnectStep::SelectScope);
        local_dialog.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(local_dialog.step, ConnectStep::Review);
        let review_text = rendered_text(&mut local_dialog, 30);
        assert!(
            review_text.contains("Credential: none (optional)"),
            "the review states the credential is absent: {review_text}"
        );

        // A required provider still refuses a blank credential.
        let mut required = dialog_with(&[dto("openai", "fixed", &["api_key"], false)]);
        assert!(required.advance_from_provider_selection());
        assert_eq!(required.step, ConnectStep::EnterApiKey);
        required.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(required.step, ConnectStep::EnterApiKey);
        assert_eq!(
            required.error_message.as_deref(),
            Some("API key cannot be empty")
        );
    }

    #[test]
    fn eggpool_preset_keeps_host_port_tls_flow() {
        let dtos = vec![dto("eggpool", "proxy_preset", &["api_key", "bearer"], true)];
        let mut dialog = dialog_with(&dtos);
        assert!(dialog.advance_from_provider_selection());
        assert_eq!(dialog.step, ConnectStep::EnterHost);
        dialog.form_input = "127.0.0.1".to_string();
        dialog.cursor_pos = dialog.form_input.len();
        dialog.commit_form_input();
        dialog.form_input = "11300".to_string();
        dialog.cursor_pos = dialog.form_input.len();
        dialog.step = ConnectStep::EnterPort;
        dialog.commit_form_input();
        assert_eq!(dialog.host, "127.0.0.1");
        assert_eq!(dialog.port, "11300");
        dialog.step = ConnectStep::EnterHost;
        assert!(dialog.back_step());
        assert_eq!(dialog.step, ConnectStep::SelectProvider);
    }

    #[test]
    fn disabled_rows_are_visible_but_not_selectable() {
        let mut disabled = dto("future", "fixed", &["api_key"], false);
        disabled.connectable = false;
        let mut dialog = dialog_with(&[disabled]);
        assert!(!dialog.providers[0].is_selectable());
        assert!(!dialog.advance_from_provider_selection());
        assert_eq!(dialog.step, ConnectStep::SelectProvider);
        assert!(dialog.error_message.is_some());
    }

    /// `Enter` with nothing to select stores an error and returns, so the whole
    /// effect of the press is the paint. This is the property that was missing:
    /// the `SelectProvider` branch was the one render path that never read
    /// `error_message`, so the press left the frame identical and the key read
    /// as broken.
    #[test]
    fn enter_with_no_provider_paints_why_it_did_nothing() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        fn frame_text(dialog: &mut ConnectDialog) -> String {
            let theme = Arc::clone(&dialog.theme);
            let mut terminal = Terminal::new(TestBackend::new(80, 24)).expect("test terminal");
            terminal
                .draw(|frame| dialog.render(frame, frame.area(), &theme))
                .expect("draw connect dialog");
            terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|cell| cell.symbol().to_string())
                .collect()
        }

        let theme = Arc::new(Theme::dark());
        let mut dialog = ConnectDialog::new(Vec::new(), Arc::clone(&theme));
        let before = frame_text(&mut dialog);
        assert!(
            !before.contains("Select a provider"),
            "nothing has been refused yet, so nothing should be explained: {before}"
        );

        assert_eq!(
            dialog.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            None
        );
        assert_eq!(dialog.error_message.as_deref(), Some("Select a provider"));
        let after = frame_text(&mut dialog);
        assert!(
            after.contains("Select a provider"),
            "the refused press changed nothing a user can see: {after}"
        );
    }

    #[test]
    fn secret_is_masked_rendered_and_forgotten_on_clone() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let dtos = vec![dto("openai", "fixed", &["api_key"], false)];
        let mut dialog = dialog_with(&dtos);
        assert!(dialog.advance_from_provider_selection());
        let secret = "sk-connect-restoration-secret-1";
        let key = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE);
        let _ = key;
        for ch in secret.chars() {
            dialog.insert_char(ch);
        }
        assert_eq!(dialog.get_api_key(), secret);
        let clone = dialog.clone();
        assert!(clone.api_key_input.is_empty());
        // Rendered output masks the secret and never contains it.
        let backend = TestBackend::new(80, 24);
        let mut terminal = Terminal::new(backend).expect("test terminal");
        terminal
            .draw(|frame| {
                let theme = Arc::clone(&dialog.theme);
                dialog.render(frame, frame.area(), &theme);
            })
            .expect("draw connect dialog");
        let content: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol().to_string())
            .collect();
        assert!(
            !content.contains(secret),
            "rendered dialog must not contain the secret"
        );
        dialog.clear_secret();
        assert!(dialog.get_api_key().is_empty());
    }

    #[test]
    fn provider_filter_types_in_insert_and_selects_only_in_normal() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        fn press(dialog: &mut ConnectDialog, code: KeyCode) {
            dialog.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
        }

        fn rendered_text(dialog: &mut ConnectDialog) -> String {
            let theme = Arc::clone(&dialog.theme);
            let mut terminal = Terminal::new(TestBackend::new(120, 40)).expect("test terminal");
            terminal
                .draw(|frame| dialog.render(frame, frame.area(), &theme))
                .expect("draw connect dialog");
            terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|cell| cell.symbol().to_string())
                .collect()
        }

        let dtos = vec![
            dto("openai", "fixed", &["api_key"], false),
            dto("mistral", "fixed", &["api_key"], false),
            dto("anthropic", "fixed", &["api_key"], false),
        ];
        let mut dialog = dialog_with(&dtos);
        assert_eq!(dialog.filter.mode(), InputMode::Normal);
        let normal_text = rendered_text(&mut dialog);
        assert!(
            normal_text.contains("i to filter providers"),
            "{normal_text}"
        );
        assert!(normal_text.contains("NOR"), "{normal_text}");

        press(&mut dialog, KeyCode::Char('i'));
        for ch in "mis".chars() {
            press(&mut dialog, KeyCode::Char(ch));
        }
        assert_eq!(dialog.filter.mode(), InputMode::Insert);
        assert_eq!(dialog.filter.query(), "mis");
        assert_eq!(dialog.visible_provider_indices(), vec![1]);
        assert_eq!(dialog.selected, 1);
        let insert_text = rendered_text(&mut dialog);
        assert!(insert_text.contains("search mis_"), "{insert_text}");
        assert!(insert_text.contains("INS"), "{insert_text}");
        assert!(insert_text.contains("mistral display"), "{insert_text}");
        assert!(!insert_text.contains("openai display"), "{insert_text}");

        press(&mut dialog, KeyCode::Enter);
        assert_eq!(
            dialog.step,
            ConnectStep::SelectProvider,
            "Enter in INS is not confirmation"
        );
        assert_eq!(
            dialog.dialog_esc_disposition(),
            crate::components::component::DialogEscDisposition::PreserveInsert
        );
        press(&mut dialog, KeyCode::Esc);
        assert_eq!(dialog.filter.mode(), InputMode::Normal);
        assert_eq!(dialog.filter.query(), "mis", "Esc keeps the filter");
        assert_eq!(dialog.selected, 1);
        let normal_text = rendered_text(&mut dialog);
        assert!(normal_text.contains("NOR"), "{normal_text}");

        press(&mut dialog, KeyCode::Enter);
        assert_eq!(dialog.step, ConnectStep::EnterApiKey);
        assert_eq!(
            dialog.selected_entry().map(|entry| entry.id.as_str()),
            Some("mistral")
        );
    }

    #[test]
    fn empty_provider_filter_cannot_confirm_the_hidden_selection() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        let dtos = vec![dto("openai", "fixed", &["api_key"], false)];
        let mut dialog = dialog_with(&dtos);
        for key in [
            KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE),
        ] {
            dialog.handle_key(key);
        }
        assert!(dialog.visible_provider_indices().is_empty());
        dialog.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        dialog.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(dialog.step, ConnectStep::SelectProvider);
        assert_eq!(
            dialog.error_message.as_deref(),
            Some("No providers match the filter")
        );
    }

    #[test]
    fn provider_rows_hit_test_with_scroll() {
        let dtos = vec![
            dto("openai", "fixed", &["api_key"], false),
            dto("anthropic", "fixed", &["api_key"], false),
            dto("eggpool", "proxy_preset", &["api_key", "bearer"], true),
        ];
        let dialog = dialog_with(&dtos);
        // The first body row is now the filter; provider rows begin at row 2.
        assert_eq!(dialog.hit_test_provider_row(2), Some(0));
        assert_eq!(dialog.hit_test_provider_row(4), Some(0));
        assert_eq!(dialog.hit_test_provider_row(5), Some(1));
        assert_eq!(dialog.hit_test_provider_row(8), Some(2));
        assert_eq!(dialog.hit_test_provider_row(1), None);
        assert_eq!(dialog.hit_test_provider_row(100), None);
        assert_eq!(Component::hit_test(&dialog, 5), Some(1));
    }

    #[test]
    fn rotation_editor_closes_from_secret_entry() {
        let theme = Arc::new(Theme::dark());
        let mut dialog = ConnectDialog::new(
            vec![ProviderInfo::api_key("eggpool", "Eggpool", "Rotate", None)],
            theme,
        );
        dialog.set_rotation_target("connection-1".to_string(), 3);
        assert_eq!(dialog.step, ConnectStep::EnterApiKey);
        // Esc from the rotation secret entry closes instead of entering the
        // provisioning TLS flow.
        assert!(!dialog.back_step());
        assert!(dialog.get_api_key().is_empty());

        // Rotation always edits an existing credential, so a blank key is
        // refused even when the provider's create form accepts none.
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let theme = Arc::new(Theme::dark());
        let mut optional = ConnectDialog::new(
            vec![ProviderInfo {
                credential_required: false,
                ..ProviderInfo::api_key("ollama", "Ollama", "Local", None)
            }],
            theme,
        );
        optional.set_rotation_target("connection-2".to_string(), 1);
        optional.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(optional.step, ConnectStep::EnterApiKey);
        assert_eq!(
            optional.error_message.as_deref(),
            Some("API key cannot be empty")
        );
    }
}

#[cfg(test)]
mod connect_oauth_tests {
    use super::*;
    use crate::components::component::Component;
    use codegg_protocol::provider::ProviderSetupEntryDto;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn oauth_dto(id: &str, name: &str, auth_flow: &str) -> ProviderSetupEntryDto {
        ProviderSetupEntryDto {
            id: id.to_string(),
            display_name: name.to_string(),
            description: format!("{name} sign-in"),
            connectable: true,
            credential_kinds: vec!["bearer".to_string()],
            endpoint_policy: "fixed".to_string(),
            default_endpoint: None,
            requires_endpoint: false,
            env_var: None,
            credential_required: true,
            auth_flow: auth_flow.to_string(),
        }
    }

    fn oauth_dialog(auth_flow: &str) -> ConnectDialog {
        let theme = Arc::new(Theme::dark());
        let mut dialog = ConnectDialog::new_loading(Arc::clone(&theme));
        dialog.set_setup_entries(&[
            oauth_dto("chatgpt_oauth", "ChatGPT (OAuth)", "oauth_loopback"),
            oauth_dto("xai_oauth", "x.ai (OAuth)", "oauth_device"),
        ]);
        dialog.selected = dialog
            .providers
            .iter()
            .position(|provider| provider.auth_flow == auth_flow)
            .expect("oauth entry present");
        dialog
    }

    fn flow(state: OAuthFlowStateDto, provider_id: &str) -> ProviderOAuthFlowDto {
        ProviderOAuthFlowDto {
            flow_id: "oauth-flow-1".to_string(),
            provider_id: provider_id.to_string(),
            state,
            authorization_url: None,
            verification_uri: None,
            user_code: None,
            instructions: None,
            connection_id: None,
            error_code: None,
            error_message: None,
        }
    }

    fn rendered_text(dialog: &mut ConnectDialog, height: u16) -> String {
        let theme = Arc::clone(&dialog.theme);
        let mut terminal = Terminal::new(TestBackend::new(140, height)).expect("test terminal");
        terminal
            .draw(|frame| dialog.render(frame, frame.area(), &theme))
            .expect("draw connect dialog");
        terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol().to_string())
            .collect()
    }

    #[test]
    fn oauth_entries_skip_static_fields_and_review_shows_oauth_flow() {
        let enter = || KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);

        let mut session = oauth_dialog("oauth_loopback");
        let listed = rendered_text(&mut session, 30);
        assert!(listed.contains("OAuth: browser sign-in"), "{listed}");
        assert!(!listed.contains("API Key: Required"), "{listed}");

        assert!(session.advance_from_provider_selection());
        assert_eq!(session.step, ConnectStep::EnterDisplayName);
        assert_eq!(session.handle_key(enter()), None);
        assert_eq!(session.step, ConnectStep::SelectScope);
        assert_eq!(session.handle_key(enter()), None);
        assert_eq!(session.step, ConnectStep::Review);
        let review = rendered_text(&mut session, 30);
        assert!(review.contains("Auth: OAuth (browser sign-in)"), "{review}");
        assert!(!review.contains("Credential:"), "{review}");
        assert_eq!(session.handle_key(enter()), Some(TuiMsg::SubmitConnect));

        let mut device = oauth_dialog("oauth_device");
        let listed = rendered_text(&mut device, 30);
        assert!(listed.contains("OAuth: device code"), "{listed}");
        assert!(!listed.contains("API Key: Required"), "{listed}");
        assert!(device.advance_from_provider_selection());
        assert_eq!(device.step, ConnectStep::EnterDisplayName);
        device.handle_key(enter());
        device.handle_key(enter());
        assert_eq!(device.step, ConnectStep::Review);
        let review = rendered_text(&mut device, 30);
        assert!(review.contains("Auth: OAuth (device code)"), "{review}");
        assert!(!review.contains("Credential:"), "{review}");
    }

    #[test]
    fn pending_loopback_flow_renders_url_instructions_and_cancel_hint() {
        let mut dialog = oauth_dialog("oauth_loopback");
        let mut pending = flow(OAuthFlowStateDto::Pending, "chatgpt_oauth");
        pending.authorization_url = Some("https://auth.openai.com/oauth/authorize".to_string());
        pending.instructions = Some("Finish signing in in your browser.".to_string());
        dialog.move_to_oauth_waiting(pending);
        let text = rendered_text(&mut dialog, 30);
        assert!(text.contains("Connect to ChatGPT (OAuth)"), "{text}");
        assert!(
            text.contains("Open this URL in your browser to finish signing in:"),
            "{text}"
        );
        assert!(
            text.contains("https://auth.openai.com/oauth/authorize"),
            "{text}"
        );
        assert!(
            text.contains("Finish signing in in your browser."),
            "{text}"
        );
        assert!(text.contains("Waiting for sign-in to complete…"), "{text}");
        assert!(text.contains("cancel sign-in"), "{text}");
    }

    #[test]
    fn pending_device_flow_renders_verification_uri_code_and_instructions() {
        let mut dialog = oauth_dialog("oauth_device");
        let mut pending = flow(OAuthFlowStateDto::Pending, "xai_oauth");
        pending.verification_uri = Some("https://accounts.x.ai/device".to_string());
        pending.user_code = Some("ABCD-1234".to_string());
        pending.instructions = Some("Enter the code on the x.ai device page.".to_string());
        dialog.move_to_oauth_waiting(pending);
        let text = rendered_text(&mut dialog, 30);
        assert!(text.contains("Connect to x.ai (OAuth)"), "{text}");
        assert!(
            text.contains("Verification URL: https://accounts.x.ai/device"),
            "{text}"
        );
        assert!(text.contains("Code: ABCD-1234"), "{text}");
        assert!(
            text.contains("Enter the code on the x.ai device page."),
            "{text}"
        );
        assert!(text.contains("Waiting for sign-in to complete…"), "{text}");
    }

    #[test]
    fn completed_flow_renders_ready_connection_and_closes_on_escape() {
        let mut dialog = oauth_dialog("oauth_loopback");
        let mut completed = flow(OAuthFlowStateDto::Completed, "chatgpt_oauth");
        completed.connection_id = Some("conn-chatgpt-1".to_string());
        dialog.move_to_oauth_waiting(completed);
        assert!(!dialog.oauth_flow_pending());
        let text = rendered_text(&mut dialog, 30);
        assert!(
            text.contains("Sign-in complete. The provider connection is ready."),
            "{text}"
        );
        assert!(text.contains("Connection: conn-chatgpt-1"), "{text}");
        assert!(text.contains("Press Esc to close."), "{text}");
        assert_eq!(
            dialog.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            Some(TuiMsg::CloseDialog)
        );
    }

    #[test]
    fn failed_cancelled_and_expired_flows_are_visible_terminal_states() {
        let esc = || KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);

        let mut failed_dialog = oauth_dialog("oauth_device");
        let mut failed = flow(OAuthFlowStateDto::Failed, "xai_oauth");
        failed.error_code = Some("invalid_grant".to_string());
        failed.error_message = Some("OAuth endpoint returned HTTP 400 (invalid_grant)".to_string());
        failed_dialog.move_to_oauth_waiting(failed);
        assert!(!failed_dialog.oauth_flow_pending());
        let text = rendered_text(&mut failed_dialog, 30);
        assert!(text.contains("Sign-in failed."), "{text}");
        assert!(
            text.contains("OAuth endpoint returned HTTP 400 (invalid_grant)"),
            "{text}"
        );
        assert!(text.contains("Code: invalid_grant"), "{text}");
        assert!(
            text.contains("Press Esc to close, then start /connect again."),
            "{text}"
        );
        assert_eq!(failed_dialog.handle_key(esc()), Some(TuiMsg::CloseDialog));

        let mut cancelled_dialog = oauth_dialog("oauth_loopback");
        cancelled_dialog.move_to_oauth_waiting(flow(OAuthFlowStateDto::Cancelled, "chatgpt_oauth"));
        let text = rendered_text(&mut cancelled_dialog, 30);
        assert!(
            text.contains("Sign-in cancelled. No connection was created."),
            "{text}"
        );
        assert!(text.contains("Press Esc to close."), "{text}");
        assert_eq!(
            cancelled_dialog.handle_key(esc()),
            Some(TuiMsg::CloseDialog)
        );

        let mut expired_dialog = oauth_dialog("oauth_device");
        let mut expired = flow(OAuthFlowStateDto::Expired, "xai_oauth");
        expired.error_message = Some("Device code expired".to_string());
        expired_dialog.move_to_oauth_waiting(expired);
        assert!(!expired_dialog.oauth_flow_pending());
        let text = rendered_text(&mut expired_dialog, 30);
        assert!(
            text.contains("Sign-in expired. Start a new sign-in from /connect."),
            "{text}"
        );
        assert!(text.contains("Device code expired"), "{text}");
        assert_eq!(expired_dialog.handle_key(esc()), Some(TuiMsg::CloseDialog));
    }

    #[test]
    fn escape_cancels_a_pending_flow_immediately_then_closes() {
        let esc = || KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);

        let mut dialog = oauth_dialog("oauth_device");
        dialog.move_to_oauth_waiting(flow(OAuthFlowStateDto::Starting, "xai_oauth"));
        assert_eq!(
            dialog.handle_key(esc()),
            Some(TuiMsg::CancelOAuthConnect {
                flow_id: "oauth-flow-1".to_string()
            })
        );
        assert_eq!(
            dialog.oauth_flow.as_ref().map(|flow| flow.state),
            Some(OAuthFlowStateDto::Cancelled)
        );
        assert!(!dialog.oauth_flow_pending());
        let text = rendered_text(&mut dialog, 30);
        assert!(
            text.contains("Sign-in cancelled. No connection was created."),
            "{text}"
        );
        assert!(text.contains("Press Esc to close."), "{text}");
        assert_eq!(dialog.handle_key(esc()), Some(TuiMsg::CloseDialog));

        let mut pending_dialog = oauth_dialog("oauth_loopback");
        pending_dialog.move_to_oauth_waiting(flow(OAuthFlowStateDto::Pending, "chatgpt_oauth"));
        assert_eq!(
            pending_dialog.handle_key(esc()),
            Some(TuiMsg::CancelOAuthConnect {
                flow_id: "oauth-flow-1".to_string()
            })
        );
        assert!(
            !pending_dialog.back_step(),
            "a pending OAuth sign-in never navigates back"
        );
        assert_eq!(pending_dialog.step, ConnectStep::OAuthWaiting);
    }

    #[test]
    fn flow_snapshots_apply_only_to_the_matching_waiting_flow() {
        let mut dialog = oauth_dialog("oauth_device");
        let mut pending = flow(OAuthFlowStateDto::Pending, "xai_oauth");
        pending.authorization_url = Some("https://auth.x.ai/device".to_string());
        dialog.apply_oauth_flow(pending.clone());
        assert_eq!(dialog.step, ConnectStep::SelectProvider, "not waiting yet");
        assert!(dialog.oauth_flow.is_none());

        dialog.move_to_oauth_waiting(flow(OAuthFlowStateDto::Starting, "xai_oauth"));
        let mut foreign = pending.clone();
        foreign.flow_id = "other-flow".to_string();
        dialog.apply_oauth_flow(foreign);
        assert_eq!(
            dialog.oauth_flow.as_ref().map(|flow| flow.state),
            Some(OAuthFlowStateDto::Starting),
            "a snapshot for another flow is ignored"
        );

        dialog.apply_oauth_flow(pending);
        assert_eq!(
            dialog.oauth_flow.as_ref().map(|flow| flow.state),
            Some(OAuthFlowStateDto::Pending)
        );
        assert_eq!(
            dialog
                .oauth_flow
                .as_ref()
                .and_then(|flow| flow.authorization_url.as_deref()),
            Some("https://auth.x.ai/device")
        );

        let mut completed = flow(OAuthFlowStateDto::Completed, "xai_oauth");
        completed.connection_id = Some("conn-xai-9".to_string());
        dialog.apply_oauth_flow(completed);
        assert!(!dialog.oauth_flow_pending());
        dialog.cancel_oauth();
        assert_eq!(
            dialog.oauth_flow.as_ref().map(|flow| flow.state),
            Some(OAuthFlowStateDto::Completed),
            "cancelling a terminal flow leaves the completed result visible"
        );
    }
}

#[cfg(test)]
mod dialog_frame {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    /// The box's own rows, painted into exactly the rect the host places it in.
    fn frame_rows(dialog: &mut ConnectDialog, rect: Rect, theme: &Arc<Theme>) -> Vec<String> {
        // Paint at the origin: `rect` arrives centred, so a buffer of its own
        // size plus its own `x`/`y` would clip the box it is meant to hold.
        let placed = Rect::new(0, 0, rect.width, rect.height);
        let mut terminal =
            Terminal::new(TestBackend::new(placed.width, placed.height)).expect("test terminal");
        terminal
            .draw(|frame| Component::render(dialog, frame, placed, theme))
            .expect("draw");
        (0..rect.height)
            .map(|y| {
                (0..rect.width)
                    .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                    .collect()
            })
            .collect()
    }

    #[test]
    fn every_connect_step_carries_its_verbs_on_the_bottom_edge() {
        let theme = Arc::new(Theme::dark());
        let mut dialog = ConnectDialog::new(Vec::new(), Arc::clone(&theme));
        let screen = Rect::new(0, 0, 120, 40);
        let rect =
            crate::components::dialog_size::clamp_area(dialog.preferred_area(screen), screen);
        let rows = frame_rows(&mut dialog, rect, &theme);

        let last = rows.last().expect("the box paints at least one row");
        assert!(
            last.contains("Enter choose"),
            "the provider step's verbs must be on the bottom edge: {last:?}"
        );
        assert!(
            last.starts_with('└') && last.ends_with('┘'),
            "the hint row must be the box's bottom edge: {last:?}"
        );
        assert!(
            rows[..rows.len() - 1]
                .iter()
                .all(|row| !row.contains("Enter choose")),
            "a body row still carries the verbs: {rows:#?}"
        );

        dialog.step = ConnectStep::EnterDisplayName;
        let form_rows = frame_rows(&mut dialog, rect, &theme);
        let last = form_rows.last().expect("the box paints at least one row");
        assert!(
            last.contains("Backspace delete"),
            "the form step's verbs must reach the bottom edge: {last:?}"
        );
        assert!(
            form_rows[..form_rows.len() - 1]
                .iter()
                .all(|row| !row.contains("Backspace delete")),
            "a form body row still carries the verbs: {form_rows:#?}"
        );
    }
}
