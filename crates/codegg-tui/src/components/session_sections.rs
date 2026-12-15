pub const MAX_SESSION_PANEL_SECTIONS: usize = 32;
pub const MAX_SESSION_PANEL_VALUE_LEN: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SectionId(&'static str);

impl SectionId {
    pub const VITALS: Self = Self("vitals");
    pub const SKILLS: Self = Self("skills");
    pub const SNIPPETS: Self = Self("snippets");

    pub fn parse(value: &str) -> Option<Self> {
        SPECS
            .iter()
            .find(|spec| spec.id.0 == value)
            .map(|spec| spec.id)
    }

    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SectionSpec {
    pub id: SectionId,
    pub label: &'static str,
    pub required: bool,
    pub default_on: bool,
}

pub const SPECS: &[SectionSpec] = &[
    SectionSpec {
        id: SectionId::VITALS,
        label: "Vitals",
        required: true,
        default_on: true,
    },
    SectionSpec {
        id: SectionId("session"),
        label: "Session",
        required: false,
        default_on: false,
    },
    SectionSpec {
        id: SectionId("git"),
        label: "Git",
        required: false,
        default_on: false,
    },
    SectionSpec {
        id: SectionId("config"),
        label: "Config",
        required: false,
        default_on: false,
    },
    SectionSpec {
        id: SectionId("goal"),
        label: "Goal",
        required: false,
        default_on: true,
    },
    SectionSpec {
        id: SectionId("plan"),
        label: "Plan",
        required: false,
        default_on: true,
    },
    SectionSpec {
        id: SectionId("todos"),
        label: "Todos",
        required: false,
        default_on: true,
    },
    SectionSpec {
        id: SectionId("subagents"),
        label: "Subagents",
        required: false,
        default_on: true,
    },
    SectionSpec {
        id: SectionId("jobs"),
        label: "Jobs",
        required: false,
        default_on: true,
    },
    SectionSpec {
        id: SectionId("mcp"),
        label: "MCP servers",
        required: false,
        default_on: true,
    },
    SectionSpec {
        id: SectionId::SKILLS,
        label: "Skills",
        required: false,
        default_on: true,
    },
    SectionSpec {
        id: SectionId::SNIPPETS,
        label: "Snippets",
        required: false,
        default_on: true,
    },
    SectionSpec {
        id: SectionId("file-changes"),
        label: "Modified files",
        required: false,
        default_on: true,
    },
    SectionSpec {
        id: SectionId("tool-programs"),
        label: "Tool programs",
        required: false,
        default_on: true,
    },
    SectionSpec {
        id: SectionId("convergences"),
        label: "Convergences",
        required: false,
        default_on: true,
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionPanelSelection {
    ids: Vec<SectionId>,
}

impl Default for SessionPanelSelection {
    fn default() -> Self {
        Self::from_ids(
            &SPECS
                .iter()
                .filter(|spec| spec.default_on)
                .map(|spec| spec.id.0.to_string())
                .collect::<Vec<_>>(),
        )
    }
}

impl SessionPanelSelection {
    pub fn from_ids(ids: &[String]) -> Self {
        let mut selected = Vec::new();
        for id in ids.iter().take(MAX_SESSION_PANEL_SECTIONS) {
            if let Some(id) = SectionId::parse(id) {
                if !selected.contains(&id) {
                    selected.push(id);
                }
            }
        }
        for spec in SPECS.iter().filter(|spec| spec.required) {
            if !selected.contains(&spec.id) {
                selected.insert(0, spec.id);
            }
        }
        Self { ids: selected }
    }

    pub fn from_stored(value: Option<&str>) -> Self {
        let Some(value) = value else {
            return Self::default();
        };
        if value.len() > MAX_SESSION_PANEL_VALUE_LEN {
            return Self::default();
        }
        let ids = value
            .split(',')
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>();
        Self::from_ids(&ids)
    }

    pub fn stored(&self) -> String {
        self.ids.iter().map(|id| id.0).collect::<Vec<_>>().join(",")
    }

    pub fn ids(&self) -> &[SectionId] {
        &self.ids
    }

    pub fn contains(&self, id: SectionId) -> bool {
        self.ids.contains(&id)
    }

    pub fn contains_id(&self, id: &str) -> bool {
        SectionId::parse(id).is_some_and(|id| self.contains(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_selection_keeps_known_ids_in_order_and_drops_unknown_footer_ids() {
        let selection =
            SessionPanelSelection::from_stored(Some("vitals,nonsense,todos,status,todos"));
        assert_eq!(selection.stored(), "vitals,todos");
    }

    #[test]
    fn required_vitals_cannot_be_removed() {
        let selection = SessionPanelSelection::from_ids(&["todos".to_string()]);
        assert_eq!(selection.ids(), &[SectionId::VITALS, SectionId("todos")]);
    }

    #[test]
    fn stored_form_round_trips_order() {
        let selection = SessionPanelSelection::from_stored(Some("todos,git,vitals"));
        assert_eq!(selection.stored(), "todos,git,vitals");
        assert_eq!(
            SessionPanelSelection::from_stored(Some(&selection.stored())),
            selection
        );
    }

    #[test]
    fn an_overlong_selection_falls_back_to_the_default() {
        let default = SessionPanelSelection::default();
        assert_eq!(
            SessionPanelSelection::from_stored(Some(&"vitals,".repeat(100))),
            default
        );
    }

    #[test]
    fn parser_has_distinct_panel_vocabulary() {
        assert!(SectionId::parse("status").is_none());
        assert!(SectionId::parse("reasoning").is_none());
        assert!(SectionId::parse("agent-runs").is_none());
        assert!(SPECS.iter().all(|spec| spec.id.as_str() != "agent-runs"));
        assert!(!SessionPanelSelection::default()
            .stored()
            .contains("agent-runs"));
        assert_eq!(SectionId::parse("vitals"), Some(SectionId::VITALS));
        assert_eq!(SectionId::parse("skills"), Some(SectionId::SKILLS));
    }

    #[test]
    fn skills_are_default_selected_in_the_existing_registry() {
        let spec = SPECS
            .iter()
            .find(|spec| spec.id == SectionId::SKILLS)
            .expect("skills spec");
        assert!(spec.default_on);
        assert!(!spec.required);
        assert!(SessionPanelSelection::default().contains(SectionId::SKILLS));
    }

    #[test]
    fn git_config_and_session_are_off_by_default_but_remain_selectable() {
        for id in ["git", "config", "session"] {
            let spec = SPECS
                .iter()
                .find(|spec| spec.id.as_str() == id)
                .expect("registered section remains available");
            assert!(!spec.default_on);
            assert!(!SessionPanelSelection::default().contains_id(id));
            assert!(SessionPanelSelection::from_ids(&[id.to_string()]).contains_id(id));
        }
    }

    #[test]
    fn the_registry_has_a_required_default_vitals_section() {
        let spec = SPECS
            .iter()
            .find(|spec| spec.id == SectionId::VITALS)
            .expect("vitals spec");
        assert!(spec.required && spec.default_on);
    }
}
