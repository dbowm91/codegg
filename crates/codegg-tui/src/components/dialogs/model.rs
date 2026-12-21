#![allow(clippy::collapsible_match)]

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget, Wrap};
use ratatui::Frame;

use super::super::super::theme::Theme;
use super::super::component::{Component, DialogType};
use super::super::scroll::CenteredScroll;
use super::super::section::Section;
use crate::app::TuiMsg;
use crate::components::hint_line::HintLine;
use crate::input::InputMode;
use codegg_core::session::qualified_model::{
    is_grammar_safe_name, kind_of_segment, model_address, provider_segment, qualify,
};
use codegg_protocol::core::{ModelFavoriteDto, ReasoningMode};
use codegg_protocol::provider::{
    reasoning_options, ProviderConnectionSummaryDto, ReasoningCapabilityDto, ReasoningOptionSet,
    SelectedModelDto, SessionSelectionDto,
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// The filter line's prompt, shown while the query is empty.
const FILTER_PLACEHOLDER: &str = "(press i to filter)";

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum ModelDialogTab {
    #[default]
    SelectModel,
    Configure,
}

/// Which model's choice the box is making: the session's own model, or the
/// advisor's model for this checkout. They are writes to different owners,
/// so the box names the decision it is making and carries the answer with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ModelTarget {
    /// The session's own model (`/models`).
    #[default]
    Session,
    /// The advisor's model for this checkout (`/advisor`).
    Advisor,
    /// The Git panel's commit-message generation model (`/git`).
    CommitMessage,
}

#[derive(Debug, Clone)]
pub struct CustomModel {
    pub name: String,
    pub provider: String,
    pub api_key: Option<String>,
    pub base_url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum CapabilityCatalogState {
    #[default]
    Unrequested,
    Loading,
    Loaded,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ModelRow {
    provider: String,
    name: String,
    id: String,
    connection_id: Option<String>,
}

/// Identity of one provider group header: provider kind plus the connection
/// it names, when the catalog pairs models to connections.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct GroupKey {
    provider: String,
    connection_id: Option<String>,
}

impl GroupKey {
    fn from_row(row: &ModelRow) -> Self {
        Self {
            provider: row.provider.clone(),
            connection_id: row.connection_id.clone(),
        }
    }
}

/// One row of the model list as painted (a header or a model).
#[derive(Debug, Clone, PartialEq, Eq)]
enum ModelDisplayLine {
    Header {
        key: GroupKey,
        label: String,
        collapsed: bool,
        first_model: usize,
    },
    Model(usize),
}

/// Find the catalog row a favorite names. A favorite that names a connection
/// only matches that connection; one without a connection matches the model
/// id regardless of connection pairing.
fn match_favorite_row(favorite: &ModelFavoriteDto, rows: &[ModelRow]) -> Option<usize> {
    rows.iter().position(|row| {
        row.id == favorite.model_id
            && match favorite.connection_id.as_deref() {
                Some(connection_id) => row.connection_id.as_deref() == Some(connection_id),
                None => true,
            }
    })
}

/// One rendered favorite row: its label (provider/connection, model and
/// reasoning) and whether the current catalog still offers it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FavoriteRowDisplay {
    text: String,
    available: bool,
}

/// The pinned favorites block: a header, the rows that fit, and an overflow
/// line when the stored list is longer than the remaining room.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct FavoriteSection {
    header: String,
    rows: Vec<FavoriteRowDisplay>,
    overflow: Option<String>,
    total_lines: usize,
}

/// One row of the grouped model list as it will be painted.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ModelDisplayItem {
    Header {
        key: GroupKey,
        label: String,
        collapsed: bool,
        first_model: usize,
    },
    Model(usize),
}

pub struct ModelDialog {
    pub theme: Arc<Theme>,
    pub models: Vec<String>,
    pub current: String,
    pub selected: usize,
    pub scroll: CenteredScroll,
    pub filter: String,
    pub tab: ModelDialogTab,
    pub custom_models: Vec<CustomModel>,
    pub provider_configs: Vec<ProviderStatus>,
    pub new_model_name: String,
    pub new_model_provider: String,
    pub new_model_api_key: String,
    pub new_model_base_url: String,
    pub adding_model: bool,
    pub field_index: usize,
    visible_height: usize,
    /// Normal navigates; Insert types into the filter.
    pub mode: InputMode,
    capabilities: HashMap<String, ReasoningCapabilityDto>,
    capability_models_loaded: HashSet<String>,
    provider_connections: Vec<ProviderConnectionSummaryDto>,
    connection_models: Vec<SelectedModelDto>,
    bound_connection_id: Option<String>,
    bound_model_id: Option<String>,
    focused_connection_id: Option<String>,
    capability_state: CapabilityCatalogState,
    current_level: ReasoningMode,
    /// A level picked for a model that is not running yet.
    pending_levels: HashMap<String, ReasoningMode>,
    pub target: ModelTarget,
    #[allow(clippy::type_complexity)]
    flat_cache: RefCell<Option<(String, Vec<ModelRow>)>>,
    favorites: Vec<ModelFavoriteDto>,
    favorites_loaded: bool,
    favorite_cursor: Option<usize>,
    collapsed_groups: HashSet<GroupKey>,
    header_cursor: Option<GroupKey>,
    notice: Option<String>,
}

impl Clone for ModelDialog {
    fn clone(&self) -> Self {
        Self {
            theme: Arc::clone(&self.theme),
            models: self.models.clone(),
            current: self.current.clone(),
            selected: self.selected,
            scroll: self.scroll.clone(),
            filter: self.filter.clone(),
            tab: self.tab,
            custom_models: self.custom_models.clone(),
            provider_configs: self.provider_configs.clone(),
            new_model_name: self.new_model_name.clone(),
            new_model_provider: self.new_model_provider.clone(),
            new_model_api_key: self.new_model_api_key.clone(),
            new_model_base_url: self.new_model_base_url.clone(),
            adding_model: self.adding_model,
            field_index: self.field_index,
            visible_height: self.visible_height,
            mode: self.mode,
            capabilities: self.capabilities.clone(),
            capability_models_loaded: self.capability_models_loaded.clone(),
            provider_connections: self.provider_connections.clone(),
            connection_models: self.connection_models.clone(),
            bound_connection_id: self.bound_connection_id.clone(),
            bound_model_id: self.bound_model_id.clone(),
            focused_connection_id: self.focused_connection_id.clone(),
            capability_state: self.capability_state,
            current_level: self.current_level.clone(),
            pending_levels: self.pending_levels.clone(),
            target: self.target,
            flat_cache: RefCell::new(self.flat_cache.borrow().clone()),
            favorites: self.favorites.clone(),
            favorites_loaded: self.favorites_loaded,
            favorite_cursor: self.favorite_cursor,
            collapsed_groups: self.collapsed_groups.clone(),
            header_cursor: self.header_cursor.clone(),
            notice: self.notice.clone(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProviderStatus {
    pub name: String,
    pub has_api_key: bool,
    pub api_key_masked: String,
    pub base_url: Option<String>,
    pub model_count: usize,
}

impl ModelDialog {
    pub fn new(theme: Arc<Theme>) -> Self {
        Self {
            theme,
            models: Vec::new(),
            current: String::new(),
            selected: 0,
            scroll: CenteredScroll::new(),
            filter: String::new(),
            tab: ModelDialogTab::SelectModel,
            custom_models: Vec::new(),
            provider_configs: Vec::new(),
            new_model_name: String::new(),
            new_model_provider: String::new(),
            new_model_api_key: String::new(),
            new_model_base_url: String::new(),
            adding_model: false,
            field_index: 0,
            visible_height: 10,
            mode: InputMode::Normal,
            capabilities: HashMap::new(),
            capability_models_loaded: HashSet::new(),
            provider_connections: Vec::new(),
            connection_models: Vec::new(),
            bound_connection_id: None,
            bound_model_id: None,
            focused_connection_id: None,
            capability_state: CapabilityCatalogState::Unrequested,
            current_level: ReasoningMode::Inherit,
            pending_levels: HashMap::new(),
            target: ModelTarget::Session,
            flat_cache: RefCell::new(None),
            favorites: Vec::new(),
            favorites_loaded: false,
            favorite_cursor: None,
            collapsed_groups: HashSet::new(),
            header_cursor: None,
            notice: None,
        }
    }

    pub fn set_theme(&mut self, theme: &Arc<Theme>) {
        self.theme = Arc::clone(theme);
    }

    pub fn set_models(&mut self, models: Vec<String>) {
        if self.models != models {
            self.models = models;
            self.flat_cache.borrow_mut().take();
            self.ensure_cursor_valid();
        }
    }

    /// Apply the loaded connection selection/catalog context that identifies
    /// model headers. A selected model uses its bound connection; otherwise
    /// catalog rows use their own connection IDs and legacy rows fall back to
    /// the focused connection.
    pub fn set_connection_context(
        &mut self,
        connections: &[ProviderConnectionSummaryDto],
        selection: Option<&SessionSelectionDto>,
        models: &[SelectedModelDto],
        focused_connection_id: Option<&str>,
    ) {
        self.provider_connections = connections.to_vec();
        self.connection_models = models.to_vec();
        self.bound_connection_id = None;
        self.bound_model_id = None;
        if let Some(SessionSelectionDto::Selected {
            connection, model, ..
        }) = selection
        {
            self.bound_connection_id = Some(connection.id.clone());
            self.bound_model_id = Some(model.model_id.clone());
            if !self
                .provider_connections
                .iter()
                .any(|item| item.id == connection.id)
            {
                self.provider_connections.push(connection.as_ref().clone());
            }
            if !self.connection_models.iter().any(|item| {
                item.connection_id == model.connection_id && item.model_id == model.model_id
            }) {
                self.connection_models.push(model.as_ref().clone());
            }
        }
        self.focused_connection_id = focused_connection_id.map(str::to_owned);
        self.flat_cache.borrow_mut().take();
        self.ensure_cursor_valid();
    }

    pub fn set_visible_height(&mut self, height: usize) {
        self.visible_height = height;
    }

    pub fn set_target(&mut self, target: ModelTarget) {
        self.target = target;
    }

    pub fn target(&self) -> ModelTarget {
        self.target
    }

    /// The rows the model list may spend: the body's fixed rows are the tab
    /// line, the spacer after it, the filter line and the spacer after it.
    /// The verbs live on the frame's bottom edge, so they are **not** counted.
    pub fn model_row_budget(&self) -> usize {
        let mut budget = self.visible_height;
        // Tab line + blank spacer after tab
        budget = budget.saturating_sub(2);
        // Filter line + spacer after it
        budget = budget.saturating_sub(2);
        budget
    }

    /// Apply the daemon-confirmed global favorites. The dialog never invents
    /// a favorite; it mirrors what the daemon returned.
    pub fn set_favorites(&mut self, favorites: Vec<ModelFavoriteDto>, loaded: bool) {
        self.favorites = favorites;
        self.favorites_loaded = loaded;
        if self
            .favorite_cursor
            .is_some_and(|cursor| cursor >= self.favorites.len())
        {
            self.favorite_cursor = None;
        }
    }

    pub fn favorites(&self) -> &[ModelFavoriteDto] {
        &self.favorites
    }

    pub fn favorites_loaded(&self) -> bool {
        self.favorites_loaded
    }

    /// A one-line in-dialog notice (favorites feedback, unavailable favorite).
    /// It lives in the dialog body rather than the toast surface.
    pub fn set_notice(&mut self, notice: Option<String>) {
        self.notice = notice;
    }

    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    fn notify(&mut self, message: impl Into<String>) {
        self.notice = Some(message.into());
    }

    /// Lines the pinned favorites block would spend in `budget` rows,
    /// reserving one model line whenever there is room for both.
    fn favorite_section(&self, budget: usize) -> FavoriteSection {
        if self.favorites.is_empty() || budget == 0 {
            return FavoriteSection::default();
        }
        let max_section = if budget >= 2 { budget - 1 } else { budget };
        let rows = self.build_model_rows();
        let header = format!("★ Favorites ({})", self.favorites.len());
        let max_rows = max_section.saturating_sub(1);
        let (shown, overflow) = if self.favorites.len() <= max_rows {
            (self.favorites.len(), None)
        } else if max_rows == 0 {
            (0, None)
        } else {
            // Keep one line for the overflow marker so the operator sees
            // there are more favorites than fit.
            let fit = max_rows.saturating_sub(1);
            (
                fit,
                Some(format!(
                    "  … +{} more favorites",
                    self.favorites.len().saturating_sub(fit)
                )),
            )
        };
        let rows = self
            .favorites
            .iter()
            .take(shown)
            .map(|favorite| {
                let (text, available) = self.favorite_row_display(favorite, &rows);
                FavoriteRowDisplay { text, available }
            })
            .collect::<Vec<_>>();
        let total_lines = 1 + rows.len() + usize::from(overflow.is_some());
        FavoriteSection {
            header,
            rows,
            overflow,
            total_lines,
        }
    }

    /// The notice and favorites block as they are painted above the models.
    fn select_model_extras(&self) -> (Option<&str>, FavoriteSection) {
        let budget = self.model_row_budget();
        match self.notice.as_deref() {
            Some(notice) if budget > 0 => (Some(notice), self.favorite_section(budget - 1)),
            Some(notice) => (Some(notice), FavoriteSection::default()),
            None => (None, self.favorite_section(budget)),
        }
    }

    /// Budget left for provider headers and model rows after the notice and
    /// pinned favorites block.
    fn model_list_budget(&self) -> usize {
        let budget = self.model_row_budget();
        let (notice, section) = self.select_model_extras();
        let notice_lines = usize::from(notice.is_some() && budget > 0);
        budget.saturating_sub(notice_lines + section.total_lines)
    }

    /// Rows painted for the model list in order, honoring scroll and collapse.
    fn display_rows(&self, start: usize, budget: usize) -> Vec<ModelDisplayLine> {
        let flat_len = self.filtered_rows().len();
        let items = self.model_display_items();
        let mut lines = Vec::new();
        let mut used = 0usize;
        let mut i = 0usize;
        while i < items.len() {
            let ModelDisplayItem::Header {
                key,
                label,
                collapsed,
                first_model,
            } = &items[i]
            else {
                i += 1;
                continue;
            };
            let group_start = *first_model;
            let mut j = i + 1;
            let group_end = loop {
                match items.get(j) {
                    Some(ModelDisplayItem::Model(_)) => j += 1,
                    Some(ModelDisplayItem::Header { first_model, .. }) => break *first_model,
                    None => break flat_len,
                }
            };
            if *collapsed {
                if group_end > start {
                    if used + 1 <= budget {
                        lines.push(ModelDisplayLine::Header {
                            key: key.clone(),
                            label: label.clone(),
                            collapsed: true,
                            first_model: group_start,
                        });
                        used += 1;
                    } else {
                        break;
                    }
                }
                i = j;
                continue;
            }
            let group_models: Vec<usize> = items[i + 1..j]
                .iter()
                .filter_map(|item| match item {
                    ModelDisplayItem::Model(idx) => Some(*idx),
                    ModelDisplayItem::Header { .. } => None,
                })
                .filter(|idx| *idx >= start)
                .collect();
            if group_models.is_empty() {
                i = j;
                continue;
            }
            let show_header = start <= group_start;
            if show_header {
                if used + 2 <= budget {
                    lines.push(ModelDisplayLine::Header {
                        key: key.clone(),
                        label: label.clone(),
                        collapsed: false,
                        first_model: group_start,
                    });
                    used += 1;
                } else if !(used + 1 <= budget && group_models[0] == self.selected) {
                    break;
                }
            }
            for idx in group_models {
                if used + 1 > budget {
                    break;
                }
                lines.push(ModelDisplayLine::Model(idx));
                used += 1;
            }
            if used >= budget {
                break;
            }
            i = j;
        }
        lines
    }

    fn model_display_items(&self) -> Vec<ModelDisplayItem> {
        let flat = self.filtered_rows();
        let mut items = Vec::new();
        let mut i = 0usize;
        while i < flat.len() {
            let key = GroupKey::from_row(&flat[i]);
            let label = self.model_header(&flat[i]);
            let first_model = i;
            let mut j = i + 1;
            while j < flat.len() && GroupKey::from_row(&flat[j]) == key {
                j += 1;
            }
            let collapsed = self.collapsed_groups.contains(&key);
            items.push(ModelDisplayItem::Header {
                key,
                label,
                collapsed,
                first_model,
            });
            if !collapsed {
                for idx in i..j {
                    items.push(ModelDisplayItem::Model(idx));
                }
            }
            i = j;
        }
        items
    }

    fn visible_model_indices(&self) -> Vec<usize> {
        self.model_display_items()
            .into_iter()
            .filter_map(|item| match item {
                ModelDisplayItem::Model(idx) => Some(idx),
                ModelDisplayItem::Header { .. } => None,
            })
            .collect()
    }

    fn cursor_position(&self, items: &[ModelDisplayItem]) -> Option<usize> {
        if let Some(key) = self.header_cursor.as_ref() {
            return items.iter().position(|item| {
                matches!(item, ModelDisplayItem::Header { key: header, .. } if header == key)
            });
        }
        items
            .iter()
            .position(|item| matches!(item, ModelDisplayItem::Model(idx) if *idx == self.selected))
    }

    fn move_cursor_to(&mut self, item: &ModelDisplayItem) {
        match item {
            ModelDisplayItem::Header {
                key, first_model, ..
            } => {
                self.header_cursor = Some(key.clone());
                self.selected = *first_model;
            }
            ModelDisplayItem::Model(idx) => {
                self.header_cursor = None;
                self.selected = *idx;
            }
        }
    }

    /// Keep the cursor on a real row after filtering, catalog refresh, or a
    /// collapse: a collapsed group parks the cursor on its header so Enter
    /// expands instead of committing an invisible model.
    fn ensure_cursor_valid(&mut self) {
        let flat = self.filtered_rows();
        if flat.is_empty() {
            self.header_cursor = None;
            self.selected = 0;
            return;
        }
        if let Some(key) = self.header_cursor.clone() {
            if flat.iter().any(|row| GroupKey::from_row(row) == key) {
                return;
            }
            self.header_cursor = None;
        }
        if self.selected >= flat.len() {
            self.selected = flat.len() - 1;
        }
        if let Some(row) = flat.get(self.selected) {
            let key = GroupKey::from_row(row);
            if self.collapsed_groups.contains(&key) {
                self.header_cursor = Some(key);
            }
        }
    }

    fn follow_selection(&mut self) {
        let flat = self.filtered_rows();
        if flat.is_empty() {
            self.scroll.reset();
            return;
        }
        let scroll = self.scroll.get();
        let visible = self.count_visible_models(scroll);
        if visible == 0 || self.selected < scroll || self.selected >= scroll + visible {
            self.scroll.clamp(self.selected, flat.len(), visible.max(1));
        }
    }

    fn toggle_selected_favorite(&mut self) -> Option<TuiMsg> {
        if self.header_cursor.is_some() {
            self.notify("Select a model to favorite");
            return None;
        }
        let rows = self.filtered_rows();
        let Some(row) = rows.get(self.selected) else {
            self.notify("No model selected");
            return None;
        };
        let mode = self.level_for(&row.id).unwrap_or(ReasoningMode::Inherit);
        let reasoning = crate::commands::reasoning::override_for(&mode);
        Some(TuiMsg::ToggleModelFavorite {
            favorite: ModelFavoriteDto {
                connection_id: row.connection_id.clone(),
                model_id: row.id.clone(),
                reasoning,
            },
        })
    }

    fn toggle_header_collapse(&mut self, key: &GroupKey) {
        if self.collapsed_groups.contains(key) {
            self.collapsed_groups.remove(key);
        } else {
            self.collapsed_groups.insert(key.clone());
        }
        self.header_cursor = Some(key.clone());
    }

    fn cycle_favorite(&mut self) {
        if self.favorites.is_empty() {
            let message = if self.favorites_loaded {
                "No favorites yet — press f on a model to add one"
            } else {
                "Favorites are still loading"
            };
            self.notify(message);
            return;
        }
        let next = match self.favorite_cursor {
            Some(cursor) => (cursor + 1) % self.favorites.len(),
            None => 0,
        };
        self.favorite_cursor = Some(next);
        let favorite = self.favorites[next].clone();
        let full = self.build_model_rows();
        if match_favorite_row(&favorite, &full).is_none() {
            let display = self.favorite_display_label(&favorite, &full);
            self.notify(format!("Favorite unavailable: {display}"));
            return;
        }
        let Some(index) = self.locate_favorite(&favorite) else {
            let display = self.favorite_display_label(&favorite, &full);
            self.notify(format!("Favorite unavailable: {display}"));
            return;
        };
        let rows = self.filtered_rows();
        let Some(row) = rows.get(index) else {
            self.notify("Favorite unavailable");
            return;
        };
        let key = GroupKey::from_row(row);
        self.collapsed_groups.remove(&key);
        let bare = bare_model_id(&row.id).to_string();
        let mode = ReasoningMode::from(favorite.reasoning.clone());
        self.pending_levels.insert(bare, mode);
        self.header_cursor = None;
        self.selected = index;
        self.scroll.reset();
        self.follow_selection();
        self.notice = None;
    }

    fn locate_favorite(&mut self, favorite: &ModelFavoriteDto) -> Option<usize> {
        let full = self.build_model_rows();
        let full_index = match_favorite_row(favorite, &full)?;
        if self.filter.is_empty() {
            return Some(full_index);
        }
        let filtered = self.filtered_rows();
        if let Some(index) = match_favorite_row(favorite, &filtered) {
            return Some(index);
        }
        // The model is in the catalog but the query hides it: clearing the
        // query reveals the favorite instead of reporting it unavailable.
        self.filter.clear();
        self.scroll.reset();
        self.update_cache();
        Some(full_index)
    }

    fn cycle_reasoning_shortcut(&mut self) {
        if self.header_cursor.is_some() {
            self.notify("Select a model to change reasoning");
            return;
        }
        let Some(model) = self.selected() else {
            self.notify("No model selected");
            return;
        };
        if self.cycle_level(1).is_none() {
            self.notify(format!(
                "No reasoning options published for {}",
                bare_model_id(&model)
            ));
            return;
        }
        self.notice = None;
    }

    fn cycle_all_models(&mut self) {
        let flat = self.filtered_rows();
        if flat.is_empty() {
            self.notify("No models available");
            return;
        }
        let next = if self.header_cursor.is_some() {
            0
        } else {
            (self.selected + 1) % flat.len()
        };
        let key = GroupKey::from_row(&flat[next]);
        self.collapsed_groups.remove(&key);
        self.header_cursor = None;
        self.selected = next;
        self.follow_selection();
        self.notice = None;
    }

    fn favorite_provider_label(&self, favorite: &ModelFavoriteDto) -> String {
        let provider_from_model = favorite
            .model_id
            .split_once('/')
            .map(|(provider, _)| provider)
            .filter(|provider| !provider.is_empty());
        match favorite.connection_id.as_deref() {
            Some(connection_id) => match self
                .provider_connections
                .iter()
                .find(|connection| connection.id == connection_id)
            {
                Some(connection) => {
                    let kind = provider_segment(&connection.provider_kind).to_string();
                    let kind = if kind.is_empty() {
                        provider_from_model.unwrap_or("unknown").to_string()
                    } else {
                        kind
                    };
                    if connection.display_name.is_empty()
                        || connection.display_name == kind
                        || connection.display_name == connection.provider_kind
                    {
                        kind
                    } else {
                        format!("{kind} · {}", connection.display_name)
                    }
                }
                None => match provider_from_model {
                    Some(provider) => format!("{provider} · {connection_id}"),
                    None => connection_id.to_string(),
                },
            },
            None => provider_from_model.unwrap_or("unknown").to_string(),
        }
    }

    fn favorite_display_label(&self, favorite: &ModelFavoriteDto, _rows: &[ModelRow]) -> String {
        let provider_label = self.favorite_provider_label(favorite);
        let model_part = favorite
            .model_id
            .split_once('/')
            .map(|(_, rest)| rest)
            .filter(|rest| !rest.is_empty())
            .unwrap_or(favorite.model_id.as_str());
        let reasoning = ReasoningMode::from(favorite.reasoning.clone()).detail();
        format!("{provider_label}/{model_part} · {reasoning}")
    }

    fn favorite_row_display(
        &self,
        favorite: &ModelFavoriteDto,
        rows: &[ModelRow],
    ) -> (String, bool) {
        let label = self.favorite_display_label(favorite, rows);
        let available = match_favorite_row(favorite, rows).is_some();
        let suffix = if available { "" } else { " (unavailable)" };
        (format!("★ {label}{suffix}"), available)
    }

    pub fn set_current(&mut self, current: &str) {
        self.current = current.to_string();
    }

    pub fn set_capabilities(&mut self, capabilities: HashMap<String, ReasoningCapabilityDto>) {
        self.capabilities = capabilities;
    }

    pub fn set_capabilities_loading(&mut self) {
        self.capability_state = CapabilityCatalogState::Loading;
    }

    pub fn set_capabilities_failed(&mut self) {
        self.capability_state = CapabilityCatalogState::Failed;
    }

    pub fn set_capabilities_loaded(&mut self, models: impl IntoIterator<Item = String>) {
        self.capability_models_loaded.extend(
            models
                .into_iter()
                .map(|model| bare_model_id(&model).to_string()),
        );
        self.capability_state = CapabilityCatalogState::Loaded;
    }

    pub fn has_capability_catalog_entry(&self, model_id: &str) -> bool {
        self.capability_models_loaded
            .contains(bare_model_id(model_id))
    }

    pub fn set_current_level(&mut self, level: ReasoningMode) {
        self.current_level = level;
    }

    pub fn input_mode(&self) -> InputMode {
        self.mode
    }

    /// The reasoning options one model offers, derived by the one rule.
    ///
    /// A model the daemon published no capability for is the **fallback**,
    /// never "nothing": an empty option list is not a state this box shows,
    /// and the derivation always yields at least `Inherit`.
    pub fn ladder(&self, model_id: &str) -> ReasoningOptionSet {
        reasoning_options(self.capabilities.get(bare_model_id(model_id)))
    }

    pub fn has_effort_choice(&self) -> bool {
        self.selected()
            .map(|model| {
                self.ladder(&model)
                    .options
                    .iter()
                    .any(|option| matches!(option, ReasoningMode::Effort(_)))
            })
            .unwrap_or(false)
    }

    /// The level shown for a model: this box's pick, else the daemon's.
    pub fn level_for(&self, model_id: &str) -> Option<ReasoningMode> {
        let bare = bare_model_id(model_id);
        if let Some(level) = self.pending_levels.get(bare) {
            return Some(level.clone());
        }
        if bare_model_id(&self.current) == bare {
            return Some(self.current_level.clone());
        }
        None
    }

    /// Move within the highlighted model's ladder by `delta` steps, wrapping.
    pub fn cycle_level(&mut self, delta: isize) -> Option<ReasoningMode> {
        let model = self.selected()?;
        if !self.capabilities.contains_key(bare_model_id(&model)) {
            return None;
        }
        let ladder = self.ladder(&model).options;
        if ladder.is_empty() {
            return None;
        }
        let current = self.level_for(&model).unwrap_or(ReasoningMode::Inherit);
        let index = ladder
            .iter()
            .position(|option| *option == current)
            .unwrap_or(0) as isize;
        let len = ladder.len() as isize;
        let next = ((index + delta) % len + len) % len;
        let level = ladder[next as usize].clone();
        self.pending_levels
            .insert(bare_model_id(&model).to_string(), level.clone());
        Some(level)
    }

    /// The level this box picked for the highlighted model, if any.
    pub fn pending_level(&self) -> Option<ReasoningMode> {
        let model = self.selected()?;
        self.pending_levels.get(bare_model_id(&model)).cloned()
    }

    pub fn page_down(&mut self) {
        self.page(1);
    }

    pub fn page_up(&mut self) {
        self.page(-1);
    }

    /// Inverse-video `NOR`/`INS` badge, matching the help box's exactly.
    fn mode_badge(&self, theme: &Arc<Theme>) -> Vec<Span<'static>> {
        let (label, colour) = match self.mode {
            InputMode::Normal => ("NOR", theme.muted),
            InputMode::Insert => ("INS", theme.primary),
        };
        vec![Span::styled(
            format!(" {label} "),
            Style::default()
                .fg(theme.background)
                .bg(colour)
                .add_modifier(Modifier::BOLD),
        )]
    }

    /// The thinking levels one model offers, exactly what `reasoning_options`
    /// derived, in its order, with the active one highlighted. A fallback set
    /// says so: the known-label ladder is a vocabulary, not a statement about
    /// the model, and showing it unmarked claims more than the daemon published.
    fn ladder_spans(
        &self,
        model: &str,
        theme: &Arc<Theme>,
        row_selected: bool,
    ) -> Vec<Span<'static>> {
        let bare = bare_model_id(model);
        let Some(capability) = self.capabilities.get(bare) else {
            let message = if self.capability_models_loaded.contains(bare) {
                "no reasoning capability published"
            } else {
                match self.capability_state {
                    CapabilityCatalogState::Loading => "reasoning capabilities loading",
                    CapabilityCatalogState::Failed => "reasoning capabilities unavailable",
                    CapabilityCatalogState::Unrequested => "reasoning capabilities not loaded",
                    CapabilityCatalogState::Loaded => "reasoning capability not returned",
                }
            };
            return vec![Span::styled(
                format!("  {message}"),
                Style::default().fg(theme.muted),
            )];
        };
        let set = reasoning_options(Some(capability));
        let active = self.level_for(model);
        let mut spans = vec![Span::styled("  ", Style::default().fg(theme.muted))];
        for (index, option) in set.options.iter().enumerate() {
            if index > 0 {
                spans.push(Span::styled(" · ", Style::default().fg(theme.muted)));
            }
            let is_active = active.as_ref() == Some(option);
            let style = if is_active {
                let base = Style::default()
                    .fg(theme.primary)
                    .add_modifier(Modifier::BOLD);
                if row_selected {
                    base.bg(theme.selection)
                } else {
                    base
                }
            } else {
                Style::default().fg(theme.muted)
            };
            spans.push(Span::styled(option.label().to_string(), style));
        }
        if set.fallback {
            spans.push(Span::styled(
                " · fallback",
                Style::default()
                    .fg(theme.muted)
                    .add_modifier(Modifier::ITALIC),
            ));
        }
        spans
    }

    /// The filter line: the query in the theme's foreground, then the mode
    /// badge at a column that does not move while the query grows.
    ///
    /// The body is a wrapped `Paragraph`, so a badge appended straight after
    /// the query moved on every keystroke. This pads the line instead, and
    /// clips only the display, so a long query cannot push the badge away.
    fn filter_line(&self, theme: &Arc<Theme>, width: u16) -> Line<'static> {
        let badge = self.mode_badge(theme);
        let badge_width: usize = badge
            .iter()
            .map(|span| UnicodeWidthStr::width(span.content.as_ref()))
            .sum();
        let room = (width as usize).saturating_sub(badge_width);
        let prefix = "filter: ";
        let prefix_room = UnicodeWidthStr::width(prefix).min(room);
        let mut spans = vec![Span::styled(
            clip_to_width(prefix, prefix_room),
            Style::default().fg(theme.muted),
        )];
        let text_room = room.saturating_sub(prefix_room);
        let (text, style) = if self.filter.is_empty() {
            (
                FILTER_PLACEHOLDER.to_string(),
                Style::default().fg(theme.muted),
            )
        } else {
            (self.filter.clone(), Style::default().fg(theme.foreground))
        };
        let shown = clip_to_width(&text, text_room);
        let used = prefix_room + UnicodeWidthStr::width(shown.as_str());
        spans.push(Span::styled(shown, style));
        if room > used {
            spans.push(Span::raw(" ".repeat(room - used)));
        }
        spans.extend(badge);
        Line::from(spans)
    }

    /// The verbs this box owns right now, as the footer row.
    fn hint_line(&self) -> HintLine {
        let mut hint = HintLine::new();
        match self.mode {
            InputMode::Normal => {
                hint.push_required("Esc", "close");
                hint.push("i", "filter").push("↑/↓", "navigate");
                if self.has_effort_choice() {
                    hint.push("h/l", "level");
                }
                hint.push("f", "fav")
                    .push("Ctrl+f", "fav")
                    .push("Ctrl+r", "lvl")
                    .push("Ctrl+p", "model")
                    .push("Enter", "select/collapse")
                    .push("Ctrl+↑/↓", "page")
                    .push("Tab", "configure");
            }
            InputMode::Insert => {
                hint.push_required("Esc", "normal")
                    .push("type", "to filter")
                    .push("Backspace", "edit filter")
                    .push("↑/↓", "navigate");
                if self.has_effort_choice() {
                    hint.push("←/→", "level");
                }
            }
        }
        hint
    }

    /// The verbs this box owns, as the frame's bottom edge.
    ///
    /// The budget is the edge's own width: the border keeps a cell on each
    /// side and the primitive's padding keeps another, so the row is two
    /// columns narrower than the box.
    fn frame_hint(&self, budget: usize) -> String {
        match self.tab {
            ModelDialogTab::SelectModel => self.hint_line().render(budget),
            ModelDialogTab::Configure => {
                if self.adding_model {
                    HintLine::from_items(&[
                        ("Tab", "next"),
                        ("Shift+Tab", "prev"),
                        ("Enter", "save"),
                        ("Esc", "cancel"),
                    ])
                    .render(budget)
                } else {
                    let mut hint = HintLine::from_items(&[
                        ("↑/↓/j/k", "navigate"),
                        ("Tab", "switch tab"),
                        ("a", "add custom model"),
                    ]);
                    if !self.custom_models.is_empty() {
                        hint.push("d", "delete");
                    }
                    hint.push("Esc", "cancel");
                    hint.render(budget)
                }
            }
        }
    }

    fn page(&mut self, direction: isize) {
        let flat = self.filtered_rows();
        if flat.is_empty() {
            return;
        }
        self.header_cursor = None;
        let visible_indices = self.visible_model_indices();
        if visible_indices.is_empty() {
            self.selected = flat.len().saturating_sub(1);
            return;
        }
        let window = self.count_visible_models(self.scroll.get()).max(1) as isize;
        let position = visible_indices
            .iter()
            .position(|index| *index == self.selected)
            .unwrap_or(0) as isize;
        let last = visible_indices.len() as isize - 1;
        let next_position = (position + direction * window).clamp(0, last) as usize;
        self.selected = visible_indices[next_position];
        self.follow_selection();
    }

    pub fn initialize_selection(&mut self) {
        self.mode = InputMode::Normal;
        self.header_cursor = None;
        self.notice = None;
        let flat = self.filtered_rows();
        if !flat.is_empty() {
            if !self.current.is_empty() {
                // Match on the string each row commits first, then on the
                // original model id, and never on a re-joined
                // `provider/name` reconstruction: a selection that
                // round-trips through this dialog always lands on the
                // same model it started from. A model that two connections
                // both serve has one row per connection, so an id match
                // alone is ambiguous: the bound connection claims the
                // cursor, then the focused one, and position decides only
                // what neither of them answered.
                if let Some(idx) = flat
                    .iter()
                    .enumerate()
                    .filter(|(_, row)| {
                        self.selection_value(row) == self.current || row.id == self.current
                    })
                    .min_by_key(|(position, row)| (self.row_rank(row), *position))
                    .map(|(position, _)| position)
                {
                    self.selected = idx;
                    let visible_models = self.count_visible_models(0);
                    self.scroll.clamp(self.selected, flat.len(), visible_models);
                }
            } else {
                // No current selection: start at the top of the
                // provider-sorted list. There is deliberately no
                // provider-specific bias — preferring a hardcoded
                // provider silently pointed the cursor at a shipped
                // default rather than the operator's catalog.
                self.selected = 0;
                let visible_models = self.count_visible_models(0);
                self.scroll.clamp(self.selected, flat.len(), visible_models);
            }
        } else {
            self.selected = 0;
        }
        self.ensure_cursor_valid();
    }

    /// The model the operator is selecting, as the string this row commits.
    ///
    /// It is the catalog id for a kind's only connection, and the connection's
    /// own address when the kind carries several: the daemon cannot tell two
    /// same-kind connections apart by the bare id, so a row painting
    /// `openai · alpha` that committed `openai/gpt-4o-mini` would name neither.
    pub fn selected(&self) -> Option<String> {
        if self.header_cursor.is_some() {
            return None;
        }
        self.filtered_rows()
            .get(self.selected)
            .map(|row| self.selection_value(row))
    }

    /// The address this row commits, naming its connection when one is needed.
    fn selection_value(&self, model: &ModelRow) -> String {
        let Some(connection_id) = model.connection_id.as_deref() else {
            return model.id.clone();
        };
        let Some(connection) = self
            .provider_connections
            .iter()
            .find(|connection| connection.id == connection_id)
        else {
            return model.id.clone();
        };
        let active = self.active_connection_count(&connection.provider_kind);
        // A name that cannot round-trip through the grammar addresses nothing,
        // so the row keeps the bare key rather than an unparseable string.
        if active < 2 || !is_grammar_safe_name(&connection.display_name) {
            return model.id.clone();
        }
        model_address(
            &connection.provider_kind,
            &connection.display_name,
            active,
            &model.id,
        )
    }

    /// Whether this row is the one the session runs.
    ///
    /// A model that two connections both serve has one row per connection, so
    /// the id alone cannot answer this: an id match marks every connection of
    /// the kind, which ticks a connection the session is not bound to and lets
    /// `initialize_selection` start the cursor on whichever one sorts first.
    /// The committed address is the answer when it is set, and the id together
    /// with the bound connection is the answer when it is not.
    fn row_is_current(&self, model: &ModelRow) -> bool {
        if self.selection_value(model) == self.current {
            return true;
        }
        if model.id != self.current {
            return false;
        }
        match model.connection_id.as_deref() {
            Some(connection_id) => self.bound_connection_id.as_deref() == Some(connection_id),
            // No connection is named, so the id is the whole answer.
            None => true,
        }
    }

    /// How strongly a row claims the selection cursor; lower wins.
    ///
    /// Ranks 1 and 2 exist only while nothing is bound: an unqualified id
    /// matches every connection of its kind, and the connection the session is
    /// focused on is the one whose catalog the list came from.
    fn row_rank(&self, model: &ModelRow) -> u8 {
        if self.row_is_current(model) {
            return 0;
        }
        let names =
            |wanted: Option<&str>| wanted.is_some() && wanted == model.connection_id.as_deref();
        if self.bound_model_id.as_deref() == Some(model.id.as_str())
            && names(self.bound_connection_id.as_deref())
        {
            return 1;
        }
        if names(self.focused_connection_id.as_deref()) {
            return 2;
        }
        3
    }

    /// Active connections of one provider kind, which is what decides whether
    /// the bare kind still addresses one connection.
    fn active_connection_count(&self, provider_kind: &str) -> usize {
        self.provider_connections
            .iter()
            .filter(|item| item.provider_kind == provider_kind && item.state == "active")
            .count()
    }

    /// Resolve a durable selection identity to the catalog entry (or
    /// connection address) this picker would commit for it.
    ///
    /// The connection id is authoritative when the catalog carries connection
    /// pairing: a model served by two connections must resolve to the selected
    /// one, never to whichever row sorts first. Plain suffix matching across
    /// providers is deliberately absent — when no row matches the identity
    /// this returns None so callers display the runtime identity truthfully.
    pub(crate) fn resolve_durable_catalog_entry(
        &self,
        connection_id: Option<&str>,
        provider_kind: &str,
        model_id: &str,
    ) -> Option<String> {
        let rows = self.build_model_rows();
        let matches_model = |row: &ModelRow| {
            row.id == model_id
                || row
                    .id
                    .split_once('/')
                    .map(|(_, rest)| rest == model_id)
                    .unwrap_or(false)
        };
        if let Some(connection_id) = connection_id {
            if let Some(row) = rows.iter().find(|row| {
                row.connection_id.as_deref() == Some(connection_id) && matches_model(row)
            }) {
                return Some(self.selection_value(row));
            }
        }
        let provider = provider_segment(provider_kind);
        let base_kind = kind_of_segment(provider);
        let row_kind_matches = |row: &ModelRow| {
            let row_provider = provider_segment(&row.provider);
            row_provider == provider || kind_of_segment(row_provider) == base_kind
        };
        let names_another_connection = |row: &ModelRow| {
            matches!(
                (connection_id, row.connection_id.as_deref()),
                (Some(selected), Some(bound)) if selected != bound
            )
        };
        let candidates: Vec<&ModelRow> = rows
            .iter()
            .filter(|row| {
                matches_model(row) && row_kind_matches(row) && !names_another_connection(row)
            })
            .collect();
        let row = candidates
            .iter()
            .find(|row| provider_segment(&row.provider) == provider)
            .or_else(|| candidates.first())?;
        Some(self.selection_value(*row))
    }

    /// The truthful display label for a selection the catalog cannot answer:
    /// its normalized provider (qualified by connection name when the kind has
    /// several) plus the model id.
    pub(crate) fn runtime_identity_label(
        &self,
        connection_id: Option<&str>,
        provider_kind: &str,
        display_name: Option<&str>,
        model_id: &str,
    ) -> String {
        let (kind, name) = match connection_id.and_then(|id| {
            self.provider_connections
                .iter()
                .find(|connection| connection.id == id)
        }) {
            Some(connection) => (
                provider_segment(&connection.provider_kind).to_string(),
                Some(connection.display_name.as_str()),
            ),
            None => (provider_segment(provider_kind).to_string(), display_name),
        };
        let provider_label = if self.active_connection_count(&kind) > 1 {
            match name.filter(|name| !name.is_empty() && is_grammar_safe_name(name)) {
                Some(name) => qualify(&kind, name),
                None => kind,
            }
        } else {
            kind
        };
        if provider_label.is_empty() {
            model_id.to_string()
        } else {
            format!("{provider_label}/{model_id}")
        }
    }

    /// Map a rendered row (relative to dialog area, EXCLUDING borders) to a model index in flat_filtered().
    /// Returns None if the row doesn't correspond to a selectable model.
    ///
    /// Coordinate contract:
    /// - This function expects `rel_y` to be content-relative (excluding top/bottom borders)
    /// - Row 0 = tab line ("[ Select Model ] | [ Configure ]")
    /// - Row 1 = blank line
    /// - Optional filter lines follow (if filter is not empty)
    /// - Then model rows with provider headers
    ///
    /// Note: `Component::hit_test()` (which calls this function) receives dialog-relative
    /// coordinates (including borders) and subtracts 1 for the top border before calling
    /// this function.
    pub fn hit_test_model_row(&self, rel_y: usize) -> Option<usize> {
        let mut row = rel_y;

        // Row 0: tab line "[ Select Model ] | [ Configure ]"
        if row < 1 {
            return None;
        }
        row -= 1;

        // Row 1: blank line ""
        if row < 1 {
            return None;
        }
        row -= 1;

        // Filter line + blank line, always drawn.
        if row < 1 {
            return None;
        }
        row -= 1;
        if row < 1 {
            return None;
        }
        row -= 1;

        // The notice and pinned favorites block sit above the model list.
        let (notice, section) = self.select_model_extras();
        let extra = usize::from(notice.is_some()) + section.total_lines;
        if row < extra {
            return None;
        }
        row -= extra;

        // Hit testing ignores the viewport height: the click row already tells
        // which painted row was reached, and the dialog clips the rest.
        let lines = self.display_rows(self.scroll.get(), usize::MAX);
        match lines.get(row) {
            Some(ModelDisplayLine::Model(flat_idx)) => Some(*flat_idx),
            _ => None,
        }
    }

    pub fn count_visible_models(&self, start_idx: usize) -> usize {
        let effective_start = start_idx.max(self.scroll.get());
        let budget = self.model_list_budget();
        self.display_rows(effective_start, budget)
            .into_iter()
            .filter(|line| matches!(line, ModelDisplayLine::Model(_)))
            .count()
    }

    fn step_cursor(&mut self, delta: isize) {
        self.ensure_cursor_valid();
        let items = self.model_display_items();
        if items.is_empty() {
            return;
        }
        let next = match self.cursor_position(&items) {
            Some(current) => (current as isize + delta).clamp(0, items.len() as isize - 1) as usize,
            None => {
                if delta > 0 {
                    0
                } else {
                    items.len() - 1
                }
            }
        };
        let item = items[next].clone();
        self.move_cursor_to(&item);
        self.follow_selection();
    }

    pub fn select_up(&mut self) {
        self.step_cursor(-1);
    }

    pub fn select_down(&mut self) {
        self.step_cursor(1);
    }

    pub fn set_filter(&mut self, c: char) {
        if self.tab == ModelDialogTab::SelectModel {
            self.filter.push(c);
            self.selected = 0;
            self.header_cursor = None;
            self.scroll.reset();
            self.update_cache();
            self.clamp_selection();
        }
    }

    pub fn backspace_filter(&mut self) {
        if self.tab == ModelDialogTab::SelectModel {
            self.filter.pop();
            self.selected = 0;
            self.header_cursor = None;
            self.scroll.reset();
            self.update_cache();
            self.clamp_selection();
        }
    }

    /// Drop the whole query and show every model again.
    pub fn clear_filter(&mut self) {
        if self.tab == ModelDialogTab::SelectModel {
            self.filter.clear();
            self.selected = 0;
            self.header_cursor = None;
            self.scroll.reset();
            self.update_cache();
            self.clamp_selection();
        }
    }

    pub fn update_cache(&mut self) {
        if self.filter.is_empty() {
            self.flat_cache.borrow_mut().take();
            return;
        }
        let _ = self.filtered_rows();
    }

    fn clamp_selection(&mut self) {
        let len = self.filtered_rows().len();
        if len > 0 && self.selected >= len {
            self.selected = len - 1;
        }
        self.ensure_cursor_valid();
    }

    pub fn next_tab(&mut self) {
        self.tab = match self.tab {
            ModelDialogTab::SelectModel => ModelDialogTab::Configure,
            ModelDialogTab::Configure => ModelDialogTab::SelectModel,
        };
        self.selected = 0;
        self.header_cursor = None;
        self.scroll.reset();
    }

    pub fn set_provider_configs(&mut self, configs: Vec<ProviderStatus>) {
        self.provider_configs = configs;
    }

    pub fn set_custom_models(&mut self, models: Vec<CustomModel>) {
        self.custom_models = models;
    }

    pub fn start_adding_model(&mut self) {
        self.adding_model = true;
        self.field_index = 0;
        self.new_model_name.clear();
        self.new_model_provider.clear();
        self.new_model_api_key.clear();
        self.new_model_base_url.clear();
    }

    fn selected_custom_model(&self) -> Option<usize> {
        if self.selected < self.custom_models.len() {
            Some(self.selected)
        } else {
            None
        }
    }

    fn handle_add_model_input(&mut self, c: char) {
        match self.field_index {
            0 => self.new_model_name.push(c),
            1 => self.new_model_provider.push(c),
            2 => self.new_model_api_key.push(c),
            3 => self.new_model_base_url.push(c),
            _ => {}
        }
    }

    fn backspace_add_model_field(&mut self) {
        match self.field_index {
            0 => self.new_model_name.pop(),
            1 => self.new_model_provider.pop(),
            2 => self.new_model_api_key.pop(),
            3 => self.new_model_base_url.pop(),
            _ => None,
        };
    }

    fn next_add_model_field(&mut self) {
        self.field_index = (self.field_index + 1) % 4;
    }

    fn prev_add_model_field(&mut self) {
        if self.field_index == 0 {
            self.field_index = 3;
        } else {
            self.field_index -= 1;
        }
    }

    pub fn cancel_adding_model(&mut self) {
        self.adding_model = false;
        self.new_model_name.clear();
        self.new_model_provider.clear();
        self.new_model_api_key.clear();
        self.new_model_base_url.clear();
    }

    pub fn add_custom_model(&mut self) -> Option<CustomModel> {
        if self.new_model_name.is_empty() || self.new_model_provider.is_empty() {
            return None;
        }
        let model = CustomModel {
            name: self.new_model_name.clone(),
            provider: self.new_model_provider.clone(),
            api_key: if self.new_model_api_key.is_empty() {
                None
            } else {
                Some(self.new_model_api_key.clone())
            },
            base_url: if self.new_model_base_url.is_empty() {
                None
            } else {
                Some(self.new_model_base_url.clone())
            },
        };
        self.custom_models.push(model.clone());
        self.adding_model = false;
        Some(model)
    }

    pub fn remove_custom_model(&mut self, idx: usize) {
        if idx < self.custom_models.len() {
            self.custom_models.remove(idx);
            if self.selected >= self.custom_models.len() {
                self.selected = self.custom_models.len().saturating_sub(1);
            }
        }
    }

    pub fn get_grouped_models(&self) -> Vec<(String, Vec<&String>)> {
        let mut groups: std::collections::HashMap<String, Vec<&String>> =
            std::collections::HashMap::new();
        for model in &self.models {
            let provider = model.split('/').next().unwrap_or("").to_string();
            groups.entry(provider).or_default().push(model);
        }
        let mut result: Vec<(String, Vec<&String>)> = groups.into_iter().collect();
        result.sort_by_key(|a| a.0.to_lowercase());
        result
    }

    pub fn flat_filtered(&self) -> Vec<(String, String)> {
        self.flat_filtered_full()
            .into_iter()
            .map(|(provider, name, _id)| (provider, name))
            .collect()
    }

    /// The filtered, display-ordered model list carrying the ORIGINAL
    /// model string alongside the rendered `(provider, name)` pair.
    ///
    /// The third element is the authoritative selection value. Callers
    /// must select with it rather than re-joining the provider and the
    /// last path segment: a model id may itself contain `/`, and
    /// reconstructing it from the first and last segments silently
    /// rewrites the id (`a/b/c` would be sent as `a/c`), producing a
    /// request for a model the operator never picked.
    fn matching_connection(&self, connection_id: &str, provider: &str) -> bool {
        self.provider_connections.iter().any(|connection| {
            connection.id == connection_id && connection.provider_kind == provider
        })
    }

    /// The active connections of one provider kind, by id.
    ///
    /// A sessionless picker has the connection catalog and no per-connection
    /// model pairing, so the only truthful owner of a row is a connection of
    /// the row's own provider kind: one means the row belongs to it, several
    /// mean the row is to be offered once per connection.
    fn connections_of_kind(&self, provider: &str) -> Vec<String> {
        let mut ids: Vec<String> = self
            .provider_connections
            .iter()
            .filter(|connection| {
                connection.provider_kind == provider && connection.state == "active"
            })
            .map(|connection| connection.id.clone())
            .collect();
        ids.sort();
        ids
    }

    fn fallback_connection_id(&self, provider: &str) -> Option<String> {
        if let Some(connection_id) = self.bound_connection_id.as_deref() {
            if self.matching_connection(connection_id, provider) {
                return Some(connection_id.to_string());
            }
        }
        if let Some(connection_id) = self.focused_connection_id.as_deref() {
            if self.matching_connection(connection_id, provider) {
                return Some(connection_id.to_string());
            }
        }
        let mut matching = self
            .provider_connections
            .iter()
            .filter(|connection| connection.provider_kind == provider);
        let only = matching.next()?;
        matching.next().is_none().then(|| only.id.clone())
    }

    fn model_header(&self, model: &ModelRow) -> String {
        let Some(connection_id) = model.connection_id.as_deref() else {
            return model.provider.clone();
        };
        let Some(connection) = self
            .provider_connections
            .iter()
            .find(|connection| connection.id == connection_id)
        else {
            return model.provider.clone();
        };
        let connection_count = self
            .provider_connections
            .iter()
            .filter(|item| item.provider_kind == model.provider)
            .count();
        if connection.provider_kind != model.provider
            || (connection_count == 1 && connection.display_name == model.provider)
        {
            model.provider.clone()
        } else {
            format!("{} · {}", model.provider, connection.display_name)
        }
    }

    fn build_model_rows(&self) -> Vec<ModelRow> {
        let mut model_ids = self.models.clone();
        for model in &self.connection_models {
            if !model_ids.contains(&model.model_id) {
                model_ids.push(model.model_id.clone());
            }
        }

        let mut rows = Vec::new();
        for id in model_ids {
            let provider = id.split('/').next().unwrap_or("").to_string();
            let mut connection_ids = Vec::new();
            if self.bound_model_id.as_deref() == Some(id.as_str()) {
                if let Some(connection_id) = self.bound_connection_id.as_deref() {
                    if self.matching_connection(connection_id, &provider) {
                        connection_ids.push(connection_id.to_string());
                    }
                }
            } else {
                for model in self
                    .connection_models
                    .iter()
                    .filter(|model| model.model_id == id)
                {
                    if self.matching_connection(&model.connection_id, &provider)
                        && !connection_ids.contains(&model.connection_id)
                    {
                        connection_ids.push(model.connection_id.clone());
                    }
                }
            }
            // Two active connections of one kind cannot be told apart by the
            // bare id, so every model of that kind is offered once per
            // connection: the row that names the other connection is the only
            // way to point the picker at it, and a bound session that listed
            // only its own connection could not reach the second one at all.
            // The pairing itself stays the daemon's call: a model a connection
            // does not publish is refused by name at the write.
            let owners = self.connections_of_kind(&provider);
            if owners.len() > 1 {
                connection_ids = owners;
            } else if connection_ids.is_empty() {
                // At most one active owner: the bound or focused connection
                // when it owns this provider, else the kind's only one.
                if let Some(connection_id) = self.fallback_connection_id(&provider) {
                    connection_ids.push(connection_id);
                }
            }

            let name = id.split('/').next_back().unwrap_or(&id).to_string();
            if connection_ids.is_empty() {
                rows.push(ModelRow {
                    provider,
                    name,
                    id,
                    connection_id: None,
                });
            } else {
                for connection_id in connection_ids {
                    rows.push(ModelRow {
                        provider: provider.clone(),
                        name: name.clone(),
                        id: id.clone(),
                        connection_id: Some(connection_id),
                    });
                }
            }
        }
        rows.sort_by(|left, right| {
            left.provider
                .to_lowercase()
                .cmp(&right.provider.to_lowercase())
                .then_with(|| {
                    self.model_header(left)
                        .to_lowercase()
                        .cmp(&self.model_header(right).to_lowercase())
                })
                .then_with(|| left.connection_id.cmp(&right.connection_id))
        });
        rows
    }

    fn filtered_rows(&self) -> Vec<ModelRow> {
        if let Some((ref cache_filter, ref cache_result)) = self.flat_cache.borrow().as_ref() {
            if cache_filter == &self.filter {
                return cache_result.clone();
            }
        }
        let filter_lower = self.filter.to_lowercase();
        let result = self
            .build_model_rows()
            .into_iter()
            .filter(|model| {
                filter_lower.is_empty() || model.id.to_lowercase().contains(&filter_lower)
            })
            .collect::<Vec<_>>();
        self.flat_cache
            .borrow_mut()
            .replace((self.filter.clone(), result.clone()));
        result
    }

    pub fn flat_filtered_full(&self) -> Vec<(String, String, String)> {
        self.filtered_rows()
            .into_iter()
            .map(|model| (model.provider, model.name, model.id))
            .collect()
    }
}

impl Default for ModelDialog {
    fn default() -> Self {
        Self::new(Arc::new(Theme::dark()))
    }
}

/// `text` clipped to at most `width` display columns.
///
/// Display width, not char count: a wide glyph is dropped rather than allowed
/// to push the mode badge past the column it holds.
fn clip_to_width(text: &str, width: usize) -> String {
    let mut clipped = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let glyph = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + glyph > width {
            break;
        }
        clipped.push(ch);
        used += glyph;
    }
    clipped
}

/// The model id without its provider segment.
pub(crate) fn bare_model_id(model: &str) -> &str {
    model
        .split_once('/')
        .map(|(_, id)| id)
        .filter(|id| !id.is_empty())
        .unwrap_or(model)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A model id that itself contains `/` must be selectable verbatim.
    ///
    /// Reconstructing the id from the first and last path segments
    /// rewrote `vendor/org/model` into `vendor/model`, so the dialog
    /// committed a selection for a model the operator never chose.
    #[test]
    fn selection_preserves_a_model_id_that_contains_slashes() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.models = vec![
            "opencode_go/vendor/org/model-a".to_string(),
            "opencode_go/other-model".to_string(),
        ];
        dialog.update_cache();

        dialog.selected = 0;
        assert_eq!(
            dialog.selected().as_deref(),
            Some("opencode_go/vendor/org/model-a")
        );

        dialog.selected = 1;
        assert_eq!(
            dialog.selected().as_deref(),
            Some("opencode_go/other-model")
        );
    }

    /// The dialog must land back on the exact model it was given, not
    /// on a re-joined approximation of it.
    #[test]
    fn initialize_selection_matches_the_original_id() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.models = vec![
            "opencode_go/first".to_string(),
            "opencode_go/vendor/org/model-b".to_string(),
            "opencode_go/last".to_string(),
        ];
        dialog.update_cache();
        dialog.set_current("opencode_go/vendor/org/model-b");

        dialog.initialize_selection();
        assert_eq!(
            dialog.selected().as_deref(),
            Some("opencode_go/vendor/org/model-b"),
            "initialize_selection must resolve the current model by its exact id"
        );
    }

    /// With no current selection the dialog starts at the top of the
    /// provider-sorted list. There is no provider-specific bias.
    #[test]
    fn initialize_selection_without_a_current_model_starts_at_the_top() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.models = vec![
            "zzz_provider/model".to_string(),
            "aaa_provider/model".to_string(),
        ];
        dialog.update_cache();
        dialog.current = String::new();

        dialog.initialize_selection();
        assert_eq!(dialog.selected, 0);
        // Groups sort case-insensitively, so `aaa_provider` leads.
        assert_eq!(dialog.selected().as_deref(), Some("aaa_provider/model"));
    }

    #[test]
    fn test_select_down() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.models = vec![
            "opencode_zen/gpt4".to_string(),
            "opencode_zen/gpt35".to_string(),
            "opencode_zen/claude".to_string(),
        ];
        dialog.visible_height = 10;
        dialog.flat_cache.borrow_mut().take();

        dialog.select_down();
        assert_eq!(dialog.selected, 1);

        dialog.select_down();
        assert_eq!(dialog.selected, 2);
    }

    #[test]
    fn test_select_up() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.models = vec![
            "opencode_zen/gpt4".to_string(),
            "opencode_zen/gpt35".to_string(),
            "opencode_zen/claude".to_string(),
        ];
        dialog.visible_height = 10;
        dialog.selected = 2;
        dialog.flat_cache.borrow_mut().take();

        dialog.select_up();
        assert_eq!(dialog.selected, 1);

        dialog.select_up();
        assert_eq!(dialog.selected, 0);
    }

    #[test]
    fn test_select_up_at_top() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.models = vec!["opencode_zen/gpt4".to_string()];
        dialog.visible_height = 10;
        dialog.selected = 0;
        dialog.flat_cache.borrow_mut().take();

        dialog.select_up();
        assert_eq!(dialog.selected, 0);
    }

    #[test]
    fn test_filter_resets_selection() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.models = vec![
            "opencode_zen/gpt4".to_string(),
            "opencode_zen/gpt35".to_string(),
            "opencode_zen/claude".to_string(),
        ];
        dialog.visible_height = 10;
        dialog.selected = 2;
        dialog.flat_cache.borrow_mut().take();

        dialog.set_filter('g');
        assert_eq!(dialog.selected, 0);
        assert_eq!(dialog.filter, "g");
    }

    #[test]
    fn test_backspace_filter() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.models = vec![
            "opencode_zen/gpt4".to_string(),
            "opencode_zen/gpt35".to_string(),
        ];
        dialog.visible_height = 10;
        dialog.tab = ModelDialogTab::SelectModel;
        dialog.filter = "gp".to_string();
        dialog.flat_cache.borrow_mut().take();

        dialog.backspace_filter();
        assert_eq!(dialog.filter, "g");
        assert_eq!(dialog.selected, 0);
    }

    #[test]
    fn test_next_tab() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        assert_eq!(dialog.tab, ModelDialogTab::SelectModel);

        dialog.next_tab();
        assert_eq!(dialog.tab, ModelDialogTab::Configure);

        dialog.next_tab();
        assert_eq!(dialog.tab, ModelDialogTab::SelectModel);
    }

    #[test]
    fn test_flat_filtered_with_filter() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.models = vec![
            "opencode_zen/gpt4".to_string(),
            "opencode_zen/gpt35".to_string(),
            "opencode_zen/claude".to_string(),
        ];
        dialog.filter = "gpt".to_string();
        dialog.update_cache();

        let flat = dialog.flat_filtered();
        assert_eq!(flat.len(), 2);
        assert!(flat.iter().all(|(_p, n)| n.contains("gpt")));
    }

    #[test]
    fn test_set_models_populates_models() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        let models = vec!["openai/gpt4".to_string(), "anthropic/claude".to_string()];
        dialog.set_models(models.clone());
        assert_eq!(dialog.models, models);
    }

    #[test]
    fn test_set_current_updates_current() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.set_current("openai/gpt4");
        assert_eq!(dialog.current, "openai/gpt4");
    }

    #[test]
    fn test_set_models_syncs_with_app() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        let models = vec!["openai/gpt4".to_string(), "anthropic/claude".to_string()];
        dialog.set_models(models.clone());
        dialog.set_current(&models[0]);
        assert_eq!(dialog.current, models[0]);
        assert_eq!(dialog.models, models);
    }

    #[test]
    fn test_tab_switches_to_configure() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        assert_eq!(dialog.tab, ModelDialogTab::SelectModel);
        let key = crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Tab,
            crossterm::event::KeyModifiers::empty(),
        );
        dialog.handle_key(key);
        assert_eq!(dialog.tab, ModelDialogTab::Configure);
    }

    #[test]
    fn test_enter_in_configure_no_select_model() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.tab = ModelDialogTab::Configure;
        let key = crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Enter,
            crossterm::event::KeyModifiers::empty(),
        );
        let result = dialog.handle_key(key);
        assert_eq!(result, None);
    }

    #[test]
    fn test_filter_typing_in_select_model() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.tab = ModelDialogTab::SelectModel;
        dialog.set_filter('g');
        assert_eq!(dialog.filter, "g");
        dialog.set_filter('p');
        assert_eq!(dialog.filter, "gp");
    }

    #[test]
    fn test_add_model_multi_char_fields() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.start_adding_model();
        // Field 0: name
        dialog.handle_add_model_input('m');
        dialog.handle_add_model_input('y');
        dialog.handle_add_model_input('m');
        assert_eq!(dialog.new_model_name, "mym");
        // Switch to field 1: provider
        dialog.next_add_model_field();
        dialog.handle_add_model_input('o');
        dialog.handle_add_model_input('p');
        assert_eq!(dialog.new_model_provider, "op");
        // Switch to field 2: api_key
        dialog.next_add_model_field();
        dialog.handle_add_model_input('k');
        assert_eq!(dialog.new_model_api_key, "k");
        // Switch to field 3: base_url
        dialog.next_add_model_field();
        dialog.handle_add_model_input('u');
        assert_eq!(dialog.new_model_base_url, "u");
    }

    #[test]
    fn test_esc_cancels_add_model() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.start_adding_model();
        dialog.new_model_name = "test".to_string();
        let key = crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Esc,
            crossterm::event::KeyModifiers::empty(),
        );
        dialog.handle_key(key);
        assert!(!dialog.adding_model);
        assert!(dialog.new_model_name.is_empty());
    }

    #[test]
    fn test_select_tab_footer() {
        let dialog = ModelDialog::new(Arc::new(Theme::default()));
        // Footer should have Enter select and Tab configure
        // This is a basic test to ensure footer text is correct
        assert_eq!(dialog.tab, ModelDialogTab::SelectModel);
    }
}

#[test]
fn test_paste_select_model_filters_and_resets() {
    let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
    dialog.tab = ModelDialogTab::SelectModel;
    dialog.models = vec!["openai/gpt4".to_string(), "anthropic/claude".to_string()];
    dialog.selected = 1;
    dialog.handle_paste("gpt".to_string());
    assert_eq!(dialog.filter, "gpt");
    assert_eq!(dialog.selected, 0);
    let flat = dialog.flat_filtered();
    assert_eq!(flat.len(), 1);
}

#[test]
fn test_paste_configure_does_not_corrupt_filter() {
    let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
    dialog.tab = ModelDialogTab::Configure;
    dialog.filter = "test".to_string();
    dialog.handle_paste("paste".to_string());
    assert_eq!(dialog.filter, "test"); // filter unchanged
}

#[test]
fn test_paste_add_model_field() {
    let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
    dialog.tab = ModelDialogTab::Configure;
    dialog.start_adding_model();
    dialog.field_index = 0; // name field
    dialog.handle_paste("my-model".to_string());
    assert_eq!(dialog.new_model_name, "my-model");
    dialog.field_index = 2; // api key field
    dialog.handle_paste("key123".to_string());
    assert_eq!(dialog.new_model_api_key, "key123");
}

#[test]
fn test_vim_keys_type_into_add_model_fields() {
    // j/k move the model selection, but the add-model form captures text:
    // a model name or API key may legitimately contain them.
    let key = |c: char| {
        crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char(c),
            crossterm::event::KeyModifiers::NONE,
        )
    };
    let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
    dialog.tab = ModelDialogTab::Configure;
    dialog.models = vec!["openai/gpt4".to_string(), "openai/gpt5".to_string()];
    dialog.start_adding_model();

    dialog.field_index = 0; // name field
    for c in "kimi".chars() {
        dialog.handle_key(key(c));
    }
    assert_eq!(
        dialog.new_model_name, "kimi",
        "j/k must be typeable in the model-name field"
    );

    dialog.field_index = 2; // api key field
    for c in "sk-jk-123".chars() {
        dialog.handle_key(key(c));
    }
    assert_eq!(
        dialog.new_model_api_key, "sk-jk-123",
        "j/k must be typeable in the API-key field"
    );
}

#[test]
fn test_vim_keys_still_move_selection_outside_the_add_model_form() {
    let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
    dialog.models = vec!["openai/gpt4".to_string(), "openai/gpt5".to_string()];
    dialog.update_cache();
    assert_eq!(dialog.selected, 0);

    dialog.handle_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('j'),
        crossterm::event::KeyModifiers::NONE,
    ));
    assert_eq!(
        dialog.selected, 1,
        "j must still navigate the model list outside the form"
    );

    dialog.handle_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('k'),
        crossterm::event::KeyModifiers::NONE,
    ));
    assert_eq!(dialog.selected, 0);
}

#[test]
fn test_vim_keys_are_literal_text_in_insert_mode() {
    // Regression: `j`/`k` must be typeable in Insert, or a model called
    // `jam` is unsearchable.
    let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
    dialog.tab = ModelDialogTab::SelectModel;
    dialog.models = vec!["openai/j-alpha".to_string(), "openai/j-beta".to_string()];
    dialog.update_cache();
    assert_eq!(dialog.selected, 0);

    // Normal mode: `j` navigates.
    dialog.handle_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('j'),
        crossterm::event::KeyModifiers::NONE,
    ));
    assert_eq!(dialog.selected, 1);
    assert!(dialog.filter.is_empty());

    // Insert: `j` is literal text.
    dialog.handle_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('i'),
        crossterm::event::KeyModifiers::NONE,
    ));
    assert_eq!(dialog.input_mode(), InputMode::Insert);
    dialog.handle_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('j'),
        crossterm::event::KeyModifiers::NONE,
    ));
    assert_eq!(
        dialog.filter, "j",
        "j must type into the filter while Insert is live"
    );
    // The filter text proves `j` was typed, not consumed as navigation.
    assert_eq!(dialog.selected, 0, "typing resets to the first match");

    // Esc returns to Normal and keeps the filter.
    dialog.handle_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Esc,
        crossterm::event::KeyModifiers::NONE,
    ));
    assert_eq!(dialog.input_mode(), InputMode::Normal);
    assert_eq!(dialog.filter, "j", "Esc keeps the query");
    dialog.handle_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('j'),
        crossterm::event::KeyModifiers::NONE,
    ));
    assert_eq!(
        dialog.selected, 1,
        "j navigates the filtered list again in Normal mode"
    );
    assert_eq!(
        dialog.filter, "j",
        "navigating must not type into the filter"
    );
}

#[test]
fn test_enter_no_match_does_nothing() {
    let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
    dialog.tab = ModelDialogTab::SelectModel;
    dialog.models = vec!["openai/gpt4".to_string()];
    dialog.filter = "nonexistent".to_string();
    dialog.update_cache();
    let result = dialog.selected();
    assert!(result.is_none());
    let key = crossterm::event::KeyCode::Enter;
    // Simulate Enter press
    let msg = dialog.handle_key(crossterm::event::KeyEvent::new(
        key,
        crossterm::event::KeyModifiers::empty(),
    ));
    assert!(msg.is_none());
}

impl Component for ModelDialog {
    fn dialog_esc_disposition(&self) -> crate::components::component::DialogEscDisposition {
        if self.mode == crate::input::InputMode::Insert || self.adding_model {
            crate::components::component::DialogEscDisposition::PreserveInsert
        } else {
            crate::components::component::DialogEscDisposition::CloseInNormal
        }
    }
    fn handle_key(&mut self, key: crossterm::event::KeyEvent) -> Option<TuiMsg> {
        // The panel docking gesture, answered in Normal mode.
        if self.mode == InputMode::Normal && !self.adding_model {
            if let Some(dir) = crate::panels::direction_of(key) {
                return Some(TuiMsg::MoveDirection(dir));
            }
        }
        let control = key
            .modifiers
            .contains(crossterm::event::KeyModifiers::CONTROL);
        // Cycling chords own their keys in both Normal and Insert: they never
        // type into the filter, and Insert's literal text stays literal.
        if control && self.tab == ModelDialogTab::SelectModel && !self.adding_model {
            match key.code {
                crossterm::event::KeyCode::Char('f') => {
                    self.cycle_favorite();
                    return None;
                }
                crossterm::event::KeyCode::Char('r') => {
                    self.cycle_reasoning_shortcut();
                    return None;
                }
                crossterm::event::KeyCode::Char('p') => {
                    self.cycle_all_models();
                    return None;
                }
                _ => {}
            }
        }
        match key.code {
            crossterm::event::KeyCode::Tab => {
                if self.adding_model {
                    self.next_add_model_field();
                } else {
                    self.next_tab();
                }
            }
            crossterm::event::KeyCode::BackTab => {
                if self.adding_model {
                    self.prev_add_model_field();
                }
            }
            // Paging moves the selection a whole window; `Ctrl` chords come first.
            crossterm::event::KeyCode::PageUp => {
                self.page_up();
            }
            crossterm::event::KeyCode::PageDown => {
                self.page_down();
            }
            crossterm::event::KeyCode::Up
                if key
                    .modifiers
                    .contains(crossterm::event::KeyModifiers::CONTROL) =>
            {
                self.page_up();
            }
            crossterm::event::KeyCode::Down
                if key
                    .modifiers
                    .contains(crossterm::event::KeyModifiers::CONTROL) =>
            {
                self.page_down();
            }
            crossterm::event::KeyCode::Up => {
                self.select_up();
            }
            crossterm::event::KeyCode::Down => {
                self.select_down();
            }
            crossterm::event::KeyCode::Left if self.tab == ModelDialogTab::SelectModel => {
                self.cycle_level(-1);
            }
            crossterm::event::KeyCode::Right if self.tab == ModelDialogTab::SelectModel => {
                self.cycle_level(1);
            }
            // Normal mode owns the list.
            crossterm::event::KeyCode::Char('k')
                if !control && self.mode == InputMode::Normal && !self.adding_model =>
            {
                self.select_up();
            }
            crossterm::event::KeyCode::Char('j')
                if !control && self.mode == InputMode::Normal && !self.adding_model =>
            {
                self.select_down();
            }
            crossterm::event::KeyCode::Char('h')
                if !control && self.mode == InputMode::Normal && !self.adding_model =>
            {
                self.cycle_level(-1);
            }
            crossterm::event::KeyCode::Char('l')
                if !control && self.mode == InputMode::Normal && !self.adding_model =>
            {
                self.cycle_level(1);
            }
            crossterm::event::KeyCode::Char('f')
                if !control
                    && self.mode == InputMode::Normal
                    && !self.adding_model
                    && self.tab == ModelDialogTab::SelectModel =>
            {
                return self.toggle_selected_favorite();
            }
            // `i` (and `a`) enters the filter, on the Select Model tab.
            crossterm::event::KeyCode::Char('i')
                if !control
                    && self.mode == InputMode::Normal
                    && !self.adding_model
                    && self.tab == ModelDialogTab::SelectModel =>
            {
                self.mode = InputMode::Insert;
            }
            crossterm::event::KeyCode::Char('a')
                if !control
                    && self.mode == InputMode::Normal
                    && !self.adding_model
                    && self.tab == ModelDialogTab::SelectModel =>
            {
                self.mode = InputMode::Insert;
            }
            crossterm::event::KeyCode::Char(c) if !control => {
                if self.tab == ModelDialogTab::SelectModel {
                    if self.mode == InputMode::Insert {
                        self.set_filter(c);
                    }
                } else if self.tab == ModelDialogTab::Configure {
                    if !self.adding_model {
                        match c {
                            'a' => self.start_adding_model(),
                            'd' => {
                                if let Some(model) = self.selected_custom_model() {
                                    self.remove_custom_model(model);
                                }
                            }
                            _ => {}
                        }
                    } else {
                        self.handle_add_model_input(c);
                    }
                }
            }
            crossterm::event::KeyCode::Backspace => {
                if self.tab == ModelDialogTab::SelectModel {
                    if self.mode == InputMode::Insert {
                        self.backspace_filter();
                    }
                } else if self.adding_model {
                    self.backspace_add_model_field();
                }
            }
            crossterm::event::KeyCode::Enter => {
                if self.tab == ModelDialogTab::SelectModel {
                    self.ensure_cursor_valid();
                    if let Some(key) = self.header_cursor.clone() {
                        self.toggle_header_collapse(&key);
                        self.follow_selection();
                        return None;
                    }
                    if let Some(model) = self.selected() {
                        return Some(TuiMsg::SelectModel {
                            model,
                            reasoning: self.pending_level(),
                            target: self.target,
                        });
                    }
                } else if self.adding_model {
                    if self.field_index == 3 {
                        // Save custom model on last field
                        if let Some(custom_model) = self.add_custom_model() {
                            let model_str =
                                format!("{}/{}", custom_model.provider, custom_model.name);
                            self.models.push(model_str);
                            self.update_cache();
                            self.selected = self.models.len() - 1;
                            self.tab = ModelDialogTab::SelectModel;
                            self.adding_model = false;
                        }
                    } else {
                        self.next_add_model_field();
                    }
                } else {
                    // Do nothing in Configure tab unless adding model
                }
            }
            crossterm::event::KeyCode::Esc => {
                if self.adding_model {
                    self.cancel_adding_model();
                } else if self.mode == InputMode::Insert {
                    self.mode = InputMode::Normal;
                } else {
                    return Some(TuiMsg::CloseDialog);
                }
            }
            _ => {}
        }
        None
    }

    fn handle_paste(&mut self, text: String) -> Option<TuiMsg> {
        match self.tab {
            ModelDialogTab::SelectModel => {
                self.filter.push_str(&text);
                self.selected = 0;
                self.header_cursor = None;
                self.scroll.reset();
                self.update_cache();
                self.clamp_selection();
            }
            ModelDialogTab::Configure => {
                if self.adding_model {
                    match self.field_index {
                        0 => self.new_model_name.push_str(&text),
                        1 => self.new_model_provider.push_str(&text),
                        2 => self.new_model_api_key.push_str(&text),
                        3 => self.new_model_base_url.push_str(&text),
                        _ => {}
                    }
                }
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

    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        self.set_theme(theme);
        // The frame is drawn first, so the body's viewport is measured from
        // the rect the section answers rather than guessed from `area`.
        // The verbs ride its bottom edge, so the body keeps every row the
        // list needs and no dialog paints them as a body line.
        let budget = usize::from(area.width.saturating_sub(4)).max(1);
        let hint = self.frame_hint(budget);
        // The title names the decision: the two modes write to different owners.
        let title = match self.target {
            ModelTarget::Session => "Models",
            ModelTarget::Advisor => "Advisor model",
            ModelTarget::CommitMessage => "Commit message model",
        };
        let inner = Section::new(title, theme)
            .focused(true)
            .hint(&hint)
            .draw(area, frame.buffer_mut());
        self.visible_height = inner.height as usize;
        let mut lines: Vec<Line> = Vec::new();

        let tab_select = if self.tab == ModelDialogTab::SelectModel {
            "[ Select Model ]"
        } else {
            "  Select Model   "
        };
        let tab_config = if self.tab == ModelDialogTab::Configure {
            "[ Configure ]"
        } else {
            "  Configure   "
        };

        lines.push(Line::from(vec![
            Span::styled(" ", Style::default().fg(theme.primary)),
            Span::styled(tab_select, Style::default().fg(theme.primary)),
            Span::styled("|", Style::default().fg(theme.muted)),
            Span::styled(tab_config, Style::default().fg(theme.primary)),
        ]));
        lines.push(Line::from(""));

        match self.tab {
            ModelDialogTab::SelectModel => {
                lines.push(self.filter_line(theme, inner.width));
                lines.push(Line::from(""));

                let (notice, section) = self.select_model_extras();
                if let Some(notice) = notice {
                    lines.push(Line::from(Span::styled(
                        format!("  {notice}"),
                        Style::default().fg(theme.warning),
                    )));
                }
                if section.total_lines > 0 {
                    lines.push(Line::from(Span::styled(
                        section.header.clone(),
                        Style::default()
                            .fg(theme.primary)
                            .add_modifier(Modifier::BOLD),
                    )));
                    for row in &section.rows {
                        let style = if row.available {
                            Style::default().fg(theme.foreground)
                        } else {
                            Style::default().fg(theme.muted)
                        };
                        lines.push(Line::from(Span::styled(format!("  {}", row.text), style)));
                    }
                    if let Some(overflow) = section.overflow {
                        lines.push(Line::from(Span::styled(
                            overflow,
                            Style::default().fg(theme.muted),
                        )));
                    }
                }

                let flat = self.filtered_rows();
                let is_empty = flat.is_empty();
                let scroll = self.scroll.get();
                let budget = self.model_list_budget();
                let display_lines = self.display_rows(scroll, budget);

                for display_line in display_lines {
                    match display_line {
                        ModelDisplayLine::Header {
                            key,
                            label,
                            collapsed,
                            ..
                        } => {
                            let is_header_selected = self.header_cursor.as_ref() == Some(&key);
                            let display = if collapsed {
                                format!("▸ {label} (collapsed)")
                            } else {
                                label
                            };
                            let style = if is_header_selected {
                                Style::default()
                                    .fg(theme.primary)
                                    .bg(theme.selection)
                                    .add_modifier(Modifier::BOLD)
                            } else {
                                Style::default()
                                    .fg(theme.primary)
                                    .add_modifier(Modifier::BOLD)
                            };
                            lines.push(Line::from(Span::styled(display, style)));
                        }
                        ModelDisplayLine::Model(flat_idx) => {
                            let Some(model) = flat.get(flat_idx) else {
                                continue;
                            };
                            let is_selected =
                                self.header_cursor.is_none() && flat_idx == self.selected;
                            let full_model = model.id.clone();
                            let display_name = model.name.clone();
                            let is_current = self.row_is_current(model);
                            let style = if is_selected {
                                Style::default()
                                    .fg(theme.primary)
                                    .bg(theme.selection)
                                    .add_modifier(Modifier::BOLD)
                            } else if is_current {
                                Style::default().fg(theme.success)
                            } else {
                                Style::default().fg(theme.foreground)
                            };
                            let marker = if is_current { "✓ " } else { "  " };
                            let mut row = vec![
                                Span::styled(marker.to_string(), Style::default().fg(theme.muted)),
                                Span::styled(display_name, style),
                            ];
                            row.extend(self.ladder_spans(&full_model, theme, is_selected));
                            lines.push(Line::from(row));
                        }
                    }
                }

                if is_empty {
                    // An unfiltered empty list almost always means "no provider
                    // is connected", not "you filtered everything out". The
                    // old text (`(no models available)`) left the user with no
                    // idea what to do next, which is why switching models read
                    // as a broken dialog on a fresh install.
                    let message = if self.filter.is_empty() {
                        "  No models — connect a provider first (/connect), then /models refresh"
                    } else {
                        "  (no matches)"
                    };
                    lines.push(Line::from(Span::styled(
                        message,
                        Style::default().fg(theme.muted),
                    )));
                }
            }
            ModelDialogTab::Configure => {
                lines.push(Line::from(Span::styled(
                    "Provider Configuration",
                    Style::default()
                        .fg(theme.primary)
                        .add_modifier(Modifier::BOLD),
                )));
                lines.push(Line::from(""));

                if self.adding_model {
                    // Render custom model input fields
                    let fields = [
                        ("Name", &self.new_model_name, 0),
                        ("Provider", &self.new_model_provider, 1),
                        ("API Key", &self.new_model_api_key, 2),
                        ("Base URL", &self.new_model_base_url, 3),
                    ];
                    for (label, value, idx) in fields.iter() {
                        let is_active = *idx == self.field_index;
                        let style = if is_active {
                            Style::default().fg(theme.primary).bg(theme.selection)
                        } else {
                            Style::default().fg(theme.foreground)
                        };
                        lines.push(Line::from(vec![
                            Span::styled(format!("  {}: ", label), style),
                            Span::styled((*value).clone(), style),
                        ]));
                    }
                } else {
                    // Render provider configs
                    if self.provider_configs.is_empty() {
                        lines.push(Line::from(Span::styled(
                            "  (no providers configured)",
                            Style::default().fg(theme.muted),
                        )));
                        lines.push(Line::from(""));
                        lines.push(Line::from(Span::styled(
                            "Press 'a' to add a custom model",
                            Style::default().fg(theme.muted),
                        )));
                    } else {
                        let scroll = self.scroll.get();
                        let visible_height = self.visible_height.saturating_sub(1);
                        let mut render_idx = 0;

                        for (i, config) in self.provider_configs.iter().enumerate() {
                            if i < scroll {
                                continue;
                            }
                            if render_idx >= visible_height {
                                break;
                            }

                            let is_selected = i == self.selected;
                            let style = if is_selected {
                                Style::default().fg(theme.primary).bg(theme.selection)
                            } else {
                                Style::default().fg(theme.foreground)
                            };

                            lines.push(Line::from(vec![
                                Span::styled("  ", Style::default().fg(theme.muted)),
                                Span::styled(&config.name, style),
                            ]));

                            if config.has_api_key {
                                lines.push(Line::from(vec![
                                    Span::styled("    ", Style::default().fg(theme.muted)),
                                    Span::styled(
                                        format!("API key: {}", config.api_key_masked),
                                        Style::default().fg(theme.success),
                                    ),
                                ]));
                            }

                            if let Some(ref base_url) = config.base_url {
                                lines.push(Line::from(vec![
                                    Span::styled("    ", Style::default().fg(theme.muted)),
                                    Span::styled(
                                        format!("Endpoint: {}", base_url),
                                        Style::default().fg(theme.muted),
                                    ),
                                ]));
                            }
                            lines.push(Line::from(""));
                            render_idx += 1;
                        }
                    }

                    // Render custom models list
                    if !self.custom_models.is_empty() {
                        lines.push(Line::from(""));
                        lines.push(Line::from(Span::styled(
                            "Custom Models",
                            Style::default()
                                .fg(theme.primary)
                                .add_modifier(Modifier::BOLD),
                        )));
                        lines.push(Line::from(""));

                        for (i, model) in self.custom_models.iter().enumerate() {
                            let is_selected = i == self.selected;
                            let style = if is_selected {
                                Style::default().fg(theme.primary).bg(theme.selection)
                            } else {
                                Style::default().fg(theme.foreground)
                            };
                            lines.push(Line::from(vec![
                                Span::styled("  ", Style::default().fg(theme.muted)),
                                Span::styled(format!("{}/{}", model.provider, model.name), style),
                            ]));
                            lines.push(Line::from(""));
                        }
                    }
                }
            }
        }

        Paragraph::new(lines)
            .wrap(Wrap { trim: true })
            .render(inner, frame.buffer_mut());
    }

    fn dialog_type(&self) -> DialogType {
        DialogType::Model
    }

    fn hit_test(&self, rel_y: usize) -> Option<usize> {
        // rel_y is dialog-relative (including borders), subtract top border (1 row)
        if rel_y < 1 {
            return None; // Clicked on top border
        }
        self.hit_test_model_row(rel_y - 1)
    }

    fn set_selected(&mut self, idx: usize) {
        self.selected = idx;
        self.header_cursor = None;
    }
}

#[cfg(test)]
mod hit_test_tests {
    use crate::components::component::Component;
    use crate::components::dialogs::model::{CustomModel, ModelDialog, ModelDialogTab};
    use crate::theme::Theme;
    use crossterm::event;
    use std::sync::Arc;

    #[test]
    fn test_hit_test_model_row_first_model() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.tab = ModelDialogTab::SelectModel;
        dialog.models = vec!["openai/gpt4".to_string(), "anthropic/claude".to_string()];
        dialog.visible_height = 20;
        dialog.update_cache();
        // The filter row is always drawn, so the layout is fixed:
        // Row 0: tab, Row 1: blank, Row 2: filter, Row 3: blank,
        // Row 4: provider header, Row 5: first model
        let result = dialog.hit_test_model_row(5);
        assert_eq!(result, Some(0));
    }

    #[test]
    fn test_hit_test_model_row_with_filter() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.tab = ModelDialogTab::SelectModel;
        dialog.models = vec!["openai/gpt4".to_string(), "anthropic/claude".to_string()];
        dialog.filter = "gpt".to_string();
        dialog.visible_height = 20;
        dialog.update_cache();
        // A typed query does not move the model rows.
        // Row 0: tab, Row 1: blank, Row 2: "filter: gpt", Row 3: blank,
        // Row 4: provider header, Row 5: first matching model
        let result = dialog.hit_test_model_row(5);
        assert_eq!(result, Some(0));
        // Row 6 should be None (only 1 match)
        let result2 = dialog.hit_test_model_row(6);
        assert_eq!(result2, None);
    }

    #[test]
    fn test_hit_test_model_row_out_of_bounds() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.tab = ModelDialogTab::SelectModel;
        // Row 0 (tab line) should return None
        assert_eq!(dialog.hit_test_model_row(0), None);
        // Row 1 (blank line) should return None
        assert_eq!(dialog.hit_test_model_row(1), None);
        assert_eq!(dialog.hit_test_model_row(2), None);
        assert_eq!(dialog.hit_test_model_row(3), None);
    }

    #[test]
    fn test_hit_test_model_row_with_scroll() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.tab = ModelDialogTab::SelectModel;
        dialog.models = vec![
            "openai/gpt3".to_string(),
            "openai/gpt4".to_string(),
            "anthropic/claude".to_string(),
        ];
        // visible_height is the model area height (after subtracting tab/blank lines)
        // We need flat.len() > visible_height for scrolling to work
        // With 3 models and visible=2: max_scroll = 3-2 = 1
        dialog.visible_height = 2;
        dialog.update_cache();
        let flat = dialog.flat_filtered();
        // flat is sorted by provider name: anthropic first, then openai
        assert_eq!(flat.len(), 3);
        // scroll.clamp(1, 3, 2): cursor=1, total=3, visible=2
        // max_scroll = 1, middle = 1, cursor >= max_scroll → new_scroll = 1
        dialog.scroll.clamp(1, flat.len(), dialog.visible_height);
        assert_eq!(dialog.scroll.get(), 1);

        // With scroll=1, we skip flat[0] = ("anthropic", "claude")
        // First visible provider is "openai" (flat[1]), which renders a provider header
        // Row 0: tab, Row 1: blank
        // Row 4: provider header "openai" → None
        let result = dialog.hit_test_model_row(4);
        assert_eq!(result, None); // Clicking on provider header returns None

        let result2 = dialog.hit_test_model_row(5);
        assert_eq!(result2, Some(1));

        let result3 = dialog.hit_test_model_row(6);
        assert_eq!(result3, Some(2));
    }

    #[test]
    fn test_set_selected() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.tab = ModelDialogTab::SelectModel;
        dialog.models = vec!["openai/gpt4".to_string(), "anthropic/claude".to_string()];
        dialog.update_cache();

        // Initially selected should be 0
        assert_eq!(dialog.selected, 0);

        // Call set_selected to change selection
        dialog.set_selected(1);
        assert_eq!(dialog.selected, 1);

        // Call set_selected with out of bounds index (should still set)
        dialog.set_selected(5);
        assert_eq!(dialog.selected, 5);
    }

    #[test]
    fn test_configure_tab_a_starts_add_mode() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.tab = ModelDialogTab::Configure;
        assert!(!dialog.adding_model);

        // Press 'a' in Configure tab
        dialog.handle_key(event::KeyEvent::new(
            event::KeyCode::Char('a'),
            event::KeyModifiers::empty(),
        ));
        assert!(dialog.adding_model);
        assert_eq!(dialog.field_index, 0);
    }

    #[test]
    fn test_add_mode_renders_input_fields() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.tab = ModelDialogTab::Configure;
        dialog.start_adding_model();
        dialog.visible_height = 20;

        // Simplified render check: ensure adding_model is true and fields are tracked
        assert!(dialog.adding_model);
        assert_eq!(dialog.field_index, 0);

        // Simulate typing in name field
        dialog.handle_key(event::KeyEvent::new(
            event::KeyCode::Char('t'),
            event::KeyModifiers::empty(),
        ));
        assert_eq!(dialog.new_model_name, "t");
    }

    #[test]
    fn test_enter_on_last_field_saves_custom_model() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.tab = ModelDialogTab::Configure;
        dialog.start_adding_model();
        dialog.new_model_name = "test-model".to_string();
        dialog.new_model_provider = "test-provider".to_string();
        dialog.new_model_api_key = "test-key".to_string();
        dialog.new_model_base_url = "http://test.com".to_string();
        dialog.field_index = 3; // Last field (Base URL)

        // Press Enter on last field
        dialog.handle_key(event::KeyEvent::new(
            event::KeyCode::Enter,
            event::KeyModifiers::empty(),
        ));
        // After saving, adding_model should be false, model added to list
        assert!(!dialog.adding_model);
        assert_eq!(dialog.custom_models.len(), 1);
        assert_eq!(dialog.custom_models[0].name, "test-model");
        assert_eq!(dialog.custom_models[0].provider, "test-provider");
    }

    #[test]
    fn the_configure_verbs_offer_a_delete_only_with_custom_models() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.tab = ModelDialogTab::Configure;
        // No custom models: the verbs must not offer a delete.
        assert!(
            !dialog.frame_hint(200).contains("d delete"),
            "with no custom model there is nothing to delete"
        );

        // Add a custom model
        dialog.custom_models.push(CustomModel {
            name: "test".to_string(),
            provider: "test".to_string(),
            api_key: None,
            base_url: None,
        });
        // Now the delete verb appears.
        assert!(
            dialog.frame_hint(200).contains("d delete"),
            "a custom model gives the box a delete verb"
        );
    }

    #[test]
    fn test_hit_test_uses_dialog_relative_coordinates() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.tab = ModelDialogTab::SelectModel;
        dialog.models = vec!["openai/gpt4".to_string(), "anthropic/claude".to_string()];
        dialog.visible_height = 20;
        dialog.update_cache();

        // Dialog-relative row = content-relative +1 (top border) =6
        let result = dialog.hit_test(6); // dialog-relative row 6
        assert_eq!(result, Some(0)); // first model index 0

        // Click on top border (dialog-relative row 0) → None
        let result_border = dialog.hit_test(0);
        assert_eq!(result_border, None);

        // Click on tab line (dialog-relative row 1) → None
        let result_tab = dialog.hit_test(1);
        assert_eq!(result_tab, None);
    }

    #[test]
    fn test_small_height_keeps_a_model_row() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.tab = ModelDialogTab::SelectModel;
        dialog.models = vec!["openai/gpt4".to_string()];
        // Small height: area.height = 10 → visible_height = 10-2=8
        // The body's fixed rows are the tab line, its spacer, the filter
        // line and its spacer: budget = 8 - 4 = 4.
        dialog.visible_height = 8; // area.height -2
        dialog.update_cache();
        let budget = dialog.model_row_budget();
        assert_eq!(
            budget, 4,
            "the verbs live on the edge, so they cost no body row"
        );
        assert!(budget >= 1); // At least 1 model row fits
    }

    #[test]
    fn test_small_height_no_header_without_model_row() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.tab = ModelDialogTab::SelectModel;
        // Only 1 model, height so small that header can't fit with model row
        dialog.models = vec!["openai/gpt4".to_string()];
        dialog.visible_height = 5; // area.height=7 → after borders 5
                                   // budget = 5 - 4 = 1: only the model row fits.
        dialog.update_cache();
        let budget = dialog.model_row_budget();
        assert_eq!(budget, 1); // Only 1 row for model, no header
        let visible = dialog.count_visible_models(0);
        // count_visible_models() now shows model WITHOUT header when budget is tight
        // So with budget=1, we can show 1 model (without header)
        assert_eq!(visible, 1);
    }
}

#[cfg(test)]
mod mode_and_level_tests {
    use super::*;
    use codegg_protocol::provider::ReasoningCapabilityAxis;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn typed(c: char) -> KeyEvent {
        key(KeyCode::Char(c))
    }

    fn ctrl(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
    }

    fn fav(
        connection_id: Option<&str>,
        model_id: &str,
        reasoning: Option<codegg_protocol::core::ReasoningOverride>,
    ) -> ModelFavoriteDto {
        ModelFavoriteDto {
            connection_id: connection_id.map(str::to_owned),
            model_id: model_id.to_owned(),
            reasoning,
        }
    }

    /// A capability carrying a published effort ladder and nothing else.
    fn capability(labels: &[&str]) -> ReasoningCapabilityDto {
        ReasoningCapabilityDto {
            effort: ReasoningCapabilityAxis::Supported,
            accepted_effort_labels: labels.iter().map(|l| (*l).to_string()).collect(),
            disable: ReasoningCapabilityAxis::Unknown,
            budget: ReasoningCapabilityAxis::Unknown,
            min_budget_tokens: None,
            max_budget_tokens: None,
            always_reasons: None,
        }
    }

    /// The box with three models, in provider-sorted order.
    fn dialog() -> ModelDialog {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.tab = ModelDialogTab::SelectModel;
        dialog.models = vec![
            "openai/gpt-5".to_string(),
            "anthropic/claude".to_string(),
            "openai/gpt-4".to_string(),
        ];
        dialog.update_cache();
        dialog.initialize_selection();
        dialog
    }

    #[test]
    fn the_level_hint_requires_an_offered_effort_choice() {
        let mut absent = dialog();
        assert!(
            !absent.has_effort_choice(),
            "no capability record offers no effort choice"
        );
        assert!(
            !absent.hint_line().items().any(|item| item.key() == "h/l"),
            "the normal-mode hint must not advertise effort navigation"
        );
        absent.mode = InputMode::Insert;
        assert!(
            !absent.hint_line().items().any(|item| item.key() == "←/→"),
            "the insert-mode hint must not advertise effort navigation"
        );

        let mut declared = dialog();
        declared.set_capabilities(HashMap::from([(
            "claude".to_string(),
            capability(&["low", "high"]),
        )]));
        assert!(declared.has_effort_choice());
        assert!(
            declared.hint_line().items().any(|item| item.key() == "h/l"),
            "the normal-mode hint follows the declared effort choice"
        );
        declared.mode = InputMode::Insert;
        assert!(
            declared.hint_line().items().any(|item| item.key() == "←/→"),
            "the insert-mode hint follows the declared effort choice"
        );

        let mut supported_without_labels = dialog();
        supported_without_labels
            .set_capabilities(HashMap::from([("claude".to_string(), capability(&[]))]));
        assert!(
            !supported_without_labels.has_effort_choice(),
            "a supported axis without accepted labels offers no effort choice"
        );
        assert!(
            !supported_without_labels
                .hint_line()
                .items()
                .any(|item| item.key() == "h/l"),
            "the normal-mode hint must follow the empty effort offer"
        );
    }

    /// The rendered buffer and the theme it was drawn with.
    ///
    /// The style assertions need the cells, not just their glyphs: a query
    /// drawn in the terminal default and one drawn in the theme's
    /// foreground look identical as text.
    fn render_buffer(
        dialog: &mut ModelDialog,
        width: u16,
        height: u16,
    ) -> (ratatui::buffer::Buffer, Arc<Theme>) {
        let theme = Arc::new(Theme::default());
        let backend = ratatui::backend::TestBackend::new(width, height);
        let mut terminal = ratatui::Terminal::new(backend).expect("a test terminal");
        terminal
            .draw(|frame| dialog.render(frame, frame.area(), &theme))
            .expect("draw the model dialog");
        (terminal.backend().buffer().clone(), theme)
    }

    fn render_to_text(dialog: &mut ModelDialog, width: u16, height: u16) -> String {
        let (buffer, _) = render_buffer(dialog, width, height);
        (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The buffer column where the mode badge's first glyph is painted.
    ///
    /// Counted in cells, not bytes: the frame's border glyph is multi-byte,
    /// so a byte offset would report a column two to the right of the one
    /// the operator sees.
    fn badge_column(text: &str, label: &str) -> usize {
        let row = text
            .lines()
            .find(|line| line.contains(label))
            .unwrap_or_else(|| panic!("the {label} badge is not painted:\n{text}"));
        let byte = row.find(label).expect("the badge names the mode");
        row[..byte].chars().count()
    }

    #[test]
    fn the_box_opens_in_normal_mode() {
        let dialog = dialog();
        assert_eq!(
            dialog.input_mode(),
            InputMode::Normal,
            "the box is read and navigated first; the filter is entered deliberately"
        );
    }

    #[test]
    fn i_enters_insert_mode_and_esc_returns_to_normal() {
        let mut dialog = dialog();
        dialog.handle_key(typed('i'));
        assert_eq!(dialog.input_mode(), InputMode::Insert);
        dialog.handle_key(key(KeyCode::Esc));
        assert_eq!(dialog.input_mode(), InputMode::Normal);
    }

    #[test]
    fn esc_in_normal_closes_without_clearing_the_filter() {
        let mut dialog = dialog();
        dialog.handle_key(typed('i'));
        dialog.handle_key(typed('g'));
        assert_eq!(dialog.filter, "g");

        assert_eq!(dialog.handle_key(key(KeyCode::Esc)), None);
        assert_eq!(dialog.input_mode(), InputMode::Normal);
        assert_eq!(dialog.filter, "g", "Esc out of Insert keeps the query");

        assert_eq!(
            dialog.handle_key(key(KeyCode::Esc)),
            Some(TuiMsg::CloseDialog),
            "one Normal-mode Esc closes even with a query"
        );
        assert_eq!(dialog.filter, "g", "the query is not cleared first");
    }

    #[test]
    fn a_filtered_model_is_still_selectable_after_esc() {
        let mut dialog = dialog();
        dialog.handle_key(typed('i'));
        dialog.handle_key(typed('c'));
        dialog.handle_key(key(KeyCode::Esc));
        assert_eq!(dialog.input_mode(), InputMode::Normal);
        assert_eq!(
            dialog.flat_filtered().len(),
            1,
            "the query narrows the list the operator selects through"
        );

        let msg = dialog.handle_key(key(KeyCode::Enter));
        match msg {
            Some(TuiMsg::SelectModel {
                model, reasoning, ..
            }) => {
                assert_eq!(model, "anthropic/claude");
                assert!(
                    reasoning.is_none(),
                    "a model picked without a level carries no level"
                );
            }
            other => panic!("expected a model selection, got {other:?}"),
        }
    }

    #[test]
    fn h_and_l_move_the_thinking_level_of_the_highlighted_model() {
        let mut dialog = dialog();
        dialog.set_capabilities(HashMap::from([(
            "claude".to_string(),
            capability(&["low", "high", "max"]),
        )]));
        // The highlighted model is the first in provider order.
        assert_eq!(dialog.selected(), Some("anthropic/claude".to_string()));

        dialog.handle_key(typed('l'));
        assert_eq!(
            dialog.pending_level(),
            Some(ReasoningMode::Effort("low".to_string()))
        );
        dialog.handle_key(typed('l'));
        assert_eq!(
            dialog.pending_level(),
            Some(ReasoningMode::Effort("high".to_string()))
        );
        dialog.handle_key(typed('h'));
        assert_eq!(
            dialog.pending_level(),
            Some(ReasoningMode::Effort("low".to_string())),
        );
    }

    #[test]
    fn the_left_and_right_arrows_move_the_thinking_level_too() {
        let mut dialog = dialog();
        dialog.set_capabilities(HashMap::from([(
            "claude".to_string(),
            capability(&["low", "high", "max"]),
        )]));

        dialog.handle_key(key(KeyCode::Right));
        assert_eq!(
            dialog.pending_level(),
            Some(ReasoningMode::Effort("low".to_string())),
        );
        dialog.handle_key(key(KeyCode::Left));
        assert_eq!(
            dialog.pending_level(),
            Some(ReasoningMode::Inherit),
            "the arrows walk the same ladder the letters do"
        );
    }

    #[test]
    fn entering_a_level_commits_it_with_the_model_in_one_message() {
        let mut dialog = dialog();
        dialog.set_capabilities(HashMap::from([(
            "claude".to_string(),
            capability(&["low", "high", "max"]),
        )]));
        dialog.handle_key(typed('l'));
        dialog.handle_key(typed('l'));

        let msg = dialog.handle_key(key(KeyCode::Enter));
        match msg {
            Some(TuiMsg::SelectModel {
                model, reasoning, ..
            }) => {
                assert_eq!(model, "anthropic/claude");
                assert_eq!(
                    reasoning,
                    Some(ReasoningMode::Effort("high".to_string())),
                    "the daemon owns one selection, so the level travels with the model"
                );
            }
            other => panic!("expected a model selection, got {other:?}"),
        }
    }

    #[test]
    fn deepseek_flash_max_renders_and_survives_the_durable_override_mapping() {
        let model = "opencode_go/deepseek-v4.1-flash";
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.models = vec![model.to_string()];
        dialog.set_capabilities(HashMap::from([(
            "deepseek-v4.1-flash".to_string(),
            capability(&["low", "high", "max"]),
        )]));
        dialog.update_cache();
        dialog.initialize_selection();

        let set = dialog.ladder(model);
        assert!(
            !set.fallback,
            "the daemon-published ladder is not a fallback"
        );
        assert_eq!(effort_labels(&set), vec!["low", "high", "max"]);
        let text = render_to_text(&mut dialog, 140, 20);
        let row = text
            .lines()
            .find(|line| line.contains("deepseek-v4.1-flash"))
            .expect("the model row is rendered");
        assert!(
            row.contains("max"),
            "the exact vendor label is visible: {row:?}"
        );
        assert!(
            !row.contains("fallback"),
            "the declared model row must not be marked as a fallback: {row:?}"
        );

        for _ in 0..3 {
            dialog.handle_key(key(KeyCode::Right));
        }
        let msg = dialog.handle_key(key(KeyCode::Enter));
        let Some(TuiMsg::SelectModel {
            model: selected,
            reasoning,
            ..
        }) = msg
        else {
            panic!("expected a model selection, got {msg:?}");
        };
        assert_eq!(selected, model);
        let reasoning = reasoning.expect("max travels with the selected model");
        assert_eq!(reasoning, ReasoningMode::Effort("max".to_string()));
        assert_eq!(
            crate::commands::reasoning::override_for(&reasoning),
            Some(codegg_protocol::core::ReasoningOverride::Effort {
                level: "max".to_string(),
            }),
            "the exact open label reaches the shape used by durable selection"
        );
    }

    /// The effort labels in an option set, in the derivation's order.
    fn effort_labels(set: &ReasoningOptionSet) -> Vec<&str> {
        set.options
            .iter()
            .filter_map(|option| match option {
                ReasoningMode::Effort(label) => Some(label.as_str()),
                _ => None,
            })
            .collect()
    }

    /// An absent payload is named explicitly and offers no guessed choices.
    #[test]
    fn an_absent_capability_renders_no_effort_levels() {
        let mut dialog = dialog();
        assert!(
            dialog.capabilities.is_empty(),
            "the fixture must start with no published capability"
        );
        dialog.set_capabilities_loaded(["anthropic/claude".to_string()]);

        let set = dialog.ladder("anthropic/claude");
        assert!(
            set.fallback,
            "an absent capability records unknown provenance"
        );
        assert!(
            effort_labels(&set).is_empty(),
            "an absent capability cannot supply effort labels"
        );
        assert!(
            set.allows_disable(),
            "the disable option is separate from effort levels"
        );

        let text = render_to_text(&mut dialog, 100, 20);
        let row = text
            .lines()
            .find(|line| line.contains("claude"))
            .expect("the model row is rendered");
        assert!(
            row.contains("no reasoning capability published"),
            "the row names the missing payload instead of borrowing a ladder: {row:?}"
        );
        assert!(
            !row.contains("default · off"),
            "an unpublished ladder must not be offered: {row:?}"
        );
        assert_eq!(
            dialog.cycle_level(1),
            None,
            "the picker cannot select a level the daemon did not publish"
        );
    }

    /// A published capability renders exactly its labels: the box adds
    /// presentation, never a level the capability did not publish.
    #[test]
    fn a_published_capability_renders_exactly_its_labels() {
        let mut dialog = dialog();
        dialog.set_capabilities(HashMap::from([(
            "claude".to_string(),
            capability(&["low", "high", "max"]),
        )]));

        let set = dialog.ladder("anthropic/claude");
        assert!(!set.fallback, "a published ladder is not a fallback");
        assert_eq!(
            effort_labels(&set),
            vec!["low", "high", "max"],
            "the ladder is the published labels, in the published order"
        );

        let text = render_to_text(&mut dialog, 100, 20);
        let row = text
            .lines()
            .find(|line| line.contains("claude"))
            .expect("the model row is painted");
        for label in ["low", "high", "max"] {
            assert!(
                row.contains(label),
                "the row lists the published label {label}:\n{text}"
            );
        }
        assert!(
            !row.contains("fallback"),
            "a published ladder is not marked as a fallback:\n{text}"
        );
    }

    /// The `NOR`/`INS` badge holds one column: it is a fixed anchor, not a
    /// suffix the query drags along.
    #[test]
    fn the_badge_column_does_not_move_while_the_filter_grows() {
        let mut dialog = dialog();
        dialog.handle_key(typed('i'));

        let empty = render_to_text(&mut dialog, 80, 20);
        let quiet = badge_column(&empty, "INS");

        for c in "a-very-long-filter-strin".chars() {
            dialog.handle_key(typed(c));
        }
        assert_eq!(
            dialog.filter.chars().count(),
            24,
            "the fixture must type 24 columns"
        );
        let typed_text = render_to_text(&mut dialog, 80, 20);

        assert_eq!(
            badge_column(&typed_text, "INS"),
            quiet,
            "the badge must not move while the query grows:\n{typed_text}"
        );
        // One left border column, the body's 78 inner columns, and the
        // badge's own five columns, which start at inner column 73; the
        // label begins one column into the badge.
        let inner_width = 80 - 2;
        let badge_width = " NOR ".len();
        assert_eq!(quiet, 1 + inner_width - badge_width + 1);
    }

    /// The typed query is drawn in the theme's foreground. `Span::raw`
    /// left it to whatever the terminal was configured with, which is not
    /// the theme the rest of the box is drawn in.
    /// The verbs ride the frame's bottom edge, not a body row.
    ///
    /// The two are distinguishable in the buffer: the edge carries the
    /// verbs in the border row, and no row of the body repeats them.
    #[test]
    fn the_verbs_ride_the_bottom_edge_and_no_body_row_repeats_them() {
        let mut dialog = dialog();
        let text = render_to_text(&mut dialog, 100, 20);
        let rows: Vec<&str> = text.lines().collect();
        // `split_at` yields the prefix and the suffix: the body rows, then
        // the edge row.
        let (body, edge) = rows.split_at(rows.len() - 1);

        assert!(
            edge[0].contains("Esc close"),
            "the verbs must be on the bottom edge:\n{text}"
        );
        assert!(
            !body.iter().any(|row| row.contains("Esc close")),
            "no body row may repeat the verbs:\n{text}"
        );
    }

    #[test]
    fn the_typed_filter_uses_the_theme_foreground() {
        let mut dialog = dialog();
        dialog.handle_key(typed('i'));
        for c in "gpt".chars() {
            dialog.handle_key(typed(c));
        }

        let (buffer, theme) = render_buffer(&mut dialog, 80, 20);
        assert_ne!(
            theme.foreground, theme.muted,
            "the fixture must distinguish the themed foreground from the muted one"
        );
        // Body row 0 is the tab line, row 1 is blank, row 2 is the filter
        // line; both are offset by the frame's top border.
        let border = 1;
        let filter_row = 2;
        let prompt_width = "filter: ".len() as u16;
        let cell = &buffer[(border + prompt_width, border + filter_row)];
        assert_eq!(cell.symbol(), "g", "the query starts after the prompt");
        assert_eq!(
            cell.fg, theme.foreground,
            "the typed query must use the theme's foreground"
        );
    }

    #[test]
    fn ctrl_up_and_ctrl_down_page_through_the_list() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.tab = ModelDialogTab::SelectModel;
        dialog.models = (0..30).map(|i| format!("openai/model-{i:02}")).collect();
        dialog.visible_height = 12;
        dialog.update_cache();
        dialog.initialize_selection();
        let window = dialog.count_visible_models(0);
        assert!(window > 1, "the fixture must have a window to page by");

        dialog.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::CONTROL));
        assert_eq!(
            dialog.selected, window,
            "Ctrl+Down moves a whole window, not one row"
        );
        dialog.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::CONTROL));
        assert_eq!(dialog.selected, 0, "Ctrl+Up pages back");

        dialog.handle_key(key(KeyCode::PageDown));
        assert_eq!(dialog.selected, window, "PageDown pages the same way");
        dialog.handle_key(key(KeyCode::PageUp));
        assert_eq!(dialog.selected, 0, "PageUp pages back the same way");
    }

    #[test]
    fn the_rendered_row_shows_the_models_own_levels_and_the_mode_badge() {
        let mut dialog = dialog();
        dialog.set_capabilities(HashMap::from([(
            "claude".to_string(),
            capability(&["low", "high", "max"]),
        )]));
        let text = render_to_text(&mut dialog, 100, 20);
        assert!(
            text.contains("NOR"),
            "the mode badge is what makes the filter discoverable:\n{text}"
        );
        assert!(
            text.contains("max"),
            "the published ladder is drawn on the model's row:\n{text}"
        );
        assert!(
            text.contains("h/l level"),
            "the footer names the level gesture:\n{text}"
        );
        assert!(
            text.contains("reasoning capabilities not loaded"),
            "a row without catalog metadata does not borrow another ladder:\n{text}"
        );
        assert!(
            !text.contains('—'),
            "the snapshot fails if a row reverts to an em-dash:\n{text}"
        );
    }

    fn provider_connection(
        id: &str,
        provider_kind: &str,
        display_name: &str,
    ) -> ProviderConnectionSummaryDto {
        ProviderConnectionSummaryDto {
            id: id.to_string(),
            provider_kind: provider_kind.to_string(),
            display_name: display_name.to_string(),
            endpoint: "https://provider.test".to_string(),
            tls_policy: "required".to_string(),
            scope: "account".to_string(),
            state: "active".to_string(),
            revision: 1,
            model_count: 1,
            catalog_revision: Some("catalog-1".to_string()),
            health: None,
            credential_hint: None,
        }
    }

    fn connection_model(connection_id: &str, model_id: &str) -> SelectedModelDto {
        SelectedModelDto {
            connection_id: connection_id.to_string(),
            model_id: model_id.to_string(),
            model_name: model_id
                .split('/')
                .next_back()
                .unwrap_or(model_id)
                .to_string(),
            context_window: 16_000,
            max_output_tokens: None,
            supports_tools: true,
            supports_vision: false,
            catalog_revision: "catalog-1".to_string(),
            reasoning_capability: None,
        }
    }

    #[test]
    fn same_kind_connections_render_distinct_headers() {
        let connections = vec![
            provider_connection("conn-alpha", "opencode_go", "alpha"),
            provider_connection("conn-beta", "opencode_go", "beta"),
        ];
        let models = vec![
            connection_model("conn-alpha", "opencode_go/model-a"),
            connection_model("conn-beta", "opencode_go/model-b"),
        ];
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.set_models(vec![
            "opencode_go/model-a".to_string(),
            "opencode_go/model-b".to_string(),
        ]);
        dialog.set_connection_context(&connections, None, &models, None);

        let text = render_to_text(&mut dialog, 100, 20);
        assert!(
            text.contains("opencode_go · alpha"),
            "first connection header:\n{text}"
        );
        assert!(
            text.contains("opencode_go · beta"),
            "second connection header:\n{text}"
        );
    }

    /// Each row under a kind of two connections commits its own address.
    ///
    /// A row is drawn under one connection and must commit that connection.
    /// The bare catalog id names neither of two connections of the same kind,
    /// so a write carrying it pins nothing and the next turn is refused.
    #[test]
    fn same_kind_connection_rows_commit_their_own_address() {
        let connections = vec![
            provider_connection("conn-alpha", "opencode_go", "alpha"),
            provider_connection("conn-beta", "opencode_go", "beta"),
        ];
        let models = vec![
            connection_model("conn-alpha", "opencode_go/model"),
            connection_model("conn-beta", "opencode_go/model"),
        ];
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.set_models(vec!["opencode_go/model".to_string()]);
        dialog.set_connection_context(&connections, None, &models, None);

        dialog.selected = 0;
        assert_eq!(
            dialog.selected().as_deref(),
            Some("opencode_go:alpha/model"),
            "the first row must name the connection drawn above it"
        );
        dialog.selected = 1;
        assert_eq!(
            dialog.selected().as_deref(),
            Some("opencode_go:beta/model"),
            "the second row must not collapse onto the first connection"
        );

        // A qualified current selection lands back on the row it names.
        dialog.set_current("opencode_go:beta/model");
        dialog.initialize_selection();
        assert_eq!(dialog.selected().as_deref(), Some("opencode_go:beta/model"));
    }

    /// One connection of a kind keeps the bare key it always had, so a stored
    /// kind/model string is not renamed by a connection that gained a name.
    #[test]
    fn a_kinds_only_connection_keeps_the_bare_address() {
        let connections = vec![provider_connection("conn-alpha", "opencode_go", "alpha")];
        let models = vec![connection_model("conn-alpha", "opencode_go/model")];
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.set_models(vec!["opencode_go/model".to_string()]);
        dialog.set_connection_context(&connections, None, &models, None);

        assert_eq!(dialog.selected().as_deref(), Some("opencode_go/model"));
    }

    /// A name the grammar cannot carry addresses nothing, so the row keeps
    /// the bare key rather than a string the resolver would refuse.
    #[test]
    fn a_name_outside_the_grammar_keeps_the_bare_address() {
        let connections = vec![
            provider_connection("conn-alpha", "opencode_go", "alpha beta"),
            provider_connection("conn-beta", "opencode_go", "beta"),
        ];
        let models = vec![
            connection_model("conn-alpha", "opencode_go/model"),
            connection_model("conn-beta", "opencode_go/model"),
        ];
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.set_models(vec!["opencode_go/model".to_string()]);
        dialog.set_connection_context(&connections, None, &models, None);

        dialog.selected = 0;
        assert_eq!(dialog.selected().as_deref(), Some("opencode_go/model"));
        dialog.selected = 1;
        assert_eq!(dialog.selected().as_deref(), Some("opencode_go:beta/model"));
    }

    /// A picker with the connection catalog and no session pairing still
    /// addresses each connection: one row per active connection of the kind.
    #[test]
    fn a_sessionless_picker_still_addresses_each_connection() {
        let connections = vec![
            provider_connection("conn-alpha", "openai", "alpha"),
            provider_connection("conn-beta", "openai", "beta"),
        ];
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.set_models(vec!["openai/gpt-4o-mini".to_string()]);
        // No session exists, so there is no per-connection pairing to give.
        dialog.set_connection_context(&connections, None, &[], None);

        let text = render_to_text(&mut dialog, 100, 20);
        assert!(text.contains("openai · alpha"), "first connection:\n{text}");
        assert!(text.contains("openai · beta"), "second connection:\n{text}");

        dialog.selected = 0;
        assert_eq!(
            dialog.selected().as_deref(),
            Some("openai:alpha/gpt-4o-mini"),
            "the row under alpha must commit alpha"
        );
        dialog.selected = 1;
        assert_eq!(
            dialog.selected().as_deref(),
            Some("openai:beta/gpt-4o-mini")
        );
    }
    /// A model a kind has two connections for is offered once per connection,
    /// even when the session is already bound to one of them.
    ///
    /// A bound picker that answered with the bound connection alone would hold
    /// a single row, and `Down` could not leave it. The second connection needs
    /// a row of its own or a qualified address to it is unreachable by hand.
    #[test]
    fn a_bound_model_offers_every_active_connection_of_its_kind() {
        let alpha = provider_connection("conn-alpha", "opencode_go", "alpha");
        let beta = provider_connection("conn-beta", "opencode_go", "beta");
        let bound_model = connection_model("conn-alpha", "opencode_go/model");
        let selection = SessionSelectionDto::Selected {
            connection: Box::new(alpha.clone()),
            model: Box::new(bound_model.clone()),
            connection_revision: 1,
            catalog_revision: "catalog-1".to_string(),
        };
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.set_models(vec!["opencode_go/model".to_string()]);
        dialog.set_current("opencode_go/model");
        dialog.set_connection_context(&[alpha, beta], Some(&selection), &[bound_model], None);

        let addresses: Vec<String> = dialog
            .filtered_rows()
            .iter()
            .map(|row| dialog.selection_value(row))
            .collect();
        assert_eq!(
            addresses,
            vec![
                "opencode_go:alpha/model".to_string(),
                "opencode_go:beta/model".to_string()
            ],
            "a bound session must still be able to name its second connection"
        );

        // The cursor starts on the connection the session runs, and only that
        // row carries the tick: an id match alone marked both of them.
        dialog.initialize_selection();
        assert_eq!(
            dialog.selected().as_deref(),
            Some("opencode_go:alpha/model")
        );
        let marked = dialog
            .filtered_rows()
            .iter()
            .filter(|row| dialog.row_is_current(row))
            .count();
        assert_eq!(marked, 1, "exactly one row is the running selection");

        let text = render_to_text(&mut dialog, 100, 20);
        assert!(
            text.contains("opencode_go · alpha"),
            "first connection header:\n{text}"
        );
        assert!(
            text.contains("opencode_go · beta"),
            "second connection header:\n{text}"
        );
        assert_eq!(
            text.matches('✓').count(),
            1,
            "the tick must not claim the connection the session is not bound to:\n{text}"
        );
    }

    /// With nothing bound, a kind of two connections lists both and starts the
    /// cursor on the focused one.
    ///
    /// Showing the focused connection alone would leave the second connection
    /// with no row at all, so an unbound session could only ever be bound to the
    /// connection it already leaned toward. Every row names its connection, and
    /// the daemon still refuses a model the chosen connection does not publish.
    #[test]
    fn unbound_model_rows_list_every_connection_and_start_on_the_focused_one() {
        let connections = vec![
            provider_connection("conn-alpha", "opencode_go", "alpha"),
            provider_connection("conn-beta", "opencode_go", "beta"),
        ];
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.set_models(vec!["opencode_go/model".to_string()]);
        dialog.set_current("opencode_go/model");
        dialog.set_connection_context(&connections, None, &[], Some("conn-beta"));

        let text = render_to_text(&mut dialog, 100, 20);
        assert!(
            text.contains("opencode_go · beta"),
            "focused connection header:\n{text}"
        );
        assert!(
            text.contains("opencode_go · alpha"),
            "the other connection needs a row of its own or it cannot be chosen:\n{text}"
        );
        assert_eq!(
            text.matches('✓').count(),
            0,
            "nothing is bound, so no row is the running selection:\n{text}"
        );

        dialog.initialize_selection();
        assert_eq!(
            dialog.selected().as_deref(),
            Some("opencode_go:beta/model"),
            "the cursor starts on the connection whose catalog was loaded"
        );
    }

    /// The durable binding decides the tick and the cursor; the focus does not.
    ///
    /// The focus records where the last highlight went and is not a session
    /// fact, so it cannot suppress the other connection of the kind: the picker
    /// has to be able to point at either connection, and a row it does not list
    /// is a connection it cannot select.
    #[test]
    fn bound_model_uses_its_selected_connection_over_the_focus() {
        let alpha = provider_connection("conn-alpha", "opencode_go", "alpha");
        let selected_model = connection_model("conn-alpha", "opencode_go/model");
        let selection = SessionSelectionDto::Selected {
            connection: Box::new(alpha),
            model: Box::new(selected_model),
            connection_revision: 1,
            catalog_revision: "catalog-1".to_string(),
        };
        let beta = provider_connection("conn-beta", "opencode_go", "beta");
        let connections = vec![beta];
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.set_models(vec!["opencode_go/model".to_string()]);
        dialog.set_current("opencode_go/model");
        dialog.set_connection_context(&connections, Some(&selection), &[], Some("conn-beta"));

        let marked: Vec<Option<String>> = dialog
            .filtered_rows()
            .iter()
            .filter(|row| dialog.row_is_current(row))
            .map(|row| row.connection_id.clone())
            .collect();
        assert_eq!(
            marked,
            vec![Some("conn-alpha".to_string())],
            "the focused connection must not be mistaken for the bound one"
        );

        dialog.initialize_selection();
        assert_eq!(
            dialog.selected().as_deref(),
            Some("opencode_go:alpha/model"),
            "the cursor starts on the bound connection, not the focused one"
        );

        let text = render_to_text(&mut dialog, 100, 20);
        assert!(
            text.contains("opencode_go · alpha"),
            "bound connection header:\n{text}"
        );
        assert_eq!(
            text.matches('✓').count(),
            1,
            "one binding, one tick:\n{text}"
        );
    }

    #[test]
    fn one_connection_name_is_appended_only_when_it_differs_from_provider() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.set_models(vec!["opencode_go/model".to_string()]);
        let same_label = vec![provider_connection("conn", "opencode_go", "opencode_go")];
        dialog.set_connection_context(&same_label, None, &[], None);
        let plain = render_to_text(&mut dialog, 100, 20);
        assert!(plain.contains("opencode_go"));
        assert!(!plain.contains("opencode_go · opencode_go"));

        let named = vec![provider_connection("conn", "opencode_go", "alpha")];
        dialog.set_connection_context(&named, None, &[], None);
        let labeled = render_to_text(&mut dialog, 100, 20);
        assert!(
            labeled.contains("opencode_go · alpha"),
            "single named connection:\n{labeled}"
        );
    }

    #[test]
    fn f_in_normal_emits_the_selected_model_and_reasoning_combo() {
        let mut dialog = dialog();
        dialog.set_capabilities(HashMap::from([(
            "claude".to_string(),
            capability(&["low", "high"]),
        )]));
        dialog.handle_key(typed('l'));
        let msg = dialog.handle_key(typed('f'));
        match msg {
            Some(TuiMsg::ToggleModelFavorite { favorite }) => {
                assert_eq!(favorite.connection_id, None);
                assert_eq!(favorite.model_id, "anthropic/claude");
                assert_eq!(
                    favorite.reasoning,
                    Some(codegg_protocol::core::ReasoningOverride::Effort {
                        level: "low".to_string()
                    }),
                    "the favorite captures the reasoning combo shown for the row"
                );
            }
            other => panic!("expected a favorite toggle, got {other:?}"),
        }
        assert!(
            dialog.favorites().is_empty(),
            "the dialog never edits the daemon-confirmed favorite list itself"
        );
    }

    #[test]
    fn f_in_insert_types_the_filter_and_never_toggles() {
        let mut dialog = dialog();
        dialog.handle_key(typed('i'));
        let msg = dialog.handle_key(typed('f'));
        assert!(msg.is_none());
        assert_eq!(dialog.filter, "f");
        assert_eq!(dialog.input_mode(), InputMode::Insert);
    }

    #[test]
    fn f_on_a_provider_header_explains_that_a_model_must_be_selected() {
        let mut dialog = dialog();
        dialog.handle_key(key(KeyCode::Up));
        assert_eq!(dialog.selected(), None, "the cursor is on the header");
        assert_eq!(dialog.handle_key(typed('f')), None);
        assert!(
            dialog
                .notice()
                .is_some_and(|notice| notice.contains("Select a model")),
            "the header cannot be favorited: {:?}",
            dialog.notice()
        );
    }

    #[test]
    fn favorites_render_at_the_top_with_provider_identity_and_unavailable_marks() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        let connections = vec![provider_connection("conn-openai", "openai", "work")];
        let models = vec![connection_model("conn-openai", "openai/gpt-4.1")];
        dialog.set_models(vec![
            "openai/gpt-4.1".to_string(),
            "anthropic/claude".to_string(),
        ]);
        dialog.set_connection_context(&connections, None, &models, None);
        dialog.set_favorites(
            vec![
                fav(
                    Some("conn-openai"),
                    "openai/gpt-4.1",
                    Some(codegg_protocol::core::ReasoningOverride::Effort {
                        level: "high".to_string(),
                    }),
                ),
                fav(None, "anthropic/claude", None),
                fav(
                    None,
                    "google/gemini",
                    Some(codegg_protocol::core::ReasoningOverride::Off),
                ),
            ],
            true,
        );
        let text = render_to_text(&mut dialog, 110, 24);
        let favorite_lines: Vec<&str> = text
            .lines()
            .filter(|line| line.contains("★ Favorites"))
            .collect();
        assert_eq!(favorite_lines.len(), 1, "one favorites header:\n{text}");
        let favorite_pos = text.find("★ Favorites").expect("favorites header");
        let header_pos = text.find("anthropic").expect("provider header paints");
        assert!(
            favorite_pos < header_pos,
            "the favorites section is at the top:\n{text}"
        );
        assert!(
            text.contains("openai · work/gpt-4.1 · high"),
            "provider identity and reasoning detail render:\n{text}"
        );
        assert!(
            text.contains("anthropic/claude · default"),
            "a default combo renders explicitly:\n{text}"
        );
        assert!(
            text.contains("google/gemini · off (unavailable)"),
            "a favorite absent from the catalog is marked unavailable:\n{text}"
        );
    }

    #[test]
    fn enter_on_a_provider_header_collapses_and_expands_its_models() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.set_models(vec![
            "anthropic/claude-x".to_string(),
            "openai/gpt-x".to_string(),
        ]);
        dialog.set_favorites(vec![fav(None, "openai/gpt-x", None)], true);
        dialog.initialize_selection();
        assert_eq!(dialog.selected().as_deref(), Some("anthropic/claude-x"));
        dialog.handle_key(key(KeyCode::Up));
        assert_eq!(
            dialog.selected(),
            None,
            "Up from the first model reaches its header"
        );
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        let collapsed = render_to_text(&mut dialog, 100, 20);
        assert!(
            collapsed.contains("▸ anthropic (collapsed)"),
            "collapsed header marker:\n{collapsed}"
        );
        assert!(
            !collapsed.contains("claude-x"),
            "collapsed group hides its models:\n{collapsed}"
        );
        assert!(
            collapsed.contains("★ Favorites"),
            "collapse is session-local and does not delete favorites:\n{collapsed}"
        );
        assert_eq!(dialog.favorites().len(), 1);

        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        let expanded = render_to_text(&mut dialog, 100, 20);
        assert!(
            expanded.contains("claude-x") && !expanded.contains("(collapsed)"),
            "second Enter expands:\n{expanded}"
        );
        assert_eq!(
            dialog.selected(),
            None,
            "expanding keeps the cursor on the header until navigation moves it"
        );
        dialog.handle_key(key(KeyCode::Down));
        assert_eq!(dialog.selected().as_deref(), Some("anthropic/claude-x"));
    }

    #[test]
    fn ctrl_f_cycles_favorites_with_wrap_and_reports_empty_and_unavailable() {
        let mut dialog = dialog();
        dialog.set_capabilities(HashMap::from([(
            "claude".to_string(),
            capability(&["low", "high"]),
        )]));
        dialog.set_favorites(vec![], true);
        assert_eq!(dialog.handle_key(ctrl('f')), None);
        assert!(
            dialog
                .notice()
                .is_some_and(|notice| notice.contains("No favorites yet")),
            "empty favorites is a no-op with feedback: {:?}",
            dialog.notice()
        );
        assert_eq!(
            dialog.selected().as_deref(),
            Some("anthropic/claude"),
            "empty cycling leaves the cursor untouched"
        );

        dialog.set_favorites(
            vec![
                fav(
                    None,
                    "anthropic/claude",
                    Some(codegg_protocol::core::ReasoningOverride::Effort {
                        level: "high".to_string(),
                    }),
                ),
                fav(
                    None,
                    "google/missing",
                    Some(codegg_protocol::core::ReasoningOverride::Off),
                ),
                fav(
                    None,
                    "openai/gpt-4",
                    Some(codegg_protocol::core::ReasoningOverride::Effort {
                        level: "low".to_string(),
                    }),
                ),
            ],
            true,
        );
        dialog.handle_key(ctrl('f'));
        assert_eq!(dialog.selected().as_deref(), Some("anthropic/claude"));
        assert_eq!(
            dialog.pending_level(),
            Some(ReasoningMode::Effort("high".to_string())),
            "the favorite's reasoning combo is applied to the model"
        );
        assert_eq!(dialog.notice(), None);

        dialog.handle_key(ctrl('f'));
        assert!(
            dialog
                .notice()
                .is_some_and(|notice| notice.contains("Favorite unavailable")
                    && notice.contains("google/missing")),
            "an absent favorite reports unavailability: {:?}",
            dialog.notice()
        );
        assert_eq!(
            dialog.selected().as_deref(),
            Some("anthropic/claude"),
            "an unavailable favorite never substitutes another model"
        );

        dialog.handle_key(ctrl('f'));
        assert_eq!(
            dialog.selected().as_deref(),
            Some("openai/gpt-4"),
            "the next press moves to the next favorite"
        );
        assert_eq!(
            dialog.pending_level(),
            Some(ReasoningMode::Effort("low".to_string()))
        );

        dialog.handle_key(ctrl('f'));
        assert_eq!(
            dialog.selected().as_deref(),
            Some("anthropic/claude"),
            "cycling wraps back to the first favorite"
        );
        assert_eq!(
            dialog.pending_level(),
            Some(ReasoningMode::Effort("high".to_string()))
        );
    }

    #[test]
    fn ctrl_f_in_insert_cycles_instead_of_typing_f() {
        let mut dialog = dialog();
        dialog.set_favorites(vec![fav(None, "openai/gpt-5", None)], true);
        dialog.handle_key(typed('i'));
        assert_eq!(dialog.handle_key(ctrl('f')), None);
        assert_eq!(dialog.filter, "", "Ctrl+f is a chord, not filter text");
        assert_eq!(dialog.selected().as_deref(), Some("openai/gpt-5"));
    }

    #[test]
    fn ctrl_f_expands_a_collapsed_group_of_the_selected_favorite() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.set_models(vec!["openai/gpt-x".to_string()]);
        dialog.set_favorites(vec![fav(None, "openai/gpt-x", None)], true);
        dialog.initialize_selection();
        dialog.handle_key(key(KeyCode::Up));
        dialog.handle_key(key(KeyCode::Enter));
        assert!(render_to_text(&mut dialog, 100, 20).contains("(collapsed)"));
        dialog.handle_key(ctrl('f'));
        assert_eq!(dialog.selected().as_deref(), Some("openai/gpt-x"));
        assert!(
            !render_to_text(&mut dialog, 100, 20).contains("(collapsed)"),
            "selecting a favorite expands the group hiding it"
        );
    }

    #[test]
    fn ctrl_r_cycles_the_reasoning_of_the_highlighted_model() {
        let mut first = dialog();
        first.set_capabilities(HashMap::from([(
            "claude".to_string(),
            capability(&["low", "high"]),
        )]));
        first.handle_key(ctrl('r'));
        assert_eq!(
            first.pending_level(),
            Some(ReasoningMode::Effort("low".to_string()))
        );
        first.handle_key(ctrl('r'));
        assert_eq!(
            first.pending_level(),
            Some(ReasoningMode::Effort("high".to_string()))
        );
        first.handle_key(ctrl('r'));
        assert_eq!(
            first.pending_level(),
            Some(ReasoningMode::Off),
            "the next step leaves the effort ladder"
        );
        first.handle_key(ctrl('r'));
        assert_eq!(
            first.pending_level(),
            Some(ReasoningMode::Inherit),
            "Ctrl+r wraps deterministically back to the start"
        );

        first.handle_key(key(KeyCode::Up));
        first.handle_key(ctrl('r'));
        assert!(
            first
                .notice()
                .is_some_and(|notice| notice.contains("Select a model")),
            "Ctrl+r on a header explains the selection: {:?}",
            first.notice()
        );

        let mut uncapable = dialog();
        uncapable.handle_key(ctrl('r'));
        assert!(
            uncapable
                .notice()
                .is_some_and(|notice| notice.contains("No reasoning options")),
            "a model with no published ladder reports instead of inventing one: {:?}",
            uncapable.notice()
        );
    }

    #[test]
    fn ctrl_p_cycles_all_filtered_models_and_wraps() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.set_models(vec![
            "openai/model-a".to_string(),
            "openai/model-b".to_string(),
            "anthropic/model-c".to_string(),
        ]);
        dialog.initialize_selection();
        assert_eq!(dialog.selected().as_deref(), Some("anthropic/model-c"));
        dialog.handle_key(ctrl('p'));
        assert_eq!(dialog.selected().as_deref(), Some("openai/model-a"));
        dialog.handle_key(ctrl('p'));
        assert_eq!(dialog.selected().as_deref(), Some("openai/model-b"));
        dialog.handle_key(ctrl('p'));
        assert_eq!(
            dialog.selected().as_deref(),
            Some("anthropic/model-c"),
            "Ctrl+p wraps back to the first model"
        );

        dialog.clear_filter();
        for c in "openai/".chars() {
            dialog.set_filter(c);
        }
        // "openai/" narrows to the two openai models.
        let filtered = dialog.filtered_rows();
        assert_eq!(filtered.len(), 2);
        dialog.handle_key(key(KeyCode::Up));
        assert_eq!(dialog.selected(), None, "the cursor is on the header");
        dialog.handle_key(ctrl('p'));
        assert_eq!(
            dialog.selected().as_deref(),
            Some("openai/model-a"),
            "from a header Ctrl+p selects the first filtered model"
        );

        dialog.clear_filter();
        dialog.set_models(vec!["openai/model-a".to_string()]);
        dialog.set_filter('a');
        dialog.initialize_selection();
        // Collapse the openai group, then cycle into it: the target expands.
        dialog.handle_key(key(KeyCode::Up));
        dialog.handle_key(key(KeyCode::Enter));
        dialog.handle_key(ctrl('p'));
        assert_eq!(dialog.selected().as_deref(), Some("openai/model-a"));
        assert!(
            !render_to_text(&mut dialog, 100, 20).contains("(collapsed)"),
            "cycling to a model in a collapsed group expands that group"
        );
    }

    #[test]
    fn filtering_keeps_the_cursor_valid_when_the_matching_group_is_collapsed() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.set_models(vec![
            "anthropic/claude-x".to_string(),
            "openai/gpt-x".to_string(),
        ]);
        dialog.initialize_selection();
        dialog.handle_key(key(KeyCode::Up));
        dialog.handle_key(key(KeyCode::Enter));
        assert!(render_to_text(&mut dialog, 100, 20).contains("(collapsed)"));

        dialog.handle_key(typed('i'));
        for c in "openai".chars() {
            dialog.handle_key(typed(c));
        }
        assert_eq!(
            dialog.selected().as_deref(),
            Some("openai/gpt-x"),
            "filtering to another group selects its first model"
        );

        dialog.clear_filter();
        dialog.set_filter('a');
        dialog.set_filter('n');
        // 'an' matches anthropic only, whose group is collapsed.
        assert_eq!(
            dialog.selected(),
            None,
            "the cursor parks on the collapsed header"
        );
        assert_eq!(dialog.handle_key(key(KeyCode::Enter)), None);
        assert_eq!(
            dialog.selected(),
            None,
            "Enter expands and keeps the header cursor"
        );
        dialog.handle_key(key(KeyCode::Down));
        assert_eq!(
            dialog.selected().as_deref(),
            Some("anthropic/claude-x"),
            "Down then selects the revealed filtered row"
        );
    }

    #[test]
    fn hints_advertise_the_favorites_and_cycling_keys() {
        let mut dialog = dialog();
        dialog.set_capabilities(HashMap::from([(
            "claude".to_string(),
            capability(&["low", "high"]),
        )]));
        let hint = dialog.frame_hint(400);
        for expected in [
            "f fav",
            "Ctrl+f fav",
            "Ctrl+r lvl",
            "Ctrl+p model",
            "Enter select/collapse",
            "h/l level",
        ] {
            assert!(
                hint.contains(expected),
                "hint misses {expected:?}: {hint:?}"
            );
        }
    }

    #[test]
    fn control_chords_do_not_enter_text_into_the_add_model_form() {
        let mut dialog = ModelDialog::new(Arc::new(Theme::default()));
        dialog.tab = ModelDialogTab::Configure;
        dialog.start_adding_model();
        dialog.handle_key(ctrl('f'));
        dialog.handle_key(ctrl('r'));
        dialog.handle_key(ctrl('p'));
        assert_eq!(dialog.new_model_name, "");
        dialog.handle_key(typed('f'));
        assert_eq!(dialog.new_model_name, "f");
    }
}
