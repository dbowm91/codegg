use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use crate::agent::asset_context::AssetContext;
use crate::config::schema::{AgentConfig, Config};
use crate::error::AgentError;

use super::definition::{
    agent_from_config, builtin_agents, merge_agent_config, parse_mode, Agent, AgentMode,
    AgentRuntimeKind,
};
use super::file_agents::{load_agents_from_dir_with_diagnostics, FileAgent};

/// Declarative agent source representation for future TOML/MD agents.
///
/// All fields are `Option` to preserve explicitness during overlay merges.
/// An explicit `Some(false)` on `hidden` should override a base `Some(true)`.
#[derive(Debug, Clone, Default)]
pub struct AgentSpec {
    /// Optional built-in or previously resolved agent to inherit from.
    pub extends: Option<String>,
    pub name: Option<String>,
    pub role: Option<String>,
    pub description: Option<String>,
    pub mode: Option<AgentMode>,
    pub model: Option<String>,
    pub fallback_model: Option<String>,
    pub variant: Option<String>,
    pub temperature: Option<f64>,
    pub top_p: Option<f64>,
    pub prompt: Option<String>,
    pub prompt_file: Option<String>,
    pub color: Option<String>,
    pub steps: Option<u32>,
    pub hidden: Option<bool>,
    pub selectable: Option<bool>,
    pub subagent: Option<bool>,
    pub default: Option<bool>,
    pub disable: Option<bool>,
    pub thinking_budget: Option<usize>,
    pub reasoning_effort: Option<String>,
    pub runtime_kind: Option<AgentRuntimeKind>,
    pub permission: Option<HashMap<String, String>>,
    pub options: BTreeMap<String, toml::Value>,
}

impl AgentSpec {
    /// Create an AgentSpec from an AgentConfig, preserving which fields were
    /// explicitly set (all `Option` fields come through as-is).
    pub fn from_agent_config(name: &str, cfg: &AgentConfig) -> Result<Self, AgentError> {
        let mode = cfg.mode.as_deref().map(parse_mode).transpose()?;

        let permission = cfg.permission.as_ref().map(|m| {
            m.iter()
                .map(|(k, v)| {
                    let value = match v {
                        crate::config::schema::PermissionRule::Action(s) => s.clone(),
                        crate::config::schema::PermissionRule::Object(obj) => obj
                            .get("default")
                            .or_else(|| obj.get("action"))
                            .cloned()
                            .unwrap_or_else(|| "ask".to_string()),
                    };
                    (k.clone(), value)
                })
                .collect()
        });

        let runtime_kind = cfg
            .runtime_kind
            .as_deref()
            .map(|s| s.parse::<AgentRuntimeKind>())
            .transpose()
            .map_err(AgentError::Invalid)?;

        Ok(AgentSpec {
            extends: None,
            name: Some(cfg.name.clone().unwrap_or_else(|| name.to_string())),
            role: cfg.role.clone(),
            description: cfg.description.clone(),
            mode,
            model: cfg.model.clone(),
            fallback_model: cfg.fallback_model.clone(),
            variant: cfg.variant.clone(),
            temperature: cfg.temperature,
            top_p: cfg.top_p,
            prompt: cfg.prompt.clone(),
            prompt_file: cfg.prompt_file.clone(),
            color: cfg.color.clone(),
            steps: cfg.steps,
            hidden: cfg.hidden,
            selectable: cfg.selectable,
            subagent: cfg.subagent,
            default: cfg.default,
            disable: cfg.disable,
            thinking_budget: None,
            reasoning_effort: None,
            runtime_kind,
            permission,
            options: BTreeMap::new(),
        })
    }

    /// Create an AgentSpec from a concrete Agent, wrapping all fields in Some.
    /// Used to capture the base agent's state before merging overlays.
    pub fn from_agent(agent: &Agent) -> Self {
        AgentSpec {
            extends: None,
            name: Some(agent.name.clone()),
            role: agent.role.clone(),
            description: Some(agent.description.clone()),
            mode: Some(agent.mode.clone()),
            model: agent.model.clone(),
            fallback_model: agent.fallback_model.clone(),
            variant: agent.variant.clone(),
            temperature: agent.temperature,
            top_p: agent.top_p,
            prompt: None,
            prompt_file: None,
            color: agent.color.clone(),
            steps: agent.steps.map(|s| s as u32),
            hidden: Some(agent.hidden),
            selectable: Some(agent.selectable),
            subagent: Some(agent.subagent),
            default: Some(agent.default),
            disable: None,
            thinking_budget: agent.thinking_budget,
            reasoning_effort: agent.reasoning_effort.clone(),
            runtime_kind: agent.runtime_kind.clone(),
            permission: Some(agent.permissions.clone()),
            options: BTreeMap::new(),
        }
    }

    /// Deterministic overlay merge: overlay fields take precedence only when
    /// explicitly set (Some). Scalar fields replace only when the overlay
    /// has them. `replace=true` discards the base entirely.
    pub fn merge_overlay(&self, overlay: &AgentSpec, replace: bool) -> AgentSpec {
        if replace {
            return overlay.clone();
        }
        let overlay_declares_axis = overlay.selectable.is_some() || overlay.subagent.is_some();

        AgentSpec {
            extends: overlay.extends.clone().or_else(|| self.extends.clone()),
            name: overlay.name.clone().or_else(|| self.name.clone()),
            role: overlay.role.clone().or_else(|| self.role.clone()),
            description: overlay
                .description
                .clone()
                .or_else(|| self.description.clone()),
            mode: overlay.mode.clone().or_else(|| self.mode.clone()),
            model: overlay.model.clone().or_else(|| self.model.clone()),
            fallback_model: overlay
                .fallback_model
                .clone()
                .or_else(|| self.fallback_model.clone()),
            variant: overlay.variant.clone().or_else(|| self.variant.clone()),
            temperature: overlay.temperature.or(self.temperature),
            top_p: overlay.top_p.or(self.top_p),
            prompt: overlay.prompt.clone().or_else(|| self.prompt.clone()),
            prompt_file: overlay
                .prompt_file
                .clone()
                .or_else(|| self.prompt_file.clone()),
            color: overlay.color.clone().or_else(|| self.color.clone()),
            steps: overlay.steps.or(self.steps),
            hidden: overlay.hidden.or(self.hidden),
            selectable: overlay.selectable.or_else(|| {
                if overlay.mode.is_some() && !overlay_declares_axis {
                    None
                } else {
                    self.selectable
                }
            }),
            subagent: overlay.subagent.or_else(|| {
                if overlay.mode.is_some() && !overlay_declares_axis {
                    None
                } else {
                    self.subagent
                }
            }),
            default: overlay.default.or(self.default),
            disable: overlay.disable.or(self.disable),
            thinking_budget: overlay.thinking_budget.or(self.thinking_budget),
            reasoning_effort: overlay
                .reasoning_effort
                .clone()
                .or_else(|| self.reasoning_effort.clone()),
            runtime_kind: overlay
                .runtime_kind
                .clone()
                .or_else(|| self.runtime_kind.clone()),
            permission: overlay
                .permission
                .clone()
                .or_else(|| self.permission.clone()),
            options: {
                // Key-wise merge: overlay entries win per key, but base
                // keys absent from the overlay are preserved.
                let mut merged = self.options.clone();
                for (key, value) in &overlay.options {
                    merged.insert(key.clone(), value.clone());
                }
                merged
            },
        }
    }

    /// Resolve this spec against a base Agent to produce a concrete Agent.
    /// Each field uses the spec value if set, otherwise the base value.
    pub fn resolve(&self, base: &Agent) -> Result<Agent, AgentError> {
        let name = self.name.clone().unwrap_or_else(|| base.name.clone());
        let mode_was_declared = self.mode.is_some();
        let mode = self.mode.clone().unwrap_or_else(|| base.mode.clone());
        let projected_axes = mode.projected_axes();
        let selectable = self.selectable.unwrap_or(if mode_was_declared {
            projected_axes.0
        } else {
            base.selectable
        });
        let subagent = self.subagent.unwrap_or(if mode_was_declared {
            projected_axes.1
        } else {
            base.subagent
        });
        let default = self.default.unwrap_or(base.default);

        Ok(Agent {
            git_read_only: false,
            capability: base.capability,
            name: name.clone(),
            role: self.role.clone().or_else(|| base.role.clone()),
            description: self
                .description
                .clone()
                .unwrap_or_else(|| base.description.clone()),
            mode,
            mode_name: None,
            model: self.model.clone().or_else(|| base.model.clone()),
            fallback_model: self
                .fallback_model
                .clone()
                .or_else(|| base.fallback_model.clone()),
            variant: self.variant.clone().or_else(|| base.variant.clone()),
            temperature: self.temperature.or(base.temperature),
            top_p: self.top_p.or(base.top_p),
            color: self.color.clone().or_else(|| base.color.clone()),
            steps: self.steps.map(|s| s as usize).or(base.steps),
            system_prompt: self.prompt.clone().or_else(|| base.system_prompt.clone()),
            permissions: self
                .permission
                .clone()
                .unwrap_or_else(|| base.permissions.clone()),
            hidden: self.hidden.unwrap_or(base.hidden),
            selectable,
            subagent,
            default,
            thinking_budget: self.thinking_budget.or(base.thinking_budget),
            reasoning_effort: self
                .reasoning_effort
                .clone()
                .or_else(|| base.reasoning_effort.clone()),
            runtime_kind: self
                .runtime_kind
                .clone()
                .or_else(|| base.runtime_kind.clone()),
        })
    }
}

/// A roster axis whose winning declaration is recorded in the source stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentAxis {
    Selectable,
    Subagent,
    Default,
}

impl AgentAxis {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Selectable => "selectable",
            Self::Subagent => "subagent",
            Self::Default => "default",
        }
    }
}

/// Tracks where a resolved agent came from and which roster axes it declares.
#[derive(Debug, Clone)]
pub struct AgentSource {
    pub kind: AgentSourceKind,
    pub path: Option<PathBuf>,
    pub name: String,
    /// Axes explicitly declared by this layer (or projected from its legacy mode).
    pub axes: Vec<AgentAxis>,
}

fn file_agent_axis_declarations(spec: &AgentSpec, is_new: bool) -> Vec<AgentAxis> {
    if is_new {
        return vec![
            AgentAxis::Selectable,
            AgentAxis::Subagent,
            AgentAxis::Default,
        ];
    }
    let has_explicit_roster_axis = spec.selectable.is_some() || spec.subagent.is_some();
    let mode_projects_axes = spec.mode.is_some() && !has_explicit_roster_axis;
    let mut axes = Vec::new();
    if spec.selectable.is_some() || mode_projects_axes {
        axes.push(AgentAxis::Selectable);
    }
    if spec.subagent.is_some() || mode_projects_axes {
        axes.push(AgentAxis::Subagent);
    }
    if spec.default.is_some() {
        axes.push(AgentAxis::Default);
    }
    axes
}

fn config_agent_axis_declarations(config: &AgentConfig, is_new: bool) -> Vec<AgentAxis> {
    if is_new {
        return vec![
            AgentAxis::Selectable,
            AgentAxis::Subagent,
            AgentAxis::Default,
        ];
    }
    let has_explicit_roster_axis = config.selectable.is_some() || config.subagent.is_some();
    let mode_projects_axes = config.mode.is_some() && !has_explicit_roster_axis;
    let mut axes = Vec::new();
    if config.selectable.is_some() || mode_projects_axes {
        axes.push(AgentAxis::Selectable);
    }
    if config.subagent.is_some() || mode_projects_axes {
        axes.push(AgentAxis::Subagent);
    }
    if config.default.is_some() {
        axes.push(AgentAxis::Default);
    }
    axes
}

fn append_file_diagnostics(
    target: &mut Vec<AgentDiagnostic>,
    file_agent: &FileAgent,
    source: &AgentSourceKind,
) -> bool {
    let mut rejected = false;
    for diagnostic in &file_agent.diagnostics {
        rejected |= diagnostic.severity == AgentDiagnosticSeverity::Error;
        let mut diagnostic = diagnostic.clone();
        diagnostic.source = Some(source.clone());
        diagnostic.message = format!("{} (file {})", diagnostic.message, file_agent.source);
        target.push(diagnostic);
    }
    rejected
}

fn append_file_load_diagnostics(
    resolved: &mut BTreeMap<String, ResolvedAgent>,
    file_agents: Vec<FileAgent>,
    mut load_diagnostics: Vec<AgentDiagnostic>,
    source: AgentSourceKind,
    diagnostics: &mut Vec<AgentDiagnostic>,
) {
    diagnostics.append(&mut load_diagnostics);
    let layer = match &source {
        AgentSourceKind::GlobalFile => "global",
        AgentSourceKind::ProjectFile => "project",
        AgentSourceKind::WorkspaceFile => "workspace",
        _ => "agent",
    };

    for file_agent in file_agents {
        let name = file_agent.agent.name.clone();
        if append_file_diagnostics(diagnostics, &file_agent, &source) {
            continue;
        }
        let replace = file_agent.overlay.replace.unwrap_or(false);
        let disable = file_agent.overlay.disable;
        if disable == Some(true) {
            if let Some(existing) = resolved.get_mut(&name) {
                existing.disabled = true;
            }
            diagnostics.push(
                AgentDiagnostic::new(
                    AgentDiagnosticSeverity::Info,
                    name.clone(),
                    format!("agent '{name}' disabled by {layer} file overlay"),
                )
                .with_source(source.clone()),
            );
            continue;
        }

        let inherited = match file_agent.spec.extends.as_deref() {
            Some(base_name) if base_name == name => Err(AgentError::Invalid(format!(
                "agent '{name}' cannot extend itself"
            ))),
            Some(base_name) => resolved
                .get(base_name)
                .cloned()
                .ok_or_else(|| {
                    AgentError::Invalid(format!(
                        "agent '{name}' extends missing base '{base_name}'"
                    ))
                })
                .map(Some),
            None => Ok(None),
        };
        let inherited = match inherited {
            Ok(inherited) => inherited,
            Err(error) => {
                diagnostics.push(
                    AgentDiagnostic::new(
                        AgentDiagnosticSeverity::Error,
                        name.clone(),
                        format!("agent file '{}' rejected: {error}", file_agent.source),
                    )
                    .with_source(source.clone())
                    .with_field("extends"),
                );
                continue;
            }
        };

        let existing = resolved.get(&name);
        let base_agent = inherited
            .as_ref()
            .map(|base| &base.agent)
            .or_else(|| existing.map(|base| &base.agent));
        let candidate = match base_agent {
            Some(base) => AgentSpec::from_agent(base)
                .merge_overlay(&file_agent.spec, replace)
                .resolve(base),
            None => Ok(file_agent.agent.clone()),
        };
        let candidate = match candidate {
            Ok(candidate) => candidate,
            Err(error) => {
                diagnostics.push(
                    AgentDiagnostic::new(
                        AgentDiagnosticSeverity::Error,
                        name.clone(),
                        format!("agent file '{}' rejected: {error}", file_agent.source),
                    )
                    .with_source(source.clone()),
                );
                continue;
            }
        };

        let (selectable, _, is_default) = candidate.resolved_axes();
        let invalid_default = file_agent.spec.default == Some(true) && !selectable;
        let duplicate_default = is_default
            && resolved
                .iter()
                .any(|(other_name, other)| other_name != &name && other.agent.resolved_axes().2);
        if invalid_default || duplicate_default {
            let message = if invalid_default {
                "default = true requires selectable = true"
            } else {
                "another agent already declares default = true"
            };
            diagnostics.push(
                AgentDiagnostic::new(
                    AgentDiagnosticSeverity::Error,
                    name.clone(),
                    format!("agent file '{}' rejected: {message}", file_agent.source),
                )
                .with_source(source.clone())
                .with_field("default"),
            );
            continue;
        }

        let mut inherited_axis_sources = inherited
            .as_ref()
            .map(|base| {
                base.sources
                    .iter()
                    .filter(|entry| !entry.axes.is_empty())
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let source_entry = AgentSource {
            kind: source.clone(),
            path: Some(PathBuf::from(file_agent.source.clone())),
            name: name.clone(),
            axes: file_agent_axis_declarations(&file_agent.spec, base_agent.is_none()),
        };

        if let Some(existing) = resolved.get_mut(&name) {
            let action = if replace { "replaces" } else { "merged into" };
            let severity = if replace {
                AgentDiagnosticSeverity::Warning
            } else {
                AgentDiagnosticSeverity::Info
            };
            diagnostics.push(
                AgentDiagnostic::new(
                    severity,
                    name.clone(),
                    format!("{layer} file overlay {action} existing agent {name}"),
                )
                .with_source(source.clone()),
            );
            existing.agent = candidate;
            if file_agent.overlay.disable == Some(false) {
                existing.disabled = false;
            }
            existing.sources.append(&mut inherited_axis_sources);
            existing.sources.push(source_entry);
        } else {
            inherited_axis_sources.push(source_entry);
            resolved.insert(
                name.clone(),
                ResolvedAgent {
                    agent: candidate,
                    disabled: false,
                    sources: inherited_axis_sources,
                    diagnostics: Vec::new(),
                },
            );
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentSourceKind {
    Builtin,
    GlobalFile,
    ProjectFile,
    WorkspaceFile,
    ConfigAgent,
    ConfigMode,
    Session,
    PluginFile,
}

/// Issues found during resolution.
#[derive(Debug, Clone)]
pub struct AgentDiagnostic {
    pub severity: AgentDiagnosticSeverity,
    pub agent_name: String,
    pub message: String,
    pub source: Option<AgentSourceKind>,
    pub field: Option<String>,
    pub suggestion: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentDiagnosticSeverity {
    Info,
    Warning,
    Error,
}

impl AgentDiagnostic {
    pub fn new(
        severity: AgentDiagnosticSeverity,
        agent_name: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            severity,
            agent_name: agent_name.into(),
            message: message.into(),
            source: None,
            field: None,
            suggestion: None,
        }
    }

    pub fn with_source(mut self, source: AgentSourceKind) -> Self {
        self.source = Some(source);
        self
    }

    pub fn with_field(mut self, field: impl Into<String>) -> Self {
        self.field = Some(field.into());
        self
    }

    pub fn with_suggestion(mut self, suggestion: impl Into<String>) -> Self {
        self.suggestion = Some(suggestion.into());
        self
    }
}

/// An agent with provenance tracking.
#[derive(Debug, Clone)]
pub struct ResolvedAgent {
    pub agent: Agent,
    /// Whether an overlay disables this definition while retaining it for management.
    pub disabled: bool,
    pub sources: Vec<AgentSource>,
    pub diagnostics: Vec<AgentDiagnostic>,
}

impl ResolvedAgent {
    /// Compute a stable, semantic content digest for the effective
    /// agent. The digest is computed over normalized effective fields
    /// only and must not include absolute paths or wall-clock time.
    pub fn content_digest(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(self.agent.name.as_bytes());
        hasher.update(b"\n");
        hasher.update(self.agent.description.as_bytes());
        hasher.update(b"\n");
        hasher.update(self.agent.role.as_deref().unwrap_or("").as_bytes());
        hasher.update(b"\n");
        hasher.update(format!("{:?}\n", self.agent.mode).as_bytes());
        hasher.update(self.agent.model.as_deref().unwrap_or("").as_bytes());
        hasher.update(b"\n");
        hasher.update(
            self.agent
                .fallback_model
                .as_deref()
                .unwrap_or("")
                .as_bytes(),
        );
        hasher.update(b"\n");
        hasher.update(self.agent.variant.as_deref().unwrap_or("").as_bytes());
        hasher.update(b"\n");
        if let Some(t) = self.agent.temperature {
            hasher.update(format!("temperature:{t}\n").as_bytes());
        }
        if let Some(t) = self.agent.top_p {
            hasher.update(format!("top_p:{t}\n").as_bytes());
        }
        hasher.update(self.agent.color.as_deref().unwrap_or("").as_bytes());
        hasher.update(b"\n");
        if let Some(s) = self.agent.steps {
            hasher.update(format!("steps:{s}\n").as_bytes());
        }
        if let Some(b) = self.agent.thinking_budget {
            hasher.update(format!("thinking_budget:{b}\n").as_bytes());
        }
        hasher.update(
            self.agent
                .reasoning_effort
                .as_deref()
                .unwrap_or("")
                .as_bytes(),
        );
        hasher.update(b"\n");
        if let Some(rk) = &self.agent.runtime_kind {
            hasher.update(format!("runtime_kind:{rk}\n").as_bytes());
        }
        hasher.update(format!("hidden:{}\n", self.agent.hidden).as_bytes());
        if let Some(p) = &self.agent.system_prompt {
            hasher.update(p.as_bytes());
        }
        hasher.update(b"\nperms:\n");
        // Sort permission keys for stability.
        let mut perms: Vec<_> = self.agent.permissions.iter().collect();
        perms.sort_by(|a, b| a.0.cmp(b.0));
        for (k, v) in perms {
            hasher.update(k.as_bytes());
            hasher.update(b"=");
            hasher.update(v.as_bytes());
            hasher.update(b"\n");
        }
        hex::encode(hasher.finalize())
    }
}

fn append_default_agent_diagnostic(
    resolved: &BTreeMap<String, ResolvedAgent>,
    diagnostics: &mut Vec<AgentDiagnostic>,
) {
    let defaults: Vec<&str> = resolved
        .iter()
        .filter_map(|(name, agent)| agent.agent.resolved_axes().2.then_some(name.as_str()))
        .collect();
    if defaults.len() > 1 {
        let winner = defaults[0];
        diagnostics.push(AgentDiagnostic::new(
            AgentDiagnosticSeverity::Warning,
            winner,
            format!(
                "multiple agents declare default = true: {}; selecting '{winner}' by name order",
                defaults.join(", ")
            ),
        ));
    }
}

/// Central registry that resolves and indexes agents with source provenance.
#[derive(Debug)]
pub struct AgentRegistry {
    resolved: BTreeMap<String, ResolvedAgent>,
    diagnostics: Vec<AgentDiagnostic>,
}

impl AgentRegistry {
    /// Load agents by replicating the exact resolution logic from `resolve_agents()`,
    /// but tracking source provenance and emitting diagnostics.
    ///
    /// **Deprecated**: this constructor reads `PWD` from the process
    /// environment. Daemon/runtime code must call
    /// [`AgentRegistry::load_for_context`] with an explicit
    /// [`AssetContext`]. This method is preserved for CLI bootstrap,
    /// tests, and embedding constructors that do not have a closed
    /// identity interface. New production code MUST NOT call it.
    #[deprecated(
        since = "0.0.0",
        note = "reads PWD; use AgentRegistry::load_for_context with an explicit AssetContext"
    )]
    pub fn load(config: &Config) -> Result<Self, AgentError> {
        let project_root = std::env::var("PWD")
            .ok()
            .filter(|p| !p.is_empty())
            .map(PathBuf::from);
        Self::load_with_project_root(config, project_root.as_deref())
    }

    /// Resolve agents against the project's primary checkout and active workspace.
    pub fn load_for_context(config: &Config, ctx: &AssetContext) -> Result<Self, AgentError> {
        let global_agents_dir = dirs::config_dir().map(|dir| dir.join("codegg").join("agents"));
        Self::load_for_context_with_agent_dirs(config, ctx, global_agents_dir.as_deref())
    }

    fn load_for_context_with_agent_dirs(
        config: &Config,
        ctx: &AssetContext,
        global_agents_dir: Option<&Path>,
    ) -> Result<Self, AgentError> {
        Self::load_with_roots(
            config,
            global_agents_dir,
            ctx.project_root(),
            Some(ctx.workspace_root()),
        )
    }

    /// Internal constructor that takes the project root explicitly.
    /// Pass `None` to skip project-file discovery entirely.
    fn load_with_project_root(
        config: &Config,
        project_root: Option<&Path>,
    ) -> Result<Self, AgentError> {
        let global_agents_dir = dirs::config_dir().map(|dir| dir.join("codegg").join("agents"));
        Self::load_with_agent_dirs(config, global_agents_dir.as_deref(), project_root)
    }

    fn load_with_agent_dirs(
        config: &Config,
        global_agents_dir: Option<&Path>,
        project_root: Option<&Path>,
    ) -> Result<Self, AgentError> {
        Self::load_with_roots(config, global_agents_dir, project_root, None)
    }

    fn load_with_roots(
        config: &Config,
        global_agents_dir: Option<&Path>,
        project_root: Option<&Path>,
        workspace_root: Option<&Path>,
    ) -> Result<Self, AgentError> {
        let mut resolved: BTreeMap<String, ResolvedAgent> = BTreeMap::new();
        let mut diagnostics: Vec<AgentDiagnostic> = Vec::new();

        // Layer 1: Compiled generated built-ins
        for agent in builtin_agents() {
            let name = agent.name.clone();
            let ra = ResolvedAgent {
                agent,
                disabled: false,
                sources: vec![AgentSource {
                    kind: AgentSourceKind::Builtin,
                    path: None,
                    name: name.clone(),
                    axes: vec![
                        AgentAxis::Selectable,
                        AgentAxis::Subagent,
                        AgentAxis::Default,
                    ],
                }],
                diagnostics: Vec::new(),
            };
            resolved.insert(name, ra);
        }

        // Layer 2: Global user agent files (~/.config/codegg/agents/*.toml)
        // Overlay merge by default; replace=true replaces the entire definition.
        if let Some(agents_dir) = global_agents_dir {
            if let Ok(loaded) =
                load_agents_from_dir_with_diagnostics(agents_dir, AgentSourceKind::GlobalFile)
            {
                append_file_load_diagnostics(
                    &mut resolved,
                    loaded.agents,
                    loaded.diagnostics,
                    AgentSourceKind::GlobalFile,
                    &mut diagnostics,
                );
            }
        }

        // Layer 3a: project files live in the catalog project's primary checkout.
        if let Some(project_root) = project_root {
            let project_agents_dir = project_root.join(".codegg").join("agents");
            if let Ok(loaded) = load_agents_from_dir_with_diagnostics(
                &project_agents_dir,
                AgentSourceKind::ProjectFile,
            ) {
                append_file_load_diagnostics(
                    &mut resolved,
                    loaded.agents,
                    loaded.diagnostics,
                    AgentSourceKind::ProjectFile,
                    &mut diagnostics,
                );
            }
        }

        // Layer 3b: the active workspace overrides the project-level definition.
        if let Some(workspace_root) = workspace_root {
            let workspace_agents_dir = workspace_root.join(".codegg").join("agents");
            if let Ok(loaded) = load_agents_from_dir_with_diagnostics(
                &workspace_agents_dir,
                AgentSourceKind::WorkspaceFile,
            ) {
                append_file_load_diagnostics(
                    &mut resolved,
                    loaded.agents,
                    loaded.diagnostics,
                    AgentSourceKind::WorkspaceFile,
                    &mut diagnostics,
                );
            }
        }

        // Layer 4: Config `agent` overrides. Disabled definitions remain in the management view.
        if let Some(agent_map) = &config.agent {
            for (key, agent_cfg) in agent_map {
                if agent_cfg.disable == Some(true) {
                    if let Some(existing) = resolved.get_mut(key) {
                        existing.disabled = true;
                    }
                    diagnostics.push(
                        AgentDiagnostic::new(
                            AgentDiagnosticSeverity::Info,
                            key,
                            format!("agent '{key}' is disabled in config, skipping override"),
                        )
                        .with_source(AgentSourceKind::ConfigAgent),
                    );
                    continue;
                }

                if let Some(existing) = resolved.get_mut(key) {
                    let merged = merge_agent_config(&existing.agent, agent_cfg)?;
                    let mode_diagnostic = if let Some(ref mode_str) = agent_cfg.mode {
                        match parse_mode(mode_str) {
                            Err(_) => Some(
                                AgentDiagnostic::new(
                                    AgentDiagnosticSeverity::Error,
                                    key,
                                    format!("invalid mode: {mode_str}"),
                                )
                                .with_source(AgentSourceKind::ConfigAgent)
                                .with_field("mode")
                                .with_suggestion("use one of: primary, subagent, all"),
                            ),
                            Ok(_) => None,
                        }
                    } else {
                        None
                    };
                    // Validate runtime_kind from config
                    let runtime_kind_diag = agent_cfg.runtime_kind.as_ref().and_then(|rk| {
                        if rk.parse::<AgentRuntimeKind>().is_err() {
                            Some(
                                AgentDiagnostic::new(
                                    AgentDiagnosticSeverity::Error,
                                    key,
                                    format!("invalid runtime_kind: {rk}"),
                                )
                                .with_source(AgentSourceKind::ConfigAgent)
                                .with_field("runtime_kind")
                                .with_suggestion(
                                    "use one of: standard, security_review, research, compaction, title, summary",
                                ),
                            )
                        } else {
                            None
                        }
                    });
                    // Validate permission actions from config
                    let perm_diags: Vec<AgentDiagnostic> = agent_cfg
                        .permission
                        .as_ref()
                        .map(|perms| {
                            perms
                                .iter()
                                .filter_map(|(tool, rule)| {
                                    let action = match rule {
                                        crate::config::schema::PermissionRule::Action(s) => {
                                            s.as_str()
                                        }
                                        crate::config::schema::PermissionRule::Object(obj) => {
                                            obj.get("default")
                                                .or_else(|| obj.get("action"))
                                                .map(|s| s.as_str())
                                                .unwrap_or("ask")
                                        }
                                    };
                                    if !matches!(action, "allow" | "deny" | "ask") {
                                        Some(
                                            AgentDiagnostic::new(
                                                AgentDiagnosticSeverity::Error,
                                                key,
                                                format!(
                                                    "invalid permission action '{action}' for tool '{tool}'"
                                                ),
                                            )
                                            .with_source(AgentSourceKind::ConfigAgent)
                                            .with_field("permission")
                                            .with_suggestion("use one of: allow, deny, ask"),
                                        )
                                    } else {
                                        None
                                    }
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    existing.agent = merged;
                    if agent_cfg.disable == Some(false) {
                        existing.disabled = false;
                    }
                    existing.sources.push(AgentSource {
                        kind: AgentSourceKind::ConfigAgent,
                        path: None,
                        name: key.clone(),
                        axes: config_agent_axis_declarations(agent_cfg, false),
                    });
                    if let Some(diag) = mode_diagnostic {
                        existing.diagnostics.push(diag.clone());
                        diagnostics.push(diag);
                    }
                    if let Some(diag) = runtime_kind_diag {
                        existing.diagnostics.push(diag.clone());
                        diagnostics.push(diag);
                    }
                    for diag in perm_diags {
                        existing.diagnostics.push(diag.clone());
                        diagnostics.push(diag);
                    }
                } else {
                    match agent_from_config(key, agent_cfg) {
                        Ok(agent) => {
                            let agent_name = agent.name.clone();
                            let mode_diagnostic = if let Some(ref mode_str) = agent_cfg.mode {
                                match parse_mode(mode_str) {
                                    Err(_) => Some(
                                        AgentDiagnostic::new(
                                            AgentDiagnosticSeverity::Error,
                                            agent_name.clone(),
                                            format!("invalid mode: {mode_str}"),
                                        )
                                        .with_source(AgentSourceKind::ConfigAgent)
                                        .with_field("mode")
                                        .with_suggestion("use one of: primary, subagent, all"),
                                    ),
                                    Ok(_) => None,
                                }
                            } else {
                                None
                            };
                            // Validate runtime_kind from config
                            let runtime_kind_diag = agent_cfg.runtime_kind.as_ref().and_then(|rk| {
                                if rk.parse::<AgentRuntimeKind>().is_err() {
                                    Some(
                                        AgentDiagnostic::new(
                                            AgentDiagnosticSeverity::Error,
                                            agent_name.clone(),
                                            format!("invalid runtime_kind: {rk}"),
                                        )
                                        .with_source(AgentSourceKind::ConfigAgent)
                                        .with_field("runtime_kind")
                                        .with_suggestion(
                                            "use one of: standard, security_review, research, compaction, title, summary",
                                        ),
                                    )
                                } else {
                                    None
                                }
                            });
                            // Validate permission actions from config
                            let perm_diags: Vec<AgentDiagnostic> = agent_cfg
                                .permission
                                .as_ref()
                                .map(|perms| {
                                    perms
                                        .iter()
                                        .filter_map(|(tool, rule)| {
                                            let action = match rule {
                                                crate::config::schema::PermissionRule::Action(s) => {
                                                    s.as_str()
                                                }
                                                crate::config::schema::PermissionRule::Object(obj) => {
                                                    obj.get("default")
                                                        .or_else(|| obj.get("action"))
                                                        .map(|s| s.as_str())
                                                        .unwrap_or("ask")
                                                }
                                            };
                                            if !matches!(action, "allow" | "deny" | "ask") {
                                                Some(
                                                    AgentDiagnostic::new(
                                                        AgentDiagnosticSeverity::Error,
                                                        agent_name.clone(),
                                                        format!(
                                                            "invalid permission action '{action}' for tool '{tool}'"
                                                        ),
                                                    )
                                                    .with_source(AgentSourceKind::ConfigAgent)
                                                    .with_field("permission")
                                                    .with_suggestion("use one of: allow, deny, ask"),
                                                )
                                            } else {
                                                None
                                            }
                                        })
                                        .collect()
                                })
                                .unwrap_or_default();
                            let mut agent_diags = Vec::new();
                            if let Some(diag) = mode_diagnostic {
                                agent_diags.push(diag.clone());
                                diagnostics.push(diag);
                            }
                            if let Some(diag) = runtime_kind_diag {
                                agent_diags.push(diag.clone());
                                diagnostics.push(diag);
                            }
                            for diag in perm_diags {
                                agent_diags.push(diag.clone());
                                diagnostics.push(diag);
                            }
                            resolved.insert(
                                agent_name.clone(),
                                ResolvedAgent {
                                    agent,
                                    disabled: false,
                                    sources: vec![AgentSource {
                                        kind: AgentSourceKind::ConfigAgent,
                                        path: None,
                                        name: agent_name,
                                        axes: config_agent_axis_declarations(agent_cfg, true),
                                    }],
                                    diagnostics: agent_diags,
                                },
                            );
                        }
                        Err(e) => {
                            diagnostics.push(AgentDiagnostic {
                                severity: AgentDiagnosticSeverity::Error,
                                agent_name: key.clone(),
                                message: format!("failed to create agent: {e}"),
                                source: Some(AgentSourceKind::ConfigAgent),
                                field: None,
                                suggestion: None,
                            });
                        }
                    }
                }
            }
        }

        // Layer 5: Config `mode` compatibility overrides (supports inherit)
        if let Some(mode_map) = &config.mode {
            for (key, mode_cfg) in mode_map {
                if mode_cfg.inherit.unwrap_or(false) {
                    if let Some(existing) = resolved.get_mut(key) {
                        let base_ruleset = existing.agent.permission_ruleset();
                        let _mode_ruleset =
                            crate::permission::modes::mode_ruleset(mode_cfg, Some(&base_ruleset));
                        existing.agent = existing
                            .agent
                            .clone()
                            .with_config_mode(mode_cfg, Some(&base_ruleset));
                        existing.sources.push(AgentSource {
                            kind: AgentSourceKind::ConfigMode,
                            path: None,
                            name: key.clone(),
                            axes: Vec::new(),
                        });
                    } else {
                        // inherit=true but agent doesn't exist yet: create it
                        let mut agent = Agent {
                            git_read_only: false,
                            capability: crate::agent::AgentCapability::Full,
                            name: key.clone(),
                            role: None,
                            description: mode_cfg.description.clone().unwrap_or_default(),
                            mode: AgentMode::Primary,
                            mode_name: Some(key.clone()),
                            model: None,
                            variant: None,
                            temperature: None,
                            top_p: None,
                            color: None,
                            steps: None,
                            system_prompt: Some(format!(
                                "[Mode: {}] {}",
                                key,
                                mode_cfg.description.as_deref().unwrap_or("")
                            )),
                            permissions: HashMap::new(),
                            hidden: false,
                            selectable: true,
                            subagent: false,
                            default: false,
                            thinking_budget: None,
                            fallback_model: None,
                            reasoning_effort: None,
                            runtime_kind: None,
                        };
                        agent = agent.with_config_mode(mode_cfg, None);
                        resolved.insert(
                            key.clone(),
                            ResolvedAgent {
                                agent,
                                disabled: false,
                                sources: vec![AgentSource {
                                    kind: AgentSourceKind::ConfigMode,
                                    path: None,
                                    name: key.clone(),
                                    axes: Vec::new(),
                                }],
                                diagnostics: Vec::new(),
                            },
                        );
                    }
                } else if let Some(existing) = resolved.get_mut(key) {
                    existing.agent = existing.agent.clone().with_config_mode(mode_cfg, None);
                    existing.sources.push(AgentSource {
                        kind: AgentSourceKind::ConfigMode,
                        path: None,
                        name: key.clone(),
                        axes: Vec::new(),
                    });
                } else {
                    let mut agent = Agent {
                        git_read_only: false,
                        capability: crate::agent::AgentCapability::Full,
                        name: key.clone(),
                        role: None,
                        description: mode_cfg.description.clone().unwrap_or_default(),
                        mode: AgentMode::Primary,
                        mode_name: Some(key.clone()),
                        model: None,
                        variant: None,
                        temperature: None,
                        top_p: None,
                        color: None,
                        steps: None,
                        system_prompt: Some(format!(
                            "[Mode: {}] {}",
                            key,
                            mode_cfg.description.as_deref().unwrap_or("")
                        )),
                        permissions: HashMap::new(),
                        hidden: false,
                        selectable: true,
                        subagent: false,
                        default: false,
                        thinking_budget: None,
                        fallback_model: None,
                        reasoning_effort: None,
                        runtime_kind: None,
                    };
                    agent = agent.with_config_mode(mode_cfg, None);
                    resolved.insert(
                        key.clone(),
                        ResolvedAgent {
                            agent,
                            disabled: false,
                            sources: vec![AgentSource {
                                kind: AgentSourceKind::ConfigMode,
                                path: None,
                                name: key.clone(),
                                axes: Vec::new(),
                            }],
                            diagnostics: Vec::new(),
                        },
                    );
                }
            }
        }

        append_default_agent_diagnostic(&resolved, &mut diagnostics);
        Ok(AgentRegistry {
            resolved,
            diagnostics,
        })
    }

    /// Get a resolved agent by name.
    pub fn get(&self, name: &str) -> Option<&ResolvedAgent> {
        self.resolved.get(name)
    }

    /// List every resolved definition for management, including hidden and disabled entries.
    pub fn list_managed(&self) -> Vec<&ResolvedAgent> {
        self.resolved.values().collect()
    }

    /// List enabled, non-hidden agents for presentation surfaces.
    pub fn list_visible(&self) -> Vec<&ResolvedAgent> {
        self.resolved
            .values()
            .filter(|ra| !ra.agent.hidden && !ra.disabled)
            .collect()
    }

    /// List enabled agents selectable as the session agent; hidden is presentation-only.
    pub fn list_selectable(&self) -> Vec<&ResolvedAgent> {
        self.resolved
            .values()
            .filter(|ra| !ra.disabled && ra.agent.resolved_axes().0)
            .collect()
    }

    /// List enabled agents the model may spawn through the `task` tool.
    pub fn list_spawnable(&self) -> Vec<&ResolvedAgent> {
        self.resolved
            .values()
            .filter(|ra| !ra.disabled && ra.agent.resolved_axes().1)
            .collect()
    }

    /// Resolve a session-agent choice, refusing disabled or non-selectable definitions.
    pub fn get_selectable(&self, name: &str) -> Option<&ResolvedAgent> {
        self.resolved
            .get(name)
            .filter(|ra| !ra.disabled && ra.agent.resolved_axes().0)
    }

    /// Return all diagnostics emitted during resolution.
    pub fn diagnostics(&self) -> &[AgentDiagnostic] {
        &self.diagnostics
    }

    /// Return the source stack for a named agent.
    pub fn source_stack(&self, name: &str) -> Option<&[AgentSource]> {
        self.resolved.get(name).map(|ra| ra.sources.as_slice())
    }

    /// Return the last source-stack entry that declared this roster axis.
    pub fn axis_source(&self, name: &str, axis: AgentAxis) -> Option<&AgentSource> {
        self.resolved
            .get(name)?
            .sources
            .iter()
            .rev()
            .find(|source| source.axes.contains(&axis))
    }

    /// Convert into a plain Vec<Agent> for backward compatibility.
    pub fn into_agents(self) -> Vec<Agent> {
        self.resolved.into_values().map(|ra| ra.agent).collect()
    }
}

#[cfg(test)]
#[allow(deprecated)]
mod tests {
    use super::*;
    use crate::config::schema::Config;

    fn write_agent_file(agents_dir: &std::path::Path, filename: &str, contents: &str) {
        std::fs::create_dir_all(agents_dir).unwrap();
        std::fs::write(agents_dir.join(filename), contents).unwrap();
    }

    fn write_project_agent(root: &std::path::Path, filename: &str, contents: &str) {
        write_agent_file(&root.join(".codegg/agents"), filename, contents);
    }

    fn assert_disabled_agent_is_management_only(registry: &AgentRegistry, name: &str) {
        assert!(registry
            .list_managed()
            .iter()
            .any(|agent| agent.agent.name == name && agent.disabled));
        assert!(!registry
            .list_selectable()
            .iter()
            .any(|agent| agent.agent.name == name));
        assert!(!registry
            .list_spawnable()
            .iter()
            .any(|agent| agent.agent.name == name));
        assert!(!registry
            .list_visible()
            .iter()
            .any(|agent| agent.agent.name == name));
        assert!(registry.get_selectable(name).is_none());
    }

    fn load_project_registry(root: &std::path::Path) -> AgentRegistry {
        AgentRegistry::load_with_agent_dirs(&Config::default(), None, Some(root)).unwrap()
    }

    #[test]
    fn test_registry_loads_builtins() {
        let config = Config::default();
        let registry = AgentRegistry::load(&config).unwrap();
        assert_eq!(registry.list_managed().len(), 10);
    }

    #[test]
    fn test_registry_returns_visible_agents() {
        let config = Config::default();
        let registry = AgentRegistry::load(&config).unwrap();
        let visible = registry.list_visible();
        assert_eq!(visible.len(), 6);
        assert!(visible.iter().all(|ra| !ra.agent.hidden));
    }

    #[test]
    fn test_registry_returns_primary_agents() {
        let config = Config::default();
        let registry = AgentRegistry::load(&config).unwrap();
        let primary = registry.list_selectable();
        assert!(primary.iter().all(|ra| ra.agent.resolved_axes().0));
        let names: Vec<&str> = primary.iter().map(|ra| ra.agent.name.as_str()).collect();
        assert!(names.contains(&"plan"));
        assert!(!names.contains(&"build"));
    }

    #[test]
    fn hidden_selectable_agent_remains_selectable_but_not_visible() {
        use crate::config::schema::AgentConfig;
        use std::collections::HashMap;

        let config = Config {
            agent: Some(HashMap::from([(
                "hidden-selectable".to_string(),
                AgentConfig {
                    name: Some("hidden-selectable".to_string()),
                    hidden: Some(true),
                    selectable: Some(true),
                    ..Default::default()
                },
            )])),
            ..Default::default()
        };
        let registry = AgentRegistry::load(&config).unwrap();

        assert!(registry
            .list_selectable()
            .iter()
            .any(|agent| agent.agent.name == "hidden-selectable"));
        assert!(!registry
            .list_visible()
            .iter()
            .any(|agent| agent.agent.name == "hidden-selectable"));
    }

    #[test]
    fn test_registry_returns_spawnable_agents() {
        let config = Config::default();
        let registry = AgentRegistry::load(&config).unwrap();
        let spawnable = registry.list_spawnable();
        assert!(spawnable.iter().all(|ra| ra.agent.resolved_axes().1));
        let names: Vec<&str> = spawnable.iter().map(|ra| ra.agent.name.as_str()).collect();
        assert!(names.contains(&"explore"));
        assert!(!names.contains(&"build"));
    }

    #[test]
    fn test_registry_source_stack_for_builtin() {
        let config = Config::default();
        let registry = AgentRegistry::load(&config).unwrap();
        let sources = registry.source_stack("build").unwrap();
        assert_eq!(sources.len(), 1);
        assert!(matches!(sources[0].kind, AgentSourceKind::Builtin));
    }

    #[test]
    fn test_registry_into_agents_equivalent() {
        let config = Config::default();
        let registry = AgentRegistry::load(&config).unwrap();
        let agents = registry.into_agents();
        assert_eq!(agents.len(), 10);
    }

    #[test]
    fn test_duplicate_default_diagnostic_names_agents_and_selects_sorted_winner() {
        let mut resolved = BTreeMap::new();
        for name in ["zeta", "alpha"] {
            resolved.insert(
                name.to_string(),
                ResolvedAgent {
                    agent: Agent {
                        name: name.to_string(),
                        default: true,
                        ..Agent::default()
                    },
                    disabled: false,
                    sources: Vec::new(),
                    diagnostics: Vec::new(),
                },
            );
        }
        let mut diagnostics = Vec::new();
        append_default_agent_diagnostic(&resolved, &mut diagnostics);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].agent_name, "alpha");
        assert!(diagnostics[0].message.contains("alpha, zeta"));
        assert!(diagnostics[0].message.contains("selecting 'alpha'"));
    }

    #[test]
    fn test_registry_diagnostics_empty_for_default() {
        let config = Config::default();
        let registry = AgentRegistry::load(&config).unwrap();
        assert!(registry.diagnostics().is_empty());
    }

    #[test]
    fn test_registry_get_agent() {
        let config = Config::default();
        let registry = AgentRegistry::load(&config).unwrap();
        let build = registry.get("build").unwrap();
        assert_eq!(build.agent.name, "build");
        assert!(matches!(build.sources[0].kind, AgentSourceKind::Builtin));
    }

    #[test]
    fn test_registry_config_agent_merge() {
        use crate::config::schema::AgentConfig;
        use std::collections::HashMap;

        let mut agent_map = HashMap::new();
        agent_map.insert(
            "build".to_string(),
            AgentConfig {
                description: Some("Custom builder".to_string()),
                ..Default::default()
            },
        );
        let config = Config {
            agent: Some(agent_map),
            ..Default::default()
        };
        let registry = AgentRegistry::load(&config).unwrap();
        let build = registry.get("build").unwrap();
        assert_eq!(build.agent.description, "Custom builder");
        assert_eq!(build.sources.len(), 2);
        assert!(matches!(build.sources[0].kind, AgentSourceKind::Builtin));
        assert!(matches!(
            build.sources[1].kind,
            AgentSourceKind::ConfigAgent
        ));
    }

    #[test]
    fn test_registry_config_agent_adds_new() {
        use crate::config::schema::AgentConfig;
        use std::collections::HashMap;

        let mut agent_map = HashMap::new();
        agent_map.insert(
            "reviewer".to_string(),
            AgentConfig {
                name: Some("Reviewer".to_string()),
                description: Some("Code reviewer".to_string()),
                mode: Some("primary".to_string()),
                ..Default::default()
            },
        );
        let config = Config {
            agent: Some(agent_map),
            ..Default::default()
        };
        let registry = AgentRegistry::load(&config).unwrap();
        let reviewer = registry.get("Reviewer").unwrap();
        assert_eq!(reviewer.agent.mode, AgentMode::Primary);
        assert!(matches!(
            reviewer.sources[0].kind,
            AgentSourceKind::ConfigAgent
        ));
    }

    #[test]
    fn test_registry_config_disable_retains_agent_but_excludes_it_from_rosters() {
        use crate::config::schema::AgentConfig;
        use std::collections::HashMap;

        let mut agent_map = HashMap::new();
        agent_map.insert(
            "build".to_string(),
            AgentConfig {
                disable: Some(true),
                ..Default::default()
            },
        );
        let config = Config {
            agent: Some(agent_map),
            ..Default::default()
        };
        let registry = AgentRegistry::load(&config).unwrap();
        let build = registry.get("build").unwrap();
        assert_eq!(build.agent.description, "Default session agent");
        assert_disabled_agent_is_management_only(&registry, "build");
        assert!(registry
            .diagnostics()
            .iter()
            .any(|d| d.agent_name == "build"
                && d.severity == AgentDiagnosticSeverity::Info
                && d.message.contains("disabled in config")));
    }

    #[test]
    fn project_file_disable_retains_builtin_for_management_only() {
        let tmp = tempfile::tempdir().unwrap();
        write_project_agent(
            tmp.path(),
            "build.toml",
            "name = \"build\"\ndisable = true\n",
        );

        let registry = load_project_registry(tmp.path());
        assert_eq!(
            registry.get("build").unwrap().agent.description,
            "Default session agent"
        );
        assert_disabled_agent_is_management_only(&registry, "build");
        assert!(registry.diagnostics().iter().any(|diagnostic| {
            diagnostic.agent_name == "build"
                && diagnostic.severity == AgentDiagnosticSeverity::Info
                && diagnostic.source == Some(AgentSourceKind::ProjectFile)
                && diagnostic
                    .message
                    .contains("disabled by project file overlay")
        }));
    }

    #[test]
    fn project_file_disable_for_unknown_name_diagnoses_without_adding_agent() {
        let tmp = tempfile::tempdir().unwrap();
        write_project_agent(
            tmp.path(),
            "unknown.toml",
            "name = \"unknown\"\ndisable = true\n",
        );

        let registry = load_project_registry(tmp.path());
        assert!(registry.get("unknown").is_none());
        assert!(!registry
            .list_managed()
            .iter()
            .any(|agent| agent.agent.name == "unknown"));
        assert!(registry.diagnostics().iter().any(|diagnostic| {
            diagnostic.agent_name == "unknown"
                && diagnostic.severity == AgentDiagnosticSeverity::Info
                && diagnostic.source == Some(AgentSourceKind::ProjectFile)
                && diagnostic
                    .message
                    .contains("disabled by project file overlay")
        }));
    }

    #[test]
    fn workspace_file_can_disable_a_custom_agent_from_the_global_layer() {
        let global = tempfile::tempdir().unwrap();
        let workspace = tempfile::tempdir().unwrap();
        let global_agents_dir = global.path().join("agents");
        write_agent_file(
            &global_agents_dir,
            "custom-agent.toml",
            "name = \"custom-agent\"\ndescription = \"Global custom agent\"\nselectable = true\nsubagent = true\n",
        );
        write_project_agent(
            workspace.path(),
            "custom-agent.toml",
            "name = \"custom-agent\"\ndisable = true\n",
        );

        let registry = AgentRegistry::load_with_roots(
            &Config::default(),
            Some(&global_agents_dir),
            None,
            Some(workspace.path()),
        )
        .unwrap();
        let custom = registry.get("custom-agent").unwrap();
        assert_eq!(custom.agent.description, "Global custom agent");
        assert!(custom
            .sources
            .iter()
            .any(|source| source.kind == AgentSourceKind::GlobalFile));
        assert_disabled_agent_is_management_only(&registry, "custom-agent");
        assert!(registry.diagnostics().iter().any(|diagnostic| {
            diagnostic.agent_name == "custom-agent"
                && diagnostic.source == Some(AgentSourceKind::WorkspaceFile)
                && diagnostic
                    .message
                    .contains("disabled by workspace file overlay")
        }));
    }

    #[test]
    fn global_project_and_workspace_files_resolve_in_precedence_order() {
        let global = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let workspace = tempfile::tempdir().unwrap();
        let global_agents_dir = global.path().join("agents");
        write_agent_file(
            &global_agents_dir,
            "layered-agent.toml",
            "name = \"layered-agent\"\ndescription = \"global layer\"\n",
        );
        write_project_agent(
            project.path(),
            "layered-agent.toml",
            "name = \"layered-agent\"\ndescription = \"project layer\"\n",
        );
        write_project_agent(
            workspace.path(),
            "layered-agent.toml",
            "name = \"layered-agent\"\ndescription = \"workspace layer\"\n",
        );

        let registry = AgentRegistry::load_with_roots(
            &Config::default(),
            Some(&global_agents_dir),
            Some(project.path()),
            Some(workspace.path()),
        )
        .unwrap();
        let layered = registry.get("layered-agent").unwrap();
        assert_eq!(layered.agent.description, "workspace layer");
        assert_eq!(
            layered
                .sources
                .iter()
                .map(|source| source.kind.clone())
                .collect::<Vec<_>>(),
            vec![
                AgentSourceKind::GlobalFile,
                AgentSourceKind::ProjectFile,
                AgentSourceKind::WorkspaceFile,
            ]
        );
    }

    #[test]
    fn test_registry_invalid_mode_emits_diagnostic() {
        use crate::config::schema::AgentConfig;
        use std::collections::HashMap;

        let mut agent_map = HashMap::new();
        agent_map.insert(
            "bad".to_string(),
            AgentConfig {
                mode: Some("invalid".to_string()),
                ..Default::default()
            },
        );
        let config = Config {
            agent: Some(agent_map),
            ..Default::default()
        };
        let registry = AgentRegistry::load(&config).unwrap();
        // Should still resolve (error diagnostic recorded)
        // The error message from parse_mode is "unknown agent mode: {s}"
        assert!(registry.diagnostics().iter().any(|d| d.agent_name == "bad"
            && d.severity == AgentDiagnosticSeverity::Error
            && d.message.contains("unknown agent mode")));
    }

    #[test]
    fn test_registry_mode_config_creates_agent() {
        use crate::config::schema::ModeConfig;
        use std::collections::HashMap;

        let mut mode_map = HashMap::new();
        mode_map.insert(
            "review".to_string(),
            ModeConfig {
                description: Some("Review mode".to_string()),
                default: Some("ask".to_string()),
                inherit: Some(true),
                tools: Some(HashMap::from([
                    ("read".to_string(), "allow".to_string()),
                    ("bash".to_string(), "deny".to_string()),
                ])),
            },
        );
        let config = Config {
            mode: Some(mode_map),
            ..Default::default()
        };
        let registry = AgentRegistry::load(&config).unwrap();
        let review = registry.get("review");
        assert!(review.is_some());
        let review = review.unwrap();
        assert!(matches!(
            review.sources[0].kind,
            AgentSourceKind::ConfigMode
        ));
    }

    #[test]
    fn test_registry_list_deterministic_order() {
        let config = Config::default();
        let registry = AgentRegistry::load(&config).unwrap();
        let names: Vec<&str> = registry
            .list_managed()
            .iter()
            .map(|ra| ra.agent.name.as_str())
            .collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
    }

    // --- AgentSpec overlay merge tests ---

    #[test]
    fn test_agent_spec_merge_overlay_explicit_false_overrides_true() {
        // Proves that an explicit `hidden = false` in the overlay overrides
        // a base `hidden = true`, which was previously impossible with Agent::merge_overlay.
        let base = AgentSpec {
            name: Some("test".into()),
            hidden: Some(true),
            description: Some("base desc".into()),
            ..Default::default()
        };
        let overlay = AgentSpec {
            hidden: Some(false),
            ..Default::default()
        };
        let merged = base.merge_overlay(&overlay, false);
        // Explicit false should win
        assert_eq!(merged.hidden, Some(false));
    }

    #[test]
    fn test_agent_spec_merge_overlay_none_preserves_base() {
        // Proves that an unset (None) overlay field preserves the base value.
        let base = AgentSpec {
            name: Some("test".into()),
            hidden: Some(true),
            temperature: Some(0.7),
            ..Default::default()
        };
        let overlay = AgentSpec {
            // Nothing set — all None
            ..Default::default()
        };
        let merged = base.merge_overlay(&overlay, false);
        assert_eq!(merged.hidden, Some(true));
        assert_eq!(merged.temperature, Some(0.7));
        assert_eq!(merged.name, Some("test".into()));
    }

    #[test]
    fn test_agent_spec_merge_overlay_explicit_overrides_base() {
        // Proves that explicit overlay values override base values for all scalar fields.
        let base = AgentSpec {
            name: Some("old-name".into()),
            description: Some("old desc".into()),
            model: Some("gpt-4".into()),
            temperature: Some(0.7),
            top_p: Some(0.9),
            color: Some("red".into()),
            steps: Some(10),
            hidden: Some(false),
            ..Default::default()
        };
        let overlay = AgentSpec {
            name: Some("new-name".into()),
            description: Some("new desc".into()),
            model: Some("claude-3".into()),
            temperature: Some(0.3),
            top_p: Some(0.5),
            color: Some("blue".into()),
            steps: Some(5),
            hidden: Some(true),
            ..Default::default()
        };
        let merged = base.merge_overlay(&overlay, false);
        assert_eq!(merged.name, Some("new-name".into()));
        assert_eq!(merged.description, Some("new desc".into()));
        assert_eq!(merged.model, Some("claude-3".into()));
        assert_eq!(merged.temperature, Some(0.3));
        assert_eq!(merged.top_p, Some(0.5));
        assert_eq!(merged.color, Some("blue".into()));
        assert_eq!(merged.steps, Some(5));
        assert_eq!(merged.hidden, Some(true));
    }

    #[test]
    fn test_agent_spec_merge_overlay_replace_discards_base() {
        // Proves that replace=true discards the base entirely.
        let base = AgentSpec {
            name: Some("old".into()),
            description: Some("old desc".into()),
            temperature: Some(0.9),
            hidden: Some(false),
            ..Default::default()
        };
        let overlay = AgentSpec {
            name: Some("new".into()),
            // description and temperature NOT set
            ..Default::default()
        };
        let merged = base.merge_overlay(&overlay, true);
        assert_eq!(merged.name, Some("new".into()));
        // Base values should be gone — overlay had None for these
        assert_eq!(merged.description, None);
        assert_eq!(merged.temperature, None);
        assert_eq!(merged.hidden, None);
    }

    #[test]
    fn test_extends_axis_override_preserves_other_base_axis_with_mode() {
        let base_agent = Agent {
            name: "base".into(),
            mode: AgentMode::All,
            selectable: true,
            subagent: true,
            ..Agent::default()
        };
        let base = AgentSpec::from_agent(&base_agent);
        let overlay = AgentSpec {
            mode: Some(AgentMode::Primary),
            selectable: Some(false),
            ..AgentSpec::default()
        };
        let resolved = base
            .merge_overlay(&overlay, false)
            .resolve(&base_agent)
            .unwrap();
        assert_eq!(resolved.resolved_axes(), (false, true, false));
    }

    #[test]
    fn test_agent_spec_merge_overlay_partial_override() {
        // Proves that overlaying only some fields leaves others from the base.
        let base = AgentSpec {
            name: Some("agent".into()),
            description: Some("base".into()),
            temperature: Some(0.7),
            color: Some("green".into()),
            ..Default::default()
        };
        let overlay = AgentSpec {
            temperature: Some(0.1),
            // name, description, color NOT set
            ..Default::default()
        };
        let merged = base.merge_overlay(&overlay, false);
        assert_eq!(merged.name, Some("agent".into()));
        assert_eq!(merged.description, Some("base".into()));
        assert_eq!(merged.temperature, Some(0.1)); // overridden
        assert_eq!(merged.color, Some("green".into())); // preserved
    }

    #[test]
    fn test_agent_spec_resolve_applies_spec_to_base() {
        // Proves that AgentSpec::resolve applies spec values on top of a base Agent.
        let base_agent = Agent {
            git_read_only: false,
            name: "base".into(),
            description: "base desc".into(),
            hidden: true,
            temperature: Some(0.9),
            ..Default::default()
        };
        let spec = AgentSpec {
            name: Some("resolved".into()),
            hidden: Some(false),
            temperature: Some(0.3),
            ..Default::default()
        };
        let resolved = spec.resolve(&base_agent).unwrap();
        assert_eq!(resolved.name, "resolved");
        assert!(!resolved.hidden);
        assert_eq!(resolved.temperature, Some(0.3));
        // description comes from base since spec didn't set it
        assert_eq!(resolved.description, "base desc");
    }

    #[test]
    fn test_agent_spec_from_agent_config_preserves_explicit_none() {
        // Proves that from_agent_config preserves which fields were actually set
        // in the AgentConfig (None stays None, not filled with defaults).
        use crate::config::schema::AgentConfig;

        let cfg = AgentConfig {
            name: Some("custom".into()),
            // All other fields are None
            ..Default::default()
        };
        let spec = AgentSpec::from_agent_config("fallback-name", &cfg).unwrap();
        assert_eq!(spec.name, Some("custom".into()));
        assert_eq!(spec.description, None); // not set, not defaulted
        assert_eq!(spec.mode, None); // not set
        assert_eq!(spec.model, None); // not set
        assert_eq!(spec.hidden, None); // not set
    }

    #[test]
    fn test_agent_spec_from_agent_config_uses_key_for_name() {
        // Proves that when name is not set in config, the key is used.
        use crate::config::schema::AgentConfig;

        let cfg = AgentConfig {
            description: Some("desc".into()),
            ..Default::default()
        };
        let spec = AgentSpec::from_agent_config("my-agent", &cfg).unwrap();
        assert_eq!(spec.name, Some("my-agent".into()));
    }

    #[test]
    fn test_agent_spec_from_agent_roundtrip() {
        // Proves that from_agent captures all fields from a concrete Agent.
        let agent = Agent {
            git_read_only: false,
            name: "test".into(),
            role: Some("tester".into()),
            description: "a test agent".into(),
            mode: AgentMode::Subagent,
            model: Some("gpt-4".into()),
            fallback_model: Some("gpt-3.5".into()),
            variant: Some("turbo".into()),
            temperature: Some(0.5),
            top_p: Some(0.8),
            color: Some("yellow".into()),
            steps: Some(42),
            hidden: true,
            thinking_budget: Some(1000),
            reasoning_effort: Some("high".into()),
            permissions: HashMap::from([("read".into(), "allow".into())]),
            ..Default::default()
        };
        let spec = AgentSpec::from_agent(&agent);
        assert_eq!(spec.name, Some("test".into()));
        assert_eq!(spec.role, Some("tester".into()));
        assert_eq!(spec.description, Some("a test agent".into()));
        assert_eq!(spec.mode, Some(AgentMode::Subagent));
        assert_eq!(spec.model, Some("gpt-4".into()));
        assert_eq!(spec.fallback_model, Some("gpt-3.5".into()));
        assert_eq!(spec.variant, Some("turbo".into()));
        assert_eq!(spec.temperature, Some(0.5));
        assert_eq!(spec.top_p, Some(0.8));
        assert_eq!(spec.color, Some("yellow".into()));
        assert_eq!(spec.steps, Some(42));
        assert_eq!(spec.hidden, Some(true));
        assert_eq!(spec.thinking_budget, Some(1000));
        assert_eq!(spec.reasoning_effort, Some("high".into()));
        assert_eq!(
            spec.permission,
            Some(HashMap::from([("read".into(), "allow".into())]))
        );
    }

    #[test]
    fn project_selectable_and_spawnable_only_agents_resolve_on_their_axes() {
        let tmp = tempfile::tempdir().unwrap();
        write_project_agent(
            tmp.path(),
            "project-selectable.toml",
            r#"name = "project-selectable"
selectable = true
subagent = false
default = false
"#,
        );
        write_project_agent(
            tmp.path(),
            "project-spawn-only.toml",
            r#"name = "project-spawn-only"
mode = "subagent"
selectable = false
subagent = true
default = false
"#,
        );

        let registry = load_project_registry(tmp.path());
        let selectable = registry.get("project-selectable").unwrap();
        assert_eq!(selectable.agent.resolved_axes(), (true, false, false));
        assert!(registry
            .list_selectable()
            .iter()
            .any(|agent| agent.agent.name == "project-selectable"));

        let spawn_only = registry.get("project-spawn-only").unwrap();
        assert_eq!(spawn_only.agent.resolved_axes(), (false, true, false));
        assert!(!registry
            .list_selectable()
            .iter()
            .any(|agent| agent.agent.name == "project-spawn-only"));
        assert!(registry
            .list_spawnable()
            .iter()
            .any(|agent| agent.agent.name == "project-spawn-only"));
    }

    #[test]
    fn project_extends_override_one_axis_and_preserve_axis_provenance() {
        let tmp = tempfile::tempdir().unwrap();
        write_project_agent(
            tmp.path(),
            "project-research.toml",
            r#"name = "project-research"
extends = "research"
selectable = false
"#,
        );

        let registry = load_project_registry(tmp.path());
        let resolved = registry.get("project-research").unwrap();
        assert_eq!(resolved.agent.resolved_axes(), (false, true, false));
        assert_eq!(
            registry
                .axis_source("project-research", AgentAxis::Selectable)
                .unwrap()
                .kind,
            AgentSourceKind::ProjectFile
        );
        assert_eq!(
            registry
                .axis_source("project-research", AgentAxis::Subagent)
                .unwrap()
                .kind,
            AgentSourceKind::Builtin
        );
    }

    #[test]
    fn invalid_project_axis_is_diagnosed_and_valid_sibling_remains_available() {
        let tmp = tempfile::tempdir().unwrap();
        write_project_agent(
            tmp.path(),
            "bad-axis.toml",
            "name = \"bad-axis\"\nselectable = \"yes\"\n",
        );
        write_project_agent(
            tmp.path(),
            "good-axis.toml",
            "name = \"good-axis\"\nselectable = true\n",
        );

        let registry = load_project_registry(tmp.path());
        assert!(registry.get("bad-axis").is_none());
        assert!(registry.get("good-axis").unwrap().agent.resolved_axes().0);
        assert!(registry.diagnostics().iter().any(|diagnostic| {
            diagnostic.agent_name == "bad-axis"
                && diagnostic.source == Some(AgentSourceKind::ProjectFile)
                && diagnostic.message.contains("bad-axis.toml")
                && diagnostic.message.contains("selectable")
        }));
    }

    #[test]
    fn nonselectable_project_default_is_rejected_with_its_filename() {
        let tmp = tempfile::tempdir().unwrap();
        write_project_agent(
            tmp.path(),
            "bad-default.toml",
            "name = \"bad-default\"\nselectable = false\ndefault = true\n",
        );

        let registry = load_project_registry(tmp.path());
        assert!(registry.get("bad-default").is_none());
        assert!(registry.diagnostics().iter().any(|diagnostic| {
            diagnostic.agent_name == "bad-default"
                && diagnostic.message.contains("bad-default.toml")
                && diagnostic.message.contains("requires selectable = true")
        }));
    }

    #[test]
    fn duplicate_project_defaults_reject_the_later_document() {
        let tmp = tempfile::tempdir().unwrap();
        write_project_agent(
            tmp.path(),
            "build.toml",
            "name = \"build\"\ndefault = false\n",
        );
        write_project_agent(
            tmp.path(),
            "first-default.toml",
            "name = \"first-default\"\nselectable = true\ndefault = true\n",
        );
        write_project_agent(
            tmp.path(),
            "second-default.toml",
            "name = \"second-default\"\nselectable = true\ndefault = true\n",
        );

        let registry = load_project_registry(tmp.path());
        assert!(registry.get("first-default").is_some());
        assert!(registry.get("second-default").is_none());
        assert!(registry.diagnostics().iter().any(|diagnostic| {
            diagnostic.agent_name == "second-default"
                && diagnostic.message.contains("second-default.toml")
                && diagnostic
                    .message
                    .contains("another agent already declares")
        }));
    }

    #[test]
    fn project_agent_can_extend_builtin_without_losing_safety_fields() {
        let tmp = tempfile::tempdir().unwrap();
        let agents_dir = tmp.path().join(".codegg/agents");
        std::fs::create_dir_all(&agents_dir).unwrap();
        std::fs::write(
            agents_dir.join("rust-security-review.toml"),
            r#"schema_version = 1
name = "rust-security-review"
extends = "security-review"
description = "Rust-focused review"
prompt = "Prioritize unsafe Rust and FFI boundaries."
"#,
        )
        .unwrap();

        let registry =
            AgentRegistry::load_with_project_root(&Config::default(), Some(tmp.path())).unwrap();
        let resolved = registry.get("rust-security-review").unwrap();
        assert_eq!(resolved.agent.description, "Rust-focused review");
        assert_eq!(
            resolved.agent.runtime_kind,
            Some(AgentRuntimeKind::SecurityReview)
        );
        assert!(resolved
            .agent
            .permissions
            .get("write")
            .is_some_and(|value| value == "deny"));
        assert!(resolved
            .sources
            .iter()
            .any(|source| { source.kind == AgentSourceKind::ProjectFile }));
    }
}
