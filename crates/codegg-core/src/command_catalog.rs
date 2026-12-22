//! The daemon-owned command catalog.
//!
//! This module is the single definition of what commands exist. ADR-0052 (accepted 2026-10-24) moved command ownership into the daemon:
//! the catalog names every command's identity, display name, aliases, description,
//! domain, kind, required capability and argument shape.
//!
//! The catalog is plain data, so `codegg-core` stays UI-free.
//!
//! ## The classification unit is the form
//!
//! A command's *form* is one argument shape of that command, and the form
//! — not the bare command — carries the kind. `/agents` is the confirmed
//! case: the bare form opens the agent dialog while `show` and `reload`
//! are daemon effects.
//!
//! ## The rule the classification applies
//!
//! > A form is a **daemon effect** when invoking it requires the daemon to
//! > produce content or perform an effect: it mutates daemon-owned state,
//! > reads daemon-owned state as its result, or drives a daemon-mediated
//! > process, store, or service. A form is a **frontend effect** when its
//! > entire observable result is a change to frontend presentation state.
//!
//! The catalog is generated once from the reviewed classification and
//! checked against the TUI's command surface by
//! `scripts/check_command_catalog_ownership.py`, so the two cannot drift.

use serde::{Deserialize, Serialize};

/// The two command kinds ADR-0052 defines. There are exactly two.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandKind {
    /// The daemon owns the effect and the authoritative data. The frontend
    /// submits it; the daemon authorizes it under the capability the
    /// catalog names, executes it, and records a canonical `Run`.
    DaemonEffect,
    /// The command changes only what the frontend is showing. The frontend
    /// dispatches it locally from the declared frontend-action set.
    FrontendEffect,
}

impl CommandKind {
    /// Stable wire name for the kind.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DaemonEffect => "daemon_effect",
            Self::FrontendEffect => "frontend_effect",
        }
    }
}

/// What kind of value a form's argument takes, when the catalog can name
/// the kind but not the values themselves.
///
/// The catalog is compile-time: it declares a source, never runtime values.
/// A frontend that lists a source offers its values; otherwise it accepts
/// typed input, and the daemon remains authoritative for validating whether
/// the supplied value exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArgumentSource {
    /// The names of the current project's managed worktrees.
    WorktreeNames,
    /// The titles of the daemon-owned snippets.
    SnippetTitles,
}

impl ArgumentSource {
    /// Stable wire name for the source.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WorktreeNames => "worktree_names",
            Self::SnippetTitles => "snippet_titles",
        }
    }
}

/// The coarse category a command belongs to.
///
/// This is presentation metadata only; it does not decide whether a command
/// may execute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandCategory {
    Session,
    Agent,
    System,
}

/// The capability a daemon-effect form requires.
///
/// Daemon-effect forms currently use only `command.execute`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandCapability {
    CommandExecute,
}

impl CommandCapability {
    /// The capability's canonical wire name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CommandExecute => "command.execute",
        }
    }
}

/// Stable user-facing task domains used by discovery surfaces.
///
/// This taxonomy is presentation metadata only; it does not decide whether
/// a command may execute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandDomain {
    Project,
    Session,
    Agent,
    Execution,
    GitReview,
    Research,
    Provider,
    Collaboration,
    Memory,
    Diagnostics,
    System,
}

impl std::fmt::Display for CommandDomain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let label = match self {
            Self::Project => "Project",
            Self::Session => "Session",
            Self::Agent => "Agent",
            Self::Execution => "Execution",
            Self::GitReview => "Git/Review",
            Self::Research => "Research",
            Self::Provider => "Provider",
            Self::Collaboration => "Collaboration",
            Self::Memory => "Memory",
            Self::Diagnostics => "Diagnostics",
            Self::System => "System",
        };
        write!(f, "{label}")
    }
}

/// One argument form of a command.
///
/// The form is the classification unit: a command's argument can select a
/// different effect, so the kind lives on the form and not on the command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CommandForm {
    /// The form's selector path, separated by spaces. The empty path is the command itself.
    pub form: &'static str,
    /// Whether this form's effect lives in the daemon or in the frontend.
    pub kind: CommandKind,
    /// A one-line hint describing the form's argument, for completion.
    pub argument_hint: &'static str,
    /// Whether the form requires an argument.
    pub argument_required: bool,
    /// A one-line description of this form for command-tree discovery.
    pub summary: &'static str,
    /// The capability required by this specific form, when it is a daemon effect.
    pub capability: Option<CommandCapability>,
    /// Where this form's argument values come from, when the catalog can
    /// name the kind of value but not the values.
    ///
    /// `None` — every form but `/worktree`'s — declares no source. A form
    /// that names one must also carry an `argument_hint`, because a source
    /// that supplies values for a form accepting no argument is a
    /// contradiction; `check_command_catalog_ownership.py` enforces that.
    pub argument_source: Option<ArgumentSource>,
}

impl CommandForm {
    /// Defaults for additive form metadata on existing catalog entries.
    pub const DEFAULT: Self = Self {
        form: "",
        kind: CommandKind::FrontendEffect,
        argument_hint: "",
        argument_required: false,
        summary: "",
        capability: None,
        argument_source: None,
    };
}

/// One command's catalog entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandDescriptor {
    /// The command's stable identity, shared by every frontend. It is not a
    /// display name: a frontend may present a different name for the same
    /// identity.
    pub command_id: &'static str,
    /// The canonical display name, including its leading slash.
    pub name: &'static str,
    /// Alternate spellings that resolve to the same command.
    pub aliases: &'static [&'static str],
    /// One-line description.
    pub description: &'static str,
    /// The coarse category.
    pub category: CommandCategory,
    /// The discovery domain.
    pub domain: CommandDomain,
    /// The command's kind. A command with forms of both kinds carries the
    /// kind of its **default** form here, and each form carries its own.
    pub kind: CommandKind,
    /// The capability a daemon-effect form requires. `None` for a wholly
    /// frontend-effect command.
    pub capability: Option<CommandCapability>,
    /// The command's forms. Every command has at least one.
    pub forms: &'static [CommandForm],
}

/// The catalog: every command the daemon knows about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandCatalog {
    /// Monotonically increasing version, bumped whenever the catalog's
    /// contents change. A `CommandExecute` carrying a different version is
    /// refused with `StaleCatalog`.
    pub version: u64,
    /// Every command, in registry order.
    pub commands: &'static [CommandDescriptor],
}

/// Over-bound catalogs are refused, never silently truncated.
pub mod bounds {
    /// Maximum commands in one catalog response.
    pub const MAX_COMMANDS: usize = 256;
    /// Maximum forms across the whole catalog.
    pub const MAX_FORMS: usize = 512;
    /// Maximum serialized catalog size, in bytes.
    pub const MAX_CATALOG_BYTES: usize = 256 * 1024;
    /// Maximum bytes in one command description.
    pub const MAX_DESCRIPTION_BYTES: usize = 256;
    /// Maximum aliases on one command.
    pub const MAX_ALIASES: usize = 8;
    /// Maximum forms on one command.
    pub const MAX_FORMS_PER_COMMAND: usize = 32;
    /// Maximum bytes in one command identity.
    pub const MAX_COMMAND_ID_BYTES: usize = 64;
    /// Maximum bytes in one command argument.
    pub const MAX_ARGUMENT_BYTES: usize = 8 * 1024;
    /// Maximum result lines in one command execution response.
    pub const MAX_RESULT_LINES: usize = 256;
    /// Maximum serialized command execution response size, in bytes.
    pub const MAX_RESULT_BYTES: usize = 64 * 1024;
}

/// Why a catalog was refused as over-bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogBoundError {
    /// The catalog holds more commands than [`bounds::MAX_COMMANDS`].
    TooManyCommands { count: usize },
    /// The catalog holds more forms than [`bounds::MAX_FORMS`].
    TooManyForms { count: usize },
    /// The catalog serializes to more than [`bounds::MAX_CATALOG_BYTES`].
    TooLarge { bytes: usize },
    /// A command declares the same space-delimited form path more than once.
    DuplicateFormPath {
        command_id: &'static str,
        form_path: &'static str,
    },
    /// An argument-taking form is also a prefix of another form.
    FormPathPrefixCollision {
        command_id: &'static str,
        shorter_form: &'static str,
        longer_form: &'static str,
    },
}

impl std::fmt::Display for CatalogBoundError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooManyCommands { count } => {
                write!(f, "command catalog holds {count} commands, over the bound")
            }
            Self::TooManyForms { count } => {
                write!(f, "command catalog holds {count} forms, over the bound")
            }
            Self::TooLarge { bytes } => {
                write!(
                    f,
                    "command catalog serializes to {bytes} bytes, over the bound"
                )
            }
            Self::DuplicateFormPath { command_id, form_path } => write!(
                f,
                "command '{command_id}' declares form path '{form_path}' more than once"
            ),
            Self::FormPathPrefixCollision { command_id, shorter_form, longer_form } => write!(
                f,
                "command '{command_id}' declares argument-taking form '{shorter_form}' as a prefix of '{longer_form}'"
            ),
        }
    }
}

impl std::error::Error for CatalogBoundError {}

/// The one catalog. Every command the daemon knows about.
static THE_CATALOG: CommandCatalog = CommandCatalog {
    // Version 22 adds `/snippet` and its `SnippetTitles` argument source;
    // v23 adds `import`/`export`; v24 also adds `/test history`; v25 adds `/retry`; v26 adds `/repos`; v27 adds `/ssh`; v28 adds `/vim` and `/helix`; v29 adds `/git`; v30 adds `/debug`.
    version: 30,
    commands: &[
        CommandDescriptor {
            command_id: "project_init",
            name: "/init",
            aliases: &[],
            description: "Preview and initialize root AGENTS.md for this project",
            category: CommandCategory::System,
            domain: CommandDomain::System,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "connect",
            name: "/connect",
            aliases: &[],
            description: "Connect provider",
            category: CommandCategory::System,
            domain: CommandDomain::Provider,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "connections",
            name: "/connections",
            aliases: &["/connection", "/select-connection"],
            description: "Select provider connection and model for current session",
            category: CommandCategory::System,
            domain: CommandDomain::Provider,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "exit",
            name: "/exit",
            aliases: &["quit", "q"],
            description: "Exit the app",
            category: CommandCategory::System,
            domain: CommandDomain::System,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "status",
            name: "/status",
            aliases: &[],
            description: "View status",
            category: CommandCategory::System,
            domain: CommandDomain::Diagnostics,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "advisor",
            name: "/advisor",
            aliases: &[],
            description: "Show bounded advisor configuration and forwarding disclosure",
            category: CommandCategory::System,
            domain: CommandDomain::Provider,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    summary: "Pick the advisor's model",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "on",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    summary: "Enable the advisor for this checkout",
                    capability: Some(CommandCapability::CommandExecute),
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "off",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    summary: "Clear this checkout's advisor preferences",
                    capability: Some(CommandCapability::CommandExecute),
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "model",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "<provider/model>",
                    argument_required: true,
                    summary: "Set this checkout's advisor model without enabling it",
                    capability: Some(CommandCapability::CommandExecute),
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "status",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    summary: "Show the advisor state this checkout resolves",
                    capability: Some(CommandCapability::CommandExecute),
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "policy",
            name: "/policy",
            aliases: &[],
            description: "Show effective approval mode and sandbox profile (/policy)",
            category: CommandCategory::System,
            domain: CommandDomain::System,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "approval",
            name: "/approval",
            aliases: &["/approval-mode"],
            description: "Select approval mode: interactive, automatic, or yolo (/approval [mode])",
            category: CommandCategory::System,
            domain: CommandDomain::System,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "[mode]",
                    argument_required: true,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "sandbox",
            name: "/sandbox",
            aliases: &["/sandbox-profile"],
            description: "Select sandbox profile: read-only, workspace-write, or full-host (/sandbox [profile])",
            category: CommandCategory::System,
            domain: CommandDomain::System,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "[profile]",
                    argument_required: true,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "network",
            name: "/network",
            aliases: &[],
            description: "Set child network policy: offline or unrestricted (/network [offline|unrestricted confirm])",
            category: CommandCategory::System,
            domain: CommandDomain::System,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "[offline|unrestricted confirm]",
                    argument_required: true,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "themes",
            name: "/themes",
            aliases: &["/theme"],
            description: "Switch theme (/theme, /theme list, /theme use <name>, /theme reload, /theme diagnostics)",
            category: CommandCategory::System,
            domain: CommandDomain::System,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "statusline",
            name: "/statusline",
            aliases: &[],
            description: "Choose which elements the status line shows (/statusline)",
            category: CommandCategory::System,
            domain: CommandDomain::System,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "snippet",
            name: "/snippet",
            aliases: &[],
            description: "Manage and insert daemon-owned snippets",
            category: CommandCategory::Session,
            domain: CommandDomain::Session,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "<title>",
                    argument_required: false,
                    summary: "Open snippets or insert a titled snippet",
                    capability: None,
                    argument_source: Some(ArgumentSource::SnippetTitles),
                },
                CommandForm {
                    form: "add",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    summary: "Add a snippet",
                    capability: None,
                    argument_source: None,
                },
                CommandForm {
                    form: "edit",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "<title>",
                    argument_required: false,
                    summary: "Edit a snippet",
                    capability: None,
                    argument_source: Some(ArgumentSource::SnippetTitles),
                },
                CommandForm {
                    form: "delete",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "<title>",
                    argument_required: false,
                    summary: "Delete a snippet",
                    capability: None,
                    argument_source: Some(ArgumentSource::SnippetTitles),
                },
                CommandForm {
                    form: "import",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "<path>",
                    argument_required: true,
                    summary: "Import a snip-it library file",
                    capability: None,
                    argument_source: None,
                },
                CommandForm {
                    form: "export",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "<path>",
                    argument_required: true,
                    summary: "Export every snippet to a snip-it library file",
                    capability: None,
                    argument_source: None,
                },
            ],
        },
        CommandDescriptor {
            command_id: "help",
            name: "/help",
            aliases: &[],
            description: "Help",
            category: CommandCategory::System,
            domain: CommandDomain::System,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "sessions",
            name: "/sessions",
            aliases: &["resume", "continue"],
            description: "Switch session",
            category: CommandCategory::Session,
            domain: CommandDomain::Session,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "new",
            name: "/new",
            aliases: &["clear"],
            description: "New session",
            category: CommandCategory::Session,
            domain: CommandDomain::Session,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "stop",
            name: "/stop",
            aliases: &[],
            description: "Stop the agent's running turn (/stop)",
            category: CommandCategory::Session,
            domain: CommandDomain::Collaboration,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "start_turn",
            name: "/start",
            aliases: &[],
            description: "Carry on after a stopped turn (/start)",
            category: CommandCategory::Session,
            domain: CommandDomain::Session,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "retry",
            name: "/retry",
            aliases: &[],
            description: "Retry the last failed turn (/retry)",
            category: CommandCategory::Session,
            domain: CommandDomain::Session,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "share",
            name: "/share",
            aliases: &[],
            description: "Share session",
            category: CommandCategory::Session,
            domain: CommandDomain::Session,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "unshare",
            name: "/unshare",
            aliases: &[],
            description: "Unshare session",
            category: CommandCategory::Session,
            domain: CommandDomain::Session,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "rename",
            name: "/rename",
            aliases: &[],
            description: "Rename session",
            category: CommandCategory::Session,
            domain: CommandDomain::Session,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "compact",
            name: "/compact",
            aliases: &["summarize"],
            description: "Compact session",
            category: CommandCategory::Session,
            domain: CommandDomain::Session,
            // The daemon owns compaction, so the form is a
            // daemon effect under `command.execute`.
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "timeline",
            name: "/timeline",
            aliases: &[],
            description: "Jump to message",
            category: CommandCategory::Session,
            domain: CommandDomain::Session,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "undo",
            name: "/undo",
            aliases: &[],
            description: "Undo previous message",
            category: CommandCategory::Session,
            domain: CommandDomain::Session,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "redo",
            name: "/redo",
            aliases: &[],
            description: "Redo",
            category: CommandCategory::Session,
            domain: CommandDomain::Session,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "export",
            name: "/export",
            aliases: &[],
            description: "Export session transcript",
            category: CommandCategory::Session,
            domain: CommandDomain::Session,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "import",
            name: "/import",
            aliases: &[],
            description: "Import session",
            category: CommandCategory::Session,
            domain: CommandDomain::Session,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "timestamps",
            name: "/timestamps",
            aliases: &["toggle-timestamps"],
            description: "Toggle timestamps",
            category: CommandCategory::Session,
            domain: CommandDomain::Session,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "reasoning",
            name: "/reasoning",
            aliases: &["reasoning-effort", "thinking-budget"],
            description: "Cycle extended thinking: default / effort / off",
            category: CommandCategory::Session,
            domain: CommandDomain::Session,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "expand_all_disclosures",
            name: "/expand-all",
            aliases: &["expand-disclosures", "collapse-all"],
            description: "Expand every tool call and reasoning block (or collapse every one)",
            category: CommandCategory::Session,
            domain: CommandDomain::Session,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "models",
            name: "/models",
            aliases: &["/model"],
            description: "Switch model, or refresh model discovery (/models [refresh], alias /model)",
            category: CommandCategory::System,
            domain: CommandDomain::System,
            kind: CommandKind::FrontendEffect,
            // The descriptor is no longer wholly frontend-effect: its
            // `refresh` form is a daemon effect, so the command names the
            // capability that form requires. The bare form still carries
            // none of its own.
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    summary: "Open the model picker",
                    capability: None,
                    argument_source: None,
                },
                // The refresh is a daemon effect and the picker is not, which
                // is exactly why the kind lives on the form: one identity now
                // carries two kinds.
                CommandForm {
                    form: "refresh",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    summary: "Refresh the model list",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
            ],
        },
        CommandDescriptor {
            command_id: "reload",
            name: "/reload",
            aliases: &["reload", "/skills-refresh", "/agents-refresh"],
            description: "Refresh project runtime assets (/reload skills|agents)",
            category: CommandCategory::System,
            domain: CommandDomain::System,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "skills|agents",
                    argument_required: true,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "skill",
            name: "/skill",
            aliases: &[],
            description: "Inspect effective skills and shadowed alternatives (/skill [name])",
            category: CommandCategory::System,
            domain: CommandDomain::Memory,
            kind: CommandKind::FrontendEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "[name]",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "promote",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "habit id",
                    argument_required: true,
                    summary: "Draft one skill proposal from a ready habit (args: habit id)",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "proposal",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "id | publish id [project|global] | reject id",
                    argument_required: true,
                    summary: "Preview, publish, or reject a skill proposal (args: id | publish id [project|global] | reject id)",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "proposals",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    summary: "List skill proposals",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
            ],
        },
        CommandDescriptor {
            command_id: "agents",
            name: "/agents",
            aliases: &[],
            description: "Manage agents (/agents, /agents --all, show <name>, diff <name>, validate, rebuild)",
            category: CommandCategory::Agent,
            domain: CommandDomain::Agent,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "--all",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "show",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "<name>",
                    argument_required: true,
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "diff",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "<name>",
                    argument_required: true,
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "validate",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "reload",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "mcps",
            name: "/mcps",
            aliases: &[],
            description: "Manage MCP servers",
            category: CommandCategory::System,
            domain: CommandDomain::System,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[CommandForm {
                form: "",
                kind: CommandKind::FrontendEffect,
                argument_hint: "",
                argument_required: false,
                summary: "Manage MCP servers",
                capability: None,
                argument_source: None,
            }],
        },
        CommandDescriptor {
            command_id: "tree",
            name: "/tree",
            aliases: &[],
            description: "Show session tree",
            category: CommandCategory::System,
            domain: CommandDomain::Project,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "files",
            name: "/files",
            aliases: &[],
            description: "Browse project files",
            category: CommandCategory::System,
            domain: CommandDomain::System,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[CommandForm {
                form: "",
                kind: CommandKind::FrontendEffect,
                argument_hint: "",
                argument_required: false,
                summary: "Browse project files",
                capability: None,
                argument_source: None,
            }],
        },
        CommandDescriptor {
            command_id: "repos",
            name: "/repos",
            aliases: &[],
            description: "Browse repositories and sessions",
            category: CommandCategory::System,
            domain: CommandDomain::System,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[CommandForm {
                form: "",
                kind: CommandKind::FrontendEffect,
                argument_hint: "",
                argument_required: false,
                summary: "Browse repositories and sessions",
                capability: None,
                argument_source: None,
            }],
        },
        CommandDescriptor {
            command_id: "ssh",
            name: "/ssh",
            aliases: &[],
            description: "Manage SSH hosts",
            category: CommandCategory::System,
            domain: CommandDomain::System,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[CommandForm {
                form: "",
                kind: CommandKind::FrontendEffect,
                argument_hint: "",
                argument_required: false,
                summary: "Manage SSH hosts",
                capability: None,
                argument_source: None,
            }],
        },
        CommandDescriptor {
            command_id: "vim",
            name: "/vim",
            aliases: &[],
            description: "Switch the editor to the VIM keymap profile",
            category: CommandCategory::System,
            domain: CommandDomain::System,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[CommandForm {
                form: "",
                kind: CommandKind::FrontendEffect,
                argument_hint: "",
                argument_required: false,
                summary: "Switch the editor to the VIM keymap profile",
                capability: None,
                argument_source: None,
            }],
        },
        CommandDescriptor {
            command_id: "helix",
            name: "/helix",
            aliases: &["/hx"],
            description: "Switch the editor to the Helix keymap profile",
            category: CommandCategory::System,
            domain: CommandDomain::System,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[CommandForm {
                form: "",
                kind: CommandKind::FrontendEffect,
                argument_hint: "",
                argument_required: false,
                summary: "Switch the editor to the Helix keymap profile",
                capability: None,
                argument_source: None,
            }],
        },
        CommandDescriptor {
            command_id: "editor",
            name: "/editor",
            aliases: &[],
            description: "Open editor",
            category: CommandCategory::Agent,
            domain: CommandDomain::Project,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "open_document",
            name: "/open",
            aliases: &[],
            description: "Open a project document in the editor view (/open <path>)",
            category: CommandCategory::Session,
            domain: CommandDomain::Project,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "<path>",
                    argument_required: true,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "keybinds",
            name: "/keybinds",
            aliases: &[],
            description: "Customize keybindings",
            category: CommandCategory::System,
            domain: CommandDomain::System,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[CommandForm {
                form: "",
                kind: CommandKind::FrontendEffect,
                argument_hint: "",
                argument_required: false,
                summary: "Customize keybindings",
                capability: None,
                argument_source: None,
            }],
        },
        CommandDescriptor {
            command_id: "context",
            name: "/context",
            aliases: &[],
            description: "View context window usage",
            category: CommandCategory::Session,
            domain: CommandDomain::Session,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "cost",
            name: "/cost",
            aliases: &[],
            description: "View token usage and cost",
            category: CommandCategory::Session,
            domain: CommandDomain::Session,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "usage",
            name: "/usage",
            aliases: &[],
            description: "View rate limits and quota",
            category: CommandCategory::Session,
            domain: CommandDomain::Session,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "tui_stats",
            name: "/stats",
            aliases: &["/tui-stats"],
            description: "View session analytics and cost breakdown",
            category: CommandCategory::Session,
            domain: CommandDomain::Session,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "queue",
            name: "/queue",
            aliases: &[],
            description: "Open this session's waiting-prompt box: j/k move, r refresh, a add, e edit, [ ] reorder, d delete, s send now",
            category: CommandCategory::Session,
            domain: CommandDomain::Session,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "subagent_send",
            name: "/subagent-send",
            aliases: &[],
            description: "Address the next prompt to a running subagent (/subagent-send <name or task id>), or clear it (/subagent-send off)",
            category: CommandCategory::Session,
            domain: CommandDomain::Session,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "<name or task id>",
                    argument_required: true,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "tui",
            name: "/tui",
            aliases: &["fullscreen"],
            description: "Toggle fullscreen mode",
            category: CommandCategory::System,
            domain: CommandDomain::System,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "tts",
            name: "/tts",
            aliases: &["voice"],
            description: "Toggle text-to-speech",
            category: CommandCategory::System,
            domain: CommandDomain::System,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "loop",
            name: "/loop",
            aliases: &[],
            description: "Schedule periodic task (e.g. /loop 5m \"check status\")",
            category: CommandCategory::Agent,
            domain: CommandDomain::Execution,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "tasks",
            name: "/tasks",
            aliases: &[],
            description: "Project tasks: running, waiting, attention, and recent WorkOrders (/task, /schedules for low-level schedules)",
            category: CommandCategory::Agent,
            domain: CommandDomain::Execution,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "projects",
            name: "/projects",
            aliases: &[],
            description: "Global project dashboard: every authorized project with running, future, and attention state (hotkey Ctrl+O / W)",
            category: CommandCategory::System,
            domain: CommandDomain::Project,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "schedules",
            name: "/schedules",
            aliases: &[],
            description: "Low-level schedule diagnostics (recurring Subagent templates; project tasks live in /tasks)",
            category: CommandCategory::Agent,
            domain: CommandDomain::Agent,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "memory",
            name: "/memory",
            aliases: &[],
            description: "Memory dashboard",
            category: CommandCategory::Session,
            domain: CommandDomain::Memory,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "list",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "namespace",
                    argument_required: true,
                    summary: "List memories",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "forget",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "id",
                    argument_required: true,
                    summary: "Forget a memory",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "consolidate",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    summary: "Consolidate session into memories",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "search",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "query",
                    argument_required: true,
                    summary: "Search memories (args: query)",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "remember",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "text",
                    argument_required: true,
                    summary: "Remember something (args: text)",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
            ],
        },
        CommandDescriptor {
            command_id: "habit",
            name: "/habit",
            aliases: &[],
            description: "Inspect workflow habit candidates (/habit [ready])",
            category: CommandCategory::Session,
            domain: CommandDomain::Memory,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "ready",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "dismiss",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "id",
                    argument_required: true,
                    summary: "Dismiss a workflow habit candidate (args: id)",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
            ],
        },
        CommandDescriptor {
            command_id: "goal",
            name: "/goal",
            aliases: &[],
            description: "Manage active long-running goal (/goal set, show, pause, resume, clear, done, checkpoint, from-file, budget [show|raise <axis> <n>])",
            category: CommandCategory::Session,
            domain: CommandDomain::Execution,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "set, show, pause, resume, clear, done, checkpoint, from-file, budget [show|raise <axis> <n>]",
                    argument_required: true,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "plan",
            name: "/plan",
            aliases: &[],
            description: "Show the session's plan, as the daemon published it (/plan)",
            category: CommandCategory::Session,
            domain: CommandDomain::Execution,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "state",
            name: "/state",
            aliases: &[],
            description: "Show work/session state view",
            category: CommandCategory::Session,
            domain: CommandDomain::Execution,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "pr",
            name: "/pr",
            aliases: &[],
            description: "GitHub pull requests",
            category: CommandCategory::Agent,
            domain: CommandDomain::Agent,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[CommandForm {
                form: "",
                kind: CommandKind::FrontendEffect,
                argument_hint: "",
                argument_required: false,
                summary: "GitHub pull requests",
                capability: None,
                argument_source: None,
            }],
        },
        CommandDescriptor {
            command_id: "issue",
            name: "/issue",
            aliases: &["/bugs", "/features"],
            description: "GitHub issues",
            category: CommandCategory::Agent,
            domain: CommandDomain::Agent,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[CommandForm {
                form: "",
                kind: CommandKind::FrontendEffect,
                argument_hint: "",
                argument_required: false,
                summary: "GitHub issues",
                capability: None,
                argument_source: None,
            }],
        },
        CommandDescriptor {
            command_id: "test",
            name: "/test",
            aliases: &[],
            description: "Run supervised tests (/test, /test workspace, /test changed, /test package <name>, /test file <path>, /test previous, /test custom <command>); browse history with /test history",
            category: CommandCategory::Session,
            domain: CommandDomain::Execution,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "history",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    summary: "Browse recent test runs and rerun a run",
                    capability: None,
                    argument_source: None,
                },
            ],
        },
        CommandDescriptor {
            command_id: "revert",
            name: "/revert",
            aliases: &[],
            description: "Revert a file change (/revert <path>)",
            category: CommandCategory::Agent,
            domain: CommandDomain::GitReview,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "<path>",
                    argument_required: true,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "research",
            name: "/research",
            aliases: &[],
            description: "Run research on a question (/research <question> [--mode <mode>] [--depth <depth>])",
            category: CommandCategory::Agent,
            domain: CommandDomain::Research,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "<question> [--mode <mode>] [--depth <depth>]",
                    argument_required: true,
                    capability: Some(CommandCapability::CommandExecute),
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "open",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "<run_id>",
                    argument_required: true,
                    summary: "Show artifacts for a research run",
                    capability: None,
                    argument_source: None,
                },
                CommandForm {
                    form: "runs",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    summary: "List recent research runs",
                    capability: None,
                    argument_source: None,
                },
                CommandForm {
                    form: "show",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "report|handoff|claims <run_id>",
                    argument_required: true,
                    summary: "Show research runs and details",
                    capability: None,
                    argument_source: None,
                },
            ],
        },
        CommandDescriptor {
            command_id: "search",
            name: "/search",
            aliases: &[],
            description: "Search session transcript",
            category: CommandCategory::Session,
            domain: CommandDomain::Research,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "doctor",
            name: "/doctor",
            aliases: &[],
            description: "Run diagnostics (search backend, MCP, providers)",
            category: CommandCategory::System,
            domain: CommandDomain::Diagnostics,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "logs",
            name: "/logs",
            aliases: &[],
            description: "Show recent daemon log lines and past notifications",
            category: CommandCategory::System,
            domain: CommandDomain::System,
            // The log tail is permanently frontend-local. The
            // daemon discloses no log contents to a frontend, so the form is a
            // frontend effect and the declared action names it.
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "toast",
            name: "/toast",
            aliases: &[],
            description: "Show the notification history without daemon log lines",
            category: CommandCategory::System,
            domain: CommandDomain::System,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "lsp",
            name: "/lsp",
            aliases: &[],
            description: "LSP control, diagnostics and semantic workflows (args: <form> [args])",
            category: CommandCategory::System,
            domain: CommandDomain::Diagnostics,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "status",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    summary: "Show LSP server status and diagnostics",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "servers",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    summary: "List active LSP servers with status, root, generation",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "capabilities",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "server-key",
                    argument_required: true,
                    summary: "Show effective LSP capabilities",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "errors",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "server-key",
                    argument_required: true,
                    summary: "Show LSP server errors and health",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "root",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "<path>",
                    argument_required: true,
                    summary: "Diagnose LSP root for a file path",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "restart",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "server-key",
                    argument_required: true,
                    summary: "Restart an LSP server",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "stop",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "server-key",
                    argument_required: true,
                    summary: "Stop one LSP server in the active session workspace",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "cache status",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    summary: "Show LSP semantic cache status and stats",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "cache clear",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    summary: "Clear the active session workspace's LSP semantic cache",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "context diagnostics",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    summary: "Show LSP context diagnostics for a file path",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "repair local",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "<path[:line]>",
                    argument_required: true,
                    summary: "Repair localized issue",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "review file",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "<path>",
                    argument_required: true,
                    summary: "Semantic review of a file",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "impact",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "<path:line:col>",
                    argument_required: true,
                    summary: "Impact analysis for a symbol",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "repair test",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "<test-file> [failure-text]",
                    argument_required: true,
                    summary: "Test failure repair",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "interface",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "<path[:symbol]>",
                    argument_required: true,
                    summary: "API boundary review",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "repair cross",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "<primary> [related...]",
                    argument_required: true,
                    summary: "Cross-file repair context",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "call-neighbors",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "<path:line:col> [incoming|outgoing|both]",
                    argument_required: true,
                    summary: "Call neighborhood",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
            ],
        },
        CommandDescriptor {
            command_id: "nodes",
            name: "/nodes",
            aliases: &[],
            description: "Show remote Eggwork node host telemetry",
            category: CommandCategory::System,
            domain: CommandDomain::System,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "review",
            name: "/review-change",
            aliases: &["/preview-review"],
            description: "Review a pending change, the working-tree patch, or the changed files (args: [patch [path]] | files | <preview-id>)",
            category: CommandCategory::System,
            domain: CommandDomain::GitReview,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "<preview-id>",
                    argument_required: true,
                    summary: "Review a pending agent change before applying it",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                // Filled from the retired `diff` id. The daemon reads the
                // working tree against HEAD, and the empty argument is the
                // whole tree, so the path is optional.
                CommandForm {
                    form: "patch",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "[path]",
                    argument_required: false,
                    summary: "Show the working-tree change as a patch",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                // Filled from the `Dialog::Review` composer row, which was
                // outside the catalog guard. A command with forms of both
                // kinds carries its default form's kind (see
                // CommandDescriptor::kind).
                CommandForm {
                    form: "files",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    summary: "Review the files this change touched",
                    capability: None,
                    argument_source: None,
                },
            ],
        },
        CommandDescriptor {
            command_id: "tool",
            name: "/tool",
            aliases: &[],
            description: "Tool diagnostics (/tool backends|contracts)",
            category: CommandCategory::System,
            domain: CommandDomain::Provider,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "backends | contracts",
                    argument_required: true,
                    summary: "List /tool's verbs; the bare form performs no effect",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "backends",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    summary: "Show resolved backend for each model-facing tool (Native / MCP / Builtin / Disabled)",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "contracts",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    summary: "Show tool contract diagnostics",
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "security_review",
            name: "/security-review",
            aliases: &[],
            description: "Security review of changed files (args: [show [run-id]] | cancel | [--changed] [--base <ref>] [--json] [--prompts-only] [--findings-only] [--no-content] [--no-filename] [--max-findings N] [--max-prompts N] [--enrich] [--panel])",
            category: CommandCategory::Agent,
            domain: CommandDomain::Agent,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "[--changed] [--base <ref>] [--json] [--prompts-only] [--findings-only] [--no-content] [--no-filename] [--max-findings N] [--max-prompts N] [--enrich] [--panel]",
                    argument_required: true,
                    summary: "Security review of changed files",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                // Filled from the retired `security_review_show` id.
                CommandForm {
                    form: "show",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "[run-id]",
                    argument_required: false,
                    summary: "Reopen the latest security review result panel (no rerun)",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                // Filled from the retired `security_review_cancel` id.
                CommandForm {
                    form: "cancel",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    summary: "Cancel an in-flight security review",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
            ],
        },
        CommandDescriptor {
            command_id: "shell",
            name: "/shell",
            aliases: &[],
            description: "Inspect recent shell commands (/shell list, show, expand, kill)",
            category: CommandCategory::System,
            domain: CommandDomain::Execution,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "list",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    summary: "List recent shell commands",
                    capability: None,
                    argument_source: None,
                },
                CommandForm {
                    form: "show",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "<id|last>",
                    argument_required: true,
                    summary: "Show detailed info for a shell command",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "expand",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "<id|last> stdout|stderr [start..end]",
                    argument_required: true,
                    summary: "Expand raw shell output from projection handle",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "kill",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "<id|last>",
                    argument_required: true,
                    summary: "Kill a running shell command",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "rerun",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "<id|last>",
                    argument_required: true,
                    summary: "Re-run a shell command (args: <id|last>)",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
            ],
        },
        CommandDescriptor {
            command_id: "terminal",
            name: "/terminal",
            aliases: &["/term"],
            description: "Open an interactive terminal box, starting a shell if none is live (Shift+L docks it into the panel; args: [handle])",
            category: CommandCategory::System,
            domain: CommandDomain::Execution,
            kind: CommandKind::FrontendEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "attach",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "<handle>",
                    argument_required: true,
                    summary: "Attach to an interactive terminal",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "resume",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "[handle]",
                    argument_required: true,
                    summary: "Resume live terminal output after lag/resync",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "show",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "<handle>",
                    argument_required: true,
                    summary: "Show an interactive terminal",
                    capability: None,
                    argument_source: None,
                },
                CommandForm {
                    form: "focus",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "[handle]",
                    argument_required: true,
                    summary: "Focus an interactive terminal so keystrokes go to the process",
                    capability: None,
                    argument_source: None,
                },
                CommandForm {
                    form: "list",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    summary: "List interactive terminals in this project",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "send",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "<handle> <text>",
                    argument_required: true,
                    summary: "Send text to an interactive terminal (args: <handle> <text>)",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
            ],
        },
        CommandDescriptor {
            command_id: "plugin",
            name: "/plugin",
            aliases: &["/plugin-list", "/plugin-ls"],
            description: "List installed and built-in plugins (/plugin)",
            category: CommandCategory::System,
            domain: CommandDomain::System,
            kind: CommandKind::FrontendEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "disable",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "<plugin-id-or-name>",
                    argument_required: true,
                    summary: "Disable a plugin (args: <plugin-id-or-name>)",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "doctor",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "[plugin-id-or-name]",
                    argument_required: false,
                    summary: "Diagnose plugin configuration and runtime health (args: [plugin-id-or-name])",
                    capability: None,
                    argument_source: None,
                },
                CommandForm {
                    form: "enable",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "<plugin-id-or-name>",
                    argument_required: true,
                    summary: "Enable a plugin (args: <plugin-id-or-name>)",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "info",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "<plugin-id-or-name>",
                    argument_required: true,
                    summary: "Show plugin runtime, capabilities, trust, and diagnostics (args: <plugin-id-or-name>)",
                    capability: None,
                    argument_source: None,
                },
                CommandForm {
                    form: "install",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "<path>",
                    argument_required: true,
                    summary: "Install a plugin from a local path (args: <path>)",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "remove",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "<plugin-id-or-name>",
                    argument_required: true,
                    summary: "Remove a local installed plugin (args: <plugin-id-or-name>)",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
            ],
        },
        CommandDescriptor {
            command_id: "collaborators",
            name: "/collaborators",
            aliases: &["/presence"],
            description: "Show collaborators for the active project (/collaborators, /collaborators refresh)",
            category: CommandCategory::System,
            domain: CommandDomain::Collaboration,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
                // The presence panel's own effect.
                CommandForm {
                    form: "presence",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "<project-id>",
                    argument_required: true,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "team",
            name: "/team",
            aliases: &[],
            description: "Manage project team membership and chat access (/team, /team add <principal-id> <role>, /team revoke <principal-id> <rev>; LocalOwner: /team principals, /team token-create <principal-id> <label>)",
            category: CommandCategory::System,
            domain: CommandDomain::System,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "control",
            name: "/control",
            aliases: &[],
            description: "Inspect and hand off the active-turn controller (/control, /control request [message], /control transfer <principal-id> <revision> [--reason <text>], /control release <revision>, /control takeover <revision> <reason>)",
            category: CommandCategory::Session,
            domain: CommandDomain::Session,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "observe",
            name: "/observe",
            aliases: &["/watch"],
            description: "Follow another session read-only (/observe <session-id>)",
            category: CommandCategory::System,
            domain: CommandDomain::Collaboration,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "<session-id>",
                    argument_required: true,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "stop_observing",
            name: "/stop-observing",
            aliases: &["/unwatch"],
            description: "Stop following the observed session",
            category: CommandCategory::System,
            domain: CommandDomain::Collaboration,
            kind: CommandKind::DaemonEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "panels",
            name: "/panels",
            aliases: &["/panel", "/panel-manager"],
            description: "Open the side-panel manager: pick which panel the side column holds and bind its Ctrl+digit hotkey (hotkey Shift+S in Normal mode)",
            category: CommandCategory::System,
            domain: CommandDomain::System,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "git",
            name: "/git",
            aliases: &[],
            description: "Open the Git panel, or run one of its forms: changes, history, diff, stage, unstage, commit, push",
            category: CommandCategory::System,
            domain: CommandDomain::GitReview,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "changes | history | diff | stage | unstage | commit | push",
                    argument_required: false,
                    summary: "Open the Git panel",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "changes",
                    kind: CommandKind::FrontendEffect,
                    summary: "Show working-tree changes in the Git panel",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "history",
                    kind: CommandKind::FrontendEffect,
                    summary: "Show commit history in the Git panel",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "diff",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "[path]",
                    summary: "Open the diff for one working-tree path or the whole tree",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "stage",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "<path>",
                    argument_required: true,
                    summary: "Stage one working-tree path",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "unstage",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "<path>",
                    argument_required: true,
                    summary: "Unstage one path",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "commit",
                    kind: CommandKind::FrontendEffect,
                    summary: "Open the commit preview for the checked paths",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "push",
                    kind: CommandKind::FrontendEffect,
                    summary: "Open the push options box",
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "debug",
            name: "/debug",
            aliases: &[],
            description: "Open the Debug panel, or run one of its forms: launch, attach, sessions, continue, pause, next, step-in, step-out, stop, breakpoints, threads, stack, variables, watch, console, adapters, configs",
            category: CommandCategory::System,
            domain: CommandDomain::Diagnostics,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "launch | attach | sessions | continue | pause | next | step-in | step-out | stop | breakpoints | threads | stack | variables | watch | console | adapters | configs",
                    argument_required: false,
                    summary: "Open the Debug panel",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "launch",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "[label]",
                    summary: "Launch a debug configuration",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "attach",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "[label]",
                    summary: "Attach to a debug target",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "sessions",
                    kind: CommandKind::FrontendEffect,
                    summary: "List debug sessions",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "continue",
                    kind: CommandKind::FrontendEffect,
                    summary: "Continue the active debug session",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "pause",
                    kind: CommandKind::FrontendEffect,
                    summary: "Pause the active debug session",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "next",
                    kind: CommandKind::FrontendEffect,
                    summary: "Step over in the active debug session",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "step-in",
                    kind: CommandKind::FrontendEffect,
                    summary: "Step into the active debug session",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "step-out",
                    kind: CommandKind::FrontendEffect,
                    summary: "Step out of the active debug session",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "stop",
                    kind: CommandKind::FrontendEffect,
                    summary: "Stop the active debug session",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "breakpoints",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "[file] [line]",
                    summary: "List stored breakpoints or toggle one",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "threads",
                    kind: CommandKind::FrontendEffect,
                    summary: "List threads for the active debug session",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "stack",
                    kind: CommandKind::FrontendEffect,
                    summary: "Show the call stack for the selected thread",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "variables",
                    kind: CommandKind::FrontendEffect,
                    summary: "Show scopes and variables for the selected frame",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "watch",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "<expr>",
                    argument_required: true,
                    summary: "Evaluate a watch expression",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "console",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "[command]",
                    summary: "Show console output or send a console command",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "adapters",
                    kind: CommandKind::FrontendEffect,
                    summary: "List debug adapters",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "configs",
                    kind: CommandKind::FrontendEffect,
                    summary: "List debug configurations",
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "chat",
            name: "/chat",
            aliases: &[],
            description: "Show project chat for the active project (/chat)",
            category: CommandCategory::System,
            domain: CommandDomain::Collaboration,
            kind: CommandKind::FrontendEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "",
                    argument_required: false,
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "actions",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "[message-id]",
                    argument_required: true,
                    summary: "List structured chat actions for the active channel",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "history",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    summary: "Reload the project chat window",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "read",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    summary: "Mark project chat as read up to the newest message",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "send",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "<text>",
                    argument_required: true,
                    summary: "Send a chat message to the active project",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
                CommandForm {
                    form: "sync",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    summary: "Incrementally sync project chat from the cached cursor",
                    capability: Some(CommandCapability::CommandExecute),
                    argument_source: None,
                },
            ],
        },
        CommandDescriptor {
            command_id: "edit",
            name: "/edit",
            aliases: &[],
            description: "Durable edit checkpoints (/edit undo|reapply|checkpoints [checkpoint-id])",
            category: CommandCategory::Session,
            domain: CommandDomain::Session,
            kind: CommandKind::FrontendEffect,
            capability: Some(CommandCapability::CommandExecute),
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "undo | reapply | checkpoints",
                    argument_required: true,
                    summary: "List /edit's verbs; the bare form performs no effect",
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "undo",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "[checkpoint-id]",
                    argument_required: true,
                    summary: "Undo the latest durable edit checkpoint (args: [checkpoint-id])",
                    capability: Some(CommandCapability::CommandExecute),
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "reapply",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "[checkpoint-id]",
                    argument_required: true,
                    summary: "Reapply the latest undone edit checkpoint (args: [checkpoint-id])",
                    capability: Some(CommandCapability::CommandExecute),
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "checkpoints",
                    kind: CommandKind::DaemonEffect,
                    argument_hint: "",
                    argument_required: false,
                    summary: "List durable edit checkpoints",
                    capability: Some(CommandCapability::CommandExecute),
                    ..CommandForm::DEFAULT
                },
            ],
        },
        CommandDescriptor {
            command_id: "worktree",
            name: "/worktree",
            aliases: &[],
            description: "Manage, create and switch between this project's worktrees (/worktree)",
            category: CommandCategory::System,
            domain: CommandDomain::System,
            kind: CommandKind::FrontendEffect,
            capability: None,
            forms: &[
                CommandForm {
                    form: "",
                    kind: CommandKind::FrontendEffect,
                    // AC: the hint is what makes this form *accept* an
                    // argument without requiring one. `/worktree` alone
                    // opens the picker; `/worktree <name>` switches.
                    argument_hint: "<name>",
                    summary: "Switch to a worktree of the current project",
                    argument_source: Some(ArgumentSource::WorktreeNames),
                    ..CommandForm::DEFAULT
                },
                CommandForm {
                    form: "new",
                    kind: CommandKind::FrontendEffect,
                    argument_hint: "<name>",
                    summary: "Create a worktree and switch to it",
                    ..CommandForm::DEFAULT
                },
            ],
        },
    ],
};

/// The daemon's command catalog. This is the single definition of what
/// commands exist; no frontend compiles a second list.
pub fn the_catalog() -> &'static CommandCatalog {
    &THE_CATALOG
}

/// The catalog's current version.
pub fn catalog_version() -> u64 {
    THE_CATALOG.version
}

/// Look one command up by its stable identity.
pub fn find_by_command_id(command_id: &str) -> Option<&'static CommandDescriptor> {
    THE_CATALOG
        .commands
        .iter()
        .find(|command| command.command_id == command_id)
}

/// Look one command up by its canonical name or by any of its aliases.
pub fn find_by_name_or_alias(name: &str) -> Option<&'static CommandDescriptor> {
    THE_CATALOG
        .commands
        .iter()
        .find(|command| command.name == name || command.aliases.contains(&name))
}

/// Every form in the catalog.
pub fn catalog_forms() -> impl Iterator<Item = (&'static CommandDescriptor, &'static CommandForm)> {
    THE_CATALOG
        .commands
        .iter()
        .flat_map(|command| command.forms.iter().map(move |form| (command, form)))
}

/// The number of forms in the catalog.
pub fn catalog_form_count() -> usize {
    catalog_forms().count()
}

/// The number of daemon-effect forms in the catalog.
pub fn daemon_effect_form_count() -> usize {
    catalog_forms()
        .filter(|(_, form)| form.kind == CommandKind::DaemonEffect)
        .count()
}

/// The number of frontend-effect forms in the catalog.
pub fn frontend_effect_form_count() -> usize {
    catalog_forms()
        .filter(|(_, form)| form.kind == CommandKind::FrontendEffect)
        .count()
}

fn form_path_tokens(path: &str) -> Vec<&str> {
    path.split_whitespace().collect()
}

fn same_form_path(left: &str, right: &str) -> bool {
    let left = form_path_tokens(left);
    let right = form_path_tokens(right);
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(left, right)| left.eq_ignore_ascii_case(right))
}

fn is_form_path_prefix(shorter: &str, longer: &str) -> bool {
    let shorter = form_path_tokens(shorter);
    let longer = form_path_tokens(longer);
    shorter.len() < longer.len()
        && shorter
            .iter()
            .zip(longer)
            .all(|(shorter, longer)| shorter.eq_ignore_ascii_case(longer))
}

/// Check the catalog against its own bounds.
///
/// The bounds are enforced server-side: an over-bound catalog is refused
/// with a typed reason, never truncated silently.
pub fn check_catalog_bounds(catalog: &CommandCatalog) -> Result<(), CatalogBoundError> {
    if catalog.commands.len() > bounds::MAX_COMMANDS {
        return Err(CatalogBoundError::TooManyCommands {
            count: catalog.commands.len(),
        });
    }
    let forms = catalog
        .commands
        .iter()
        .map(|command| command.forms.len())
        .sum::<usize>();
    if forms > bounds::MAX_FORMS {
        return Err(CatalogBoundError::TooManyForms { count: forms });
    }
    for command in catalog.commands {
        if command.forms.len() > bounds::MAX_FORMS_PER_COMMAND {
            return Err(CatalogBoundError::TooManyForms {
                count: command.forms.len(),
            });
        }
        if command.command_id.len() > bounds::MAX_COMMAND_ID_BYTES {
            return Err(CatalogBoundError::TooLarge {
                bytes: command.command_id.len(),
            });
        }
        if command.description.len() > bounds::MAX_DESCRIPTION_BYTES {
            return Err(CatalogBoundError::TooLarge {
                bytes: command.description.len(),
            });
        }
        if command.aliases.len() > bounds::MAX_ALIASES {
            return Err(CatalogBoundError::TooManyCommands {
                count: command.aliases.len(),
            });
        }
        for (index, form) in command.forms.iter().enumerate() {
            if command.forms[..index]
                .iter()
                .any(|previous| same_form_path(previous.form, form.form))
            {
                return Err(CatalogBoundError::DuplicateFormPath {
                    command_id: command.command_id,
                    form_path: form.form,
                });
            }
        }
        for shorter in command.forms {
            if shorter.form.trim().is_empty() {
                // The empty path is the command itself and may have children.
                continue;
            }
            for longer in command.forms {
                // An argument-free form can be deliberately declared as an intermediate node.
                if is_form_path_prefix(shorter.form, longer.form) && shorter.argument_required {
                    return Err(CatalogBoundError::FormPathPrefixCollision {
                        command_id: command.command_id,
                        shorter_form: shorter.form,
                        longer_form: longer.form,
                    });
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_skill_form_allows_catalogue_listing() {
        let skill = find_by_command_id("skill").expect("/skill is catalogued");
        let bare = skill
            .forms
            .iter()
            .find(|form| form.form.is_empty())
            .expect("/skill has a bare form");

        assert_eq!(bare.argument_hint, "[name]");
        assert!(!bare.argument_required);
    }

    /// The seventeen `/lsp` operations are forms of one identity, and
    /// each form speaks for itself — the composer lists forms by their own
    /// summary, so a form without one advertises what it cannot describe.
    #[test]
    fn the_lsp_operations_are_seventeen_forms_of_one_identity() {
        let command = find_by_command_id("lsp").expect("/lsp must stay catalogued");
        assert_eq!(
            command.forms.len(),
            17,
            "the fold names seventeen operations"
        );
        assert_eq!(
            command.forms.len(),
            command
                .forms
                .iter()
                .map(|form| form.form)
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            "every form path must be distinct, or two operations share a spelling"
        );
        for form in command.forms {
            assert!(!form.form.trim().is_empty(), "a form needs a path");
            assert!(
                !form.summary.trim().is_empty(),
                "/lsp {} needs a summary for the form list",
                form.form
            );
            assert_eq!(
                form.kind,
                CommandKind::DaemonEffect,
                "/lsp {} must execute in the daemon",
                form.form
            );
        }
    }

    #[test]
    fn retired_leaf_commands_are_forms_of_their_eight_families() {
        let folds = [
            ("memory_search", "memory", "search"),
            ("memory_remember", "memory", "remember"),
            ("chat_read", "chat", "read"),
            ("chat_send", "chat", "send"),
            ("terminal_list", "terminal", "list"),
            ("terminal_send", "terminal", "send"),
            ("shell_rerun", "shell", "rerun"),
            ("plugin_disable", "plugin", "disable"),
            ("plugin_enable", "plugin", "enable"),
            ("plugin_install", "plugin", "install"),
            ("plugin_remove", "plugin", "remove"),
            ("plugin_info", "plugin", "info"),
            ("plugin_doctor", "plugin", "doctor"),
            ("research_open", "research", "open"),
            ("research_runs", "research", "runs"),
            ("research_show", "research", "show"),
            ("skill_promote", "skill", "promote"),
            ("skill_proposal", "skill", "proposal"),
            ("skill_proposals", "skill", "proposals"),
            ("habit_dismiss", "habit", "dismiss"),
        ];
        assert_eq!(folds.len(), 20);
        for (retired, family_id, form_path) in folds {
            assert!(
                find_by_command_id(retired).is_none(),
                "{retired} is retired"
            );
            let family = find_by_command_id(family_id)
                .unwrap_or_else(|| panic!("{family_id} is the surviving family"));
            assert!(
                family.forms.iter().any(|form| form.form == form_path),
                "{family_id}/{form_path} replaces {retired}"
            );
        }
        for (retired, family_id, name) in [
            ("plugins", "plugin", "/plugin"),
            ("skills", "skill", "/skill"),
            ("habits", "habit", "/habit"),
        ] {
            assert!(
                find_by_command_id(retired).is_none(),
                "{retired} was renamed"
            );
            assert_eq!(find_by_command_id(family_id).unwrap().name, name);
        }
    }

    #[test]
    fn folded_families_have_the_declared_form_shapes() {
        let families: &[(&str, &[&str])] = &[
            (
                "memory",
                &["", "list", "forget", "consolidate", "search", "remember"],
            ),
            ("chat", &["", "actions", "history", "sync", "read", "send"]),
            (
                "terminal",
                &["", "attach", "resume", "show", "focus", "list", "send"],
            ),
            ("shell", &["list", "show", "expand", "kill", "rerun"]),
            (
                "plugin",
                &[
                    "", "disable", "doctor", "enable", "info", "install", "remove",
                ],
            ),
            ("research", &["", "open", "runs", "show"]),
            ("skill", &["", "promote", "proposal", "proposals"]),
            ("habit", &["", "dismiss"]),
        ];
        for (family_id, expected) in families {
            let family = find_by_command_id(family_id)
                .unwrap_or_else(|| panic!("{family_id} must be catalogued"));
            let actual = family
                .forms
                .iter()
                .map(|form| form.form)
                .collect::<std::collections::BTreeSet<_>>();
            let expected = expected
                .iter()
                .copied()
                .collect::<std::collections::BTreeSet<_>>();
            assert_eq!(actual, expected, "{family_id} has exactly its family forms");
        }
    }

    #[test]
    fn mixed_kind_families_keep_kind_and_capability_on_each_form() {
        let families: &[(&str, &[(&str, CommandKind)])] = &[
            (
                "plugin",
                &[
                    ("", CommandKind::FrontendEffect),
                    ("disable", CommandKind::DaemonEffect),
                    ("doctor", CommandKind::FrontendEffect),
                    ("enable", CommandKind::DaemonEffect),
                    ("info", CommandKind::FrontendEffect),
                    ("install", CommandKind::DaemonEffect),
                    ("remove", CommandKind::DaemonEffect),
                ],
            ),
            (
                "skill",
                &[
                    ("", CommandKind::FrontendEffect),
                    ("promote", CommandKind::DaemonEffect),
                    ("proposal", CommandKind::DaemonEffect),
                    ("proposals", CommandKind::DaemonEffect),
                ],
            ),
            (
                "research",
                &[
                    ("", CommandKind::DaemonEffect),
                    ("open", CommandKind::FrontendEffect),
                    ("runs", CommandKind::FrontendEffect),
                    ("show", CommandKind::FrontendEffect),
                ],
            ),
        ];
        for (family_id, expected) in families {
            let family = find_by_command_id(family_id).unwrap();
            assert_eq!(family.kind, expected[0].1);
            for (path, kind) in *expected {
                let form = family.forms.iter().find(|form| form.form == *path).unwrap();
                assert_eq!(form.kind, *kind, "{family_id}/{path}");
                assert_eq!(
                    form.capability,
                    (*kind == CommandKind::DaemonEffect)
                        .then_some(CommandCapability::CommandExecute),
                    "{family_id}/{path} capability follows its own kind"
                );
            }
        }
    }

    fn bounds_test_catalog(forms: &'static [CommandForm]) -> &'static CommandCatalog {
        let commands: &'static [CommandDescriptor] = Box::leak(Box::new([CommandDescriptor {
            forms,
            ..THE_CATALOG.commands[0]
        }]));
        Box::leak(Box::new(CommandCatalog {
            version: 5,
            commands,
        }))
    }

    /// `/Edit` and `/tool` are **parents**, and their bare form is a
    /// placeholder — it requires an argument, so the composer refuses it and
    /// prints the verbs in `argument_hint`, and it names no capability of its
    /// own. The verbs beneath it carry the effect the retired spellings
    /// carried: `/edit`'s are the daemon's checkpoint operations, `/tool`'s are
    /// the frontend's two diagnostics.
    #[test]
    fn the_edit_and_tool_parents_are_placeholders_over_their_verbs() {
        let families: &[(&str, &[&str])] = &[
            ("edit", &["undo", "reapply", "checkpoints"]),
            ("tool", &["backends", "contracts"]),
        ];
        for (command_id, verbs) in families {
            let command = find_by_command_id(command_id)
                .unwrap_or_else(|| panic!("{command_id} must stay catalogued"));
            assert_eq!(
                command.forms.len(),
                verbs.len() + 1,
                "{command_id} declares its bare form and exactly its verbs"
            );
            let bare = command
                .forms
                .iter()
                .find(|form| form.form.is_empty())
                .unwrap_or_else(|| panic!("{command_id} declares its bare form"));
            assert_eq!(
                bare.kind,
                CommandKind::FrontendEffect,
                "{command_id} alone performs no effect"
            );
            assert!(
                bare.argument_required,
                "{command_id} alone must be refused, not accepted as a whole command"
            );
            assert_eq!(
                bare.capability, None,
                "{command_id} alone authorizes nothing"
            );
            for verb in *verbs {
                assert!(
                    bare.argument_hint.contains(verb),
                    "{command_id}'s refusal names {verb}, got {:?}",
                    bare.argument_hint
                );
                assert!(
                    command.forms.iter().any(|form| form.form == *verb),
                    "{command_id} declares the {verb} form"
                );
            }
        }

        // `/edit`'s verbs reach the daemon; `/tool`'s are frontend reads.
        let edit = find_by_command_id("edit").expect("/edit is catalogued");
        assert_eq!(edit.capability, Some(CommandCapability::CommandExecute));
        for verb in ["undo", "reapply", "checkpoints"] {
            let form = edit
                .forms
                .iter()
                .find(|form| form.form == verb)
                .expect("the verb is declared");
            assert_eq!(form.kind, CommandKind::DaemonEffect, "/edit {verb}");
            assert_eq!(
                form.capability,
                Some(CommandCapability::CommandExecute),
                "/edit {verb} is authorized by its own form"
            );
        }
        let tool = find_by_command_id("tool").expect("/tool is catalogued");
        assert_eq!(tool.capability, None, "/tool authorizes nothing");
        for verb in ["backends", "contracts"] {
            let form = tool
                .forms
                .iter()
                .find(|form| form.form == verb)
                .expect("the verb is declared");
            assert_eq!(form.kind, CommandKind::FrontendEffect, "/tool {verb}");
            assert_eq!(form.capability, None, "/tool {verb} is presentation only");
        }
    }

    /// The ten identities the two parents replace are gone. A retired
    /// **spelling** is the retirement manifest's business; a retired identity
    /// is this catalog's, and it must not be reachable by any name.
    #[test]
    fn the_ten_consolidated_identities_are_retired() {
        for retired in [
            "agent_select",
            "tests",
            "thinking",
            "task",
            "task_del",
            "edit_undo",
            "edit_reapply",
            "edit_checkpoints",
            "tool_backends",
            "tool_contracts",
        ] {
            assert!(
                find_by_command_id(retired).is_none(),
                "{retired} was replaced by a parent and its verb"
            );
        }
    }

    #[test]
    fn catalog_bounds_reject_duplicate_form_paths() {
        const FORMS: &[CommandForm] = &[
            CommandForm {
                form: "show",
                kind: CommandKind::DaemonEffect,
                argument_hint: "",
                argument_required: false,
                ..CommandForm::DEFAULT
            },
            CommandForm {
                form: "show",
                kind: CommandKind::DaemonEffect,
                argument_hint: "",
                argument_required: false,
                ..CommandForm::DEFAULT
            },
        ];
        assert!(matches!(
            check_catalog_bounds(bounds_test_catalog(FORMS)),
            Err(CatalogBoundError::DuplicateFormPath {
                command_id: "project_init",
                form_path: "show"
            })
        ));
    }

    #[test]
    fn catalog_bounds_reject_argument_taking_prefix_form() {
        const FORMS: &[CommandForm] = &[
            CommandForm {
                form: "preview",
                kind: CommandKind::DaemonEffect,
                argument_hint: "<id>",
                argument_required: true,
                ..CommandForm::DEFAULT
            },
            CommandForm {
                form: "preview apply",
                kind: CommandKind::DaemonEffect,
                argument_hint: "",
                argument_required: false,
                ..CommandForm::DEFAULT
            },
        ];
        assert!(matches!(
            check_catalog_bounds(bounds_test_catalog(FORMS)),
            Err(CatalogBoundError::FormPathPrefixCollision {
                command_id: "project_init",
                shorter_form: "preview",
                longer_form: "preview apply"
            })
        ));
    }

    #[test]
    fn catalog_bounds_allow_argument_free_intermediate_form() {
        const FORMS: &[CommandForm] = &[
            CommandForm {
                form: "preview",
                kind: CommandKind::DaemonEffect,
                argument_hint: "",
                argument_required: false,
                ..CommandForm::DEFAULT
            },
            CommandForm {
                form: "preview apply",
                kind: CommandKind::DaemonEffect,
                argument_hint: "",
                argument_required: false,
                ..CommandForm::DEFAULT
            },
        ];
        assert!(check_catalog_bounds(bounds_test_catalog(FORMS)).is_ok());
    }

    #[test]
    fn the_catalog_version_includes_retry_repos_ssh_git_and_debug() {
        assert_eq!(catalog_version(), 30);
    }

    #[test]
    fn debug_forms_are_frontend_effects_over_the_expected_paths() {
        let debug = find_by_command_id("debug").expect("/debug is catalogued");
        assert_eq!(debug.name, "/debug");
        assert_eq!(debug.kind, CommandKind::FrontendEffect);
        assert_eq!(debug.capability, None);
        let forms: std::collections::BTreeSet<_> =
            debug.forms.iter().map(|form| form.form).collect();
        let expected: std::collections::BTreeSet<_> = [
            "",
            "launch",
            "attach",
            "sessions",
            "continue",
            "pause",
            "next",
            "step-in",
            "step-out",
            "stop",
            "breakpoints",
            "threads",
            "stack",
            "variables",
            "watch",
            "console",
            "adapters",
            "configs",
        ]
        .into_iter()
        .collect();
        assert_eq!(forms, expected);
        for form in debug.forms {
            assert_eq!(form.kind, CommandKind::FrontendEffect);
            if form.form == "watch" {
                assert!(form.argument_required);
                assert_eq!(form.argument_hint, "<expr>");
            } else {
                assert!(
                    !form.argument_required,
                    "/debug {} takes no required argument",
                    form.form
                );
            }
        }
    }

    #[test]
    fn the_advisor_forms_split_between_the_frontend_and_the_daemon() {
        let advisor = find_by_command_id("advisor").expect("/advisor is catalogued");
        assert_eq!(advisor.kind, CommandKind::DaemonEffect);
        assert_eq!(advisor.capability, Some(CommandCapability::CommandExecute));
        assert_eq!(advisor.forms.len(), 5, "/advisor declares five forms");
        assert_eq!(
            advisor
                .forms
                .iter()
                .map(|form| form.form)
                .collect::<std::collections::BTreeSet<_>>(),
            ["", "on", "off", "model", "status"]
                .into_iter()
                .collect::<std::collections::BTreeSet<_>>(),
            "the bare form and the four verbs are one identity's forms"
        );
        let bare = advisor
            .forms
            .iter()
            .find(|form| form.form.is_empty())
            .expect("the bare form");
        assert_eq!(
            bare.kind,
            CommandKind::FrontendEffect,
            "bare /advisor opens the picker, which the frontend owns"
        );
        assert!(!bare.argument_required);
        for verb in ["on", "off", "status"] {
            let form = advisor
                .forms
                .iter()
                .find(|form| form.form == verb)
                .unwrap_or_else(|| panic!("/advisor {verb} is declared"));
            assert_eq!(form.kind, CommandKind::DaemonEffect, "/advisor {verb}");
            assert_eq!(
                form.capability,
                Some(CommandCapability::CommandExecute),
                "/advisor {verb} is authorized by its own form"
            );
            assert!(!form.argument_required, "/advisor {verb} takes no argument");
        }
        let model = advisor
            .forms
            .iter()
            .find(|form| form.form == "model")
            .expect("/advisor model is declared");
        assert_eq!(model.kind, CommandKind::DaemonEffect);
        assert!(model.argument_required, "/advisor model names the model");
        assert!(
            !model.argument_hint.trim().is_empty(),
            "the model form must name what it takes, got {:?}",
            model.argument_hint
        );
    }

    /// `/worktree` is the one form whose values the catalog cannot hold, so
    /// it declares where they come from instead (ADR-0077). The hint is what
    /// makes the form *accept* an argument: the bare spelling opens the
    /// picker, and requiring one would spend the bare spelling on the hint.
    #[test]
    fn the_worktree_form_declares_an_argument_source_and_still_accepts_bare() {
        let worktree = find_by_command_id("worktree").expect("the worktree command");
        let form = worktree
            .forms
            .iter()
            .find(|form| form.form.is_empty())
            .expect("the bare form");
        assert_eq!(form.argument_source, Some(ArgumentSource::WorktreeNames));
        assert_eq!(form.argument_hint, "<name>");
        assert!(
            !form.argument_required,
            "bare /worktree opens the picker, so the form cannot require an argument"
        );
        assert_eq!(worktree.kind, CommandKind::FrontendEffect);

        // `new` is a static form: it needs no runtime value, only an optional
        // name, so it declares no source of its own.
        let create = worktree
            .forms
            .iter()
            .find(|form| form.form == "new")
            .expect("the new form");
        assert_eq!(create.argument_source, None);
        assert_eq!(create.argument_hint, "<name>");
        assert!(
            !create.argument_required,
            "/worktree new takes a generated name when none is given"
        );
        assert_eq!(create.kind, CommandKind::FrontendEffect);

        // And the declaration is the only one: no other form names a source,
        // so an accidental copy is caught here rather than by a reader. The
        // snippet title forms declare one; add, import and export declare none.
        let mut declaring: Vec<(&str, &str)> = catalog_forms()
            .filter(|(_, form)| form.argument_source.is_some())
            .map(|(command, form)| (command.command_id, form.form))
            .collect();
        declaring.sort_unstable();
        assert_eq!(
            declaring,
            vec![
                ("snippet", ""),
                ("snippet", "delete"),
                ("snippet", "edit"),
                ("worktree", ""),
            ]
        );
    }

    #[test]
    fn snippet_catalog_declares_optional_title_sources() {
        let snippet = find_by_command_id("snippet").expect("/snippet is catalogued");
        assert_eq!(snippet.kind, CommandKind::FrontendEffect);
        assert_eq!(
            snippet
                .forms
                .iter()
                .map(|form| form.form)
                .collect::<std::collections::BTreeSet<_>>(),
            ["", "add", "delete", "edit", "export", "import"]
                .into_iter()
                .collect::<std::collections::BTreeSet<_>>()
        );
        for path in ["", "edit", "delete"] {
            let form = snippet
                .forms
                .iter()
                .find(|form| form.form == path)
                .expect("title-taking form");
            assert_eq!(form.argument_source, Some(ArgumentSource::SnippetTitles));
            assert_eq!(form.argument_hint, "<title>");
            assert!(!form.argument_required);
        }
        let add = snippet
            .forms
            .iter()
            .find(|form| form.form == "add")
            .expect("add form");
        assert_eq!(add.argument_source, None);
        assert_eq!(ArgumentSource::SnippetTitles.as_str(), "snippet_titles");
    }

    #[test]
    fn snippet_catalog_declares_import_and_export_paths() {
        let snippet = find_by_command_id("snippet").expect("/snippet is catalogued");
        for path in ["import", "export"] {
            let form = snippet
                .forms
                .iter()
                .find(|form| form.form == path)
                .unwrap_or_else(|| panic!("/snippet {path} is catalogued"));
            assert_eq!(form.kind, CommandKind::FrontendEffect);
            assert_eq!(form.argument_hint, "<path>");
            assert!(
                form.argument_required,
                "/snippet {path} is never invoked without a path, because it reads no default library"
            );
            assert_eq!(form.argument_source, None);
            assert!(
                !form.summary.is_empty(),
                "/snippet {path} carries a one-line hint"
            );
        }
    }
}
