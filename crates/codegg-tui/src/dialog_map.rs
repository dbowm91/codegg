//! One mapping table from dialog focus identity to its box and optional panel.
//!
//! Dialog carries request payloads and DialogType carries focus identity, so the
//! two stay distinct: Dialog::Help(HelpRoute) records how the box was opened,
//! and Dialog::AgentsInfo reports agents while Dialog::Agents manages them.
//! Both From conversions and DialogType::dock_target expand from this one table.
//! Adding a variant to either enum fails to compile here until it has a row.

use crate::components::component::DialogType;
use crate::components::dialogs::help::HelpRoute;
use crate::panels::SidePanelId;
use crate::Dialog;

macro_rules! dialog_map {
    ($(
        $variant:ident: $pattern:pat => $dialog:expr => $dock:expr
    ),+ $(,)?) => {
        impl DialogType {
            /// The side panel this identity docks into, if any.
            ///
            /// An explicit None is a modal box with no panel counterpart, so
            /// the docking gesture warns instead of choosing a panel.
            pub(crate) fn dock_target(&self) -> Option<SidePanelId> {
                match self {
                    $( DialogType::$variant => $dock, )+
                }
            }
        }

        impl From<DialogType> for Dialog {
            fn from(dialog_type: DialogType) -> Self {
                match dialog_type {
                    $( DialogType::$variant => $dialog, )+
                }
            }
        }

        impl From<Dialog> for DialogType {
            fn from(dialog: Dialog) -> Self {
                match dialog {
                    $( $pattern => DialogType::$variant, )+
                }
            }
        }

        #[cfg(test)]
        const ALL: &[DialogType] = &[ $( DialogType::$variant, )+ ];
    };
}

dialog_map! {
    Share: Dialog::Share => Dialog::Share => None,
    Model: Dialog::Model => Dialog::Model => Some(SidePanelId::Models),
    // The text report shares the agents panel but keeps its own identity.
    Agent: Dialog::AgentsInfo => Dialog::AgentsInfo => Some(SidePanelId::Agents),
    Session: Dialog::Session => Dialog::Session => Some(SidePanelId::Sessions),
    // A bare help identity carries no route; the default cannot copy.
    Help: Dialog::Help(_) => Dialog::Help(HelpRoute::Command) => Some(SidePanelId::Help),
    Tree: Dialog::Tree => Dialog::Tree => Some(SidePanelId::Tree),
    Files: Dialog::Files => Dialog::Files => Some(SidePanelId::Files),
    Repos: Dialog::Repos => Dialog::Repos => Some(SidePanelId::Repos),
    // `/ssh` is a modal host manager; no side panel hosts it.
    Ssh: Dialog::Ssh => Dialog::Ssh => None,
    Git: Dialog::Git => Dialog::Git => Some(SidePanelId::Git),
    Debug: Dialog::Debug => Dialog::Debug => Some(SidePanelId::Debug),
    Theme: Dialog::Theme => Dialog::Theme => Some(SidePanelId::Themes),
    Permission: Dialog::Permission => Dialog::Permission => None,
    PanelManager: Dialog::PanelManager => Dialog::PanelManager => None,
    Mcp: Dialog::Mcp => Dialog::Mcp => Some(SidePanelId::Mcp),
    Question: Dialog::Question => Dialog::Question => None,
    Diff: Dialog::Diff => Dialog::Diff => Some(SidePanelId::Diff),
    Import: Dialog::Import => Dialog::Import => None,
    Template: Dialog::Template => Dialog::Template => None,
    Connect: Dialog::Connect => Dialog::Connect => None,
    ConnectionSelection: Dialog::ConnectionSelection => Dialog::ConnectionSelection => None,
    Keybind: Dialog::Keybind => Dialog::Keybind => Some(SidePanelId::Keybinds),
    Context: Dialog::Context => Dialog::Context => Some(SidePanelId::Context),
    Cost: Dialog::Cost => Dialog::Cost => Some(SidePanelId::Cost),
    Usage: Dialog::Usage => Dialog::Usage => Some(SidePanelId::Usage),
    Stats: Dialog::Stats => Dialog::Stats => Some(SidePanelId::Stats),
    Goto: Dialog::Goto => Dialog::Goto => None,
    Plan: Dialog::Plan => Dialog::Plan => Some(SidePanelId::Plan),
    Review: Dialog::Review => Dialog::Review => Some(SidePanelId::Review),
    Confirm: Dialog::Confirm => Dialog::Confirm => None,
    ProjectAgentTrust: Dialog::ProjectAgentTrust => Dialog::ProjectAgentTrust => None,
    ResearchBrowser: Dialog::ResearchBrowser => Dialog::ResearchBrowser => Some(SidePanelId::Research),
    SecurityReview: Dialog::SecurityReview => Dialog::SecurityReview => Some(SidePanelId::Security),
    SourcePreview: Dialog::SourcePreview => Dialog::SourcePreview => None,
    ShellShow: Dialog::ShellShow => Dialog::ShellShow => Some(SidePanelId::ShellShow),
    Terminal: Dialog::Terminal => Dialog::Terminal => Some(SidePanelId::Terminal),
    TaskList: Dialog::TaskList => Dialog::TaskList => Some(SidePanelId::Tasks),
    GoalShow: Dialog::GoalShow => Dialog::GoalShow => Some(SidePanelId::Goal),
    MemoryResults: Dialog::MemoryResults => Dialog::MemoryResults => Some(SidePanelId::Memory),
    DoctorReport: Dialog::DoctorReport => Dialog::DoctorReport => Some(SidePanelId::Doctor),
    Logs: Dialog::Logs => Dialog::Logs => Some(SidePanelId::Logs),
    Plugin: Dialog::Plugin => Dialog::Plugin => Some(SidePanelId::Plugins),
    RunDetail: Dialog::RunDetail => Dialog::RunDetail => None,
    TestRunHistory: Dialog::TestRunHistory => Dialog::TestRunHistory => None,
    JobDetail: Dialog::JobDetail => Dialog::JobDetail => None,
    Collaborators: Dialog::Collaborators => Dialog::Collaborators => Some(SidePanelId::Collaborators),
    ProjectChat: Dialog::ProjectChat => Dialog::ProjectChat => Some(SidePanelId::Chat),
    Team: Dialog::Team => Dialog::Team => Some(SidePanelId::Team),
    Control: Dialog::Control => Dialog::Control => Some(SidePanelId::Control),
    TeamTokenSecret: Dialog::TeamTokenSecret => Dialog::TeamTokenSecret => None,
    ProjectPicker: Dialog::ProjectPicker => Dialog::ProjectPicker => None,
    WorktreePicker: Dialog::WorktreePicker => Dialog::WorktreePicker => None,
    TaskSchedule: Dialog::TaskSchedule => Dialog::TaskSchedule => None,
    TaskView: Dialog::TaskView => Dialog::TaskView => Some(SidePanelId::TaskView),
    TriggerSecret: Dialog::TriggerSecret => Dialog::TriggerSecret => None,
    WorkspaceDashboard: Dialog::WorkspaceDashboard => Dialog::WorkspaceDashboard => None,
    PolicySelector: Dialog::PolicySelector => Dialog::PolicySelector => None,
    // The queue is modal: no panel hosts it.
    Queue: Dialog::Queue => Dialog::Queue => None,
    StatusLine: Dialog::StatusLine => Dialog::StatusLine => None,
    Snippets: Dialog::Snippets => Dialog::Snippets => None,
    SessionPanelSections: Dialog::SessionPanelSections => Dialog::SessionPanelSections => None,
    Agents: Dialog::Agents => Dialog::Agents => Some(SidePanelId::Agents),
    None: Dialog::None => Dialog::None => None,
}

#[cfg(test)]
mod tests {
    use super::{Dialog, DialogType, HelpRoute, SidePanelId, ALL};

    #[test]
    fn every_dialog_identity_round_trips_through_its_default_box() {
        for dialog_type in ALL {
            let dialog = Dialog::from(dialog_type.clone());
            assert_eq!(
                DialogType::from(dialog),
                *dialog_type,
                "{dialog_type:?} must return to its own identity"
            );
        }
    }

    #[test]
    fn help_identity_round_trips_through_the_single_read_only_route() {
        assert_eq!(
            DialogType::from(Dialog::Help(HelpRoute::Command)),
            DialogType::Help
        );
        let round_trip = Dialog::from(DialogType::from(Dialog::Help(HelpRoute::Command)));
        assert_eq!(
            round_trip,
            Dialog::Help(HelpRoute::Command),
            "an identity round trip preserves the help identity"
        );
        assert_eq!(
            Dialog::from(DialogType::Help),
            Dialog::Help(HelpRoute::Command),
            "a bare help identity opens the command route"
        );
    }

    #[test]
    fn agent_report_and_agents_manager_keep_their_own_identities() {
        assert_eq!(Dialog::from(DialogType::Agent), Dialog::AgentsInfo);
        assert_eq!(Dialog::from(DialogType::Agents), Dialog::Agents);
        assert_eq!(DialogType::from(Dialog::AgentsInfo), DialogType::Agent);
        assert_eq!(DialogType::from(Dialog::Agents), DialogType::Agents);
        assert_ne!(DialogType::Agent, DialogType::Agents);
        assert_eq!(DialogType::Agent.dock_target(), Some(SidePanelId::Agents));
        assert_eq!(DialogType::Agents.dock_target(), Some(SidePanelId::Agents));
    }

    #[test]
    fn control_and_team_keep_distinct_panels() {
        assert_ne!(DialogType::Control, DialogType::Team);
        assert_eq!(
            DialogType::Control.dock_target(),
            Some(SidePanelId::Control)
        );
        assert_eq!(DialogType::Team.dock_target(), Some(SidePanelId::Team));
        assert_eq!(Dialog::from(DialogType::Control), Dialog::Control);
        assert_eq!(Dialog::from(DialogType::Team), Dialog::Team);
    }

    #[test]
    fn queue_and_other_non_dockable_identities_have_no_panel() {
        assert_eq!(DialogType::Queue.dock_target(), None);
        for dialog_type in [
            DialogType::Confirm,
            DialogType::Permission,
            DialogType::PanelManager,
            DialogType::Goto,
            DialogType::WorkspaceDashboard,
            DialogType::None,
        ] {
            assert_eq!(
                dialog_type.dock_target(),
                None,
                "{dialog_type:?} must not default to a panel"
            );
        }
    }

    #[test]
    fn every_dock_target_names_a_registered_panel() {
        for dialog_type in ALL {
            let Some(panel) = dialog_type.dock_target() else {
                continue;
            };
            assert!(
                SidePanelId::ALL.contains(&panel),
                "{dialog_type:?} docks into an unregistered panel {panel:?}"
            );
        }
    }
}
