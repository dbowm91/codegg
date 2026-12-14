//! Agent configuration editing through the TUI editor.
//!
//! Agent TOML goes through the same document.v1 surface as any other file and is
//! re-read through the daemon asset refresh — there is **no** second write path.
//!
//! global, project and worktree are reached through **different daemon
//! authorities**, never one authority with three paths: the global and project
//! roots accept only a bare <name>.toml, the workspace root is an ordinary
//! workspace document, and the TUI never joins a relative path onto one root to
//! reach another.
//!
//! A built-in and every file that names it are one agent (ADR-0078): files merge
//! over the compiled definition, and disable = true disables rather than deletes
//! it, so the management projection lists it and the selectable/spawnable ones do not.

use std::path::{Path, PathBuf};

use crate::app::App;
use crate::components::component::DialogType;
use crate::components::dialogs::agents::{AgentAsk, AgentsDialog};
use codegg::agent::asset_context::{AssetContext, AssetContextBuilder, ProjectId};
use codegg::agent::registry::{AgentRegistry, AgentSourceKind};
use codegg::config::schema::Config;
use codegg_protocol::document::DocumentScope;

/// Workspace-relative directory holding user-authored agent TOML.
pub const PROJECT_AGENT_DIR: &str = ".codegg/agents";

/// Placeholder filename a bare add starts from; the template says to rename both.
pub const NEW_AGENT_NAME: &str = "new-agent";

/// Filename of one agent config inside the project agent directory.
pub fn agent_file_name(name: &str) -> String {
    format!("{name}.toml")
}

/// Workspace-relative path of one worktree-scoped agent config.
pub fn worktree_agent_path(name: &str) -> String {
    format!("{PROJECT_AGENT_DIR}/{}", agent_file_name(name))
}

/// The document path of one agent at `scope`: a bare filename at the global and
/// project roots, a workspace-relative path at the workspace root.
pub fn agent_scope_path(name: &str, scope: DocumentScope) -> String {
    match scope {
        DocumentScope::GlobalAgent | DocumentScope::ProjectAgent => agent_file_name(name),
        DocumentScope::Workspace => worktree_agent_path(name),
    }
}

/// Human label for an **agent** file root.
pub fn agent_scope_label(scope: DocumentScope) -> &'static str {
    match scope {
        DocumentScope::GlobalAgent => "global",
        DocumentScope::ProjectAgent => "project",
        DocumentScope::Workspace => "worktree",
    }
}

/// Human label for the editor status row; ordinary documents under the workspace root read as
/// "project".
pub fn scope_label(scope: DocumentScope) -> &'static str {
    match scope {
        DocumentScope::Workspace => "project",
        DocumentScope::GlobalAgent => "global",
        DocumentScope::ProjectAgent => "project",
    }
}

/// Whether `name` is usable as an agent filename: it becomes a path segment, so
/// anything that could escape the directory is refused here rather than at the daemon.
pub fn is_valid_agent_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
}

/// The starting template for a brand-new agent: every key the agent file schema
/// accepts is present, and keys it does not read are named in a comment.
pub fn default_agent_template(name: &str, scope: DocumentScope) -> String {
    let scope_note = match scope {
        DocumentScope::Workspace => {
            "This file lives in this checkout's .codegg/agents/ — it applies to this worktree only."
        }
        DocumentScope::ProjectAgent => {
            "This file lives in the project's primary checkout — it applies to every worktree of this project."
        }
        DocumentScope::GlobalAgent => {
            "This file lives in the global agent directory — it applies to EVERY project on this machine."
        }
    };
    format!(
        r#"# Agent definition for {name}.
# {scope_note}
# The filename and the name field below are one identity: rename both together.
# Saving in the editor writes it; the agent appears in the panel after the save.
# Only name and description are required. Every other key is optional.

[agent]
name = "{name}"
description = "Describe what this agent does"

# Which family this agent belongs to: primary | subagent | all.
mode = "primary"

# Roster axes (ADR-0068). selectable decides who may pick this agent for a
# session, subagent decides whether the model may spawn it, and hidden only hides
# the row in a picker — it grants and withholds nothing.
selectable = true
subagent = false
hidden = false
# The agent a fresh session starts on. A shipped default is global by
# construction; declare this only for an agent you are introducing.
default = false

# The planner role. role = "planner" runs the plan-mode contract; any other value
# (or omitting it) runs the ordinary contract.
# role = "planner"

# An explicit model. Omitted means the session's model.
# model = "provider/model"
# fallback_model = "provider/model"
# variant = ""
# Sampling and step budget, when this agent needs its own.
# temperature = 0.2
# top_p = 1.0
# steps = 40

# The system prompt, inline or in a sibling file (relative to this one).
# prompt = ""
# prompt_file = "prompt.md"

# Per-tool permission: allow | deny | ask.
[agent.permissions]
# bash = "ask"
# write = "ask"
# git = "allow"

# capability and tools are deliberately absent: this schema does not read them,
# so a line here would be silently ignored rather than applied.
"#
    )
}

/// The TOML that writes `disable = true` for `name`, as a normal override file.
///
/// **Flat, not `[agent]`-wrapped.** The loader reads the overlay flags at the
/// document root — `TomlAgentInner` has no such field — so a wrapped file parses
/// and is then silently ignored: `d` would write a file and change nothing. The
/// wrapped form is still *accepted* by [`is_disable_only_override`], because a
/// user may write one by hand and it must still be recognised when re-enabling.
pub fn disabled_override_toml(name: &str, scope: DocumentScope) -> String {
    format!(
        r#"# Override that disables the built-in {name} agent.
# Written at {} scope by the agents panel. Press the delete key on the row again
# to re-enable it, or remove this file.
name = "{name}"
disable = true
"#,
        agent_scope_label(scope)
    )
}

/// Whether an override file exists only to carry `disable = true`.
///
/// Re-enabling deletes the file **only** when it says nothing else; one that also
/// carries a definition must be edited instead. Both TOML forms are accepted.
pub fn is_disable_only_override(content: &str) -> bool {
    // Scanned line by line rather than parsed: this crate links no TOML parser,
    // and any key other than `disable`/`name` answers "carries a definition".
    let mut in_table = false;
    let mut saw_disable = false;
    for raw in content.lines() {
        let line = raw.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        if let Some(header) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            if header.trim() != "agent" || in_table {
                return false;
            }
            in_table = true;
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return false;
        };
        match key.trim() {
            "disable" => saw_disable = value.trim() == "true",
            "name" => {}
            _ => return false,
        }
    }
    saw_disable
}

/// Provenance of one agent as the management panel presents it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AgentOrigin {
    /// Compiled into the binary with no override file.
    #[default]
    Default,
    /// A config file in the global agent directory.
    Global,
    /// A config file in the catalog project's primary checkout.
    Project,
    /// A config file in this checkout.
    Worktree,
}

impl AgentOrigin {
    /// Badge shown next to the name.
    pub fn badge(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Global => "global",
            Self::Project => "project",
            Self::Worktree => "worktree",
        }
    }

    /// The authority root this origin's file lives under.
    pub fn scope(self) -> DocumentScope {
        match self {
            Self::Default | Self::Global => DocumentScope::GlobalAgent,
            Self::Project => DocumentScope::ProjectAgent,
            Self::Worktree => DocumentScope::Workspace,
        }
    }

    /// Whether this origin is backed by a file the user wrote.
    pub fn is_user_authored(self) -> bool {
        !matches!(self, Self::Default)
    }

    /// Whether `d` may remove this row's file.
    ///
    /// A default is compiled in, so `d` disables it instead: removing the override
    /// would leave the agent present and make the delete look failed. The command
    /// layer decides that from `built_in`/`disabled` rather than from this.
    pub fn can_delete(self) -> bool {
        self.is_user_authored()
    }
}

/// One row of the agent management panel.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentRow {
    pub name: String,
    pub description: String,
    pub mode: String,
    pub origin: AgentOrigin,
    /// Path relative to this row's authority root; `None` when the agent has no file.
    pub path: Option<String>,
    /// Which authority root `path` is relative to.
    pub scope: DocumentScope,
    /// The registry's own disabled state for this name.
    pub disabled: bool,
    /// Whether a compiled default sits beneath this name.
    pub built_in: bool,
    /// The `subagent` roster axis, as a badge.
    pub subagent: bool,
    /// The `default` roster axis, as a badge.
    pub default_axis: bool,
    /// Absolute path of the effective file, used to copy it on a scope move and to
    /// classify a disable override.
    pub source_path: Option<PathBuf>,
    /// Whether that file exists only to carry `disable = true`.
    pub override_only_disable: bool,
}

impl AgentRow {
    /// The editor target for this row, when it has a file.
    pub fn target(&self) -> Option<(DocumentScope, String)> {
        self.path.clone().map(|path| (self.scope, path))
    }
}

/// Whether a restore action would do anything for `row`: it drops an override, so
/// it is offered exactly when the stack has more than the built-in.
pub fn can_restore(row: &AgentRow) -> bool {
    row.built_in && row.path.is_some()
}

/// The three roots, resolved for one session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentRoots {
    pub workspace_root: PathBuf,
    /// The catalog project's primary checkout, when this session can name it.
    pub project_root: Option<PathBuf>,
    /// Whether the primary checkout **is** this checkout, so the project and
    /// worktree scopes address one directory.
    pub project_is_workspace: bool,
}

impl AgentRoots {
    /// Why `scope` cannot be used here, or `None` when it can.
    pub fn unavailable(&self, scope: DocumentScope) -> Option<String> {
        match scope {
            DocumentScope::GlobalAgent | DocumentScope::Workspace => None,
            DocumentScope::ProjectAgent => {
                if self.project_root.is_some() {
                    None
                } else {
                    Some(
                        "the project's primary checkout is not known in this session — open the \
                         project's workspace view so the daemon reports it"
                            .to_string(),
                    )
                }
            }
        }
    }

    /// Whether `scope` and `other` address the same directory here.
    pub fn same_directory(&self, scope: DocumentScope, other: DocumentScope) -> bool {
        scope == other
            || (self.project_is_workspace
                && matches!(
                    (scope, other),
                    (DocumentScope::Workspace, DocumentScope::ProjectAgent)
                        | (DocumentScope::ProjectAgent, DocumentScope::Workspace)
                ))
    }
}

/// Resolve the three roots from state a session actually populates: the workspace
/// root from the active tab, the project root from the catalog detail (ProjectGet),
/// excluding the managed-worktree workspaces and collapsing when the active
/// workspace is that primary checkout. A root this session cannot name stays
/// `None` — never the workspace root, and never the process cwd.
pub fn resolve_agent_roots(app: &App) -> Result<AgentRoots, String> {
    let context = app.project_execution_context()?;
    let mut project_root = None;
    let mut project_is_workspace = false;

    if let Some(project_id) = context.project_id.as_deref() {
        if let Some(workspaces) = catalog_workspaces(app, project_id) {
            let worktree_workspaces = managed_worktree_workspaces(app);
            let primaries: Vec<&codegg::protocol::dto::ProjectWorkspaceSummaryDto> = workspaces
                .iter()
                .filter(|workspace| {
                    !worktree_workspaces
                        .iter()
                        .any(|id| id == &workspace.workspace_id)
                })
                .collect();
            let active = context.workspace_id.as_deref();
            let active_is_worktree =
                active.is_some_and(|id| worktree_workspaces.iter().any(|known| known == id));
            let active_is_primary = active.is_some_and(|id| {
                primaries
                    .iter()
                    .any(|workspace| workspace.workspace_id == id)
            });
            if active_is_primary && !active_is_worktree {
                project_root = Some(context.workspace_root.clone());
                project_is_workspace = true;
            } else if primaries.len() == 1 {
                project_root = primaries[0].canonical_root.clone().map(PathBuf::from);
                project_is_workspace = project_root
                    .as_deref()
                    .is_some_and(|root| root == context.workspace_root);
            }
        }
    }

    Ok(AgentRoots {
        workspace_root: context.workspace_root,
        project_root,
        project_is_workspace,
    })
}

fn catalog_workspaces<'a>(
    app: &'a App,
    project_id: &str,
) -> Option<&'a Vec<codegg::protocol::dto::ProjectWorkspaceSummaryDto>> {
    if let Some(details) = app
        .project_tabs
        .active()
        .and_then(|tab| tab.project_details.as_ref())
    {
        return Some(&details.workspaces);
    }
    app.dialog_state
        .workspace_dashboard
        .as_ref()
        .and_then(|dashboard| dashboard.view.workspaces.get(project_id))
}

fn managed_worktree_workspaces(app: &App) -> Vec<String> {
    app.dialog_state
        .workspace_dashboard
        .as_ref()
        .map(|dashboard| {
            dashboard
                .view
                .worktrees
                .values()
                .flatten()
                .map(|worktree| worktree.workspace_id.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// Build the management rows: one per resolved name, including disabled and hidden
/// agents. The origin is the **effective** file and `built_in` records whether a
/// compiled default sits beneath it — what separates delete from remove-override.
pub fn agent_rows_for_root(roots: &AgentRoots) -> Vec<AgentRow> {
    agent_rows_with_config(roots, &Config::load_or_default())
}

/// Re-read the registry into the surface, keeping the cursor and dropping any
/// pending question. Called when a completed write changes which agents exist: a
/// row that still says `disabled` after the override was removed is a state
/// nothing can observe. Inert when no surface is mounted — there is no roster to
/// be stale.
pub fn reload_agents_rows(app: &mut App) {
    let Ok(roots) = resolve_agent_roots(app) else {
        return;
    };
    let rows = agent_rows_for_root(&roots);
    app.focus_manager
        .with_dialog_mut::<AgentsDialog, ()>(DialogType::Agents, |dialog| dialog.reload_from(rows));
}

/// Open the agents **box**, loaded from the registry.
///
/// The one seam behind bare `/agents` and `/panels` → Agents: both call this, and
/// it reads the same registry `/agents show` renders. Loading happens **before**
/// the box is pushed, because the first frame must already hold the roster. It
/// opens the box even when the roster cannot be resolved — the reason comes back
/// for the caller to report, and the box names it too.
pub fn open_agents_box(app: &mut App) -> Option<String> {
    let loaded = resolve_agent_roots(app).map(|roots| agent_rows_for_root(&roots));
    app.open_dialog(crate::app::Dialog::Agents);
    match loaded {
        Ok(rows) => {
            app.focus_manager
                .with_dialog_mut::<AgentsDialog, ()>(DialogType::Agents, |dialog| {
                    dialog.reload_from(rows)
                });
            None
        }
        Err(error) => {
            app.focus_manager
                .with_dialog_mut::<AgentsDialog, ()>(DialogType::Agents, |dialog| {
                    dialog.set_unavailable(error.clone())
                });
            Some(error)
        }
    }
}

/// Close the agents **box**, and nothing else: a docked panel is not a dialog,
/// so `q` is inert there and the panel is left with `Shift+Q`.
pub fn close_agents_box(app: &mut App) {
    if app.focus_manager.active_dialog_type() != DialogType::Agents {
        return;
    }
    app.close_dialog();
}

/// Pose the scope question on the live surface: the question lives where the
/// keys are, and the command layer only resolves *which* scopes exist.
fn ask_scope(app: &mut App, question: AgentScopeQuestion) {
    app.focus_manager
        .with_dialog_mut::<AgentsDialog, ()>(DialogType::Agents, |dialog| {
            dialog.set_ask(Some(AgentAsk::Scope(question)))
        });
}

/// Move the keyboard from the agents surface to the editor.
///
/// The surface is put away **after** the open is issued: a box left mounted on
/// the editor is what a reader sees as "the file did not open", and a focused
/// panel keeps every key. Normal mode, the same landing `/files` uses — "the
/// cursor is in the editor" means the surface no longer owns the keyboard.
fn hand_off_to_editor(app: &mut App) {
    if app.focus_manager.active_dialog_type() == DialogType::Agents {
        app.close_dialog();
    }
    super::panels::blur_panel(app);
    super::editor::enter_editor_normal(app);
}

/// Rows for a registry built from an explicit config, split from [`agent_rows_for_root`]
/// so a test can resolve without the user's own config.
fn agent_rows_with_config(roots: &AgentRoots, config: &Config) -> Vec<AgentRow> {
    let mut builder = AssetContextBuilder::new()
        .with_synthetic_project_id(ProjectId::new())
        .with_workspace_root(&roots.workspace_root);
    if let Some(project_root) = roots.project_root.as_deref() {
        if project_root != roots.workspace_root {
            builder = builder.with_project_root(project_root);
        }
    }
    let ctx: AssetContext = match builder.build() {
        Ok(ctx) => ctx,
        Err(_) => return Vec::new(),
    };
    let registry = match AgentRegistry::load_for_context(config, &ctx) {
        Ok(registry) => registry,
        Err(_) => return Vec::new(),
    };
    let disable_kinds = disable_overlay_kinds(registry.diagnostics());
    let mut rows: Vec<AgentRow> = registry
        .list_managed()
        .into_iter()
        .map(|resolved| {
            let built_in = resolved
                .sources
                .iter()
                .any(|source| source.kind == AgentSourceKind::Builtin);
            let effective = resolved.sources.iter().rev().find(|source| {
                matches!(
                    source.kind,
                    AgentSourceKind::GlobalFile
                        | AgentSourceKind::ProjectFile
                        | AgentSourceKind::WorkspaceFile
                )
            });
            let (origin, scope, path, source_path) = match effective.map(|source| &source.kind) {
                Some(AgentSourceKind::GlobalFile) => (
                    AgentOrigin::Global,
                    DocumentScope::GlobalAgent,
                    effective.and_then(|source| file_name_of(source.path.as_deref())),
                    effective.and_then(|source| source.path.clone()),
                ),
                Some(AgentSourceKind::ProjectFile) => (
                    AgentOrigin::Project,
                    DocumentScope::ProjectAgent,
                    effective.and_then(|source| file_name_of(source.path.as_deref())),
                    effective.and_then(|source| source.path.clone()),
                ),
                Some(AgentSourceKind::WorkspaceFile) => (
                    AgentOrigin::Worktree,
                    DocumentScope::Workspace,
                    Some(
                        effective
                            .and_then(|source| source.path.as_deref())
                            .and_then(|path| path.strip_prefix(&roots.workspace_root).ok())
                            .map(|relative| relative.to_string_lossy().replace('\\', "/"))
                            .unwrap_or_else(|| worktree_agent_path(&resolved.agent.name)),
                    ),
                    effective.and_then(|source| source.path.clone()),
                ),
                // A *disabled* default keeps its built-in source entry only and never
                // appends the overriding file to `sources`, so only this diagnostic arm
                // can find the override `d` needs to re-enable it.
                _ => match disable_kinds
                    .get(&resolved.agent.name)
                    .and_then(|kind| disabled_override_file(roots, &resolved.agent.name, kind))
                {
                    Some((origin, scope, path, absolute)) => (origin, scope, Some(path), absolute),
                    None => (AgentOrigin::Default, DocumentScope::GlobalAgent, None, None),
                },
            };
            let override_only_disable = source_path
                .as_deref()
                .and_then(|path| std::fs::read_to_string(path).ok())
                .is_some_and(|content| is_disable_only_override(&content));
            let axes = resolved.agent.resolved_axes();
            AgentRow {
                name: resolved.agent.name.clone(),
                description: resolved.agent.description.clone(),
                mode: format!("{:?}", resolved.agent.mode),
                origin,
                path,
                scope,
                disabled: resolved.disabled,
                built_in,
                subagent: axes.1,
                default_axis: axes.2,
                source_path,
                override_only_disable,
            }
        })
        .collect();
    rows.sort_by(|left, right| left.name.cmp(&right.name));
    rows
}

/// Which layer disabled each agent, from the registry's own diagnostics.
///
/// This is the only carrier: the resolver applies the overlay, pushes an `Info`
/// diagnostic naming the layer, and `continue`s before appending that file to
/// `sources`. The message is matched because the diagnostic has no field for the
/// overlay kind; its shape (`agent '<name>' disabled by <layer> file overlay`) is
/// written by `registry.rs` in one place, and a change there can only make this
/// map empty — degrading `d` to "disabled in configuration" rather than pointing
/// at a wrong file.
fn disable_overlay_kinds(
    diagnostics: &[codegg::agent::registry::AgentDiagnostic],
) -> std::collections::HashMap<String, AgentSourceKind> {
    diagnostics
        .iter()
        .filter(|diagnostic| {
            diagnostic.severity == codegg::agent::registry::AgentDiagnosticSeverity::Info
                && diagnostic.source.as_ref().is_some_and(|kind| {
                    matches!(
                        kind,
                        AgentSourceKind::GlobalFile
                            | AgentSourceKind::ProjectFile
                            | AgentSourceKind::WorkspaceFile
                    )
                })
                && diagnostic
                    .message
                    .starts_with(&format!("agent '{}' disabled by ", diagnostic.agent_name))
        })
        .filter_map(|diagnostic| {
            diagnostic
                .source
                .clone()
                .map(|kind| (diagnostic.agent_name.clone(), kind))
        })
        .collect()
}

/// The file that carries the disable override for `name`, given the layer that
/// disabled it: `<agents-dir>/<name>.toml`, TOML because a frontmatter file cannot
/// carry the flag (`file_agents.rs`).
///
/// The absolute path is `None` only when this session cannot name the root — the
/// global agents directory comes from the platform config dir, which is optional — and
/// the row still names and scopes the file so the editor can open it.
fn disabled_override_file(
    roots: &AgentRoots,
    name: &str,
    kind: &AgentSourceKind,
) -> Option<(AgentOrigin, DocumentScope, String, Option<PathBuf>)> {
    let file = agent_file_name(name);
    match kind {
        AgentSourceKind::GlobalFile => Some((
            AgentOrigin::Global,
            DocumentScope::GlobalAgent,
            file.clone(),
            codegg::agent::asset_context::default_global_agents_root().map(|root| root.join(&file)),
        )),
        AgentSourceKind::ProjectFile => Some((
            AgentOrigin::Project,
            DocumentScope::ProjectAgent,
            file.clone(),
            roots
                .project_root
                .as_ref()
                .map(|root| root.join(PROJECT_AGENT_DIR).join(&file)),
        )),
        AgentSourceKind::WorkspaceFile => Some((
            AgentOrigin::Worktree,
            DocumentScope::Workspace,
            agent_scope_path(name, DocumentScope::Workspace),
            Some(roots.workspace_root.join(PROJECT_AGENT_DIR).join(&file)),
        )),
        _ => None,
    }
}

fn file_name_of(path: Option<&Path>) -> Option<String> {
    path.and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
}

/// Which question a scope answer belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopePurpose {
    /// Create a new agent at the chosen scope.
    New,
    /// Move the selected agent to the chosen scope.
    Move,
}

/// One offered scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentScopeOption {
    pub scope: DocumentScope,
    pub label: &'static str,
    pub available: bool,
    /// Why the scope is unavailable, or what choosing it means here.
    pub note: Option<String>,
}

/// The question the panel poses before it touches a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentScopeQuestion {
    pub purpose: ScopePurpose,
    pub name: String,
    pub options: Vec<AgentScopeOption>,
    /// Index of the option the cursor starts on.
    pub selected: usize,
}

impl AgentScopeQuestion {
    /// The option under the cursor.
    pub fn current(&self) -> Option<&AgentScopeOption> {
        self.options.get(self.selected)
    }

    /// Move the cursor to the next available option in `delta`'s direction.
    pub fn step(&mut self, delta: isize) {
        if self.options.is_empty() {
            return;
        }
        let len = self.options.len();
        let mut index = self.selected;
        for _ in 0..len {
            index = if delta.is_negative() {
                (index + len - 1) % len
            } else {
                (index + 1) % len
            };
            if self.options[index].available {
                self.selected = index;
                return;
            }
        }
    }
}

/// Build the scope question for `purpose`. The default is **project** when this
/// session can reach it, then worktree, then global; a scope it cannot reach is
/// offered but refused, with the reason on the row, so no expected scope is hidden.
pub fn scope_question(
    roots: &AgentRoots,
    purpose: ScopePurpose,
    name: &str,
    current: Option<DocumentScope>,
) -> AgentScopeQuestion {
    let mut options: Vec<AgentScopeOption> = Vec::new();
    let mut push = |scope: DocumentScope, label: &'static str, default_note: &str| {
        let unavailable = roots.unavailable(scope);
        let mut note = unavailable
            .clone()
            .unwrap_or_else(|| default_note.to_string());
        let collapsed = roots.project_is_workspace
            && matches!(
                scope,
                DocumentScope::ProjectAgent | DocumentScope::Workspace
            );
        if unavailable.is_none() && collapsed {
            note = "the project's primary checkout is this checkout, so project and worktree \
                    are one directory"
                .to_string();
        }
        options.push(AgentScopeOption {
            scope,
            label,
            available: unavailable.is_none(),
            note: Some(note),
        });
    };
    push(
        DocumentScope::GlobalAgent,
        "global",
        "every project on this machine",
    );
    if roots.project_is_workspace {
        // One directory, one name: offering both would be two names for the
        // same place.
        push(
            DocumentScope::Workspace,
            "project / worktree",
            "this checkout",
        );
    } else {
        push(
            DocumentScope::ProjectAgent,
            "project",
            "the project's primary checkout",
        );
        push(DocumentScope::Workspace, "worktree", "this checkout");
    }

    let preferred: [DocumentScope; 3] = match purpose {
        ScopePurpose::New => [
            DocumentScope::ProjectAgent,
            DocumentScope::Workspace,
            DocumentScope::GlobalAgent,
        ],
        ScopePurpose::Move => [DocumentScope::GlobalAgent; 3],
    };
    let mut selected = 0;
    for wanted in preferred {
        if let Some(index) = options
            .iter()
            .position(|option| option.available && option.scope == wanted)
        {
            selected = index;
            break;
        }
    }
    if purpose == ScopePurpose::Move {
        if let Some(current) = current {
            if let Some(index) = options
                .iter()
                .position(|option| option.scope == current && option.available)
            {
                selected = index;
                if let Some(option) = options.get_mut(index) {
                    option.note = option
                        .note
                        .take()
                        .map(|note| format!("current — {note}"))
                        .or_else(|| Some("current".to_string()));
                }
            }
        }
    }
    AgentScopeQuestion {
        purpose,
        name: name.to_string(),
        options,
        selected,
    }
}

/// Result of validating a new-agent request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewAgentOutcome {
    /// Opened the template for this new name.
    Created(NewAgentTarget),
    /// Opened the existing config for editing.
    Existing(NewAgentTarget),
    /// Refused; the message names the reason.
    Refused(String),
}

/// Where a new-agent request should land.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAgentTarget {
    pub name: String,
    pub scope: DocumentScope,
    pub path: String,
}

/// Split an optional leading scope word off a `:new` argument.
///
/// The scope word is only consumed when a name follows it, so no agent name is
/// unreachable.
pub fn split_scope_word(argument: &str, default_scope: DocumentScope) -> (DocumentScope, String) {
    let mut parts = argument.split_whitespace();
    let first = parts.next().unwrap_or_default();
    let rest: Vec<&str> = parts.collect();
    if !rest.is_empty() {
        match first {
            "global" => return (DocumentScope::GlobalAgent, rest.join(" ")),
            "project" => return (DocumentScope::ProjectAgent, rest.join(" ")),
            "worktree" | "workspace" => return (DocumentScope::Workspace, rest.join(" ")),
            _ => {}
        }
    }
    (default_scope, argument.trim().to_string())
}

/// Decide what `:new` should do.
///
/// A name that already exists opens its config rather than refusing: create is
/// how a user reaches *edit* as well, and a second definition of the same name
/// would only shadow the first.
pub fn resolve_new_agent(
    argument: Option<String>,
    default_scope: DocumentScope,
    rows: &[AgentRow],
) -> NewAgentOutcome {
    let raw = argument.unwrap_or_default();
    let (scope, name) = split_scope_word(&raw, default_scope);
    if name.is_empty() {
        return NewAgentOutcome::Refused(
            "`:new` needs a name — try `:new my-agent` or `:new worktree my-agent`".to_string(),
        );
    }
    if !is_valid_agent_name(&name) {
        return NewAgentOutcome::Refused(format!(
            "`{name}` is not a usable agent name — use letters, digits, `-` and `_`"
        ));
    }
    let path = agent_scope_path(&name, scope);
    let target = NewAgentTarget {
        name: name.clone(),
        scope,
        path: path.clone(),
    };
    if let Some(row) = rows.iter().find(|row| row.name == name) {
        if let Some((row_scope, row_path)) = row.target() {
            return NewAgentOutcome::Existing(NewAgentTarget {
                name,
                scope: row_scope,
                path: row_path,
            });
        }
    }
    NewAgentOutcome::Created(target)
}

/// Implement `:new` and the panel's add key, through the normal editor path.
pub fn create_agent_draft(app: &mut App, name: &str, default_scope: DocumentScope) {
    let roots = match resolve_agent_roots(app) {
        Ok(roots) => roots,
        Err(error) => {
            app.messages_state.toasts.warning(&error);
            return;
        }
    };
    let rows = agent_rows_for_root(&roots);
    let argument = if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    };
    match resolve_new_agent(argument, default_scope, &rows) {
        NewAgentOutcome::Refused(message) => {
            app.open_info_dialog(
                crate::components::dialogs::info::InfoType::Usage,
                vec![message],
            );
        }
        NewAgentOutcome::Existing(target) => {
            super::editor::open_editor_in(app, &target.path, target.scope);
        }
        NewAgentOutcome::Created(target) => {
            if let Some(reason) = roots.unavailable(target.scope) {
                app.messages_state.toasts.warning(&format!(
                    "Cannot create at {} scope: {reason}",
                    agent_scope_label(target.scope)
                ));
                return;
            }
            // Provisional: `a` then `:q` must leave no file and no agent, so
            // the draft is discarded when the close does not follow a save.
            super::editor::open_editor_template_in(
                app,
                &target.path,
                &default_agent_template(&target.name, target.scope),
                target.scope,
                true,
            );
        }
    }
}

/// Label for the primary action on `row`, used by the panel footer.
pub fn primary_action_label(row: &AgentRow) -> &'static str {
    if row.path.is_some() {
        "edit"
    } else {
        "override"
    }
}

/// What the surface asked the command layer to do with one agent — a
/// *selection*, not an instruction: the command layer resolves the row's
/// provenance and decides what the verb means, or refuses it. A verb the
/// surface could not offer still arrives here as a refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentSelection {
    /// Open the agent's config, or write an override when it has none.
    Edit,
    /// Delete the file, disable a default, or re-enable a disabled agent —
    /// one key, and the command layer picks from `built_in`/`disabled`.
    Delete,
    /// Drop an override, leaving the built-in active again.
    Restore,
    /// Create a new agent at a scope the surface asks for.
    New,
    /// Move the selected agent's file to another scope.
    Scope,
}

/// Resolve one management action against the loaded rows.
///
/// The surface hides an unavailable verb, and this refuses one anyway: the
/// surface and this function are the same rule reached two ways.
pub fn apply_agent_selection(app: &mut App, selection: AgentSelection, name: &str) {
    let roots = match resolve_agent_roots(app) {
        Ok(roots) => roots,
        Err(error) => {
            app.messages_state.toasts.warning(&format!(
                "Agent actions need a resolved project and workspace ({error})"
            ));
            return;
        }
    };
    let rows = agent_rows_for_root(&roots);
    match selection {
        AgentSelection::New => {
            let question = scope_question(&roots, ScopePurpose::New, NEW_AGENT_NAME, None);
            ask_scope(app, question);
            return;
        }
        AgentSelection::Scope => {
            let Some(row) = rows.iter().find(|row| row.name == name) else {
                app.messages_state
                    .toasts
                    .warning(&format!("Agent `{name}` is no longer defined"));
                return;
            };
            if row.path.is_none() {
                app.messages_state.toasts.warning(&format!(
                    "`{name}` is a built-in and has no file to move — press `e` to write an override"
                ));
                return;
            }
            let question = scope_question(&roots, ScopePurpose::Move, name, Some(row.scope));
            ask_scope(app, question);
            return;
        }
        _ => {}
    }
    let Some(row) = rows.iter().find(|row| row.name == name) else {
        app.messages_state
            .toasts
            .warning(&format!("Agent `{name}` is no longer defined"));
        return;
    };
    match selection {
        AgentSelection::Edit => edit_agent(app, row, &roots),
        AgentSelection::Delete => {
            if row.disabled {
                re_enable_agent(app, row);
            } else {
                disable_or_delete_agent(app, row, &roots);
            }
        }
        AgentSelection::Restore => {
            if !can_restore(row) {
                return;
            }
            let Some((scope, path)) = row.target() else {
                return;
            };
            app.messages_state.toasts.info(&format!(
                "Removed the {} override for `{}` — the built-in is active again",
                agent_scope_label(scope),
                row.name
            ));
            super::editor::delete_file_in(app, &path, scope);
        }
        AgentSelection::New | AgentSelection::Scope => unreachable!("handled above"),
    }
}

/// Apply the answer to a scope question.
pub fn apply_agent_scope_choice(
    app: &mut App,
    purpose: ScopePurpose,
    name: &str,
    scope: DocumentScope,
) {
    let roots = match resolve_agent_roots(app) {
        Ok(roots) => roots,
        Err(error) => {
            app.messages_state.toasts.warning(&error);
            return;
        }
    };
    if let Some(reason) = roots.unavailable(scope) {
        app.messages_state.toasts.warning(&format!(
            "{} scope is unavailable: {reason}",
            agent_scope_label(scope)
        ));
        return;
    }
    match purpose {
        ScopePurpose::New => create_agent_draft(app, name, scope),
        ScopePurpose::Move => {
            let rows = agent_rows_for_root(&roots);
            match rows.iter().find(|row| row.name == name) {
                Some(row) => move_agent_file(app, row, &roots, scope),
                None => app
                    .messages_state
                    .toasts
                    .warning(&format!("Agent `{name}` is no longer defined")),
            }
        }
    }
}

fn edit_agent(app: &mut App, row: &AgentRow, roots: &AgentRoots) {
    if let Some((scope, path)) = row.target() {
        super::editor::open_editor_in(app, &path, scope);
        hand_off_to_editor(app);
        return;
    }
    // A default has no file to edit, and ADR-0078 R3 fixes its scope at
    // global: editing it materialises the override there.
    if let Some(reason) = roots.unavailable(DocumentScope::GlobalAgent) {
        app.messages_state.toasts.warning(&reason);
        return;
    }
    let scope = DocumentScope::GlobalAgent;
    // An override for a compiled-in default is a **new file**, so it is
    // provisional on the same terms as `a`: closing it unsaved must not leave
    // an agent behind.
    super::editor::open_editor_template_in(
        app,
        &agent_scope_path(&row.name, scope),
        &default_agent_template(&row.name, scope),
        scope,
        true,
    );
    hand_off_to_editor(app);
}

fn disable_or_delete_agent(app: &mut App, row: &AgentRow, roots: &AgentRoots) {
    // A default with no override: disable it by writing the flag where the
    // default resolves. There is no file to delete.
    if row.built_in && row.path.is_none() {
        let scope = DocumentScope::GlobalAgent;
        if let Some(reason) = roots.unavailable(scope) {
            app.messages_state.toasts.warning(&reason);
            return;
        }
        app.messages_state.toasts.info(&format!(
            "Disabled the default `{}` with a global override — press `d` again to re-enable it",
            row.name
        ));
        super::editor::create_file_in(
            app,
            &agent_scope_path(&row.name, scope),
            &disabled_override_toml(&row.name, scope),
            scope,
        );
        return;
    }
    let Some((scope, path)) = row.target() else {
        app.messages_state.toasts.warning(&format!(
            "`{}` has no agent file — it comes from configuration, so there is nothing to delete",
            row.name
        ));
        return;
    };
    if row.built_in {
        app.messages_state.toasts.info(&format!(
            "Removed the {} override for `{}` — the built-in is active again",
            agent_scope_label(scope),
            row.name
        ));
    } else {
        app.messages_state.toasts.info(&format!(
            "Deleted the {} agent `{}`",
            agent_scope_label(scope),
            row.name
        ));
    }
    super::editor::delete_file_in(app, &path, scope);
}

fn re_enable_agent(app: &mut App, row: &AgentRow) {
    let Some((scope, path)) = row.target() else {
        app.messages_state.toasts.warning(&format!(
            "`{}` is disabled in configuration, not in a file — edit the config to re-enable it",
            row.name
        ));
        return;
    };
    // Only a file the panel wrote for this purpose is deleted; one that also
    // carries a definition is opened so the user removes the flag themselves.
    if row.built_in && row.override_only_disable {
        app.messages_state.toasts.info(&format!(
            "Re-enabled `{}` — removed the {} disable override",
            row.name,
            agent_scope_label(scope)
        ));
        super::editor::delete_file_in(app, &path, scope);
        return;
    }
    app.messages_state.toasts.info(&format!(
        "`{}` carries its own definition — remove `disable = true` from the {} file",
        row.name,
        agent_scope_label(scope)
    ));
    super::editor::open_editor_in(app, &path, scope);
    hand_off_to_editor(app);
}

/// Move one agent file to `target`, creating there before deleting the source.
///
/// The content comes from the file the registry just named, never from a path
/// the user typed, and the write goes through the daemon's checked document
/// path. A create that fails leaves the source untouched.
fn move_agent_file(app: &mut App, row: &AgentRow, roots: &AgentRoots, target: DocumentScope) {
    let Some((source_scope, source_path)) = row.target() else {
        app.messages_state.toasts.warning(&format!(
            "`{}` is a built-in and has no file to move — override it with `e` instead",
            row.name
        ));
        return;
    };
    // "Already there" is refused rather than performed: a create at the
    // source root would collide with the file the move then deletes, and on
    // the collapsed profile (primary checkout == this checkout) the two
    // scopes are one directory, so a create-then-delete move would delete
    // what it just wrote.
    if roots.same_directory(source_scope, target) {
        app.messages_state.toasts.info(&format!(
            "`{}` already lives at {} scope — nothing to move",
            row.name,
            agent_scope_label(target)
        ));
        return;
    }
    let Some(absolute) = row.source_path.as_deref() else {
        app.messages_state
            .toasts
            .warning(&format!("`{}` has no file this session can read", row.name));
        return;
    };
    let content = match std::fs::read_to_string(absolute) {
        Ok(content) => content,
        Err(error) => {
            app.messages_state.toasts.warning(&format!(
                "Cannot move `{}`: {error}; nothing was changed",
                row.name
            ));
            return;
        }
    };
    let target_path = agent_scope_path(&row.name, target);
    super::editor::move_file_in(
        app,
        &source_path,
        source_scope,
        &target_path,
        target,
        &content,
    );
}

/// Where `:wq` inside an agent config takes the user next.
pub const AGENT_EDITOR_HINT: &str = ":wq saves the agent and refreshes the panel";

/// Whether a path is an agent config **at the given scope**.
///
/// Scope-qualified on purpose: a workspace file called `build.toml` is not a
/// global agent, and refreshing the wrong registry after a save is a lie.
pub fn is_agent_config_path(path: &str, scope: DocumentScope) -> bool {
    let normalized = path.replace('\\', "/");
    match scope {
        DocumentScope::Workspace => {
            let Some(rest) = normalized.strip_prefix(&format!("{PROJECT_AGENT_DIR}/")) else {
                return false;
            };
            !rest.is_empty() && rest.ends_with(".toml") && !rest.contains('/')
        }
        DocumentScope::GlobalAgent => DocumentScope::GlobalAgent
            .validate_global_agent_filename(&normalized)
            .is_ok(),
        DocumentScope::ProjectAgent => DocumentScope::ProjectAgent
            .validate_project_agent_filename(&normalized)
            .is_ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codegg::agent::definition::{AgentCapability, AgentMode};

    fn roots(workspace_root: &Path) -> AgentRoots {
        AgentRoots {
            workspace_root: workspace_root.to_path_buf(),
            project_root: None,
            project_is_workspace: false,
        }
    }

    fn rows_of(dir: &Path) -> Vec<AgentRow> {
        agent_rows_with_config(&roots(dir), &Config::default())
    }

    fn write_agent(dir: &Path, name: &str, body: &str) {
        let agents = dir.join(PROJECT_AGENT_DIR);
        std::fs::create_dir_all(&agents).unwrap();
        std::fs::write(agents.join(agent_file_name(name)), body).unwrap();
    }

    fn load_agent(dir: &Path, name: &str) -> codegg::agent::definition::Agent {
        let ctx: AssetContext = AssetContextBuilder::new()
            .with_synthetic_project_id(ProjectId::new())
            .with_workspace_root(dir)
            .build()
            .unwrap();
        let registry = AgentRegistry::load_for_context(&Config::default(), &ctx).unwrap();
        registry
            .get(name)
            .unwrap_or_else(|| panic!("{name} did not resolve"))
            .agent
            .clone()
    }

    #[test]
    fn the_template_round_trips_through_the_loader() {
        // The template has to be a loadable agent the moment it is saved, so
        // the loader is the only authority that can say whether it is.
        let dir = tempfile::tempdir().unwrap();
        write_agent(
            dir.path(),
            "reviewer",
            &default_agent_template("reviewer", DocumentScope::Workspace),
        );
        let agent = load_agent(dir.path(), "reviewer");
        assert_eq!(agent.name, "reviewer");
        assert!(!agent.description.is_empty());
        assert_eq!(agent.mode, AgentMode::Primary);
    }

    #[test]
    fn the_template_carries_every_axis_it_declares() {
        let dir = tempfile::tempdir().unwrap();
        write_agent(
            dir.path(),
            "reviewer",
            &default_agent_template("reviewer", DocumentScope::Workspace),
        );
        let agent = load_agent(dir.path(), "reviewer");
        assert!(agent.selectable, "the template declares selectable");
        assert!(!agent.subagent, "the template declares subagent = false");
        assert!(!agent.hidden, "the template declares hidden = false");
        assert!(!agent.default, "the template declares default = false");
        assert_eq!(agent.capability, AgentCapability::Full);
    }

    #[test]
    fn the_template_declares_every_key_the_file_schema_accepts() {
        let template = default_agent_template("reviewer", DocumentScope::Workspace);
        for key in [
            "name =",
            "description =",
            "mode =",
            "selectable =",
            "subagent =",
            "hidden =",
            "default =",
            "# role =",
            "# model =",
            "# temperature =",
            "# steps =",
            "# prompt =",
            "[agent.permissions]",
            "# bash = \"ask\"",
        ] {
            assert!(template.contains(key), "template is missing {key}");
        }
        // The two keys the schema does not read are named only in a comment:
        // an active line would be silently ignored instead of applied.
        assert!(!template.contains("\ncapability ="));
        assert!(!template.contains("\ntools ="));
        assert!(template.contains("# capability and tools are deliberately absent"));
    }

    #[test]
    fn an_uncommented_permission_key_is_read_by_the_loader() {
        // Proves the permissions section is a live key and not decoration.
        let dir = tempfile::tempdir().unwrap();
        let template = default_agent_template("reviewer", DocumentScope::Workspace)
            .replace("# bash = \"ask\"", "bash = \"ask\"");
        write_agent(dir.path(), "reviewer", &template);
        let agent = load_agent(dir.path(), "reviewer");
        assert_eq!(
            agent.permissions.get("bash").map(String::as_str),
            Some("ask")
        );
    }

    #[test]
    fn the_deactivation_override_names_the_agent_it_suppresses() {
        let override_toml = disabled_override_toml("build", DocumentScope::GlobalAgent);
        assert!(override_toml.contains("name = \"build\""));
        assert!(override_toml.contains("disable = true"));
        assert!(override_toml.contains("global scope"));
    }

    #[test]
    fn the_deactivation_override_actually_disables_the_built_in() {
        // Through the registry, not on the text: the flag lives at the
        // document root, so a wrapped file parses and is then ignored — which
        // would leave `d` writing a file that changes nothing, and only a
        // load would notice.
        let dir = tempfile::tempdir().unwrap();
        write_agent(
            dir.path(),
            "build",
            &disabled_override_toml("build", DocumentScope::Workspace),
        );
        let rows = rows_of(dir.path());
        let row = rows
            .iter()
            .find(|row| row.name == "build")
            .expect("a disabled default stays a management row");
        assert!(
            row.disabled,
            "the override the panel writes must disable it"
        );
        assert!(row.override_only_disable, "row = {row:?}");
    }

    #[test]
    fn a_disable_only_override_is_told_apart_from_a_definition() {
        // Re-enabling deletes the file only when it says nothing else.
        assert!(is_disable_only_override(&disabled_override_toml(
            "build",
            DocumentScope::GlobalAgent
        )));
        assert!(is_disable_only_override(
            "[agent]\nname = \"build\"\ndisable = true\n"
        ));
        assert!(!is_disable_only_override(
            "[agent]\nname = \"build\"\ndisable = true\ndescription = \"mine\"\n"
        ));
        assert!(!is_disable_only_override("[agent]\nname = \"build\"\n"));
        assert!(!is_disable_only_override("not toml at all"));
    }

    #[test]
    fn each_origin_badge_and_scope_names_its_own_root() {
        assert_eq!(AgentOrigin::Default.badge(), "default");
        assert_eq!(AgentOrigin::Global.badge(), "global");
        assert_eq!(AgentOrigin::Project.badge(), "project");
        assert_eq!(AgentOrigin::Worktree.badge(), "worktree");
        assert_eq!(AgentOrigin::Default.scope(), DocumentScope::GlobalAgent);
        assert_eq!(AgentOrigin::Global.scope(), DocumentScope::GlobalAgent);
        assert_eq!(AgentOrigin::Project.scope(), DocumentScope::ProjectAgent);
        assert_eq!(AgentOrigin::Worktree.scope(), DocumentScope::Workspace);
        assert!(!AgentOrigin::Default.is_user_authored());
        assert!(AgentOrigin::Worktree.is_user_authored());
    }

    #[test]
    fn the_scope_question_defaults_to_project_and_refuses_what_is_unreachable() {
        let unresolved = roots(Path::new("/tmp/checkout"));
        let question = scope_question(&unresolved, ScopePurpose::New, "agent", None);
        assert_eq!(
            question.current().map(|option| option.scope),
            Some(DocumentScope::Workspace)
        );
        let project = question
            .options
            .iter()
            .find(|option| option.scope == DocumentScope::ProjectAgent)
            .expect("project is offered even when it is unreachable");
        assert!(!project.available);
        assert!(project
            .note
            .as_deref()
            .is_some_and(|note| note.contains("not known in this session")));

        let reachable = AgentRoots {
            workspace_root: PathBuf::from("/tmp/worktree"),
            project_root: Some(PathBuf::from("/tmp/primary")),
            project_is_workspace: false,
        };
        let question = scope_question(&reachable, ScopePurpose::New, "agent", None);
        assert_eq!(
            question.current().map(|option| option.scope),
            Some(DocumentScope::ProjectAgent),
            "add defaults to project"
        );
    }

    #[test]
    fn a_collapsed_project_root_offers_one_local_scope_and_says_why() {
        let collapsed = AgentRoots {
            workspace_root: PathBuf::from("/tmp/primary"),
            project_root: Some(PathBuf::from("/tmp/primary")),
            project_is_workspace: true,
        };
        let question = scope_question(&collapsed, ScopePurpose::New, "agent", None);
        let labels: Vec<&str> = question.options.iter().map(|option| option.label).collect();
        assert_eq!(labels, vec!["global", "project / worktree"]);
        let local = &question.options[1];
        assert_eq!(local.scope, DocumentScope::Workspace);
        assert!(local
            .note
            .as_deref()
            .is_some_and(|note| note.contains("one directory")));
    }

    #[test]
    fn moving_marks_the_current_scope() {
        let reachable = AgentRoots {
            workspace_root: PathBuf::from("/tmp/worktree"),
            project_root: Some(PathBuf::from("/tmp/primary")),
            project_is_workspace: false,
        };
        let question = scope_question(
            &reachable,
            ScopePurpose::Move,
            "reviewer",
            Some(DocumentScope::GlobalAgent),
        );
        let current = question.current().expect("an option is selected");
        assert_eq!(current.scope, DocumentScope::GlobalAgent);
        assert!(current
            .note
            .as_deref()
            .is_some_and(|note| note.starts_with("current")));
    }

    #[test]
    fn agent_names_reject_anything_that_could_escape_the_directory() {
        assert!(is_valid_agent_name("reviewer"));
        assert!(is_valid_agent_name("my-agent_2"));
        assert!(!is_valid_agent_name(""));
        assert!(!is_valid_agent_name("../evil"));
        assert!(!is_valid_agent_name("a/b"));
        assert!(!is_valid_agent_name(".."));
        assert!(!is_valid_agent_name("has space"));
        assert!(!is_valid_agent_name(&"x".repeat(65)));
    }

    #[test]
    fn new_defaults_to_project_scope_and_a_leading_word_can_pick_another() {
        assert_eq!(
            split_scope_word("reviewer", DocumentScope::ProjectAgent),
            (DocumentScope::ProjectAgent, "reviewer".to_string())
        );
        assert_eq!(
            split_scope_word("global reviewer", DocumentScope::ProjectAgent),
            (DocumentScope::GlobalAgent, "reviewer".to_string())
        );
        assert_eq!(
            split_scope_word("worktree reviewer", DocumentScope::ProjectAgent),
            (DocumentScope::Workspace, "reviewer".to_string())
        );
        // A scope word with no name is just an agent named that.
        assert_eq!(
            split_scope_word("global", DocumentScope::ProjectAgent),
            (DocumentScope::ProjectAgent, "global".to_string())
        );
    }

    #[test]
    fn a_new_name_lands_at_the_requested_scope_and_an_existing_one_opens_its_file() {
        let empty: Vec<AgentRow> = Vec::new();
        match resolve_new_agent(Some("reviewer".into()), DocumentScope::ProjectAgent, &empty) {
            NewAgentOutcome::Created(target) => {
                assert_eq!(target.scope, DocumentScope::ProjectAgent);
                assert_eq!(target.path, "reviewer.toml");
            }
            other => panic!("expected Created, got {other:?}"),
        }
        match resolve_new_agent(
            Some("worktree reviewer".into()),
            DocumentScope::ProjectAgent,
            &empty,
        ) {
            NewAgentOutcome::Created(target) => {
                assert_eq!(target.scope, DocumentScope::Workspace);
                assert_eq!(target.path, ".codegg/agents/reviewer.toml");
            }
            other => panic!("expected Created, got {other:?}"),
        }
        let existing = vec![AgentRow {
            name: "reviewer".into(),
            scope: DocumentScope::Workspace,
            path: Some(".codegg/agents/reviewer.toml".into()),
            built_in: false,
            ..AgentRow::default()
        }];
        match resolve_new_agent(Some("reviewer".into()), DocumentScope::Workspace, &existing) {
            NewAgentOutcome::Existing(_) => {}
            other => panic!("an existing name opens its file, got {other:?}"),
        }
    }

    #[test]
    fn a_refused_name_explains_itself() {
        let rows: Vec<AgentRow> = Vec::new();
        assert!(matches!(
            resolve_new_agent(None, DocumentScope::Workspace, &rows),
            NewAgentOutcome::Refused(_)
        ));
        assert!(matches!(
            resolve_new_agent(Some("bad/name".into()), DocumentScope::Workspace, &rows),
            NewAgentOutcome::Refused(_)
        ));
    }

    #[test]
    fn an_agent_config_is_recognised_only_at_its_own_scope() {
        assert!(is_agent_config_path(
            ".codegg/agents/build.toml",
            DocumentScope::Workspace
        ));
        assert!(!is_agent_config_path(
            "build.toml",
            DocumentScope::Workspace
        ));
        assert!(is_agent_config_path(
            "build.toml",
            DocumentScope::GlobalAgent
        ));
        assert!(is_agent_config_path(
            "build.toml",
            DocumentScope::ProjectAgent
        ));
        assert!(!is_agent_config_path(
            ".codegg/agents/build.toml",
            DocumentScope::ProjectAgent
        ));
        assert!(!is_agent_config_path(
            "src/main.rs",
            DocumentScope::Workspace
        ));
        assert!(!is_agent_config_path(
            ".codegg/agents/build.md",
            DocumentScope::Workspace
        ));
        assert!(!is_agent_config_path(
            "nested/build.toml",
            DocumentScope::GlobalAgent
        ));
    }

    #[test]
    fn restore_is_offered_exactly_when_the_stack_has_more_than_the_built_in() {
        let plain = AgentRow {
            name: "build".into(),
            built_in: true,
            ..AgentRow::default()
        };
        assert!(!can_restore(&plain), "no override means nothing to restore");
        let overridden = AgentRow {
            path: Some("build.toml".into()),
            scope: DocumentScope::GlobalAgent,
            ..plain.clone()
        };
        assert!(can_restore(&overridden));
        let custom = AgentRow {
            path: Some("mine.toml".into()),
            built_in: false,
            ..AgentRow::default()
        };
        assert!(
            !can_restore(&custom),
            "a custom agent is deleted, not restored"
        );
    }

    #[test]
    fn a_disabled_workspace_default_is_managed_but_not_selectable() {
        // The row list keeps it so the panel can re-enable it; the selectable
        // projection does not, which is what makes it unspawnable too.
        let dir = tempfile::tempdir().unwrap();
        write_agent(dir.path(), "build", "name = \"build\"\ndisable = true\n");
        let rows = rows_of(dir.path());
        let row = rows
            .iter()
            .find(|row| row.name == "build")
            .expect("a disabled default stays in the management rows");
        assert!(row.disabled);
        assert!(row.built_in, "build is a compiled default");
        assert!(row.override_only_disable, "row = {row:?}");
        assert_eq!(row.origin, AgentOrigin::Worktree);
        assert!(!can_restore(row) || row.path.is_some());

        let ctx: AssetContext = AssetContextBuilder::new()
            .with_synthetic_project_id(ProjectId::new())
            .with_workspace_root(dir.path())
            .build()
            .unwrap();
        let registry = AgentRegistry::load_for_context(&Config::default(), &ctx).unwrap();
        assert!(!registry
            .list_selectable()
            .iter()
            .any(|agent| agent.agent.name == "build"));
        assert!(!registry
            .list_spawnable()
            .iter()
            .any(|agent| agent.agent.name == "build"));
        assert!(registry.get_selectable("build").is_none());
    }

    #[test]
    fn a_subagent_row_carries_the_subagent_badge() {
        let dir = tempfile::tempdir().unwrap();
        write_agent(
            dir.path(),
            "helper",
            "[agent]\nname = \"helper\"\ndescription = \"d\"\nmode = \"subagent\"\nsubagent = true\nselectable = false\n",
        );
        let rows = rows_of(dir.path());
        let row = rows.iter().find(|row| row.name == "helper").unwrap();
        assert!(row.subagent, "the subagent axis is a badge");
        assert_eq!(row.origin, AgentOrigin::Worktree);
    }
}
