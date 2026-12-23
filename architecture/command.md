# Command Module

The `command` module provides slash command registry loaded from markdown
files and configuration.

## Purpose

Parses user-typed `/command args` into structured `Command` objects,
resolves them from built-in, config, and file sources, and executes
template substitution or process-backed execution.

**The catalog's owner is the daemon.** The single definition of a command —
its identity, its name and aliases, its description, its **kind**, and the
shape of its argument forms — is the daemon's catalog in
`crates/codegg-core/src/command_catalog.rs`. The TUI's built-in registry is
a **cache** of that catalog, not a second definition of it. A command's
*kind* decides who runs it: a **daemon effect** is executed by the daemon
under `command.execute` and audited as a canonical `Run`; a **frontend
effect** is executed locally by the frontend against the declared
frontend-action set and creates **no** `Run`.

## Form paths and shared tree

A catalog command owns its declared forms. A form's `form` is a space-delimited
path; the empty path denotes the command itself. `codegg_core::command_tree` splits
that path into ordered segments and builds the shared hierarchy as an immutable
projection of `the_catalog()`. The projection contains no independent command
definitions and is not a second catalog. An intermediate node with children but no
declared form is a navigation group, not a form and not an executable command.

At level zero, `top_level()` has exactly one candidate per catalog command: a bare
`/` lists the **90 command names**, alphabetically, never a form or an intermediate
group. A trailing space after a parent resolves to that parent's first form level.
Measured with `top_level().len()` (90), cross-checked against the 90 names in
`the_catalog().commands` and `catalog_ids: 90` from
`scripts/command_surface_census.py --json`. The semantic hierarchy is command → form;
a form path may have multiple segments, and navigation groups are prefixes within
that path rather than additional command identities.

**Declared argument sources (ADR-0077).** A form's `argument_source` names the *kind*
of value the form takes when the catalog cannot name the values themselves —
`/worktree`'s worktree names, which the daemon mints at runtime. The field is
`Option<ArgumentSource>` and defaults to `None`, so no existing entry changed shape.
Two rules make it safe: the catalog never holds the values and never changes at
runtime (a mutable catalog would be a second source of truth for what commands
exist), and a declared source never authorizes anything — the daemon's handler stays
the authority for whether a supplied value exists. A frontend that implements the
source renders one selectable row per value beneath the form; one that does not
renders the form as it renders any other argument form. Because the source supplies a
*value*, the form must accept an argument (`argument_hint` non-empty) but need not
require one: `/worktree` alone opens the picker, and `argument_required: true` would
spend the bare spelling on the hint. `scripts/check_command_catalog_ownership.py`
enforces the hint rule and self-tests it.

The resolver has one arm that exists for this field: an unmatched token at a declared
form whose `argument_source` is set is that form's argument, not `Unknown`. It is what
lets one form be both a list and a selector once it has a child of its own:
`/worktree new` resolves to the `new` form and `/worktree <name>` to the bare form's
argument. Without the arm the `new` child would make every worktree name unreachable.

**A frontend effect that requests a daemon effect (ADR-0052 rule 5).** `/worktree new`
creates a checkout and the session on it, which no frontend can do itself, so the
frontend submits `SessionLaunch` and the daemon authorizes the checkout under
`worktree_create`. The form stays a frontend effect because the frontend dispatches it
and the daemon's command executor does not serve `worktree` at all
(`serves_form("worktree", ..)` is false since M007-017); rule 5 is what makes that
coherent — a frontend effect that requests a daemon effect's precondition goes through
the daemon like any other request. The declared set therefore carries
`CreateWorktree` for it. The declaration records **who dispatches the form**, not who
performs the effect: the daemon still refuses a caller without `worktree_create`, and a
form with no declared action could not be dispatched by anybody —
`scripts/check_frontend_action_set.py` rejects it, which is how this form was caught
when it was first added without one.

**Desktop parity obligation (2026-11-29).** Before the desktop exposes this command
hierarchy, it must read the daemon-owned `command_tree`, hold no command list of its
own, and preserve the command/form structure, including multi-segment form paths and
navigation-only groups. A node that declares a form of its own is a command and runs on
its bare spelling; a navigation-only group opens its level. This milestone records the
obligation only; it does not change the desktop.

## Command-surface census and guard

`scripts/command_surface_census.py` derives the composer-row census by joining
the daemon catalog, TUI registry, dispatch arms, and daemon effect table through
the shared scanners in `scripts/check_command_catalog_ownership.py`. The guard
checks catalog/registry ownership, served forms and execution routes,
unexecutable rows, stubs, duplicate identities, and the complete composer row
set. Current measured exceptions are recorded in
`docs/command-surface-exemptions.toml`, with an owner milestone and reason for
each entry.

## Where It Lives

- `crates/codegg-core/src/command_catalog.rs` — **the catalog**: the single
  definition of every command, its forms, its kinds, and the catalog's
  bounds. `the_catalog()` (`:3178`) is the accessor of record.
- `crates/codegg-core/src/frontend_action.rs` — the **declared
  frontend-action set**: the finite set of actions a frontend may execute
  for a frontend-effect form (`FrontendAction`, `:41`; `action_for_form()`,
  `:323`).
- `src/core/daemon_commands.rs` — the daemon's **executor**: the
  table-driven dispatch from a catalog form to a daemon request
  (`build_inner_request()`, `:189`), the serve-ability predicate
  (`serves_form()`, `:638`), and the audit as a canonical `Run`.
- `src/command/` — Core `Command` struct, file loading, template processing
- `crates/codegg-tui/src/command.rs` — TUI `CommandRegistry`: a **cache** of the daemon's
  catalog with 90 built-in rows, plus the TUI's own local dynamic sources
- `crates/codegg-config/src/schema.rs` — `CommandConfig` for config-file
  commands (re-exported as `crate::config::schema`)

## How It Works

### Command Loading (priority order)

1. **Built-in commands**: 90 rows cached from the daemon's catalog (highest
   priority)
2. **Config commands**: From the `commands` section of the config file
   (`codegg.jsonc` / `codegg.json` / `config.json`)3. **Project commands**: From `command/` or `commands/` directories under the
   active project's explicit workspace root

Built-in commands take precedence — duplicates from config/files are
skipped.

**The built-in rows are a cache, not a definition.** The daemon's catalog
owns each row's identity, name, aliases, description, kind, and argument
shape; the TUI's registry mirrors it. Rows 2 and 3 are the TUI's **own
local dynamic sources**: they stay local, are outside the daemon's catalog,
and cannot change daemon authorization or execution scope. ADR-0052 defers
dynamic command sources deliberately — a dynamic source has different trust
properties from a built-in one — so the desktop does not expose them and a
plugin- or MCP-contributed command is **not** a catalog command.

`/skill [name]` is a read-only TUI inspection command backed by the active
workspace's immutable asset snapshot. It reports effective skills and shadow counts;
`/reload` requests the existing transactional refresh for subsequent turns.
The model-facing activation path remains the `skill` tool, not a slash command.

### File Format (Markdown with YAML Frontmatter)

**Template command**:
```markdown
---
description: A test command
agent: build
template: "Review the file: {file}"
---
Fallback body template if template not specified in frontmatter
```

**Process-backed command** (Phase 4):
```markdown
---
description: Show quota
runtime: process
command: python3
args: ["scripts/quota.py"]
stdout: text
timeout_ms: 5000
---
```

If `runtime` is absent, existing template behavior is preserved.

### Validation Rules

Command names must: not be empty, not contain whitespace, not start
with `/`. Invalid commands are logged and skipped.

### Template Processing

```rust
pub fn execute_command_template(template: &str, variables: &HashMap<String, String>) -> String
```

Supports `{{variable}}` and `{variable}` syntax. Keys sorted before
replacement for deterministic output. Missing variables remain as
literal placeholders.

### TUI Execution Variables

- `{args}` — Everything after the command name (space-separated)

### Command Execution Flow

Raw slash text → registry name/alias resolution → typed `CommandAction`
→ existing domain handler. Dispatch matches the resolved action, never
a raw command string.

The ownership guard parses all five static `CommandAction` arms —
`Builtin`, `Dialog`, `Template`, `Process`, and `Plugin` — and
rejects an unrecognized arm. Every static composer row, regardless of arm,
must resolve by its visible name to exactly one catalog identity, and every
static catalog identity must have a composer row. There is no separate
`out_of_guard` exemption list. Each `FrontendEffect` form must also map
to a declared `FrontendAction`; the TUI dispatches it through
`App::dispatch_frontend_action`. The M005 dialog and template actions are
`NonMutating`.

1. If action is `Dialog(dialog)` → dispatch its declared frontend action to open that dialog
2. If action is `Process` (process-backed):
   - Extract args from user input after command name
   - Send `TuiCommand::PluginCommandRun { spec, args }` through channel
   - Process spawns as child with timeout, output capping
   - Completion arrives as `PluginCommandFinished`
3. If action is `Template`:
   - Extract `args` from user input after command name
   - Render template with `{args}` variable
   - Dispatch `FrontendAction::InsertCommandTemplate` to put the rendered text in the composer draft; this does not submit a turn
4. If action is `Builtin(action)` → exhaustive `BuiltinSlashAction`
   dispatch in `App::dispatch_builtin_command`
5. If action is `Plugin` → bounded discovery-only toast directing to
   the plugin panel

#### Built-in dispatch: one arm, one family function

`App::dispatch_builtin_command` (`crates/codegg-tui/src/app/mod.rs`) normalises the
argument once — `argument.unwrap_or_default().trim()`, so "no argument" and
"empty argument" mean the same thing — and then dispatches with an
exhaustive `match` over `BuiltinSlashAction`. Every arm is **one
delegation**:

- the handler lives in the command's family module under
  `crates/codegg-tui/src/commands/` and **the family owns the body**;
- the handler receives the `App` and, only when the command reads it, the
  normalised argument — nothing else, and never the typed line;
- the handler runs the same sequence the arm always ran, in the same
  order: a precondition still refuses *before* the effect, and the
  command-mode teardown goes through `commands::close_command_mode`;
- the dispatcher stays synchronous, and a handler spawns no task the arm
  did not spawn.

So a new built-in command adds **one arm** in the dispatcher and **one
family function** in the family's module. The match deliberately stays a
`match` rather than a `(action, handler)` table: a new
`BuiltinSlashAction` variant must fail to compile until it has an arm,
where a runtime lookup would turn a missing arm into a silent no-op.

## Key Types & APIs

### Core Command (`src/command/mod.rs:39`)

```rust
pub struct Command {
    pub name: String,
    pub description: Option<String>,
    pub template: String,
    pub agent: Option<String>,
    pub model: Option<String>,
    pub source: String,
    pub process: Option<ProcessCommandSpec>,
}
```

### ProcessCommandSpec (`src/command/mod.rs:12`)

```rust
pub struct ProcessCommandSpec {
    pub command: String,
    pub args: Vec<String>,
    pub stdin: CommandStdinMode,
    pub stdout: CommandStdoutMode,
    pub timeout_ms: u64,
    pub cwd: Option<String>,
    pub env: Vec<String>,
    pub output: Vec<String>,
}
```

### TUI Command (`crates/codegg-tui/src/command.rs:325`)

```rust
pub struct Command {
    pub name: String,
    pub aliases: Vec<String>,
    pub description: String,
    pub category: CommandCategory,
    pub domain: CommandDomain,
    pub scope: CommandScope,
    pub dialog: Option<Dialog>,
    pub template: Option<String>,
    pub agent: Option<String>,
    pub model: Option<String>,
    pub source: Option<String>,
    pub source_kind: CommandSource,
    pub keywords: Vec<String>,
    pub process: Option<ProcessCommandSpec>,
    pub action: CommandAction,
}
```

### CommandAction (`crates/codegg-tui/src/command.rs`)

```rust
pub enum CommandAction {
    Dialog(Dialog),
    Builtin(BuiltinSlashAction),
    Template,
    Process,
    Plugin,
}
```

`BuiltinSlashAction` is an exhaustive enum with one variant per
built-in executable operation (83 variants, `crates/codegg-tui/src/command.rs:112`).
Adding a new built-in command requires touching this one typed
registry/action authority;
the compiler (exhaustive match in `dispatch_builtin_command`) and the
`every_builtin_action_is_referenced_by_a_canonical_command` /
`every_builtin_entry_has_coherent_action` tests make a registry-only
or dispatcher-only command impossible to land unnoticed.

`CommandCategory` is retained as a compatibility classification. Discovery
surfaces use the stable `CommandDomain` taxonomy (Project, Session, Agent,
Execution, Git/Review, Research, Provider, Collaboration, Memory,
Diagnostics, System). `scope` and `source_kind` are presentation metadata;
they never grant execution or authorization. Built-ins win deterministic
name/alias collisions, config commands are global, and project-file commands
are scoped to the active workspace. Plugin registrations are shown with their
plugin id and lose collisions to existing entries.

The palette searches the canonical name, aliases, description, domain, and
keywords, and caps visible fuzzy results. Switching project tabs replaces the
project catalog without rediscovering files during palette input.

### CommandCategory (`crates/codegg-tui/src/command.rs:10`)

```rust
pub enum CommandCategory {
    Session,
    Agent,
    System,
}
```

### CommandConfig (`crates/codegg-config/src/schema.rs:1823`)

```rust
pub struct CommandConfig {
    pub template: String,
    pub description: Option<String>,
    pub agent: Option<String>,
    pub model: Option<String>,
    pub runtime: Option<CommandRuntimeKind>,
    pub command: Option<String>,
    pub args: Option<Vec<String>>,
    pub stdin: Option<CommandStdinMode>,
    pub stdout: Option<CommandStdoutMode>,
    pub timeout_ms: Option<u64>,
    pub cwd: Option<String>,
    pub env: Option<Vec<String>>,
    pub output: Option<Vec<String>>,
}
```

### Headless plugin management (no `codegg plugin` CLI)

There is deliberately no `codegg plugin ...` process CLI. An early
`src/command/plugin.rs` Clap module (list/search/install over the old
marketplace service) was never wired into the root CLI and was removed
rather than preserved: it duplicated install policy instead of calling
the shared authority, and its marketplace tier model predates the
current manifest/policy implementation.

Headless plugin operations go through the shared authority instead:

- install/uninstall policy and path validation: `src/plugin/install.rs`
  (`install_from_path`, `install_from_url`, `uninstall`);
- lifecycle/management views: `src/plugin/management.rs`
  (`PluginManager`, also used by the TUI plugin commands);
- contribution inventory: `src/plugin/manifest.rs` / `registry.rs`.

A future headless plugin surface must call that shared authority
without duplicating install policy, and must add parser tests plus
docs in the same change.

### CommandRegistry (`crates/codegg-tui/src/command.rs:557`)

```rust
pub struct CommandRegistry {
    commands: Vec<Command>,
}
```

`COMMAND_REGISTRY` exposes the immutable built-in/global rows for
compatibility and tests. Each TUI `App` owns a `CommandRegistry` containing
those rows plus project-local commands discovered from its active
tab's explicit workspace root. Switching tabs replaces the project-local
catalog and re-filters the command palette; discovery never reads process
cwd. Dynamic commands cannot change daemon authorization or execution scope.
They are also **outside** the daemon's catalog: a dynamic source is a
separate trust class, and the desktop does not expose it.

### Built-in Commands (90 total)

The **90** is the length of the TUI's cached built-in rows, one row per
catalog identity. The daemon's catalog is the definition and carries **90**
command identities over **190** argument forms — **89** daemon-effect forms
and **101** frontend-effect forms — served by **83** `BuiltinSlashAction`
variants. The census guards the catalog, composer rows and effect routes.
It was **90** until M002 of `command-surface-projects-and-worktree-corrective`
folded `/models-refresh` into `/models refresh` — a fold removes an identity
without removing a behaviour. M003 of
`command-surface-and-dialog-management-corrective` then retired ten leaf
spellings and added the two parents `/edit` and `/tool`, taking it to **81**,
and M007 of the same line added `/statusline`, taking it to **82** at catalog
version **20**. The snippet line then added `/snippet`, taking it to **83** at
catalog version **23**. The `/test history` line then took the catalog to
version **24**. The retry line then added `/retry`, taking it to **84** at
catalog version **25**. The repos-panel line then added `/repos`, taking it to
**85** at catalog version **26**. The remote-hosts line then added `/ssh`,
taking it to **86** at catalog version **27**. The VIM-profile line then added
`/vim` and `/helix`, taking it to **88** at catalog version **28**. The Git-panel
line then added `/git`, taking it to **89** at catalog version **29**. The
debugger line then added `/debug`, taking it to **90** at catalog version **30**.
The two rows the reconciliation restores are `/advisor`, a daemon effect on
the shared advisor resolver, and `/toast`, a frontend effect that reads the
retained notification history.

M003 retired twenty leaf command identities by folding their operations into
eight families. Their forms are `/memory` (`list`, `forget`, `consolidate`,
`search`, `remember`), `/chat` (`actions`, `history`, `sync`, `read`, `send`),
`/terminal` (`attach`, `resume`, `show`, `focus`, `list`, `send`), `/shell`
(`list`, `show`, `expand`, `kill`, `rerun`), `/plugin` (`disable`, `doctor`,
`enable`, `info`, `install`, `remove`), `/research` (`open`, `runs`, `show`),
`/skill` (`promote`, `proposal`, `proposals`), and `/habit` (`dismiss`). The
`/plugin`, `/skill`, and `/habit` parents replace the former plural spellings.
Forms keep their own effect kind and capability; for example, research's
`open`, `runs`, and `show` forms remain frontend effects.

Representative built-ins:

| Command | Aliases | Description |
|---------|---------|-------------|
| `/init` | | Preview and explicitly publish bounded root `AGENTS.md` guidance |
| `/network` | | Set the child network policy: offline or unrestricted (`/network offline` / `/network unrestricted confirm`) |
| `/files` | | Browse project files |
| `/repos` | | Browse repositories and sessions (pinned sessions, repositories, remote hosts) |
| `/ssh` | | Manage SSH hosts |
| `/skill` | | Inspect effective skills and shadowed alternatives (`/skill [name]`); also `promote`, `proposal`, and `proposals` forms |
| `/open` | | M006-A: open one project-relative document in the editor primary view (`/open <path>`) |
| `/terminal` | `/term` | Open an interactive terminal in a box; forms: `attach`, `resume`, `show`, `focus`, `list`, `send`; `Shift+L` docks it into the side panel |
| `/chat` | | Show project chat; forms: `actions`, `history`, `sync`, `read`, `send` |
| `/panels` | `/panel`, `/panel-manager` | Side-panel manager: choose which panel the side column holds and bind its `Ctrl+1..Ctrl+0` hotkey. Same box as `⇧S`, but typed — so it also works mid-prompt, where `⇧S` is the letter `S` |
| `/git` | | Git panel: bare opens the box; forms `changes`, `history`, `diff [path]`, `stage <path>`, `unstage <path>`, `commit`, and `push` drive the hosted panel's existing workflow |
| `/debug` | | Debug panel: bare opens the box; forms `launch [label]`, `attach [label]`, `sessions`, `continue`, `pause`, `next`, `step-in`, `step-out`, `stop`, `breakpoints [file] [line]`, `threads`, `stack`, `variables`, `watch <expr>`, `console [command]`, `adapters`, and `configs` drive the hosted panel's daemon-owned debug sessions |
| `/connect` | | Add/configure a provider connection (catalog selection + credential form; Eggpool is one optional upstream) |
| `/connections` | `/connection`, `/select-connection` | Inspect/manage/select existing durable connections |
| `/exit` | `quit`, `q` | Exit the app |
| `/status` | | View status |
| `/policy` | | Show effective approval mode and sandbox profile |
| `/approval` | `/approval-mode` | Select approval mode (interactive/automatic/yolo) |
| `/sandbox` | `/sandbox-profile` | Select sandbox profile (read-only/workspace-write/full-host) |
| `/themes` | `/theme` | Switch theme |
| `/statusline` | | Choose which elements the status line shows; the selection is saved globally |
| `/snippet` | | Manage and insert daemon-owned snippets; forms: `add`, `edit`, `delete`, `import`, `export`; `/snippet <title>` inserts the stored body into the composer at the caret, verbatim |
| `/help` | | Help |
| `/sessions` | `resume`, `continue` | Switch session. `resume` stays the session-switch spelling; carrying on after a stopped turn is `/start` (below) |
| `/new` | `clear` | New session |
| `/stop` | | Interrupt the agent's running turn. Also `x` twice in Normal mode |
| `/start` | | Carry on after a stopped turn. Re-submits: a cancelled turn cannot be resurrected |
| `/share` | | Share session |
| `/unshare` | | Unshare session |
| `/rename` | | Rename session |
| `/compact` | `summarize` | Compact session |
| `/timeline` | | Jump to message |
| `/undo` | | Undo previous message |
| `/redo` | | Redo |
| `/export` | | Export session transcript |
| `/import` | | Import session |
| `/timestamps` | `toggle-timestamps` | Toggle timestamps |
| `/expand-all` | `expand-disclosures`, `collapse-all` | Expand or collapse every tool-call and reasoning disclosure in the transcript; the same gesture as the `Ctrl+Alt+O` chord |
| `/reasoning` | `reasoning-effort`, `thinking-budget` | Cycle extended thinking: default / effort / off |
| `/models` | `/model` | Switch model, or refresh model discovery; forms: `refresh` |
| `/agents` | | Open the "which panel?" box, then load the agent list into it; `Enter` in the list opens the agent's config editor |
| `/mcps` | | Manage MCP servers |
| `/plugin` | `/plugin-list`, `/plugin-ls` | List and manage plugins; forms: `disable`, `doctor`, `enable`, `info`, `install`, `remove` |
| `/tree` | | Show file tree |
| `/editor` | | Open editor |
| `/keybinds` | | Customize keybindings |
| `/context` | | View context window usage |
| `/cost` | | View token usage and cost |
| `/usage` | | View rate limits and quota |
| `/stats` | `/tui-stats` | View session analytics and cost breakdown |
| `/subagent-send` | | Address the next composer prompt to one running subagent (`<name>` or `<task id>`, or bare for the focused tab); `/subagent-send off` clears it. Sends `TurnSteer` to the **parent turn** — the agent running now reads it and decides whether to relay |
| `/queue` | | Open this session's waiting-prompt box: `j`/`k` move, `r` refresh, `a` add (text then delay), `e` edit in place, `[`/`]` reorder, `d` delete, `s` send the selected prompt to the turn running now |
| `/tui` | `fullscreen` | Toggle fullscreen mode |
| `/tts` | `voice` | Toggle text-to-speech |
| `/loop` | | Schedule periodic task |
| `/tasks` | | List background tasks |
| `/memory` | | Memory dashboard and `list`, `forget`, `consolidate`, `search`, `remember` forms |
| `/habit` | | Inspect workflow habit candidates; `dismiss` a candidate |
| `/edit` | | Durable edit checkpoints; forms: `undo`, `reapply`, `checkpoints`. The bare form is a **placeholder**: it prints the family's verbs and performs no effect |
| `/tool` | | Tool diagnostics; forms: `backends`, `contracts`. The bare form is a **placeholder**: it prints the family's verbs and performs no effect |
| `/logs` | | Show recent daemon log lines and past toast notifications |
| `/toast` | | Show the retained notification history without the daemon log lines |
| `/nodes` | | Eggwork M002: show the configured remote nodes' host telemetry |
| `/worktree` | | Manage, create and switch between this project's worktrees; `new [<name>]` creates one and launches onto it |
| `/pr` | | GitHub pull requests |
| `/issue` | `bugs`, `features` | GitHub issues |
| `/lsp` | | LSP control, diagnostics and semantic workflows: `status`, `servers`, `capabilities <server-key>`, `errors <server-key>`, `root <path>`, `restart <server-key>`, `stop <server-key>`, `cache status`, `cache clear`, `context diagnostics [path]`, `repair local <path[:line]>`, `repair test <test-file> [failure-text]`, `repair cross <primary> [related...]`, `review file <path>`, `impact <path:line:col>`, `interface <path[:symbol]>`, `call-neighbors <path:line:col> [incoming/outgoing/both]`. `cache`, `context`, `repair`, and `review` are navigation-only groups, not executable forms. |
| `/review-change` | `/preview-review` | Review a pending agent change before applying it: `<preview-id>` to open one (M006-E: `[a]` applies or `Esc` rejects), `patch [path]` for the working-tree diff, `files` for the changed-file panel |
| `/research` | | Run research on a question; `open`, `runs`, and `show` forms inspect results |
| `/security-review` | | Security review of changed files; `show [run-id]` reopens the result panel without a rerun, `cancel` stops an in-flight run |
| `/shell` | | Inspect recent shell runs with `list`, `show`, `expand`, `kill`, and `rerun` forms |
| `/test` | | Run supervised tests |

`/checkpoint` was removed: it was registered without any execution
branch and no session-checkpoint operation with the promised semantics
exists (goal checkpoints are goal-scoped via `/goal checkpoint`; edit
checkpoints list via `/edit checkpoints`). It is not redirected.

### Retired spellings

M003 of `command-surface-and-dialog-management-corrective` retired ten leaf
spellings and made each of their operations reachable under a family instead.
A retired spelling resolves to **nothing**: it is not redirected, so a script
that still calls it fails loudly rather than quietly doing something else.

| Retired spelling | Replaced by |
|---|---|
| `/agent` | `/agents` |
| `/tests` | `/test` |
| `/thinking` | `/reasoning`. The toggle it wrapped is gone: expanded reasoning bodies always render, and per-block disclosure plus `/expand-all` are the only controls |
| `/task` | `/tasks` |
| `/task-del` | — retired outright. A durable schedule can no longer be deleted from any surface |
| `/edit-undo` | `/edit undo` |
| `/edit-reapply` | `/edit reapply` |
| `/edit-checkpoints`, `/checkpoints`, `/history` | `/edit checkpoints` |
| `/tool-backends`, `/tools`, `/backends` | `/tool backends` |
| `/tool-contracts` | `/tool contracts` |

The bare `/edit` and `/tool` forms are placeholders under the same rule: they
print the family's own verbs and perform no effect.

### Dynamic Commands

Dynamic commands from config and files are appended to built-in commands.
Built-in commands take precedence.

## Configuration Surface

### Config file (`codegg.jsonc`)

```jsonc
{
  "commands": {
    "my-command": {
      "template": "Do something with {args}",
      "description": "My custom command",
      "agent": "build",
      "model": "claude-3.5-sonnet"
    }
  }
}
```

### Process-backed config

```jsonc
{
  "commands": {
    "quota": {
      "description": "Show quota",
      "runtime": "process",
      "command": "python3",
      "args": ["scripts/quota.py"],
      "stdout": "text",
      "timeout_ms": 5000
    }
  }
}
```

### File-based commands

Place `.md` files in `command/` or `commands/` directories under the active
project's explicit workspace root (never the process cwd). Frontmatter
supports: `description`, `agent`, `model`, `template`, `runtime`,
`command`, `args`, `stdin`, `stdout`, `timeout_ms`, `cwd`, `env`, `output`.

## Invariants & Gotchas

- **One catalog, not two.** The daemon's catalog in
  `crates/codegg-core/src/command_catalog.rs` is the single definition of
  every command's identity, name, aliases, description, kind and argument
  shape. The TUI's registry is a cache of it; the desktop renderer holds
  **no** command list, **no** command names, and **no** command-kind table.
  `scripts/check_command_catalog_ownership.py` fails the build if a second
  catalog appears in the daemon, the TUI, the desktop host, or the renderer.
- **A command's name is addressable by its own identity.** Two commands may
  share one effect without becoming two commands: `/memory` and `/memory list`
  use the same catalog identity with different forms. A form is not a second
  identity.
- **The diff view is daemon-owned.** `/review-change patch` is a **daemon
  effect**: the daemon resolves the checkout from its own durable binding,
  reads the bytes through the read-only git fact layer and answers with the
  diff's own bytes (`src/core/daemon_git.rs`). The frontend sends the form to
  the daemon through `CoreRequest::CommandExecute` and renders the answer
  (`crates/codegg-tui/src/commands/diff.rs`); it no longer spawns `git` and reads the
  working tree itself. Every invocation opens a **canonical `Run`**. The read
  was the `diff` id when M007-I made it daemon-owned; M003 folded that id into
  this form without changing who executes it.
- **A kind is never inferred.** A form's kind comes from the catalog. The
  daemon may never execute a frontend-effect form, and the frontend may
  never execute a daemon-effect form directly — a daemon effect goes
  through `CoreRequest::CommandExecute`, and the daemon authorizes it under
  `command.execute` and audits it as a canonical `Run`.
- **A kind is a claim; the route is the evidence.** A form's declared kind says
  which side of ADR-0052 executes it, so a kind that disagrees with the
  execution path is a catalog defect rather than a frontend choice. On the
  daemon side the evidence is the effect table in
  `src/core/daemon_commands.rs`: a `DaemonEffect` form with no row and no
  refusal is an unserved claim, and `docs/command-surface-exemptions.toml`
  records each one by owner. On the frontend side the evidence is the declared
  action a form names in `crates/codegg-core/src/frontend_action.rs` **and the
  handler that action dispatches** — a declared action nothing dispatches is
  the same defect wearing the other hat, which is why a reclassified form is
  wired to its handler rather than merely declared.
- **Built-in count is 90**: Guarded by
  `built_in_command_count_matches_release_docs` and
  `command_docs_count_matches_registry` in `crates/codegg-tui/src/command.rs`. The
  docs test parses this file and fails on drift, so update the test
  assertion and every count in this doc together when adding built-ins.
  The authoritative catalog is `CommandRegistry::built_in_commands`.
- **No `subtask` field anywhere**: Neither `src/command::Command` nor
  `CommandConfig` declares `subtask`; a grep across `src/` and
  `crates/` returns nothing.
- **`find_command_files()` is async wrapper**: Internally calls the sync
  `find_command_files_sync()`. `load_command_from_file()` is truly async via
  `tokio::fs`; `load_command_from_file_sync()` is its blocking sibling.
- **Template ordering is deterministic**: Keys sorted before replacement.
- **The representative table above is not exhaustive**: the registry is the
  authority, and `CommandRegistry::built_in_commands()` is the only list of
  record. Aliases participate in the reservation set — a dynamic command
  whose *name or alias* collides with a built-in loses.

## Testing

```bash
cargo test -p codegg -- command     # Command module unit tests

# The three count guards, individually
cargo test -p codegg -- built_in_command_count_matches_release_docs
cargo test -p codegg -- command_docs_count_matches_registry
cargo test -p codegg -- command_docs_builtin_slash_action_variant_count_matches_source

# Registry/action coherence
cargo test -p codegg -- every_builtin_action_is_referenced_by_a_canonical_command
cargo test -p codegg -- every_builtin_entry_has_coherent_action
```

The `built_in_command_count_matches_release_docs` test ensures the
90 count stays in sync with this documentation. The two
`command_docs_*` tests parse **this file** and fail on drift, so a count
bump means updating this document and the registry pin together. The
`command_docs_*` pair also guards the `BuiltinSlashAction` variant count
that the registry-length guard cannot see.
## Related Docs

- [tui.md](tui.md) — TUI command input handling and dispatch
- [agent.md](agent.md) — Agent execution with command templates

## Source verification

Checked 2026-12-17 the `/files` (`Browse project files`) and `/open` (`project-relative document`) rows against `crates/codegg-tui/src/command.rs::built_in_commands`, `crates/codegg-core/src/command_catalog.rs` (description and summary parity), and the `/open` usage and containment diagnostics in `crates/codegg-tui/src/commands/editor.rs`.

Verified 2026-10-23 against `crates/codegg-tui/src/command.rs`, `src/command/mod.rs`,
`crates/codegg-config/src/schema.rs`, `crates/codegg-config/src/paths.rs`
and the root `Cargo.toml`.

Changes made in this pass:

- **Two stale source anchors.** The `CommandRegistry` section heading said
  `crates/codegg-tui/src/command.rs:458` while the verification paragraph below already
  said `:500`; the struct is at `:500`. The `CommandConfig` heading said
  `crates/codegg-config/src/schema.rs:1416` and the verification paragraph
  said `:1821`; the struct declaration is at `:1823`. The document
  contradicted itself on both, and neither matched source.
- **The config file name was wrong.** The document named
  `opencode.jsonc` in two places. The config layer resolves
  `codegg.jsonc` / `codegg.json` / `config.json`
  (`crates/codegg-config/src/paths.rs:66`), and the `commands` section is
  `Option<HashMap<String, CommandConfig>>` on the config schema
  (`schema.rs:254`). Renamed both occurrences.
- **The representative table had a duplicate `/init` row** (it appeared
  twice) and was missing two aliases the registry actually declares:
  `/connections` has `/connection` and `/select-connection`, and `/themes`
  has `/theme`. Removed the duplicate and added the aliases.
- **Added three built-ins the table omitted**: `/network` (the per-principal
  network intent policy — the command that moved the count to 168),
  `/files` and `/skills`.
- **"in CWD" was wrong for file-based commands.** Discovery runs from the
  active project's explicit workspace root (`find_command_files_sync`
  joins `command`/`commands` onto the given base), never the process cwd.
- **Added `load_command_from_file_sync`** — the blocking sibling of the
  async `load_command_from_file()` — and named
  `find_command_files_sync()`.
- **Added the alias-reservation rule** to the invariants: a dynamic
  command whose *name or alias* collides with a built-in loses, not only
  on a name collision.
- **Rewrote the Testing section** to name the three count guards and the
  two registry/action coherence guards individually instead of repeating
  the same `cargo test -p codegg -- command` line twice.

Verified accurate and left unchanged: the count claims stated above — both
re-measured against source (the built-in registry length and the
`BuiltinSlashAction` variant count match the numbers in the header);
`CommandDomain` (11, `command.rs:22`),
`CommandScope` (2, `command.rs:56`), `CommandSource` (4, `command.rs:76`),
`CommandCategory` (3, `command.rs:10`), `CommandAction` (5,
`command.rs:316`), the TUI `Command` struct fields (`command.rs:325`), core
`Command` (`src/command/mod.rs:39`), `ProcessCommandSpec`
(`src/command/mod.rs:12`), `execute_command_template`
(`src/command/mod.rs:320`), the `CommandConfig` field list, the
`command`/`commands` directory names, the `PluginCommandRun` /
`PluginCommandFinished` / `dispatch_builtin_command` symbols, the
absence of any `subtask` field in `src/` and `crates/`, and that
`/checkpoint` is absent from the registry (its only remaining occurrence
is the `CommandDomain::Execution` keyword list).

Both count-guard tests live in `crates/codegg-tui/src/command.rs`
(`built_in_command_count_matches_release_docs` at `:1277`,
`command_docs_count_matches_registry` at `:1429`, and
`command_docs_builtin_slash_action_variant_count_matches_source` at
`:1465`); the latter two parse this document, so they fail when it
drifts.

### Pass of 2026-10-25 (M007-D)

Re-verified against `crates/codegg-tui/src/command.rs` while closing the daemon-owned
command catalog milestone.

- **Six stale source anchors, all in `crates/codegg-tui/src/command.rs`.** The two section
  headings pointed at `:281` (the `Command` struct, actually `:325`) and
  `:500` (the `CommandRegistry`, actually `:557`). `CommandAction` was cited
  at `:313` (actually `:316`), the `Command` struct at `:322` (actually
  `:325`), and the three count-guard tests at `:1217`/`:1364`/`:1400`
  (actually `:1277`/`:1429`/`:1465`). Every anchor was re-read against
  source; the counts they guarded were correct at that pass and this pass
  re-measures them above.
- **The anchors below were already correct** and are left unchanged:
  `BuiltinSlashAction` `:112`, `CommandCategory` `:10`, `CommandDomain`
  `:22`, `CommandScope` `:56`, `CommandSource` `:76`.

### Earlier passes

Verified 2026-10-13 against `crates/codegg-tui/src/command.rs` and `src/command/mod.rs`,
re-verified 2026-10-19 after C007 added `/subagent-send`, and re-verified
2026-10-20 after Eggwork M002 added `/nodes`, and re-verified
2026-10-23 after the TUI text-rendering line added `/expand-all`:
both count-guard tests pass at each pass; the current numbers are those in
the header, and every `(\d+)\s+(hardcoded|built-in|total)` plus
`[Cc]ount is (\d+)` match in this document resolves to the header's count.
The 2026-11-26 pass then removed `/projects` (alias `/project`) and
`/workspaces`. The `command-surface-projects-and-worktree-corrective` line
then renamed `/workspace` back to `/projects` and folded `/models-refresh`
into `/models refresh`, which is why the current count is three lower than
the number this paragraph recorded at the time.
Also verified the built-in registry length, `BuiltinSlashAction`
(the header's variant count, `command.rs:112`), `CommandDomain` (11, `command.rs:22`),
`CommandScope` (2, `command.rs:56`), `CommandSource` (4, `command.rs:76`),
`CommandCategory` (3, `command.rs:10`), `CommandAction`
(5, `command.rs:316`), the TUI `Command` struct fields
(`command.rs:325`), `CommandRegistry` (`command.rs:557`), core `Command`
(`src/command/mod.rs:39`), `ProcessCommandSpec`
(`src/command/mod.rs:12`), `execute_command_template`
(`src/command/mod.rs:320`), `CommandConfig`
(`crates/codegg-config/src/schema.rs:1821`), and that `/checkpoint` is
absent from the registry (its only remaining occurrence is the
`CommandDomain::Execution` keyword list).

Corrected again 2026-10-19 while closing the corrective addendum: the 2026-10-13
pass above had been edited in place without re-reading source, so this paragraph
asserted `command.rs:1181`/`:298`/`:307`/`:485`/`schema.rs:1416` for five
anchors that had all moved, and the body of this document still claimed **149**
`BuiltinSlashAction` variants while this paragraph claimed 158. The five anchors
and the 149 are corrected above against source on 2026-10-19.

149 is worth recording rather than quietly fixing, because it is the third
distinct wrong figure these pins have carried (156 at the 2026-10-13 pass, 157
before C007, 158 after) and no guard saw any of them:
`command_docs_count_matches_registry` matches only `(\d+)\s+(hardcoded|built-in|total)`
and `[Cc]ount is (\d+)`, so a `N variants` claim is invisible to it.
`command_docs_builtin_slash_action_variant_count_matches_source` now covers
it. (The name was wrong until 2026-10-21: this paragraph credited a guard
called `command_docs_enum_variant_counts_match_source`, which does not exist
in the tree — the two `N variants` claims were, in fact, uncovered until
`command_docs_builtin_slash_action_variant_count_matches_source` was added.)

The **159** was the fourth distinct figure these pins have carried, and the
158 was not merely stale: Eggwork M002 added `/nodes` to the
`BuiltinSlashAction` enum and to the registry, but omitted it from
`all_builtin_variants()`. The registry therefore referenced 159 distinct
builtin actions while the exhaustive list held 158, and the "no surplus"
arm of `every_builtin_action_is_referenced_by_a_canonical_command` failed.
The M002 closure recorded that both count-guard tests passed; they did
not, and the `N variants` claim stayed invisible to
`command_docs_count_matches_registry` because the registry-length guard
does not read it. Corrected on 2026-10-20 while closing Eggwork M004:
`BuiltinSlashAction::Nodes` was added to `all_builtin_variants()`, and the
two `N variants` claims in this document were corrected to 159 against the
enum. The lesson repeats the one above — a count that is only asserted
against a *different* count is not a count that is checked.

Re-verified 2026-10-21 after this branch was rebased onto `main`; the totals
below are the ones that rebase produced, and `/toast` has since moved them to
169 and 161 (§ the count note below). The merged
tree held **168** built-in commands and **160** `BuiltinSlashAction` variants,
one more than either side alone: `main` registered `/nodes` and this branch
registered `/network`, and each side's pin had reached 167 commands and 159
variants on its own. The two `N variants` claims in this document are therefore
corrected to 160, and the five source anchors above are re-read against the
merged tree — `CommandAction` moved from `command.rs:309` to `:313`, the TUI
`Command` struct from `:318` to `:322`, `CommandRegistry` from `:496` to
`:500`, the count test from `:1209` to `:1217`, and `CommandConfig` from
`schema.rs:1493` to `:1821`.

Corrected this pass: the paragraph above previously carried three mutually
inconsistent figures ("asserts 157", "resolves to 157", "150 variants")
alongside a stale registry total, left over from earlier partial updates.
All now read from source on 2026-10-12. The bump is `/panels`, the second
spelling of the side-panel manager: `⇧S` is the letter `S` in Insert mode,
so without a typed route the switcher became unreachable mid-prompt once
`Ctrl+Alt+W` was retired.

Verified 2026-10-06 against source after upstream `2573f9c0` ("Decision runtime
ownership migration and M006 closure"), which added 30 lines near the top of
`crates/codegg-config/src/schema.rs`. Corrected: `CommandConfig`
`crates/codegg-config/src/schema.rs:1381`->`:1416` in both the section heading
and the note below it, re-checked to land on the struct declaration. No
`src/command/` reference in this document was affected.

One row moved on **2026-10-23** when the TUI text-rendering line added its
expand-all gesture: the built-in command count is **167** and the
`BuiltinSlashAction` variant count is **159**. The new command is
`/expand-all` (aliases `expand-disclosures`, `collapse-all`), which expands or
collapses every tool-call and reasoning disclosure in the transcript; it is the
same gesture as the `Ctrl+Alt+O` chord and dispatches to the same handler, so
the toast is identical. The count pins live in two files and move together:
`built_in_command_count_matches_release_docs` in `crates/codegg-tui/src/command.rs` (the
registry length) and `command_docs_count_matches_registry` (this document's
counts, which the test parses and fails on drift). The variant total has its
own source-backed assertion,
`command_docs_builtin_slash_action_variant_count_matches_source`, which reads
the `(N variants` claims here against the enum. The two `N variants` claims in
this document were corrected to 159 against the enum, and the four
built-in-total claims to 167 against the registry; the **2026-10-21** paragraph
above is left as it was written, because it is a dated historical record of
that merge rather than a live claim.

Re-verified 2026-10-25 against `crates/codegg-core/src/command_catalog.rs`
(`CommandKind` `:37`, `CommandCatalog` `:175`, `the_catalog()` `:3178`,
`bounds` `:186`, `check_catalog_bounds()` `:3234`),
`crates/codegg-core/src/frontend_action.rs` (`FrontendAction` `:41`,
`action_for_form()` `:323`), `src/core/daemon_commands.rs`
(`build_inner_request()` `:189`, `serves_form()` `:638`) and
`crates/codegg-tui/src/command.rs`: the cached built-in rows still number **167** and
`BuiltinSlashAction` still has **159** variants, byte-identical to
`origin/main` (`cb4ceed9d`). The daemon's catalog carries **159** commands
over **167** argument forms — 126 daemon-effect forms and 41 frontend-effect
forms.

Re-verified 2026-11-29 for CSC M003, which folded three command families and is
the last measurement in this log: the cached built-in rows number **137** and
`BuiltinSlashAction` has **131** variants; the daemon's catalog carries **131**
commands over **157** argument forms — **100** daemon-effect forms and **57**
frontend-effect forms — at catalog version **8**. Three folds produced that
shape. Seventeen `/lsp-*` ids became the seventeen forms of `/lsp`; the family
is seventeen rather than twenty-six because the nine ids that could not execute
were deleted first, not folded. `diff`, `/review`'s dialog row,
`security-review-show` and `security-review-cancel` became the `patch` and
`files` forms of `/review-change` and the `show` and `cancel` forms of
`/security-review`. The second `/stats` row went away, because `/tui-stats` was
already the catalog's declared alias of `/stats` and a second row was a second
identity for one command. Every paragraph above this one is a dated record of
the tree it measured rather than a live claim; the live counts are the ones in
*How It Works* and the built-in table there, and
`command_docs_count_matches_registry` parses them.

Re-verified 2026-11-29 for CSC M005: the cached composer rows remain **137**
(with **131** `BuiltinSlashAction` variants), while all **137** composer rows
now have catalog identities. The catalog carries **137** commands over **163**
forms — **100** daemon-effect and **63** frontend-effect — at version **9**.
The four remaining dialog rows and two template rows are catalog-owned frontend
effects; the census and ownership guard cover all five `CommandAction` arms.

Re-verified 2026-11-29 for CSC M004: the cached built-in rows and
`BuiltinSlashAction` variants number **102**, while the daemon catalog carries
**108** identities over **147** forms — **86** daemon-effect and **61**
frontend-effect forms — at catalog version **10**. The census has no stubs,
duplicates, unexecutable rows, or out-of-guard rows.

Re-verified 2026-11-29 for M003: the cached built-in rows number **88**
over **82** `BuiltinSlashAction` variants; the daemon catalog carries
**88** identities over **147** forms — **86** daemon-effect and **61**
frontend-effect forms — at catalog version **12**. The census reports no
duplicates, stubs, unexecutable rows, or out-of-guard rows.

Re-verified 2026-11-29 for command-hierarchy M004: the catalog still carries
**88** identities over **147** forms — **86** daemon-effect and **61**
frontend-effect forms — and advances to version **13** for the seven LSP path
re-spellings.

Re-verified 2026-11-30 for the reconciliation with `main`'s command-hierarchy
closeout: the cached built-in rows number **90** over **84**
`BuiltinSlashAction` variants, and the daemon catalog carries **90** identities
over **149** forms — **87** daemon-effect and **62** frontend-effect — at
catalog version **14**. The delta from M003's final measurement is exactly the
two commands the fold could not see, because they landed on the feature branch
after its fork point: `/advisor` (a daemon effect on the shared advisor
resolver) and `/toast` (a frontend effect over the retained notification
history).

Re-verified 2026-12-04 for the snippet milestone: the cached built-in rows
number **83** over **78** `BuiltinSlashAction` variants, and the daemon catalog
carries **83** identities over **158** forms — **88** daemon-effect and **70**
frontend-effect forms — at catalog version **23**. The delta from the previous
measurement is exactly `/snippet`: one command identity, six frontend-effect
argument forms (`""`, `add`, `edit`, `delete`, `import`, `export`) and one
`BuiltinSlashAction` variant. Measured with `scripts/command_surface_census.py`
(`composer_rows=83`, `catalog_ids=83`, `builtin_rows=78`, `dispatch_arms=78`,
`effect_rows=88`) and read from
`crates/codegg-tui/src/command.rs::CommandRegistry::built_in_commands`,
`crates/codegg-tui/src/command.rs::all_builtin_variants` and
`crates/codegg-core/src/command_catalog.rs::catalog_version`. The counts this
pass replaced were **82** built-in rows, **77** variants, **152** argument
forms and **64** frontend-effect forms; every one of them was measured against
the source rather than adjusted to make a test pass.

Re-verified 2026-12-16 for Milestone 006: `/retry` is the **84**th built-in row
over **79** `BuiltinSlashAction` variants, and the daemon catalog carries **84**
identities over **159** forms at catalog version **25** (`catalog_ids=84`,
`composer_rows=84`, `builtin_rows=79`, `dispatch_arms=79`, `effect_rows=89` from
`scripts/command_surface_census.py`). The catalog-version sentence was corrected
from 24 to 25 after `/test history` was found to hold version 24; the retry line
added `/retry`, one daemon-effect command form at catalog id `retry`, and one
`BuiltinSlashAction::Retry` variant, verified against
`crates/codegg-core/src/command_catalog.rs` and
`crates/codegg-tui/src/command.rs`.

Re-verified 2026-12-18 for the repos-panel milestone: `/repos` is the **85**th
built-in row over **79** `BuiltinSlashAction` variants (it opens `Dialog::Repos`
and adds no variant), and the daemon catalog carries **85** identities over
**161** forms — **89** daemon-effect and **72** frontend-effect — at catalog
version **26** (`catalog_ids=85`, `composer_rows=85`, `builtin_rows=79`,
`dispatch_arms=79`, `effect_rows=89` from
`scripts/command_surface_census.py`). The previous 159-form / 70-frontend-effect
figures were stale by one frontend form already; the measured counts above come
from the census and `crates/codegg-core/src/command_catalog.rs`.

Re-verified 2026-12-20 for the remote-hosts UI: `/ssh` is the **86**th built-in
row over **79** `BuiltinSlashAction` variants (it opens `Dialog::Ssh` and adds no
variant), and the daemon catalog carries **86** identities over **162** forms —
**89** daemon-effect and **73** frontend-effect — at catalog version **27**
(`catalog_ids=86`, `composer_rows=86`, `builtin_rows=79`, `dispatch_arms=79`,
`effect_rows=89`, `dialog_rows=5` from `scripts/command_surface_census.py`).
Verified against `crates/codegg-core/src/command_catalog.rs`,
`crates/codegg-core/src/frontend_action.rs` and
`crates/codegg-tui/src/command.rs`.

Re-verified 2026-12-20 for the VIM-profile milestone: `/vim` and `/helix` (alias
`/hx`) are the **87**th and **88**th built-in rows over **81**
`BuiltinSlashAction` variants, and the daemon catalog carries **88** identities
over **164** forms — **89** daemon-effect and **75** frontend-effect — at
catalog version **28** (`catalog_ids=88`, `composer_rows=88`, `builtin_rows=81`,
`dispatch_arms=81`, `effect_rows=89`, `dialog_rows=5` from
`scripts/command_surface_census.py`). Verified against
`crates/codegg-core/src/command_catalog.rs`,
`crates/codegg-core/src/frontend_action.rs` and
`crates/codegg-tui/src/command.rs`.
