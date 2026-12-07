use crate::app::state::session::{ChangedFile, DiffStatsState, GitSidebarInfo, GitSidebarState};
use crate::app::state::tasks::is_live_state;
use crate::components::session_sections::SessionPanelSelection;
use crate::components::session_vitals::SessionVitals;
use codegg::session::events::AgentPlan;
use codegg::session::Session;
use codegg_protocol::projection::dto::{AgentTreeNodeProjection, AgentTreeStatus};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Borders, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState, StatefulWidget,
    Widget,
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::super::app::TodoEntry;
use super::super::theme::Theme;
use crate::panels::chrome::PanelChrome;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SidebarSection {
    Goal,
    Plan,
    Todos,
    Subagents,
    Jobs,
    FileChanges,
    ToolPrograms,
    AgentRuns,
    Convergences,
}

/// Stable identity for one logical sidebar row. It is independent of the
/// rendered line number, scroll offset, and collapse state.
///
/// Every variant here is a row the keyboard can focus **and that has an
/// action** (invariant I5). A todo row is deliberately **not** one of them:
/// `activate_focused` used to resolve a focused todo to
/// `SidebarActivation::None`, so the selection highlight was painted on a row
/// whose Enter did nothing. The variant was removed rather than left
/// unreachable, so the model says what it means. `HoveredElement::Todo` is a
/// different map — the mouse hit-test — and keeps its todo entries.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SidebarFocusTarget {
    Section(SidebarSection),
    /// The projection's task identity — the same string the subagent tab set
    /// keys on, so activating a panel row and activating an overlay row
    /// address one subject rather than two lookalikes.
    Subagent(String),
    /// The job's durable id, not its position in the list.
    Job(String),
    McpServer(usize),
    FileChange(usize),
    ToolProgram(String),
    AgentRun(String),
    AgentTreeNode(u64),
    Convergence(String),
    Snippet(String),
    Skill(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidebarActivation {
    None,
    ToggleSection,
    ToggleAgentNode(u64),
    InspectRun(String),
    /// Open this task as a tab in the main buffer.
    ///
    /// Separate from [`SidebarActivation::InspectRun`]: agent-tree rows keep
    /// resolving to the run-detail dialog, so "what happened to this run" and
    /// "show me its transcript" stay different answers on different rows.
    InspectSubagent(String),
    InspectJob(String),
    InsertSnippet(String),
    Skill(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum HoveredElement {
    Section(SidebarSection),
    Todo(usize),
    Subagent(String),
    Job(String),
    McpServer(usize),
    FileChange(usize),
    ToolProgram(String),
    AgentRun(String),
    AgentTreeNode(u64),
    Convergence(String),
    Snippet(String),
    Skill(String),
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarFileChange {
    pub path: String,
    pub action: String,
    pub diff_preview: Vec<String>,
    pub diff_state: DiffStatsState,
}

/// Compact representation of a tool program for the sidebar display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarToolProgram {
    pub program_id: String,
    pub state: String,
    pub language: String,
    pub calls_completed: u32,
    pub summary: Option<String>,
}

/// Compact durable delegated-run entry for the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarAgentRun {
    pub run_id: String,
    pub task_id: Option<String>,
    pub agent: String,
    pub status: String,
    pub worktree: Option<String>,
    pub branch: Option<String>,
    pub read_only_worktree: bool,
    pub result_commit: Option<String>,
    pub attention_required: bool,
    pub progress: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarSnippet {
    pub id: String,
    pub title: String,
}

/// Compact bounded convergence state for the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarConvergence {
    pub convergence_id: String,
    pub status: String,
    pub cycle_ordinal: u8,
    pub max_cycles: u8,
    pub remaining_cycles: u8,
    pub producer_completed: usize,
    pub producer_active: usize,
    pub verifier_run_id: Option<String>,
    pub verdict_kind: Option<String>,
    pub awaiting_decision: bool,
    pub selected_run_id: Option<String>,
    pub selected_result_commit: Option<String>,
    pub last_finding_count: usize,
}

/// One subagent advertised by the `Subagents` section.
///
/// `task_id` is the projection's canonical task identity and the same string
/// [`crate::app::state::center_tabs::SubagentTabs`] keys on, so
/// activating this row opens *the* tab rather than a second one that merely
/// looks similar. `name` is the curated display name when the projection
/// carried one and the agent type otherwise — the same fallback rule
/// [`crate::app::state::subagents::SubagentRow::label`] applies, so the
/// panel, the `Ctrl+T` overlay, and the tab bar never disagree about what a
/// subagent is called.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarSubagent {
    pub task_id: String,
    pub child_instance_id: Option<String>,
    pub name: String,
    pub agent: String,
    pub status: String,
    /// The pool's description of this agent, copied from the projection.
    ///
    /// `None` for a node recorded before descriptors existed. The row is
    /// unchanged when it is `None` — a descriptor that did not arrive must not
    /// leave a gap or an ellipsis where nothing used to be.
    pub profile: Option<String>,
}

impl SidebarSubagent {
    fn identity_key(&self) -> &str {
        self.child_instance_id
            .as_deref()
            .filter(|id| !id.is_empty())
            .unwrap_or(&self.task_id)
    }
}

/// One in-flight job advertised by the `Jobs` section.
///
/// Only jobs the session is still waiting on reach here; the caller filters
/// with [`crate::app::state::tasks::is_live_state`] so the panel and the
/// `Ctrl+T` overlay apply one rule rather than two that can drift.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarJob {
    pub job_id: String,
    pub kind: String,
    pub summary: String,
    pub state: String,
    pub error_class: Option<String>,
}

/// Rows one section may contribute before it is truncated.
///
/// A sidebar is a fixed column on a shared terminal, so an unbounded section
/// would push the sections below it off-screen — and the sections below it are
/// the ones a user scrolls to find. The count in the header stays the true
/// total, and truncation adds an explicit `… N more` line, so a truncated list
/// never silently reads as a complete one.
pub const MAX_SIDEBAR_SUBAGENT_ROWS: usize = 16;
pub const MAX_SIDEBAR_JOB_ROWS: usize = 12;
pub const MAX_SIDEBAR_MCP_ROWS: usize = 64;
pub const MAX_SIDEBAR_SKILL_ROWS: usize = 12;
pub const MAX_SIDEBAR_RUN_GROUPS: usize = 16;

fn mcp_status_label(status: &codegg_protocol::core::McpServerStatusDto) -> String {
    match status {
        codegg_protocol::core::McpServerStatusDto::Disabled => "disabled".into(),
        codegg_protocol::core::McpServerStatusDto::Disconnected => "disconnected".into(),
        codegg_protocol::core::McpServerStatusDto::Connecting => "connecting".into(),
        codegg_protocol::core::McpServerStatusDto::Connected => "connected".into(),
        codegg_protocol::core::McpServerStatusDto::Error(message) => {
            format!("error: {}", clean_inline_text(message, 80))
        }
    }
}

fn mcp_origin_label(origin: &codegg_protocol::core::McpServerOriginDto) -> String {
    match origin {
        codegg_protocol::core::McpServerOriginDto::Configured => "configured".into(),
        codegg_protocol::core::McpServerOriginDto::Plugin {
            plugin_id,
            plugin_version,
        } => format!(
            "plugin {}@{}",
            clean_inline_text(plugin_id, 32),
            clean_inline_text(plugin_version, 24)
        ),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SidebarSkill {
    pub(crate) name: String,
    pub(crate) source: String,
    pub(crate) description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SidebarSnippetState {
    Unknown,
    Loading,
    Loaded,
    Unavailable(String),
}

fn skill_source_label(source: codegg_protocol::skill::SkillSourceDto) -> &'static str {
    match source {
        codegg_protocol::skill::SkillSourceDto::Project => "project",
        codegg_protocol::skill::SkillSourceDto::Global => "global",
        codegg_protocol::skill::SkillSourceDto::Plugin => "plugin",
        codegg_protocol::skill::SkillSourceDto::Configured => "configured",
        codegg_protocol::skill::SkillSourceDto::Native => "native",
    }
}

pub struct SidebarWidget {
    pub theme: Arc<Theme>,
    pub session: Option<Session>,
    session_vitals: SessionVitals,
    sections: SessionPanelSelection,
    live_work_status: Option<SidebarLiveWorkStatus>,
    pub agent: String,
    pub provider: String,
    pub model: String,
    pub todos: Vec<TodoEntry>,
    /// Subagent rows, derived from the same `SubagentRow` set the main
    /// buffer's strip and the `Ctrl+T` overlay read.
    pub subagents: Vec<SidebarSubagent>,
    /// Live jobs the session is still waiting on.
    pub jobs: Vec<SidebarJob>,
    /// Total subagent count before [`MAX_SIDEBAR_SUBAGENT_ROWS`] truncation, so
    /// the header can report the truth while the list stays bounded.
    pub subagent_total: usize,
    /// Total job count before [`MAX_SIDEBAR_JOB_ROWS`] truncation.
    pub job_total: usize,
    pub mcp_servers: Vec<codegg_protocol::core::McpServerDto>,
    mcp_server_total: Option<usize>,
    skills: Vec<SidebarSkill>,
    skill_total: Option<usize>,
    mcp_request_session_id: Option<String>,
    mcp_request_id: Option<String>,
    skills_request_session_id: Option<String>,
    skills_request_project_id: Option<String>,
    skills_request_id: Option<String>,
    snippets: Vec<SidebarSnippet>,
    snippets_state: SidebarSnippetState,
    pub file_changes: Vec<SidebarFileChange>,
    pub git_branch: Option<String>,
    /// Whether a git probe is currently in flight.
    pub git_loading: bool,
    /// A completed probe found no repository.
    pub git_repository_absent: bool,
    /// Last probe failure, surfaced instead of being collapsed into
    /// "not a git repo".
    pub git_error: Option<String>,
    pub git_dirty: bool,
    pub git_staged_count: usize,
    pub git_unstaged_count: usize,
    pub git_untracked_count: usize,
    pub git_conflicted_count: usize,
    pub git_ahead: Option<i32>,
    pub git_behind: Option<i32>,
    pub project_root: Option<String>,
    pub goal: Option<String>,
    pub plan: Option<AgentPlan>,
    /// Active and recently completed background tool programs.
    pub tool_programs: Vec<SidebarToolProgram>,
    pub agent_runs: Vec<SidebarAgentRun>,
    /// Bounded group ownership/progress facts from the active session
    /// projection. This is display-only and carries no control authority.
    pub run_groups: Vec<codegg_protocol::projection::dto::AgentRunGroupSummaryProjection>,
    /// Canonical bounded agent hierarchy from the active session projection.
    pub agent_tree: Vec<AgentTreeNodeProjection>,
    pub convergences: Vec<SidebarConvergence>,
    scroll_offset: usize,
    goal_collapsed: bool,
    plan_collapsed: bool,
    todos_collapsed: bool,
    subagents_collapsed: bool,
    jobs_collapsed: bool,
    file_changes_collapsed: bool,
    tool_programs_collapsed: bool,
    agent_runs_collapsed: bool,
    convergences_collapsed: bool,
    hovered_element: HoveredElement,
    tooltip_text: String,
    focused_target: Option<SidebarFocusTarget>,
    focused_position: Option<usize>,
    scope_project_id: Option<String>,
    collapsed_agent_nodes: HashSet<u64>,
    /// Whether a multi-setter population is in progress.
    ///
    /// While it is, the setters that used to reconcile focus individually
    /// leave that to one call at the end of the population. A setter called
    /// from anywhere else still reconciles as before.
    population_in_progress: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarLiveWorkStatus {
    Loading,
    Unavailable,
}

/// The inputs a frame's population step would copy into the sidebar.
///
/// Every field is borrowed, so [`SidebarWidget::population_is_current`] can
/// answer "would the population change anything?" without cloning what it
/// exists to clone. The projection-derived sections are absent: one snapshot
/// backs them, gated on its `(stream_id, event_seq)`.
pub struct SidebarPopulationInputs<'a> {
    pub project_scope: Option<&'a str>,
    pub session: Option<&'a Session>,
    pub agent: &'a str,
    pub provider: &'a str,
    pub model: &'a str,
    /// The reasoning label the vitals row paints, `None` with no session. A
    /// `/reasoning` answer arrives on a core event, never a projection revision.
    pub thinking: Option<&'a str>,
    pub file_changes: &'a [ChangedFile],
    /// The cached git state, or `None` when there is no session to show.
    pub git: Option<&'a GitSidebarState>,
    /// The root shown when the git cache has not reported one: the session's
    /// project id.
    pub git_fallback_root: Option<&'a str>,
    pub goal: Option<&'a str>,
    pub plan: Option<&'a AgentPlan>,
    pub live_work_status: Option<SidebarLiveWorkStatus>,
}

pub const MAX_SIDEBAR_AGENT_TREE_NODES: usize = 64;

#[derive(Debug, Clone)]
struct SidebarAgentTreeRow {
    node: AgentTreeNodeProjection,
    depth: usize,
    has_children: bool,
    collapsed: bool,
}

impl SidebarWidget {
    pub fn new(theme: Arc<Theme>) -> Self {
        Self {
            theme,
            session: None,
            session_vitals: SessionVitals::default(),
            sections: SessionPanelSelection::default(),
            live_work_status: None,
            agent: String::new(),
            provider: String::new(),
            model: String::new(),
            todos: Vec::new(),
            subagents: Vec::new(),
            jobs: Vec::new(),
            subagent_total: 0,
            job_total: 0,
            mcp_servers: Vec::new(),
            mcp_server_total: None,
            skills: Vec::new(),
            skill_total: None,
            mcp_request_session_id: None,
            mcp_request_id: None,
            skills_request_session_id: None,
            skills_request_project_id: None,
            skills_request_id: None,
            snippets: Vec::new(),
            snippets_state: SidebarSnippetState::Unknown,
            file_changes: Vec::new(),
            git_branch: None,
            git_loading: false,
            git_repository_absent: false,
            git_error: None,
            git_dirty: false,
            git_staged_count: 0,
            git_unstaged_count: 0,
            git_untracked_count: 0,
            git_conflicted_count: 0,
            git_ahead: None,
            git_behind: None,
            project_root: None,
            goal: None,
            plan: None,
            tool_programs: Vec::new(),
            agent_runs: Vec::new(),
            run_groups: Vec::new(),
            agent_tree: Vec::new(),
            convergences: Vec::new(),
            scroll_offset: 0,
            goal_collapsed: false,
            plan_collapsed: false,
            todos_collapsed: false,
            subagents_collapsed: false,
            jobs_collapsed: false,
            file_changes_collapsed: false,
            tool_programs_collapsed: false,
            agent_runs_collapsed: false,
            convergences_collapsed: false,
            hovered_element: HoveredElement::None,
            tooltip_text: String::new(),
            focused_target: None,
            focused_position: None,
            scope_project_id: None,
            collapsed_agent_nodes: HashSet::new(),
            population_in_progress: false,
        }
    }

    pub fn set_theme(&mut self, theme: &Arc<Theme>) {
        self.theme = Arc::clone(theme);
    }

    pub fn set_session(&mut self, session: &Session) {
        self.session = Some(session.clone());
    }

    pub fn set_session_vitals(&mut self, vitals: SessionVitals) {
        self.session_vitals = vitals;
    }

    pub fn session_vitals(&self) -> &SessionVitals {
        &self.session_vitals
    }

    pub fn set_sections(&mut self, sections: SessionPanelSelection) {
        self.sections = sections;
    }

    pub fn sections(&self) -> &SessionPanelSelection {
        &self.sections
    }

    pub fn set_agent(&mut self, agent: &str) {
        self.agent = agent.to_string();
    }

    pub fn set_model(&mut self, model: &str) {
        self.model = model.to_string();
    }

    pub fn set_provider(&mut self, provider: &str) {
        self.provider = provider.to_string();
    }

    pub fn set_todos(&mut self, todos: Vec<TodoEntry>) {
        self.todos = todos;
    }

    pub fn set_live_work_status(&mut self, status: Option<SidebarLiveWorkStatus>) {
        self.live_work_status = status;
    }

    /// Replace the subagent rows.
    ///
    /// Only *called* with the rows an arriving snapshot reported. A missing
    /// snapshot is not evidence that no subagents exist — it means the
    /// projection has not spoken yet — so the caller keeps the rows rather than
    /// handing in an empty list and blanking the section mid-turn.
    ///
    /// The truncated remainder is remembered in `subagent_total` rather than
    /// dropped, so the header count and the `… N more` line both stay honest.
    pub fn set_subagents(&mut self, subagents: Vec<SidebarSubagent>) {
        let total = subagents.len();
        self.set_subagents_with_total(subagents, total);
    }

    /// Replace the subagent rows, reporting the total before the bound.
    ///
    /// The population knows the full length before it clones a row, so the
    /// header count stays honest while the copy is bounded: the tail this
    /// truncates was never displayed, but it used to be cloned first.
    pub fn set_subagents_with_total(&mut self, subagents: Vec<SidebarSubagent>, total: usize) {
        self.subagent_total = total;
        self.subagents = subagents
            .into_iter()
            .take(MAX_SIDEBAR_SUBAGENT_ROWS)
            .collect();
        self.rows_changed();
    }

    /// Replace the job rows. Bounded exactly like [`Self::set_subagents`].
    pub fn set_jobs(&mut self, jobs: Vec<SidebarJob>) {
        let total = jobs.len();
        self.set_jobs_with_total(jobs, total);
    }

    /// Replace the job rows, reporting the total before the bound.
    pub fn set_jobs_with_total(&mut self, jobs: Vec<SidebarJob>, total: usize) {
        self.job_total = total;
        self.jobs = jobs.into_iter().take(MAX_SIDEBAR_JOB_ROWS).collect();
        self.rows_changed();
    }

    /// Subagent rows the bound truncated away.
    pub fn truncated_subagents(&self) -> usize {
        self.subagent_total.saturating_sub(self.subagents.len())
    }

    /// Job rows the bound truncated away.
    pub fn truncated_jobs(&self) -> usize {
        self.job_total.saturating_sub(self.jobs.len())
    }

    /// Snapshot the daemon-backed MCP list currently held by the panel.
    /// `None` means the read is unavailable or has not completed; `Some` with
    /// no rows is an authoritative empty list.
    pub fn mcp_server_list(&self) -> Option<codegg_protocol::core::McpServerListDto> {
        let total_count = self.mcp_server_total?;
        Some(codegg_protocol::core::McpServerListDto {
            servers: self.mcp_servers.clone(),
            total_count,
        })
    }

    pub fn set_mcp_servers(&mut self, snapshot: Option<codegg_protocol::core::McpServerListDto>) {
        match snapshot {
            Some(snapshot) => {
                self.mcp_server_total = Some(snapshot.total_count.max(snapshot.servers.len()));
                self.mcp_servers = snapshot
                    .servers
                    .into_iter()
                    .take(MAX_SIDEBAR_MCP_ROWS)
                    .collect();
            }
            None => {
                self.mcp_server_total = None;
                self.mcp_servers.clear();
            }
        }
        self.rows_changed();
    }

    pub fn set_skills_catalogue(
        &mut self,
        catalogue: Option<codegg_protocol::skill::SkillCatalogueDto>,
    ) {
        let (total, skills) = match catalogue {
            Some(catalogue) => {
                let total = catalogue.total.max(catalogue.skills.len());
                let skills = catalogue
                    .skills
                    .into_iter()
                    .take(MAX_SIDEBAR_SKILL_ROWS)
                    .map(|skill| SidebarSkill {
                        name: skill.name,
                        source: skill_source_label(skill.source).to_string(),
                        description: skill.description,
                    })
                    .collect();
                (Some(total), skills)
            }
            None => (None, Vec::new()),
        };
        if self.skill_total != total || self.skills != skills {
            self.skill_total = total;
            self.skills = skills;
            self.rows_changed();
        }
    }

    pub(crate) fn skill_catalogue(&self) -> Option<(usize, &[SidebarSkill])> {
        Some((self.skill_total?, &self.skills))
    }

    pub(crate) fn skills_catalogue_read_is_for_binding(
        &self,
        session_id: Option<&str>,
        project_id: Option<&str>,
    ) -> bool {
        self.skills_request_session_id.as_deref() == session_id
            && self.skills_request_project_id.as_deref() == project_id
    }

    pub(crate) fn begin_skills_catalogue_read(
        &mut self,
        session_id: Option<String>,
        project_id: Option<String>,
        request_id: String,
    ) {
        self.skills_request_session_id = session_id;
        self.skills_request_project_id = project_id;
        self.skills_request_id = Some(request_id);
        self.set_skills_catalogue(None);
    }

    pub(crate) fn apply_skills_catalogue_read(
        &mut self,
        session_id: &str,
        project_id: &str,
        request_id: &str,
        catalogue: Option<codegg_protocol::skill::SkillCatalogueDto>,
    ) -> bool {
        if self.skills_request_session_id.as_deref() != Some(session_id)
            || self.skills_request_project_id.as_deref() != Some(project_id)
            || self.skills_request_id.as_deref() != Some(request_id)
        {
            return false;
        }
        self.set_skills_catalogue(catalogue.filter(|catalogue| catalogue.project_id == project_id));
        true
    }

    pub(crate) fn mcp_read_is_for_session(&self, session_id: Option<&str>) -> bool {
        self.mcp_request_session_id.as_deref() == session_id
    }

    pub(crate) fn begin_mcp_server_read(&mut self, session_id: Option<String>, request_id: String) {
        self.mcp_request_session_id = session_id;
        self.mcp_request_id = Some(request_id);
        self.set_mcp_servers(None);
    }

    pub(crate) fn apply_mcp_server_read(
        &mut self,
        session_id: &str,
        request_id: &str,
        snapshot: Option<codegg_protocol::core::McpServerListDto>,
    ) -> bool {
        if self.mcp_request_session_id.as_deref() != Some(session_id)
            || self.mcp_request_id.as_deref() != Some(request_id)
        {
            return false;
        }
        self.set_mcp_servers(snapshot);
        true
    }

    pub fn set_file_changes(&mut self, changes: Vec<SidebarFileChange>) {
        self.file_changes = changes;
    }

    /// Record the probe's in-flight/failed state. Kept out of
    /// [`GitSidebarInfo`] because it describes the *cache* rather than the
    /// repository snapshot.
    pub fn set_git_status(&mut self, loading: bool, error: Option<String>) {
        self.git_loading = loading;
        self.git_error = error;
    }

    pub fn set_git_repository_absent(&mut self, absent: bool) {
        self.git_repository_absent = absent;
    }

    pub fn set_git_info(&mut self, info: GitSidebarInfo) {
        self.git_branch = info.branch;
        self.git_dirty = info.dirty;
        self.project_root = info.root;
        self.git_staged_count = info.staged_count;
        self.git_unstaged_count = info.unstaged_count;
        self.git_untracked_count = info.untracked_count;
        self.git_conflicted_count = info.conflicted_count;
        self.git_ahead = info.ahead;
        self.git_behind = info.behind;
    }

    pub fn set_goal(&mut self, goal: Option<String>) {
        self.goal = goal;
    }

    pub fn set_plan(&mut self, plan: Option<AgentPlan>) {
        self.plan = plan;
    }

    pub fn set_tool_programs(&mut self, programs: Vec<SidebarToolProgram>) {
        self.tool_programs = programs;
    }

    pub fn set_agent_runs(&mut self, runs: Vec<SidebarAgentRun>) {
        self.agent_runs = runs;
        self.rows_changed();
    }

    pub fn set_run_groups(
        &mut self,
        groups: Vec<codegg_protocol::projection::dto::AgentRunGroupSummaryProjection>,
    ) {
        self.run_groups = groups.into_iter().take(MAX_SIDEBAR_RUN_GROUPS).collect();
    }

    pub fn set_agent_tree(&mut self, nodes: Vec<AgentTreeNodeProjection>) {
        self.agent_tree = nodes
            .into_iter()
            .take(MAX_SIDEBAR_AGENT_TREE_NODES)
            .collect();
        let present: HashSet<u64> = self.agent_tree.iter().map(|node| node.task_id).collect();
        self.collapsed_agent_nodes.retain(|id| present.contains(id));
        self.rows_changed();
    }

    /// Keep presentation-only selection scoped to the active project.
    pub fn set_project_scope(&mut self, project_id: Option<&str>) {
        let project_id = project_id.map(str::to_string);
        if self.scope_project_id != project_id {
            self.scope_project_id = project_id;
            self.focused_target = None;
            self.focused_position = None;
            self.scroll_offset = 0;
        }
    }

    /// Begin one frame's population.
    ///
    /// Focus reconciliation runs once, at [`Self::end_population`], instead
    /// of after each of the four row setters. The setters' other callers are
    /// unaffected: outside a population they still reconcile themselves.
    pub fn begin_population(&mut self) {
        self.population_in_progress = true;
    }

    /// End the population, reconciling focus once against the final rows.
    pub fn end_population(&mut self) {
        self.population_in_progress = false;
        self.reconcile_focus();
    }

    /// Reconcile focus after a row setter, unless a population will do it.
    fn rows_changed(&mut self) {
        if !self.population_in_progress {
            self.reconcile_focus();
        }
    }

    /// Whether populating from `inputs` would change anything this widget renders.
    ///
    /// Equality means the population is a no-op, so a frame whose inputs did not
    /// move can skip it, and anything that differs forces it — the gate cannot
    /// drop an update it did not account for.
    pub fn population_is_current(&self, inputs: &SidebarPopulationInputs<'_>) -> bool {
        self.scope_project_id.as_deref() == inputs.project_scope
            && match inputs.session {
                // The population only writes a session when one exists; a
                // missing session leaves the last known one in place.
                Some(session) => self.session.as_ref() == Some(session),
                None => true,
            }
            && self.agent == inputs.agent
            && self.model == inputs.model
            && self.provider == inputs.provider
            && match inputs.thinking {
                Some(thinking) => self.session_vitals.thinking.as_deref() == Some(thinking),
                None => true,
            }
            && self.file_changes_match(inputs.file_changes)
            && self.git_matches(inputs.git, inputs.git_fallback_root)
            && self.goal.as_deref() == inputs.goal
            && self.plan_matches(inputs.plan)
            && self.live_work_status == inputs.live_work_status
    }

    /// Compare the session's changed files with the rows already copied.
    ///
    /// The comparison is against the sidebar's own copy, so an unchanged
    /// list costs no allocation — which is exactly the work the population
    /// step exists to avoid repeating.
    fn file_changes_match(&self, changes: &[ChangedFile]) -> bool {
        self.file_changes.len() == changes.len()
            && self
                .file_changes
                .iter()
                .zip(changes)
                .all(|(stored, incoming)| {
                    stored.path.as_str() == incoming.path.to_string_lossy().as_ref()
                        && stored.action == incoming.action
                        && stored.diff_preview == incoming.diff_preview
                        && stored.diff_state == incoming.diff_state
                })
    }

    /// Compare the git cache's displayed fields with the sidebar's copy.
    fn git_matches(&self, git: Option<&GitSidebarState>, fallback_root: Option<&str>) -> bool {
        let Some(git) = git else {
            // The population's no-session arm writes the defaults.
            return self.project_root.is_none()
                && self.git_branch.is_none()
                && !self.git_dirty
                && self.git_staged_count == 0
                && self.git_unstaged_count == 0
                && self.git_untracked_count == 0
                && self.git_conflicted_count == 0
                && self.git_ahead.is_none()
                && self.git_behind.is_none()
                && !self.git_loading
                && !self.git_repository_absent
                && self.git_error.is_none();
        };
        let root = git.root.as_deref().or(fallback_root);
        let repository_absent = git.last_refreshed.is_some()
            && git.root.is_none()
            && git.branch.is_none()
            && !git.loading
            && git.error.is_none();
        self.project_root.as_deref() == root
            && self.git_repository_absent == repository_absent
            && self.git_branch.as_deref() == git.branch.as_deref()
            && self.git_dirty == git.dirty
            && self.git_staged_count == git.staged_count
            && self.git_unstaged_count == git.unstaged_count
            && self.git_untracked_count == git.untracked_count
            && self.git_conflicted_count == git.conflicted_count
            && self.git_ahead == git.ahead
            && self.git_behind == git.behind
            && self.git_loading == git.loading
            && self.git_error.as_deref() == git.error.as_deref()
    }

    /// Compare the plan's displayed fields. `updated_at` is not displayed,
    /// so a clock-only change is not a reason to repopulate.
    fn plan_matches(&self, plan: Option<&AgentPlan>) -> bool {
        match (self.plan.as_ref(), plan) {
            (None, None) => true,
            (Some(stored), Some(incoming)) => {
                stored.items.len() == incoming.items.len()
                    && stored
                        .items
                        .iter()
                        .zip(&incoming.items)
                        .all(|(left, right)| {
                            left.id == right.id
                                && left.text == right.text
                                && left.status == right.status
                                && left.note == right.note
                        })
            }
            _ => false,
        }
    }

    pub fn is_focused(&self) -> bool {
        self.focused_target.is_some()
    }

    pub fn focus_sidebar(&mut self) -> bool {
        self.reconcile_focus();
        if self.focused_target.is_none() {
            self.set_focused_target(self.focus_targets().into_iter().next());
        }
        self.focused_target.is_some()
    }

    pub fn blur_sidebar(&mut self) {
        self.focused_target = None;
        self.focused_position = None;
    }

    pub fn focused_target(&self) -> Option<&SidebarFocusTarget> {
        self.focused_target.as_ref()
    }

    /// Keep the selected logical row inside the rendered viewport.
    pub fn ensure_focused_visible(&mut self, area: Rect) {
        let Some(target) = self.focused_target.as_ref() else {
            return;
        };
        let target = match target {
            SidebarFocusTarget::Section(section) => HoveredElement::Section(*section),
            SidebarFocusTarget::Subagent(task_id) => HoveredElement::Subagent(task_id.clone()),
            SidebarFocusTarget::Job(job_id) => HoveredElement::Job(job_id.clone()),
            SidebarFocusTarget::McpServer(index) => HoveredElement::McpServer(*index),
            SidebarFocusTarget::FileChange(index) => HoveredElement::FileChange(*index),
            SidebarFocusTarget::ToolProgram(id) => HoveredElement::ToolProgram(id.clone()),
            SidebarFocusTarget::AgentRun(id) => HoveredElement::AgentRun(id.clone()),
            SidebarFocusTarget::AgentTreeNode(id) => HoveredElement::AgentTreeNode(*id),
            SidebarFocusTarget::Convergence(id) => HoveredElement::Convergence(id.clone()),
            SidebarFocusTarget::Snippet(id) => HoveredElement::Snippet(id.clone()),
            SidebarFocusTarget::Skill(name) => HoveredElement::Skill(name.clone()),
        };
        let Some(line) = self
            .line_targets()
            .iter()
            .position(|candidate| candidate == &target)
        else {
            return;
        };
        let viewport = sidebar_content_height(area) as usize;
        if line < self.scroll_offset {
            self.scroll_offset = line;
        } else if viewport > 0 && line >= self.scroll_offset + viewport {
            self.scroll_offset = line + 1 - viewport;
        }
        self.scroll_offset = self.scroll_offset.min(self.max_scroll(area));
    }

    pub fn set_convergences(&mut self, convergences: Vec<SidebarConvergence>) {
        self.convergences = convergences;
    }

    pub fn set_snippets_loading(&mut self) {
        self.snippets_state = SidebarSnippetState::Loading;
    }

    pub fn set_snippets(&mut self, snippets: Vec<SidebarSnippet>) {
        self.snippets = snippets;
        self.snippets_state = SidebarSnippetState::Loaded;
    }

    pub fn set_snippets_unavailable(&mut self, reason: String) {
        self.snippets.clear();
        self.snippets_state = SidebarSnippetState::Unavailable(reason);
    }

    pub fn snippets(&self) -> &[SidebarSnippet] {
        &self.snippets
    }

    pub fn snippets_unavailable(&self) -> Option<&str> {
        match &self.snippets_state {
            SidebarSnippetState::Unavailable(reason) => Some(reason),
            SidebarSnippetState::Unknown
            | SidebarSnippetState::Loading
            | SidebarSnippetState::Loaded => None,
        }
    }

    pub fn snippets_loading(&self) -> bool {
        matches!(&self.snippets_state, SidebarSnippetState::Loading)
    }

    pub fn toggle_focused(&mut self) -> SidebarActivation {
        let activation = self.activate_focused();
        match &activation {
            SidebarActivation::ToggleSection => {
                if let Some(SidebarFocusTarget::Section(section)) = self.focused_target.clone() {
                    self.toggle_section(section);
                }
            }
            SidebarActivation::ToggleAgentNode(task_id) => {
                if !self.collapsed_agent_nodes.insert(*task_id) {
                    self.collapsed_agent_nodes.remove(task_id);
                }
            }
            SidebarActivation::None
            | SidebarActivation::InspectRun(_)
            | SidebarActivation::InspectSubagent(_)
            | SidebarActivation::InspectJob(_)
            | SidebarActivation::InsertSnippet(_)
            | SidebarActivation::Skill(_) => {}
        }
        self.reconcile_focus();
        activation
    }

    pub fn focus_next(&mut self) {
        self.move_focus(1);
    }

    pub fn focus_prev(&mut self) {
        self.move_focus(-1);
    }

    pub fn focus_page_next(&mut self, area: Rect) {
        self.move_focus(scroll_step(area) as isize);
    }

    pub fn focus_page_prev(&mut self, area: Rect) {
        self.move_focus(-(scroll_step(area) as isize));
    }

    pub fn collapse_or_parent(&mut self) {
        let Some(target) = self.focused_target.clone() else {
            return;
        };
        match target {
            SidebarFocusTarget::Section(section) => self.set_section_collapsed(section, true),
            SidebarFocusTarget::AgentTreeNode(task_id) => {
                let parent = self
                    .agent_tree
                    .iter()
                    .find(|node| node.task_id == task_id)
                    .and_then(|node| node.parent_task_id);
                if let Some(parent) = parent {
                    let target = SidebarFocusTarget::AgentTreeNode(parent);
                    if self.focus_targets().contains(&target) {
                        self.focused_target = Some(target.clone());
                        self.focused_position =
                            self.focus_targets().iter().position(|item| item == &target);
                    }
                }
            }
            _ => {}
        }
        self.reconcile_focus();
    }

    pub fn expand_focused(&mut self) {
        let Some(target) = self.focused_target.clone() else {
            return;
        };
        match target {
            SidebarFocusTarget::Section(section) => self.set_section_collapsed(section, false),
            SidebarFocusTarget::AgentTreeNode(task_id) => {
                self.collapsed_agent_nodes.remove(&task_id);
            }
            _ => {}
        }
        self.reconcile_focus();
    }

    /// Focus the row at a click's coordinates; hover state is not required.
    pub fn focus_at(&mut self, x: u16, y: u16, area: Option<Rect>) {
        self.set_hover_position(x, y, area);
        self.focus_hovered();
    }

    pub fn focus_hovered(&mut self) {
        self.focused_target = Self::hovered_to_focus(&self.hovered_element);
        self.focused_position = self
            .focused_target
            .as_ref()
            .and_then(|target| self.focus_targets().iter().position(|item| item == target));
        self.reconcile_focus();
    }

    pub fn activate_focused(&mut self) -> SidebarActivation {
        match self.focused_target.clone() {
            Some(SidebarFocusTarget::Section(_)) => SidebarActivation::ToggleSection,
            Some(SidebarFocusTarget::AgentTreeNode(task_id)) => {
                let has_children = self
                    .agent_tree
                    .iter()
                    .any(|node| node.parent_task_id == Some(task_id));
                if has_children {
                    SidebarActivation::ToggleAgentNode(task_id)
                } else {
                    self.run_id_for_task(task_id)
                        .map(SidebarActivation::InspectRun)
                        .unwrap_or(SidebarActivation::None)
                }
            }
            Some(SidebarFocusTarget::AgentRun(run_id)) => SidebarActivation::InspectRun(run_id),
            Some(SidebarFocusTarget::Subagent(task_id)) => {
                SidebarActivation::InspectSubagent(task_id)
            }
            Some(SidebarFocusTarget::Job(job_id)) => SidebarActivation::InspectJob(job_id),
            Some(SidebarFocusTarget::Snippet(id)) => SidebarActivation::InsertSnippet(
                self.snippets
                    .iter()
                    .find(|snippet| snippet.id == id)
                    .map(|snippet| snippet.title.clone())
                    .unwrap_or(id),
            ),
            Some(SidebarFocusTarget::Skill(name)) => SidebarActivation::Skill(name),
            Some(SidebarFocusTarget::McpServer(_))
            | Some(SidebarFocusTarget::FileChange(_))
            | Some(SidebarFocusTarget::ToolProgram(_))
            | Some(SidebarFocusTarget::Convergence(_)) => SidebarActivation::None,
            None => SidebarActivation::None,
        }
    }

    pub fn focused_name(&self) -> Option<&str> {
        match self.focused_target.as_ref() {
            Some(SidebarFocusTarget::AgentRun(run_id)) => Some(run_id),
            Some(SidebarFocusTarget::ToolProgram(program_id)) => Some(program_id),
            Some(SidebarFocusTarget::Convergence(id)) => Some(id),
            _ => None,
        }
    }

    fn focus_targets(&self) -> Vec<SidebarFocusTarget> {
        let mut targets = Vec::new();
        if self.goal.is_some() {
            targets.push(SidebarFocusTarget::Section(SidebarSection::Goal));
        }
        if self
            .plan
            .as_ref()
            .is_some_and(|plan| !plan.items.is_empty())
        {
            targets.push(SidebarFocusTarget::Section(SidebarSection::Plan));
        }
        if !self.todos.is_empty() || self.sections.contains_id("todos") {
            // The **header** is focusable — Enter folds and unfolds the section.
            // The rows are not: a todo row's activation was
            // `SidebarActivation::None`, so the highlight landed on a row with
            // no action behind it, and `j`/`k` walked through every one of
            // them. The mouse map still resolves them (see `line_targets`).
            targets.push(SidebarFocusTarget::Section(SidebarSection::Todos));
        }
        if !self.subagents.is_empty() || self.sections.contains_id("subagents") {
            targets.push(SidebarFocusTarget::Section(SidebarSection::Subagents));
            if !self.subagents_collapsed {
                targets.extend(
                    self.subagents
                        .iter()
                        .map(|row| SidebarFocusTarget::Subagent(row.identity_key().to_string())),
                );
            }
        }
        if !self.jobs.is_empty() || self.sections.contains_id("jobs") {
            targets.push(SidebarFocusTarget::Section(SidebarSection::Jobs));
            if !self.jobs_collapsed {
                targets.extend(
                    self.jobs
                        .iter()
                        .map(|job| SidebarFocusTarget::Job(job.job_id.clone())),
                );
            }
        }
        if self.sections.contains_id("mcp") && !self.mcp_servers.is_empty() {
            targets.extend((0..self.mcp_servers.len()).map(SidebarFocusTarget::McpServer));
        }
        if !self.file_changes.is_empty() {
            targets.push(SidebarFocusTarget::Section(SidebarSection::FileChanges));
            if !self.file_changes_collapsed {
                targets.extend((0..self.file_changes.len()).map(SidebarFocusTarget::FileChange));
            }
        }
        if !self.tool_programs.is_empty() {
            targets.push(SidebarFocusTarget::Section(SidebarSection::ToolPrograms));
            if !self.tool_programs_collapsed {
                targets.extend(
                    self.tool_programs
                        .iter()
                        .map(|program| SidebarFocusTarget::ToolProgram(program.program_id.clone())),
                );
            }
        }
        if !self.agent_tree.is_empty() || !self.agent_runs.is_empty() || !self.run_groups.is_empty()
        {
            targets.push(SidebarFocusTarget::Section(SidebarSection::AgentRuns));
            if !self.agent_runs_collapsed {
                if !self.agent_tree.is_empty() {
                    targets.extend(
                        self.visible_agent_tree_rows()
                            .into_iter()
                            .map(|row| SidebarFocusTarget::AgentTreeNode(row.node.task_id)),
                    );
                }
                targets.extend(
                    self.detached_runs()
                        .map(|run| SidebarFocusTarget::AgentRun(run.run_id.clone())),
                );
            }
        }
        if !self.convergences.is_empty() {
            targets.push(SidebarFocusTarget::Section(SidebarSection::Convergences));
            if !self.convergences_collapsed {
                targets.extend(
                    self.convergences
                        .iter()
                        .map(|item| SidebarFocusTarget::Convergence(item.convergence_id.clone())),
                );
            }
        }
        if self.sections.contains_id("snippets")
            && matches!(&self.snippets_state, SidebarSnippetState::Loaded)
        {
            targets.extend(
                self.snippets
                    .iter()
                    .map(|snippet| SidebarFocusTarget::Snippet(snippet.id.clone())),
            );
        }
        if self.sections.contains_id("skills") {
            targets.extend(
                self.skills
                    .iter()
                    .map(|skill| SidebarFocusTarget::Skill(skill.name.clone())),
            );
        }
        targets
    }

    fn move_focus(&mut self, delta: isize) {
        let targets = self.focus_targets();
        if targets.is_empty() {
            self.focused_target = None;
            return;
        }
        let current = self
            .focused_target
            .as_ref()
            .and_then(|target| targets.iter().position(|candidate| candidate == target));
        let next = match current {
            Some(index) => (index as isize + delta).clamp(0, targets.len() as isize - 1) as usize,
            None if delta < 0 => 0,
            None => 0,
        };
        self.focused_target = targets.get(next).cloned();
        self.focused_position = Some(next);
    }

    fn reconcile_focus(&mut self) {
        let targets = self.focus_targets();
        let Some(current) = self.focused_target.clone() else {
            return;
        };
        if targets.contains(&current) {
            self.focused_position = targets.iter().position(|target| target == &current);
            return;
        }
        self.focused_target = self
            .focused_position
            .and_then(|index| targets.get(index.min(targets.len().saturating_sub(1))))
            .cloned();
        self.focused_position = self
            .focused_target
            .as_ref()
            .and_then(|target| targets.iter().position(|candidate| candidate == target));
    }

    fn set_focused_target(&mut self, target: Option<SidebarFocusTarget>) {
        self.focused_target = target;
        self.focused_position = self.focused_target.as_ref().and_then(|current| {
            self.focus_targets()
                .iter()
                .position(|candidate| candidate == current)
        });
    }

    fn hovered_to_focus(hovered: &HoveredElement) -> Option<SidebarFocusTarget> {
        match hovered {
            HoveredElement::Section(section) => Some(SidebarFocusTarget::Section(*section)),
            HoveredElement::Snippet(id) => Some(SidebarFocusTarget::Snippet(id.clone())),
            HoveredElement::Skill(name) => Some(SidebarFocusTarget::Skill(name.clone())),
            // A todo row is not a focus target, so a hovered todo must resolve
            // to something that **is** one — the section header that owns the
            // todo rows. Resolving it to `None` would be worse than either:
            // `focus_hovered` would clear the focus outright, and the next
            // navigation key would fall through `move_focus`'s no-current
            // branch and jump to index 0, yanking the panel to the top.
            //
            // The header is in the focus list whenever there are todos to
            // show, and a hovered todo can only exist while there are.
            HoveredElement::Todo(_) => Some(SidebarFocusTarget::Section(SidebarSection::Todos)),
            HoveredElement::Subagent(task_id) => {
                Some(SidebarFocusTarget::Subagent(task_id.clone()))
            }
            HoveredElement::Job(job_id) => Some(SidebarFocusTarget::Job(job_id.clone())),
            HoveredElement::McpServer(index) => Some(SidebarFocusTarget::McpServer(*index)),
            HoveredElement::FileChange(index) => Some(SidebarFocusTarget::FileChange(*index)),
            HoveredElement::ToolProgram(id) => Some(SidebarFocusTarget::ToolProgram(id.clone())),
            HoveredElement::AgentRun(id) => Some(SidebarFocusTarget::AgentRun(id.clone())),
            HoveredElement::AgentTreeNode(id) => Some(SidebarFocusTarget::AgentTreeNode(*id)),
            HoveredElement::Convergence(id) => Some(SidebarFocusTarget::Convergence(id.clone())),
            HoveredElement::None => None,
        }
    }

    fn toggle_section(&mut self, section: SidebarSection) {
        match section {
            SidebarSection::Goal => self.goal_collapsed = !self.goal_collapsed,
            SidebarSection::Plan => self.plan_collapsed = !self.plan_collapsed,
            SidebarSection::Todos => self.todos_collapsed = !self.todos_collapsed,
            SidebarSection::Subagents => self.subagents_collapsed = !self.subagents_collapsed,
            SidebarSection::Jobs => self.jobs_collapsed = !self.jobs_collapsed,
            SidebarSection::FileChanges => {
                self.file_changes_collapsed = !self.file_changes_collapsed
            }
            SidebarSection::ToolPrograms => {
                self.tool_programs_collapsed = !self.tool_programs_collapsed
            }
            SidebarSection::AgentRuns => self.agent_runs_collapsed = !self.agent_runs_collapsed,
            SidebarSection::Convergences => {
                self.convergences_collapsed = !self.convergences_collapsed
            }
        }
    }

    fn set_section_collapsed(&mut self, section: SidebarSection, collapsed: bool) {
        match section {
            SidebarSection::Goal => self.goal_collapsed = collapsed,
            SidebarSection::Plan => self.plan_collapsed = collapsed,
            SidebarSection::Todos => self.todos_collapsed = collapsed,
            SidebarSection::Subagents => self.subagents_collapsed = collapsed,
            SidebarSection::Jobs => self.jobs_collapsed = collapsed,
            SidebarSection::FileChanges => self.file_changes_collapsed = collapsed,
            SidebarSection::ToolPrograms => self.tool_programs_collapsed = collapsed,
            SidebarSection::AgentRuns => self.agent_runs_collapsed = collapsed,
            SidebarSection::Convergences => self.convergences_collapsed = collapsed,
        }
    }

    fn run_id_for_task(&self, task_id: u64) -> Option<String> {
        self.agent_runs
            .iter()
            .find(|run| run.task_id.as_deref().and_then(|s| s.parse::<u64>().ok()) == Some(task_id))
            .map(|run| run.run_id.clone())
    }

    fn detached_runs(&self) -> impl Iterator<Item = &SidebarAgentRun> {
        self.agent_runs.iter().filter(|run| {
            match run.task_id.as_deref().and_then(|s| s.parse::<u64>().ok()) {
                // Integer comparison: no per-comparison `to_string()` alloc.
                Some(id) => !self.agent_tree.iter().any(|node| node.task_id == id),
                // No task id never matches a tree node, so it is detached
                // (preserves the previous `None == Some(..)` behavior).
                None => true,
            }
        })
    }

    fn visible_agent_tree_rows(&self) -> Vec<SidebarAgentTreeRow> {
        let mut by_id = HashMap::new();
        for node in self.agent_tree.iter().cloned() {
            by_id.insert(node.task_id, node);
        }
        let mut children: HashMap<Option<u64>, Vec<u64>> = HashMap::new();
        for node in &self.agent_tree {
            let parent = node.parent_task_id.filter(|id| by_id.contains_key(id));
            children.entry(parent).or_default().push(node.task_id);
        }
        let mut output = Vec::new();
        let mut visited = HashSet::new();
        for id in children.get(&None).into_iter().flatten().copied() {
            self.append_agent_tree_row(id, 0, &by_id, &children, &mut visited, &mut output);
        }
        // A malformed cycle must not hide all remaining bounded nodes.
        for node in &self.agent_tree {
            if !visited.contains(&node.task_id)
                && !self.hidden_by_collapsed_ancestor(node.task_id, &by_id)
            {
                self.append_agent_tree_row(
                    node.task_id,
                    0,
                    &by_id,
                    &children,
                    &mut visited,
                    &mut output,
                );
            }
        }
        output
    }

    fn append_agent_tree_row(
        &self,
        id: u64,
        depth: usize,
        by_id: &HashMap<u64, AgentTreeNodeProjection>,
        children: &HashMap<Option<u64>, Vec<u64>>,
        visited: &mut HashSet<u64>,
        output: &mut Vec<SidebarAgentTreeRow>,
    ) {
        if !visited.insert(id) {
            return;
        }
        let Some(node) = by_id.get(&id).cloned() else {
            return;
        };
        let has_children = children
            .get(&Some(id))
            .is_some_and(|items| !items.is_empty());
        output.push(SidebarAgentTreeRow {
            node,
            depth,
            has_children,
            collapsed: self.collapsed_agent_nodes.contains(&id),
        });
        if !self.collapsed_agent_nodes.contains(&id) {
            for child in children.get(&Some(id)).into_iter().flatten().copied() {
                self.append_agent_tree_row(child, depth + 1, by_id, children, visited, output);
            }
        }
    }

    fn hidden_by_collapsed_ancestor(
        &self,
        id: u64,
        by_id: &HashMap<u64, AgentTreeNodeProjection>,
    ) -> bool {
        let mut current = id;
        let mut seen = HashSet::new();
        while let Some(parent) = by_id.get(&current).and_then(|node| node.parent_task_id) {
            if !seen.insert(parent) {
                return false;
            }
            if self.collapsed_agent_nodes.contains(&parent) {
                return true;
            }
            if !by_id.contains_key(&parent) {
                return false;
            }
            current = parent;
        }
        false
    }

    pub fn scroll_up(&mut self, area: Rect) {
        self.scroll_offset = self.scroll_offset.saturating_sub(scroll_step(area));
    }

    pub fn scroll_down(&mut self, area: Rect) {
        self.scroll_offset = (self.scroll_offset + scroll_step(area)).min(self.max_scroll(area));
    }

    pub fn toggle_hovered_section(&mut self) -> bool {
        let HoveredElement::Section(section) = self.hovered_element else {
            return false;
        };

        self.focused_target = Some(SidebarFocusTarget::Section(section));
        self.toggle_section(section);
        self.reconcile_focus();
        true
    }

    pub fn max_scroll(&self, area: Rect) -> usize {
        let viewport_height = sidebar_content_height(area) as usize;
        self.content_lines(area.width)
            .len()
            .saturating_sub(viewport_height)
    }

    pub fn set_hover_position(&mut self, x: u16, y: u16, area: Option<Rect>) {
        if let Some(area) = area {
            let rel_y = y.saturating_sub(area.y);
            let rel_x = x.saturating_sub(area.x);

            if rel_x > 0 && rel_x < area.width && rel_y > 0 && rel_y < area.height {
                self.hovered_element = self.element_at(rel_x, rel_y);
                self.tooltip_text = self.get_tooltip_for_hover();
            } else {
                self.hovered_element = HoveredElement::None;
                self.tooltip_text.clear();
            }
        }
    }

    pub fn clear_hover(&mut self) {
        self.hovered_element = HoveredElement::None;
        self.tooltip_text.clear();
    }

    pub fn get_tooltip(&self) -> Option<&str> {
        if self.tooltip_text.is_empty() {
            None
        } else {
            Some(&self.tooltip_text)
        }
    }

    fn element_at(&self, _x: u16, y: u16) -> HoveredElement {
        let visible_y = y.saturating_sub(1) as usize;
        self.line_targets()
            .get(self.scroll_offset + visible_y)
            .cloned()
            .unwrap_or(HoveredElement::None)
    }

    fn line_targets(&self) -> Vec<HoveredElement> {
        let mut targets = Vec::new();
        let vitals_rows = self
            .session_vitals
            .paint(&self.theme, &self.sections, 1)
            .len();
        if vitals_rows > 0 {
            targets.extend(std::iter::repeat_with(|| HoveredElement::None).take(vitals_rows + 1));
        }
        let pinned_rows = targets.len();
        let mut section_ranges = Vec::new();
        let session_start = targets.len();

        targets.push(HoveredElement::None);
        if self.session.is_some() {
            targets.push(HoveredElement::None);
            targets.push(HoveredElement::None);
            if self
                .session
                .as_ref()
                .and_then(|s| s.share_url.as_ref())
                .is_some()
            {
                targets.push(HoveredElement::None);
            }
        } else {
            targets.push(HoveredElement::None);
        }
        if self.live_work_status.is_some() {
            targets.push(HoveredElement::None);
        }
        section_ranges.push(("session", session_start, targets.len()));

        targets.push(HoveredElement::None);
        let git_start = targets.len();
        targets.push(HoveredElement::None);
        targets.push(HoveredElement::None);
        if self.git_branch.is_some() && self.git_dirty {
            targets.push(HoveredElement::None);
        }
        if self.git_branch.is_some()
            && (self.git_staged_count > 0
                || self.git_unstaged_count > 0
                || self.git_untracked_count > 0
                || self.git_conflicted_count > 0)
        {
            targets.push(HoveredElement::None);
        }
        if self.git_branch.is_some() && (self.git_ahead.is_some() || self.git_behind.is_some()) {
            targets.push(HoveredElement::None);
        }
        section_ranges.push(("git", git_start, targets.len()));

        targets.push(HoveredElement::None);
        let config_start = targets.len();
        targets.push(HoveredElement::None);
        targets.push(HoveredElement::None);
        if !self.provider.is_empty() {
            targets.push(HoveredElement::None);
        }
        targets.push(HoveredElement::None);
        section_ranges.push(("config", config_start, targets.len()));

        if self.goal.is_some() {
            targets.push(HoveredElement::None);
            let goal_start = targets.len();
            targets.push(HoveredElement::Section(SidebarSection::Goal));
            if !self.goal_collapsed {
                targets.push(HoveredElement::None);
            }
            section_ranges.push(("goal", goal_start, targets.len()));
        }

        if let Some(ref plan) = self.plan {
            if !plan.items.is_empty() {
                targets.push(HoveredElement::None);
                let plan_start = targets.len();
                targets.push(HoveredElement::Section(SidebarSection::Plan));
                if !self.plan_collapsed {
                    for _ in &plan.items {
                        targets.push(HoveredElement::None);
                    }
                }
                section_ranges.push(("plan", plan_start, targets.len()));
            }
        }

        if !self.todos.is_empty() || self.sections.contains_id("todos") {
            targets.push(HoveredElement::None);
            let todos_start = targets.len();
            targets.push(HoveredElement::Section(SidebarSection::Todos));
            if !self.todos_collapsed {
                if self.todos.is_empty() {
                    targets.push(HoveredElement::None);
                }
                for i in 0..self.todos.len() {
                    targets.push(HoveredElement::Todo(i));
                }
            }
            section_ranges.push(("todos", todos_start, targets.len()));
        }

        if !self.subagents.is_empty() || self.sections.contains_id("subagents") {
            targets.push(HoveredElement::None);
            let subagents_start = targets.len();
            targets.push(HoveredElement::Section(SidebarSection::Subagents));
            if !self.subagents_collapsed {
                if self.subagent_total == 0 {
                    targets.push(HoveredElement::None);
                }
                for row in &self.subagents {
                    targets.push(HoveredElement::Subagent(row.identity_key().to_string()));
                }
                if self.truncated_subagents() > 0 {
                    targets.push(HoveredElement::None);
                }
            }
            section_ranges.push(("subagents", subagents_start, targets.len()));
        }

        if !self.jobs.is_empty() || self.sections.contains_id("jobs") {
            targets.push(HoveredElement::None);
            let jobs_start = targets.len();
            targets.push(HoveredElement::Section(SidebarSection::Jobs));
            if !self.jobs_collapsed {
                if self.job_total == 0 {
                    targets.push(HoveredElement::None);
                }
                for job in &self.jobs {
                    targets.push(HoveredElement::Job(job.job_id.clone()));
                }
                if self.truncated_jobs() > 0 {
                    targets.push(HoveredElement::None);
                }
            }
            section_ranges.push(("jobs", jobs_start, targets.len()));
        }

        if self.sections.contains_id("mcp") {
            targets.push(HoveredElement::None);
            let mcp_start = targets.len();
            targets.push(HoveredElement::None);
            if self.mcp_servers.is_empty() {
                targets.push(HoveredElement::None);
            } else {
                for i in 0..self.mcp_servers.len() {
                    targets.push(HoveredElement::McpServer(i));
                }
            }
            section_ranges.push(("mcp", mcp_start, targets.len()));
        }

        if self.sections.contains_id("snippets") {
            targets.push(HoveredElement::None);
            let snippets_start = targets.len();
            targets.push(HoveredElement::None);
            if !matches!(&self.snippets_state, SidebarSnippetState::Loaded)
                || self.snippets.is_empty()
            {
                targets.push(HoveredElement::None);
            } else {
                for snippet in &self.snippets {
                    targets.push(HoveredElement::Snippet(snippet.id.clone()));
                }
            }
            section_ranges.push(("snippets", snippets_start, targets.len()));
        }

        if self.sections.contains_id("skills") {
            targets.push(HoveredElement::None);
            let skills_start = targets.len();
            targets.push(HoveredElement::None);
            match self.skill_total {
                None | Some(0) => targets.push(HoveredElement::None),
                Some(_) => {
                    for skill in &self.skills {
                        targets.push(HoveredElement::Skill(skill.name.clone()));
                        if !skill.description.is_empty() {
                            targets.push(HoveredElement::None);
                        }
                    }
                    if self.skill_total.unwrap_or_default() > self.skills.len() {
                        targets.push(HoveredElement::None);
                    }
                }
            }
            section_ranges.push(("skills", skills_start, targets.len()));
        }

        if !self.file_changes.is_empty() {
            targets.push(HoveredElement::None);
            let file_changes_start = targets.len();
            targets.push(HoveredElement::Section(SidebarSection::FileChanges));
            if !self.file_changes_collapsed {
                for i in 0..self.file_changes.len() {
                    targets.push(HoveredElement::FileChange(i));
                }
            }
            section_ranges.push(("file-changes", file_changes_start, targets.len()));
        }

        if !self.tool_programs.is_empty() {
            targets.push(HoveredElement::None);
            let tool_programs_start = targets.len();
            targets.push(HoveredElement::Section(SidebarSection::ToolPrograms));
            if !self.tool_programs_collapsed {
                targets.extend(
                    self.tool_programs
                        .iter()
                        .map(|program| HoveredElement::ToolProgram(program.program_id.clone())),
                );
            }
            section_ranges.push(("tool-programs", tool_programs_start, targets.len()));
        }

        if !self.agent_tree.is_empty() || !self.agent_runs.is_empty() || !self.run_groups.is_empty()
        {
            targets.push(HoveredElement::None);
            let agent_runs_start = targets.len();
            targets.push(HoveredElement::Section(SidebarSection::AgentRuns));
            if !self.agent_runs_collapsed {
                for group in &self.run_groups {
                    let rows = 1
                        + group.workstream_claims.len().min(8)
                        + usize::from(group.workstream_claims.len() > 8)
                        + group.workstream_dependencies.len().min(8)
                        + usize::from(group.workstream_dependencies.len() > 8);
                    targets.extend(std::iter::repeat_with(|| HoveredElement::None).take(rows));
                }
                if !self.agent_tree.is_empty() {
                    targets.extend(
                        self.visible_agent_tree_rows()
                            .into_iter()
                            .map(|row| HoveredElement::AgentTreeNode(row.node.task_id)),
                    );
                }
                targets.extend(
                    self.detached_runs()
                        .map(|run| HoveredElement::AgentRun(run.run_id.clone())),
                );
            }
            section_ranges.push(("agent-runs", agent_runs_start, targets.len()));
        }

        if !self.convergences.is_empty() {
            targets.push(HoveredElement::None);
            let convergences_start = targets.len();
            targets.push(HoveredElement::Section(SidebarSection::Convergences));
            if !self.convergences_collapsed {
                for convergence in &self.convergences {
                    targets.push(HoveredElement::Convergence(
                        convergence.convergence_id.clone(),
                    ));
                }
            }
            section_ranges.push(("convergences", convergences_start, targets.len()));
        }

        order_sidebar_rows(
            &targets[..pinned_rows],
            &targets,
            &section_ranges,
            &self.sections,
            HoveredElement::None,
        )
    }

    fn content_lines(&self, area_width: u16) -> Vec<Line<'static>> {
        crate::render_cost::count_sidebar_line_build();
        let mut lines = Vec::new();
        let mut section_ranges = Vec::new();
        let width = area_width as usize;

        let vitals = self
            .session_vitals
            .paint(&self.theme, &self.sections, area_width);
        if !vitals.is_empty() {
            lines.extend(vitals);
            lines.push(Line::from(""));
        }
        let pinned_rows = lines.len();

        let session_start = lines.len();
        if let Some(sess) = &self.session {
            let title = clean_inline_text(&sess.title, width);
            lines.push(Line::from(Span::styled(
                title,
                Style::default()
                    .fg(self.theme.primary)
                    .add_modifier(Modifier::BOLD),
            )));
            lines.push(Line::from(vec![
                Span::styled("id: ", Style::default().fg(self.theme.muted)),
                Span::raw(sess.id.chars().take(8).collect::<String>()),
            ]));
            if let Some(ref url) = sess.share_url {
                lines.push(Line::from(vec![
                    Span::styled("shared: ", Style::default().fg(self.theme.success)),
                    Span::raw(clean_inline_text(url, width.saturating_sub(10))),
                ]));
            }
        } else {
            lines.push(self.section_header(" Session "));
            lines.push(Line::from(Span::styled(
                "no session",
                Style::default().fg(self.theme.muted),
            )));
        }
        if let Some(status) = self.live_work_status {
            let label = match status {
                SidebarLiveWorkStatus::Loading => "live work: loading",
                SidebarLiveWorkStatus::Unavailable => "live work: unavailable",
            };
            lines.push(Line::from(Span::styled(
                label,
                Style::default().fg(self.theme.muted),
            )));
        }

        lines.push(Line::from(""));
        section_ranges.push(("session", session_start, lines.len() - 1));
        let git_start = lines.len();
        lines.push(self.section_header(" Git "));
        let git_branch = if self.git_loading || self.git_error.is_some() {
            None
        } else {
            self.git_branch.as_ref()
        };
        if let Some(branch) = git_branch {
            lines.push(Line::from(vec![
                Span::styled("branch: ", Style::default().fg(self.theme.muted)),
                Span::raw(clean_inline_text(branch, width.saturating_sub(10))),
            ]));
            if self.git_dirty {
                let mut status_spans = vec![Span::styled(
                    "status: ",
                    Style::default().fg(self.theme.warning),
                )];
                let mut parts = Vec::new();
                if self.git_staged_count > 0 {
                    parts.push(format!("{} staged", self.git_staged_count));
                }
                if self.git_unstaged_count > 0 {
                    parts.push(format!("{} unstaged", self.git_unstaged_count));
                }
                if self.git_untracked_count > 0 {
                    parts.push(format!("{} untracked", self.git_untracked_count));
                }
                if self.git_conflicted_count > 0 {
                    parts.push(format!("{} conflicted", self.git_conflicted_count));
                }
                if parts.is_empty() {
                    parts.push("dirty".to_string());
                }
                status_spans.push(Span::raw(parts.join(", ")));
                lines.push(Line::from(status_spans));
            }
            if self.git_ahead.is_some() || self.git_behind.is_some() {
                let mut sync_spans = vec![Span::styled(
                    "sync: ",
                    Style::default().fg(self.theme.muted),
                )];
                let mut sync_parts = Vec::new();
                if let Some(ahead) = self.git_ahead {
                    sync_parts.push(format!("↑{ahead}"));
                }
                if let Some(behind) = self.git_behind {
                    sync_parts.push(format!("↓{behind}"));
                }
                sync_spans.push(Span::raw(sync_parts.join(" ")));
                lines.push(Line::from(sync_spans));
            }
        } else if self.git_loading {
            // A probe is in flight. "not a git repo" would be a lie here,
            // and it was what made a dropped or slow probe look like a
            // repository detection failure.
            lines.push(Line::from(Span::styled(
                "checking git…",
                Style::default().fg(self.theme.muted),
            )));
        } else if let Some(ref err) = self.git_error {
            // Report the actual failure. Collapsing every error into "not a
            // git repo" hid probe timeouts and spawn failures behind a
            // wrong answer.
            let detail: String = err.chars().take(width).collect();
            lines.push(Line::from(Span::styled(
                format!("git: {}", detail.trim()),
                Style::default().fg(self.theme.warning),
            )));
        } else if self.git_repository_absent {
            lines.push(Line::from(Span::styled(
                "git: not a git repo",
                Style::default().fg(self.theme.muted),
            )));
        } else {
            lines.push(Line::from(Span::styled(
                "git: not checked",
                Style::default().fg(self.theme.muted),
            )));
        }

        lines.push(Line::from(""));
        section_ranges.push(("git", git_start, lines.len() - 1));
        let config_start = lines.len();
        lines.push(self.section_header(" Config "));
        lines.push(Line::from(vec![
            Span::styled("agent: ", Style::default().fg(self.theme.muted)),
            Span::raw(clean_inline_text(&self.agent, width.saturating_sub(9))),
        ]));
        if !self.provider.is_empty() {
            lines.push(Line::from(vec![
                Span::styled("provider: ", Style::default().fg(self.theme.muted)),
                Span::raw(clean_inline_text(&self.provider, width.saturating_sub(12))),
            ]));
        }
        let model_short = self.model.split('/').next_back().unwrap_or(&self.model);
        lines.push(Line::from(vec![
            Span::styled("model: ", Style::default().fg(self.theme.muted)),
            Span::raw(clean_inline_text(model_short, width.saturating_sub(9))),
        ]));
        section_ranges.push(("config", config_start, lines.len()));

        let goal_start = lines.len() + 1;
        if self.goal.is_some() {
            lines.push(Line::from(""));
            lines.push(self.collapsible_header_for(
                " Goal ",
                self.goal_collapsed,
                SidebarSection::Goal,
            ));
            if let Some(ref goal) = self.goal {
                if !self.goal_collapsed {
                    lines.push(Line::from(Span::styled(
                        format!("  {}", clean_inline_text(goal, width.saturating_sub(4))),
                        Style::default().fg(self.theme.foreground),
                    )));
                }
            }
        }

        if self.goal.is_some() {
            section_ranges.push(("goal", goal_start, lines.len()));
        }
        let plan_start = lines.len() + 1;
        if let Some(ref plan) = self.plan {
            if !plan.items.is_empty() {
                lines.push(Line::from(""));
                lines.push(self.collapsible_header_for(
                    &format!(" Plan ({}) ", plan.items.len()),
                    self.plan_collapsed,
                    SidebarSection::Plan,
                ));
                if !self.plan_collapsed {
                    for item in &plan.items {
                        let (icon, style) = match item.status {
                            codegg::session::events::PlanItemStatus::Done => {
                                ("[x]", Style::default().fg(self.theme.success))
                            }
                            codegg::session::events::PlanItemStatus::InProgress => {
                                ("[>]", Style::default().fg(self.theme.warning))
                            }
                            codegg::session::events::PlanItemStatus::Skipped => {
                                ("[-]", Style::default().fg(self.theme.muted))
                            }
                            codegg::session::events::PlanItemStatus::Blocked => {
                                ("[?]", Style::default().fg(self.theme.error))
                            }
                            codegg::session::events::PlanItemStatus::Pending => {
                                ("[ ]", Style::default().fg(self.theme.muted))
                            }
                        };
                        lines.push(Line::from(vec![
                            Span::styled(format!("  {} ", icon), style),
                            Span::styled(
                                clean_inline_text(&item.text, width.saturating_sub(8)),
                                Style::default().fg(self.theme.foreground),
                            ),
                        ]));
                    }
                }
            }
        }

        if self
            .plan
            .as_ref()
            .is_some_and(|plan| !plan.items.is_empty())
        {
            section_ranges.push(("plan", plan_start, lines.len()));
        }
        let todos_start = lines.len() + 1;
        if !self.todos.is_empty() || self.sections.contains_id("todos") {
            lines.push(Line::from(""));
            lines.push(self.collapsible_header_for(
                &format!(" Todos ({}) ", self.todos.len()),
                self.todos_collapsed,
                SidebarSection::Todos,
            ));
            if !self.todos_collapsed {
                if self.todos.is_empty() {
                    lines.push(Line::from("  No todos"));
                }
                for todo in &self.todos {
                    let status_icon = match todo.status.as_str() {
                        "completed" => "[x]",
                        "in_progress" => "[>]",
                        _ => "[ ]",
                    };
                    lines.push(Line::from(vec![
                        Span::styled(
                            format!("{status_icon} "),
                            Style::default().fg(self.theme.muted),
                        ),
                        Span::raw(clean_inline_text(&todo.content, width.saturating_sub(6))),
                    ]));
                }
            }
        }

        if !self.todos.is_empty() || self.sections.contains_id("todos") {
            section_ranges.push(("todos", todos_start, lines.len()));
        }
        let subagents_start = lines.len() + 1;
        if !self.subagents.is_empty() || self.sections.contains_id("subagents") {
            lines.push(Line::from(""));
            lines.push(self.collapsible_header_for(
                &format!(" Subagents ({}) ", self.subagent_total),
                self.subagents_collapsed,
                SidebarSection::Subagents,
            ));
            if !self.subagents_collapsed {
                if self.subagent_total == 0 {
                    lines.push(Line::from("  No subagents"));
                }
                for row in &self.subagents {
                    let (icon, style) = self.subagent_glyph(&row.status);
                    let target = SidebarFocusTarget::Subagent(row.identity_key().to_string());
                    let agent = clean_inline_text(&row.agent, 16);
                    let status = clean_inline_text(&row.status, 12);
                    let name = clean_inline_text(&row.name, 24);
                    // Three scannable facts and nothing else: name, agent type,
                    // status. The persona is prose, and a one-line column spent
                    // on prose pushes the facts a reader scans for to the left.
                    // The persona moved to the tab strip, which is the surface
                    // that has room for it — the row still says which run it
                    // is, and the tab says what kind of run it is.
                    let tail = format!(" ({agent}) {status}");
                    let spans = vec![
                        Span::styled(format!("  {icon} "), style),
                        Span::styled(name, Style::default().fg(self.theme.primary)),
                        Span::raw(tail),
                    ];
                    lines.push(self.with_row_style(Line::from(spans), &target));
                }
                let hidden = self.truncated_subagents();
                if hidden > 0 {
                    lines.push(Line::from(Span::styled(
                        format!("    … {hidden} more"),
                        Style::default().fg(self.theme.muted),
                    )));
                }
            }
        }

        if !self.subagents.is_empty() || self.sections.contains_id("subagents") {
            section_ranges.push(("subagents", subagents_start, lines.len()));
        }
        let jobs_start = lines.len() + 1;
        if !self.jobs.is_empty() || self.sections.contains_id("jobs") {
            lines.push(Line::from(""));
            lines.push(self.collapsible_header_for(
                &format!(" Jobs ({}) ", self.job_total),
                self.jobs_collapsed,
                SidebarSection::Jobs,
            ));
            if !self.jobs_collapsed {
                if self.job_total == 0 {
                    lines.push(Line::from("  No jobs"));
                }
                for job in &self.jobs {
                    let (icon, style) = self.job_glyph(job);
                    let target = SidebarFocusTarget::Job(job.job_id.clone());
                    lines.push(self.with_row_style(
                        Line::from(vec![
                            Span::styled(format!("  {icon} "), style),
                            Span::styled(
                                clean_inline_text(&job.kind, 16),
                                Style::default().fg(self.theme.primary),
                            ),
                            Span::raw(format!(
                                " {} {}",
                                clean_inline_text(&job.summary, width.saturating_sub(30)),
                                clean_inline_text(&job.state, 12)
                            )),
                        ]),
                        &target,
                    ));
                }
                let hidden = self.truncated_jobs();
                if hidden > 0 {
                    lines.push(Line::from(Span::styled(
                        format!("    … {hidden} more"),
                        Style::default().fg(self.theme.muted),
                    )));
                }
            }
        }

        if !self.jobs.is_empty() || self.sections.contains_id("jobs") {
            section_ranges.push(("jobs", jobs_start, lines.len()));
        }
        let mcp_start = lines.len() + 1;
        if self.sections.contains_id("mcp") {
            lines.push(Line::from(""));
            if self.mcp_servers.is_empty() {
                lines.push(self.section_header(" MCP Servers "));
                let message = if self.mcp_server_total == Some(0) {
                    "  No MCP servers"
                } else {
                    "  MCP servers unavailable"
                };
                lines.push(Line::from(Span::styled(
                    message,
                    Style::default().fg(self.theme.muted),
                )));
            } else {
                lines.push(
                    self.section_header(&format!(" MCP Servers ({}) ", self.mcp_servers.len())),
                );
                for server in &self.mcp_servers {
                    let (dot, dot_style) = match &server.status {
                        codegg_protocol::core::McpServerStatusDto::Connected => {
                            ("*", Style::default().fg(self.theme.success))
                        }
                        codegg_protocol::core::McpServerStatusDto::Connecting => {
                            ("~", Style::default().fg(self.theme.warning))
                        }
                        codegg_protocol::core::McpServerStatusDto::Error(_) => {
                            ("!", Style::default().fg(self.theme.error))
                        }
                        codegg_protocol::core::McpServerStatusDto::Disabled
                        | codegg_protocol::core::McpServerStatusDto::Disconnected => {
                            ("-", Style::default().fg(self.theme.muted))
                        }
                    };
                    let row = format!(
                        "{} · {} · {} · {} tools",
                        clean_inline_text(&server.name, 32),
                        mcp_status_label(&server.status),
                        mcp_origin_label(&server.origin),
                        server.tool_count
                    );
                    lines.push(Line::from(vec![
                        Span::styled(format!("{dot} "), dot_style),
                        Span::raw(clean_inline_text(&row, width.saturating_sub(4))),
                    ]));
                }
                let hidden = self
                    .mcp_server_total
                    .unwrap_or(self.mcp_servers.len())
                    .saturating_sub(self.mcp_servers.len());
                if hidden > 0 {
                    lines.push(Line::from(Span::styled(
                        format!("  … {hidden} not shown"),
                        Style::default().fg(self.theme.muted),
                    )));
                }
            }
            section_ranges.push(("mcp", mcp_start, lines.len()));
        }

        let snippets_start = lines.len() + 1;
        if self.sections.contains_id("snippets") {
            lines.push(Line::from(""));
            match &self.snippets_state {
                SidebarSnippetState::Unknown | SidebarSnippetState::Loading => {
                    lines.push(self.section_header(" Snippets "));
                    let message = if matches!(&self.snippets_state, SidebarSnippetState::Loading) {
                        "  Loading snippets…"
                    } else {
                        "  Snippets not loaded"
                    };
                    lines.push(Line::from(Span::styled(
                        message,
                        Style::default().fg(self.theme.muted),
                    )));
                }
                SidebarSnippetState::Unavailable(reason) => {
                    lines.push(self.section_header(" Snippets "));
                    lines.push(Line::from(Span::styled(
                        format!(
                            "  {}: {}",
                            crate::components::dialogs::snippet::SNIPPETS_UNAVAILABLE,
                            clean_inline_text(reason, width.saturating_sub(24))
                        ),
                        Style::default().fg(self.theme.muted),
                    )));
                }
                SidebarSnippetState::Loaded if self.snippets.is_empty() => {
                    lines.push(self.section_header(" Snippets "));
                    lines.push(Line::from(Span::styled(
                        "  No snippets",
                        Style::default().fg(self.theme.muted),
                    )));
                }
                SidebarSnippetState::Loaded => {
                    lines.push(
                        self.section_header(&format!(" Snippets ({}) ", self.snippets.len())),
                    );
                    for snippet in &self.snippets {
                        let target = SidebarFocusTarget::Snippet(snippet.id.clone());
                        lines.push(self.with_row_style(
                            Line::from(vec![
                                Span::styled("  ", Style::default()),
                                Span::raw(clean_inline_text(
                                    &snippet.title,
                                    width.saturating_sub(6),
                                )),
                            ]),
                            &target,
                        ));
                    }
                }
            }
            section_ranges.push(("snippets", snippets_start, lines.len()));
        }
        let skills_start = lines.len() + 1;
        if self.sections.contains_id("skills") {
            lines.push(Line::from(""));
            match self.skill_total {
                None => {
                    lines.push(self.section_header(" Skills "));
                    lines.push(Line::from(Span::styled(
                        "  Skills unavailable",
                        Style::default().fg(self.theme.muted),
                    )));
                }
                Some(0) => {
                    lines.push(self.section_header(" Skills "));
                    lines.push(Line::from(Span::styled(
                        "  No skills",
                        Style::default().fg(self.theme.muted),
                    )));
                }
                Some(_) => {
                    lines.push(self.section_header(&format!(" Skills ({}) ", self.skills.len())));
                    for skill in &self.skills {
                        let target = SidebarFocusTarget::Skill(skill.name.clone());
                        let row = format!(
                            "  [{}] {}",
                            skill.source,
                            clean_inline_text(
                                &skill.name,
                                width.saturating_sub(skill.source.len() + 5)
                            )
                        );
                        lines.push(self.with_row_style(
                            Line::from(Span::raw(clean_inline_text(&row, width))),
                            &target,
                        ));
                        if !skill.description.is_empty() {
                            lines.push(Line::from(Span::styled(
                                format!(
                                    "    {}",
                                    clean_inline_text(&skill.description, width.saturating_sub(4))
                                ),
                                Style::default().fg(self.theme.muted),
                            )));
                        }
                    }
                    let hidden = self
                        .skill_total
                        .unwrap_or_default()
                        .saturating_sub(self.skills.len());
                    if hidden > 0 {
                        lines.push(Line::from(Span::styled(
                            format!("  … {hidden} not shown"),
                            Style::default().fg(self.theme.muted),
                        )));
                    }
                }
            }
            section_ranges.push(("skills", skills_start, lines.len()));
        }
        let file_changes_start = lines.len() + 1;
        if !self.file_changes.is_empty() {
            lines.push(Line::from(""));
            lines.push(self.collapsible_header_for(
                &format!(" Modified Files ({}) ", self.file_changes.len()),
                self.file_changes_collapsed,
                SidebarSection::FileChanges,
            ));
            if !self.file_changes_collapsed {
                for change in &self.file_changes {
                    let (stats_text, stats_style) = match &change.diff_state {
                        DiffStatsState::Ready {
                            additions,
                            deletions,
                            ..
                        } => (format!("+{additions} -{deletions}"), Style::default()),
                        DiffStatsState::Pending { .. } => {
                            ("diff...".to_string(), Style::default().fg(self.theme.muted))
                        }
                        DiffStatsState::Skipped { reason, .. } => {
                            (reason.to_string(), Style::default().fg(self.theme.muted))
                        }
                        DiffStatsState::Error { .. } => (
                            "diff err".to_string(),
                            Style::default().fg(self.theme.error),
                        ),
                    };
                    let stats_width = stats_text.len() + 1;
                    let mut spans = vec![
                        Span::styled(
                            format!("  {} ", clean_inline_text(&change.action, 1)),
                            Style::default().fg(self.theme.warning),
                        ),
                        Span::raw(clean_inline_text(
                            &change.path,
                            width.saturating_sub(6 + stats_width),
                        )),
                        Span::raw(" "),
                    ];
                    // For Ready state, split into colored +/- spans.
                    if let DiffStatsState::Ready {
                        additions,
                        deletions,
                        ..
                    } = &change.diff_state
                    {
                        spans.push(Span::styled(
                            format!("+{additions}"),
                            Style::default().fg(self.theme.success),
                        ));
                        spans.push(Span::raw(" "));
                        spans.push(Span::styled(
                            format!("-{deletions}"),
                            Style::default().fg(self.theme.error),
                        ));
                    } else {
                        spans.push(Span::styled(stats_text, stats_style));
                    }
                    lines.push(Line::from(spans));
                }
            }
        }

        if !self.file_changes.is_empty() {
            section_ranges.push(("file-changes", file_changes_start, lines.len()));
        }
        let tool_programs_start = lines.len() + 1;
        if !self.tool_programs.is_empty() {
            lines.push(Line::from(""));
            lines.push(self.collapsible_header_for(
                &format!(" Tool Programs ({}) ", self.tool_programs.len()),
                self.tool_programs_collapsed,
                SidebarSection::ToolPrograms,
            ));
            if !self.tool_programs_collapsed {
                for prog in &self.tool_programs {
                    let state_icon = match prog.state.as_str() {
                        "completed" => ("✓", Style::default().fg(self.theme.success)),
                        "failed" => ("✗", Style::default().fg(self.theme.error)),
                        "running" => ("●", Style::default().fg(self.theme.warning)),
                        "admitted" => ("○", Style::default().fg(self.theme.muted)),
                        _ => ("~", Style::default().fg(self.theme.muted)),
                    };
                    let short_id: String = prog.program_id.chars().take(8).collect();
                    let summary_part = prog
                        .summary
                        .as_deref()
                        .map(|s| format!(" {}", clean_inline_text(s, width.saturating_sub(20))))
                        .unwrap_or_default();
                    let target = SidebarFocusTarget::ToolProgram(prog.program_id.clone());
                    lines.push(self.with_row_style(
                        Line::from(vec![
                            Span::styled(format!("  {} ", state_icon.0), state_icon.1),
                            Span::styled(
                                clean_inline_text(&short_id, 8),
                                Style::default().fg(self.theme.muted),
                            ),
                            Span::raw(format!(" ({})", prog.state)),
                            Span::raw(summary_part),
                        ]),
                        &target,
                    ));
                }
            }
        }

        if !self.tool_programs.is_empty() {
            section_ranges.push(("tool-programs", tool_programs_start, lines.len()));
        }
        let agent_runs_start = lines.len() + 1;
        if !self.agent_tree.is_empty() || !self.agent_runs.is_empty() || !self.run_groups.is_empty()
        {
            lines.push(Line::from(""));
            lines.push(self.collapsible_header_for(
                &format!(
                    " Agent Runs ({}) ",
                    self.agent_tree
                        .len()
                        .max(self.agent_runs.len())
                        .max(self.run_groups.len())
                ),
                self.agent_runs_collapsed,
                SidebarSection::AgentRuns,
            ));
            if !self.agent_runs_collapsed {
                for group in &self.run_groups {
                    let short_id = group.group_id.chars().take(8).collect::<String>();
                    let owner = group.owner_run_id.chars().take(8).collect::<String>();
                    lines.push(Line::from(vec![
                        Span::styled("  Group ", Style::default().fg(self.theme.muted)),
                        Span::styled(short_id, Style::default().fg(self.theme.primary)),
                        Span::raw(format!(
                            " {} · {} active · owner {}",
                            clean_inline_text(&group.status, 24),
                            group.active,
                            owner
                        )),
                    ]));
                    for claim in group.workstream_claims.iter().take(8) {
                        let claim_id = claim.claim_id.chars().take(8).collect::<String>();
                        let claim_owner = claim.owner_id.chars().take(8).collect::<String>();
                        let blocked_dependencies = group
                            .workstream_dependencies
                            .iter()
                            .filter(|dependency| dependency.claim_id == claim.claim_id)
                            .count();
                        lines.push(Line::from(vec![
                            Span::styled("    Claim ", Style::default().fg(self.theme.muted)),
                            Span::styled(claim_id, Style::default().fg(self.theme.primary)),
                            Span::raw(format!(
                                " {} {} → {}",
                                clean_inline_text(&claim.kind, 16),
                                clean_inline_text(&claim.target, 40),
                                clean_inline_text(&claim.state, 16)
                            )),
                            Span::styled(
                                format!(" · owner {claim_owner}"),
                                Style::default().fg(self.theme.muted),
                            ),
                            claim
                                .note
                                .as_deref()
                                .map(|note| {
                                    Span::styled(
                                        format!(" · note: {}", clean_inline_text(note, 64)),
                                        Style::default().fg(self.theme.muted),
                                    )
                                })
                                .unwrap_or_else(|| Span::raw("")),
                            if blocked_dependencies > 0 {
                                Span::styled(
                                    format!(" · {blocked_dependencies} dependencies"),
                                    Style::default().fg(self.theme.warning),
                                )
                            } else {
                                Span::raw("")
                            },
                        ]));
                    }
                    if group.workstream_claims.len() > 8 {
                        lines.push(Line::from(Span::styled(
                            format!("    … {} more claims", group.workstream_claims.len() - 8),
                            Style::default().fg(self.theme.muted),
                        )));
                    }
                    let dependency_count = group.workstream_dependencies.len();
                    for dependency in group.workstream_dependencies.iter().take(8) {
                        lines.push(Line::from(Span::styled(
                            format!(
                                "    Blocked {} waits for {} {}",
                                dependency.claim_id.chars().take(8).collect::<String>(),
                                clean_inline_text(&dependency.prerequisite_kind, 12),
                                dependency
                                    .prerequisite_id
                                    .chars()
                                    .take(12)
                                    .collect::<String>()
                            ),
                            Style::default().fg(self.theme.warning),
                        )));
                    }
                    if dependency_count > 8 {
                        lines.push(Line::from(Span::styled(
                            format!("    … {} more dependencies", dependency_count - 8),
                            Style::default().fg(self.theme.muted),
                        )));
                    }
                }
                if !self.agent_tree.is_empty() {
                    for row in self.visible_agent_tree_rows() {
                        let node = &row.node;
                        let run = self.agent_runs.iter().find(|run| {
                            run.task_id.as_deref() == Some(node.task_id.to_string().as_str())
                        });
                        let (icon, style) = match node.status {
                            AgentTreeStatus::Completed => {
                                ("✓", Style::default().fg(self.theme.success))
                            }
                            AgentTreeStatus::Failed => ("✗", Style::default().fg(self.theme.error)),
                            AgentTreeStatus::Running => {
                                ("●", Style::default().fg(self.theme.warning))
                            }
                        };
                        let marker = if row.has_children {
                            if row.collapsed {
                                "[+]"
                            } else {
                                "[-]"
                            }
                        } else {
                            "  "
                        };
                        let indent = "  ".repeat(row.depth.min(8));
                        let identity = run
                            .map(|run| run.run_id.chars().take(8).collect::<String>())
                            .unwrap_or_else(|| format!("task-{}", node.task_id));
                        let location = run
                            .and_then(|run| run.branch.as_deref().or(run.worktree.as_deref()))
                            .map(|value| {
                                if run.is_some_and(|run| run.read_only_worktree) {
                                    format!(" {value} [read-only]")
                                } else {
                                    format!(" {value}")
                                }
                            })
                            .unwrap_or_default();
                        let commit = run
                            .and_then(|run| run.result_commit.as_deref())
                            .map(|value| {
                                format!(" -> {}", value.chars().take(8).collect::<String>())
                            })
                            .unwrap_or_default();
                        let progress = run
                            .and_then(|run| run.progress.as_deref())
                            .or(node.result_summary.as_deref())
                            .map(|value| {
                                format!(" {}", clean_inline_text(value, width.saturating_sub(25)))
                            })
                            .unwrap_or_default();
                        let target = SidebarFocusTarget::AgentTreeNode(node.task_id);
                        lines.push(self.with_row_style(
                            Line::from(vec![
                                Span::raw(indent),
                                Span::styled(format!("{marker} {icon} "), style),
                                Span::styled(identity, Style::default().fg(self.theme.muted)),
                                Span::raw(format!(
                                    " {}{}{}{}",
                                    node.agent, location, commit, progress
                                )),
                            ]),
                            &target,
                        ));
                    }
                }
                for run in self.detached_runs() {
                    let (icon, style) = if run.attention_required {
                        ("!", Style::default().fg(self.theme.error))
                    } else {
                        match run.status.as_str() {
                            "completed" => ("✓", Style::default().fg(self.theme.success)),
                            "failed" | "cancelled" | "interrupted" => {
                                ("✗", Style::default().fg(self.theme.error))
                            }
                            "running" | "waiting" => ("●", Style::default().fg(self.theme.warning)),
                            _ => ("○", Style::default().fg(self.theme.muted)),
                        }
                    };
                    let id: String = run.run_id.chars().take(8).collect();
                    let location = run
                        .branch
                        .as_deref()
                        .or(run.worktree.as_deref())
                        .map(|value| format!(" {value}"))
                        .unwrap_or_default();
                    let commit = run
                        .result_commit
                        .as_deref()
                        .map(|value| format!(" -> {}", value.chars().take(8).collect::<String>()))
                        .unwrap_or_default();
                    let target = SidebarFocusTarget::AgentRun(run.run_id.clone());
                    lines.push(self.with_row_style(
                        Line::from(vec![
                            Span::styled(format!("  {icon} "), style),
                            Span::styled(id, Style::default().fg(self.theme.muted)),
                            Span::raw(format!(" {}{}{}", run.agent, location, commit)),
                        ]),
                        &target,
                    ));
                }
            }
        }

        if !self.agent_tree.is_empty() || !self.agent_runs.is_empty() || !self.run_groups.is_empty()
        {
            section_ranges.push(("agent-runs", agent_runs_start, lines.len()));
        }
        let convergences_start = lines.len() + 1;
        if !self.convergences.is_empty() {
            lines.push(Line::from(""));
            lines.push(self.collapsible_header_for(
                &format!(" Convergences ({}) ", self.convergences.len()),
                self.convergences_collapsed,
                SidebarSection::Convergences,
            ));
            if !self.convergences_collapsed {
                for convergence in &self.convergences {
                    let awaiting = convergence.awaiting_decision;
                    let terminal = matches!(
                        convergence.status.as_str(),
                        "completed" | "failed" | "cancelled" | "exhausted"
                    );
                    let icon = if awaiting {
                        "?"
                    } else if terminal {
                        "✓"
                    } else {
                        "●"
                    };
                    let style = if awaiting {
                        Style::default().fg(self.theme.warning)
                    } else {
                        Style::default().fg(self.theme.muted)
                    };
                    let id: String = convergence.convergence_id.chars().take(8).collect();
                    let verdict = convergence
                        .verdict_kind
                        .as_deref()
                        .or(convergence.verifier_run_id.as_deref())
                        .unwrap_or("pending");
                    let target =
                        SidebarFocusTarget::Convergence(convergence.convergence_id.clone());
                    lines.push(self.with_row_style(
                        Line::from(vec![
                            Span::styled(format!("  {icon} "), style),
                            Span::styled(id, Style::default().fg(self.theme.muted)),
                            Span::raw(format!(
                                " {} (cycle {}/{}, {} left) P:{}/{} V:{} F:{}",
                                convergence.status,
                                convergence.cycle_ordinal + 1,
                                convergence.max_cycles,
                                convergence.remaining_cycles,
                                convergence.producer_completed,
                                convergence.producer_completed + convergence.producer_active,
                                clean_inline_text(verdict, width.saturating_sub(35)),
                                convergence.last_finding_count,
                            )),
                        ]),
                        &target,
                    ));
                }
            }
        }
        if !self.convergences.is_empty() {
            section_ranges.push(("convergences", convergences_start, lines.len()));
        }

        order_sidebar_rows(
            &lines[..pinned_rows],
            &lines,
            &section_ranges,
            &self.sections,
            Line::from(""),
        )
    }

    fn get_tooltip_for_hover(&self) -> String {
        match &self.hovered_element {
            HoveredElement::Section(section) => match section {
                SidebarSection::Goal => "Click to collapse/expand goal".to_string(),
                SidebarSection::Plan => "Click to collapse/expand plan".to_string(),
                SidebarSection::Todos => "Click to collapse/expand todos".to_string(),
                SidebarSection::Subagents => "Click to collapse/expand subagents".to_string(),
                SidebarSection::Jobs => "Click to collapse/expand jobs".to_string(),
                SidebarSection::FileChanges => {
                    "Click to collapse/expand modified files".to_string()
                }
                SidebarSection::ToolPrograms => {
                    "Click to collapse/expand tool programs".to_string()
                }
                SidebarSection::AgentRuns => "Click to collapse/expand agent runs".to_string(),
                SidebarSection::Convergences => {
                    "Click to collapse/expand convergence runs".to_string()
                }
            },
            HoveredElement::Todo(idx) => self
                .todos
                .get(*idx)
                .map(|todo| format!("Todo: {} [{}]", todo.content, todo.status))
                .unwrap_or_default(),
            HoveredElement::Subagent(task_id) => self
                .subagents
                .iter()
                .find(|row| &row.task_id == task_id)
                .map(|row| {
                    format!(
                        "Subagent {} ({}) — {} — Enter to open its buffer",
                        row.name, row.agent, row.status
                    )
                })
                .unwrap_or_default(),
            HoveredElement::Job(job_id) => self
                .jobs
                .iter()
                .find(|job| &job.job_id == job_id)
                .map(|job| format!("Job {} — {} ({})", job.kind, job.summary, job.state))
                .unwrap_or_default(),
            HoveredElement::McpServer(idx) => self
                .mcp_servers
                .get(*idx)
                .map(|server| {
                    format!(
                        "MCP Server: {} ({}, {}, {} tools)",
                        clean_inline_text(&server.name, 64),
                        mcp_status_label(&server.status),
                        mcp_origin_label(&server.origin),
                        server.tool_count
                    )
                })
                .unwrap_or_default(),
            HoveredElement::FileChange(idx) => self
                .file_changes
                .get(*idx)
                .map(|change| {
                    let stats_str = match &change.diff_state {
                        DiffStatsState::Ready {
                            additions,
                            deletions,
                            ..
                        } => {
                            format!("+{additions} -{deletions}")
                        }
                        DiffStatsState::Pending { .. } => "computing diff...".to_string(),
                        DiffStatsState::Skipped { reason, .. } => format!("skipped: {reason}"),
                        DiffStatsState::Error { message, .. } => format!("error: {message}"),
                    };
                    format!(
                        "Modified: {} ({}, {})",
                        change.path, change.action, stats_str
                    )
                })
                .unwrap_or_default(),
            HoveredElement::ToolProgram(id) => self
                .tool_programs
                .iter()
                .find(|program| &program.program_id == id)
                .map(|program| format!("Tool program: {} ({})", id, program.state))
                .unwrap_or_default(),
            HoveredElement::AgentRun(id) => self
                .agent_runs
                .iter()
                .find(|run| &run.run_id == id)
                .map(|run| format!("Agent run: {} ({}) — Enter to inspect", id, run.status))
                .unwrap_or_default(),
            HoveredElement::AgentTreeNode(task_id) => self
                .agent_tree
                .iter()
                .find(|node| node.task_id == *task_id)
                .map(|node| {
                    format!(
                        "Agent {} ({:?}) — Enter to inspect",
                        node.agent, node.status
                    )
                })
                .unwrap_or_default(),
            HoveredElement::Convergence(id) => self
                .convergences
                .iter()
                .find(|item| &item.convergence_id == id)
                .map(|item| format!("Convergence: {} ({})", id, item.status))
                .unwrap_or_default(),
            HoveredElement::Snippet(id) => self
                .snippets
                .iter()
                .find(|snippet| &snippet.id == id)
                .map(|snippet| {
                    format!(
                        "Snippet: {} — Enter to insert",
                        clean_inline_text(&snippet.title, 64)
                    )
                })
                .unwrap_or_default(),
            HoveredElement::Skill(name) => {
                format!("Skill: {} — Enter to inspect", clean_inline_text(name, 64))
            }
            HoveredElement::None => String::new(),
        }
    }

    /// Status glyph for a subagent row.
    ///
    /// Matches on the lowercase token rather than an exact string, because the
    /// projection spells statuses inconsistently across producers — the same
    /// tolerance [`crate::app::state::subagents::SubagentRow::is_running`]
    /// applies, so the glyph and the tab bar's running marker cannot disagree
    /// about the same row. Anything not recognised as terminal draws as live: an
    /// unrecognised or empty token means the producer has not reported a terminal
    /// state, and claiming otherwise would hide work that is still running.
    fn subagent_glyph(&self, status: &str) -> (&'static str, Style) {
        let status = status.trim().to_ascii_lowercase();
        if status.contains("fail") || status.contains("error") {
            ("✗", Style::default().fg(self.theme.error))
        } else if status.contains("complet") || status.contains("succeed") {
            ("✓", Style::default().fg(self.theme.success))
        } else {
            ("●", Style::default().fg(self.theme.warning))
        }
    }

    /// Status glyph for a job row.
    ///
    /// `error_class` is checked first because a job can report a failure class and
    /// still be listed while its state string is something this build does not
    /// recognize; the classification is the stronger signal.
    fn job_glyph(&self, job: &SidebarJob) -> (&'static str, Style) {
        if job.error_class.is_some() {
            ("✗", Style::default().fg(self.theme.error))
        } else if is_live_state(&job.state) {
            ("●", Style::default().fg(self.theme.warning))
        } else {
            ("✓", Style::default().fg(self.theme.success))
        }
    }

    fn section_header(&self, label: &str) -> Line<'static> {
        // Section titles share the muted (placeholder) text color so the
        // sidebar reads with a single text hue. `theme.primary` is often
        // a near-background accent in Halloy themes (e.g. Cyber Red's
        // #230202) which renders the title invisible.
        let style = Style::default()
            .fg(self.theme.muted)
            .add_modifier(Modifier::BOLD);
        Line::from(Span::styled(label.to_string(), style))
    }

    fn collapsible_header(&self, label: &str, collapsed: bool) -> Line<'static> {
        let marker = if collapsed { "[+]" } else { "[-]" };
        let style = Style::default()
            .fg(self.theme.muted)
            .add_modifier(Modifier::BOLD);
        Line::from(vec![
            Span::styled(format!("{marker} "), Style::default().fg(self.theme.muted)),
            Span::styled(label.to_string(), style),
        ])
    }

    fn collapsible_header_for(
        &self,
        label: &str,
        collapsed: bool,
        section: SidebarSection,
    ) -> Line<'static> {
        self.with_row_style(
            self.collapsible_header(label, collapsed),
            &SidebarFocusTarget::Section(section),
        )
    }

    fn with_row_style(&self, line: Line<'static>, target: &SidebarFocusTarget) -> Line<'static> {
        if self.focused_target.as_ref() == Some(target) {
            line.style(self.theme.selection_style())
        } else {
            line
        }
    }
}

fn order_sidebar_rows<T: Clone>(
    pinned: &[T],
    rows: &[T],
    ranges: &[(&'static str, usize, usize)],
    selection: &SessionPanelSelection,
    separator: T,
) -> Vec<T> {
    let mut ordered = pinned.to_vec();
    let mut has_section = false;
    for id in selection.ids() {
        let section = id.as_str();
        if section == "vitals" {
            continue;
        }
        let Some((_, start, end)) = ranges.iter().find(|(name, _, _)| *name == section) else {
            continue;
        };
        if start >= end || *end > rows.len() {
            continue;
        }
        if has_section {
            ordered.push(separator.clone());
        }
        ordered.extend_from_slice(&rows[*start..*end]);
        has_section = true;
    }
    ordered
}

impl Default for SidebarWidget {
    fn default() -> Self {
        Self::new(Arc::new(Theme::dark()))
    }
}

impl Widget for &SidebarWidget {
    fn render(self, area: Rect, buf: &mut ratatui::prelude::Buffer) {
        let chrome = PanelChrome::new("Sidebar", false, &self.theme);
        self.render_with_title(area, buf, &chrome);
    }
}

impl SidebarWidget {
    /// Render the body inside `chrome`, which owns the border and its title.
    ///
    /// The side column is a swappable panel host now, so the border title has
    /// to name whichever panel is active. The body, scrollbar, and tooltip
    /// logic is identical to the plain `Widget` path — this only moves the
    /// title and the border colour to the panel's one chrome producer.
    pub fn render_with_title(
        &self,
        area: Rect,
        buf: &mut ratatui::prelude::Buffer,
        chrome: &PanelChrome<'_>,
    ) {
        let inner = chrome.draw(area, buf);
        // One build of the line model serves the paragraph, the scroll clamp
        // and the scrollbar's extent. `max_scroll` used to rebuild the whole
        // model for the clamp and again for the scrollbar's presence guard.
        let lines = self.content_lines(inner.width);
        let content_len = lines.len();
        let viewport_height = inner.height as usize;
        let max_scroll = content_len.saturating_sub(viewport_height);
        let scroll_offset = self.scroll_offset.min(max_scroll);

        let paragraph = Paragraph::new(lines).scroll((scroll_offset as u16, 0));
        paragraph.render(inner, buf);

        if max_scroll > 0 {
            let mut state = ScrollbarState::new(content_len).position(scroll_offset);
            Scrollbar::default()
                .orientation(ScrollbarOrientation::VerticalRight)
                .thumb_style(Style::default().fg(self.theme.foreground))
                .track_style(Style::default().fg(self.theme.border))
                .begin_symbol(None)
                .end_symbol(None)
                .render(area, buf, &mut state);
        }

        if let Some(tooltip) = self.get_tooltip() {
            let tooltip_width = (tooltip.len() as u16 + 4).min(area.width.saturating_sub(3));
            let tooltip_x = area.x + 1;
            let tooltip_y = area.y + area.height.saturating_sub(2);

            if tooltip_y > area.y {
                let tooltip_area = Rect::new(tooltip_x, tooltip_y, tooltip_width, 2);
                let tooltip_block = Block::default()
                    .border_style(Style::default().fg(self.theme.border))
                    .borders(Borders::ALL)
                    .style(Style::default().bg(self.theme.background));

                let tooltip_text =
                    Paragraph::new(tooltip).style(Style::default().fg(self.theme.foreground));

                tooltip_block.render(tooltip_area, buf);
                tooltip_text.render(
                    Rect::new(
                        tooltip_area.x + 1,
                        tooltip_area.y + 1,
                        tooltip_area.width.saturating_sub(2),
                        1,
                    ),
                    buf,
                );
            }
        }
    }
}

fn scroll_step(area: Rect) -> usize {
    ((sidebar_content_height(area) as usize) / 3).max(1)
}

fn sidebar_content_height(area: Rect) -> u16 {
    area.height.saturating_sub(2)
}

pub fn clean_inline_text(value: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for ch in value.trim().chars() {
        if ch == '\n' || ch == '\r' || ch.is_control() {
            if !out.ends_with(' ') {
                out.push(' ');
            }
            continue;
        }
        out.push(ch);
    }

    if max_chars == 0 {
        return String::new();
    }

    let count = out.chars().count();
    if count <= max_chars {
        return out;
    }

    if max_chars <= 1 {
        return "...".chars().take(max_chars).collect();
    }

    let keep = max_chars.saturating_sub(1);
    format!("{}…", out.chars().take(keep).collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(
        task_id: u64,
        parent_task_id: Option<u64>,
        status: AgentTreeStatus,
    ) -> AgentTreeNodeProjection {
        AgentTreeNodeProjection {
            child_instance_id: format!("child-{task_id}"),
            originating_turn_id: None,
            task_id,
            agent: format!("agent-{task_id}"),
            description: format!("description-{task_id}"),
            status,
            parent_task_id,
            created_at: task_id as i64,
            completed_at: None,
            result_summary: None,
            display_name: None,
            profile: None,
            usefulness: None,
            run_id: None,
        }
    }

    fn run(run_id: &str, task_id: &str) -> SidebarAgentRun {
        SidebarAgentRun {
            run_id: run_id.to_string(),
            task_id: Some(task_id.to_string()),
            agent: "agent".to_string(),
            status: "completed".to_string(),
            worktree: None,
            branch: None,
            read_only_worktree: false,
            result_commit: None,
            attention_required: false,
            progress: None,
        }
    }

    #[test]
    fn logical_focus_targets_follow_nested_collapse() {
        let mut sidebar = SidebarWidget::default();
        sidebar.set_agent_tree(vec![
            node(1, None, AgentTreeStatus::Running),
            node(2, Some(1), AgentTreeStatus::Completed),
            node(3, Some(2), AgentTreeStatus::Failed),
        ]);

        assert_eq!(sidebar.focus_targets().len(), 7);
        sidebar.focus_sidebar();
        for _ in 0..4 {
            sidebar.focus_next();
        }
        assert_eq!(
            sidebar.focused_target(),
            Some(&SidebarFocusTarget::AgentTreeNode(1))
        );
        sidebar.toggle_focused();
        assert_eq!(sidebar.focus_targets().len(), 5);
        assert_eq!(
            sidebar.focused_target(),
            Some(&SidebarFocusTarget::AgentTreeNode(1))
        );
    }

    #[test]
    fn nested_agent_rows_are_parent_first_and_bounded() {
        let mut sidebar = SidebarWidget::default();
        sidebar.set_agent_tree(vec![
            node(3, Some(2), AgentTreeStatus::Failed),
            node(1, None, AgentTreeStatus::Running),
            node(2, Some(1), AgentTreeStatus::Completed),
        ]);
        let rows = sidebar.visible_agent_tree_rows();
        assert_eq!(
            rows.iter().map(|row| row.node.task_id).collect::<Vec<_>>(),
            [1, 2, 3]
        );
        assert_eq!(
            rows.iter().map(|row| row.depth).collect::<Vec<_>>(),
            [0, 1, 2]
        );
        assert_eq!(rows[2].node.status, AgentTreeStatus::Failed);
    }

    #[test]
    fn selected_node_disappearance_clamps_without_rebinding_by_index() {
        let mut sidebar = SidebarWidget::default();
        sidebar.set_agent_tree(vec![
            node(1, None, AgentTreeStatus::Running),
            node(2, Some(1), AgentTreeStatus::Running),
        ]);
        sidebar.focus_sidebar();
        for _ in 0..5 {
            sidebar.focus_next();
        }
        assert_eq!(
            sidebar.focused_target(),
            Some(&SidebarFocusTarget::AgentTreeNode(2))
        );

        sidebar.set_agent_tree(vec![node(1, None, AgentTreeStatus::Completed)]);
        assert_eq!(
            sidebar.focused_target(),
            Some(&SidebarFocusTarget::AgentTreeNode(1))
        );
    }

    #[test]
    fn leaf_tree_node_joins_exact_durable_task_id_for_inspection() {
        let mut sidebar = SidebarWidget::default();
        sidebar.set_agent_runs(vec![run("run-7", "7")]);
        sidebar.set_agent_tree(vec![node(7, None, AgentTreeStatus::Completed)]);
        sidebar.focus_sidebar();
        for _ in 0..4 {
            sidebar.focus_next();
        }
        assert_eq!(
            sidebar.activate_focused(),
            SidebarActivation::InspectRun("run-7".to_string())
        );
    }

    /// The agent tree keeps resolving to the run-detail dialog.
    ///
    /// This is the boundary note from the roadmap made executable: the new
    /// `Subagents` section sits beside `AgentRuns`, so the tempting shortcut
    /// was to reuse the tree rows. They did not change.
    #[test]
    fn the_new_sections_do_not_take_over_the_agent_tree_activation() {
        let mut sidebar = SidebarWidget::default();
        sidebar.set_agent_runs(vec![run("run-7", "7")]);
        sidebar.set_agent_tree(vec![node(7, None, AgentTreeStatus::Completed)]);
        sidebar.set_subagents(vec![subagent("7", "Sally", "explore", "running")]);
        sidebar.focus_sidebar();
        // Todos -> Subagents -> Subagent("7") -> Jobs -> AgentRuns ->
        // AgentTreeNode(7); the new section was added above the tree and must
        // not have changed what the tree rows resolve to.
        for _ in 0..5 {
            sidebar.focus_next();
        }
        assert_eq!(
            sidebar.focused_target(),
            Some(&SidebarFocusTarget::AgentTreeNode(7))
        );
        assert_eq!(
            sidebar.activate_focused(),
            SidebarActivation::InspectRun("run-7".to_string())
        );
    }

    /// The row carries the three facts a reader scans for: name, agent type,
    /// status. The persona is prose and lives on the tab strip now.
    #[test]
    fn a_subagent_row_shows_its_name_agent_type_and_status() {
        let mut sidebar = SidebarWidget::default();
        sidebar.set_subagents(vec![SidebarSubagent {
            profile: Some("Reconnaissance generalist.".into()),
            ..subagent("t1", "Sally", "explore", "running")
        }]);
        let lines = sidebar.content_lines(60);
        let rendered = lines
            .iter()
            .flat_map(|l| l.spans.iter())
            .map(|s| s.content.as_ref())
            .collect::<String>();
        assert!(rendered.contains("Sally"), "{rendered}");
        assert!(rendered.contains("explore"), "{rendered}");
        assert!(rendered.contains("running"), "{rendered}");
        assert!(
            !rendered.contains("Reconnaissance"),
            "the row must not spend its column on prose: {rendered}"
        );
    }

    /// The row no longer depends on the column's width: the descriptor is
    /// gone, so there is nothing left to squeeze. A narrow column shows the
    /// same three facts, not a three-character stub of the persona.
    #[test]
    fn a_subagent_row_shows_the_same_facts_in_a_narrow_column() {
        let mut with_descriptor = SidebarWidget::default();
        with_descriptor.set_subagents(vec![SidebarSubagent {
            profile: Some("Reconnaissance generalist.".into()),
            ..subagent("t1", "Sally", "explore", "running")
        }]);
        let mut without = SidebarWidget::default();
        without.set_subagents(vec![subagent("t1", "Sally", "explore", "running")]);

        let text = |w: &SidebarWidget| -> String {
            w.content_lines(30)
                .iter()
                .flat_map(|l| l.spans.iter())
                .map(|s| s.content.as_ref())
                .collect::<String>()
        };
        assert_eq!(
            text(&with_descriptor),
            text(&without),
            "the row must not change with the column width"
        );
        assert!(
            text(&without).contains("Sally"),
            "the row still names its subagent"
        );
    }

    /// The row is a **scan** surface: name, agent type, status. Rendered into
    /// a real buffer, because a claim about what a reader sees is a claim
    /// about the painted row, not about the model behind it.
    #[test]
    fn a_rendered_subagent_row_shows_the_facts_and_not_the_prose() {
        let mut sidebar = SidebarWidget::default();
        sidebar.set_subagents(vec![SidebarSubagent {
            profile: Some("Reconnaissance generalist.".into()),
            ..subagent("t1", "Sally", "explore", "running")
        }]);
        let area = Rect::new(0, 0, 60, 20);
        let mut buf = ratatui::buffer::Buffer::empty(area);
        let chrome = PanelChrome::new("Sessions", false, &sidebar.theme);
        sidebar.render_with_title(area, &mut buf, &chrome);
        let mut text = String::new();
        for y in 0..area.height {
            for x in 0..area.width {
                text.push_str(buf[(x, y)].symbol());
            }
        }
        assert!(text.contains("Sally"), "{text}");
        assert!(text.contains("explore"), "{text}");
        assert!(text.contains("running"), "{text}");
        assert!(
            !text.contains("Reconnaissance"),
            "the row must not spend its column on prose: {text}"
        );
    }

    /// The old order put a todo row between the Todos header and the
    /// Subagents header, and the todo row had no action behind it: Enter on it
    /// resolved to `SidebarActivation::None`, so the selection highlight was
    /// painted on a row where nothing happened. The section **header** stays —
    /// the request is to skip the rows, not the header, and the header is what
    /// folds the section.
    #[test]
    fn focus_walks_the_todos_header_then_subagent_then_job_rows_without_collapsing() {
        let mut sidebar = SidebarWidget::default();
        sidebar.set_todos(vec![todo("write the thing")]);
        sidebar.set_subagents(vec![subagent("t1", "Sally", "explore", "running")]);
        sidebar.set_jobs(vec![job("j1", "test", "cargo test", "running", None)]);
        sidebar.focus_sidebar();

        let walk: Vec<SidebarFocusTarget> = (0..5)
            .map(|_| {
                let target = sidebar.focused_target().cloned();
                sidebar.focus_next();
                target.unwrap()
            })
            .collect();

        assert_eq!(
            walk,
            vec![
                SidebarFocusTarget::Section(SidebarSection::Todos),
                SidebarFocusTarget::Section(SidebarSection::Subagents),
                SidebarFocusTarget::Subagent("t1".to_string()),
                SidebarFocusTarget::Section(SidebarSection::Jobs),
                SidebarFocusTarget::Job("j1".to_string()),
            ]
        );
        // Walking is not collapsing: every remaining body row is still
        // reachable afterwards, which is what the exit condition asks for.
        assert_eq!(sidebar.focus_targets().len(), 5);
    }

    /// A todo row is never the focused target, in either direction.
    ///
    /// The focus list is the only thing that can produce a focused target, so
    /// the shape of the guarantee is the list's own shape: with two todos
    /// rendered, the list holds **one** Todos entry — the header — and not
    /// three. The walk then confirms that every stop is on the list.
    #[test]
    fn a_todo_row_is_never_the_focused_target() {
        let mut sidebar = SidebarWidget::default();
        sidebar.set_todos(vec![todo("first"), todo("second")]);
        sidebar.set_subagents(vec![subagent("t1", "Sally", "explore", "running")]);
        sidebar.set_jobs(vec![job("j1", "test", "cargo test", "running", None)]);
        sidebar.focus_sidebar();

        // Five stops for five rows — not seven, which is what two rendered
        // todo rows used to add.
        assert_eq!(sidebar.focus_targets().len(), 5);
        assert_eq!(
            sidebar
                .focus_targets()
                .iter()
                .filter(|target| **target == SidebarFocusTarget::Section(SidebarSection::Todos))
                .count(),
            1,
            "the Todos section contributes its header and nothing else"
        );

        for _ in 0..12 {
            let target = sidebar.focused_target().cloned();
            assert!(
                sidebar
                    .focus_targets()
                    .contains(target.as_ref().expect("a focused target")),
                "the walk stopped on a target the focus list cannot produce: {target:?}"
            );
            sidebar.focus_next();
        }
        for _ in 0..12 {
            sidebar.focus_prev();
            let target = sidebar.focused_target().cloned();
            assert!(
                sidebar
                    .focus_targets()
                    .contains(target.as_ref().expect("a focused target")),
                "the walk stopped on a target the focus list cannot produce: {target:?}"
            );
        }
    }

    #[test]
    fn the_todos_header_is_focusable_and_folds_the_section() {
        let mut sidebar = SidebarWidget::default();
        sidebar.set_todos(vec![todo("write the thing")]);
        sidebar.focus_sidebar();

        assert_eq!(
            sidebar.focused_target(),
            Some(&SidebarFocusTarget::Section(SidebarSection::Todos))
        );
        assert_eq!(sidebar.activate_focused(), SidebarActivation::ToggleSection);

        sidebar.toggle_focused();
        assert!(
            sidebar.todos_collapsed,
            "Enter on the header folds the section"
        );
    }

    /// Clicking a todo row must not clear the keyboard focus.
    ///
    /// A todo row is not a focus target, so the hover path resolves it to the
    /// section header. Resolving it to *nothing* would clear the focus
    /// outright, and the next navigation key would fall through `move_focus`'s
    /// no-current branch and jump to index 0 — the panel yanking to the top
    /// on every click of a todo row.
    ///
    /// The assertions are properties, not identities: the walk's shape is
    /// another test's business, and a test that hard-coded it would fail for
    /// wrong reason the moment another section changed.
    #[test]
    fn clicking_a_hovered_todo_leaves_a_valid_focus() {
        let mut sidebar = SidebarWidget::default();
        sidebar.set_todos(vec![todo("write the thing")]);
        sidebar.set_subagents(vec![subagent("t1", "Sally", "explore", "running")]);
        sidebar.focus_sidebar();

        let hovered = sidebar
            .line_targets()
            .into_iter()
            .find(|element| matches!(element, HoveredElement::Todo(_)))
            .expect("the todo row is addressable by hover");
        sidebar.hovered_element = hovered;
        sidebar.focus_hovered();

        let focused = sidebar.focused_target().cloned();
        assert!(
            focused.is_some(),
            "clicking a todo row must not clear the focus"
        );
        assert!(
            sidebar
                .focus_targets()
                .contains(focused.as_ref().expect("a focused target")),
            "the focused target must be one the focus list can produce: {focused:?}"
        );

        // The next navigation key must move *on* from where the focus is, not
        // restart the walk at the top of the panel.
        let first = sidebar.focus_targets().first().cloned();
        sidebar.focus_next();
        assert_ne!(
            sidebar.focused_target(),
            first.as_ref(),
            "the next navigation key jumped back to the top of the panel"
        );
    }

    /// The mouse map is not the keyboard map.
    ///
    /// `line_targets()` is the hit-test and tooltip map: a todo row is still
    /// hovered, still shows its tooltip, and still resolves to the todo on
    /// click. Only the *focus* list changed.
    #[test]
    fn the_mouse_map_still_resolves_todo_rows() {
        let mut sidebar = SidebarWidget::default();
        sidebar.set_todos(vec![todo("write the thing")]);
        let targets = sidebar.line_targets();
        assert!(
            targets
                .iter()
                .any(|target| matches!(target, HoveredElement::Todo(0))),
            "the mouse map lost its todo entries: {targets:?}"
        );
    }

    #[test]
    fn with_no_todos_the_empty_header_precedes_other_focus_rows() {
        let mut sidebar = SidebarWidget::default();
        sidebar.set_subagents(vec![subagent("t1", "Sally", "explore", "running")]);
        sidebar.set_jobs(vec![job("j1", "test", "cargo test", "running", None)]);
        sidebar.focus_sidebar();

        let walk: Vec<SidebarFocusTarget> = (0..5)
            .map(|_| {
                let target = sidebar.focused_target().cloned();
                sidebar.focus_next();
                target.unwrap()
            })
            .collect();
        assert_eq!(
            walk,
            vec![
                SidebarFocusTarget::Section(SidebarSection::Todos),
                SidebarFocusTarget::Section(SidebarSection::Subagents),
                SidebarFocusTarget::Subagent("t1".to_string()),
                SidebarFocusTarget::Section(SidebarSection::Jobs),
                SidebarFocusTarget::Job("j1".to_string()),
            ]
        );
    }

    #[test]
    fn activating_a_subagent_row_addresses_the_projection_task_id() {
        let mut sidebar = SidebarWidget::default();
        sidebar.set_subagents(vec![subagent("42", "Sally", "explore", "running")]);
        sidebar.focus_sidebar();
        sidebar.focus_next();
        sidebar.focus_next();
        assert_eq!(
            sidebar.focused_target(),
            Some(&SidebarFocusTarget::Subagent("42".to_string()))
        );
        assert_eq!(
            sidebar.activate_focused(),
            SidebarActivation::InspectSubagent("42".to_string())
        );
    }

    /// They arrive by different routes — the mouse through `focus_hovered`,
    /// the keyboard through an already-focused row — so they are only
    /// guaranteed to agree if both end at the same `SidebarFocusTarget`.
    #[test]
    fn click_and_enter_resolve_the_same_subagent_activation() {
        let mut sidebar = SidebarWidget::default();
        sidebar.set_subagents(vec![subagent("42", "Sally", "explore", "running")]);

        // Keyboard: focus the row directly.
        sidebar.focus_sidebar();
        sidebar.focus_next();
        sidebar.focus_next();
        let from_key = sidebar.activate_focused();

        // Mouse: hover the row the widget reports for its line, then let the
        // click path take over focus.
        let hovered = sidebar
            .line_targets()
            .into_iter()
            .find(|element| matches!(element, HoveredElement::Subagent(id) if id == "42"))
            .expect("the subagent row is addressable by hover");
        sidebar.hovered_element = hovered;
        sidebar.focus_hovered();
        let from_click = sidebar.activate_focused();

        assert_eq!(from_key, from_click);
        assert_eq!(from_click, SidebarActivation::InspectSubagent("42".into()));
    }

    /// Default-selected empty sections remain visible without inventing rows.
    #[test]
    fn selected_empty_sections_keep_headers_without_rows() {
        let sidebar = SidebarWidget::default();
        let targets = sidebar.line_targets();
        assert!(targets
            .iter()
            .any(|target| matches!(target, HoveredElement::Section(SidebarSection::Subagents))));
        assert!(targets
            .iter()
            .any(|target| matches!(target, HoveredElement::Section(SidebarSection::Jobs))));
        assert!(!targets
            .iter()
            .any(|target| matches!(target, HoveredElement::Subagent(_) | HoveredElement::Job(_))));
        assert!(sidebar.focus_targets().iter().all(|target| !matches!(
            target,
            SidebarFocusTarget::Subagent(_) | SidebarFocusTarget::Job(_)
        )));
    }

    #[test]
    fn rendered_rows_are_exactly_the_rows_the_snapshot_reported() {
        let mut sidebar = SidebarWidget::default();
        sidebar.set_subagents(vec![
            subagent("t1", "Sally", "explore", "running"),
            subagent("t2", "Bob", "worker", "completed"),
        ]);
        sidebar.set_jobs(vec![
            job("j1", "test", "cargo test", "running", None),
            job("j2", "build", "cargo build", "running", None),
        ]);

        let subagent_ids: Vec<String> = sidebar
            .line_targets()
            .into_iter()
            .filter_map(|target| match target {
                HoveredElement::Subagent(id) => Some(id),
                _ => None,
            })
            .collect();
        let job_ids: Vec<String> = sidebar
            .line_targets()
            .into_iter()
            .filter_map(|target| match target {
                HoveredElement::Job(id) => Some(id),
                _ => None,
            })
            .collect();

        assert_eq!(subagent_ids, ["t1", "t2"]);
        assert_eq!(job_ids, ["j1", "j2"]);
    }

    /// A truncated section says so, and its header keeps counting truthfully.
    ///
    /// The failure this guards is a bounded list that reads as complete: the
    /// user sees four subagents and concludes there are four.
    #[test]
    fn truncated_sections_report_the_true_total_in_the_header() {
        let mut sidebar = SidebarWidget::default();
        let rows: Vec<SidebarSubagent> = (0..MAX_SIDEBAR_SUBAGENT_ROWS + 5)
            .map(|index| subagent(&format!("t{index}"), "Sally", "explore", "running"))
            .collect();
        sidebar.set_subagents(rows);
        assert_eq!(sidebar.subagent_total, MAX_SIDEBAR_SUBAGENT_ROWS + 5);
        assert_eq!(sidebar.truncated_subagents(), 5);

        let text = sidebar_text(&sidebar, 60);
        assert!(
            text.contains(&format!("Subagents ({})", MAX_SIDEBAR_SUBAGENT_ROWS + 5)),
            "header must count every row the snapshot reported: {text}"
        );
        assert!(
            text.contains("… 5 more"),
            "truncation must be visible: {text}"
        );
    }

    /// Job focus is keyed on the job id, not the job's position.
    #[test]
    fn a_finished_job_does_not_rebind_focus_to_another_job() {
        let mut sidebar = SidebarWidget::default();
        sidebar.set_jobs(vec![
            job("j1", "test", "first", "running", None),
            job("j2", "build", "second", "running", None),
        ]);
        sidebar.focus_sidebar();
        for _ in 0..4 {
            sidebar.focus_next();
        }
        assert_eq!(
            sidebar.focused_target(),
            Some(&SidebarFocusTarget::Job("j2".to_string()))
        );

        // `j1` reaches a terminal state and drops out of the live set.
        sidebar.set_jobs(vec![job("j2", "build", "second", "running", None)]);
        assert_eq!(
            sidebar.focused_target(),
            Some(&SidebarFocusTarget::Job("j2".to_string()))
        );
        assert_eq!(
            sidebar.activate_focused(),
            SidebarActivation::InspectJob("j2".into())
        );
    }

    #[test]
    fn collapsing_a_section_keeps_its_header_and_drops_its_rows() {
        let mut sidebar = SidebarWidget::default();
        sidebar.set_subagents(vec![subagent("t1", "Sally", "explore", "running")]);
        sidebar.focus_sidebar();
        sidebar.focus_next();
        // The selected empty Todos header precedes Subagents; the section
        // header itself is still the target that folds its rows.
        assert_eq!(
            sidebar.focused_target(),
            Some(&SidebarFocusTarget::Section(SidebarSection::Subagents))
        );
        sidebar.toggle_focused();
        assert_eq!(
            sidebar.focus_targets(),
            vec![
                SidebarFocusTarget::Section(SidebarSection::Todos),
                SidebarFocusTarget::Section(SidebarSection::Subagents),
                SidebarFocusTarget::Section(SidebarSection::Jobs),
            ]
        );
        // The header line still renders; only the body is gone.
        assert!(sidebar_text(&sidebar, 60).contains("Subagents (1)"));
    }

    /// The hover map and the rendered lines must stay the same length.
    ///
    /// `element_at` maps a terminal `y` straight into `line_targets`, so a
    /// section that renders a line without registering a hover target shifts
    /// every row below it onto the wrong subject — clicking one subagent
    /// opens another. The two functions are maintained separately, so their
    /// agreement is an invariant to assert rather than assume.
    #[test]
    fn hover_targets_stay_aligned_with_rendered_lines() {
        let mut sidebar = SidebarWidget::default();
        sidebar.set_todos(vec![todo("write the thing")]);
        sidebar.set_subagents(vec![
            subagent("t1", "Sally", "explore", "running"),
            subagent("t2", "Bob", "worker", "completed"),
        ]);
        sidebar.set_jobs(vec![
            job("j1", "test", "cargo test", "running", None),
            job("j2", "build", "cargo build", "running", None),
        ]);
        assert_eq!(
            sidebar.line_targets().len(),
            sidebar.content_lines(60).len()
        );

        // …and the same holds once a bound starts truncating, since the
        // `… N more` line is the easiest one to forget to register.
        let many: Vec<SidebarSubagent> = (0..MAX_SIDEBAR_SUBAGENT_ROWS + 3)
            .map(|index| subagent(&format!("t{index}"), "Sally", "explore", "running"))
            .collect();
        sidebar.set_subagents(many);
        assert_eq!(
            sidebar.line_targets().len(),
            sidebar.content_lines(60).len()
        );
    }

    #[test]
    fn session_panel_selection_filters_and_orders_rendered_sections_and_hit_targets() {
        let mut sidebar = SidebarWidget::default();
        sidebar.set_session_vitals(SessionVitals {
            status: Some("ready".to_string()),
            session_id: Some("session-1".to_string()),
            ..SessionVitals::default()
        });
        sidebar.set_goal(Some("goal-marker".to_string()));
        sidebar.set_todos(vec![todo("todo-marker")]);
        assert!(!SessionPanelSelection::default().contains_id("git"));
        assert!(!SessionPanelSelection::default().contains_id("config"));
        sidebar.set_sections(SessionPanelSelection::from_ids(&[
            "todos".to_string(),
            "git".to_string(),
            "config".to_string(),
            "goal".to_string(),
        ]));

        let lines = sidebar.content_lines(60);
        let targets = sidebar.line_targets();
        assert_eq!(targets.len(), lines.len());
        let todo_header = lines
            .iter()
            .position(|line| line.to_string().contains("Todos (1)"))
            .expect("selected Todos section renders");
        let git_header = lines
            .iter()
            .position(|line| line.to_string().contains(" Git "))
            .expect("explicitly selected Git section renders");
        let config_header = lines
            .iter()
            .position(|line| line.to_string().contains(" Config "))
            .expect("explicitly selected Config section renders");
        let goal_header = lines
            .iter()
            .position(|line| line.to_string().contains("Goal"))
            .expect("selected Goal section renders");
        assert!(
            todo_header < git_header && git_header < config_header && config_header < goal_header,
            "configured order is preserved"
        );
        assert_eq!(
            targets[todo_header],
            HoveredElement::Section(SidebarSection::Todos)
        );
        assert_eq!(
            targets[goal_header],
            HoveredElement::Section(SidebarSection::Goal)
        );
        let text = lines
            .iter()
            .map(|line| line.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("SPEED (TURN)"));
        assert!(text.contains("– tok/s"));
        assert!(text.contains("todo-marker"));
        assert!(text.contains("goal-marker"));
        assert!(text.contains(" Git "));
        assert!(text.contains(" Config "));
        assert!(!text.contains("no session"));
    }

    fn subagent(task_id: &str, name: &str, agent: &str, status: &str) -> SidebarSubagent {
        SidebarSubagent {
            task_id: task_id.to_string(),
            child_instance_id: Some(task_id.to_string()),
            name: name.to_string(),
            agent: agent.to_string(),
            status: status.to_string(),
            profile: None,
        }
    }

    fn job(
        job_id: &str,
        kind: &str,
        summary: &str,
        state: &str,
        error: Option<&str>,
    ) -> SidebarJob {
        SidebarJob {
            job_id: job_id.to_string(),
            kind: kind.to_string(),
            summary: summary.to_string(),
            state: state.to_string(),
            error_class: error.map(str::to_string),
        }
    }

    fn todo(content: &str) -> TodoEntry {
        TodoEntry {
            content: content.to_string(),
            status: "pending".to_string(),
            priority: String::new(),
        }
    }

    #[test]
    fn mcp_header_count_matches_bounded_rows_and_reports_the_remainder() {
        for count in [1, 3, MAX_SIDEBAR_MCP_ROWS + 6] {
            let servers = (0..count)
                .map(|index| {
                    mcp_server(
                        &format!("server-{index}"),
                        codegg_protocol::core::McpServerStatusDto::Connected,
                        codegg_protocol::core::McpServerOriginDto::Configured,
                    )
                })
                .collect();
            let mut sidebar = SidebarWidget::default();
            sidebar.set_mcp_servers(Some(codegg_protocol::core::McpServerListDto {
                servers,
                total_count: count,
            }));
            let lines = sidebar.content_lines(240);
            let visible = count.min(MAX_SIDEBAR_MCP_ROWS);
            let text = lines
                .iter()
                .map(|line| line.to_string())
                .collect::<Vec<_>>()
                .join("\n");
            let rendered_rows = lines
                .iter()
                .filter(|line| line.to_string().contains(" tools"))
                .count();

            assert!(text.contains(&format!("MCP Servers ({visible})")), "{text}");
            assert_eq!(rendered_rows, visible, "{text}");
            if count > visible {
                assert!(text.contains(&format!("… {} not shown", count - visible)));
            }
        }
    }

    #[test]
    fn mcp_rows_show_reported_status_origin_and_error_text() {
        let mut sidebar = SidebarWidget::default();
        sidebar.set_mcp_servers(Some(codegg_protocol::core::McpServerListDto {
            servers: vec![
                mcp_server(
                    "offline",
                    codegg_protocol::core::McpServerStatusDto::Disconnected,
                    codegg_protocol::core::McpServerOriginDto::Configured,
                ),
                mcp_server(
                    "plugin-server",
                    codegg_protocol::core::McpServerStatusDto::Error("timeout detail".into()),
                    codegg_protocol::core::McpServerOriginDto::Plugin {
                        plugin_id: "mcp-plugin".into(),
                        plugin_version: "1.2".into(),
                    },
                ),
            ],
            total_count: 2,
        }));
        let text = sidebar_text(&sidebar, 240);

        assert!(text.contains("offline · disconnected · configured"));
        assert!(text.contains("error: timeout detail"));
        assert!(text.contains("plugin mcp-plugin@1.2"));
        assert!(!text.contains("disconnected detail"));
    }

    #[test]
    fn mcp_absence_is_not_reported_as_a_zero_count() {
        let unavailable = sidebar_text(&SidebarWidget::default(), 100);
        assert!(unavailable.contains("MCP servers unavailable"));
        assert!(!unavailable.contains("MCP Servers (0)"));

        let mut empty = SidebarWidget::default();
        empty.set_mcp_servers(Some(codegg_protocol::core::McpServerListDto::default()));
        let empty_text = sidebar_text(&empty, 100);
        assert!(empty_text.contains("No MCP servers"));
        assert!(!empty_text.contains("MCP Servers (0)"));
    }

    #[test]
    fn stale_mcp_completions_are_dropped_after_a_session_switch() {
        let mut sidebar = SidebarWidget::default();
        sidebar.begin_mcp_server_read(Some("session-old".into()), "request-old".into());
        sidebar.begin_mcp_server_read(Some("session-new".into()), "request-new".into());

        assert!(!sidebar.apply_mcp_server_read(
            "session-old",
            "request-old",
            Some(codegg_protocol::core::McpServerListDto {
                servers: vec![mcp_server(
                    "stale",
                    codegg_protocol::core::McpServerStatusDto::Connected,
                    codegg_protocol::core::McpServerOriginDto::Configured,
                )],
                total_count: 1,
            }),
        ));
        assert!(sidebar.mcp_servers.is_empty());
        assert!(sidebar.mcp_server_total.is_none());
        assert!(sidebar.apply_mcp_server_read("session-new", "request-new", None));
        assert!(sidebar.mcp_servers.is_empty());
    }

    fn skill_summary(
        name: &str,
        source: codegg_protocol::skill::SkillSourceDto,
        description: &str,
    ) -> codegg_protocol::skill::SkillSummaryDto {
        codegg_protocol::skill::SkillSummaryDto {
            name: name.into(),
            description: description.into(),
            source,
            content_digest: "digest".into(),
            resource_count: 0,
        }
    }

    #[test]
    fn git_rendering_distinguishes_unchecked_loading_failure_and_cached_branch() {
        let mut sidebar = SidebarWidget::default();
        sidebar.set_sections(SessionPanelSelection::from_ids(&["git".to_string()]));
        let unchecked = sidebar_text(&sidebar, 100);
        assert!(unchecked.contains("git: not checked"), "{unchecked}");
        assert!(!unchecked.contains("not a git repo"), "{unchecked}");

        sidebar.set_git_repository_absent(true);
        let absent = sidebar_text(&sidebar, 100);
        assert!(absent.contains("git: not a git repo"), "{absent}");
        sidebar.set_git_repository_absent(false);

        sidebar.git_branch = Some("cached-main".to_string());
        sidebar.set_git_status(true, None);
        let loading = sidebar_text(&sidebar, 100);
        assert!(loading.contains("checking git…"), "{loading}");
        assert!(!loading.contains("cached-main"), "{loading}");

        sidebar.set_git_status(false, Some("git probe timed out".to_string()));
        let failed = sidebar_text(&sidebar, 100);
        assert!(failed.contains("git: git probe timed out"), "{failed}");
        assert!(!failed.contains("cached-main"), "{failed}");

        sidebar.set_git_status(false, None);
        let loaded = sidebar_text(&sidebar, 100);
        assert!(loaded.contains("branch: cached-main"), "{loaded}");
    }

    #[test]
    fn snippets_distinguish_unknown_loading_unavailable_and_verified_empty() {
        let mut sidebar = SidebarWidget::default();
        let unknown = sidebar_text(&sidebar, 100);
        assert!(unknown.contains("Snippets not loaded"), "{unknown}");
        assert!(!unknown.contains("No snippets"), "{unknown}");

        sidebar.set_snippets_loading();
        let loading = sidebar_text(&sidebar, 100);
        assert!(loading.contains("Loading snippets…"), "{loading}");
        assert!(!loading.contains("No snippets"), "{loading}");

        sidebar.set_snippets_unavailable("offline".to_string());
        let unavailable = sidebar_text(&sidebar, 100);
        assert!(
            unavailable.contains("snippets unavailable: offline"),
            "{unavailable}"
        );
        assert!(!unavailable.contains("No snippets"), "{unavailable}");

        sidebar.set_snippets(Vec::new());
        let empty = sidebar_text(&sidebar, 100);
        assert!(empty.contains("No snippets"), "{empty}");
        assert!(!empty.contains("Snippets unavailable"), "{empty}");

        sidebar.set_snippets(vec![SidebarSnippet {
            id: "snippet-1".to_string(),
            title: "Build".to_string(),
        }]);
        let loaded_rows = sidebar_text(&sidebar, 100);
        assert!(loaded_rows.contains("Snippets (1)"), "{loaded_rows}");
        assert!(loaded_rows.contains("Build"), "{loaded_rows}");
        assert!(!loaded_rows.contains("No snippets"), "{loaded_rows}");
    }

    #[test]
    fn skill_rows_are_focusable_and_activate_the_named_skill() {
        let mut sidebar = SidebarWidget::default();
        sidebar.set_skills_catalogue(Some(codegg_protocol::skill::SkillCatalogueDto {
            project_id: "project-a".into(),
            skills: vec![skill_summary(
                "guide",
                codegg_protocol::skill::SkillSourceDto::Project,
                "Builds a project",
            )],
            total: 1,
            truncated: false,
        }));

        let target = SidebarFocusTarget::Skill("guide".into());
        assert!(sidebar_text(&sidebar, 100).contains("guide"));
        assert!(sidebar.focus_targets().contains(&target));
        assert!(sidebar
            .line_targets()
            .contains(&HoveredElement::Skill("guide".into())));
        sidebar.set_focused_target(Some(target));
        assert_eq!(
            sidebar.activate_focused(),
            SidebarActivation::Skill("guide".into())
        );
    }

    #[test]
    fn skills_distinguish_unavailable_from_an_authoritative_empty_catalogue() {
        let mut sidebar = SidebarWidget::default();
        sidebar.set_skills_catalogue(None);
        let unavailable = sidebar_text(&sidebar, 100);
        assert!(unavailable.contains("Skills unavailable"));
        assert!(!unavailable.contains("Skills (0)"));
        assert!(!unavailable.contains("No skills"));

        sidebar.set_skills_catalogue(Some(codegg_protocol::skill::SkillCatalogueDto {
            project_id: "project-a".into(),
            skills: Vec::new(),
            total: 0,
            truncated: false,
        }));
        let empty_text = sidebar_text(&sidebar, 100);
        assert!(empty_text.contains("No skills"));
        assert!(!empty_text.contains("Skills (0)"));
    }

    #[test]
    fn skills_are_bounded_and_render_daemon_sources_and_descriptions() {
        let sources = [
            codegg_protocol::skill::SkillSourceDto::Project,
            codegg_protocol::skill::SkillSourceDto::Global,
            codegg_protocol::skill::SkillSourceDto::Plugin,
            codegg_protocol::skill::SkillSourceDto::Configured,
            codegg_protocol::skill::SkillSourceDto::Native,
        ];
        let skills = (0..MAX_SIDEBAR_SKILL_ROWS + 3)
            .map(|index| {
                skill_summary(
                    &format!("skill-{index}"),
                    sources[index % sources.len()],
                    if index == 0 { "Daemon description" } else { "" },
                )
            })
            .collect();
        let mut sidebar = SidebarWidget::default();
        sidebar.set_skills_catalogue(Some(codegg_protocol::skill::SkillCatalogueDto {
            project_id: "project-a".into(),
            skills,
            total: MAX_SIDEBAR_SKILL_ROWS + 3,
            truncated: true,
        }));

        let text = sidebar_text(&sidebar, 100);
        assert!(
            text.contains(&format!("Skills ({MAX_SIDEBAR_SKILL_ROWS})")),
            "{text}"
        );
        for source in ["project", "global", "plugin", "configured", "native"] {
            assert!(text.contains(&format!("[{source}]")), "{text}");
        }
        assert!(text.contains("Daemon description"), "{text}");
        assert!(text.contains("… 3 not shown"), "{text}");
        assert_eq!(
            sidebar.line_targets().len(),
            sidebar.content_lines(100).len()
        );
    }

    #[test]
    fn stale_skill_catalogue_completions_are_dropped_after_a_binding_change() {
        let mut sidebar = SidebarWidget::default();
        sidebar.begin_skills_catalogue_read(
            Some("session-old".into()),
            Some("project-old".into()),
            "request-old".into(),
        );
        sidebar.begin_skills_catalogue_read(
            Some("session-new".into()),
            Some("project-new".into()),
            "request-new".into(),
        );

        assert!(!sidebar.apply_skills_catalogue_read(
            "session-old",
            "project-old",
            "request-old",
            Some(codegg_protocol::skill::SkillCatalogueDto {
                project_id: "project-old".into(),
                skills: vec![skill_summary(
                    "stale",
                    codegg_protocol::skill::SkillSourceDto::Project,
                    "",
                )],
                total: 1,
                truncated: false,
            }),
        ));
        let text = sidebar_text(&sidebar, 100);
        assert!(text.contains("Skills unavailable"), "{text}");
        assert!(!text.contains("stale"), "{text}");
        assert!(sidebar.apply_skills_catalogue_read(
            "session-new",
            "project-new",
            "request-new",
            None,
        ));
    }

    #[test]
    fn empty_subagent_and_job_rows_only_claim_empty_when_totals_are_zero() {
        let mut sidebar = SidebarWidget::default();
        sidebar.set_todos(Vec::new());
        sidebar.set_subagents_with_total(Vec::new(), 1);
        sidebar.set_jobs_with_total(Vec::new(), 1);
        let text = sidebar_text(&sidebar, 100);
        assert!(text.contains("Todos (0)"), "{text}");
        assert!(text.contains("No todos"), "{text}");
        assert!(text.contains("Subagents (1)"), "{text}");
        assert!(text.contains("Jobs (1)"), "{text}");
        assert!(!text.contains("No subagents"), "{text}");
        assert!(!text.contains("No jobs"), "{text}");
    }

    fn mcp_server(
        name: &str,
        status: codegg_protocol::core::McpServerStatusDto,
        origin: codegg_protocol::core::McpServerOriginDto,
    ) -> codegg_protocol::core::McpServerDto {
        codegg_protocol::core::McpServerDto {
            name: name.into(),
            origin,
            status,
            tool_count: 2,
        }
    }

    fn sidebar_text(sidebar: &SidebarWidget, width: u16) -> String {
        sidebar
            .content_lines(width)
            .iter()
            .map(|line| line.to_string())
            .collect::<Vec<_>>()
            .join("\n")
    }
}
