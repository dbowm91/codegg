# CLI reference

This page covers common commands and flags. For the current command list and
all options, run `codegg --help` or `codegg <command> --help`.

## Contents

- [Running without a subcommand](#running-without-a-subcommand)
- [Global flags](#global-flags)
- [Sessions](#sessions)
- [Providers and credentials](#providers-and-credentials)
- [Configuration and diagnostics](#configuration-and-diagnostics)
- [Daemon](#daemon)
- [SSH trust and node](#ssh-trust-and-node)
- [Non-interactive use](#non-interactive-use)
- [MCP, ACP and plugins](#mcp-acp-and-plugins)
- [Research](#research)
- [Shell completions](#shell-completions)
- [Upgrade](#upgrade)

## Running without a subcommand

With no subcommand, `codegg` opens the TUI. These startup forms are the
common ones:

```bash
codegg                                  # start a new session
codegg -c                               # resume the most recent session
codegg -s <session-id>                  # open a specific session
codegg --fork <session-id>              # fork a session
codegg --no-session                     # ephemeral run, no persistence
codegg -m anthropic/claude-sonnet-4-20250514   # pick a model
codegg -a build                         # pick an agent
codegg --cwd /path/to/project           # choose the workspace
codegg -m anthropic/claude-sonnet-4-20250514 --run "Explain this project"   # one prompt, then exit
```

`--model` accepts either `provider/model-id` or a bare `model-id`. The
`provider/model` form is unambiguous and is what the examples here use.

## Global flags

| Flag | Meaning |
|---|---|
| `-c`, `--continue-session` | Resume the most recent session. Conflicts with `--session`, `--fork`, and `--no-session`. |
| `-s`, `--session <SESSION>` | Open a specific session. |
| `--fork <FORK>` | Fork the given session. |
| `--no-session` | Run without persisting a session. |
| `-m`, `--model <MODEL>` | Override the model. |
| `-a`, `--agent <AGENT>` | Override the agent. |
| `-p`, `--run <PROMPT>` | Run one prompt and exit. |
| `-f`, `--format <text\|json>` | One-shot output format. Default: `text`. `--output-format` is an alias. |
| `-q`, `--quiet` | Hide status messages in non-interactive mode. |
| `--cwd <DIRECTORY>` | Set the initial working directory. It must already exist. |
| `-v`, `--verbose` | Increase verbosity: `-v` info, `-vv` debug, `-vvv` or more trace. |
| `--approval-mode <MODE>` | `interactive`, `automatic`, or `yolo`. |
| `--sandbox <PROFILE>` | `read-only`, `workspace-write`, or `full-host`. |
| `--yolo` | Alias for `--approval-mode yolo`. |
| `--standalone` | Run the core in-process without the singleton daemon. |

`--cwd` selects the initial workspace. The `session_working_directory` tool
can set a default subdirectory during a session, but it does not change the
project identity or workspace security boundary.

Approval mode and sandbox are independent. Automatic approval does not grant
host-level filesystem access. CodeGG refuses constrained Bash or Python
commands when the operating system cannot enforce the requested filesystem
sandbox. Use `full-host` only when you intend to opt out of CodeGG filesystem
containment. Constrained processes receive private temporary space. Shared
`/tmp` and global user caches are not writable grants. Filesystem containment
does not isolate network access or every IPC channel. On macOS, Seatbelt allows
broad reads and preserves descriptors opened before confinement. See
`architecture/security.md` for backend-specific guarantees and limits, and
`docs/tui.md` for approval controls.

## Sessions

```bash
codegg sessions                    # list sessions for the current project
codegg sessions --archived         # include archived sessions
codegg session <session-id>        # inspect one session
codegg export <session-id>         # export to stdout
codegg export <session-id> -o session.json
codegg import session.json         # import a session
```

These commands use the project-local database at
`<project>/.codegg/sessions.db`. CodeGG creates and migrates it on first use,
including when the project has not been opened in the TUI.

Sessions created by the TUI are persistent by default and can be resumed
across restarts.

### `launch`

```bash
codegg launch --project <project-id>                    # new session, fresh checkout
codegg launch --project <project-id> --branch feature/x  # on a named branch
codegg launch --project <project-id> --base main         # from a base branch or tag
codegg launch --project <project-id> --fork <session-id> # fork history into a new checkout
codegg launch --project <project-id> --worktree <worktree-id>  # use an existing checkout
codegg launch --project <project-id> --idempotency-key k1      # retry-safe launch
```

`codegg launch` places a session in an **isolated managed checkout**. It
goes through the daemon, because the daemon owns the durable launch
record, the worktree service and the workspace registry.

The launch is **idempotent**: a retry with the same `--idempotency-key`
and the same request converges on the original launch instead of
allocating a second checkout. A retry with the same key and a *different*
request is refused. Without `--idempotency-key`, every invocation is a
distinct launch.

`--worktree new` (the default) allocates a fresh managed checkout;
`--worktree <worktree-id>` adopts a checkout the caller is already
authorized for. `--base` names a branch or tag to create the checkout
from; `--branch` names the branch to create it on.

Shared-checkout execution is not available: a launch always places the
session in its own isolated checkout.

## Providers and credentials

```bash
codegg providers                    # list providers your config can use
codegg models                       # list models across configured providers
codegg models -p anthropic          # list one provider's models
```

These read your actual configuration and credentials rather than a static
list, so the output changes with what you have configured. See
`docs/providers.md`.

When one provider has several connections, each is listed under its name and
addressed as `provider:name/model`:

```bash
codegg models                              # every connection, by name
codegg exec --model openai:work/gpt-4o "..."  # one named connection
```

`provider/model` keeps working while exactly one connection of that provider
is active, and is refused as ambiguous once several are.

The encrypted credential store:

```bash
printf '%s' "$OPENAI_API_KEY" | codegg auth set-key openai
codegg auth status                  # account ids only; never secrets
codegg auth logout openai
```

`auth set-key` reads the key from stdin, so it does not appear in shell
history. On a fresh profile, the first protected write creates a managed master
key automatically. See `docs/providers.md` for credential resolution details.

### Importing connections into the configuration file

```bash
codegg connections import --dry-run   # report what would be imported
codegg connections import             # write the declarations
```

The import migrates the connections that predate the configuration file into
it, once. The daemon owns both the catalog and the file, so the command runs
there; it is local-only, because it rewrites your own global configuration
file. A dry run reports what a real run would take and writes nothing. See
`docs/providers.md` for the candidate and shadowing rules.

## Configuration and diagnostics

```bash
codegg validate                     # validate the auto-detected config
codegg validate --config ./my.jsonc # validate a specific file
codegg edit                         # open the config in $EDITOR
codegg edit --config ./my.jsonc     # open a specific file
codegg edit --project               # open the project-local config
codegg edit --editor hx             # override $VISUAL/$EDITOR
codegg doctor                       # run every diagnostic subsystem
codegg doctor providers             # one subsystem
```

### `edit`

`edit` opens a config file in your editor, creating it (and its directory)
first if it does not exist so the editor always gets a real path to write.

The editor is resolved in this order:

1. `--editor <cmd>`
2. `$VISUAL`
3. `$EDITOR`
4. the first of `hx`, `vim`, `vi`, `nano` found on `PATH`

`$VISUAL` outranks `$EDITOR` per the usual Unix convention, because `$VISUAL`
marks the full-screen editor you prefer for interactive editing while
`$EDITOR` is often left as a line-oriented default. Both may be multi-word or
quoted (`EDITOR="code --wait"`, `EDITOR="/opt/My Editor/hx"`). If the named
editor is missing, CodeGG reports the spawn failure instead of silently
choosing a different program.

Which file gets opened, highest precedence first: `--config <path>`, then a
project config discovered from the working directory (`.codegg/codegg.jsonc`),
then the global config. `--project` forces the project-local file, creating it
if no project config exists yet.

After the editor exits, `edit` re-reads the file and reports whether it still
parses. Parse or validation errors go to stderr, but do not change the exit
status because editing itself succeeded. Run `codegg validate` to confirm.

`doctor` takes an optional positional subsystem:

| Subsystem | What it reports |
|---|---|
| `all` | Everything below (the default). |
| `search` | eggsearch backend, MCP tool coverage, output caps, provider degradation. |
| `mcp` | Configured MCP servers and their connection state. |
| `lsp` | Language-server registry and per-gate exposure state. |
| `deterministic-tools` | `eggsact` backend, profile, and tool visibility counts. |
| `providers` | Configured providers. Read-only; makes no network probes. |
| `credentials` | Stored credential metadata. Never prints secrets. |
| `installation` | Owned runfiles, helper/sidecar state, and the sandbox kernel probe. |
| `session` | The turn request ledger: row count, the last attempt's identity and digests, and whether a body is present. Never prints bodies. |

`doctor` exits 0 even when it reports problems. Read the output, not only the
exit code.

`--subsystem <name>` still parses as a deprecated alias for the positional
form. Prefer the positional spelling.

## Daemon

```bash
codegg daemon status                # is it running, and where
codegg daemon logs                  # tail recent daemon logs
codegg daemon logs --lines 200
codegg daemon start                 # run the daemon (BLOCKS - see below)
codegg daemon stop                  # stop it
codegg daemon attach                # attach the TUI to it
codegg daemon attach --new          # attach with a new session
codegg daemon scratch-usage         # measure the daemon-owned scratch cache
codegg daemon scratch-reclaim --tree <digest>   # dispose of one scratch tree
```

**`codegg daemon start` runs in the foreground.** It acquires the singleton
lock, binds the socket, and stays there until stopped. It does not fork or
detach, so run it in a separate terminal or background it. If a healthy daemon
already holds the lock, the command prints a message and exits 0.

You rarely need to do this by hand: a plain `codegg` connects to an existing
daemon or starts one automatically. See `docs/daemon.md`.

### Scratch measurement and reclamation

```bash
codegg daemon scratch-usage                     # the daemon's last snapshot
codegg daemon scratch-usage --refresh           # take a fresh measurement
codegg daemon scratch-usage --json              # machine-readable report
codegg daemon scratch-reclaim --tree <digest>   # dry run: reports, removes nothing
codegg daemon scratch-reclaim --tree <digest> --apply   # actually remove it
```

`scratch-usage` reports the daemon's disposable scratch cache: tree count,
total size, age, and whether the reclaim path would accept each tree. The
daemon answers from its own snapshot unless `--refresh` asks for a fresh
measurement. `scratch-reclaim` names a tree by the opaque digest that
`scratch-usage` reports; without `--apply` it is a dry run that removes
nothing. Both commands accept `--endpoint` and `--json`.

## SSH trust and node

```bash
codegg remote probe build-host --identity-file ~/.ssh/build_ed25519 --path /srv/build
codegg remote trust build-host --identity-file ~/.ssh/build_ed25519
codegg node --run
codegg node --proxy
```

`remote probe` reports read-only host facts. `remote trust` is the only writer of
the CodeGG host-key store and requires a terminal with an explicit `yes`.
`node --run` serves the private Unix socket; `node --proxy` bridges stdio to it
and starts a missing listener unless `--no-start` is set. Both node modes accept
`--socket ABSOLUTE_PATH`; the default is `~/.codegg/node/node.sock`. Durable
remote hosts are added to the daemon with the `RemoteHostAdd` request; the `/ssh`
box is the operator surface for adding, connecting and deleting them, and `/repos`
shows their repositories and sessions. Install the node by hand by copying a built
`codegg` binary and its `codegg-sandbox-helper` sibling to the remote host (or set
the host's `node_binary` to an absolute path); see `docs/remote-workspace.md`.

## Non-interactive use

One-shot prompt:

```bash
codegg --run "Summarize the changes in this repository"
codegg --run "Summarize the changes" --format json
```

Structured input for CI, via `exec`:

```bash
printf '%s\n' '{"prompt":"Review this repository","model":"anthropic/claude-sonnet-4-20250514","agent":"build"}' \
  | codegg exec --format json --quiet
```

The same payload can be passed with `--json '<payload>'` or read from a file
with `--file <path>` instead of stdin. Its fields are `prompt` (required),
`model`, and `agent`, all strings.

```bash
codegg exec --json '{"prompt":"List the public functions in src/lib.rs"}' -q
```

`exec` also takes `-s <session-id>` to resume an existing session, and the
same policy flags as the root command:

```bash
codegg exec --approval-mode interactive --sandbox read-only --quiet \
  --json '{"prompt":"Summarize src/main.rs"}'
```

`--json-output` / `-j` remain as compatibility aliases for `--format json`.
Without explicit policy flags, `exec` retains permissive behavior for
compatibility with existing CI pipelines. Set `--approval-mode` and `--sandbox`
explicitly when you want a bounded run.

## MCP, ACP and plugins

```bash
codegg mcp list
codegg mcp add
codegg mcp remove
codegg mcp enable
codegg mcp debug
```

MCP servers are configured under the `mcp` key in the config file. See
`docs/MCP.md`.

For editor and harness integration, CodeGG speaks ACP v1 over
newline-delimited JSON-RPC on stdio:

```bash
codegg acp
```

Without policy flags, ACP keeps the daemon's current policy. An unattended
ACP trial can explicitly request one supported envelope:

```bash
lane=$(mktemp -d "${TMPDIR:-/tmp}/codegg-acp.XXXXXX")
CODEGG_DAEMON_HOME="$lane/daemon" \
CODEGG_DATA_HOME="$lane/data" \
  codegg acp --approval-mode yolo --sandbox workspace-write
```

Policy flags use the same parser as `exec`. Explicit ACP overrides require an
explicit `CODEGG_DAEMON_HOME`, are serialized against other ACP policy trials
for that root, and fail if the daemon reports a narrower effective policy.
The approval override is persisted in the principal preference record in
CodeGG's data catalog. Setting only `CODEGG_DAEMON_HOME` does not isolate it:
with the normal data directory, the trial can change the policy used by
ordinary local sessions. The example isolates both the daemon and data catalog
under a private temporary directory. It does not isolate global config or
credentials. Explicit deterministic denies, hard-denies, authorization, and
sandbox enforcement remain active. Turn failures are returned as JSON-RPC
errors, not ACP `cancelled` results.

Plugins are installed from local directories and managed from the TUI with
`/plugin-install` and the other `/plugin` commands; the `plugin` config key is
accepted but inert, and there is no `codegg plugins` CLI subcommand. WASM
plugin execution requires the `plugins` Cargo feature. See `docs/PLUGINS.md`.

## Research

```bash
codegg research "What changed in SQLite's WAL mode since 3.22?"
codegg research "..." --depth deep --audience engineer --allow-network
```

| Flag | Default | Meaning |
|---|---|---|
| `--mode <MODE>` | `narrow-answer` | Research mode. |
| `--audience <AUDIENCE>` | `human` | Target audience for the write-up. |
| `--depth <DEPTH>` | `medium` | Research depth. |
| `--output <OUTPUTS>` | None | Output profile; repeatable. |
| `--source <SOURCES>` | None | `local`, `file:<path>`, or `url:<https-url>`. Repeatable. |
| `--allow-network` | off | Permit network fetching. |

Research depends on the eggsearch backend; check `codegg doctor search` first
if a query returns nothing.

## Shell completions

```bash
codegg completions bash                    # print to stdout
codegg completions zsh -o ~/.zsh/completions   # write _codegg into an existing dir
```

With no `-o`/`--output`, the script is written to stdout, not to a file.
`--output` requires the directory to already exist and names the file per shell
(`codegg.bash`, `_codegg`, `codegg.fish`, `codegg.ps1`, `codegg.elv`).

Supported shells: `bash`, `elvish`, `fish`, `powershell`, and `zsh`.

## Upgrade

```bash
codegg upgrade
```

Updates a managed prebuilt installation as a single verified transaction. It
does not fetch or run `install.sh`. Source installs have no managed bundle to
upgrade; use `cargo install` again instead. See `docs/install.md`.

## Remote server (feature-gated)

Both of these exist only in a build with the `server` Cargo feature.

```bash
codegg server --host 127.0.0.1 --port 3000 --standalone-core
codegg attach http://localhost:3000 --token <token>
```

`codegg server` refuses to start unless `--standalone-core` is given: the HTTP
server does not proxy to the singleton daemon. `codegg attach` is the remote
HTTP client; it takes a server URL and an optional `--token`. The local socket
equivalent is `codegg daemon attach`, which is always available.

## Source verification

Verified 2026-12-20 the `/ssh` and remote `/repos` operator surfaces against
`crates/codegg-core/src/command_catalog.rs` (`/ssh`),
`crates/codegg-tui/src/components/dialogs/ssh.rs::{SshDialog,SshAddForm,status_glyph,trust_command}`,
`crates/codegg-tui/src/components/dialogs/repos.rs::{ReposDialog,ReposMode::RemoteHosts,render_remote_hosts}`,
`crates/codegg-tui/src/commands/ssh.rs`, `crates/codegg-tui/src/commands/repos.rs`,
and the RP003 WP-A, WP-B and live receipts under
`/Users/davidbowman/projects/screenshots/workorder5/receipts/`.

Verified 2026-12-10 for the `connections import` command against the
`Connections`/`ConnectionsCommand` clap enums and `cmd_connections_import` in
`crates/codegg-cli/src/main.rs`, `CoreRequest::ProviderConnectionImport` in
`crates/codegg-protocol/src/core.rs`, and `import_declarations` in
`src/core/eggpool.rs`.

Verified 2026-12-09 that `exec` and `models` accept `KIND:NAME/MODEL` against
`ModelAddress::parse` in `crates/codegg-core/src/session/qualified_model.rs`
and the model-string lanes recorded under
`plans/closure/acceptance-usability-corrective/receipts/`.

Checked 2026-11-23 against `crates/codegg-cli/src/main.rs`, `src/mcp/cli.rs`, `src/acp.rs`, and `crates/codegg-core/src/storage/mod.rs`. Confirmed the CLI flags and commands shown here and the project-local legacy store used by CLI session commands.

Corrected: the verbose flag is spelled `-v` or `--verbose`. The daemon-backed TUI uses its project catalog rather than this legacy CLI store.

Checked 2026-12-22 the plugin config-key statement against `Config::plugin` in `crates/codegg-config/src/schema.rs` and the `/plugin-install` handler in `src/tui/commands/plugin_management.rs`.
