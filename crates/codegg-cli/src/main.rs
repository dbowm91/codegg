#[cfg(feature = "server")]
mod client;
mod commands;

use clap::{Args, CommandFactory, FromArgMatches, Parser, Subcommand};
use clap_complete::{generate, Shell};
use codegg::agent;
use codegg::auth::AuthCli;
use codegg::config::paths;
use codegg::config::schema::Config;
use codegg::core::CoreClient;
use codegg::error::{AppError, ConfigError, StorageError};
use codegg::exec::{ExecInput, ExecMode};
use codegg::mcp;
use codegg::memory::MemoryStore;
use codegg::protocol::core::{CoreRequest, CoreResponse, RequestEnvelope};
use codegg::provider::{self, ProviderRegistry};
use codegg::session::{MessageStore, Session, SessionStore};
use codegg::skills::SkillIndex;
use codegg::storage;
use codegg::upgrade;
use codegg_tui as tui;
use commands::completions::*;
use commands::config::*;
use commands::daemon::*;
use commands::doctor::*;
use commands::edit::*;
use commands::exec::*;
use commands::launch::*;
use commands::providers::*;
use commands::remote_auth::*;
use commands::research::*;
use commands::sessions::*;
use commands::tool_advisor::*;
use serde::{Deserialize, Serialize};
use std::env;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tracing_subscriber::util::SubscriberInitExt;

fn initialize_memory_store() -> Option<Arc<MemoryStore>> {
    match MemoryStore::new() {
        Ok(store) => Some(Arc::new(store)),
        Err(error) => {
            tracing::warn!(%error, "Failed to initialize memory store; continuing without persistent memory");
            None
        }
    }
}

// Shared execution-policy flags for root one-shot mode and `exec`.
//
// Both spellings resolve through the single
// `codegg::policy_surface::resolve_cli_policy` validation authority:
// `--yolo` is an exact alias for `--approval-mode yolo` and combining it
// with a different explicit mode is rejected. When no flag is given the
// root one-shot path keeps the stored preference (or built-in default)
// while `exec` keeps its legacy permissive behavior; explicit modes map
// to the same daemon policy contract in both.
//
// (Plain comments, not doc comments: Clap renders a flattened `Args`
// struct's doc comment as a help header, which would displace `about`.)
#[derive(Args, Clone, Debug, Default)]
struct ExecutionPolicyArgs {
    /// Approval mode for this invocation (interactive, automatic, yolo).
    /// Maps to the same daemon policy contract as the TUI approval
    /// selector. `--yolo` is an exact alias for `--approval-mode yolo`.
    #[arg(long = "approval-mode", value_name = "MODE")]
    approval_mode: Option<String>,

    /// Sandbox profile for this invocation (read-only, workspace-write,
    /// full-host). Orthogonal to `--approval-mode`: automatic modes never
    /// imply full-host access.
    #[arg(long = "sandbox", value_name = "PROFILE")]
    sandbox: Option<String>,

    /// Autonomous execution without approval prompts. Exact alias for
    /// `--approval-mode yolo` (conflicts with a different explicit mode).
    /// Sandbox containment still applies unless `--sandbox full-host` is
    /// also given.
    #[arg(long = "yolo")]
    yolo: bool,
}

impl ExecutionPolicyArgs {
    fn resolve(&self) -> Result<Option<codegg::policy_surface::CliPolicyOverride>, String> {
        codegg::policy_surface::resolve_cli_policy(
            self.approval_mode.as_deref(),
            self.sandbox.as_deref(),
            self.yolo,
        )
    }
}

/// Canonical `--format text|json` output selection shared by root one-shot
/// mode and `exec`.
fn resolve_output_format(format: OutputFormat, json_output: bool) -> OutputFormat {
    if json_output || matches!(format, OutputFormat::Json) {
        OutputFormat::Json
    } else {
        OutputFormat::Text
    }
}

fn merge_cli_policy_overrides(
    root: Option<codegg::policy_surface::CliPolicyOverride>,
    command: Option<codegg::policy_surface::CliPolicyOverride>,
) -> Result<Option<codegg::policy_surface::CliPolicyOverride>, String> {
    use codegg::policy_surface::CliPolicyOverride;
    match (root, command) {
        (None, None) => Ok(None),
        (Some(policy), None) | (None, Some(policy)) => Ok(Some(policy)),
        (Some(root), Some(command)) => {
            let approval_mode = match (root.approval_mode, command.approval_mode) {
                (Some(left), Some(right)) if left != right => {
                    return Err("top-level and ACP approval mode flags conflict".to_string());
                }
                (Some(value), _) | (_, Some(value)) => Some(value),
                (None, None) => None,
            };
            let sandbox_profile = match (root.sandbox_profile, command.sandbox_profile) {
                (Some(left), Some(right)) if left != right => {
                    return Err("top-level and ACP sandbox flags conflict".to_string());
                }
                (Some(value), _) | (_, Some(value)) => Some(value),
                (None, None) => None,
            };
            Ok(Some(CliPolicyOverride {
                approval_mode,
                sandbox_profile,
            }))
        }
    }
}

/// Clap log-level mapping for `-v` counting.
///
/// Documented and tested exactly: no flag warns, `-v` informs, `-vv`
/// debugs, `-vvv` and above traces.
fn verbosity_log_level(verbose: u8) -> &'static str {
    match verbose {
        0 => "warn",
        1 => "info",
        2 => "debug",
        _ => "trace",
    }
}

/// Feature-gated root examples: the default build must not advertise the
/// `server`-gated `server` / remote `attach` commands. Applied at runtime
/// (and to generated completions) because Clap `after_help` is a static
/// attribute; every example below names a command that exists in the
/// compiled feature set.
#[cfg(feature = "server")]
fn root_after_help() -> &'static str {
    r#"EXAMPLES:
    # Start a new session
    codegg

    # Resume last session
    codegg -c

    # Use specific model
    codegg -m claude-sonnet-4-20250514

    # Run a single prompt
    codegg --run "Hello, write a hello world program"

    # List available models
    codegg models

    # List models from specific provider
    codegg models -p anthropic

    # Diagnose a subsystem
    codegg doctor search

    # Manage the core daemon
    codegg daemon status

    # Attach to remote server (requires the `server` feature build)
    codegg attach http://localhost:3000 --token YOUR_TOKEN

    # Start server (requires the `server` feature build)
    codegg server --host 0.0.0.0 --port 8080"#
}

/// Feature-gated root examples: the default build must not advertise the
/// `server`-gated `server` / remote `attach` commands. Applied at runtime
/// (and to generated completions) because Clap `after_help` is a static
/// attribute; every example below names a command that exists in the
/// compiled feature set.
#[cfg(not(feature = "server"))]
fn root_after_help() -> &'static str {
    r#"EXAMPLES:
    # Start a new session
    codegg

    # Resume last session
    codegg -c

    # Use specific model
    codegg -m claude-sonnet-4-20250514

    # Run a single prompt
    codegg --run "Hello, write a hello world program"

    # List available models
    codegg models

    # List models from specific provider
    codegg models -p anthropic

    # Diagnose a subsystem
    codegg doctor search

    # Manage the core daemon
    codegg daemon status"#
}

#[derive(Parser, Clone, Debug)]
#[command(
    name = "codegg",
    version,
    about = "CodeGG, the Rust-native AI coding agent for terminal workflows"
)]
struct Cli {
    /// Resume last session
    #[arg(long, short = 'c', conflicts_with_all = ["session", "fork", "no_session"])]
    continue_session: bool,

    /// Open specific session
    #[arg(long, short = 's', conflicts_with_all = ["continue_session", "fork", "no_session"])]
    session: Option<String>,

    /// Override model
    #[arg(long, short = 'm')]
    model: Option<String>,

    #[command(flatten)]
    policy: ExecutionPolicyArgs,

    /// Override agent
    #[arg(long, short = 'a')]
    agent: Option<String>,

    /// Ephemeral session (no persistence)
    #[arg(long, conflicts_with_all = ["continue_session", "session", "fork"])]
    no_session: bool,

    /// Fork a session
    #[arg(long, conflicts_with_all = ["continue_session", "session", "no_session"])]
    fork: Option<String>,

    /// Run a single prompt and exit
    #[arg(long, short = 'p')]
    run: Option<String>,

    /// Output format for one-shot mode (text, json).
    /// Canonical spelling is `--format`; `--output-format` is retained
    /// as a compatibility alias.
    #[arg(
        long = "format",
        alias = "output-format",
        short = 'f',
        default_value = "text"
    )]
    output_format: OutputFormat,

    /// Hide status messages in non-interactive mode
    #[arg(long, short = 'q')]
    quiet: bool,

    /// Set the working directory before startup; must exist.
    #[arg(long = "cwd", value_name = "DIRECTORY")]
    cwd: Option<PathBuf>,

    /// Enable verbose output (no flag: warn; -v: info; -vv: debug;
    /// -vvv and above: trace)
    #[arg(long, short = 'v', action = clap::ArgAction::Count)]
    verbose: u8,

    /// Core transport mode for TUI: inproc or stdio
    ///
    /// DEPRECATED: prefer `--standalone` (in-process) or `--stdio` (subprocess).
    /// The singleton daemon is the default for ordinary TUI startup.
    /// `socket` is still honored for explicit attach. Hidden from normal
    /// help; see `architecture/core.md` for the transport model.
    #[arg(long = "core-transport", value_enum, hide = true)]
    core_transport: Option<CoreTransport>,

    /// Run the core in-process without contacting the singleton daemon.
    /// Visible non-production mode; global scheduling is not available.
    /// Mutually exclusive with `--core-transport socket|stdio`.
    #[arg(long = "standalone")]
    standalone: bool,

    /// Spawn a `core-stdio` subprocess and exchange JSONL over stdio.
    /// Compatibility/testing mode; treated as standalone (does not touch
    /// the singleton lock). Hidden from normal help; see
    /// `architecture/core.md`.
    #[arg(long = "stdio", hide = true)]
    stdio: bool,

    /// Core transport endpoint (required for socket mode), e.g. unix:///tmp/codegg-core.sock or npipe://codegg-core
    /// Hidden from normal help; see `architecture/core.md`.
    #[arg(long = "core-endpoint", hide = true)]
    core_endpoint: Option<String>,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand, Clone, Debug)]
enum BrowserCommand {
    #[command(about = "Install the verified managed browser binary.")]
    Install,
    #[command(about = "Show configured, system, and managed browser candidates.")]
    Status,
}

#[derive(Subcommand, Clone, Debug)]
enum ConnectionsCommand {
    /// Import the provider connections that predate the configuration file
    Import {
        /// Report what the import would take, without writing anything
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Clone, Debug)]
enum Commands {
    /// Run offline tool-selection advisor benchmarks and diagnostics
    ToolAdvisor {
        #[command(subcommand)]
        command: ToolAdvisorCommand,
    },
    /// List available providers
    Providers,
    /// Manage the provider connections declared in the configuration file
    Connections {
        #[command(subcommand)]
        command: ConnectionsCommand,
    },
    /// List available models
    Models {
        /// Filter by provider
        #[arg(long, short = 'p')]
        provider: Option<String>,
    },
    /// List sessions
    Sessions {
        /// Show archived sessions
        #[arg(long)]
        archived: bool,
    },
    /// View a specific session
    Session {
        /// Session ID
        id: String,
    },
    /// Launch a session in an isolated worktree
    ///
    /// Starts a new session, or forks an existing one, in a managed
    /// checkout. The launch is durable and idempotent: a retry with the
    /// same `--idempotency-key` converges on the original launch instead
    /// of allocating a second checkout.
    Launch {
        /// The project to launch in
        #[arg(long)]
        project: String,
        /// Fork this session instead of starting a new one
        #[arg(long)]
        fork: Option<String>,
        /// Placement: `new` for a fresh managed checkout, or a worktree id
        #[arg(long, default_value = "new")]
        worktree: String,
        /// Base branch or tag the new checkout is created from
        #[arg(long)]
        base: Option<String>,
        /// Target branch for the new checkout
        #[arg(long)]
        branch: Option<String>,
        /// Idempotency key. A retry with the same key converges.
        #[arg(long)]
        idempotency_key: Option<String>,
    },
    /// Export a session to JSON
    Export {
        /// Session ID
        id: String,
        /// Output file path
        #[arg(long, short = 'o')]
        output: Option<String>,
    },
    /// Import a session from JSON
    Import {
        /// Input file path
        file: String,
    },
    /// Upgrade codegg to latest version
    Upgrade,
    #[command(about = "Install or inspect the managed browser runtime.")]
    Browser {
        #[command(subcommand)]
        command: BrowserCommand,
    },
    /// Start the HTTP server
    #[cfg(feature = "server")]
    Server {
        /// Host to bind to
        #[arg(long, default_value = "127.0.0.1")]
        host: String,
        /// Port to bind to
        #[arg(long, short = 'p')]
        port: Option<u16>,
        /// Construct an independent core for the server instead of
        /// proxying to the singleton daemon. Visible non-production mode.
        #[arg(long = "standalone-core")]
        standalone_core: bool,
    },
    /// Attach to a remote codegg server
    #[cfg(feature = "server")]
    Attach {
        /// Server URL (e.g. http://localhost:3000)
        url: String,
        /// Authentication token
        #[arg(long)]
        token: Option<String>,
    },
    /// Validate configuration files
    Validate {
        /// Path to config file (default: auto-detect)
        #[arg(long)]
        config: Option<String>,
    },
    /// Open the configuration file in $EDITOR (creating it if missing)
    Edit {
        /// Path to config file (default: the global config)
        #[arg(long)]
        config: Option<String>,

        /// Edit the project-local config (.codegg/codegg.jsonc) instead
        #[arg(long, conflicts_with = "config")]
        project: bool,

        /// Override the editor instead of resolving $VISUAL/$EDITOR
        #[arg(long)]
        editor: Option<String>,
    },
    /// Execute a prompt in non-interactive mode (CI/CD)
    Exec {
        /// JSON input with prompt, model, and agent
        #[arg(long)]
        json: Option<String>,

        /// Input file (reads from stdin if not specified)
        #[arg(long)]
        file: Option<String>,

        /// Output format (text, json). Canonical spelling is `--format`;
        /// `--json-output` is retained as a compatibility alias and also
        /// selects JSON output when given.
        #[arg(long = "format", value_enum)]
        format: Option<OutputFormat>,

        /// Output JSON format (compatibility alias for `--format json`)
        #[arg(long, short = 'j')]
        json_output: bool,

        /// Suppress log messages
        #[arg(long, short = 'q')]
        quiet: bool,

        /// Resume existing session
        #[arg(long, short = 's')]
        session: Option<String>,

        #[command(flatten)]
        policy: ExecutionPolicyArgs,
    },
    /// Generate shell completions
    Completions {
        /// Shell to generate completions for (bash, zsh, fish, powershell)
        #[arg(value_enum)]
        shell: clap_complete::Shell,
        /// Output directory; must already exist. Writes to stdout when omitted.
        #[arg(long, short = 'o')]
        output: Option<String>,
    },
    /// Manage MCP servers (add, list, remove, enable, debug)
    Mcp {
        #[command(subcommand)]
        command: mcp::cli::McpCommand,
    },
    /// Diagnose or explicitly trust an SSH host (local only; no remote CodeGG process)
    Remote {
        #[command(subcommand)]
        command: RemoteCommand,
    },
    /// Run a deep research query
    Research {
        /// The research question
        question: String,
        /// Research mode
        #[arg(long, default_value = "narrow-answer")]
        mode: String,
        /// Target audience
        #[arg(long, default_value = "human")]
        audience: String,
        /// Research depth
        #[arg(long, default_value = "medium")]
        depth: String,
        /// Output profiles (can be specified multiple times)
        #[arg(long = "output")]
        outputs: Vec<String>,
        /// Sources to include (format: local, file:path, url:https://...)
        #[arg(long = "source")]
        sources: Vec<String>,
        /// Allow network fetching
        #[arg(long)]
        allow_network: bool,
    },
    /// Manage the core daemon
    Daemon {
        #[command(subcommand)]
        command: DaemonCommand,
    },
    /// Attach to a running daemon via local Unix socket.
    /// Deprecated compatibility spelling of `codegg daemon attach`;
    /// hidden from normal help. Distinct from the feature-gated remote
    /// HTTP `attach` command.
    #[command(hide = true)]
    AttachDaemon {
        /// Socket endpoint path
        #[arg(long)]
        endpoint: Option<String>,
        /// Session ID to attach to
        #[arg(long)]
        session: Option<String>,
        /// Create a new session
        #[arg(long)]
        new: bool,
    },
    #[command(hide = true, name = "core-stdio")]
    CoreStdio,
    /// Run diagnostics for search, MCP, LSP, deterministic tools, providers,
    /// credentials, and the session request ledger (default: all).
    Doctor {
        /// Restrict diagnostics to a single subsystem.
        #[arg(value_enum)]
        subsystem: Option<DoctorSubsystem>,
        /// Deprecated compatibility spelling for the positional subsystem.
        /// Hidden from normal help; prefer `codegg doctor [SUBSYSTEM]`.
        #[arg(long = "subsystem", value_enum, hide = true)]
        subsystem_flag: Option<DoctorSubsystem>,
    },
    /// Manage the user-level credential store (status, set-key, logout).
    Auth {
        #[command(subcommand)]
        command: AuthSubcommand,
    },
    /// Show the effective configuration and which layer won each key.
    /// `--provenance` names every layer's file and the values it overrode;
    /// `--format json` emits the same attribution as a stable array.
    Config {
        #[command(subcommand)]
        command: ConfigSubcommand,
    },
    /// Run an ACP v1 agent over newline-delimited JSON-RPC on stdio.
    Acp {
        #[command(flatten)]
        policy: ExecutionPolicyArgs,
    },
    #[command(about = "Run one embedding-host session over newline-delimited JSON-RPC on stdio")]
    Host {
        #[arg(
            long,
            help = "Serve the protocol on stdin/stdout (the only v1 transport)"
        )]
        stdio: bool,
    },
    #[command(about = "Start or proxy to the local Unix-socket execution node")]
    Node {
        #[arg(
            long,
            help = "Run the private node listener",
            conflicts_with = "proxy",
            required_unless_present = "proxy"
        )]
        run: bool,
        #[arg(
            long,
            help = "Bridge stdio to the node socket, auto-starting the listener if absent",
            conflicts_with = "run",
            required_unless_present = "run"
        )]
        proxy: bool,
        #[arg(long, help = "Explicit absolute Unix-socket path")]
        socket: Option<PathBuf>,
        #[arg(
            long,
            help = "Refuse rather than start a missing node (proxy mode only)",
            requires = "proxy",
            conflicts_with = "run"
        )]
        no_start: bool,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
#[value(rename_all = "lowercase")]
enum RemoteConfigSource {
    #[default]
    Codegg,
    System,
}

#[derive(Args, Clone, Debug)]
struct RemoteHostArgs {
    /// SSH host name or address (never a command-line option).
    host: String,
    /// SSH port.
    #[arg(long, default_value_t = 22)]
    port: u16,
    /// Optional SSH user.
    #[arg(long)]
    user: Option<String>,
    /// Reference a private-key file; key material is never read by CodeGG.
    #[arg(long, conflicts_with = "identity_agent")]
    identity_file: Option<PathBuf>,
    /// Reference an SSH agent socket; the socket is not copied or logged.
    #[arg(long, conflicts_with = "identity_file")]
    identity_agent: Option<PathBuf>,
    /// Configuration source. System mode may execute commands from SSH config.
    #[arg(long, value_enum, default_value_t = RemoteConfigSource::Codegg)]
    config_source: RemoteConfigSource,
    /// Acknowledge that system SSH config can execute local commands on this machine.
    #[arg(long)]
    confirm_system_config_risk: bool,
}

impl RemoteHostArgs {
    fn descriptor(&self) -> codegg::remote::HostDescriptor {
        use codegg::remote::{ConfigSource, HostDescriptor, IdentityReference};
        let mut host = HostDescriptor::new(self.host.clone());
        host.port = self.port;
        host.user = self.user.clone();
        host.identity = self
            .identity_file
            .clone()
            .map(IdentityReference::File)
            .or_else(|| {
                self.identity_agent
                    .clone()
                    .map(IdentityReference::AgentSocket)
            });
        host.config_source = match self.config_source {
            RemoteConfigSource::Codegg => ConfigSource::Codegg,
            RemoteConfigSource::System => ConfigSource::System,
        };
        host
    }
}

#[derive(Subcommand, Clone, Debug)]
enum RemoteCommand {
    /// Read-only SSH host facts; does not register a workspace.
    Probe {
        #[command(flatten)]
        host: RemoteHostArgs,
        /// Remote directory to inspect; interpreted only by the fixed remote probe.
        #[arg(long, default_value = ".")]
        path: String,
    },
    /// Review an unauthenticated fingerprint and explicitly add host trust.
    Trust {
        #[command(flatten)]
        host: RemoteHostArgs,
    },
    /// One-shot SSH askpass helper used by the daemon (path is in the
    /// CODEGG_REMOTE_ASKPASS_FILE environment variable when omitted).
    #[command(hide = true)]
    Askpass {
        /// Private 0600 handoff file to read, print and unlink.
        #[arg(long)]
        file: Option<PathBuf>,
    },
}

#[derive(Subcommand, Clone, Debug)]
enum ToolAdvisorCommand {
    /// Show the effective advisor policy and decision backend without inference.
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Evaluate the keyword/BM25 discovery baseline over a JSONL corpus.
    Bench {
        /// Optional JSONL dataset; defaults to the reviewed repository corpus.
        #[arg(long)]
        dataset: Option<String>,
        /// Use BM25 instead of the keyword baseline.
        #[arg(long)]
        bm25: bool,
        /// Emit the complete machine-readable report.
        #[arg(long)]
        json: bool,
    },
    /// Validate corpus floors, leakage metadata, and frozen split coverage.
    Lint {
        #[arg(long)]
        dataset: String,
        #[arg(long)]
        json: bool,
    },
    /// Inspect an SDM local artifact (requires the decision-runtime-sdm feature).
    Inspect {
        #[arg(long)]
        model: String,
    },
    /// Inspect or manage explicitly captured local training data.
    Data {
        #[command(subcommand)]
        command: ToolAdvisorDataCommand,
    },
}

#[derive(Subcommand, Clone, Debug)]
enum ToolAdvisorDataCommand {
    /// Show the effective capture state and spool location.
    Status {
        #[arg(long)]
        root: Option<String>,
    },
    /// List locally captured events as JSON.
    Inspect {
        #[arg(long)]
        root: Option<String>,
    },
    /// Export locally captured events to a JSONL file.
    Export {
        #[arg(long)]
        root: Option<String>,
        #[arg(long)]
        output: String,
    },
    /// Purge locally captured events.
    Purge {
        #[arg(long)]
        root: Option<String>,
    },
}

#[derive(Subcommand, Clone, Debug)]
enum ConfigSubcommand {
    /// Print the effective configuration.
    ///
    /// Values come from the same merge `Config::load` uses, and a credential
    /// prints `(set)` or `(unset)`, never its value.
    Show {
        /// Name each layer's file and the layer that won every key
        #[arg(long)]
        provenance: bool,
        /// Output format: text or json
        #[arg(long, value_enum, default_value = "text")]
        format: OutputFormat,
    },
}

#[derive(Subcommand, Clone, Debug)]
enum AuthSubcommand {
    /// List stored credentials (no plaintext, no ciphertext, no fingerprint).
    Status,
    /// Store an API key for a provider. Reads the key from stdin.
    ///
    /// Example:
    ///   printf '%s' "$OPENAI_API_KEY" | codegg auth set-key openai
    ///   printf '%s' "$OPENAI_API_KEY" | codegg auth set-key openai --account work
    SetKey {
        /// Provider id (e.g. openai, anthropic, xai). Must contain only
        /// `[A-Za-z0-9_-]`.
        provider: String,
        /// Optional account id for multi-account stores. Must contain
        /// only `[A-Za-z0-9_-]`.
        #[arg(long)]
        account: Option<String>,
    },
    /// Remove stored credentials for a provider.
    ///
    /// Pass `--account '*'` to remove every account for the provider.
    Logout {
        /// Provider id (e.g. openai, anthropic, xai). Must contain only
        /// `[A-Za-z0-9_-]`.
        provider: String,
        /// Optional account id. Use `'*'` to remove all accounts. Must
        /// otherwise contain only `[A-Za-z0-9_-]`.
        #[arg(long)]
        account: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum DoctorSubsystem {
    /// All subsystems.
    All,
    /// Web search/fetch backend (eggsearch).
    Search,
    /// Configured MCP servers.
    Mcp,
    /// Language Server Protocol subsystem.
    Lsp,
    /// Deterministic tools (eggsact) and preflight.
    DeterministicTools,
    /// Configured LLM providers (read-only listing, no network probes).
    Providers,
    /// User-level credential store (metadata only, never secrets).
    Credentials,
    /// Installation-owned runfiles (codegg siblings, versions, kernel probe).
    Installation,
    #[value(help = "Session request ledger (row count and digests, never bodies).")]
    Session,
}

/// Resolve the `doctor` subsystem from the positional argument and the
/// deprecated `--subsystem` compatibility flag.
///
/// The positional spelling wins when both are given identically; differing
/// spellings are rejected rather than silently preferring one.
fn resolve_doctor_subsystem(
    positional: Option<DoctorSubsystem>,
    flag: Option<DoctorSubsystem>,
) -> Result<DoctorSubsystem, AppError> {
    match (positional, flag) {
        (Some(pos), Some(fl)) if pos != fl => Err(AppError::Other(anyhow::anyhow!(
            "conflicting doctor subsystems: positional {pos:?} differs from --subsystem {fl:?} (use one spelling)"
        ))),
        (Some(pos), _) => {
            if flag.is_some() {
                eprintln!(
                    "warning: --subsystem is deprecated; prefer `codegg doctor [SUBSYSTEM]`"
                );
            }
            Ok(pos)
        }
        (None, Some(fl)) => {
            eprintln!("warning: --subsystem is deprecated; prefer `codegg doctor [SUBSYSTEM]`");
            Ok(fl)
        }
        (None, None) => Ok(DoctorSubsystem::All),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum OutputFormat {
    #[default]
    Text,
    Json,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
enum CoreTransport {
    Inproc,
    Stdio,
    Socket,
}

#[derive(Subcommand, Clone, Debug)]
enum DaemonCommand {
    /// Start the core daemon
    Start {
        /// Socket endpoint path
        #[arg(long)]
        endpoint: Option<String>,
        /// Forcefully take the lock if the previous daemon is dead
        #[arg(long)]
        force_take_lock: bool,
    },
    /// Stop the running daemon
    Stop {
        /// Socket endpoint path
        #[arg(long)]
        endpoint: Option<String>,
    },
    /// Show daemon status
    Status {
        /// Socket endpoint path
        #[arg(long)]
        endpoint: Option<String>,
    },
    /// Show daemon logs
    Logs {
        /// Log file path (default: auto-detect)
        #[arg(long)]
        file: Option<String>,
        /// Number of lines to show
        #[arg(long, default_value = "50")]
        lines: usize,
    },
    /// Show the daemon-owned scratch usage
    ///
    /// Measures the daemon's disposable scratch cache: tree count, total
    /// size, age, and whether the reclaim path would accept each tree.
    ScratchUsage {
        /// Socket endpoint path
        #[arg(long)]
        endpoint: Option<String>,
        /// Emit the raw report as JSON
        #[arg(long)]
        json: bool,
        /// Run a fresh measurement instead of the daemon's last snapshot
        #[arg(long)]
        refresh: bool,
    },
    /// Dispose of one daemon-owned scratch tree
    ScratchReclaim {
        /// The opaque digest of the tree
        #[arg(long)]
        tree: String,
        /// Actually remove the tree. Without this, nothing is removed.
        #[arg(long)]
        apply: bool,
        /// Socket endpoint path
        #[arg(long)]
        endpoint: Option<String>,
        /// Emit the raw result as JSON
        #[arg(long)]
        json: bool,
    },
    /// Attach to a running daemon via local Unix socket.
    /// Canonical spelling; top-level `attach-daemon` remains as a hidden
    /// compatibility alias. Distinct from the feature-gated remote HTTP
    /// `attach` command.
    Attach {
        /// Socket endpoint path
        #[arg(long)]
        endpoint: Option<String>,
        /// Session ID to attach to
        #[arg(long)]
        session: Option<String>,
        /// Create a new session
        #[arg(long)]
        new: bool,
    },
}

impl OutputFormat {
    pub fn format(&self, content: &str) -> String {
        match self {
            OutputFormat::Text => content.to_string(),
            OutputFormat::Json => serde_json::to_string(&serde_json::json!({
                "response": content,
            }))
            .expect("serializing a CLI response string cannot fail"),
        }
    }
}

#[cfg(test)]
#[path = "cli_tests/edit_command_tests.rs"]
mod edit_command_tests;

#[cfg(test)]
#[path = "cli_tests/shipped_sample_tests.rs"]
mod shipped_sample_tests;

#[cfg(test)]
#[path = "cli_tests/output_format_tests.rs"]
mod output_format_tests;

#[cfg(test)]
#[path = "cli_tests/session_ledger_report_tests.rs"]
mod session_ledger_report_tests;

#[cfg(test)]
#[path = "cli_tests/cli_surface_tests.rs"]
mod cli_surface_tests;

#[tokio::main(flavor = "multi_thread")]
async fn main() -> Result<(), AppError> {
    // OpenSSH invokes SSH_ASKPASS with the prompt as an argument and the
    // handoff file path in the environment. Handle that role before clap
    // parses arguments so the helper stays one-shot and secret-free in argv.
    if let Some(path) = std::env::var_os(codegg::remote::ASKPASS_FILE_ENV) {
        if !path.is_empty() {
            return codegg::remote::run_askpass_from_path(std::path::Path::new(&path))
                .map_err(|error| AppError::Other(anyhow::anyhow!(error)));
        }
    }
    // Apply the feature-gated examples fragment at runtime so the
    // rendered help only advertises commands in the compiled build.
    let matches = Cli::command()
        .after_help(root_after_help())
        .try_get_matches_from(std::env::args())
        .unwrap_or_else(|e| e.exit());
    let cli = Cli::from_arg_matches(&matches).unwrap_or_else(|e| e.exit());

    // Apply `--cwd` before anything reads the filesystem, so config
    // discovery, project-catalog lookup, and daemon attachment all resolve
    // relative to it. Permitted CLI bootstrap code per
    // `scripts/check_daemon_cwd_usage.py`: daemon-owned execution paths
    // derive their directory from `ExecutionContext::workspace_root`
    // instead of process-global cwd.
    if let Some(dir) = cli.cwd.as_deref() {
        std::env::set_current_dir(dir)
            .map_err(|e| AppError::Other(anyhow::anyhow!("--cwd {}: {e}", dir.display())))?;
    }

    let log_level = verbosity_log_level(cli.verbose);

    let env_log_level = std::env::var("RUST_LOG").ok();

    let use_debug_file = env_log_level.is_some() || cli.verbose >= 2;

    if use_debug_file {
        let debug_log_path = codegg::core::instance::DaemonPaths::resolve().log_path;
        if let Some(parent) = debug_log_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let debug_log_file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&debug_log_path);
        if let Ok(log_file) = debug_log_file {
            tracing_subscriber::fmt()
                .with_env_filter(
                    tracing_subscriber::EnvFilter::try_from_default_env()
                        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(log_level)),
                )
                .with_writer(std::sync::Mutex::new(log_file))
                .init();
        } else {
            // Fallback to no-op subscriber if we can't create the file, to avoid stdout/stderr flood in TUI
            tracing_subscriber::registry().init();
        }
    } else if matches!(
        cli.command,
        Some(Commands::CoreStdio) | Some(Commands::Acp { .. }) | Some(Commands::Host { .. })
    ) {
        // core-stdio reserves stdout for the JSONL protocol.  Keep tracing
        // on stderr so a diagnostic can never corrupt a response frame.
        tracing_subscriber::fmt()
            .with_env_filter(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(log_level)),
            )
            .with_writer(std::io::stderr)
            .init();
    } else if cli.command.is_none() {
        // Silent by default in TUI mode if no verbose flag
        tracing_subscriber::registry().init();
    } else {
        // Subcommands may emit machine-readable output on stdout (`exec
        // --format json`, `completions`, ...), so keep tracing on stderr for
        // the same reason core-stdio does: a diagnostic must never corrupt a
        // response frame.
        tracing_subscriber::fmt()
            .with_env_filter(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(log_level)),
            )
            .with_writer(std::io::stderr)
            .init();
    }

    if let Some(command) = &cli.command {
        match command {
            Commands::ToolAdvisor { command } => cmd_tool_advisor(command).await?,
            Commands::Providers => cmd_providers().await?,
            Commands::Connections { command } => match command {
                ConnectionsCommand::Import { dry_run } => cmd_connections_import(*dry_run).await?,
            },
            Commands::Models { provider } => cmd_models(provider.clone()).await?,
            Commands::Sessions { archived } => cmd_sessions(*archived).await?,
            Commands::Session { id } => cmd_session_view(id).await?,
            Commands::Launch {
                project,
                fork,
                worktree,
                base,
                branch,
                idempotency_key,
            } => {
                cmd_launch(
                    project,
                    fork.as_deref(),
                    worktree,
                    base.as_deref(),
                    branch.as_deref(),
                    idempotency_key.as_deref(),
                )
                .await?
            }
            Commands::Export { id, output } => cmd_export(id, output.as_deref()).await?,
            Commands::Import { file } => cmd_import(file).await?,
            Commands::Upgrade => cmd_upgrade().await?,
            Commands::Browser { command } => match command {
                BrowserCommand::Install => {
                    let path = codegg::tool::browser::provision::install()
                        .map_err(|message| AppError::Other(anyhow::anyhow!(message)))?;
                    println!("Installed managed browser at {}", path.display());
                }
                BrowserCommand::Status => {
                    let config = Config::load_or_default();
                    println!(
                        "{}",
                        codegg::tool::browser::provision::status(config.browser.as_ref()).report()
                    );
                }
            },
            #[cfg(feature = "server")]
            Commands::Server {
                host,
                port,
                standalone_core,
            } => {
                let config = Config::load_or_default();
                let port = port
                    .or_else(|| config.server.as_ref().and_then(|s| s.port))
                    .unwrap_or(3000);
                cmd_server(host, port, *standalone_core).await?;
            }
            #[cfg(feature = "server")]
            Commands::Attach { url, token } => {
                cmd_attach(url, token.as_deref()).await?;
            }
            Commands::Doctor {
                subsystem,
                subsystem_flag,
            } => {
                cmd_doctor(resolve_doctor_subsystem(*subsystem, *subsystem_flag)?).await?;
            }
            Commands::Auth { command } => {
                cmd_auth(command.clone())?;
            }
            Commands::Config { command } => {
                cmd_config(command.clone())?;
            }
            Commands::Acp { policy } => {
                let root_policy = cli.policy.resolve().map_err(|e| {
                    AppError::Other(anyhow::anyhow!("invalid execution policy flags: {}", e))
                })?;
                let command_policy = policy.resolve().map_err(|e| {
                    AppError::Other(anyhow::anyhow!("invalid ACP execution policy flags: {}", e))
                })?;
                let policy = merge_cli_policy_overrides(root_policy, command_policy)
                    .map_err(|e| AppError::Other(anyhow::anyhow!(e)))?;
                codegg::acp::run(policy).await?;
            }
            Commands::Host { stdio } => {
                if !*stdio {
                    return Err(AppError::Other(anyhow::anyhow!(
                        "`codegg host` requires --stdio; it is the only v1 transport"
                    )));
                }
                match codegg::host::run_stdio(tokio::io::stdin(), tokio::io::stdout()).await {
                    Ok(()) => {}
                    Err(error) => {
                        eprintln!("host: {error}");
                        std::process::exit(error.exit_code());
                    }
                }
            }
            Commands::Node {
                run,
                proxy,
                socket,
                no_start,
            } => {
                if *run {
                    codegg::node::run(socket.clone())
                        .map_err(|error| AppError::Other(anyhow::anyhow!(error)))?;
                } else if *proxy {
                    codegg::node::proxy(socket.clone(), *no_start)
                        .await
                        .map_err(|error| AppError::Other(anyhow::anyhow!(error)))?;
                }
            }
            Commands::Validate { config } => {
                cmd_validate(config.as_deref()).await?;
            }
            Commands::Edit {
                config,
                project,
                editor,
            } => {
                cmd_edit(config.as_deref(), *project, editor.as_deref())?;
            }
            Commands::Exec {
                json,
                file,
                format,
                json_output,
                quiet,
                session,
                policy,
            } => {
                let policy = policy.resolve().map_err(|e| {
                    AppError::Other(anyhow::anyhow!("invalid execution policy flags: {}", e))
                })?;
                cmd_exec(
                    json.as_deref(),
                    file.as_deref(),
                    resolve_output_format(format.unwrap_or(OutputFormat::Text), *json_output),
                    *quiet,
                    session.as_deref(),
                    policy,
                )
                .await?;
            }
            Commands::Completions { shell, output } => {
                cmd_completions(*shell, output.as_deref())?;
            }
            Commands::Mcp { command } => {
                mcp::cli::exec_mcp_command(command.clone())?;
            }
            Commands::Remote { command } => cmd_remote(command).await?,
            Commands::Research {
                question,
                mode,
                audience,
                depth,
                outputs,
                sources,
                allow_network,
            } => {
                cmd_research(
                    question,
                    mode,
                    audience,
                    depth,
                    outputs,
                    sources,
                    *allow_network,
                )
                .await?;
            }
            Commands::Daemon { command } => match command {
                DaemonCommand::Start {
                    endpoint,
                    force_take_lock,
                } => {
                    run_daemon(endpoint.clone(), *force_take_lock).await;
                }
                DaemonCommand::Stop { endpoint } => {
                    #[cfg(unix)]
                    {
                        use codegg::core::instance::DaemonPaths;
                        let paths = DaemonPaths::resolve_for_endpoint(endpoint.as_deref());
                        let metadata = match codegg::core::instance::read_metadata_for_paths(&paths)
                        {
                            Some(metadata) => metadata,
                            None => {
                                return Err(AppError::Other(anyhow::anyhow!(
                                "cannot safely stop daemon at {}: metadata is missing; refusing to use the legacy PID file without live identity evidence",
                                paths.root.display()
                            )));
                            }
                        };

                        let client = codegg::core::transport::SocketCoreClient::connect(
                        &paths.endpoint_uri(),
                    )
                    .await
                    .map_err(|e| {
                        AppError::Other(anyhow::anyhow!(
                            "cannot safely stop daemon at {}: endpoint {} is unreachable; no signal sent: {}",
                            paths.root.display(),
                            paths.endpoint_uri(),
                            e
                        ))
                    })?;
                        let live_daemon_id = client.daemon_id().await.map_err(|e| {
                        AppError::Other(anyhow::anyhow!(
                            "cannot safely stop daemon: endpoint did not provide live identity; no signal sent: {}",
                            e
                        ))
                    })?;

                        if live_daemon_id != metadata.daemon_id {
                            return Err(AppError::Other(anyhow::anyhow!(
                            "cannot safely stop daemon: live daemon identity {} does not match metadata identity {}; no signal sent",
                            live_daemon_id, metadata.daemon_id
                        )));
                        }

                        let pid = metadata.pid;
                        let pid_for_signal = i32::try_from(pid).map_err(|_| {
                        AppError::Other(anyhow::anyhow!(
                            "daemon PID {} cannot be represented by this platform's pid_t; no signal sent",
                            pid
                        ))
                    })?;
                        let kill_result = signal_pid(pid_for_signal, libc::SIGTERM);
                        if kill_result != 0 {
                            return Err(AppError::Other(anyhow::anyhow!(
                                "daemon identity {} was verified, but SIGTERM to PID {} failed: {}",
                                metadata.daemon_id,
                                pid,
                                std::io::Error::last_os_error()
                            )));
                        }

                        println!(
                            "Sent SIGTERM to daemon (PID {}, generation {})",
                            pid, metadata.generation
                        );
                        let shutdown_timeout = std::time::Duration::from_millis(
                            Config::load_or_default()
                                .daemon
                                .and_then(|daemon| daemon.shutdown_timeout_ms)
                                .unwrap_or(10_000),
                        );
                        let pid_file = paths.pid_file_path();
                        let wait_result = tokio::time::timeout(shutdown_timeout, async {
                            while paths.socket_path.exists()
                                || paths.metadata_path.exists()
                                || pid_file.exists()
                            {
                                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                            }
                        })
                        .await;
                        if wait_result.is_err() {
                            eprintln!(
                            "Daemon did not finish graceful shutdown within {:?}; no force-kill was sent",
                            shutdown_timeout
                        );
                        }
                    }
                    #[cfg(windows)]
                    {
                        let _ = endpoint;
                        return Err(AppError::Other(anyhow::anyhow!(
                            "graceful daemon stop is not yet available on Windows"
                        )));
                    }
                }
                DaemonCommand::Status { endpoint } => {
                    use codegg::core::instance::DaemonPaths;
                    let paths = DaemonPaths::resolve_for_endpoint(endpoint.as_deref());
                    let pid_file = paths.pid_file_path();
                    let md = codegg::core::instance::read_metadata_for_paths(&paths);
                    match codegg::core::transport::SocketCoreClient::connect(&paths.endpoint_uri())
                        .await
                    {
                        Ok(client) => {
                            let req = codegg::core::new_request(
                                "status-1".into(),
                                CoreRequest::SnapshotDaemon,
                            );
                            match client.request(req).await {
                                Ok(CoreResponse::SnapshotDaemon {
                                    daemon_id,
                                    uptime_secs,
                                    active_sessions,
                                    connected_clients,
                                    ..
                                }) => {
                                    println!("Daemon is running");
                                    println!("  Daemon ID: {}", daemon_id);
                                    if let Some(ref m) = md {
                                        println!("  Generation: {}", m.generation);
                                        println!("  PID: {}", m.pid);
                                        println!("  Started: {}", m.started_at.to_rfc3339());
                                        println!("  Protocol: v{}", m.protocol_version);
                                        println!("  Binary: {}", m.binary_version);
                                    } else {
                                        println!("  PID file: {}", pid_file.display());
                                    }
                                    println!("  Endpoint: {}", paths.endpoint_uri());
                                    println!("  Uptime: {}s", uptime_secs);
                                    println!("  Active sessions: {}", active_sessions.len());
                                    println!("  Connected clients: {}", connected_clients.len());
                                    for s in &active_sessions {
                                        println!(
                                            "    Session: {} ({})",
                                            &s.session_id[..8.min(s.session_id.len())],
                                            s.status
                                        );
                                    }
                                    // The scratch summary is one line,
                                    // because this is the command an operator
                                    // already runs. A daemon that cannot
                                    // answer is not a reason to fail the
                                    // status report.
                                    if let Ok(report) =
                                        fetch_scratch_usage_report(&client, false).await
                                    {
                                        println!(
                                            "  Scratch: {} tree(s), {}",
                                            report.tree_count,
                                            format_bytes(report.total_bytes)
                                        );
                                    }
                                }
                                Ok(other) => {
                                    println!(
                                        "Daemon is running (unexpected response: {:?})",
                                        other
                                    );
                                }
                                Err(e) => {
                                    eprintln!("Daemon connected but failed to respond: {}", e);
                                }
                            }
                        }
                        Err(e) => {
                            eprintln!("Daemon is not running or unreachable: {}", e);
                            if let Some(ref m) = md {
                                eprintln!(
                                    "Metadata exists: id={}, generation={}, pid={}",
                                    m.daemon_id, m.generation, m.pid
                                );
                            }
                            if let Ok(pid) = tokio::fs::read_to_string(&pid_file).await {
                                eprintln!("Stale PID file found: {}", pid.trim());
                            }
                        }
                    }
                }
                DaemonCommand::ScratchReclaim {
                    tree,
                    apply,
                    endpoint,
                    json,
                } => {
                    use codegg::core::instance::DaemonPaths;
                    let paths = DaemonPaths::resolve_for_endpoint(endpoint.as_deref());
                    let client =
                        codegg::core::transport::SocketCoreClient::connect(&paths.endpoint_uri())
                            .await
                            .map_err(|error| {
                                AppError::Other(anyhow::anyhow!(
                                    "daemon is not running or unreachable: {error}"
                                ))
                            })?;
                    let result = fetch_scratch_reclaim_result(&client, tree, *apply)
                        .await
                        .map_err(|message| AppError::Other(anyhow::anyhow!(message)))?;
                    if *json {
                        let encoded = serde_json::to_string_pretty(&result).map_err(|error| {
                            AppError::Other(anyhow::anyhow!(
                                "failed to encode the scratch reclaim result: {error}"
                            ))
                        })?;
                        println!("{encoded}");
                    } else {
                        print_scratch_reclaim_result(&result);
                    }
                }
                DaemonCommand::ScratchUsage {
                    endpoint,
                    json,
                    refresh,
                } => {
                    use codegg::core::instance::DaemonPaths;
                    let paths = DaemonPaths::resolve_for_endpoint(endpoint.as_deref());
                    let client =
                        codegg::core::transport::SocketCoreClient::connect(&paths.endpoint_uri())
                            .await
                            .map_err(|error| {
                                AppError::Other(anyhow::anyhow!(
                                    "daemon is not running or unreachable: {error}"
                                ))
                            })?;
                    let report = fetch_scratch_usage_report(&client, *refresh)
                        .await
                        .map_err(|message| AppError::Other(anyhow::anyhow!(message)))?;
                    if *json {
                        let encoded = serde_json::to_string_pretty(&report).map_err(|error| {
                            AppError::Other(anyhow::anyhow!(
                                "failed to encode the scratch usage report: {error}"
                            ))
                        })?;
                        println!("{encoded}");
                    } else {
                        print_scratch_usage_report(&report);
                    }
                }
                DaemonCommand::Attach {
                    endpoint,
                    session,
                    new,
                } => {
                    cmd_daemon_attach(endpoint.clone(), session.clone(), *new, &cli).await?;
                }
                DaemonCommand::Logs { file, lines } => {
                    let log_path = file.clone().map(std::path::PathBuf::from).map_or_else(
                        || codegg::core::instance::DaemonPaths::resolve().log_path,
                        std::path::PathBuf::from,
                    );
                    match tokio::fs::read_to_string(&log_path).await {
                        Ok(content) => {
                            let all_lines: Vec<&str> = content.lines().collect();
                            let start = all_lines.len().saturating_sub(*lines);
                            for line in &all_lines[start..] {
                                println!("{}", line);
                            }
                        }
                        Err(e) => {
                            eprintln!("Could not read log file {}: {}", log_path.display(), e);
                            eprintln!("Daemon logs are written to stderr or a debug log file.");
                            eprintln!(
                                "Start the daemon with RUST_LOG=info or -vv to enable logging."
                            );
                            std::process::exit(1);
                        }
                    }
                }
            },
            Commands::AttachDaemon {
                endpoint,
                session,
                new,
            } => {
                eprintln!("warning: `attach-daemon` is deprecated; prefer `codegg daemon attach`");
                cmd_daemon_attach(endpoint.clone(), session.clone(), *new, &cli).await?;
            }
            Commands::CoreStdio => {
                run_core_stdio().await?;
            }
        }
        return Ok(());
    }

    if let Some(prompt) = &cli.run {
        run_single_shot(prompt, &cli).await?;
        return Ok(());
    }

    launch_tui(&cli).await?;

    Ok(())
}

#[cfg(test)]
#[path = "cli_tests/model_listing_tests.rs"]
mod model_listing_tests;

#[cfg(test)]
#[path = "cli_tests/single_shot_ledger_tests.rs"]
mod single_shot_ledger_tests;
