# TUI Module

The `codegg-tui` library crate provides the terminal user interface using
Ratatui. It depends on the root `codegg` service library; the root does not
re-export or depend on the TUI. The `codegg-cli` package owns the `codegg`
product executable and the WebSocket attach adapter.

## Purpose

Renders the interactive terminal UI: message display, prompt input, modal
dialogs, sidebar, status bar, completions, and remote TUI protocol. Routes
user input through `TuiCommand` dispatch to session/memory/research/plugin
backends via `CoreClient`.

## Where It Lives

`crates/codegg-tui/src/` — 196 Rust files, ~202,400 lines in total. `crates/codegg-tui/src/app/mod.rs` is
~20,300 lines on its own and holds the `App` state machine, the command
dispatch, and the panel renderers; the rest is split across `crates/codegg-tui/src/app/state/`
(34 files), `crates/codegg-tui/src/components/`, `crates/codegg-tui/src/panels/`, `crates/codegg-tui/src/runtime/`, and
`crates/codegg-tui/src/ui_builders/`. The full tree is under
[Directory Structure](#directory-structure).

## How It Works

### Core Integration

The TUI routes session, history, task, memory, and worktree actions through
`CoreClient` so the same logic can run in-process, over stdio, or over a
socket transport.

### The command surface (M007-D)

The TUI's built-in registry is a **cache** of the daemon's catalog, not a
second definition of it. The daemon's catalog
(`crates/codegg-core/src/command_catalog.rs`) owns each command's identity,
name, aliases, description, **kind** and argument shape; the TUI's 169
cached rows mirror it. The TUI's own dynamic sources (config commands,
project `.command` files, plugin commands) stay **local** and outside the
catalog — a dynamic source is a separate trust class, and ADR-0052 defers it.

**The dispatch split.** A typed line resolves to a **catalog form**, and the
form's kind decides who runs it:

- a **daemon effect** is executed by the daemon. The arm issues
  `CoreRequest::CommandExecute` and the daemon's **inner response** feeds
  the arm's **existing** presentation code. The observable outcome does not
  change: the daemon owns the effect and the authoritative data, the
  frontend keeps the formatting. The mechanism is `crates/codegg-tui/src/command_route.rs`
  (`route_for()` `:68`, `scope_for()` `:106`, `command_execute()` `:125`,
  `send_command()` `:148`, `unwrap_inner_response()` `:171`).
- a **frontend effect** is executed locally against the **declared**
  frontend-action set (`crates/codegg-core/src/frontend_action.rs`), never
  against an open enum. It creates **no** canonical `Run`.

**`/` recognition has three sites**, and they are not the same question.
`crates/codegg-tui/src/app/prompt_turn.rs:36` refuses to post a slash line into a shared
chat channel as prompt text; `:71` refuses it when the observer blocks a
prompt submit; `:116` is the actual dispatch, where a recognised slash line
becomes a command and the composer is cleared. Free text that merely
*resembles* a command stays prompt text: there is no fall-through.

**Two namespaces.** The desktop's keymap and the declared frontend-action
set both hold "actions", and they are **different** namespaces that are
never joined. An *action* is a frontend-local binding; a *command* is a
daemon-owned catalog entry. The palette resolves by catalog identity and
never by comparing a string against a keymap id.

### Daemon event stream (socket mode)

`CoreClient::subscribe()` is the TUI's only view of daemon-pushed state. In
socket mode the agent loop runs inside the daemon, so the in-process
`GlobalEventBus` carries nothing: streaming text, turn completion, and turn
failure exist **only** on this stream.

`main.rs` subscribes once during startup (`App::set_core_event_rx`) and
`runtime/event_loop.rs` selects on it alongside the other inputs.
`App::apply_core_event` translates the daemon events into view state:

| `CoreEvent` | Effect |
|---|---|
| `TurnStarted` | finalize any streaming message |
| `TurnTextDelta` / `TurnReasoningDelta` | append to the visible transcript |
| `ToolStarted` / `ToolCompleted` | add / finalize a tool-call row |
| `TurnCompleted` | `Idle`, or `Error` when `stop_reason == "error"`; also applies `input_tokens`/`output_tokens` to the footer |
| `TurnFailed` | `Error` + the daemon message as a toast |
| `Error` | `Error` + `code: message` as a toast |
| `PermissionPending` / `QuestionPending` | open the matching dialog |
| `SessionUpdated` | apply the carried title directly; id-only events fall back to a bounded single-session metadata refresh |

One applier serves both transports, and it is where workspace scope is
enforced. `record_file_changed_in_workspace` refuses an event whose
`workspace_id` does not equal the active tab's workspace before it records a
`ChangedFile` row, republishes sidebar rows or arms the debounced Files-tree
refresh. The in-process `AppEvent::FileChanged` entry
(`record_file_changed`) passes `None`, because the global bus is process-local
and carries no identity; a daemon-attached frontend therefore cannot add
another workspace's path to its own changed files.

Usage reaches the footer on `TurnCompleted`, not on
`AppEvent::AgentFinished`: that bus event is intentionally not mapped across
the daemon boundary (see `core::map_app_event_to_core_event`), so it is never
observed in the default socket-daemon mode. `TurnCompleted` carries optional
`input_tokens` / `output_tokens` / `cached_tokens` / `reasoning_tokens`, and
every field is `skip_serializing_if = "Option::is_none"`, so the wire payload
is unchanged when a provider reports no usage.

`TurnCompleted` also carries an optional `context_limit`: the window the agent
actually resolved for that turn (`ExecutionPolicy::context_window`, installed
into the context tracker by `set_execution_policy`). `AppEvent::ContextUpdated`
publishes the same number but is equally unmapped across the boundary, so the
field is what makes the footer's context percentage real in daemon mode.
`SessionState::context_limit` therefore starts at **0, not a default window**:
`0` means "unknown". Every reader treats that as unknown rather than
dividing — the footer prints `unknown` instead of a percentage
(`format_token_line`), the stats dialog prints `Context: unknown`, and the
timeline readout prints `unknown`. Seeding a fabricated 128k would display a
confident percentage against a window the selected model may not have. The
number is deliberately the one that gates compaction, so the meter cannot
disagree with the behaviour it describes.

`SessionUpdated` carries an optional title: auto-title events publish
`Some(title)` and the TUI applies it directly with no round trip.
Id-only events (`title: None` — agent/model selection, legacy publishers)
still require a re-read. That re-read is the `SessionRefreshed` command:
it is generation-guarded, carries the active tab's project key (an empty
id is never sent — the daemon rejects it with `project_context_required`),
updates only the title, and deliberately avoids `App::set_session` — that
would navigate and re-arm the event stream on a background metadata refresh.
It must write to both `dialog_state.session_dialog` and the focus-manager
instance, because `open_dialog(Dialog::Session)` pushes a clone and
`render_dialog` paints the clone.

Anything else returns `false` (no redraw) and is ignored, so a newer daemon
cannot break an older TUI. `TurnFailed` is the load-bearing arm: the TUI sets
`SessionStatus::Working` optimistically at submit time, so without a terminal
event a failed turn looks like an eternal "working" with no error anywhere.
There is no polling fallback — `SessionMessagesLoad` is user-triggered.

On session activation, `App::apply_session_activated` queues `TuiCommand::LoadSessionMessages`. The registered `start_load_session_messages` task sends `CoreRequest::SessionMessagesLoad`; `apply_session_messages_loaded` accepts the completion only for the current request and still-active session. Returned daemon rows populate the transcript: a nonempty result replaces the local view, while a core or DTO-conversion error is surfaced rather than treated as an empty success. A successful empty result does not fabricate rows or erase unsynced local rows. `client_driven_load_for_an_inactive_session_is_ignored` and `client_driven_load_records_the_caller_session_id_in_its_request` in `crates/codegg-tui/src/commands/sessions.rs` exercise the active-session and request envelope path; `session_messages_stale_result_ignored` in `crates/codegg-tui/src/lib.rs` covers stale request rejection at the apply seam.

`remote_event_rx` (`handle_remote_event`, `RemoteTuiMessage`) is the separate
**server/WS** path and is `None` in local socket mode.

### Transport identity (`App::is_ws_attach_transport`)

`AppMode::RemoteCore` names **two different frontends**, and conflating them
causes silent data loss:

| Frontend | `remote_send_tx` | Submits via | Creates sessions locally |
|---|---|---|---|
| WebSocket attach (served over `/tui`) | `Some` | `remote_send_tx` | no — owns its own session lifecycle |
| Socket-daemon (plain `codegg`) | `None` | `core_client` | yes |

So `AppMode` alone must never gate the submit path. `is_ws_attach_transport()`
is the single predicate, and both `send_prompt` and the event loop's
`pending_send` block use it. Gating on the mode alone previously caused two
distinct bugs: prompts pushed into an absent channel (pinned on "working"
forever), and — after that was fixed — session creation disabled for the
socket path, so a **brand-new repo could never submit anything**: the
continuation was armed by `send_prompt` and never started by the event loop.

The same rule governs **every** `remote_send_tx` send, not just prompts.
`SubmitPermission` and `SubmitQuestionAnswers` had regressed to a mode-only
gate: on the socket path the answer was handed to `send_remote_message`, whose
`None` arm drops it after only a `tracing::warn!`. Because the dialog is torn
down on submit, the daemon-side waiter was then left parked on an **unbounded**
human wait with no dialog left to answer it — approving a tool silently hung the
turn forever. `CommandAction::Template` had the identical defect on the prompt
path. `scripts/check_tui_transport_authority.py` fails the build if a
`send_remote_message` call is ever gated on the mode again; it is part of
`verify.sh quick`.

### Project execution context

Project-scoped TUI actions resolve `ProjectExecutionContext` from the active
project tab before dispatch. The context carries the tab's project,
workspace, and session identities plus its canonical workspace-root locator,
and is moved into background tasks as an immutable value. TUI code must not
use `session_state.project_dir` or process `current_dir()` to choose a
project, and must never change process cwd. The launch directory is used only
once by the CLI/bootstrap composition path to create the initial compatibility
tab.

Daemon-effect commands use the active tab's daemon-assigned project and
workspace identities when no session is attached. With an attached session, its
durable binding and session ID take precedence; a mismatch with the active tab
is logged. The daemon validates this scope by lookup and refuses unbound or
unresolvable bindings with a reason rather than registering a path or falling
back to process cwd.

**Presentation vocabulary follows the same identity boundary.** `project` names the
logical catalog entity; `workspace` names one concrete checkout and its root or
binding. Rendered copy must not use one as a synonym for the other. If an action
can target either, name both or use a neutral phrase such as `prompt target`.
This rule does not rename durable IDs, protocol/config keys, command tokens, or
containment terminology.

The local project picker flow (`WorkspaceRegister` -> `ProjectRegister`)
runs under the implicit/proven LocalOwner principal and continues to work
locally. Remote/team transports carrying a team principal receive the
canonical daemon denial (`authorization_scope_required`) as a bounded picker
error rather than a silent fallback to local path interpretation; no process
`cwd` inference is reintroduced.

The project picker uses the help-dialog layout: title, bounded filter/count
row with an `INS`/`NOR` badge, result rows, and a mode-specific footer. It
opens in the caller's input mode. In Normal mode, printable keys filter while
`j`/`k` navigate even with a query; `i` enters Insert so those letters can
be typed, and `Esc` steps Insert -> Normal -> clear filter -> close. The
picker remains capped and preserves its async generation guards. Active
projects sort before archived projects, with fuzzy score ordering retained
within each group. The status bar and sessions dialog show the active tab's
project name and workspace-root context, resolved from tab/catalog state.
They never derive a root from process cwd.

The command catalog follows the same boundary: built-ins/global definitions
remain shared, while project-local command files are loaded by the active
workspace root and refreshed on tab activation or explicit asset reload.

Command discovery is presentation-only. `CommandRegistry` retains the legacy
`CommandCategory` for compatibility, and adds canonical domain, scope, source,
and keyword metadata for the palette and help surfaces. The palette searches
names, aliases, descriptions, domains, and keywords with a bounded result
window; dynamic project/plugin entries include bounded source labels so
same-named commands are understandable. Metadata does not bypass command
dispatch, observer mode, daemon authorization, or permission gates.

Local transport selection is handled by `CoreRuntimeMode` (default
`DaemonClient`):

- `DaemonClient` (default) — connects to or auto-starts the user-scoped
  singleton daemon via the root compatibility API
  `connect_or_start_daemon` (`src/core/instance.rs`). Its connect/start and
  CoreFrame transport work is implemented in `codegg-client`; the TUI
  composition supplies its explicit `ClientKind::Tui` descriptor.
- `StandaloneInproc` — keeps the core in the same process via
  `InprocCoreClient`. Requires `--standalone`.
- `StandaloneStdio` — spawns `codegg core-stdio` via `StdioCoreClient`.
  Requires `--stdio`.

Legacy `--core-transport inproc|stdio` flags still parse but emit a
deprecation warning.

### Async Command Pattern

High-latency `TuiCommand` handlers use a spawn-and-complete pattern:

1. **Start**: `start_*` function performs immediate UI mutation, clones
   inputs, and spawns a Tokio task. Lifecycle-tracked work uses
   `spawn_registered_tui_task`; `spawn_tui_task` is for fire-and-forget.
2. **Complete**: The spawned task sends a typed completion `TuiCommand`
   back through the command channel.
3. **Apply**: The event loop receives the completion and applies results
   to UI state synchronously.

**Stale protection**: `AsyncUiRequestState` request IDs. Completions with
a stale or cancelled ID are silently ignored.

**Converted handlers**: `ReloadSessions`, `LoadSessionMessages`,
`OpenTreeDialog`, `PreviewImport`, `ConfirmImport`, `ResearchListRuns`,
`ResearchLoadRun`, `ResearchLoadSection`, `MemorySummary`, `MemorySearch`,
`MemoryRemember`, `MemoryForget`, `RunDoctor`, all session mutations,
goal operations, task operations, template create,
notification send, plugin commands, project-catalog refresh pair, test
run, asset refresh, provider connection lifecycle, and session selection.

**Prompt/session continuation**: `App::send_prompt` inserts the user message
once and, when no session is attached, captures an immutable
`ProjectExecutionContext` plus `UiRouteToken` in `PromptState`. The event loop
only starts `commands::prompt::start_session_create_for_prompt`; it never
awaits `CoreClient::request`. The registered task returns
`TuiCommand::PromptSessionCreated`, whose apply handler validates the request,
tab/project/workspace/view/reconnect route, calls canonical `set_session`, and
submits the captured text once. A second Enter is coalesced. Create failures
restore the editable prompt and mark the next explicit retry so the visible
user message is not duplicated. Tab close/switch, reconnect, and shutdown
invalidate the frontend continuation without deleting a session that may
already have been committed by the daemon.

**File diff pipeline**: `FileDiffStatsReady` uses a separate
`spawn_sidebar_diff_stats()` in `crates/codegg-tui/src/file_diff.rs`. Bounded by
semaphore (max 2 concurrent), 1 MiB size caps, binary detection, and
stale-generation protection.

See `crates/codegg-tui/src/async_cmd.rs` for `spawn_tui_task` and
`spawn_registered_tui_task`.

### Blocking on a runtime handle

A command handler may not block on a runtime handle from inside the runtime.

The event loop is awaited inside `#[tokio::main(flavor = "multi_thread")]`
(`crates/codegg-cli/src/main.rs`), so the loop's future is polled with the runtime context
**entered**. `tokio::runtime::Handle::block_on` enters the runtime again, and
a nested entry panics with *"Cannot start a runtime from within a runtime"*.
`App::on_key` is synchronous and the event loop's only `catch_unwind` wraps
rendering rather than key handling, so that panic took the whole process
down. The `/lsp-*` command arms waited this way, and so did the `McpCommand::Debug`
arm in `src/mcp/cli.rs` — the MCP CLI is reached from the same `main`.

The wait therefore goes through `tokio::task::block_in_place`, which leaves
the runtime context before the inner `block_on` re-enters it:

```rust
let text = tokio::task::block_in_place(|| {
    tokio::runtime::Handle::current().block_on(lsp_tool.lsp_doctor(path_arg))
});
```

`block_in_place` requires a multi-threaded runtime, and `crates/codegg-cli/src/main.rs`
declares one. The command's visible result is unchanged: the same string, on
the same surface.

**Why the existing unit test could not catch it.** The `lsp_doctor` tests in
`crates/codegg-tui/src/app/mod.rs` entered the runtime with `Runtime::new()` plus
`rt.enter()`. `Runtime::enter` sets the current *handle* and the enter depth,
but it does **not** set the entered flag — only `context::enter_runtime` sets
that, and only a real `Runtime::block_on` calls it. The nested `block_on`
therefore found no entered context in the test and succeeded, while the same
call in production panicked. A regression test has to enter the runtime the
way production does: the driving future must be polled by a real
`Runtime::block_on`. `crates/codegg-tui/tests/tui_render/nested_runtime_command_dispatch.inc`
does that, driving the command through `App::on_key`.

`scripts/check_no_nested_runtime_block_on.py` fails the build when a
`Handle::block_on` appears outside a `block_in_place` in the production Rust
trees. It runs in `scripts/verify.sh quick` and in the hosted CI guard step.

### AsyncUiRequestState

`AsyncUiRequestState` (`crates/codegg-tui/src/app/state/async_request.rs:20`) is a
reusable state machine for async dialog lifecycle:

```rust
pub struct AsyncUiRequestState {
    request_id: u64,        // Monotonically increasing generation counter
    loading: bool,          // Whether a request is currently in flight
    cancelled: bool,        // Whether the current request was cancelled
    last_error: Option<String>, // Last error message from a failed request
}
```

**Methods**: `begin() -> u64`, `cancel()`, `finish(request_id) -> bool`,
`fail(request_id, error) -> bool`, `is_current(request_id) -> bool`,
`clear_loading()`, `is_loading()`, `is_cancelled()`, `request_id()`,
`last_error()`.

**DialogState fields using AsyncUiRequestState**:
22 fields total; the exhaustive list is in the `DialogState` section below.

**Dialog close integration**: `close_dialog()` cancels async request
states for Import, ResearchBrowser, and Session dialogs.

**Completion semantics**: All async apply handlers follow:

```rust
if !app.dialog_state.<field>.finish(request_id) {
    return;  // stale or cancelled, ignore
}
```

Never mix `is_current()` + manual mutation; always use `finish`/`fail`.

### Background Task Lifecycle

TUI-owned background tasks tracked via `TuiTaskRegistry`
(`crates/codegg-tui/src/task_lifecycle.rs:133`) on `App`.

**Key types**:
- `TuiTaskId(u64)` — monotonically increasing task ID
- `TuiTaskKind` — 13-variant category enum: `Command`, `FileDiff`, `Shell`,
  `Research`, `Memory`, `Notification`, `SecurityReview`, `Indexer`,
  `GitStatus`, `Workspace` (view-owned dashboard refresh/expand fetches; the
  only kind cancelled on Workspace close), `Editor`, `FileTree`, `Other`
- `TuiTaskRecord` — stores name, kind, started_at, abort_handle,
  completion flag

**Registry operations**: `spawn(kind, name, future)`, `cancel(id)`,
`cancel_kind(kind)`, `cancel_all()`, `reap_finished()`, `is_finished(id)`,
`active_count()`, `summary()`.

**Outcome accounting**: `completed_count` increments on `reap_finished`
only. `cancelled_count` increments on `cancel_kind`/`cancel`.
`panicked_count` is reserved (stays at 0 with abort-handle design).

**Integration**: `spawn_tui_task()` is fire-and-forget;
`spawn_registered_tui_task(tx, registry, kind, name, fut)` is tracked.

**Reaping**: Event loop calls `app.task_registry.reap_finished()` on
every iteration including idle.

**Shutdown**: `App::prepare_shutdown()` cancels all registered tasks and
kills shell handles. It issues no core request, so graceful frontend exit does
not cancel a daemon-owned turn; `prepare_shutdown_does_not_issue_core_requests_for_a_running_turn` in `crates/codegg-tui/src/lib.rs` protects that boundary.

Human-shell promotion UI state is only a projection of the authoritative
session owner. The TUI waits for the stage acknowledgement before presenting
`!!` or `/shell-include` evidence as staged, reloads pending records when a
session is attached, and sends stable promotion IDs with the next turn. The
daemon claims those IDs in the same SQLite transaction as the session turn
controller lease and durable turn-admission receipt. Turn retries reuse the
request envelope ID and receive the same receipt, never a second runtime turn.
After daemon restart, a committed but nonterminal receipt is marked interrupted
and is not replayed; the event projection reports the failed turn. While
pending, the TUI omits its display copy from submitted history because the
daemon appends the canonical payload; after acceptance, the projection remains
ordinary conversation history. A disconnected local owner or the WebSocket
prompt-only transport leaves evidence in the composer as an unsubmitted draft.

Finite `!`/`!!` execution is daemon-owned as well. The TUI negotiates the
typed human-shell protocol and adapts bounded output cursors into existing
`ShellEvent`/`ShellOutputStore` rendering. The daemon resolves workspace and
project/session bindings, checks `command.execute`, applies the daemon user's
sandbox profile, and shares scheduler process admission. The attaching TUI's
cwd and environment are not sent. Remote-node workspaces are refused. The
daemon retains handles/output ephemerally for ten minutes and expires commands
after five minutes; restart drops them without replay. PTY operations remain
under the separate `InteractiveProcess*` owner.

**Diagnostics**: `/tui-stats` includes task registry stats and shell
handle count.

### Cached Git Sidebar State

Sidebar git metadata computed in background, never on render frame.

**Storage**: `GitSidebarState` (`crates/codegg-tui/src/app/state/session.rs:134`)
holds `root`, `branch`, `dirty`, `staged_count`, `unstaged_count`,
`untracked_count`, `conflicted_count`, `ahead`, `behind`,
`operation_state_label`, `available_actions`, `conflicted_paths`,
`last_refreshed`, `loading`, `error`, and `generation: u64`.

**Refresh pipeline**:
1. `start_refresh_git_sidebar(app)` resolves a **filesystem directory** —
   `session.directory`, else `App::active_workspace_root()` — bumps generation
   via `git_sidebar.begin_refresh()`, spawns a registered task.
   It must not use `session.project_id`: that is a stable string identity (a
   UUID), not a directory, so walking up from it could never find `.git` and
   the sidebar reported "not a git repo" inside a real repository.
2. Probe runs `egggit::status::repo_status` inside
   `tokio::time::timeout` (3s). A path that is not in a repository produces a
   named error (`no git repository at or above <path>`), never an empty one.
3. Probe posts `TuiCommand::GitSidebarRefreshFinished`.
4. `apply_git_sidebar_refresh` calls `git_sidebar.apply_refresh(...)` or
   `apply_refresh_error(...)`. Both return `false` for stale generations.

**Triggers**: `SelectSession`, `App::set_session`, session reload, and
`ensure_tui_cmd_channel`.

**The channel must exist before the first trigger.** `set_session` ends with
`start_refresh_git_sidebar`, and `spawn_registered_tui_task` returns `None`
when `tui_cmd_tx` is `None` — the probe is dropped with no diagnostic. `main`
used to call `set_session` first and `ensure_tui_cmd_channel` afterwards, so
the startup probe never ran, `branch` stayed `None` for the life of the
process, and the sidebar read "not a git repo" inside a real repository.
`ensure_tui_cmd_channel` now re-issues the probe, making the ordering mistake
self-correcting.

**A sessionless launch probes too.** The trigger is unconditional:
`App::active_workspace_root` resolves the active tab's root, so a launch that
has not created a chat session still gets a git status. The probe is
*deferred*, never dropped, when the channel is created outside a Tokio
runtime. `App::arm_startup_work` records `pending_startup_work` instead of
spawning, and `run_event_loop` calls `App::reissue_pending_startup_work` from
inside the runtime. A refused spawn would be lost for good, because
`ensure_tui_cmd_channel` returns early once the channel exists.

**The command channel is shared.** The git probe, the sidebar snippet list and
the frontend's own commands all post on `tui_cmd_tx`, so a receiver looks for
the command it is waiting for instead of assuming it is the first one.

**Three distinct sidebar states, not two.** The widget renders
`checking git…` while `loading`, the actual probe failure when `error` is
`Some`, and `not a git repo` only after a clean probe that found no
repository. Collapsing every failure into "not a git repo" made a dropped,
slow, or timed-out probe indistinguishable from a genuine detection failure.

**Remote TUI**: `RemoteTuiStateSnapshot.git: Option<RemoteGitInfo>`
carries cached sidebar state to remote clients.

### Collaborator Presence (Presence M002)

Daemon-owned presence rendered as a bounded per-project projection.
The TUI owns no presence truth.

- **State**: `PresenceState` (`crates/codegg-tui/src/app/state/presence.rs`) keyed by
  `project_id` with per-project `request_id` + global `reconnect_epoch`
  stale guards, LRU eviction at 16 projects, stable activity-rank + id
  ordering, and identical `Unavailable` rendering for unauthorized and
  feature-absent projects.
- **Fetch**: `crates/codegg-tui/src/commands/presence.rs` negotiates
  `PresenceCapabilities` then `PresenceSnapshotGet` in one registered
  task. `PresenceHint { project_id }` (from
  `CoreEvent::PresenceUpdated`) only flags resync; the active project
  re-fetches, inactive tabs refresh on foreground.
- **Surface**: header shows `👥 N` only for authorized data (hidden
  otherwise); `/collaborators` (`/presence`, `refresh` subcommand) opens
  a scrollable `InfoType::Collaborators` dialog with coarse activity
  labels and empty/loading/error states. Focus follows the standard
  info-dialog convention and never mutates sessions. `/collaborators`
  is ephemeral presence only; durable membership administration lives
  under `/team` (next section).
- **Lifecycle**: tab switch refreshes the new active project; tab close
  drops unheld projects; `App::on_projection_reconnect` resyncs the
  active project. See `architecture/presence.md` for the full contract.

### Read-Only Session Observation (Presence M003)

One authorized session followed read-only through the existing
projection subscription path. The TUI owns no observation truth.

- **State**: `ObserverState` (`crates/codegg-tui/src/app/state/observe.rs`) holds at
  most one `ObservedTarget` (project/session locators, observer-owned
  subscription id, authoritative cursor, watermarks) with per-observation
  `request_id` + global `reconnect_epoch` stale guards. Denied and
  unsupported targets render identically as unavailable; `stop`/`clear`
  drops cached state so hidden data is never rendered locally.
- **Flow**: `crates/codegg-tui/src/commands/observe.rs` negotiates
  `ProjectionCapabilities`, then `ProjectionSubscribe` (session scope),
  `ProjectionResume` for reconnect/lag/resync, and
  `ProjectionUnsubscribe` on stop — all on registered
  `TuiTaskKind::Command` tasks with `TuiCommand::StartObserve` /
  `ObserveSubscribed` / `ObserveResumed` / `StopObserving` /
  `ObserveUnsubscribed` dispatch arms in
  `crates/codegg-tui/src/runtime/command_dispatch.rs`. `/observe <session-id>`
  (`/watch`) resolves the project from the active tab; `/stop-observing`
  (`/unwatch`) tears down only the observer-owned subscription. The
  `/collaborators` panel lists session locators plus the bounded
  `/observe` hint (chooser-to-action seam; no chat storage).
- **Read-only enforcement** (central, fail-closed): `ObserverState::blocks_command`
  (narrow allowlist in `is_observer_allowed_command`; everything else
  denied) is checked at the top of `App::execute_command`;
  `blocks_prompt_submit` routes bare insert-mode input in
  `App::send_prompt` to project chat via the M002 collaboration seam
  (`route_observer_insert_to_chat`; only `Chat*` core requests, zero
  turn/permission control), with the collaboration placeholder as the
  no-project fallback; permission and
  question answers are rejected in `submit_permission_response`,
  `on_permission_confirm`, and `submit_question_answers`. The header
  renders `👁 OBSERVING <session> (read-only) · <state>` (locator +
  coarse status only, never content).
- **Snapshot, replay, and binding**: `apply_observe_subscribed` and
  `apply_observe_resumed` validate the subscription, project/session,
  descriptor, cursor, and snapshot as one binding. Replay installs its
  authoritative snapshot before folding events. A cursor resume is used only
  while the local observer subscription, descriptor, cursor, and snapshot are
  still bound; otherwise `resume_observe` issues a fresh session subscribe
  with no cursor and waits for its authorized snapshot.
- **Live and resync**: `App::apply_core_event` routes only the bound
  observer subscription/stream to observer state. Bounded pre-install events
  drain after the snapshot/replay is installed; accepted events advance and
  acknowledge the observer cursor, while a sequence gap requests resync.
- **Cleanup and rendering**: stop and authorization loss evict only
  observer-owned projection state and unsubscribe best-effort; primary
  session state is preserved. The observer viewport outranks change review
  and subagent tabs and replaces Workspace content while active. Its bounded
  header contains only the session locator and coarse lifecycle state, never
  route context or observed content.
- **Reconnect**: `App::on_projection_reconnect` bumps the observer epoch
  and resumes from a still-bound cursor or falls back to a fresh authorized
  subscribe. Revocation denies as `project_not_found` daemon-side. Full
  matrix in `architecture/presence.md`.

### Project Chat (Project Collaboration M002)

Project-scoped chat rendered from daemon `chat.v1` state; the TUI owns
no durable messages. Full contract in `architecture/collaboration.md`.

- **State**: `ChatState` (`crates/codegg-tui/src/app/state/chat.rs`) keyed by
  `project_id` with per-project `request_id` + global `reconnect_epoch`
  stale guards, LRU eviction at 16 projects, a 100-message sliding
  window per active channel, per-project drafts, forward-only read
  markers with derived unread counts, and expiry-filtered composing
  leases. Unauthorized and feature-absent projects render the identical
  `Unavailable` panel and clear cached content.
- **Flow**: `crates/codegg-tui/src/commands/chat.rs` negotiates `ChatCapabilities`
  then channel ensure / history / sync / send / edit / redact /
  read-marker / composing in registered `TuiTaskKind::Command` tasks
  with `TuiCommand::RefreshChat` / `ChatHistoryLoaded` /
  `ChatSyncLoaded` / `ChatMessageSent` / `ChatEditFinished` /
  `ChatRedactFinished` / `ChatReadMarkerSet` / `ChatComposingLoaded` /
  `ChatHint` dispatch arms. Live `ChatMessageCommitted/Edited/Redacted`
  payloads merge into the cached active channel; composing hints only
  re-fetch the snapshot while the panel is showing.
- **Surface**: header shows `💬 N` (plus unread) only for authorized
  data. `/chat` opens the interactive `ChatDialog`
  (`components/dialogs/chat.rs`) — a self-contained window, not the
  read-only `InfoType::ProjectChat` panel it replaces. It is two-modal,
  following the `Route::Workspace` normal-mode convention:
  - **Normal** — `j`/`k`/`↑`/`↓` move the message cursor, `g`/`G` and
    `Home`/`End` jump to first/last, `PgUp`/`PgDn` (and `Ctrl+U`/`Ctrl+D`)
    page; `i`/`a`/`Enter` open the composer, `r` replies to the selected
    message (prefills `@author `), `e` edits it, `X` redacts it (two
    presses — the first arms, the second confirms, because redaction is
    irreversible); `m` marks read, `u` loads older, `R` reloads the
    channel, `[`/`]` switch channels, `?` expands the key bar, `Esc`
    closes, `q` also closes. No unbound character falls through to the
    main input.
  - **Compose/Edit** — printable keys, `Backspace`/`Delete`, and
    `←`/`→`/`Home`/`End` edit the buffer; `Enter` submits, `Esc`
    cancels with the buffer intact. `Ctrl+C` closes from any mode.

  The supported slash surface is the `/chat` family: bare `/chat` opens the
  browser; `/chat actions [message-id]`, `/chat history`, `/chat read`,
  `/chat send <text>`, and `/chat sync` use its declared forms. Reply, edit,
  redact, and composing are browser interactions rather than slash forms.
  While observing, the bare command and these declared forms remain allowlisted;
  bare insert-mode text routes to the observed project's chat, and observer-target
  disconnect leaves chat usable. Structured action submits still go through
  the daemon gate plus the semantic capability check.
- **Intent boundary**: the dialog owns presentation and local view state
  only — mode, message cursor, channel highlight, composer buffer. Every
  action is a `TuiMsg` intent (`ChatSend`/`ChatEdit`/`ChatRedact`/
  `ChatMarkRead`/`ChatLoadOlder`/`ChatRefresh`/`ChatSwitchChannel`) that
  `App::process_msg` routes into the same `start_chat_*` functions the
  commands call, so the daemon round-trip, the authorization decision,
  and the request-id/reconnect-epoch guards exist in exactly one place.
  The dialog never reaches `CoreClient` and never mutates chat state.
- **Authorship**: the window offers edit/redact on the selected row
  regardless of author. The TUI never learns its own principal (the
  daemon binds it per connection), so gating the affordance on a
  client-side guess would hide actions the daemon would allow and imply a
  check the client is not performing.
- **Buffer ownership**: the composer buffer lives in the window and is
  mirrored from the per-project draft on every snapshot. `apply_snapshot`
  never overwrites the buffer while the user is typing, so a live event
  landing mid-sentence cannot destroy it. Opening the composer does not
  clear it either — that is what makes a draft retained by a failed send
  recoverable from the one place the user can fix it. Cursor position is
  deliberately *not* in `ChatState`: it is meaningless once the window
  closes.
- **Paging**: `u` is gated on `ChatCapabilitiesDto::backward_paging`;
  against an older daemon it reports that plainly rather than issuing a
  request the daemon cannot decode. The initial load prefers the
  unanchored backward query, which returns the **newest** page — the
  forward `ChatHistory` with no cursor returns the *oldest* page, which
  made `/chat` open on ancient messages. Because the window retains only
  100 messages, paging backward trims the newest end; `R` re-fetches the
  live head.
- **Channels**: only the active channel's message window is retained —
  caching every channel would multiply the documented memory bound by the
  channel count. A switch therefore refetches rather than restoring from
  a local copy. The channel pointer moves *before* the fetch, so a
  message typed immediately after switching targets the channel the user
  is looking at; only daemon-listed channels are selectable.
- **Lifecycle**: tab switch refreshes the new active project when stale;
  `App::on_projection_reconnect` resumes the M001 cursor or resyncs the
  bounded window. Failed sends retain the editable draft with the typed
  error and fabricate nothing. Failed actions retain the typed error;
  the bounded action projection (`⚡ id kind job [status] title`)
  renders in the panel footer.

### Team Administration (Team Collaboration M003)

Durable project-team administration rendered from daemon `team.v1`
state; the TUI owns no membership truth. Full contract in
`architecture/identity.md`.

- **State**: `DialogState::team_request` (`AsyncUiRequestState`)
  guards every `/team` round-trip; completions additionally check the
  captured project against the active tab and the captured
  `reconnect_epoch`, so stale completions drop. No chat/team cache is
  introduced: views re-fetch through the authorized list paths.
- **Flow**: `crates/codegg-tui/src/commands/team.rs` negotiates `TeamCapabilities`
  then membership list (+ `ChatPolicyGet` summary) in one registered
  task, with `TuiCommand::TeamMembershipLoaded` /
  `TeamPrincipalsLoaded` / `TeamTokensLoaded` / `TeamMutationFinished`
  / `TeamTokenCreated` dispatch arms in
  `crates/codegg-tui/src/runtime/command_dispatch.rs`.
- **Surface**: bare `/team` opens a FocusManager-backed
  `InfoType::Team` dialog (member list with revisions + M002
  chat-policy summary). Mutations require the visible revision
  (`/team add <principal> <role>`, `/team role|suspend|reactivate|
  revoke <principal> <rev>`); stale revisions report
  `team_revision_conflict` with a reload hint and change nothing.
  Chat overrides ride the M002 operations
  (`/team chat-allow|chat-deny|chat-clear`, `/team chat-restrict|
  chat-inherit`, `/team chat`).
- **LocalOwner device flow**: `/team principals`,
  `/team principal-create`, `/team tokens`, `/team token-create`
  (credential rendered exactly once in the secret-safe
  `DeviceSecretDialog`, redacted `Debug`, close destroys the frontend
  copy), `/team token-revoke`. Ordinary team principals fail closed
  on these paths. `/collaborators` remains the ephemeral presence
  view and never shows durable membership detail.

### Shared-Session Control (Team Collaboration M004)

Turn-scoped controller lease rendered from daemon
`session_control.v1` state; the TUI owns no control truth. Full
contract in `architecture/authorization.md` (ADR-0007).

- **State**: `DialogState::control_request` (`AsyncUiRequestState`)
  guards every `/control` round-trip; completions additionally check
  the captured session against the active tab and the captured
  `reconnect_epoch`, so stale completions drop.
  `DialogState::control_last` caches the last-known lease for the
  active session (display only; refreshed via `/control`).
- **Flow**: `crates/codegg-tui/src/commands/control.rs` issues `SessionControlGet`
  (lease plus inert requests), `SessionControlRequest` (inert),
  `SessionControlTransfer` (controller-only, CAS),
  `SessionControlRelease` (controller-only, CAS), and
  `SessionControlTakeover` (Maintainer/Owner, bounded reason) in
  registered tasks, with `TuiCommand::ControlLoaded` /
  `ControlMutationFinished` dispatch arms in
  `crates/codegg-tui/src/runtime/command_dispatch.rs`. Mutations refresh the lease
  view so the indicator and revision stay coherent.
- **Surface**: bare `/control` opens a scrollable `InfoType::Control`
  dialog (controller principal, turn, revision, last action/actor/
  reason, plus bounded inert requests). Subcommands:
  `/control request [message]`, `/control transfer <principal-id>
  <revision> [--reason <text>]`, `/control release <revision>`,
  `/control takeover <revision> <reason>`. The status bar shows
  `control:<principal>` for the active session while a cached lease
  is held.
- **Observer enforcement**: `/control` (every subcommand, including
  read-only get) is absent from the observer allowlist, so the
  central `execute_command` gate rejects it while observing;
  permission/question answers stay blocked by `ObserverState`
  exactly as before. Controller identity remains visible through
  the session projection.

### Chat activity indicator and the todo strip

Strips bracket the chat viewport and are owned by `App`, not by the sidebar
widget.

**Spinner frames.** One table, one cadence, in `tui::components::spinner`.
`spinner_frame(elapsed)` is a pure function of elapsed time — `SPINNER_FRAMES`
indexed by `elapsed / SPINNER_FRAME_INTERVAL` (100ms) — so the animation is
frame-rate independent, reproducible under `TestBackend`, and immune to a
dropped render tick because there is no mutable counter to drift. It used to
index a ten-frame table by **whole elapsed seconds**, so a full rotation took
ten seconds while the 80ms pump repainted an unchanged glyph eleven times out
of twelve. A second, unrelated `SpinnerWidget` lived on `App` as `busy_spinner`
with a different glyph family and an 80ms cadence, rendering a duplicate
indicator into the status prefix; both are gone. Never add a second frame table
or a second cadence — one slow indicator and one fast one is how the fast one
stops being the visible one.

**Activity phase** (`ActivityPhase`). A closed enum, not a free label:
`Queued`, `WaitingForApproval`, `Thinking`, `Writing`, `RunningTool`,
`Retrying { attempt, total, class }`. It was a `String`,
which meant the describable states were only the ones somebody remembered to
pass in — and the two that matter most when a turn looks stuck were the missing
ones: a turn parked on a permission prompt, and a provider backing off between
retries. Both read as a silent screen. A closed set also means the renderer
cannot be handed a phase it does not know how to draw.

**Thinking phrases ride the same cadence.** While the phase is `Thinking` or
`Writing`, `ActivityIndicator::line_at` takes its label from the bounded
`spinner::THINKING_PHRASES` pool through the pure `thinking_phrase(elapsed,
seed)` — `SPINNER_FRAME_INTERVAL` ticks divided by `PHRASE_HOLD_FRAMES` (30
frames, three seconds), so the phrase rotates on the one 100 ms clock and a
test can pin any instant. `MessagesWidget` seeds each activity from a monotonic
`activity_seq`: a new phase advances the seed (changing the phrase at once) and
`end_activity` resets it. Approval wait, retrying, tool and queued phases keep
their exact `ActivityPhase` labels; a phrase never replaces a fact the user acts
on. The renderer reserves the activity row before sizing the message window so
a full transcript cannot clip the spinner off the tail.

Every phase describes the **main agent's own stream**, and each is announced by
an event that has to be wired to it. A main agent **blocked on delegated work is
deliberately not a phase here**: it emits nothing while it waits, so an
event-set phase reads as whatever the last event said — or as nothing. There was
a `WaitingOnSubagent { name }` variant for exactly this that nothing ever
constructed, and the status row said the literal word `idle` for the whole
fan-out, which is indistinguishable from a hung session. The wait is now
**derived** in the tasks overlay, which lists the live subagents and live jobs
with the *same* predicates (`SubagentRow::is_running`, `tasks::is_live_state`).
Derivation is the point: an event can be dropped, coalesced, or simply not
wired, and the wait is exactly the window in which that goes unnoticed.

**Both inputs to that count are projection-derived, so the daemon-attached TUI
depends on the projection actually reaching the controller.** The ordinary
`/core` TUI now starts an authorized session subscription when a session is
bound, installs the returned snapshot, drains events received before the
completion reaches the UI loop, and applies matching live envelopes. Session,
project, tab, request generation, subscription, and stream identity fence stale
completions and events. A tab switch or reconnect requests a fresh authoritative
snapshot; reconnect resume from a stored cursor is not yet implemented. Until a
matching snapshot is installed, `Ctrl+T` and `/sessions` report loading or
unavailable instead of claiming the session is empty; the sidebar carries the
same status while omitting unverified work rows. `/observe` retains its
separate read-only subscription. See `architecture/projection.md` "Default TUI
session subscription".

`ui_state.subagents` is written from the session-panel render path and from
the render pump's own projection sync, so the `/subagent` addressee lookup and
the tasks overlay see the same vector whether or not the sidebar is drawn.

**There is no working strip.** The main buffer used to reserve a status row
between the transcript and the composer — `idle` when nothing ran, the live
phase when something did, one clickable row per advertised subagent below it.
It cost a row of vertical space to say `idle`, it duplicated the phase the
header badge already carried, and it made the buffer's task state visible
whether the user wanted it or not.

The task state moved to the **tasks overlay** (`Ctrl+T`), which already unifies
todos, in-flight subagents, and live jobs and is *on demand*. The situational
facts that were on the strip's row 0 — a latched turn failure, an armed exit
confirmation — moved to the **row above the composer**
(`App::situational_facts`), which is the main buffer's one *situational*
surface.

**One fact per part, and the failure owns the tail.** `fit_parts` renders an
empty row when its **first** part exceeds the budget, so a row built as one
joined string was erased whole by a long latched failure — the blocked-project
statement vanished from the row even though it was still true. Each fact is now
a part of its own and is bounded with `wrap::ellipsize_to_width` first, so a
narrow row shortens a fact instead of emptying the row. The latched failure is
pushed **after** the keys: it is the one fact with another home (the composer's
own `✗` glyph and the status strip), so it is what a full row drops, and the
key hints stay above it. Regression test
`app::turn_submit::tests::a_long_failure_cannot_erase_the_blocked_project`;
receipt `trust2-20261211T034627` (16/16). Nothing is reserved between the transcript and the composer any more,
so the transcript cannot reflow when the turn state changes: there is no row
that appears or vanishes.

The `queued` suffix (M004) is appended in the same left-aligned `" · "` chain
as the subagent and job counts, in the overlay, and is text on an existing row —
never an extra row and never a condition on the overlay's existence.

**The reasoning indicator (provider reasoning control M004).** The footer status
bar's activity chain carries the extended-thinking selection, next to the
daemon-resolved policy line: `reasoning: high`, `reasoning: off`,
`reasoning: default`, `reasoning: budget 2048`. It reads the **daemon-owned**
selection (`UiState::reasoning_mode`), never a frontend-local field — the
daemon resolves the selection at every turn-admission path, so a local copy is
a projection, not an authority.

Three properties are load-bearing:

- It is **content in an existing chain**, never a condition on the surface's
  presence. The status bar is a fixed-height row, so a chip cannot move the
  transcript the way a row could — and a conditional chip would make the
  bar's width budget a function of the selection. The chip is pushed
  unconditionally in `build_status_summary`, and `status_bar.rs` must not
  mention the reasoning state at all; `scripts/check_tui_reasoning_surface.py`
  enforces both.
- It adds **no second spinner and no second cadence**. There is one frame
  table, one `ActivityPhase` enum, and one 100 ms frame table
  (`tui::components::spinner`); the indicator is static text in a bar the one
  frame already redraws. The same guard fails a second frame table anywhere
  under `crates/codegg-tui/src/`, a timer in the reasoning surface, and a reach for the
  frame chooser from it.
- The transient toast after `/reasoning` is **preserved** — it confirms the
  action — but it is no longer the only place the selection is visible.

**The element became selectable, and that is not the same as becoming
conditional (M007).** `/statusline` lets the owner choose which elements the
footer row carries, and `reasoning` is one of them: it is on by default, and
the owner can turn it off. The invariant survives because *who* hid it is the
question that decides. A segment disappears when the **owner's saved
selection** omits it — a persisted choice the owner made — and never because
the daemon resolved a *different* value. So there is still no branch on the
reasoning state anywhere: `build_status_summary` produces the fact
unconditionally, `components/status_segments.rs` holds the reasoning id as one
row of a data table, and the only thing that can hide the segment is the
selection. `scripts/check_tui_reasoning_surface.py` was **extended** for that
reason — the same conditional regex now runs over the segment registry as well
as over the producer, so a branch on the reasoning *value* inside the registry
fails the guard. Hiding a segment is a preference over the footer; it is not a
condition on the state.

**The indicator moved once.** The branch that introduced it put the chip in the
working strip's reserved row 0. `main` later deleted the working strip as part
of its buffer-chrome roadmap — the strip's height was subtracted from the
transcript, and its row 0 was the buffer's only status surface — so the
indicator moved to the footer status bar. The property that survived the move
is the one that mattered: the indicator is **content**, and no surface's
presence or height is a function of the reasoning state.

**The `/reasoning` write path (M004).** The daemon owns the selection, so
`/reasoning` writes it: the command derives the model's options, advances the
cycle, and sends `CoreRequest::ReasoningPreferenceSet` with the daemon's
preference revision as the compare-and-set. The local display is updated from
the daemon's **response**, not from the option the user just picked — when the
two differ, the daemon's value wins and the display is corrected. A refused
write puts the daemon's last known value back and surfaces the typed refusal
(`preference_conflict`, `invalid_reasoning_selection`,
`reasoning_vocabulary_unsupported`, `reasoning_capability_unsupported`) instead
of swallowing it.

**One revision backs every runtime preference (M011).** `RuntimePreferenceStore`
keeps approval mode, sandbox profile, network intent, last model, task model and
reasoning selection in one row, so any successful preference read or write
advances the same revision and invalidates every other axis's cached
compare-and-set value. The TUI therefore adopts each daemon-returned revision
across the reasoning, policy and task-model caches through
`App::adopt_runtime_preference_revision` (monotonic, so a late completion never
moves a cache backwards). Without that, `/reasoning` followed by `/approval` —
or the reverse — fails with `preference_conflict` before the daemon has any
genuine concurrent writer. A session selection write bumps that row too:
`SessionSelectionUpdated` returns the preference row the daemon wrote and the
selection-load completion adopts its revision before refreshing the dialog, so
committing a connection/model choice cannot leave the policy cache stale.

Because the selection is daemon state, the turn carries **no** explicit
override: `TurnSubmit.reasoning` is `None`, so the daemon's persisted
selection applies. Sending the frontend's copy as an override made the local
value beat the persisted one — the opposite of what the daemon promises — so
the turn inherits the daemon's selection and the frontend's copy is a
projection of it.

The option set comes from the daemon's model-resolution response, which
carries the model's effective capability (`ReasoningCapabilityDto` on
`SelectedModelDto` and `ProviderModelDto`). The rules are one per dimension:
the accepted labels **in the capability's order**; a disable only when the
model permits one; a budget only when the model accepts one and the value is
inside its bounds. A dimension that is absent or `Unknown` falls back to the
known-label ladder — and says so, because the ladder is a convenience
vocabulary, not a statement about the model. The frontend's option list is
always a **subset** of what the capability permits; it never widens it.

The option set is a **subset** of what the capability permits and the cycle
moves through the **model's** options rather than a static ladder. A model
that accepts no disable is never offered one, and the command explains why
instead of appearing broken. A model that always reasons is told so: there is
no off.

**The WS-attach frontend cannot store the selection.** `TuiMessage` carries no
`CoreRequest` variant, so a frontend attached over the remote WebSocket has
no channel to send `ReasoningPreferenceSet` on. There, `/reasoning` says the
selection cannot be stored and **does not** change the display — it does not
fall back to a local value the daemon would ignore, because a local value that
the daemon never sees is a second, contradictory source of truth. The
attached frontend still *shows* the daemon's selection in row 0. Adding the
channel means adding a `TuiMessage` variant that carries a core request; that
is a protocol change and is deliberately not smuggled into this milestone.

**Side panels are mouse surfaces like the buffer.** Every occupied column
records its rect on each render (`App::panel_areas`), and
`ClickTarget::Panel { placement }` resolves a click inside one. A panel that is
not painted is not clickable, because the list is rebuilt from the same
`regions.occupied()` pass that drew them — a click can never name a column that
has moved or closed.

Three gestures, and each one has to be right:

- **Click focuses the column** — `TuiMsg::FocusPanelAt`, the pointer's answer to
  `Shift+H/J/K/L`, going through the same composer-mode park/restore so pointer
  and keyboard cannot leave the composer in different modes. Deliberately focus
  *only*: a click must not also fire a panel's row activation, which would make
  one press open something the user only pointed at.
- **Drag selects, and release copies** — panel columns join the viewport in the
  deferred-press arm of `on_mouse`, because they are the same *kind* of region
  (text being read, possibly wanted). The highlight sweep in `finish_render` and
  `selection::extract` are already region-agnostic, so this needed no new copy
  machinery. Excluding them is what made a docked terminal — the densest output
  in the app — look unselectable next to a buffer that was not.
- **Wheel scrolls that column**, via `App::scroll_panel`. Falling through to the
  transcript — which an unhandled target did — moved a buffer the user was not
  pointing at, so scrolling a terminal column appeared to scroll the
  conversation. Only the Terminal panel has its own scrollback today; for the
  rest this is a no-op rather than a fallback, because the wrong surface moving
  is worse than nothing moving.

`ClickTarget::Sidebar` is still resolved first, so the Session panel keeps its
own hover, collapse and scroll behaviour untouched. Rows are bounded by
`MAX_WORKING_STRIP_SUBAGENTS` and truncation is announced with a `… +N more`
row, which `working_strip_rows` reserves space for.

**Turn failures are latched, not toasted-and-forgotten.** `report_turn_error`
writes `SessionState::last_error` *and* raises the toast; row 0 shows the
latched text. It clears on exactly one event — `TurnStarted` — not on a timer,
so a user reading the reason is never interrupted mid-sentence and a user who
has resumed has already moved past it. Only genuine turn failures route through
it; shell staging, clipboard, and `/theme` errors are transient command feedback
and would otherwise report a turn failure that never happened. The full text
stays in the toast, and `/logs` retains 50 of them via `ToastManager::history`.

Rows come from `session_work::select_session_work` for the active authorized
session snapshot. The selector reads session-owned child instances first and
falls back to a turn-local tree only for legacy snapshots; it folds durable
AgentRun, Job, and tool-program records by explicit `run_id`/`job_id` links.
Child fields — including `child_instance_id`, `run_id`, `display_name`,
`profile`, and `usefulness` — are copied from the projected node. Related
durable records are associated only by explicit `run_id` and `job_id`; the
numeric worker `task_id` is never compared with the UUID AgentRun task id. The
worker id and optional captured origin turn travel in `CoreEvent::SubagentStarted`.
Tabs use `child_instance_id` when present and retain the task id only for old
snapshots without a generation-safe key.
A snapshot that *arrives* replaces the rows; **a missing snapshot does not**,
because absence is not evidence that no subagents exist and clearing on it
would blank the strip mid-turn.

`Ctrl+T` uses the same selector for its child/run and job rows. When its
fixed-height allocation omits rows, the affected group heading reports the
omitted count. `/sessions` selects the active session after loading its list;
if the user selects another session without an authorized projection loaded,
the dialog clears the previous rows and says live work is unavailable rather
than implying that the other session is empty.
Session-dialog selection keys use `child_instance_id` when available, while
`Enter` still carries the worker task id required to open that child's
transcript; the two identities are kept in separate fields.

**C001 changes no TUI surface.** A delegated run's terminal state now reaches
the *orchestrator* — the model — as a durable notice injected at the next turn
boundary, and the agent can read the child's recorded result with
`task action=get`. The strip, the sidebar panel, the `Ctrl+T` overlay, the
`/sessions` dialog, and the center tab are unchanged: the notice is a
channel to the model, not a new row for the user. See `architecture/agent.md`
"The delegated run's durable terminal notice".

**Descriptors are carried, never resolved.** `SubagentRow::profile` and
`usefulness` are the curated pool entry's one-line character description and
operational guidance. They are drawn once at spawn by `SubagentNameLease::entry`
— which resolves the entry behind **its own leased name**, so the descriptor is
by construction the one that was leased — and put on
`AppEvent::SubagentStarted`, from where the projection adapter copies them
verbatim. The reducer has no pool and cannot re-derive them; a re-drawn value
would make replay non-deterministic, the same failure `display_name` already had.

The TUI resolves nothing. `SubagentRow::descriptor()` returns only what arrived.
A display name is not a stable key: the registry takes a **free pool name
first** and only appends a numeric variant (`Sally-2`) when every pool name is
held, a name outside the pool must render *no* descriptor rather than a guessed
one, and a released name can be re-drawn to a different subagent while a stale
snapshot is still on screen. `scripts/check_tui_subagent_name_pool_isolation.py`
enforces this and carries a `--self-test` proving it fails on a planted
violation; run the guard, not the absence of a complaint.

**C003 makes the delegated tab a transcript buffer.** The tab used to be a run
inspector and said so: it showed the agent, the task, the status and the
canonical ids, and nothing else, because the projection carried no
conversation for a delegated run. It now renders the child's **recorded
conversation** — the durable transcript the store kept (ADR-0051 option B) —
beneath that metadata. The metadata is **retained**: the run's identity and
status come first, because a conversation without the run it belongs to is a
wall of text, and the user still needs the status at a glance.

The three transcript states are three different facts and each is rendered
distinctly: `complete`, `truncated` (with the ordinal the next entry would
carry, and whether the run's own recording stopped at the store's per-run
bound), and `absent` — a plain statement of why, never an empty pane that
reads as "the child did nothing". A `None` transcript (a summary written by a
daemon older than this milestone) leaves the tab as the inspector it was.

**M003 makes the tab a live follow, and the follow is not a poll.** The
boundary read above was the whole of it: the tab showed whatever the session
projection carried when it opened, and it never changed again. The tab now
reads the recorded transcript through the daemon's authorized page read
(`CoreRequest::AgentRunTranscriptRead`) and keeps up as the run records more.

Three things make it read, and **none of them is a timer**:

1. the daemon publishes a **body-free hint**
   (`CoreEvent::AgentRunTranscriptAdvanced`) once a row is committed. The
   projection reducer keeps it as a per-run watermark, and the TUI reads
   that watermark to learn *that* the run advanced — never *what* it
   recorded. The rows come from the authorized page read;
2. a **tab boundary** — opening or focusing a tab catches up from the store's
   own cursor, so a tab opened on a long-running child shows the rows
   recorded while it was closed;
3. a **terminal run** still owes its last rows, so a finished run triggers one
   final catch-up.

The bounds are the point. Only the **focused** tab reads eagerly; a
background tab remembers that it is behind (bounded dirty state) and reads
when it is focused, so a hidden tab generates no recurrent traffic. One read
is outstanding per tab, and a second hint **coalesces** with the read
already in flight rather than issuing another. A catch-up **pass** is bounded
to `MAX_TRANSCRIPT_PAGES_PER_PASS` pages, and the total number of
outstanding reads across the open tabs is bounded to
`MAX_TRANSCRIPT_FETCHES_PER_PASS`, so one busy child cannot spend the whole
budget while the others wait. The read is a spawned task: the event loop
never blocks a redraw on it.

The pass bound bounds one **pass**, not the tab's lifetime. A transcript
longer than one pass's pages is walked over several passes: when the store
still holds rows beyond the page that was last read, the tab **yields** — it
schedules the next bounded pass through the command channel, so the event
loop serves whatever else is waiting before the next pass reads another
page. A tab therefore catches up to the end of a long transcript on its own,
with no new hint, no retry and no refocus, and it says **catching up** until
the final page rather than claiming to follow the live edge.

The **cursor is authoritative and comes from the store**, never from a hint
and never from a count of painted rows. The hint is advisory. The page's
`next_ordinal` is what the next read starts from, and it never moves
backwards. Merging is by `(run_id, ordinal)`: a duplicate or stale row is
ignored, a row for another run is never merged, and a **gap** keeps the
cursor at the gap so the next read recovers it from the authoritative reader
instead of skipping the missing rows.

The tab keeps a **bounded window** of the recorded rows
(`MAX_TRANSCRIPT_CACHE_ENTRIES`). When the window has evicted earlier rows
the tab says `earlier entries not loaded`, so a view scrolled to the top of a
bounded window never passes for the whole conversation. Three truncations stay
distinct: the **source's** own per-run bound (the missing rows were never
written), the **view's** display bound (one row clipped on screen), and the
**window's** eviction (the tab's own memory bound).

**The follow's state is stated, and the states are not interchangeable.** An
older peer that does not serve the read, a read the daemon refused, a daemon
that went away, a run that recorded nothing, a run that finished, a source
that stopped recording, a tab that is behind, and a read that failed are
seven different facts, and the tab says which one it is. A failed follow
offers an explicit retry; a follow that is working is not re-issued.

**Every completion is fenced.** The per-tab request id, the live route token
(project, workspace, session, reconnect epoch), the tab's own existence, the
run id the cache follows, and the cursor the read asked from all have to
match, or the page is **dropped** — not rendered, not merged, not allowed to
move a cursor. A session switch, a project switch, a reconnect, a tab close,
a task-id reuse and a run replacement therefore all discard the old answer,
and no stale view can reveal another project's or session's transcript after
a tab switch. The **inspector metadata stays separate from the paging
state**: a snapshot that arrives late cannot overwrite fresher fetched
entries, because the rows the page read fetched live in the tab's cache and
the last-known row lives on the tab.

**The tab is scrollable, and says when there is more.** The tab's content is
one paragraph, so the viewport keys and `PageUp`/`PageDown` scroll it, and the
tab states how many lines are below the fold. A transcript taller than the
window that says nothing about it reads as a complete conversation.

**The scroll extent is the wrapped extent.** The renderer measures the
content **after** wrapping (`Paragraph::line_count`), because a body that
wraps onto three visual rows is three rows on screen; a count taken from the
number of logical lines would let the view stop short of the real end and
would claim a line count the screen never showed.

**The subagent view shares the transcript's scrollbar.** When wrapped content
exceeds the viewport the renderer reserves the same one-column gutter
(`viewport_with_scrollbar`), re-measures at the narrowed width, and paints the
same `render_vertical_scrollbar` primitive from `subagent_scrollbar_geometry`;
content that fits keeps the full width and paints no bar, and the thumb position
clamps to the scroll extent. The transcript still owns `frame_plan.scrollbar`
for click routing, so the subagent gutter does not claim clicks.

**The scroll position is anchored.** A view pinned to the bottom follows
newly recorded rows; a view the reader scrolled **up** from stays exactly
where they left it, because a new row must not yank the view away from what
they were reading. The pin is set by an explicit jump to the bottom and
released by an explicit scroll upward, and the renderer writes both the
scroll extent and the pin back onto the tab — the tab deliberately does not
know how tall its own content is.

**The tool output is bounded on screen.** A tool call renders as a tool call
and a tool result as a tool result, and a body larger than
`MAX_RENDERED_TRANSCRIPT_ENTRY_BYTES` is cut with the number of omitted bytes
stated. The display bound is separate from the wire bound on purpose: the wire
bound is a contract, and the display bound is what keeps one row from filling
the viewport.

**One row, five surfaces, and a deliberate trade.** The strip, the sidebar panel,
the `Ctrl+T` overlay, the `/sessions` dialog, and the center tab all render the
same derived vector. The **sidebar row is a scan surface**: it shows name, agent
type, and status, and no prose. The other three one-line surfaces show
`SubagentRow::topic()` — the descriptor when the projection carried one, the task
description otherwise — because a single terminal line cannot legibly carry two
pieces of prose and whichever is ellipsized second reads as noise. The
**center tab is the full-fidelity surface**: it renders `Task` and `Agent` side
by side, wrapped and untruncated, which is what makes the one-line trade
lossless. A node recorded before descriptors existed has neither field, so every
surface falls back and the tab omits the `Agent` heading rather than leaving one
over an empty body.

**Where the persona lives.** The descriptor is the *projection's* value and it is
carried on the row, so any surface may show it. The tab **strip** shows the
**active** tab's persona, in italics, next to the entry it describes — one row
cannot carry a persona per tab, and the strip's job is to say which run is on
screen and how to operate it. The sidebar row does not: a one-line column spent
on prose pushes the three facts a reader scans for to the left, and the persona
now has a home that can afford it.

**The strip's row is one width budget.** `plan_strip`
(`crates/codegg-tui/src/app/state/center_tabs.rs`) computes it once, so what is drawn is
exactly what was measured. The precedence is fixed: the **key hints**
(`⇧P/⇧N switch · ⇧X close`) are reserved first and in full, because they are
the discoverability fix; the **labels** come next and keep their text —
`fit_bar_tabs` drops the oldest tabs and leaves an ellipsis rather than
truncating a label to make room; the **persona** takes what is left and is
dropped rather than squeezed below `MIN_STRIP_PERSONA_COLS`, because a
two-character persona reads as a rendering fault. The glyph is counted in the
same arithmetic, because a marker that is painted but not measured is a marker
that paints past the width the budget promised.

**Subagent buffer** (`SubagentState::open`). Clicking a row or opening the
row from the sessions panel replaces the transcript in the viewport rect, and
`open_subagent_tab` activates the center tab so the opened run is the one on
screen. `Esc` returns to the main buffer without closing the tab or stopping
its run; the tab stays open and reselectable, and only `Shift+X`
(`CloseCenterTab`) removes it. The `Esc` arm sits below the modal
short-circuit (so `Esc` still closes a dialog in front of it) and above every
other handler (so nothing can swallow the key that returns to Main). The view
holds its own captured row, so a run dropping out of the next snapshot does not
yank the buffer out from under the reader.

**The viewport rect has exactly one owner.** `render()` decides between three
candidates and renders exactly one of them into the rect: the route's own view
(the transcript), the change review, or the open center tab. The change
review outranks the tab — it is a modal decision surface the user has to
answer, so a tab must not cover it — and the tab outranks the transcript,
because the tab *is* the buffer the user asked to read. The previous shape
rendered the viewport and then rendered the subagent view **over** it, so the
main conversation stayed legible through the subagent's own text and in the
rect's last column; the change review had the same defect one level up.
`ViewportOwner` (`crates/codegg-tui/src/app/render.rs`) makes the choice a value rather than
an ordering accident, and the ownership is pinned by
`viewport_owner_tests` and by the ghosting and review-precedence render tests.

**Every surface paints an opaque background.** The tab's own rect is filled
before it is decorated, and the tab strip's row — carved off the top of the
viewport chunk, so nothing else ever paints it — carries the theme background
rather than foreground colours alone. A carved-out row is still a row: a
surface that is filled only where its text reaches is transparent everywhere
else, and a terminal's own background shows through it.

**Todo strip** (`render_todo_strip`). Compact form is a single
`Todo list: 2/8 completed · Ctrl+T expand` row; `Ctrl+T` expands to a header
plus one status-bubbled row per task, bounded by `MAX_TODO_STRIP_TASKS`. Task
titles are ellipsized (display-width aware) rather than wrapped, so the strip
height is predictable. The strip's rows are added to the prompt allocation in
`session_layout` and then carved back off, so the input box keeps the height it
requested and the viewport absorbs the difference.

**Tasks overlay** (`Ctrl+T`, `state/tasks.rs`). One overlay over todos,
subagents, and jobs in that fixed order, each under its own header. A group
with nothing in it contributes **no header at all** — the alternative, an
empty "Jobs" heading above nothing, is what makes an overlay feel broken even
when it is accurate. Group order is a property of `build_task_rows`, not of the
order the sources happen to arrive in.

Filtering here is by *liveness*, and it is deliberately different from the
session panel's (§ "Keyboard sidebar and subagent inspection"). The overlay
answers "what is this turn waiting on", so finished subagents and completed
jobs are dropped; the panel is a persistent index, where a row disappearing
while you read it would be worse than a stale one. `is_live_state` is the
shared rule and it is asymmetric on purpose: an empty or unrecognised state
counts as **live**, because showing a job that turns out to be done costs a
glance while hiding a running one costs the fact the user asked for.

`bounded` applies one global row budget across all three groups rather than a
per-group cap, so a turn with sixty todos cannot starve the two subagent rows
that explain what the sixty todos are waiting on.

The overlay's keyboard path is gated on `InputMode::Normal` and sits **above**
the subagent-tab `Esc` arm, because the overlay is the topmost thing on screen
and `Esc` must dismiss what the user is looking at. The gate is load-bearing
rather than cosmetic: the user switches back to `INS` to keep typing with the
overlay open, and an ungated `j`/`k`/`Enter` there would break the composer.

`move_tasks_selection` starts at row 0 with no cursor yet **in both
directions**. Starting at the second row on `j` would silently swallow the top
item on an overlay that has only ever been opened once, and the user would
`Enter` the wrong subagent.

`open_selected_task` only succeeds for rows `activatable_target` recognises —
subagent rows. A todo or job row returns `false` and the overlay stays open,
rather than inventing a destination. On success the overlay **closes**: the
thing the user asked to look at now owns the main buffer, and a selection cursor
left behind it would be a control they are no longer looking at.

**An expanded overlay always claims at least one row.** `tasks_strip_height`
returns 0 only when collapsed; an expanded-but-empty overlay reserves the row
for `render_tasks_strip`'s `Nothing pending` line. Height, not content, decides
whether that line can paint — the render is handed `tasks_area`, and it returns
at `None` before reaching the empty branch. Returning 0 for "nothing to show"
therefore made the line unreachable *and* `Ctrl+T` a silently dead key on an
idle session, which is the first thing a user tries. The same trap applies to
any "draw an empty-state message" affordance: **reserve the row, then draw the
message into it.**

**Turn-tail deliverable card** (`app/present_card.rs`). A bounded block
directly above the input box, beneath the tasks overlay, listing the files the
newest `present` tool call verified. It is a *reader* of the transcript, not a
store: `latest_declaration` walks the session's messages backwards to the most
recent `present` call and parses its tool-result text with the tool's own
`parse_present_display`, so the card cannot drift from the record it describes
and no component keeps a second list of what was delivered. A refusal does not
parse, so a refused declaration draws **no** card: the failed call stays at its
own position with its reason one disclosure away, exactly as every other
failing tool's reason is.

Three properties bound it. It claims rows only *after* the on-demand `Ctrl+T`
overlay has, so a user who asked for the overlay gets its rows — `card_height`
is capped at `MAX_PRESENT_CARD_ROWS` including the header row. It renders only
on the session route, where the transcript it summarises is the surface on
screen; on the home, workspace and editor routes there is no turn tail to draw
it under. And every row is ellipsized rather than wrapped, so the height the
layout reserved is the height it paints and a long path cannot reflow the
transcript below it. When the row bound hides files the header says so — the
total is the truth, not the number of rows that fit.

**Center tab set** (`Shift+N` / `Shift+P` / `Shift+X`,
`state/center_tabs.rs`). Three properties are load-bearing and each closes a
hole the obvious implementation leaves:

- **Identity is the projection's `task_id`**, not a fresh UUID. A subagent
  already carries a stable snapshot-derived identity; minting a second one
  would mean carrying a mapping between the two for no benefit. It is also why
  the module can promise nothing across a restart: `task_id` is a daemon-local
  `u64`, and the per-turn tree is cleared when the turn ends.
- **`active_tab_id == None` *is* the main conversation.** The direct analogue
  of `ProjectTabs::close_fallback_tab`: projects must always have some tab to
  render, but the main buffer already has a surface, so the fallback is to stop
  selecting a subagent. Closing the last tab needs no special case and cannot
  leave the renderer with nothing to draw.
- **`SubagentTabLiveness::Detached` is a state, not an error.** Because the
  tree is per-turn, a tab's subject can vanish while the tab is open.
  `is_running` refuses to report `true` for a detached tab, so the buffer can
  never keep claiming a run is live after the projection stopped vouching for
  it. A tab that outlives its subject is exactly the "panel outliving the
  tree" shape D3 asks to watch for, so it is modelled rather than papered over.

`MAX_OPEN_SUBAGENT_TABS` (16) **refuses** a new tab rather than evicting one.
Silently closing a tab the user is reading is a worse failure than declining
the open, and the caller then has a defined outcome to report — `App::
open_subagent_tab` toasts only when a row exists *and* the set is at capacity.
Note that `open_task` requires the row to still exist: a panel row alone cannot
open a tab, because a tab with nothing to render is not a tab.

**Open documents are center tabs too.** The set is one sequence, not two:
the main conversation, then the delegated runs, then the open documents, and
`Shift+N` / `Shift+P` / `Shift+X` walk all of it. A document tab is
keyed by its path **and its scope**, because the same relative path under two
authority roots is two documents and one tab cannot hold both.

The main entry wears a glyph of its own (`▣`) rather than one of the liveness
glyphs (`●` live, `○` finished, `✕` detached): those three encode **a run's
state**, and the main conversation is not a run, so a square from another shape
family reads as "a tab" without being mistaken for one more piece of liveness.
It is used nowhere else in the TUI, so it cannot collide with an unrelated
meaning, and it costs exactly one column — asserted, because a two-column
marker would silently break the row's width budget.

`MAX_OPEN_FILE_TABS` (16) refuses a new document tab rather than evicting one,
for the same reason the delegated tabs do: closing a tab the user is reading
is a worse failure than declining the open, and the refusal has a defined
outcome to report — a toast naming the chord that frees a slot.

**A document keeps its state while it is off screen.** The editor owns one
attachment at a time, so the document on screen holds its EditorState in the
app's editor slot and every other open document holds its own in its tab.
Switching tabs is therefore a **move**, never a copy: a parked document keeps
its text, its cursor and its diagnostics, and comes back as it was left. An
open that completes after the user has moved on is applied to the tab that
started it, matched by generation, so the reader never sees a half-open
document.

**The tab chords are app-level, and they outrank the editor's own verbs.**
The editor's Normal mode claims `P` for paste-after, and the editor branch runs
before the global binding map, so without a dedicated claim the key that says
`previous tab` would paste into the document instead of leaving it. The claim
sits in the editor route, before the editor sees the key, so it holds exactly
where the reader needs it and nowhere else.

### Addressing a reply to a running subagent

`/subagent-send` arms the composer to address one running subagent
(`state/subagent_addressee.rs`, `commands/subagent_steer.rs`). This is ADR-0041
**Option A**, and three properties are load-bearing:

- **The addressee is composer data, not a focus mode.** `InputTarget` stays
  `{Build, Chat}`; arming changes what Enter *means* on submit, never where
  keystrokes go. A variant here would have made the badge lie about who holds
  the keyboard.
- **The recipient is the controlling parent turn, not the subagent.** The
  request is `TurnSteer { session_id, turn_id }` where `turn_id` is
  `session_state.active_turn_id` — read at send time, never the subagent's
  `task_id`. `TurnSteer` is keyed on a *session turn*; naming a subagent's
  daemon-local `u64` would resolve to `turn_id_mismatch` every time. The
  subagent is named inside the payload as an addressee, and the parent decides
  whether to relay (ADR-0041, *Indirect*).
- **An armed composer cannot fall through to `TurnSubmit`.** The branch sits
  after the observer return and before `pending_send`, so an addressed reply
  that is refused reports in the steering vocabulary instead of silently
  starting a new turn with a message written for a subagent.

`SubagentAddressee` is invalidated three ways, all read from evidence rather
than guessed: `from_tab`/`from_row` refuse a finished or detached run at arm
time; `reconcile_addressee` clears it on **every** arriving snapshot when the
run has left the tree *or* is still present but no longer running (presence
alone is not liveness); and a `TurnStarted` drops it, because a subagent
dispatched by the previous turn is not one this turn's agent is running. The
single funnel is `App::apply_subagent_rows` — both `set_rows` call sites route
through it, so a second call site cannot forget the rule.

**A refused reply has no durable home, so the compositor restores it.**
`TuiCommand::SubagentSteerFinished` carries the user's own words back, and the
applier puts them into an *empty* composer. Unlike a queued prompt, a steer is
never stored: it goes to the loop's `pending_steer` and into the in-flight
provider transcript, nothing else. That is also why the TUI writes **no**
transcript message for an accepted reply — one would render as durable on
screen and vanish on reload. The toast is the record, and every sentence names
the parent as recipient: the vocabulary is `send_now_outcome_message` with
`SteerConsequence::ComposerOnly`, one function shared with M006's send-now
rather than a second table that could drift on the codes.

Addressing binds **no key**. A mode the user must be able to see, name, and undo
from the palette is a command; a chord would give it none of those. Arming
issues no request at all, so it cannot cancel, interrupt, or evict anything
(I5).

These keys name the buffer itself, adjacent to `Tab` for project tabs, but the
two axes never consult each other — subagents are inside one session, projects
are beside it. Reusing `Ctrl+Alt+N`/`Ctrl+Alt+B` would have collapsed two
independent navigations onto one gesture and made project-tab muscle memory
fire a subagent switch instead.

### Viewport click vs. drag

Inside the message viewport a press does both jobs and only the release
decides which one it was: `Down` arms a potential selection, `Drag` extends it,
and `Up` on the anchor cell is a *click* (it reaches `on_click`, whose viewport
arm expands reasoning or tool output) while a release elsewhere is a *drag*
that copies to the clipboard. Resolving on `Down` instead made every click a
selection and left click-to-expand unreachable. All other surfaces keep
immediate press behaviour via the shared `dispatch_click`.

### Pending approvals are a queue, and the queued row is the way back

A tool batch can raise several approvals at once. Exactly one may be on
screen; the rest live in `DialogState::permission_queue` (a
`VecDeque<PendingPermission>` of `perm_id` + `PermissionRequest`).

- `App::show_permission_dialog` **queues** when a dialog is already mounted
  and ignores a `perm_id` it is already tracking. It used to assign straight
  into `permission_dialog`, so each new request destroyed the previous one
  along with its `perm_id` — the daemon-side waiter stayed parked on a human
  answer with no UI pointing at it, and the tool later timed out denied for a
  reason the user never saw.
- Every answer path (`SubmitPermission` in `input.rs`,
  `submit_permission_response`, `on_permission_confirm`) clears the dialog
  fields **before** `close_dialog()`, then calls `promote_next_permission()`.
- `close_dialog`'s `Dialog::Permission` arm calls `requeue_open_permission()`:
  anything still mounted at close time was dismissed *without* being answered
  and goes back to the front of the queue. That arm did not exist, so a
  `CloseDialog` from anywhere popped the dialog while `permission_perm_id`
  stayed set — and the next approval then queued behind a dialog that no
  longer existed. The answer paths clearing state first is what keeps an
  answered request from being requeued.
- `mount_permission_dialog` recovers `args` from the transcript
  (`latest_pending_tool_arguments`) when the event carried none.
  `CoreEvent::PermissionPending` has no `args` field, so an approval that
  crossed the daemon used to render "No additional details" — you cannot
  meaningfully approve a command you cannot read.
- `sync_pending_permission_markers` pushes the set of tools with an open
  approval into `MessagesWidget::pending_permission_tools`. A `Pending` tool
  row in that set renders `queued — waiting on your approval · Enter to review`
  in `theme.warning` instead of the generic admission text, and the row is
  actionable: `App::open_pending_permission_for_message` runs from both the
  click path and the keyboard twin of click-to-expand. If another request owns
  the screen it moves to the queue front and warns rather than tearing the open
  dialog down unanswerably.

The marker is what keeps the affordance honest: without it the row would
advertise an action that may have nothing behind it.

### Reasoning must reach `add_reasoning`

Both transports must feed reasoning deltas to
`MessagesWidget::add_reasoning`, which opens a real `MsgPart::Reasoning`
block. `add_assistant_text` is a parser for *literal* `<think>` tags; a raw
delta carries no such tag and falls through to `MsgPart::Text`, so the model's
thinking renders as ordinary assistant prose with no `Thought for` header and
no way to collapse it. `apply_core_event`'s `TurnReasoningDelta` arm previously
did exactly that while the standalone `AppEvent::ReasoningDelta` arm did not.

### A refused submit is not a stall

`TurnFailed` covers a turn the daemon *accepted* and then failed. It does not
cover a turn the daemon never took. `send_prompt` is optimistic: it stamps
`Working`, appends the message to the transcript, and clears the composer
before the daemon has acknowledged anything, so **every** way acceptance can
fail has to undo that state explicitly. There are three such paths, and all
three used to be silent:

| Failure | Carrier | Before |
|---|---|---|
| `turn.submit` refused / socket dead | `TuiCommand::TurnSubmissionFinished { outcome }` | the arm handled `error.is_none()` and discarded `Some(_)`, recording it only in a `tracing::debug!` |
| No core client | `dispatch_turn_submit_request` | bare `return` |
| No session bound | `dispatch_turn_submit_request` | bare `return` |

The result was identical in all three: the composer kept its message, the
session stayed pinned on `Working`, and the user saw no output and no error
until `check_turn_stall` fired five minutes later with a generic "the core
produced no event" — a diagnosis that named none of the three actual causes.

`App::fail_unstarted_turn` is the release path for a submit that started no
turn: it clears `working_since` (so the watchdog stops counting a turn that
never started), drops `active_turn_id`, sets `SessionStatus::Error`, stops the
thinking indicator, finalizes streaming, **releases `pending_send` so a retry is
possible**, clears the prompt waiting flag, and latches the reason through
`report_turn_error`.

### Turn-contention refusal is not an unstarted turn

The daemon returns `turn_already_active` when a turn is already running — for
both the in-memory collision and a durable controller-lease conflict
(ADR-0007). Running every refusal through `fail_unstarted_turn` therefore made
the frontend assert the opposite of the truth at the exact moment a user was
waiting: it nulled `active_turn_id` and `working_since`, discarding the
identity and elapsed age of a **live** turn, stopped the thinking indicator,
finalized the activity stream of a turn that was still producing events, and
set `Error` on a session that was actively working. The queue milestone that
follows has to consult turn state to decide between queueing and steering, so a
path that invalidates that state is a correctness problem, not a cosmetic one.

`crates/codegg-tui/src/app/turn_submit.rs` classifies the outcome **once**, at the only point
that knows how the daemon answered, and the typed value travels to the
completion arm as data — the arm never parses prose:

| Outcome | Meaning | Turn state | Prompt |
|---|---|---|---|
| `Accepted` | `Ack` or `TurnAdmissionReceipt` | untouched | consumed |
| `Contended` | `turn_already_active` | **untouched** — identity, age, status, spinner all kept | restored |
| `Rejected` | any other daemon refusal code | torn down, error latched | restored |
| `TransportFailure` | `CoreClient::request` returned `Err` | torn down, error latched | restored |
| `Unexpected` | a response shape this frontend cannot read | torn down, error latched | **not** restored |

Three of those decisions are deliberate:

- **Contention restores the prompt but does not latch.** Row 0 gives
  `last_error` absolute precedence (see "Working strip"), so latching here
  would replace the live turn's spinner and elapsed time with a stale `✗` line
  — the same state corruption in a different costume. Contention is not a turn
  failure: the turn continues, so there is no dead turn for a latched reason to
  explain. The refusal is reported as a warning toast, which is transient by
  design and is retained in `/logs`. `App::fail_contended_turn` owns this.
- **An unknown daemon code is `Rejected`, not `Unexpected`.** `Rejected` is the
  only class that keeps the user's text. The daemon adds refusal codes over
  time; routing an unrecognised one to a class that refuses to restore would
  lose the user's words the first time a new reason appeared. Contention is a
  deliberate exact-code allowlist (`CONTENTION_CODES`), never a default and
  never a resemblance match.
- **`Unexpected` does not restore the prompt.** An uninterpretable response may
  already have been accepted, so offering a resubmit is how one prompt becomes
  two turns.

**Every recoverable refusal restores the composed text through one shared
shape.** `PromptState::restore_prompt_with_stash` is that shape: it displaces
any newer draft into the bounded stash (`PROMPT_STASH_BOUND`), puts the refused
prompt back **whole** — the bound applies to how many drafts are kept, never to
the text, because truncating would change what the user wrote — and calls
`mark_retry_without_message` so resubmitting produces **one** transcript entry
rather than two. Session-create failure, reconnect, and refused submission all
route through it; the implementation was previously a literal `100` repeated in
three places, which made the bound three promises rather than one. The prompt
travels in `PendingTurnSubmission::prompt`, never across the command channel and
never re-read from the composer, which the user may have kept typing into.

The frontend never resubmits on the user's behalf. Handing the text back is the
whole recovery; anything more would be a queue nobody approved.

### The queue projection is pushed, not polled (M003, ADR-0038)

`SessionState::user_prompt_queue` is a **projection**, never an authoritative
copy: it is replaced wholesale and the TUI owns no queue state that could drift.
Before M003 it was read on exactly one edge — the session change
(`load_user_prompt_queue`, called from the same handler as the promotion
projection). A session that never changes re-read it never, which was harmless
while nothing could mutate the queue from the daemon side.

Delivery broke that. The daemon claims an entry and admits a turn with **no
reply channel**, so no client-initiated read can discover it: an entry the user
queued would sit displayed as `pending` while its turn ran, and nothing on
screen would ever say it was no longer waiting. `CoreEvent::UserPromptQueue` is
therefore pushed after every delivery attempt that changed the queue, and
`App::apply_core_event` adopts it through the **same**
`apply_user_prompt_queue_loaded` applier the read path uses — so a pushed
projection and a read projection cannot diverge in how they are filtered, the
superseded-session guard included.

Two properties the push depends on:

- The event carries the entry's **real** `status`, not a constant.
  `user_prompt_queue_entry_to_dto` hardcoded `"pending"` on the reasoning that
  every row in `list_live` was pending by construction — true until M003 gave
  `delivering` a producer. A `delivering` entry is visible and **not** editable,
  and a client can only grey that row if the status reaches it. The daemon
  refuses an edit to it with `user_prompt_queue_entry_delivering`, never
  `user_prompt_queue_expired`.
- `CoreEvent::UserPromptQueue` is classified `ClientLocal`, never `Safe`. It
  carries user prompt text, and `event_log.publish` feeds the projection sink as
  well as the frontend stream — marking it `Safe` would put a user's queued
  prompt into the durable projection store behind a check the
  `UserPromptQueueList` descriptor never ran.

### The `/snippet` box

`/snippet` (`components/dialogs/snippet.rs`, `SnippetDialog`) is a FocusManager-owned box over a corpus the daemon owns. It holds `SnippetListState::{Reading, Ready, Unavailable}`; `Reading` and `Unavailable` never paint a count, and `Ready(vec![])` is the only state that renders `No snippets`. The `d` action mounts a visible delete confirmation: `y` emits the compare-and-set delete, while `Esc` clears the armed state and leaves the record. `Tab` and `BackTab` switch the editor between title and body. A daemon-reported over-bound body remains intact in the open editor and the refusal includes its byte limit.

One `SnippetIntent` enum (`commands/snippet.rs`) carries every gesture, and one function (`insert_body`) is the only path from a stored body to the composer: it calls `PromptWidget::paste` and nothing else, so an insertion cannot submit, expand a placeholder, or start a run. `InsertTitle` and `EditTitle` use exact title resolution; duplicate titles are refused with the count and all ids.

The Session panel's `snippets` section (`SectionId::SNIPPETS`, registered in `components/session_sections.rs`) paints one row per listed title with the count in its header. Keyboard and pointer activation resolve to `SidebarActivation::InsertSnippet(title)` and `SnippetIntent::InsertTitle`, using the same list and title-resolution route as `/snippet <title>`. Its `SidebarSnippetState::{Unknown, Loading, Loaded, Unavailable}` distinguishes an unrequested/in-flight list, a verified empty list, and a failed read; only `Loaded` may paint `No snippets`, while failure paints `snippets unavailable`.

The slash completion source reuses the cached sidebar snippet list: `/snippet ` and `/snippet edit ` show title labels, prefix-filtered and bounded to `MAX_SNIPPET_COMPLETION_ROWS` (64). Accepting a row dispatches the corresponding insert/edit purpose; a typed exact title remains a fallback if it is absent from the displayed rows.

### The `/queue` box (M004)

M003 made the projection exist. M004 is the first milestone a user can
actually operate: `/queue` mounts `components/dialogs/queue.rs`, a
FocusManager-owned list of the session's waiting prompts.

It is a **view**, and every deliberate omission is a refusal to imply authority
the TUI does not have:

- The widget **never sorts**. `SessionState::user_prompt_queue` is the daemon's
  order verbatim; a locally re-sorted list would claim an order the queue does
  not have. Selection follows `entry_id` across a fresh projection rather than
  the index, because a projection that lost a row would otherwise slide the
  cursor onto a prompt the user never looked at — and a `d` there would delete
  it.
- **A `delivering` row is listed and offered to `d`.** The daemon refuses it
  with `user_prompt_queue_entry_delivering`; the box does not pre-empt that with
  a local rule, because the refusal is the authority's answer to a real
  attempt. It reports it as *being delivered*, never as *expired* — a
  delivering entry has not expired, and telling the user otherwise is a lie they
  might act on.
- **A delete applies the projection that delete produced.**
  `queue_projection` re-reads after a successful write and returns it in the
  same response, so the frontend issues no second `UserPromptQueueList`. The
  rendered list therefore cannot disagree with the write the user just made.
- **The box advertises exactly the keys it implements.** M004 shipped `j/k`,
  `r`, `d`; M005 added `a`, `e`, and `[`/`]`; M006 added `s`. Naming a key this
  widget does not implement — in the hint *or* in the empty state — is the
  specific dishonesty the milestone plan forbids, and the test that enforces it
  has now rejected the box twice: once when M005 landed a verb the hint did not
  teach, and once when M006 did.
  - **M007 adds a second guard arm to the same test.** `HINT_SCHEDULE` states
    the duration grammar (`30s/5min/2h/1d`) *and* the empty case, because the
    box is the only place that grammar is written down — a user who must leave
    the box to learn `1h` has already lost the prompt they were composing. `Esc` is answered by `handle_key` but
  deliberately absent from the hint, for the same reason `TreeDialog` omits it:
  the modal host claims `Esc` as its universal exit before consulting the
  widget.

Two wiring facts that are easy to get wrong:

- `Dialog::Queue` owns its keys in its component, reached through `FocusManager`,
  the sole key authority; there is no app-side dialog router. It is absent from
  `App::dock_target`, so the box remains modal and never docks despite declaring
  `docks_as_viewer()`.
- `close_dialog`'s `Dialog::Queue` arm cancels `DialogState::queue_delete_request`,
  `queue_add_request`, `queue_edit_request`, `queue_reorder_request`, and (M006)
  `queue_send_request`, so a mutation still in flight when the box closes cannot
  rewrite a projection nobody is looking at. Each slot is separate on purpose: a
  shared one would let a slow send-now be completed by — or overwrite — a later
  reorder. Close does **not** requeue anything: the box has no pending human
  decision, only a cursor.

`/queue` is **blocked for observers** by omission in the fail-closed
`is_observer_allowed_command` allowlist. No code registers it there, and
`crates/codegg-tui/tests/tui_render/user_prompt_queue_box.inc` proves it by executing the predicate against
`/queue` and the M005 subcommand names, with `/stats` asserted allowed so the
suite cannot pass against an always-false stub.

#### Authoring: `a`, `e`, `[`/`]` (M005)

M005 makes the box both a navigator and a text field. That is the whole hazard
of the milestone, and the seam that manages it is
`QueueDialog::is_text_step()`.

**The guard is structural, not per-letter.** `handle_key` matches the text step
**first, as a separate match**, and returns from it. The browsing arm is then
unreachable while a composer is open, so a sixth action added later cannot be
live in a text step by forgetting one guard. The alternative — `if
!self.is_text_step()` on each action arm — is the shape that produces the
defect: typing `d` into a prompt deletes a prompt.

There is no shared `captures_text` / `wants_text` predicate on `App`. The only
precedent is `ConnectDialog::is_text_input_step`, one method on one dialog, and
`is_text_step()` is that method again. Opening an `App`-level predicate is an
explicit non-goal.

Text lives in the **widget**, not in `DialogState`. There is therefore no window
in which a later `/queue` can commit text an abandoned step left behind — the
buffer is dropped by the same unmount that drops the box.

- **`a` — add.** Composes text, commits on `Enter`. The `entry_id` is minted at
  **commit** (`start_queue_add`), not when the step opens, because
  `entry_id` is the protocol's at-most-once key: a retry carrying the same id
  converges on the same row instead of duplicating the user's sentence. An
  abandoned step therefore burns no id. The response's projection is applied
  directly — no second read — and the cursor follows the minted id.
- **`e` — edit in place.** Seeded with the selected entry's current text, so an
  edit starts from what the user can see on the row. It commits the entry's
  **existing** id: minting a new one would turn "correct this prompt" into "add
  a second prompt and orphan the first". Identity and ordinal are the daemon's
  to hold, and the box only renders its answer.
- **`[`/`]` — reorder earlier/later.** Not `Shift+K`/`Shift+J`: this box
  already uses `j`/`k` for movement, and a shifted variant of the movement key
  that does something *other* than move is a pairing people misfire.

**The permutation is built from `pending` rows only.** This is the milestone's
sharpest edge. The rendered projection contains `pending` **and** `delivering`
rows (`list_projected_in`, `LIVE_STATUS_PREDICATE`), but `reorder` validates
against `list_live_in`, whose `WHERE` is `OPERABLE_STATUS_PREDICATE`
(`status = 'pending'`), and `is_permutation` demands **exact length equality**.
A client that sends every id it rendered is refused with
`user_prompt_queue_order_mismatch` the moment one entry is mid-delivery.
`QueueDialog::pending_permutation` therefore permutes the operable subset and
never computes an ordinal — the daemon owns those.

**One local refusal, and it is the exception.** M004's rule is "let the daemon
answer a real attempt". Reorder cannot follow it: with a `delivering` selection
the permutation would be built from the pending subset, **succeed**, and reorder
nothing — a silent no-op. So `reorder_selected` refuses locally and names
which end it is at, via `TuiMsg::QueueReorderUnavailable`. There is no daemon
call that can express "this particular row is not yours to move".

**`order_mismatch` re-reads once and reports.** It never retries: the check is
exact-length set equality, so a blind retry against a stale projection turns one
refusal into a contention source. Re-reading surfaces the truth (usually another
frontend's mutation) and the user's next `[`/`]` is built from the corrected
order.

**Refusals keep their own sentence and the user's words.** A bounds refusal
(`entry_too_large`, `too_many_entries`, `invalid`) restores the composed text
into the composer, because the fix is to shorten it. An ownership, delivery-state
or expiry refusal does not — retrying cannot work there, and restoring text
would suggest it can. The `unowned` sentence says the repair is a separate
explicit operation outside this box and deliberately does **not** name a slash
command, because no command registers one.

**Composed text travels exactly as far as it must.** It rides in
`UserPromptQueueAddFinished`/`EditFinished` so a refusal can restore it, and
nowhere else: no toast, no hint, no `tracing` call. The dialog renders the
buffer bound by width with an announced truncation.

#### The duration step (M007, ADR-0039)

`a` and `e` are **two** steps, not one. `Enter` on the prompt text advances to a
duration field; `Enter` there commits. The third state — text, duration, and a
committed box — is what the user sees.

**A separate step, not an inline suffix.** The obvious cheaper design is a
delimiter in the text (`ship the docs | 1h`). It was rejected because prompt text
is user data the box must not reinterpret: any delimiter is a character the user
cannot type, so `ship the docs | 1h` and `ship the docs | 1h | check the 1h
build` are not distinguishable. A second step makes the due time a first-class,
editable field instead, and it is what lets `e` edit an existing schedule
rather than only new ones.

**The duration step is inside `is_text_step`, not beside it.** That is the whole
safety argument: it inherits every property that keeps a stray `d` from deleting
a prompt while someone is typing `2d`. Its `Esc` goes **back** to the text step
rather than cancelling, because the prompt is still in the buffer and making
`Esc` discard it would mean a mistyped `2d` costs the whole prompt.

**An unparseable duration is refused in the box, with no request.** The grammar
is a UI-level fact the box already owns; sending a string to the daemon to be
told "that is not a duration" spends a round trip to deliver a message the box
can give first. A bare number is refused rather than guessed. The refusal quotes
what the user typed — which is a duration token, never prompt text — and the
field keeps its contents so the fix is an edit.

**Rows are marked by character, not by colour.** `@2h` / `@30m` for waiting,
`@·` for due, blank for immediate. The `@·` state is the one that earns the
marker: "scheduled for 09:00" and "09:00 has passed and it still has not run"
look identical otherwise, and they are very different states for a user deciding
whether to press `s`.

**Remaining time rounds up, and rolls into the next unit.** `format_remaining`
never prints `60m`: an entry 59m59s out reads `1h`. Flooring would make a prompt
the user scheduled "for an hour" read back as "59m" and look like an off-by-one.

#### `s`: send now (M006, ADR-0036)

`s` is the only queue key that reaches **into a live turn** instead of writing to
the queue. Everything else in this box authors, reorders, or discards rows; `s`
hands one row to a turn that already exists.

**The request names the entry and nothing else.** No text, no turn id. The daemon
loads the stored prompt — ADR-0035's durable-entry rule is what makes that safe,
because the text cannot differ from what the user queued — and resolves the
active turn from its **own** runtime handle. A client therefore cannot submit
text no queue entry accounts for, and cannot steer a turn that ended a moment ago
by naming the id it saw.

**Four outcomes, not two, and that is the whole design.** The steer happens
*before* the settlement, so "the turn refused it" and "the turn took it but the
queue could not record that" are different states with different correct
copy. `UserPromptQueueSendNowResult` is `Accepted`, `AcceptedNotSettled`,
`Refused { code }`, `EntryNotFound`. Reporting the third state as an error would
tell the user to resend a prompt that has already run — the exact duplication
ADR-0036 forbids. Reporting it as success would hide that the row is still
`pending`.

**Six outcomes, six sentences, and no sentence promises more than acceptance.**
`s` is a *handover*: the prompt joins the running turn's message stream. Whether
the model reads it, believes it, or acts on it this turn is not knowable at the
moment of acceptance, so no copy says "the model will…", "forced", or
"guaranteed". A user told "sent" for a channel that was `Full` has been lied to;
a user told the same for a `Closed` channel cannot tell their prompt went
nowhere. `send_now_outcome_message` owns all of that mapping, and
`user_prompt_queue_the_send_now_sentences_are_all_different` asserts the six are
pairwise distinct and quote no prompt text.

**Two local refusals, and they are different kinds of fact.** `delivering` is a
fact about the *row* — it is already running as its own turn, and no retry
changes that — so the box refuses without a round trip, exactly as reorder does.
No-active-turn is a fact about the *box's own snapshot*
(`session_state.active_turn_id`), and it is only a fast path: a stale snapshot
sends a request the daemon can refuse truthfully, which is the safe direction.
The daemon remains the authority.

**Send-now is not a `QueueMutation`.** ADR-0037 deliberately excludes steering
from the durable owner binding, so gating `s` on `ControllerScope::QueueMutation`
would refuse the legitimate case of a principal steering its own turn in a session
it does not own. The dispatch arm is its own handler, gated by the turn
controller, with the queue-ownership question re-asked **inside the settlement
transaction** — where it answers a different question ("may this principal change
this queue?") about a different write.

**The projection rides along on every outcome, refusals included.** A refusal may
mean another frontend already moved or removed the row, and a box left showing it
is showing something the daemon no longer holds. This is the same
"apply the projection this write produced" rule M004 established for mutations,
extended to the case where the write did *not* succeed.

**No retry, ever.** Every refusal is a fact about the turn — full, closing,
unsupported, not yours — and retrying a request whose answer is "definitely no"
is how one refusal becomes a contention source.

#### What a released delivery does (C001)

`renumber_dense` used to displace **every row in the session, status-blind** and
then re-densify only the client's pending rows, so a `delivering` row was pushed
above the dense band and nothing ever wrote its ordinal back. M005 measured the
consequence and recorded it as accepted-and-documented: the row sorted **last**,
and a released delivery returned to `pending` at the back of the queue carrying
`USER_PROMPT_QUEUE_RENUMBER_BAND_OFFSET` (1 000 000) instead of a dense ordinal.

**C001 fixed it.** `renumber_dense` now writes the whole **live** set, folding
the caller's desired pending order together with each non-pending live row held
at **the rank it already had**
(`merge_operable_into_live`, `crates/codegg-core/src/session/user_prompt_queue.rs`).
The displacement step is unchanged — terminal rows still hold ordinals under the
session-wide `UNIQUE`, so they still have to be pushed clear of the band — and
the client's permutation contract is unchanged: it still sends **pending ids
only**.

The box is unaffected and stays correct: it renders the daemon's ordinal verbatim
and never renumbers locally, which is why this was always a store defect and never
a TUI one. A released prompt now resumes where the user put it.

### Turn-submit staleness

`App::turn_submit_request` is an `AsyncUiRequestState`, and
`TuiCommand::TurnSubmissionFinished` carries its `generation` alongside the
daemon's `request_id`. These are different questions and stay separate:

- `request_id` is the **daemon's idempotency key**, derived from the submitted
  payload. An identical retry reuses it so daemon receipts prevent replay.
- `generation` is the **frontend's local staleness marker**.
  `apply_turn_submission_finished` calls `finish(generation)` first and drops the
  completion when it returns `false`.

That check was missing. The old arm cleared `pending_turn_submission` only when
the ids matched but then tore down turn state *unconditionally*, so a late
completion from a superseded submission could still null a live turn's identity.
`App::cancel_turn_submit` invalidates an in-flight submit on tab switch,
reconnect, and project change — the daemon turn is not undone, it keeps running
and its events still arrive, but the completion must not act on state the user
has moved past. On reconnect the submitted prompt is handed back alongside it:
the daemon may well have accepted the submit before the socket died, so the user
resubmits explicitly, and `retry_without_message` plus daemon-side turn
admission keep that from becoming a second transcript entry or a second turn.

The stall watchdog remains the backstop for the case where the daemon accepted
the turn and then went quiet — a different failure, and still measured by
silence.

### Turn-stall watchdog vs. long tool calls

`check_turn_stall` measures *silence*, and `bash` is silent by construction —
it delivers its output only on completion, so a multi-minute build emits no
events at all. `SessionState::running_tool` (set on `ToolStarted`, cleared on a
matching `ToolCompleted`, in both transports) lets the watchdog tell "working"
from "wedged": an in-flight call re-arms the timer instead of failing the
turn, up to `TURN_STALL_TOOL_GRACE`, which matches the shell timeout ceiling
so a runaway tool still trips the watchdog.

Todo updates reach the frontend as `CoreEvent::TodoListUpdated`. The bus event
that originates them (`AppEvent::TodoUpdated`) is published on the
process-local `GlobalEventBus`, which does not cross the daemon process
boundary — a connected TUI only ever saw whatever it happened to poll at
startup until this variant was added.

### Text wrapping

`ratatui::widgets::Paragraph::line_count` is behind the unstable
`rendered-line-info` feature, so wrapped scrolling cannot be delegated to the
widget. `crates/codegg-tui/src/wrap.rs` owns the shared implementation: `wrap_to_strings` /
`wrap_count` for word-wrapping with hard-break for overlong tokens, and
`ellipsize_to_width` for single-row truncation. The chat viewport pre-wraps
message lines with it (the widget paints no `Paragraph::wrap`, so a line wider
than the viewport is clipped at the edge); the `/logs` dialog scrolls in
wrapped rows rather than logical lines.

Every tool/shell output path wraps to `width - TOOL_OUTPUT_INDENT`, including
the pre-numbered `read` path — that block carries no fence chrome, so its line
numbers are its own gutter and the wrap budget is `width - gutter`. A path that
skips the wrap is not merely clipped, it is *unreachable*: there is no
horizontal scrollbar and `scroll_left`/`scroll_right` are no-ops.

#### The styled, word-aware wrap

`crates/codegg-tui/src/wrap.rs` owns a second engine, for text that carries a style:
`wrap_styled_spans_by_word_rows(spans: &[Span<'static>], width: u16) ->
Vec<WrappedRow>` and `wrap_styled_spans_by_word(spans: &[Span<'static>],
width: u16) -> Vec<Line<'static>>`. The main buffer and the composer share
it. Its contract:

- **It breaks at whitespace.** Words are placed greedily, separated by a single
  space, and trailing whitespace is dropped. A token that alone is wider than
  the row is hard-broken at character boundaries — exactly as `wrap_to_strings`
  does, so the two engines agree.
- **It preserves each word's style.** A span is split at word boundaries
  rather than flattened, so a style that spans a boundary survives on both
  sides of it.
- **It preserves byte offsets.** `WrappedRow { slices, source_start,
  source_end, width }` and `StyledSlice { text, style, source_start,
  source_end }` report the byte range of the source behind them:
  `source_start` is inclusive, `source_end` is exclusive, and both are offsets
  into the concatenation of the input spans' contents.
- **A terminal control sequence is one atomic, zero-width token.** It never
  ends a word, never consumes row width, and is never split across two rows.
  An OSC-8 hyperlink would keep its opener and its closer whole across a wrap,
  and the URL in the sequence's parameters would consume **no** row width — a
  hyperlink's target is a parameter of the sequence, not text. Nothing the TUI
  produces carries such a sequence today (see "The prose path carries no
  OSC-8"), so this is the engine's contract for an out-of-band writer, not a
  path the cell buffer takes.

A `width` of zero returns the source as one unwrapped row, and an empty source
returns one empty row, so the row count is never zero for a non-empty buffer.

The contract above is **unchanged by M006**, which changed only the wrap's
internal cost: the rows, the byte offsets, the styles and the escape handling
are the same, and an OSC-8 opener and closer still travel whole. What became
linear is recorded under "The render path's caches (C006)".

**The prose path carries no OSC-8.** A ratatui cell buffer holds one symbol
per cell, so the zero-width `ESC` of an OSC-8 sequence cannot reach the
terminal: its parameters are painted as literal text and the visible URL is
duplicated. The assistant-prose link builder therefore emits the visible text
under the theme's link style and no terminal hyperlink at all. The wrap
engine still treats a control sequence atomically for any out-of-band writer
that carries one; the cell-buffer path must not produce one.

**Which paths use it.** The model-authored text — the assistant prose, the
reasoning body and the streaming tail — reaches the renderer through the
markdown path (`wrap_markdown_spans` → `wrap_styled_spans_by_word`), and every
markdown text node goes with it: paragraphs, headings, block quotes and list
items. **Fenced code blocks and the `read` tool's output stay character-aware**
(`wrap_code_spans`): a code block broken mid-word is normal and expected, and
code must not be re-flowed at word boundaries.

The **fallback style is applied at the call site**: `wrap_markdown_spans`
re-styles a span whose style is `Style::default()` before wrapping it, because
the primitive has no fallback-style parameter and a default-styled span would
otherwise be wrapped unstyled.

**The measured effect.** The character-aware wrapper emitted one span per
character, so the per-layout allocation grew with the length of the answer. On
a 291-character paragraph at width 60 the allocation fell from **290 spans to
82 slices** (3.5×); on a 411-character paragraph, from **409 spans to 118
slices** (3.5×). The **row count goes up by one per paragraph** (5 → 6 and
7 → 8): the word-aware wrap leaves slack at each row end where the
character-aware wrap filled every row to the exact column, so a paragraph can
now occupy one more row than it did. The transcript's scroll range is derived
from the rows that are drawn, so that extra row is part of the contract rather
than a rounding difference.

The plain string engine is unchanged and still exists: `wrap_to_strings`,
`wrap_count`, `ellipsize_to_width` and `visible_width`.

### Chat viewport scrolling

The row index (`crates/codegg-tui/src/components/messages/layout.rs`) is the contract between
what is drawn and where you can scroll. `MessageLayoutCache` holds the rows the
renderer actually emitted and derives every offset from them, so `scroll` is a
true row index into the drawn buffer.

This is deliberately *not* an estimate. `MessagesWidget::estimate_msg_lines`
used to re-derive row counts by re-implementing the emit loops, and it drifted
on two tool-output paths — it counted wrapped rows for collapsed output while
the renderer wrapped the first N *logical* lines, and it counted wrapped rows
for `read` output while the renderer emitted one unwrapped row per line. Since
the disagreement is per message it accumulated down the buffer: the further back
you scrolled, the further the cached offset sat from the row actually drawn.
Symptomatically that is a transcript that clips off the edge and gets worse the
longer it gets, with most of the history unreachable.

Two rules follow:

- **There is one row producer.** `MessagesWidget::build_message_rows` is it.
  Anything that needs a row count builds rows; anything that draws rows uses
  the same call. Do not add a cheaper counter beside it.
- **Rebuilds are suffix-scoped.** `rows_dirty_from` is a watermark, and
  `MessageLayoutCache::truncate_from` drops only that suffix. Streaming appends
  to the last message, so a token costs one message rather than the whole
  transcript; `invalidate_rows_from` is the general form and
  `invalidate_tail_rows` its `len-1` shorthand. A suffix (rather than a set of
  dirty indices) is what lets the blank-collapse across a message boundary be
  recomputed correctly during a partial rebuild.
- **`invalidate_tail_rows` is only correct for a mutation that *is* the tail.**
  It used to be documented as "the streaming/tool-result path", and
  `update_tool_call` used it while searching every message for the matching tool
  id — which is the tell. A suffix rebuild is only valid when the write landed
  at or after the suffix start, and a tool result does not: `add_tool_call`
  pushes a **new message per call**, so when a turn issues several tool calls
  the earlier ones are not the tail by the time their results land. Those rows
  stayed cached with the running styling, so the row kept its "working" colour
  until the user clicked it — and clicking happened to invalidate the *correct*
  index via `invalidate_rows_from`, which is why a click appeared to fix the
  colour. **Any mutator that searches for its target must invalidate from the
  index it actually found**, the way `mark_tool_call_running` already did.

`messages.max_scroll()`, `scroll_position()`, `scrollbar_state()` and the render
all read that one index, so they cannot disagree. `MessageLayoutCache::new` and
`find_visible_range` no longer exist — the render slices rows directly instead
of rebuilding a window of neighbouring messages and converting a cache offset
into a position inside it.

### The detail view: the payload, not the banner

An expanded tool call shows what the call was and what it returned, in a form a
person can read. The formatting is a **display-side** projection and lives in
`crates/codegg-tui/src/components/messages.rs`:

- `extract_trust_frame_payload_for_display(output: &str) -> &str` pulls the
  payload out of the external-content trust frame. The frame header is
  recognised **only in the output's first line** and only within a bounded byte
  budget (`TRUST_FRAME_HEADER_MAX_BYTES`); it has to name a known marker
  (`TRUST_FRAME_MARKERS`) *and* carry the frame's trust attribute, so a
  bracketed word that is not a frame is not mistaken for one. The closing
  marker is found with one reverse search over the body. An **unframed output
  is returned unchanged**, and a frame whose **closing marker is missing**
  yields the payload after the banner.
- `format_payload_for_display(payload: &str) -> String` pretty-prints JSON
  (`serde_json::to_string_pretty`) and falls back to the **raw text** otherwise.
  An empty payload formats to nothing without failing.
- The structured tools — `websearch`, `research`, `webfetch` — render the
  **outline** (`render_structured_output_outline`): an indented result set that
  prints every leaf scalar, which *is* the readable form of the payload rather
  than a second copy of the document beside it. Every other output renders
  pretty-printed JSON when it parses and the raw text otherwise. The tool
  **input** gets the same treatment, so a JSON argument is shown pretty-printed
  instead of as one dense line.

The **trust banner is not shown**. The extraction removes it, and the header's
expand affordance and the "(+N more lines)" count come from the **drawn
body** — the count has to describe the rows that are actually drawn. (`read`
is the one exception: it renders its own numbered code, so its count still
comes from the raw output.)

The frame itself is a prompt-injection defence and it is **not** weakened by
this: `src/search_backend/framing.rs` is unchanged, and the model path still
receives the frame byte for byte. The TUI only *reads* it, and it duplicates
the marker names (`TRUST_FRAME_MARKERS`) because the framing module is the
model path's contract and is not the TUI's to change. See
`architecture/search_backend.md#trust-framing-framingrs`.

### The disclosure model: collapsed by default

The transcript's disclosures are **collapsed by default**. A tool call is one
row and a reasoning block is one row, so a screen of tool calls can be skimmed
rather than scrolled. The state is per **part** — `MsgPart::ToolCall {
expanded }` and `MsgPart::Reasoning { collapsed }` — not per message, and
model prose is not a disclosure at all.

**The collapsed tool call is one row.** The tool-call arm renders no preview
row and no `"(+N more lines)"` hint while the call is collapsed. The
transcript's one remaining `"(+N more lines, click or toggle to expand)"`
hint belongs to the separate `MsgPart::ShellCell` part, which keeps its own
preview rows.

**The header is one row, and the ellipsis lands on the target alone.** The row
is `"  " + icon + " " + name`, then the **target**, then the summary, then the
hidden-output counter, then the affordance (`expand` / `collapse`). The
target's budget is `header_width − (name + summary + counter + toggle) − 1`,
where `header_width` is the widget's width less `TOOL_HEADER_INDENT`. The
icon, the name and the affordance are never **ellipsized**; only the target
is. The old 400-column target ceiling (`TOOL_TARGET_MAX_WIDTH`) is **gone**
from the tree — the row's remaining width is the only ceiling.

**The hidden-output count moves into the header.** A collapsed call shows
` (+N lines)` between the summary and the affordance, and the **expanded**
header drops it: with the content visible, the count of hidden lines is noise.
The count describes the body that *would* be drawn rather than the raw output,
which is what makes it a count of what there is to expand. (`read` is the one
exception: it renders its own numbered code, so its count comes from the raw
output.) While the call is collapsed the daemon-side summary's own
`output_lines` entry is suppressed, so a row never shows two line counts.

**The collapsed case is the cheap one.** The body is built only under the
`expanded` test, so a collapsed call — the default — builds no body: no payload
parse for a body, no formatted rows, no wrapped preview. Its count comes from a
count-only read of the payload that produces neither a formatted row nor a
pretty-printed string, which is what keeps the number identical without building
what is not drawn. An expanded call parses once and draws the body it built, and
that body's own length is the count.

**Reasoning blocks default to collapsed.** Every construction site of a
reasoning part sets `collapsed: true` — four in
`crates/codegg-tui/src/components/messages.rs`, one in `crates/codegg-tui/src/commands/sessions.rs`. The
collapsed header reads `Thinking`, or `Thought for <duration>` once the block
has run. The global `show_thinking` switch hides the reasoning **body** but
still draws that one-line header.

**Model prose is never collapsed.** The assistant's prose is always drawn in
full, and the expand-all gesture does not touch it.

Two exceptions to the one-row header, and both are deliberate:

- **A pending or running call with no output yet draws a second row.** The
  row below the header reads `queued — waiting on your approval · Enter to
  review`, `queued — not started yet (waiting on admission or approval)`, or
  `running — waiting for command/tool output...`. It is the **backup way back
  into a dismissed approval**, so it is kept: the one-row promise holds for a
  call *with* output.
- **The summary yields at narrow widths.** When the fixed parts do not fit,
  the summary (duration, exit code) is dropped so the name, the counter and
  the affordance survive. The affordance is never clipped.

### Advisor consultation row (M002)

`/advisor` is a daemon-catalog-owned status read. The daemon resolves `[advisor]`
through the shared `crate::advisor::resolve` path with the selected session's provider
context, bounded to five seconds. The status distinguishes off, resolved, and configured
but unresolvable, and includes the deadline and the forwarding disclosure.
Model changes remain configuration edits because the session selection is for the turn's
provider/model, not an independent advisor selection.

The consultation itself uses the ordinary tool-call disclosure. The call takes **no
arguments** — the conversation is its input — so the row shows the tool's identity alone and
never a target, and completed advice stays collapsed until expanded. While running, the row shows elapsed
time measured locally from the observed `ToolStarted`; the existing render cadence
refreshes it, and the matching `ToolCompleted` freezes the value. Neither event publishes
the advisor model or elapsed duration, so the row does not claim a model. Its guidance
points to `/stop`, which stops the turn; there is no per-consultation cancel action.

### A row resolves to its part, not to its message

`crates/codegg-tui/src/components/messages/layout.rs` records the **part boundaries**
alongside the rows:

```rust
pub enum RowPart {
    ToolCall { part_idx: usize },
    Reasoning { part_idx: usize },
}
pub struct PartSpan { pub part: RowPart, pub start: usize, pub count: usize }
```

`MessageLayoutCache` gains `part_offsets: Vec<(usize, RowPart, usize, usize)>`
— `(msg_idx, part, first row index, row count)` per expandable part, in row
order. The **one** row producer records the runs: `build_message_rows` returns
them, and its assistant branch `build_assistant_parts_lines` pushes a
`PartSpan` at the end of the reasoning arm and at the end of the tool-call
arm. `push_message` then translates the spans through the blank-collapse, so a
part's recorded range is the range of what is **drawn**, not of what was
emitted. `find_part_at_line` binary-searches `part_offsets` exactly as
`find_message_at_line` does `message_offsets`, then returns a part only when
the target row falls within that candidate's recorded range; the message-level
resolution is untouched.

Viewport lines first pass through `content_line_at_viewport_line`: rows reserved
for search chrome have no content target, and content rows subtract
`search_chrome_rows()` before adding `scroll_position()`. Rendering reserves the
same search-chrome rows, so click coordinates stay aligned with the painted
transcript. The resolution path is
`MessagesWidget::part_at_viewport_line(line)` →
`cache.find_part_at_line(content_line)` → `Option<(msg_idx, RowPart)>`.

The **click handler** (`App::dispatch_click` → `on_click`, the viewport arm)
resolves the **part** and toggles **that** part:

- a row that belongs to a tool call toggles the tool call
  (`toggle_tool_call_part`);
- a row that belongs to a reasoning block toggles the reasoning block
  (`toggle_reasoning_part`);
- a row that belongs to **neither** toggles **nothing** — an explicit no-op,
  not a fallback to the message-level toggle.

The old ordering asked "does this message have reasoning?" before "does it
have tool output?", so in a message carrying both the reasoning arm won every
time and the tool call could never be reached by clicking. The reasoning block
is now reachable only by clicking a reasoning row. A pending call's **status
row** resolves to the tool call.

### The expand-all gesture

One gesture opens the whole transcript. The action is
`InputAction::ExpandAllDisclosures`, and the matching `ActionKey` is
`ActionKey::ExpandAllDisclosures`, so it is user-rebindable and appears in the
keybind editor.

- The chord is **`Ctrl+Alt+O`** —
  `(KeyModifiers::CONTROL | KeyModifiers::ALT, KeyCode::Char('o'))` — and it
  is bound in **both** maps. It is **`Ctrl+Alt` and not `Ctrl+Shift`** because
  the app never pushes keyboard-enhancement flags: in legacy xterm encoding a
  `Ctrl+Shift+O` keystroke arrives indistinguishable from `Ctrl+O` and fires
  the workspace dashboard. That is the app's **chord contract** (below), and
  `crates/codegg-tui/tests/tui_render/modifier_chords.inc::no_binding_map_contains_a_control_shift_entry`
  fails if either map binds `CONTROL|SHIFT`.
- `Ctrl+O` still opens the workspace dashboard in **both** maps. The new chord
  is additive; it does not take the dashboard's key.
- The palette command is **`/expand-all`** (aliases `expand-disclosures` and
  `collapse-all`), dispatched to the same handler.
- **Neither press announces itself.** The transcript shows which way the
  disclosure went, so the gesture is not a toast: it reported what the
  operator had just done and could see. This supersedes the acceptance
  criterion in
  `plans/implementation/tui-main-buffer-text-rendering/004-row-precise-disclosure-and-expand-all.md`
  (notification-surface M002, 2026-11-29).

Expansion covers every tool call and every reasoning block. Model prose is
untouched — it is never collapsed, so there is nothing to expand.

**The key-authority guards were repaired, not extended.**
`scripts/check_tui_composer_key_authority.py` models **four** chords — five
until `OpenDiff`'s `Ctrl+Alt+D` was retired — and policed the new chord-only
action with its **existing** rules: bound in both maps, reachable by a chord and never by the bare claimed
letter (`o` is the composer's), and documented under its modifier chord. Its
brace matcher was repaired to be comment- and literal-aware — it previously
stopped at a `}` inside a comment and so had never seen the second half of the
vim map. `scripts/check_tui_editor_key_authority.py` had two **stale counts in
prose** (66 → 72 Normal-mode chords; "three" → "two" guard-block chords),
corrected against the guard's own summary line. **No new static guard was
added.**

### Command output → Info Dialog

`App::show_short_or_info(info_type, lines)` opens or refreshes the scrollable
persistent `InfoDialog` through `App::open_info_dialog`; the short-toast branch
was removed, so usage, reports, lists and short structured results all land in
the dialog selected by `info_type`. An already-mounted `InfoDialog` is updated
in place rather than stacked.

### The notification surface

`ToastManager` (`crates/codegg-tui/src/components/toast.rs`) is the only toast surface: four
`ToastLevel` values (`Info`, `Success`, `Warning`, `Error`), at most ten live, three painted, and a
50-record retained history that `tick` never shrinks.

Live notifications are identified by message and emitting callsite. A repeated
message from the same callsite replaces its live toast and restarts its display
duration; each occurrence remains in the bounded notification history.
`TuiLayout::plan_frame` publishes the banner as a floating overlay in
`FramePlan::toast` — flush to the frame's right edge, starting at the
transcript's first row — and `App::render` paints the manager only there. It
takes no row from the composer and cannot move the transcript floor: the
overlay is bounded by the transcript it covers, painted after the panels so it
floats over a docked column, and before the dialog so a modal still wins.

The box is opaque. `ToastManager::render` clears the area it owns and gives the
toast's block the theme's background, so the column the toast floats over
cannot bleed through the message: a toast is a box, and a box whose interior
shows the surface behind it is not a box. The clear is what makes the box
opaque — a background alone recolours the cells under the box and leaves their
characters standing, so the panel's text reads through the message. The border
keeps the level's colour and the body keeps the theme's foreground, so the
text itself is unchanged.

The box is sized before it paints, so the height estimate and the paint must be the
same rows: `toast_height` counts with `crate::wrap::wrap_count` and the painter draws
the rows `crate::wrap::wrap_to_strings` produced. A character count is not a row count
— a message whose words break early is taller than its length suggests, and the
mismatch clipped the last row, which is how a two-identifier notice lost its second
identifier.

What may become a toast is recorded, not remembered. `docs/toast-disposition.toml` carries one
entry per `path` + `symbol` + constructor, and the vocabulary is closed to the policy classes: a
live production site must carry `alert`; `test` records unit-test code asserting the notification
surface; and `removed` is a zero-count tombstone whose `messages` record what went and whose `rule`
names the surface that carries the information now. `scripts/check_toast_disposition.py` fails on
an unrecorded site, a stale entry, a live production disposition outside `alert`, and a
resurrected tombstone; its `--write --decisions FILE` writer is the only manifest writer. The
decisions JSON has `new` reviewed alert sites and `transitions` for existing production sites,
which may re-dispose to `alert` or retire to `removed` with non-empty `messages`; the writer
refuses to mutate or resurrect a tombstone, retire a live site, or re-dispose a stale site to
`alert`, and it refreshes recorded counts and message expressions from the tree. The four rules
the dispositions encode: a toast announces something the operator may have missed; it is never the only place a message is seen; it never repeats text the destination surface
renders; and it is never generated by a direct action.

The additional rules are:

5. A toast is not a log line. Information that records what the system did belongs in the log; a
   toast must carry something the user should be aware of and act on.
6. It never echoes back an action the user just performed.
7. It never carries usage hints or key-mapping hints.
8. It never reminds the user how to perform another action based on an action they just performed
   (for example, a reminder to press Escape to return to normal mode).
9. It never guides the user to use the software. If a toast carries only advice about what the user
   should do next, it is not a valid toast.

Toasts are for errors, warnings, agent and subagent stops and failures, an agent asking a question
(useful when the user is looking at another surface), and comparable events the user should be aware
of. This class list is closed: a site outside it is a log record, or belongs on a persistent
surface that outlives the box.

The constructor set is the alert vocabulary, and each constructor states its class where it is
declared (`crates/codegg-tui/src/components/toast.rs`): `error` and `warning` are the alert class
(a failure the operator may have to report; a condition they may have to act on), `success` is an
asynchronous completion they may have navigated away from, `info` is a missable outcome that is
neither — the refusal that explains why a key did nothing or a neutral completion — and `add` is
the single funnel, for a call site that builds the `Toast` itself. These descriptions do not widen
the closed class above: each site still has to fit that class, and an action hint or next step alone
is not a toast. Every one of them carries the I2 obligation: the same information must also reach a
surface that outlives the box.

Every live production site is recorded `alert` regardless of which constructor it calls: the
constructor states the level, and the manifest is what keeps an echo impossible to ship quietly —
the site's rule is written down and reviewed, and a non-`alert` production disposition fails the
guard.

Prompt-state affordances live on the surface that owns the state, not in a toast. Arming a shell
question renders `ASK #{id}` on the composer, the placeholder
`Ask about shell run {id}… (Enter sends · Esc cancels)`, and the hint
`Enter ask about shell run {id} · Esc cancel`; an armed stop renders the key hint ending
`again to stop agent` above the composer; the sessions list's armed empty cleanup renders
`delete {count} empty session(s)? C again confirms`; and opening the Project view relies on its
title rather than announcing its keys. Each move is pinned by a render test. A live alert names
its condition: guidance, key and usage tails are removed, except value enumeration (`Use stdout,
stderr, or combined`; `Use the task id so the address is exact`) and the documented `/doctor`
diagnostic pointer.

Cross-session attention is one recorded `alert` site:
`apply_core_event` in `crates/codegg-tui/src/app/mod.rs` renders a warning
toast `"{class phrase}: {label}"` and never switches sessions. The
daemon-owned forwarder (`src/core/attention.rs`, started beside
`start_event_bridge` with its `EventLog` subscription created before spawn)
maps live `QuestionPending` to `agent_question`, `TurnFailed` to
`agent_failed`, `TurnCompleted` with stop reason `error` to `agent_failed`
and every other completion to `agent_stopped`, and
`SubagentCompleted`/`SubagentFailed` to `subagent_stopped`; it ignores its
own attention events and unclassified events. The additive
`CoreEvent::AttentionNotification { session_id, project_id, class, label }`
carries identity, class and a single-line control-free label bounded to 80
characters (project display name or bounded project-id fallback, `/`, session
title or bounded id fallback); it never carries error text, question text, tool
arguments or output. Delivery is raw and live-only: `event_matches_raw_filter`
admits the event to any non-empty connection subscription filter, while
`event_matches_filter` and replay exclude it; it is neither persisted in
SQLite nor mapped into the projection. The receiving frontend skips the event
when its session id is the active session (the origin's own dialog/status path
handles it once) and when `notifications.cross_session` is false; the gate
defaults to true, is stored on `App::cross_session_notifications` and
refreshed on every config reload, and is read when the event arrives, so
nothing is queued or replayed when it is later enabled. A burst from one origin
collapses to one live toast via the message+callsite dedupe while every
occurrence remains in history.

The retained history is one body with two views.
 `/logs` shows the daemon log tail followed by the
notifications; `/toast` shows the notifications alone. `App::open_logs_window` takes a
`LogsView` (`All` or `Notifications`) and a one-shot `pending_logs_view` lets `/toast` open the
docked Logs panel at the notification view without changing what the panel shows to anyone else.
One builder formats the records, so the two views cannot disagree about a record's shape.

### Interactive Terminals (M003)

Reference TUI experience over the M002 attach/resume protocol. The
TUI owns no PTY/process state: `App::interactive_terminals`
(`crates/codegg-tui/src/interactive_terminal.rs`) is a bounded projection of daemon
handles/output, and `crates/codegg-tui/src/commands/interactive_terminal.rs` issues
every mutation as a daemon `CoreRequest::InteractiveProcess*` operation
through the TUI `CoreClient`.

Workspace routing is canonical: an attached session's workspace binding remains
authoritative; without a session, a new terminal uses the active project tab's
daemon-assigned workspace ID. The TUI refuses when neither supplies a canonical
identity and never derives one from a path or process cwd. The existing
`InteractiveProcessCreateRequest.workspace_id` carries that identity, which the
daemon resolves against registered workspaces before creating the PTY. The PTY is
workspace-owned, the daemon remains the execution owner, and no chat session is
created to obtain it.

**The transport boundary: interactive terminals are delivered on the
socket-daemon frontend, and refused by name everywhere else.** Every
interactive-process operation needs a `CoreClient`, and the `/tui`
WebSocket attach frontend never has one — `crates/codegg-cli/src/client/attach.rs` opens
that socket and speaks `protocol::tui::TuiMessage`, so no
`CoreFrame::InteractiveProcess*` can ever be sent from it. That
frontend's daemon is present and healthy; it simply does not carry
terminal traffic to that client, and a refusal must say so. All nine
entry points therefore classify the fault through one seam,
`terminal_core_client` → `TerminalRefusal`, rather than each asking
"is there a client?" and reporting a missing daemon:

| `TerminalRefusal` | Meaning | Message |
|---|---|---|
| `TransportUnsupported` | the `/tui` attach frontend, which carries no interactive-process traffic | names the transport, says it does not carry interactive terminals, points at `codegg` / `codegg daemon attach` on the daemon host |
| `NoDaemonConnection` | a terminal-capable frontend with no live connection | `Daemon connection unavailable; <operation>` — unchanged, because it is the truth there |

The discriminator is `App::is_ws_attach_transport()`, never the app mode:
the socket-daemon frontend is `RemoteCore` too and *does* own a
`CoreClient`, so a mode-only gate would misreport that frontend as
unsupported. `scripts/check_tui_transport_authority.py` enforces this.

This boundary is about the *frontend*. The `/core` WebSocket endpoint is
a separate surface that routes arbitrary `CoreRequest`s, interactive
processes included; its remote authorization posture is tracked by
`plans/subsystems/remote-interactive-process-authorization-corrective-roadmap.md`
and is not settled by anything here.

- **Slash commands**: `/terminal` (starts a shell when nothing live is
  behind it), `/terminal list`, `/terminal show <handle>`,
  `/terminal focus [handle]`, `/terminal attach <handle>`,
  `/terminal resume [handle]`, and `/terminal send <handle> <text>`.
- **Focus gate — one key per meaning.** `/terminal` opens the box **already in
  INS**, so the first character a user types reaches the process. This is the
  contract, and it is deliberately stateless:

  | Mode | Meaning | Keys |
  |---|---|---|
  | **INS** | the process owns the keyboard | every printable key, `Enter`, `Backspace`, `Tab`, arrows, `Ctrl-C`/`Ctrl-D` → PTY. `Esc` → NOR. `Ctrl+]` → forward a real `0x1b` and stay in INS |
  | **NOR** | the reader owns the keyboard | `hjkl`/arrows move, `Ctrl+u/d` page, `e`/`b` word, `v` chars, `x` lines, `d` delete, `space+y` yank, `C` clear, `D` diagnostics. `i`/`Enter` → INS. `Esc` closes with detach (or drops an armed selection first) |

  `Esc` used to be both a mode key and a pass-through byte, disambiguated by a
  hidden `pending_escape` latch: one `Esc` went to the program, two left. That
  made the destination of a keystroke depend on state the user could not see,
  which is the specific reason the surface read as unusable — there was no way
  to tell from what you pressed where your keys were going. The latch is gone;
  the capability it protected is not. A full-screen program that needs its own
  escape gets `Ctrl+]`, so `Esc` is free to mean exactly one thing on every
  keyboard.

  A prompt is never submitted from terminal focus (`classify_key`, via
  `InteractiveTerminalController::classify_focused`).
- **Cursor**: INS draws the *program's* cursor (`TerminalScreen::program_cursor`
  — where the child accepts the next character); NOR draws the *reader's*
  (`hjkl`/`v`/`x` move it). `styled_lines` paints the cursor cell even when it
  is blank, because a shell prompt's cursor sits on an empty cell by definition
  and trimming trailing blanks hid the caret exactly when the user was typing.
- **Caret blink (INS only).** The caret's visibility is
  `spinner::cursor_blink_visible(elapsed)` — a pure sibling of `spinner_frame`
  in the one frame table, half a second visible and half a second hidden. It is
  threaded in as a phase (`PanelCtx::caret_blink_on`,
  `render_view(.., caret_blink_on, ..)`) rather than counted on a view, so two
  renders at one instant agree, a coalesced tick cannot desync, and nothing
  survives an attachment change. **The hidden phase drops the `REVERSED`
  modifier and nothing else**: the cell stays painted, because a caret that
  stopped reserving its cell would let the line trim back to its last character
  and re-extend, and at the end of a prompt the whole line would blink away.
  **NOR never blinks.** There the cursor is a selection anchor — `x`, `v` and
  `d` all act from it — so it stays solid; a blinking anchor turns "which line
  am I about to delete" into a coin flip. This is a reading of the existing
  100ms frame clock, not a second ticker: the armed pull (below) is what repaints
  it, and no new interval, thread or `tokio::time::interval` exists for it.
- **Reader-cursor placement on `Esc`.** Leaving Insert is the one moment the
  reader's cursor is *placed* rather than kept, and it happens in
  `InteractiveTerminalController::escape` so both surfaces get it from one call:
  **the last row that has content, or row 0 when nothing has.** The rejected
  alternative was a fixed "one row above the bottom", which trades one wrong
  place for another — a shell whose prompt sits on row 0 of a 24-row screen
  would have the cursor parked in blank space *below* the only line on screen.
  Anchoring on content puts it on the prompt line after a short command and on
  the last line of the block after a long one, which is where the reader was
  either way. `set_cursor` is used, not `move_to`, so placement is bookkeeping
  and does not extend a `v` selection; an armed selection keeps its anchor,
  because Esc from Insert is not a gesture against it. The `Hidden → Viewing`
  sweep stays a separate pass and never touches `nav`: a hidden view becoming
  visible is not a gesture the reader made.
- **Bounds**: 64 KiB scrollback window per view (matches the M002
  default read), ≤16 views (matches the per-client attachment cap),
  32 KiB per input write, sizes 1..=1000 (all mirror M001/M002
  constants). Rapid input coalesces; rapid resize is last-wins.

**Liveness is a bounded pull on the existing event-loop cadence.** Neither
surface may show a terminal it cannot read: `service_terminal_output_pull`
runs from the pump tick that already services the editor's semantic refresh —
one cadence for the TUI, never a second timer for the terminal. It skips
unless a *mounted* surface holds a view with a live attachment and no read is
outstanding for that attachment, and it issues the byte-identical
`InteractiveProcessResume` with the daemon's own default byte cap and the view's
current cursor. An idle shell costs one bounded request per tick and no bytes,
because the ring answers `Resumed` with an empty chunk for an unchanged cursor.
There is no push channel: the daemon's only interactive event,
`CoreEvent::InteractiveProcessExited`, is bytes-free by contract, and output
never enters the bus, a projection, the transcript, or session observation.

**"On the existing cadence" is a claim about the *arming*, and the pull being
reachable is the thing to check.** `service_terminal_output_pull` has exactly
one call site: the timed arm of the loop's `select!`. That arm parks on
`futures_util::future::pending()` whenever `next_wake` is `None`, and `None`
does not mean "sleep a while" — it means the arm never runs again until some
other event wakes the loop. `next_wake` is built from
`runtime::event_loop::animation_interval`, which answers `Some` only for a
streaming turn, a working turn, a live toast, or — since C003 — a mounted
terminal surface. The first three are all transient: a turn finishes, its toast
expires, and the frame goes completely idle. A terminal that was never listed
there was therefore read only while a toast happened to be alive, a keystroke
arrived, or a resize was debouncing, so a shell's output became visible when
the user pressed the *next* key. The bytes were already in the daemon's ring the
whole time; nothing was fetching them.

`animation_interval` is a pure function of `&App` rather than an inline
expression for exactly this reason: before it was extracted, the only way to
observe the arming decision was to run a real terminal, which is how a surface
could be declared live while the arm carrying it was dark. Two rules keep the
contributor honest:

- **Mount, never read state.** `terminal_pull_armed` must not consult
  `begin_output_read`, `output_read_in_flight`, a recorded refusal, or
  `TerminalLinkState`. Gating the arm on any of those latches the loop off — the
  arm goes dark, so nothing wakes it to issue the read that would clear the
  condition, and the surface is dead until a keystroke arrives. Those checks
  belong to the pull, where refusing one pass is harmless.
- **Mounted means on screen.** `mounted_terminal_surface` is box first, then
  panel; a background view that is attached, alive, and on no surface is not
  read, because nothing it produces would reach a screen. A test pins the
  negative so "adopted" cannot silently widen into "mounted".

The cadence is `TERMINAL_PULL_RENDER_INTERVAL` (100ms), keyed on visibility
rather than focus. Focus is precisely what changes when nobody is looking at
the panel, so keying on it is what made the docked panel stop.

Three consequences are load-bearing rules rather than details:

- **A surface with the keyboard is not a viewer.** `H`/`J`/`K`/`L` and
  Shift+arrows are the panel-docking gesture, and every other surface gates
  that gesture on "nothing is being typed" — the session dialog on its filter
  being empty, the help panel on Normal mode, the panel host on Normal mode.
  The terminal box and the docked panel were the two that did not, so in INS
  an ordinary shell letter was read as "move the panel": the character never
  reached the process and the column moved out from under the user. The gate
  has to consult `TerminalFocus`, not `InputMode`, because a terminal in INS
  still reports the app's `Normal` mode.
- **Keystrokes are ordered, one operation at a time.** `begin_input` claims a
  single slot per attachment and the cadence drains pending input into it.
  Flushing per keystroke spawned one concurrent daemon request per character,
  and those requests raced, so fast typing could arrive scrambled — silent,
  character-level loss with no error to point at. The slot has one more
  obligation because of that ordering: a refusal must be classified **before**
  `begin_input`, never after. Claiming the slot and then discovering there is no
  client drops the bytes *and* leaves `input_in_flight` set with nothing in
  flight to release it, so each later keystroke parks behind a flag nobody will
  ever clear — one visible refusal followed by permanent silence. The same
  applies to the drained resize: a refused resize goes back on the coalescing
  queue rather than being consumed by a refusal.
- **Resize to the size you already are is a client-side no-op.**
  `queue_resize` drops an unchanged size, and the cadence drains what remains.
  A PTY resize flushes the tty's pending input, so a per-frame resize storm is
  indistinguishable from the shell eating the user's half-typed word.

**The badge reports the mode the user is in, not the mode the composer is
in.** `[NOR]` / `[INS]` above the main input is a statement about *where the
keyboard is*, and `App::ui_state.input_mode` is not that: `focus_panel` forces
it to `Normal` whenever a panel takes focus and `blur_panel` restores the
parked mode. A terminal holding a live PTY in Insert therefore reported `[NOR]`
for as long as the user typed into it, and the terminal panel's own Insert hint
branch was unreachable dead code, because that same field is what it branched
on — one field, read twice, both wrong.

`App::composer_input_mode` resolves it once. "Holds the keyboard" has two
halves and neither can answer the other — a box is not a side panel, and a panel
is not a dialog — so the accessor reads exactly the two facts key routing
already reads:

| Holder | Seam | Answers |
|---|---|---|
| terminal **box** | `App::terminal_box_owns_keyboard` | active dialog is `Terminal` **and** that handle is focused in the controller |
| docked **panel** | `commands::panels::panel_claims_insert_keys` → `PanelHost::claims_insert_keys` | the host is focused **and** the panel's `claims_insert_keys` holds |

Either one wins; otherwise `ui_state.input_mode` is the truth. That is the same
shape as `composer_destination_title` and as the editor route's
`buffer_focused(input_mode)` badge, so this is a third instance of one rule
rather than a new mechanism. `terminal_box_owns_keyboard` is the extracted form
of the gate the docking gesture in `on_key` already used inline — naming it is
what let the badge reuse it instead of restating it.

The accessor takes `&mut self` only because `panel_claims_insert_keys` has to
build a `PanelCtx`, whose grants are `&mut`; **it writes nothing.** The frame
must never be able to move the keyboard by describing it — a badge that forced
`input_mode` to match what it displayed would make the state it reported into
the state it caused.

**The composer's caret is derived from the same two facts, and there is no
`focused` flag.** `App::composer_holds_keyboard` answers "does the composer
hold the keyboard", and `PromptWidget` has no focus flag to disagree with it:
the widget's old `focused` field was **dead in production** — `PromptWidget::blur()`'s
only caller in the tree was a test — so "show no cursor while another surface
has the keyboard" was unimplementable as written, and a flag wired to a stored
value would have reintroduced exactly the drift the mode resolution exists to
kill.

Ownership is a **function of app state**, derived in the same shape as
`composer_input_mode` and read from the same seams. Its order mirrors
`App::on_key`'s priority chain — the first surface that would consume a key is
the surface that owns the keyboard:

| Order | Holder | Seam | Answers |
|---|---|---|---|
| 1 | **mounted modal** | `App::focus_manager` | a modal owns the keyboard outright; `on_key` short-circuits to `handle_dialog_key` |
| 2 | **focused side panel** | `App::panel_owns_keyboard` | the same condition `on_key` uses to consult the panel before the composer |
| 3 | **the timeline overlay** | `App::ui_state.timeline_visible` | the jump-to-message picker claims the keys before the composer sees them |
| 4 | **the editor view** | `App::composer_holds_keyboard` (the editor-view arm) | a document open on the editor route is a **whole view**: the composer is not painted there, so no key is routed to it, whatever the buffer's mode. With no document the route is a shell message and the composer owns the keyboard |
| 5 | **otherwise** | — | the composer owns the keyboard |

`App::panel_owns_keyboard` is the extracted form of the `panel_active`
condition that used to be inline in `on_key`. Extracting it is what lets the
key chain and the caret rules read **one** derivation: a second copy of the
panel rule is where a drift would start. The terminal box needs no arm of its
own — it is a modal, so arm 1 already covers it. The overlays that claim only
*some* keys — the tasks list, the completion popup, the change review — are
deliberately absent: they let everything they do not claim fall through to the
composer, so the composer is still where the text goes.

The caret itself has exactly two shapes, and they are mutually exclusive by
construction:

| Mode | Caret | Source |
|---|---|---|
| **Insert** | blinking | the **terminal's own cursor**, positioned with `Frame::set_cursor_position` |
| **Normal** | solid block | painted by `PromptWidget` at the caret cell |

The blink is the terminal's, not the app's. The app runs **one** animation
cadence (the 100 ms working-strip spinner, one `ActivityPhase` enum), and a
second timer for a blinking caret is not allowed; ratatui hides the terminal
cursor whenever a frame did not position it, so "position nothing" is both the
correct and the sufficient way to show no terminal cursor. A terminal
configured not to blink therefore shows a steady Insert cursor — the
Insert/Normal distinction is enforced by **shape**, not by blink.

`PromptWidget::caret_cell` is the single computation of "where is the caret on
screen", used by both the painted block and the terminal-cursor positioning,
so the two cannot disagree about the caret's position. It returns `None` when
the caret is not on screen (its line scrolled off the top, or the area is too
small), and a `None` caret cell means "no terminal cursor", not a panic.

The rule the badge and the caret share, stated once: **when the composer holds
the keyboard, the badge says `[INS]` exactly when the terminal cursor is
positioned and `[NOR]` exactly when the block is painted; when the composer
does not hold the keyboard, neither caret is present at all.** The badge
reports the mode, and the caret reports the mode *and* the ownership, and both
read the same derivation.

**The composer owns a closed set of Normal-mode letters, and a claimed letter
never falls through.** `crates/codegg-tui/src/composer_claims.rs` is the single, enumerable
statement of what the composer owns. The app's global binding map
(`crates/codegg-tui/src/input.rs`) is consulted only for letters the composer does **not**
claim.

The rule that makes the table worth having is the **fallthrough rule**:

> A claimed letter is consumed by the composer even when the composer's verb
> is currently a no-op. It must not silently become an unrelated app action.

The interactive terminal panel makes the same precedence explicit: it claims
`d` even with an empty selection. The composer takes the same answer, and
takes it **before any verb exists**.

**Every verb is live now.** M004 (motion), M005 (selection and clipboard) and M006
(undo, redo and the insert transitions) have all landed their behaviour, so the
table has no reserved row left. A reserved claim is still consumed, so a claimed
letter cannot leak to an app-level action while its verb is pending — that is
why the table was established *before* the verbs: the leak is cheapest to
prevent then and most expensive to discover later. Now that the table is whole,
the runner's match on the verbs is **exhaustive**, so a verb added to
`ComposerVerb` without an arm in `run_composer_claim` does not compile. The
table and the runner cannot disagree, and the compiler is what says so.

**`i` was the first exception, and it is live.** `i` is the app's **only** route back
to Insert mode: the transition is not a binding at all, it is the `None` arm
of the key chain, reached when a key resolves to no action. Claiming `i` and
leaving the verb reserved would consume the key, do nothing, and strand the
user in Normal mode with no way to type. The verb is therefore live, and it
is the app's **existing** gesture moved into the table — Helix `i` is
"insert before the caret", the caret stays where it is, and the next character
is typed at it, which is exactly what the gesture did. The table is the one
place that says who owns the key; the `None` arm keeps the gesture for the
surfaces the composer does not own (a focused panel, the Workspace view's
chat pane). The editor route is not one of them: with a document open it is a
whole view, the composer is not painted, and the editor's own `i` enters
Insert without the claim table's help.

| Letter | Verb | Condition | Lands with |
|---|---|---|---|
| `a` | insert after the caret | always | **live** — M006 |
| `b` | word back | always | **live** — M004 |
| `d` | delete selection | always | **live** — M005 |
| `e` | word end | always | **live** — M004 |
| `i` | insert before the caret | always | **live** — the app's existing transition |
| `j` | line down | **composer content spans more than one row** | **live** — M004 |
| `k` | line up | **composer content spans more than one row** | **live** — M004 |
| `o` | open line below | always | **live** — M006 |
| `p` | paste | always | **live** — M005 |
| `u` | undo | always | **live** — M006 |
| `U` | redo | always (both encodings) | **live** — M006 |
| `v` | select characters | always | **live** — M005 |
| `w` | word forward | always | **live** — M004 |
| `x` | select line | always | **live** — M005 |

Four keys are **not** in the table, and each absence is deliberate. `space`
toggles the contextual space menu (ADR-0100) and is not a composer verb; the
composer's copy verb (`y copy selection`) is an entry inside that menu, and
`?` opens help. ADR-0100 superseded the 2026-10-19 space-chord amendment, so
the composer still claims neither `space` nor a bare `y`. `g` keeps
`GoToTop`; if a later milestone claims it, that milestone owns the
re-spelling. `h` and `l` are not re-spelled: the existing actions already
move the composer caret, which is exactly Helix `h` and `l`.

That last exclusion rests on a **premise about the binding maps**, and a
premise is only as good as the check on it. `h` and `l` were bound in the
vim map and in no other, and `vim_mode` defaults to false — so in the
default configuration the composer painted a caret that no letter could
move. Both maps now bind them, and rule **G9** of
`scripts/check_tui_composer_key_authority.py` fails if the two maps ever
disagree about a caret motion: a caret motion is a Helix-parity capability,
not a keymap flavour.

`j` and `k` are the table's one **conditional** pair, and the condition is
written on the entry rather than inferred. The condition is
`ClaimCondition::ContentSpansMultipleRows`: the composer claims them while its
**content spans more than one row**. On a composer whose content is a single
row, they fall through to transcript scroll unchanged, which is why their
app-level binding survives — and they come back on their own as soon as the
content grows to more than one row. A condition that is not written down is how
a leak reappears: a claim that quietly stops applying looks exactly like a
claim that was never made.

The measure is **rows, not lines**, and it is measured once. The layout pass
caches it on the widget as `ComposerFit::Unknown` or
`ComposerFit::Measured { row_count, visible_rows }`, and the claim gate reads
that cached value, so the gate and the layout cannot disagree. Before the
composer has been laid out the fit is `Unknown`, the condition does not hold,
and the keys fall through rather than being swallowed in a state the user
cannot see. **The exact-fit case is load-bearing**: a composer whose text wraps
to exactly the box's height *fits* — three rows in a three-row box — and it is
still **multiline**, so `j`/`k` are the composer's and move the caret one
**visual row**, which is the row the caret's byte is drawn on, not a
newline-separated line of the buffer. The condition is the rendered row count,
not the box's fit: a composer holding three rows that fit keeps the vertical
keys, and a single logical line that wraps onto four rows loses nothing.

The claim step is consulted **before** the global binding map, in the
composer branch of the key chain, so it inherits the chain's priority: a
mounted modal, a focused side panel, the Workspace view and the editor route
are all consulted first. With a dialog open, a claimed letter reaches the
dialog. The Workspace view is excluded for the same reason it owns its own
Normal-mode keys: its dashboard filter is a different surface with a
different composer, and a claimed letter there would stop the filter
accepting it. The gate is the **resolved** mode and the derived ownership
(`composer_holds_keyboard`, `composer_input_mode`) — never the raw
`UiState::input_mode` field.

A claimed **capital** letter answers to both encodings. Terminals disagree
about whether a shifted key carries the `SHIFT` modifier, and the app already
binds some capitals twice for that reason (`insert_panel_direction_bindings`).
`U` follows the same convention, or the redo verb would work on one terminal
and silently do nothing on another. A lowercase claim is the bare key only:
the shifted spelling of a lowercase letter is a *different* character, and it
is not the composer's.

**The composer claims four app-level letters.** `x`, `d`, `i` and `a` are
consumed by the composer when claimed. The app-level actions with an existing
chord spelling are:

| Action | Claimed spelling | App-level chord |
|---|---|---|
| stop / resume the turn | `x` | `Ctrl+Alt+X` |
| focus prompt | `i` (vim map) | `Ctrl+Alt+E` |
| focus sidebar | `a` (vim map) | `Ctrl+Alt+S` |

The default `Ctrl+Alt+D` spelling for `OpenDiff` is gone. `OpenDiff` remains
in the serialized action vocabulary, but its app-level dispatch arm is inert;
this section does not imply a replacement chord.

The `a` claim removed a redundant binding rather than moving an action.
`FocusSidebar` already answered to `Ctrl+Alt+S` in **both** maps, so the vim
map's bare `a` was a second spelling of an action that already had one; the
bare spelling was the composer's to take, and nothing was lost with it. ADR-0042
part 4's conflict table does not mention `a` — a gap in an accepted ADR, which
is recorded in the roadmap's D6 row rather than papered over by editing the
ADR.

`Ctrl+Alt+<letter>` is the app's legacy-safe chord family: the terminal
delivers `ESC` + the control byte, which crossterm reports as the letter with
CONTROL|ALT, the same shape as the six chords that already exist. `Ctrl+Alt+I`
is **not** a usable spelling — the terminal delivers it as `ESC` + `0x09`,
which crossterm reports as `Tab` with ALT, so the verb would be unreachable on
every terminal; `Ctrl+Alt+E` is the deliverable alternative. Each chord is in
**both** maps, so the capability does not depend on which map is active, and
each chord's `(modifiers, key)` pair is not one the table claims, so the
composer cannot take it back.

**The default map's bare `/` stays.** The composer does not claim `/`, so that
spelling has no conflict with the claim table — ADR-0042's conflict table names
the *vim* map's `i` as the focus-prompt conflict, and the re-spelling exists
because the composer claims that letter. The plan's invariant is explicit: *a
letter the composer does not claim must resolve to the same app action it
resolves to today*, so `/` must keep resolving to `FocusPrompt`. It is also
load-bearing beyond the action: `/` is the gesture that **enters command
mode**, and command mode is what makes the rest of a typed slash command land
as text. Removing it took away "type `/panels` from Normal mode and press
Enter" — the only way back into the panel manager from a focused panel, which
owns every key by contract (`crates/codegg-tui/tests/tui_render/tui_side_panels.inc`).

Two consequences of the move are recorded rather than hidden. `ToggleAgentRun`
left `is_normal_only`, because its only spelling is now a chord, and a chord
cannot be composed as text; the entry used to exist for the bare `x`. And the
guard's rule for a re-spelled action is "not a **claimed** key" rather than "not
a bare character": the four old letters — `x`, `d`, `i` and `a` — are all
claimed, so the claim rule already forbids their bare spellings, while a bare
spelling of a letter the composer does not claim is exactly what the invariant
above requires to keep working.

`scripts/check_tui_composer_key_authority.py` polices the table. It reads the
claim table and the two binding maps, and fails when a letter is claimed
twice, when a claimed letter can still reach an app-level action, when a
re-spelled chord is missing from a map, when a re-spelled action has no chord
to reach it by or still answers to a claimed key, when a capital claim misses
an encoding, when a claimed key bound under `SHIFT` has no `is_normal_only`
entry, and when an action it has **retired** is bound again or its dead chord is
still taught by the help. The same rules now cover the actions that were **born** as a chord: the
expand-all gesture has no bare spelling at all, so its chord is its only route
to the user, and it answers to the same three rules — bound in both maps,
reachable by a chord that is not a claimed key (`o` is the composer's), and
documented under that chord. `OpenDiff` is the one **retired** action: the chord
it was re-spelled onto, `Ctrl+Alt+D`, reached an inert dispatch arm, so
`RETIRED_ACTIONS` requires the opposite of every chord rule — no binding in
either map, and no help row naming the dead chord. An action is in exactly one
of the two dicts, so a name cannot be both reachable and retired. It carries a
`--self-test`
that injects each
violation class, and it is wired into `scripts/verify.sh quick` and CI.

The composer, the editor and the terminal panel now have three separate key
tables. They **share** selection semantics and geometry — `helix_selection.rs`
is one module — but they do **not** share key ownership. Each surface owns
its own keys, and each has its own guard: the editor's
`check_tui_editor_key_authority.py` and the composer's
`check_tui_composer_key_authority.py` are siblings, not one guard.

#### The composer has a text model, and the word geometry is shared

`crates/codegg-tui/src/composer_text.rs` owns the composer's buffer: the text, the caret, the
selection state, and a bounded undo history. `PromptWidget` renders it and
keeps its public API, so the 183 call sites across the app that use the
widget's accessors did not move. The model exists because the Helix verbs need
three things the widget did not have: a **point type** that satisfies the
shared selection contract, a **selection state** held by the shared state
machine rather than by a second implementation of the growth rule, and a
**history** to undo.

The caret is the shared machine's cursor, not a copy of it. A surface that kept
its own cursor next to the machine's would have two answers to "where is the
caret", and the selection's growth rule would be applied to one of them.

`ComposerPoint` is a byte offset paired with its line — the same shape as the
editor's `EditorPoint`, and for the same reason: the shared selection contract
separates the line from the point so whole-line selection can answer "which
lines does this span" without knowing how wide a line is. The composer is a
**peer** of the editor, not a subordinate of it, so it does not borrow the
editor's type.

**Word geometry is computed once, by a rule both surfaces use.**
`crates/codegg-tui/src/text_geometry.rs` owns a `TextSource` trait and the motions over it:
`word_forward`, `word_backward`, `word_end`, `move_vertical`, and the
boundary helpers. The editor adapts its `DocumentSnapshot`; the composer
adapts its own `String`. The two are the same text with the same words
because they are the same rule, and the module's own test asserts they agree
byte for byte over every offset of the same text — including non-ASCII text,
where the two adapters used to disagree.

The word **policy** is one function, `classify_byte`, and it is **three-way**:
word content, punctuation, and whitespace. That split is Helix's, and upstream's
own test is named for the rule: *"the alphanumeric `.!,` and `.?=` punctuation
are considered 'words' for the purposes of word motion"*. A two-way predicate
cannot express it — it has nowhere to put punctuation, so punctuation reads as a
separator, and `e` steps over a whole `.b.` region and then stalls on the letter
it landed on.

Word content is ASCII alphanumerics, `_`, and every byte `>= 0x80`. The last
part is what lets a scan classify a multi-byte character without decoding it —
but the scan must read that character's **first** byte, not one byte at
`offset`: a one-byte read needs a character boundary at *both* ends, so it is
`Err` for the first byte of a multi-byte character as much as for its interior.
The editor's private copy of that rule is deleted, so there is one.

A **run** is a maximal sequence of one class, and the run primitives —
`word_run_at`, `next_word_run`, `prev_word_run`, `word_end_run`, `word_bounds`
— are what the motions resolve against. `e` lands on a word's **last
character** and always advances: a caret already on a word's last byte moves on
to the next word rather than standing still, which is the defect that made a
held `e` freeze. `b` lands on a word's **first character**. The editor selects
the landed word, with the selection's head on the caret and its anchor on the
word's other end — so `b` produces a backwards selection and the highlighted
span is the word either way.

`move_vertical` takes the column a vertical run should aim for as an
`Option<usize>`, because that is what makes `j` onto a short line and back up
return to the original column instead of the short line's. The editor passes
the sticky column its presentation is holding; the composer passes `None`,
because it has no such state. The line-motion *rule* is shared either way.

The interactive terminal panel has a **different** rule on purpose: it selects
a whitespace-delimited *token* out of a build log, which is not the same thing
as a word. That rule lives in the same module as `is_whitespace_token_char`,
beside the word policy, so the tree has one module that owns word
classification and the two rules are visibly different rather than accidentally
divergent. The panel's geometry is in viewport columns and lands *on* the last
character of a token, so migrating it to the shared geometry would change what
it selects — a decision that is not this milestone's to make.

**The undo history is bounded in depth and in bytes.** A depth bound alone
still lets one enormous paste sit in the history; a byte bound alone still lets
a thousand one-character edits sit in it. Eviction removes the oldest entry,
which is only safe because a new edit clears the redo stack first — so an
eviction can never strand a redo entry whose undo counterpart was thrown away.
Replacing the composer's text or submitting it clears the history outright, so
an undo cannot resurrect text the user has already sent.

**The eviction never drops the last remaining entry.** The byte bound exists to
cap how much history the composer holds, not to decide which edits are worth
keeping. Evicting the *newest* edit because it is large would remove the very
edit the user is most likely to want to undo: a large paste was unundoable the
moment it was made, because the eviction removed it and left the history empty.
So the bound is enforced by dropping **older** entries, and an edit that is on
its own over the bound stays. The history is then over its bound by exactly that
one edit, which is the price of "the last thing I did is always undoable".

**The undo scope is the composer's own text (roadmap D4).** The composer has
exactly one buffer, so the scope is not a choice about *which* state to keep —
it is what the buffer's history already is. Two paths replace the whole buffer
rather than editing it: a submit (`prompt.clear()`) and a staged projection
(`prompt.set_text(include_text)`). Both **drop the history**, so an undo can
never bring back text the user has already sent, and neither is itself
undoable. A *pending* slash command is ordinary buffer text and is undoable
while it is pending; what is not undoable is the replacement of the buffer
around it.

**An edit that changes the buffer's length drops the held selection.** The
selection's points are byte offsets into the text that the edit replaces, so
carrying them across would make the selection cover different characters — or
reach past the end of the buffer. The rule lives in `replace_range`, the one
place every edit passes through, rather than in each caller's judgement.
`undo` and `redo` change the length too, so they drop the selection the same
way. This is the discipline `delete_selection` already followed.

**The composer's undo, redo and insert transitions are M006's verbs.** `u` and
`U` are the undo and redo, and they **report in both branches** — "Nothing to
undo" against "Undid the last edit" — mirroring the paste verb's rule, so a
verb's silence is never ambiguous and a no-op cannot be mistaken for a success.

`a` and `o` are the two insert transitions, and they differ in one way that
matters. `a` is a **movement**: the caret moves one character forward, clamped
to the end of its own line, and the buffer's text does not change — so there is
nothing to undo. The move goes through `move_caret`, the deliberate-movement
path, because that is the path that extends a held character selection; a
re-anchored caret would throw the selection away. `o` is an **edit**: it opens
an empty line below the caret's line, the buffer gains a line, and `u` takes it
back. The caret placement for both lives in the **model**
(`ComposerText::insert_after`, `ComposerText::open_line_below`), not in the app,
so the rule is one rule rather than two implementations of it.

**The shared selection rules are checked against every surface that uses them.**
`helix_selection.rs`'s test module holds the rules once, generic over a point
type, and runs them against the terminal's viewport cell **and** the
composer's point. A surface that claims to use the shared machine has to
satisfy the same rules, and the cheapest way to prove that is to run the same
rules against it rather than to write a second set of tests that says the same
thing in different words.

**The composer's contextual space menu is derived from the claim table.**
`composer_verb_entries` (`crates/codegg-tui/src/composer_claims.rs`) is a
read-only view over `COMPOSER_CLAIMS`: the live claims, each with its key, its
full label for help, its concise `menu_label`, and the condition it carries.
Three surfaces read it, and none of them keeps a copy:

- The **composer space menu** (`App::composer_space_entries`,
  `crates/codegg-tui/src/app/space_menu_dispatch.rs`) shows each live verb's
  concise `menu_label` with availability from `ClaimCondition::holds(fit)`,
  plus `y copy selection` (available only while a selection exists), `? help`,
  and the turn stop/start entry while a turn is active or stopped. The menu is
  an overlay, so an entry never changes the frame's height.
- The **help**'s composer section (`composer_help_entries`,
  `crates/codegg-tui/src/input.rs`) is one row per live claim, with the verb's
  full label as the action and the claim's condition as the row's condition.
- The **guard** (below) reads the same table and the same labels.

The composer has **no hint row**: `composer_hint_row`,
`composer_hint_text_bounded`, `render_composer_hints` and
`FrameClaims::hint_rows` were removed with ADR-0100, so no row is reserved or
painted above the composer in any mode or route. Safety and turn facts moved
to always-visible footer notices (`App::status_notices`,
`components/status_segments.rs::StatusNotice`) and the composer menu's turn
entries; the todo/pending strip remains.

**The composer's verbs are documentation, and the copy verb lives in the
menu.** The composer's own rows appear in help: a user who opens `/help` or
`?` is exactly the user who needs to know what `w` does. The copy verb
(`y copy selection`) is performed by the composer's contextual space menu
entry, available only while a selection exists; the help box is read-only and
never copies. `HelpRoute` has the single `Command` variant after ADR-0100
retired the chord route, and `help_entries_for_mode_and_route` /
`build_help_lines` list the same route-independent rows for every open
request.

**Two guard rules police the help.** They are separate rules because they read
different tables and catch different classes, and one rule doing both would be
a rule nobody could read:

- **G10 — the help against the claim table.** The help's composer section is
  derived, so its rows are not in the source and the guard cannot read them
  there. What it reads is the app's *own* rows, which are exactly the rows
  that could contradict the table. G10 requires the composer section to be
  derived at all, every live verb to have a label, **no** app row to advertise
  a claimed key for a different action, and **no** app row to advertise a
  reserved claim. The one documented exception is a *conditional* claim's
  fall-through row — the `j`/`k` row, which says what the pair does on a
  single-line composer buffer — and it earns the exception by carrying its
  condition. The rules are scoped to the **Normal-mode** section, because that
  is the surface the composer's claims live on; the Dialog and Command
  sections describe other surfaces, where the same letters mean something else.
- **G11 — the app's re-spelled verbs.** Every action in `RESPELLED_ACTIONS` must
  be documented under a **modifier chord**, and must **not** be documented
  under its old bare letter. The chord spelling is derived from the binding
  maps, so the guard and the help agree on what the chord is called.
- **G12 — the retired actions.** The inverse of G4, G5 and G11 on purpose:
  those exist so a capability cannot be lost, and this one exists so a dead
  capability cannot be taught. Every action in `RETIRED_ACTIONS` must be bound
  in **neither** map, and **no** help row may name its dead chord in its key
  or its action text. The chord is written in that dict rather than read from
  the maps, because a retired action has no binding left to read.

**The three surfaces' known differences.** The sweep that closed the workstream
found one divergence and three differences that are deliberate. They are
recorded here so a reader does not have to re-derive them:

| Dimension | Composer | Editor | Terminal panel | Verdict |
|---|---|---|---|---|
| Character selection includes the head character | `ComposerText::selection_range` | the editor's | the shared machine | **agree** — one machine, generic over the point type |
| Line selection spans whole lines, one line per press | `ComposerText::select_line` | the editor's | `toggle_line_selection` | **agree** — one machine |
| A deliberate movement extends a character selection and disarms line growth | `move_caret` → `move_to` | the editor's | `view.nav.move_to` | **agree** — one machine |
| Word boundary rule | `text_geometry::word_forward` / `word_backward` / `word_end` | the same, via `crates/codegg-tui/src/editor.rs` | **its own**: `next_word_end` / `previous_word_start` over the current row | **diverge, deliberately** — the terminal's `e`/`b` are a *row-scoped reader's* motion over a PTY's screen, not a buffer motion |
| Vertical motion keeps the column the target line allows | `text_geometry::move_vertical` | the same | the terminal's `move_cursor` scrolls at the edges | **diverge by design** — the terminal is a viewport |
| Paste | M005 | the editor's own roadmap | none | **known difference** (roadmap D5) |
| Undo / redo | M006 | the editor's own | none | **known difference** — the terminal's scrollback is read-only |

The word-geometry divergence is **recorded, not fixed**. The terminal panel's
`e` and `b` move over the row a reader is looking at; the composer's and the
editor's move over a buffer. Changing the terminal's behaviour is a decision,
not an implementation detail, and the milestone's non-goals forbid it without
one.

**The composer's motions move the caret through the shared machine, not around
it.** M004 made `w`, `b`, `e`, `j` and `k` live. Two properties of that
implementation are load-bearing.

The **targets** come from `text_geometry`, not from a second opinion: the
word motions call `word_forward` / `word_backward` / `word_end` and the
vertical motion calls `move_vertical`, so the composer and the editor land on
the same offset for the same text. The composer's test walks every offset of
a text and asserts equality with the shared functions, which is the same
agreement the model already asserts for words.

The **movement** goes through `move_caret` and not `set_caret`. The
difference is invisible until a selection exists, and then it is the whole
story: `move_caret` moves the machine's cursor, so in character mode the
selection's head follows it and the selection **grows** with the motion. A
motion that set the caret directly would re-anchor the selection on every
press, and "select some text, then walk the caret over it" would be
impossible — which is the interaction the selection verbs are for.

`j` and `k` keep the table's one **conditional**: they are claimed only while
the composer content spans more than one row, and on a composer whose content
is a single row they fall through to transcript scroll unchanged. The condition
is evaluated at the claim gate, before the binding map, so a single-row
composer scrolls exactly as it did before M004.

**The composer's selection is one range, and the copy verb is a space-menu
entry.** M005 made `v`, `x`, `d` and `p` live; ADR-0100 moved copying out of
the old help chord box into the composer's contextual space menu.

There is **one** selection range, and it has three consumers: the delete verb
removes it, the copy verb copies it, and the renderer paints it.
`ComposerText::selection_range` is the editor's `selection_range`, term for
term — a character selection is inclusive of the head character, a line
selection spans whole lines including their terminators, and both endpoints
are clamped into the buffer and onto character boundaries. A selection that
each consumer computed for itself would be three answers to one question, and
"copy" and "delete" would stop meaning the same thing.

The **copy verb** is `y` in the composer's contextual space menu
(`SpaceMenuEntry::new("y", "copy selection")`). The entry is available only
when `ComposerText::selected_text()` is `Some`; choosing it closes the menu
and emits `TuiMsg::CopyComposerSelection` from
`App::handle_composer_space_menu_key`, which the app handles through the
existing composer clipboard path. Bare `y` stays unclaimed in the composer's
Normal map, and the help box never copies.

`OpenHelpDialog` opens `Dialog::Help(HelpRoute::Command)`. The box displays
the help content; it performs no composer action. `?` in Normal mode opens it
and closes any open space menu first.

The clipboard is the **system** clipboard, and the report names the **size**
of what was copied rather than its text: toasts are retained for `/logs`, and
a preview of the composer's contents in a retained log is a copy of the
user's text in a place they did not ask for it to be. The paste verb reports
either way — a silent no-op would teach the user that the key is dead.

**The VT screen retains a bounded history, and the viewport is a controller
concern.** `TerminalScreen::new` passes `TERMINAL_SCROLLBACK_LINES` (5,000) to
`vt100::Parser::new`. A zero-length history is not a tuning choice: it destroys
every row the moment it scrolls off the top, which makes scrolling, selection,
and copying output impossible — the reader can only ever address the current
screen, which is precisely the text that is about to scroll away. Bounded rather
than unbounded because a terminal view is long-lived and daemon-backed.

`viewport_offset` (0 = following the tail) and the Helix cursor live on
`InteractiveTerminalView`, not on either surface, because box and panel share one
controller. Selection is an anchor/head pair in **viewport** coordinates rather
than absolute buffer coordinates: scrolling shifts the viewport by `delta`, so
stored points shift by the same `delta` through `SelectionState::translate`,
which keeps a selection on the same text while the bounded history evicts rows
underneath it. `sync_viewport` runs at the head of every read and clamps the
offset first — `Grid::visible_rows` computes `scrollback.len() - offset`
unguarded, so a stale offset is a panic rather than a clamp, and
`clear_scrollback` is exactly how one arises (it rebuilds the emulator, so it
also resets the cursor, offset, selection, and scrub overlay; a held selection
would otherwise silently re-point at whatever lands on those cells).

**The Helix selection rules live in one coordinate-agnostic module.**
`crates/codegg-tui/src/helix_selection.rs` owns `SelectionState<P>` and nothing else: it does
not know what a point *is*. The terminal instantiates `P = (u16, u16)` viewport
cells; the editor would instantiate it with byte offsets, which is why the two
surfaces can share the rules without sharing coordinates. Four consequences are
load-bearing, and all four are rules rather than drawing details:

- **The state is a *set* with a distinguished primary.** Helix selection is
  several cursors, and a verb acts on all of them; `SelectionState` therefore
  holds `Vec<Selection<P>>` plus a `primary` index rather than
  `Option<Selection<P>>`. Roughly fifteen verbs (`C`, `;`, `S`, `%`, the regex
  surface) are not merely unbound without a set — they are *undefined*.
- **The single-selection API was kept, primary-scoped, rather than replaced.**
  `selection()`, `is_selected()`, `span()`, and `line_range()` still have their
  exact signatures and now answer for the primary. This is the load-bearing
  choice: it is what lets the terminal panel and the editor keep running one
  implementation of `v`/`x`/motion instead of forking one per surface, and it
  is why `SelectionState` lost `Copy` (a `Vec` is heap-allocated) without
  costing any caller. A caller that wants the whole set must say so with
  `selections()`.
- **Members are ordered by `bounds()`, and the primary travels with its
  member.** `normalize_set` is the single place that sorts and re-clamps the
  primary index, shared by the live rules and by a surface restoring a set from
  storage or from an undo entry. Sorting by bounds rather than by insertion is
  what makes "members are in document order" true, and carrying the primary
  rather than pinning its index is what stops a sort from silently redefining
  which member is primary.
- **`v` is a mode, `x` is an action.** Character selection stores a head that
  follows the cursor, so a bare movement extends it. Line selection pins its
  head at arm time, so a bare movement only relocates the cursor and disarms
  growth. That is what lets "press `x` again for the next line" and "press `x`
  on the line I moved to" be the same key — the `growing` flag distinguishes
  them, and comparing the cursor to the anchor cannot, because after one growth
  the cursor is legitimately no longer on the anchor.
- **The head is stored, not read from the cursor.** Storing it is what lets
  line mode refuse to follow the cursor at all.
- **Re-pinning after a scroll is a separate verb.** `translate` moves the anchor
  and head with the content, then `repin_cursor` puts the cursor back on the
  edge it walked off — following the head only in character mode, or walking
  past the top edge would quietly select rows the reader never crossed.

**Set-wide verbs in the editor, and why they are one transaction.**
`selection_ranges()` resolves every member to a byte range and then *merges*
them. Merging is a correctness requirement rather than a tidy-up:
`codegg_document`'s transaction validator rejects overlapping edits outright
(`OverlappingEdits`), and `invert` only produces an exact inverse for edits
that ascend and never overlap — so two cursors on the same word must collapse
to one range before submission or the controller refuses the whole edit.
`delete_ranges` returns a `RangeSetEdit` rather than `Option<EditorEdit>` so
that "nothing to do" and "too many selections for one transaction" stay
distinguishable: the second must be a visible refusal, because a *truncated*
multi-cursor delete is exactly the state neither `u` nor redo can describe.
The cap is `MAX_DOCUMENT_EDITS` (256) and it refuses rather than truncates.

**An accepted edit consumes the selection set; undo restores it.** This is one
rule, in the `submit_edit` funnel, rather than the previous rule where only
`r`/`R`/`~`/`` ` ``/`p`/`P` cleared the selection and every other verb left a
stale highlight over text that had moved. `EditorUndoEntry` carries
`selections_before` beside `cursor_before` for the same reason it carries the
cursor. For the same reason `apply_helix_verb` does **not** clear the selection
when it reports a delete or yank effect: the geometry layer reports, the App
layer consumes, and that is what lets the undo entry record the members the
reader actually had.

**Read-only refusal is narrow on purpose.** `apply_helix` gates `v` and `x` —
the verbs that *ask* for growth — and reports the refusal with the existing
`EditorNotice`. It deliberately does **not** gate `Moved`: extending a character
selection is a side effect of navigation, and refusing it would take movement
away from a reader looking at a file they cannot edit. Before this, `v` and `x`
armed and grew selections on a read-only buffer in silence.

**Terminal-panel parity is preserved by construction, not by exemption.** The
panel holds `SelectionState<TerminalPoint>` and never more than one member, so
`move_to` over a one-member set is identical to `move_to` over an `Option`, and
its ~25 call sites keep compiling and keep meaning what they meant. The
evidence is that the panel's selection tests pass unmodified.

**Selection and navigation are claimed by the panel before the global map.**
`classify_nav_key` answers `j/k/h/l` and arrows, `Ctrl+u`/`Ctrl+d`, `e`/`b`,
`v`, `x`, `d`, `space+y`, `C`, and `D`. `d` and `C` are deliberately in that table
rather than left to the global bindings: the focused panel owns its delete and
clear actions while it is active. `d` is the **delete operator** and `C` took
over the clear it used to be, because a
key that means "clear the whole view" and a key that means "remove what I
selected" cannot be the same key. A bare `d` with nothing selected is a no-op
that is still *consumed*, for exactly the precedence reason above. `C` is bound
with and without `SHIFT` because terminals disagree on the encoding, and `D`
follows the same four-spelling rule for the same reason. Paging
matches the global orientation — `Ctrl+u` toward older output, `Ctrl+d` toward
newer. `space+y` is state, not a chord: legacy xterm encoding delivers `Space`
and `y` as separate events, so `prefix_pending` remembers the first key and any
second key other than `y` disarms it and is then handled normally.

#### The composer's box: wrapped rows, a visual-row scroll, a pinned mode row

The composer paints **wrapped rows**, the scroll is a **visual-row** offset,
and the caret's drawn cell is the cell of the caret's **byte**.
`crates/codegg-tui/src/composer_geometry.rs` is the geometry module:
`VisualLayout::new(source, rows)`, `row_count()`, `row_cells(row)`,
`row_width(row)`, `row_source_start(row)`, `cell_of_byte(byte)`,
`byte_at(row, column)` and `caret_position(byte)`. The cells and the rendered
bytes are the same set seen from two sides — every cell holds exactly one
rendered character and every rendered character is on exactly one cell — so
"where is the caret" has one answer whether it is asked in bytes or in
columns.

**A byte the wrap dropped has no cell, and the caret's column counts the
source.** The wrap drops the whitespace a row break swallowed and the
whitespace the buffer ends with, and a dropped run is **one column** — the same
width a drawn run has. So the gap a row break leaves is read off its ends: the
gap's first byte is the previous row's own end, a byte inside the gap belongs
to the next row, whose text continues there, and a byte past the last row's
end is one column past that row's drawn text. The **cells** are untouched by
this: it changes where the *caret* is, not what is drawn.

**The height formula** is `1 (mode row) + min(wrapped_rows, 10 - 1 -
marker_rows) + marker_rows`, clamped to the **40 % budget**
(`area.height * 40 / 100`, floor 3) with a minimum of 3 rows. Two bounds, and
they are not the same bound:

- The **10-row cap is a cap on the box's total rows** — the mode row, the text
  rows and the marker rows together. It is **not** a limit on how much may be
  typed: text past the cap stays in the buffer and is reachable by scrolling.
- The **40 % budget wins** over the cap: on a 15-row screen the budget is 6
  rows and the box takes 6.

The height is computed against the **pane's** width, not the prompt chunk's.
The chunk does not exist yet when the height is computed, and the session
layout splits the pane vertically, so the chunk's width *is* the pane's width;
using the not-yet-existing chunk's width would be circular.

The **mode row is fixed at the top** of the box and the **marker rows are
pinned at the bottom**; the text window scrolls between them. This is a
behaviour change: the mode row used to be the paragraph's first line and the
markers its last lines, and the scroll offset was applied to the whole
paragraph — so both scrolled away with the text.

The **horizontal scroll** survives, but it is non-zero only when a row is
wider than the box — a single character wider than the whole row. With
wrapping it is zero in every ordinary case.

**`Ctrl+u` and `Ctrl+d` page the composer when the composer content spans more
than one row, and the transcript when it does not**, in the same branch shape
the workspace dashboard already uses. The page size is the transcript's own
rule: the visible height minus two, with a floor of one. The page is **not
mode-gated** — the same branch handles both modes. The page moves the caret
with the window, so a page inside a composer whose content fits still moves
the caret.

#### The selection-manipulation verbs (M008)

Eighteen verbs resolve over a **set**. They split into three groups, and the
split is what keeps them from growing into one large switch:

| Group | Verbs | Lives in |
|---|---|---|
| Set algebra | `;`, `Alt-;`, `Alt-:`, `,`, `Alt-,`, `(`/`)` | `helix_selection` |
| Ad-hoc construction | `C`, `Alt-C`, `%` | `editor.rs`, needs line geometry |
| Content mutation | `&`, `Alt-(`/`Alt-)`, `S`, `K`, `Alt-K` | `editor.rs`, needs bytes |

**The split is by what a verb needs to know, not by convenience.** Set algebra
is pure: it reads points and answers `bool`. That is why those eight methods
live in `helix_selection` and work unchanged on the terminal panel's
`(row, col)` points. Everything that needs to resolve "which byte is the next
line", "how wide is this on screen" or "does this text match" is geometry or
content, and stays on the surface — which is the same reason the module has no
opinion about coordinates.

`merge_consecutive` is the interesting case: it is a *set rule* (group adjacent
members, keep the rest) that needs a *geometry* answer (are these two
adjacent?). It takes an `adjacent` closure and stays pure. `merge_all` needs no
such help because every member of the set is adjacent to the span by
definition.

**Every set verb reports whether it changed anything**, and the answer is
load-bearing. A verb that changed nothing returns `false` / `NothingToDo` and
the App layer shows it once; it never submits an edit. That is the M004
`case_range` rule applied to the set, and it is why `,` on one selection, `;`
on nothing, and `Alt-:` on an already-forward set are all *reported* rather
than rewritten. `EditorNotice::Note` exists for this: these are answers, not
errors, and rendering them in error wording would tell a reader their buffer is
broken when it is fine.

**Rotate-focus and rotate-contents are the easiest pair in the keymap to
confuse, so they are separate types rather than one verb with a flag.**
`RotateSelections { member_delta }` moves `primary` and the cursor, changes no
text, and pushes no undo entry. `RotateSelectionContents { member_delta }`
rewrites each member's bytes — one transaction of `n` *replace* edits over the
original coordinates, so no intermediate text is observable — and goes through
`submit_edit` like every other edit.

**`merge_all` bridges gaps on purpose.** The plan's wording ("merge every
member into the primary's range") admits a second reading that would fold the
others into the primary's own range and silently discard them. Merging the
*span* is both Helix's behaviour and the only reading that does not lose text.
`merge_all` also takes the coarser mode if **any** member was a line selection,
because a merged character selection would leave the rows a line member covered
unrepresented.

**`&` aligns in display columns, and says so when it cannot.** Width is measured
through `bounded_display_width`, so a member wider than the 32 KiB per-line
budget costs the budget rather than the line — and the truncation is disclosed
through `RangeSetEdit::Edit(_, Option<String>)` rather than papered over, because
a member padded to a width measured over a prefix of it is genuinely
misaligned. Padding is appended after each member, which equalises widths and
lines up what follows; it is a display-column decision and `EditorPoint` ordering
is by byte, so tabs and CJK align on screen, not in the source.

**Bounded work is a per-verb budget, not a global one.** `regex` gets a
compile-time `size_limit` (`MAX_REGEX_PROGRAM_BYTES`) because a pathological
pattern is the documented way to turn one keystroke into a hang, and refusing it
at compile time is the only point where it can be refused. Each member's match
window is capped at the line budget, the whole set at `MAX_SET_VERB_READ_BYTES`,
and rotating contents refuses above that rather than allocating the document.

**The regex verbs reuse the `:` command line rather than building a prompt.**
`S`, `K` and `Alt-K` open `open_command_line("split-regex ")`. A prompt would
have needed a new input mode, a new pending field, and a new disarm contract on
buffer switch, reload and focus change; the `:` line already has all three. The
consequence that matters is that **M008 added no `TuiDocumentPresentation` field
whose name contains `prefix`**, so `scripts/check_tui_editor_prefix_state.py`
still sees exactly the one field it saw before — M002's central claim is
untouched rather than weakened.

**`HelixVerb` is no longer `Copy`.** Three variants carry a `String` pattern, and
a verb that owns text is not a unit value. Every call site constructed one and
passed it straight through, so the boundary moved rather than being papered
over with a `Copy` impl that only held for the other fifteen variants.

**Terminal-panel parity: recorded exemption on `C`.** M007 preserved parity by
construction because it added no chords. M008 adds eighteen, and the panel has
its own Normal-mode table (`classify_nav_key`, consulted *before* Normal-mode
actions), so this is the first milestone in the roadmap where parity can break
at all. Checked against that table, **exactly one** of the eighteen chords
diverges:

- **`C` — recorded, not fixed.** In the panel `C` is `TerminalNavAction::Clear`
  (clear scrollback and screen); in the editor it adds a cursor on the next
  line. They are different objects, and the panel has no document to put a
  cursor in, so the divergence is a consequence of the surfaces having
  different subjects rather than a choice either surface could make. The panel
  also claims lowercase `c` (all four spellings), which the editor leaves to the
  composer.
- **The other seventeen are unclaimed by the panel and behave safely.**
  `apply_nav` returns `NavOutcome::Unhandled` for them and `handle_key` maps
  that to `PanelKey::Consumed`, so they are swallowed rather than forwarded as
  PTY input or falling through to the composer. That is the right failure: a
  selection verb pressed with the terminal focused does nothing visibly wrong.

The panel gains none of the eighteen. Its `SelectionState<TerminalPoint>` is
still single-member, and every new set method is additive — no existing panel
call site changed, which is why its selection tests pass unmodified.

#### The unimpaired grammar (Helix-parity M006)

Naming note: `M006` here is the **tui-editor-helix-parity** milestone, not the
TUI's own `M006-A`…`M006-F` durable-agent-run series elsewhere in this document.

Four chords, and the milestone is smaller than it looks because three of the
things it needed already existed. `[` and `]` had been armed-but-empty since
M002; M006 gave them `OPEN_BRACKET_LEAVES` and `CLOSE_BRACKET_LEAVES` and
nothing else about the arming changed.

**`PrefixAction` grew an `Edit` arm, and that is the load-bearing design
decision.** `]Space` inserts a newline, and `editor_motion` is the one function
in the dispatch whose contract is that it never touches text. Putting it in the
`Motion` arm would have been a three-line change and a broken promise; a third
variant makes the leaf say what kind of thing it is. The arm calls
`editor_editing_command`, so `]Space` lands in the same read-only gate, the same
undo entry and the same document transaction as `x`, `d` and `y`. It
deliberately does **not** call `note_motion` — see the repeat-slot rule below.

**`resolve_pending_prefix` running first is the whole precedence argument.**
`Space` arms a prefix of its own, so if the bare-key arms were consulted before
the leaf lookup, `]` then `Space` would leave a `space` armed. It does not,
because `handle_normal_key` resolves the pending prefix before it matches
anything else — so `]Space` is a newline by construction rather than by a guard
added later. The M002 test that a *mismatched* key still reaches the composer
passes **unmodified**: adding leaves narrows what is bound, not what is
escaped.

**`AddNewlineBelow`/`AddNewlineAbove` are separate variants from
`OpenLineBelow`/`OpenLineAbove`, and Helix keeps them apart.** `add_newline_impl`
inserts a line ending at `line_to_char(end + 1)` and moves no selection;
`open_below` splits the terminator, puts the cursor on the new line and hands
the keyboard to the document. Collapsing them would make `]Space` silently
enter Insert. What they share is the transaction, so they share one
implementation — `stay_insert` is the only difference and it belongs to the
caller that changes mode.

**`o` and `O` reach that implementation through the shared edit funnel.**
`editor_open_line` is not a second funnel: it shares `editor_editing_command`'s
read-only gate, its snapshot and its `resolve_edit`, and differs only in what
it returns. It returns `BufferKey::EnterInsert` when the controller **accepted**
the transaction, and `BufferKey::Consumed` when the attachment refused — a
verb that writes claims its key and reports the refusal, exactly as `d`/`D`/`x`
do, while `i`/`a`/`I`/`A` are mode transitions that leave the key unclaimed
and let the status row's "read-only" be the report. The acceptance check is
what keeps the presentation's mode and the App's `input_mode` in agreement:
`submit_edit` writes the presentation's side of it inside the accepted branch,
and the caller returns the value the App reads.

**The open-line cursor is the start of the opened line, and the two cases
reach it by different arithmetic.** With a terminator to split, the insertion
is one newline at the start of the *next* line and that newline is the one
that ends the opened line, so the opened line starts where the insertion did.
With no terminator to split, the insertion is a full blank line — two
newlines — and the first ends the current line while the second ends the
opened one, so the opened line starts one byte further on. Getting this wrong
is invisible until the reader types: the cursor lands on the line *after* the
opened one, and the text they type goes there.

**A paragraph motion is resolved in `apply_motion`, not `apply_motion_inner`,
for the same reason a find is.** `]p` at the last paragraph is a no-op that has
to be able to say so, and "the cursor did not move" is not an answer. So it is
intercepted next to the find interception, the scan runs **once**, and
`ParagraphNote` is written next to the resolution that produced it rather than
in the dispatch layer that pressed the key. The command layer lifts it into
`state.notice` and clears it in the same step, so a disclosure can only ever
describe the keystroke that just happened.

**`ParagraphOutcome` has three variants because a bounded scan has a third
outcome.** `Bounded` is not `NoParagraph`: reporting "there is none" about a
document that has one is the worst of the three answers, because it is the one
a reader has no way to distrust.

**Boundedness is a total budget, not a per-line one.** `bounded_prefix_end`
bounds a single line at `MAX_RENDER_LINE_BYTES`, and a paragraph walk visits
lines until it finds a boundary — so on a 200 MB file with no blank line the
per-line cap alone is still a 200 MB scan behind one keystroke.
`MAX_PARAGRAPH_SCAN_BYTES` is the whole-walk budget, set to the frame's own
`MAX_FRAME_SOURCE_BYTES` so the worst case is "one keystroke costs what one
screenful costs".

**A line it cannot read all of is content, not a separator.** When
`line_blankness` sees an all-whitespace prefix that runs past the budget, it
cannot prove blankness — and calling an unprovable line blank would *invent a
paragraph boundary that is not in the file*. A multi-megabyte indented line is
almost always content anyway, so this is also the answer that is almost always
right.

**Deliberate divergence from Helix, recorded rather than matched.** With no
blank line anywhere, Helix's `move_next_paragraph` skips every remaining line
and lands on the end of the buffer (`test_behaviour_when_moving_to_next_paragraph_single`
in `helix-core/src/movement.rs`). CodeGG reports "no next paragraph" instead.
An end-of-buffer jump looks like the key did something and hides that it found
nothing, which is the failure the note exists to prevent.

**The repeat slot is one slot with three typed doors.** Helix documents
`Alt-.` as "repeat last motion (`f`, `t`, `m`, `[` or `]`)", so `]p` is
repeatable. `last_find`, `last_selection_motion` and `last_unimpaired` are
three *types* of motion, so they are three fields — each recorder clears the
other two, exactly as `note_motion` already cleared one. They are mutually
exclusive by construction, so `Alt-.` may consult them in any order without
inventing a precedence. `]Space` records nothing: an edit is not a motion, and
`echo`]Space Alt-.`` inserting two lines would be the bug.

**The box header is compact by default; `D` is the diagnostics dump.**
`header_lines` leads with one line — command, link state, and whether the
terminal is taking keys — because the dump it used to print unconditionally
(handle, workspace, attachment id, size, sequence cursors) is six lines of
exactly what a bug report needs and almost nothing a reader who just asked for
a shell needs, and on a short dialog it pushed the terminal rows off the end.
`full_header_lines` keeps every field and `D` folds it in or out per view.
Anything that changes what the visible rows *mean* — a resync, a degraded VT
screen, an exit — stays on screen in both forms; hiding "exited, input is
rejected" behind a toggle is exactly how a dead terminal reads as a live one.

**`d` deletes locally, and the overlay is keyed on text.** `vt100::Screen` is
read-only — there is no API to remove a row — so deletion means the selected
cells stop being rendered *and* stop being copyable. `Redactions` remembers each
scrubbed range against the **row's text**, not its position, because a bounded
scrollback has no stable row identity: output arriving shifts every row below it
and eviction removes rows from the top, so a position-keyed overlay would drift
onto whatever scrolls into the same cells. Resolving entries against the current
viewport on every read keeps a deletion attached to the line it was applied to,
so scrolling away and back does not silently un-delete it. Entries claim
distinct rows in order, so deleting two identical lines blanks the two of them.
The overlay is bounded (`MAX_TERMINAL_REDACTIONS`), and `clear_scrollback` drops
it: the text it was keyed on is gone, and carrying it forward would hide
whichever new output reuses that wording.

The verbs live on the controller and are applied through `apply_nav`, which
returns `ClearRequested` rather than clearing: only the command layer can issue
the daemon operation, so a key press can never clear a view the user is not
looking at. Esc drops a selection before it leaves either surface.

**A docked terminal matches the PTY to the column.** `terminal_viewport_size`
derives the initial size from the *outer* terminal, which is far wider than a
side panel; without a resize the program wraps to columns nobody can see and the
column shows the left edge of a much wider screen. The panel queues the real body
rect through `queue_resize` (coalesced last-wins, so a drag costs one round trip)
and the size is drained by `flush_terminal_resize`, shared with the input flush —
the render path has no `App`, so it cannot send it itself. `queue_resize`'s typed
error is discarded there: a panel showing an exited process must keep rendering
rather than toast every frame.

**Clear asks the process to clear, then wipes locally — in that order.** `C`
used to be a purely local wipe (`clear_scrollback` plus
`screen.reset(rows, cols)`), which left a live shell sitting on a blank screen
with no prompt: the shell had no reason to redraw, because nothing had been
typed at it. `clear_terminal` now queues `CLEAR_THROUGH_PROCESS`
(`ESC [ 2 J ESC [ H \r`) through `queue_input` — the same bounded, permissioned,
live-link path as any keystroke, never a privileged write — **before** the local
wipe, and only wipes once the bytes are admitted. A typed refusal reports itself
and leaves the screen intact: a local wipe whose repaint was never sent is a
blank screen the reader did not ask for.

Both halves of the sequence are load-bearing. The erase-display plus cursor-home
is what a terminal means by "clear", but sent alone it leaves the screen blank,
because a shell draws `PS1` after a *command*, not after an escape; the newline
completes an empty command line so the shell repaints its prompt. The literal
command `clear` was rejected because it depends on a `clear` binary on the
child's `PATH`, and its absence would show the reader `clear: command not
found` — an error for a keystroke they never typed.

**Nothing on the cleared screen is fabricated.** Every byte the reader ends up
looking at came out of the process. The local wipe is retained because it is
also the *history* semantic: `clear_scrollback` drops the retained scrollback,
the selection and the scrub overlay, while preserving `next_seq` so the next
honest chunk arrives as an ordinary continuation rather than a gap notice the
reader did not cause.

**A view with no live process still clears, and is not made to claim
otherwise.** Exited, gone and detached views take the local wipe alone. The
plan's failure semantics suggested refusing and leaving the screen intact on
every input refusal, which is right for every refusal *except* this one: there
is no process left to print a prompt, so nothing is being suppressed, and
refusing would take away the only way to clear the output of a shell that has
finished. What must not happen is a *pretence* — no warning about a refused
write, because none was attempted.

**A newly created terminal shows its own prompt with no keystroke.** The prompt
was always arriving on attach; what was missing was anything *reading* it, and
that is the armed pull above rather than work here. Until it arrives the panel
keeps its labelled empty state (`" no output — press i to type"`) and the box
`(no output yet)` — product text that says so, never a fake prompt.

- **Reconnect/exit**: transport reconnect marks live views
  reconnecting with scrollback retained (`on_projection_reconnect`);
  re-attach resumes from the last cursor. Process exit renders the
  terminal state and rejects input; daemon restart marks non-exited
  views gone. TUI close detaches unless the user explicitly terminates.
- **Routing**: the workspace comes from the active session's canonical
  binding (never ambient cwd); views filter per project.
- **No observation coupling**: headers describe without carrying
  output; raw terminal bytes never enter session/projection state.

### The Workspace whole view (M007-M011)

`/projects` is a **route-owned whole view**, not a viewport inside the session
frame. While the route is active the ordinary transcript frame is not painted; the
Workspace frame has a title row, a left main-panel region, the existing Chat panel on
the right, a route footer, and the shared bottom composer. Entry docks Chat Right and
binds it to the selected project. The composer badge names its destination; `Shift+H`
focuses it and `Shift+L` focuses Chat. Leaving restores the previous session and
composer mode without creating another buffer.

**Mode.** The view has its own NOR/INS mode (`WorkspaceMode`), independent of the
composer's. `i` enters INS to filter; `Esc` returns to NOR, and a later `Esc`
clears the filter or closes the current inline section before route exit. The three
route capitals are **tree claims**: from Normal tree focus `Shift+X` leaves,
`Shift+H` focuses the composer and `Shift+L` focuses Chat; from anywhere else a
shifted letter is composition input, because a claimed key belongs to the surface
that owns the keyboard (ADR-0042).

**Tree and reveal.** Project -> workspace -> managed worktree. A project's workspaces
come from one bounded `ProjectGet`; a workspace's worktrees from one bounded
`ManagedWorktreeList { workspace_id }`, which the daemon answers with the checkouts of
that workspace's project. Both are cached per identity. `Space`
expands/collapses tree nodes; `Enter` on a project opens its tab, while `Enter` on
a workspace or worktree reveals its worktrees and row-project membership in the main
panel. Membership fetches and add-member requests carry that row's project ID; denied
reads and writes render an explicit in-panel refusal. A sessionless reveal names both
the row's project ID and workspace ID (the revealed ID, or the selected row's ID); an
unknown workspace remains empty so the daemon's typed refusal is preserved, never
inferred from an attached session. The tree never resolves a path and never spawns
`git`.

**Launch.** `n` opens the new-session sheet for the selected workspace or worktree.
An existing worktree launches with `SessionLaunch { ExistingManagedWorktree }`; a new
checkout offers the repository's local branches (`GitRead(Branches)`) as its base and
either the daemon's deterministic `codegg/worktree/<id>` branch (`target_branch: None`)
or a user-typed name. One idempotency key per submit is reused when the result
is uncertain (including a transport failure) and replaced only after a definitive
refusal. The launch sheet records its launch and branch-read request IDs; a late
completion for an older request is dropped rather than applied to a newer sheet.
Core responses do not echo these local IDs, so the task attaches its captured ID
to each completion, including when talking to an older daemon. The view adopts
only the identities the response returns (`session_id`, `workspace_id`, `branch`)
and opens that session.

**Detail.** `d` replaces the tree with project identity, lifecycle, workspaces,
worktree/session counts, task counts, and the membership summary in the main panel;
`h` returns. It is not a modal, and a principal the daemon withheld counts from
reads `withheld` rather than `0`. Detail and reveal/team membership are mutually
exclusive: each opener clears the competing section before setting its own, while the
view keeps its two independent option fields. While any section replaces the tree,
selection-navigation keys are no-ops; they never move a cursor the frame does not paint.

**Lifecycle and membership.** The view acts on the selected row's project, not on
the project that happens to hold the active tab:

| Key | Action |
|-----|--------|
| `a` | Register a local project in the tree; add a member from a revealed team/workspace section |
| `e` | Edit display name and bound root (`ProjectUpdate` with `expected_updated_at`) |
| `s` | Arm then archive an active project or restore an archived one |
| `x` | On an active row, explain archive-first; destroy is withdrawn from this route |
| `t` | Fetch membership for the selected row's project, in-panel |

The route reuses the picker's lifecycle request/state machine but paints its body in
the main-panel region rather than mounting the centered Project Picker dialog. The
global picker hotkeys remain unchanged outside the route. Archive arms on the first
`s` and performs on the second; any other key disarms and clears its hint. The
route lists active projects only, so `x` says `press s to archive <project> first;
destroy it from the project picker` without starting the destroy loader. Permanent
destroy lives on the global picker, where `Tab` includes archived projects and `d`
opens the counted confirmation; restoring route-level destroy needs an owner decision
about archived-project listing. The `DeviceSecretDialog` remains the dedicated one-time token
surface and its plaintext never enters the panel.

Membership is a role on the membership: contributors write, viewers are read-only,
and there is no project-scoped sandbox, approval or network policy row. A success
refreshes the inline member list; an owner-gated denial renders as a refusal, never as
another project's rows.

**The worktree manager.** `/worktree` is a worktree manager for the active project and
**never** navigates to this route; `/projects` is how the route is reached. Bare
`/worktree` opens its own box over one bounded `ManagedWorktreeList` — the same answer,
and the same one-read rule, as the tree above. The request names a workspace, and the
daemon answers with that workspace's **project's** checkouts: a managed worktree's record
carries the workspace its launch started *from*, so a workspace filter would show the box
only while the session stood on that one. `Enter` on a
`ready` row launches onto it through `SessionLaunch { ExistingManagedWorktree }`, so the
launch path's own admission stays the authority; `Esc` closes. `/worktree ` lists one
row per worktree beside the form's own subcommands (ADR-0077's argument source), and
`/worktree <name>` switches directly. A row the daemon does not call `ready` is listed
and refused in words rather than launched onto; an unknown name is refused in the box
when the box is open and as a toast when the refusal came from the prompt, so no
refusal is recorded on a surface that is not on screen.

**Removal takes two presses.** `d` arms the selected row and names it; `d` again sends
`ManagedWorktreeCleanup` carrying the lease generation the row reported, and `Esc`
cancels the arm without closing the box. A single keypress never destroys a checkout.
The frontend refuses two cases before sending — the checkout this session is standing
on (the row's path is the session's own checkout root, compared after canonicalizing
both) and a row the daemon is not calling `ready` — and every other refusal is the
daemon's own words, shown verbatim: stale generation, a live lease, unclean health, a path that is not a CodeGG checkout.
A successful removal starts a fresh `ManagedWorktreeList` read instead of deleting the
row locally, so the box shows the store's answer, and the confirmation is written
*after* that read because `begin_load` clears the notice.

**Creation is the same launch.** `/worktree new [<name>]` and the box's `n` reach one
creation path: `SessionLaunch { NewManagedCheckout }`, with `target_branch: None`
asking the daemon for its own `codegg/worktree/<id>` branch rather than standing up a
second name generator in the frontend. There is no create-then-switch pair to leave
half done — the launch is one request, and the daemon's own stage machine owns what
happens if the checkout cannot be made. A second create while a launch is already in
flight is refused on `session_mutation_request`'s evidence, not on a flag kept in the
box: the box closes on a create, so a marker stored there would be destroyed at exactly
the moment it had to hold.

### The session list: scoped, counted and grouped (M005, M012)

`/sessions` lists the **active workspace** by default, not the project. `w` toggles
between the two scopes and the header names which one is in force. The scope is
resolved from the tab, never from the list, and it is applied as a *projection*: no
row is rewritten and no session is moved.

Grouping follows the launch lineage. A session launched into a managed checkout runs
in the checkout's own workspace (`src/core/session_launch.rs`), so its
`workspace_id` is the checkout's, and it would otherwise vanish from the workspace
that launched it. The list resolves each row's lineage as
`managed_worktree.workspace_id` for the checkout it runs in, falling back to the
session's own `workspace_id`. A row that records **no** workspace is unattributable
rather than foreign, so it is kept: dropping it would read as a deletion nobody
asked for.

Message-less rows are hidden by default (`e` reveals them), because a durable
session with no messages is a historical empty — the species the eager
`InitialSessionRequest::New` path used to manufacture on every launch. Two rules
bound that filter: the active session is never hidden, and an **unanswered** count
request is not evidence of an empty session, so the filter and the cleanup both
switch off entirely when no counts have been loaded.

Cleanup is explicit and counted. `C` arms: it names how many rows it would delete
and touches nothing. `C` again deletes exactly those ids through the existing bulk
delete. It never includes the active session, and hiding rows is a view setting, not
a deletion.

### The Workspace picker panel (M009)

`SidePanelId::Workspace` (config key `workspace`) is a hosted panel that adopts a real
component on selection: the project catalog with its own NOR/INS filter. `Enter`
opens or focuses the selected project's tab through the ordinary project-tab path; it
never opens a modal and never requires `Route::Workspace`.

### The panel walk: an inline load, never a modal (M002)

Selecting a panel from the walk starts its fill and **keeps the column**. The
outcome is recorded on the panel itself, so the column shows the truth instead of a
standing "nothing is loaded":

- a synchronous fill is adopted immediately (`PanelFill::Filled`);
- a refused one paints its reason inline (`PanelFill::Cannot`);
- an asynchronous one paints `Loading` and is adopted **when its box lands**
  (`materialize_hosted_panel` sets `App::dock_on_open`; the frame pass calls
  `dock_waiting_panel` before painting anything, so the box never flashes as a
  modal).

`materialize_hosted_panel` used to return `false` for the asynchronous case, which
left a modal over the column and put the badge on a panel that did not own the
keyboard. It now returns `true` for every fill: the panel is what the user asked to
look at. A box that belongs to a *different* panel is docked into that panel, not
this one, because adopting it here would put one panel's content in another's
column.

The idle placeholder is a one-line state describing the panel — `<label> has nothing
to show yet.` plus its hint — never a call to action pointing at another surface.

### Terminal panel: a load is not a typing session (M002)

Selecting the Terminal panel creates or attaches its shell and paints the live PTY
immediately, but the keyboard stays **NOR**. This reverses the closed live-surface
acceptance; that record is not edited. `i` is the deliberate step into INS, `Esc`
returns to NOR without losing the shell, and `Shift+J/K` from the panel moves panels
instead of typing into the process. The shell is still created by
`ready_terminal_panel` over the same daemon-authorized PTY route.

### Task view: a projection with modes (M010)

The Task view keeps its existing actions (`Enter`, `d`, `x`, `K`, `r`, `u`) and adds
a NOR/INS filter, `h`/`l` section jumps and a persistent selected-row detail line.
`x` arms on the first press and confirms on the second; any other key disarms. It
mounts no second composer: opening a task targets the chat panel that owns the
conversation (D9).

### Remote TUI Snapshot Sequencing

`App::remote_sequence: u64` is monotonically increasing.

- `remote_snapshot()` — non-mutating, returns most recent snapshot.
- `next_remote_snapshot()` — mutating, increments and returns new snapshot.
- `build_remote_snapshot(sequence)` — builder parameterised by sequence.

**Resume semantics**: `from_event_seq == 0` → invalid resume;
`> remote_sequence` → client ahead; `<= remote_sequence` → fresh snapshot.

### Remote Plugin UI Effects

Two independent routes: `TuiMessage::PluginUiEffect` via WebSocket
and `AppEvent::PluginUiEffect` via `GlobalEventBus`. Both apply session
filtering before `apply_plugin_ui_effect()`. (`RemoteTuiMessage` is only a
local import alias for `TuiMessage`, e.g. `crates/codegg-tui/src/app/mod.rs:79`.)

### Command Dispatch

`dispatch_tui_command` (`crates/codegg-tui/src/runtime/command_dispatch.rs:84`) is
`pub(crate) async fn`. The match is overwhelmingly synchronous, but it
contains five `.await` points, all of the same shape:
`match core_client.request(req).await` inside the durable-editor arms
(`EditUndoLatest`, `EditReapplyLatest`, `EditUndo`, `EditReapply`,
`EditCheckpointList`, at lines 2109/2160/2214/2268/2320). Those arms
await an in-process `CoreClient` round trip and return a completion
`TuiCommand`. Every other arm is non-async; handlers needing latency use
spawn-and-complete or fire-and-forget instead.

### The slash-command argument contract

A slash command's argument is extracted **once**, where the typed line is
resolved to a registry entry: `Command::argument_from_typed_line`
(`crates/codegg-tui/src/command.rs:418`), called from `App::execute_command`
(`crates/codegg-tui/src/app/mod.rs:5609`) on the built-in action.

The extraction removes the spelling the **user typed** — the entry's
canonical name *or one of its aliases*. An alias is a spelling of the same
command, so `/theme` and `/themes` each lose their own token; stripping only
the canonical name would leave the alias in the argument, which is the same
defect one step later.

After the extraction the argument is the only thing a handler receives. An
arm of the built-in dispatcher (`App::dispatch_builtin_command`,
`crates/codegg-tui/src/app/mod.rs:5779`) never sees the typed line and never reads
`command_palette.query`: the palette's query is the *whole* typed line, and
a handler that read it re-derived the argument by hand — which is how
`/search` searched for the literal `"/search foo"` and `/task-del` deleted
the task `"/task-del 5"` (a spelling M003 later retired; the contract it
exemplifies is unchanged). The same rule holds for the arm's handler, which
since M010 lives in one of the dispatcher's family modules under
`crates/codegg-tui/src/commands/`: the dispatcher routes to it and passes the extracted
argument, so a handler that read the query would be re-deriving what it was
just given. `scripts/check_command_argument_contract.py` fails on a read of
the query in either half of that surface — assignment and the `String`
mutators are writes and are accepted, because the palette is typed into —
and it also fails when a `Dialog` variant is missing from `Dialog::is_open`
(`crates/codegg-tui/src/app/types.rs:100`), which answers "is a dialog on screen?" and
must cover every variant that can be.

The guard checks that its own surface is present, and that is not
belt-and-braces. When M010 moved the 161 arms out of the dispatcher into the
family modules, the guard kept scanning only the dispatcher's one function:
it went **vacuous** — reporting clean while the arms it was written for were
somewhere else — and only its `--self-test` noticed, because the anchor it
injected at (`B::Help => {`) no longer existed and the injection silently
fell back to a synthetic fixture that names a different arm. So a missing
`dispatch_builtin_command`, an absent `crates/codegg-tui/src/commands/` directory, and a
directory below the module floor are findings in their own right. A scan that
can lose its subject without saying so is worse than no scan.

Both entry points into the dispatcher resolve the line to a registry entry
first — the command palette (`App::handle_command_key`) and direct typed
input (`App::handle_slash_command`) — so both hand the dispatcher the same
argument.

### The command surface is consolidated, and the two parents are usage arms

M003 retired sixteen spellings and replaced ten identities with two parents.
`/agent` (which selected an agent), `/tests`, `/thinking`, `/task`,
`/task-del`, `/edit-undo`, `/edit-reapply`, `/edit-checkpoints` (with the
aliases `/checkpoints` and `/history`), `/tool-backends` (with the aliases
`/tools` and `/backends`) and `/tool-contracts` are gone from the catalog.
The daemon's catalog carries **82** identities at version **20**, and
`architecture/command.md` is the canonical count.

**The two parents are usage arms, not effects.** `/edit` and `/tool` carry
their own forms (`/edit undo`, `/edit reapply`, `/edit checkpoints`;
`/tool backends`, `/tool contracts`), and the **bare** form prints its verbs
instead of doing anything. A parent that performed an effect would have to
pick one, and the pick would be invisible to the owner — so the bare form is
a menu, and what it does is stated. The catalog's own test asserts that the
parents authorize nothing themselves (`/tool`'s capability is `None`; each
`/edit` verb carries its own per-form authorization).

**A retired spelling is recorded, not merely deleted.**
`docs/command-retirements.toml` carries one entry per retired **spelling**
with the milestone that retired it, and `docs/command-hyphen-allowlist.toml`
lost the five rows whose reason was *no parent command*. A retired
**identity** is the catalog's business, and its test asserts that the ten are
unreachable **by any name** (`the_ten_consolidated_identities_are_retired`),
so a spelling that returns under a new alias fails the build rather than
quietly restoring a command.

`/thinking` is the one retirement whose effect reaches a renderer. It toggled
`ui_state.show_thinking`, which gates the rendering of **expanded** reasoning
bodies (`components/messages.rs:2381`, `:2395`), and every reasoning block
starts collapsed. The command is gone; the display option is not, and it is
now written as `true` at every construction site, so the gate is open and the
blocks still expand when the owner expands them. What was retired is the
**gesture**, not the rendering.

### The render path's caches (C006)

The frame's *cadence* is not a cache's business: the dirty flag, the 16 ms
streaming interval, the single frame source, the one `ActivityPhase` and the
render's `catch_unwind` are contracts, and they live in **Invariants &
Gotchas**. What this section records is what a frame **computes** — the
results derived from content, and therefore cacheable.

The rule is the same everywhere: **a cache is keyed on what its value
depends on, and on nothing else.** A cache keyed on something coarser (a
revision that moves for an edit on another line, a width that moved for a
window that did not) throws away work it could have kept; a cache keyed on
something finer keeps work it must not.

| What is derived | Keyed on | Dropped by |
|---|---|---|
| The composer's wrapped layout | the buffer's revision and the wrap width | a change to the text or to the width |
| A message part's Markdown | the message, the part, the part's length and the width | a transcript change that is not an append |
| The streaming tail's Markdown | the tail's blocks, the text's epoch and the width | a replacement of the text, a width change, a theme change |
| The streaming tail's **assembled rows** (M004) | there is no second key: the blocks are the assembly's whole input, and every mutation of the block set ends in one re-assembly from the first block it could have changed | a block change — one re-assembly of the suffix, so a token does not re-fold the whole response — served by borrow until the next one; a text replacement, a width change and a palette change move the epoch and drop the cache |
| The editor's syntax highlight | the path, the theme and the **content** of each scanned line | a change to the content, the language or the palette |
| The editor's horizontal clamp (M005) | the document's **revision**, the first visible line, the visible line count and the drawn width | a difference in any of those: a scroll is a different first line, a resize is a different width, and a document change moves the revision. It holds an **integer** — the widest visible line, in columns — and no text, and it is dropped with the presentation, so opening a document drops it |
| The Session panel's populated projection (M001) | the projection stream and its `event_seq`, the active project and session, and every session-derived value the population copies | a difference in any of those, compared against the rows the sidebar already holds; a session teardown |
| The tasks overlay's rows (M001) | the frame's todo list and the active projection snapshot | the end of the frame |
| The file tree's rows — the `Ctrl+T` pane's and the `/files` box's (M002) | the listing's revision and that surface's own filter | a change to either; the listing that replaces the previous one, and the project reset that drops the tree |
| The files box's and docked `Files` panel's changed-row sets (M004) | `WorkspaceChangesState::revision` | any accepted workspace-change answer, reset or workspace-key change bumps the revision; `FilesDialog::adopt_changes` rebuilds both sets from the projection's changed paths on a revision change and skips an unchanged revision |
| The project chat's rows — the docked panel's and the `/chat` box's (M003) | the reducer's `sequence` (the applied-snapshot revision, for `/chat`), the unread count the divider and badge are drawn from, the active channel, the wrap width, the cursor and the theme | a difference in any of those, compared against the rows already held; a channel switch, a project rebind and a session teardown, each of which drops the model outright |
| The change review's parsed hunks (M003) | there is no key: the review state already owns the patch | nothing is cached. The render borrows `&patch.hunks` through `DiffViewer::render_hunks_in`, so a frame copies no hunks and there is no state to invalidate |

The chat cache holds **message bodies**, including redacted ones, so its key is
also a security boundary. The reducer's `sequence` moves when a redaction or an
edit is applied and the count it renders moves the unread divider; a key
missing either would serve a body the daemon withdrew, which is the milestone's
stop condition rather than a stale pixel. Dropping `sequence` from the key is
the perturbation the redaction test is demonstrated against.

Two M004 entries are about **how** a cached value is handed back rather than
what is memoized, and both are keys on the same argument:

- The streaming tail keeps its **assembled rows** beside its blocks. The branch
  that says the rows are already rendered now serves them, where it used to
  re-assemble the block set — a deep copy of every block's every row, on every
  rebuild of the streaming message, including the rebuilds a token did not
  cause. The assembly has no key of its own: the block set is its whole input,
  so the only correct invalidation is the one that replaces the blocks, and the
  cache has one place that does it. A cached tail whose blocks changed but
  whose rows did not is a tail that draws text the response no longer contains.
  The assembly is also **incremental in the same way the parse is**: the rule
  is a fold over the line list, so a change re-folds from the first block it
  could have touched, and the rows of the blocks before it are the rows they
  were. A token therefore copies the block it grew, not the whole response.
- A message part's rows are handed back as a **borrow** the caller extends
  from, so a hit is one copy into the row index rather than two — the cache's
  clone and the caller's own — and three under a search match, which rebuilt
  the whole row list to recolour one row. A search now rebuilds that one row and
  appends the rest from the borrow.

`scripts/check_tui_render_cost.py` pins both shapes: the fast path may not call
the assembler, and the tool-call body build — the payload parse included — must
sit behind an `expanded` test.

M005 adds two entries, one a cache and one an invalidation:

- The **horizontal clamp** is memoized on `(revision, first_line,
  visible_lines, width)`. The width is in the key although the measured value
  does not depend on it: a resize re-resolves the viewport wholesale, and a
  clamp left over from another pane's width is a view that can no longer reach
  the end of its own lines. The cost of that coarser key is one measurement
  after a resize, and the cost of dropping it is a stale edge.
- The highlight cache's **prefix check is seeded from the edit**. The check's
  question is "which is the first row whose content differs from the scan?",
  and a seed says nothing above the edit changed — so the check starts at the
  edit's line and stops at the first difference. Every accepted edit places
  one, on the *post-edit* snapshot (an edit that inserts lines above itself
  moves every later index), and several edits between two frames combine by
  `min`. A change **nothing** placed — a daemon-side edit, a reload — has no
  seed, and the check falls back to line 0. That fallback is the direction the
  cache's correctness rests on: a missed change above the scan colours rows
  from a context that no longer exists, and the cache is the only source of a
  row's spans.

Three things the caches must not change:

- **The rendered output.** Every cache here memoizes a pure function of its
  key, so the cached rows are the rows the uncached computation produced.
  `scripts/check_tui_render_cost.py` pins the *shape* — one producer for the
  composer's wrap, one producer for the Markdown parse, no whole-buffer clone
  on the render path — and the `tui_render` family proves the equality over
  a fixture set that includes the escape sequences and the OSC-8 hyperlink.
- **The wrap primitives.** The caches reuse the shared wrap; they do not
  re-derive it. The `tui-main-buffer-text-rendering` and
  `tui-composer-text-layout` lines own those primitives, and their
  conditionally-closed conditions stand: C006 changes what is *cached*, not
  how anything is wrapped, and the recorded search defects and the
  escape-atomicity invariant are untouched.

M006 made the wrap's **internal** work linear without touching that
contract. The item builder resolves a word's span parts, and a separator's
style, through one cursor that advances with `tokenize`'s segments — which
`tokenize` emits in source order — so a wrap examines the span list
`O(spans + words)` times instead of rescanning it from the front for every
word and every separator. `chunk_word` accumulates each fragment's width from
the character walk it already performs instead of measuring it again, and the
plain engine chunks a word by byte range instead of allocating a `Vec` and a
`String` per word. `wrap_span_rescans` and `wrap_width_measures` count the
first two. The wrap's own **input copy remains**: the styled primitive takes
`&[Span<'static>]`, so the text is still copied once per wrap, and removing
that copy would change the primitive's signature — C006's partly-met criterion
is therefore unchanged by this milestone.
- **The row count.** The transcript's rows come from one producer — the
  layout cache — and the scrollbar's row count and the drawn rows are the
  same rows. A cache that changed which rows exist would move the scroll
  range away from the content, which is the defect the disclosure work
  removed.

The counters that make the cost measurable live in
`crates/codegg-tui/src/render_cost.rs`: they count the wraps, the Markdown parses, the
highlight scans, the task rows the overlay copies, and — from M001 — the
frame-buffer retentions, sidebar populations and line builds, subagent-tab
clones, composer-hint builds, status summaries, full task-list builds and
watermark scans, so a test can assert on *how many* of them a frame did
rather than on how long it took. M005 adds the editor's row reads and the
bytes they examined, the steps its semantic-token scan took, and the lines the
highlight cache's prefix check re-read; a frame that measures the window and
then draws it reads each row twice, which is what the first two separate.

M002 adds two more, and they are a pair on purpose. `file_tree_row_builds`
counts one **flatten** of a listing into its row list; `file_tree_filter_passes`
counts one application of a surface's filter to a row list. A surface can
filter rows it did not flatten — the `/files` box filters the structure the
authority handed it — so neither count implies the other, and a frame that
changed nothing must show neither.

M003 adds four. `chat_row_builds` counts one miss of a chat surface's row
cache, which is one full re-wrap of the channel; `chat_wrap_passes` counts one
**body** a build wraps, so a build of `n` messages is `1` row build and `n`
wrap passes (a redacted body is not wrapped); `chat_unread_scans` counts one
derivation of the unread count by scanning the window, which the memo makes a
per-window-change event rather than a per-draw one; and `review_hunk_copies`
counts one copied `DiffHunk`. That last producer is attached to the type's
`Clone` rather than to a call site, so a render path that reintroduces
`patch.hunks.clone()` is measured without a second place to forget it.

M004 adds four. `tail_row_copies` counts one assembly of the streaming tail's
rows: its producer sits in the cache's **assembly**, not at the call site that
materializes the rows into the row index, so an unchanged tail reads zero and a
block change reads one — one fold of the suffix the change could have touched,
not one per row of the response. `part_row_copies` counts one copy per
part a message rebuild appends, which is the floor — the cache owns its rows and
the transcript owns its own — so the counter catches the *second* copy coming
back. `tool_body_builds` counts one tool-call **body** built for the transcript,
which a collapsed call performs none of; the collapsed header's count-only read
is deliberately not this counter, because it builds no formatted rows — for a
structured payload that read *is* a parse, so the collapsed path is body-free
rather than parse-free, and the counter is named for what it measures.
`code_block_spans` counts the spans the code-block
wrapper emitted — one per style run per row where it was one per character.

The M001 caches are the frame composition's rather than any one surface's:
the Session panel's population is skipped when neither the projection
revision nor any session-derived input moved, and the overlay's row list is
derived once and read by both the height reservation and the painter. The
footer's summary is deliberately **not** in this table: its value reads
across the whole `App` (including a time predicate for the undo prompt), so
a key that named every field would be as wide as the derivation. M001 leaves
that derivation in place and records it as deferred.

#### The transcript's tool-call identity

The transcript holds **one tool call per tool-call id**.
`crates/codegg-tui/src/components/messages.rs::MessagesWidget::add_tool_call`
returns without adding a message when the transcript already holds that id,
and the update paths address the first match by id
(`crates/codegg-tui/src/components/messages.rs::MessagesWidget::mark_tool_call_running`,
`crates/codegg-tui/src/components/messages.rs::MessagesWidget::update_tool_call`),
so a later result still fills the restored call.

The reason is a wire rule rather than a style preference. The shared encoder
(`eggpool-wire`'s `src/wire/adaptation.rs::validate_tools`) refuses a request
whose tool-call id is already used, so two tool-call blocks carrying one id
make the provider request unrepresentable and the turn fails before it reaches
the provider. A restored session's next turn therefore depends on the restored
transcript and the replayed event stream agreeing about which calls have
already been made: the durable transcript carries the call, and the replay of
the session's events carries it again. Adding it twice put one id in two
tool-call blocks and refused every turn in the restored session.

#### The transcript's retention

The primary transcript is **unbounded**: every message the session received
stays in memory, in display order, and the user can scroll back to all of
it. The sibling chat surface (`crates/codegg-tui/src/app/state/chat.rs`) caps its
per-channel window at 100 messages, but that cap belongs to a *different*
surface — a chat channel's window, whose daemon-side page size is 1000 — and
it does not transfer to the transcript, whose durable copy is the session
store and whose in-memory copy is the live view the user is reading.

The cost of that choice is stated rather than hidden: a long session's
memory grows with the session, and the layout cache holds a second rendered
copy of it. The layout cache's rows are the **row index** — the one producer
of the row count and of the scroll range — so they cannot be dropped without
introducing a second producer of the row count. A bound that removed a
message the user could previously reach would be a user-visible change, and
a user-visible change is a different milestone than a cost one.

### The frame plan: one owner of frame geometry (M008)

A frame's regions are planned once, by `TuiLayout::plan_frame`
(`crates/codegg-tui/src/layout.rs`), into a `FramePlan`: the pane, the header, the
transcript, the tab bar, the composer's whole allocation, the input box, the
todo strip, the tasks overlay, the deliverable card, the
footer, the two border strips and the panel edges. `App::render` stores that
plan and paints from it, and mouse hit-testing reads the same value, so a
click cannot resolve against a rect the frame did not paint. Three regions
are recorded by their painter instead of derived — the transcript's
`scrollbar` gutter, the `completion` popup the filtered rows size, and a
dialog's rect, which stays `App::dialog_rect`'s single derivation so the
painted box and the clickable box are one value.

**The carve-order rule is a property of `plan_frame`, and it is stated
once.** A claim is carved where it is drawn, in the order it is drawn. The
pane divides into header, transcript, composer and footer. Off the composer's
top, in this order: the todo strip, the tasks overlay, the
deliverable card — and the input box takes what is left, so the strips'
vertical order *is* the order of the claims and a claim can never be honoured
above a row that is drawn below it. The subagent tab bar is carved off the
**transcript's** top, because that is where it is drawn: charging it to the
composer would charge one row twice. A claim that does not fit yields rather
than taking its neighbour's last row, and the overlay and the bar share one
budget of rows left after every other claim, the bar first — a tab the user
opened going invisible is worse than a shorter overlay.

Four layout bugs are why the rule is enforced rather than described, and each
is a case the ordering test reaches: the outer bottom border painted over the
status line because the footer's own last row was used as the anchor; the
working strip that owned the exit confirmation's expiry; the retired command
palette whose hint the completion popup inherited; and a bar charged twice
for one row.

`plan_frame` is **pure**. Its inputs are the frame, resolved with its panels
into a `FrameOuter` (the pane, the border strips and the panel edges), the
row claims (`FrameClaims`: the todo strip, the tab bar, the
overlay, the card and the composer's own height), and the layout's
configuration. It takes no `&App`, paints nothing and performs no I/O, so
equal inputs return equal plans. The composer's claim is the one input that
is a function of width — its height is its wrapped row count — and the caller
measures it at the pane's width, which `FrameOuter` publishes; the width is
the plan's own output and cannot be read back out of the plan it feeds.

Transient banners claim height through `FrameClaims::toast_rows`; `FramePlan::toast`
publishes the floating rect — the frame's right edge, the transcript's first row
— and the banner is the one claim that is not a strip, so it is paid for by the
transcript it covers rather than by `composer_budget`. Every strip is still
clamped against `MIN_TRANSCRIPT_HEIGHT`, and the overlay's height is clamped to
the transcript's. `FrameOuter::toast_width` names the width (bounded by
`MAX_TOAST_WIDTH`) that both the row count and the painted rect use.

## Key Types & APIs

### App (`crates/codegg-tui/src/app/mod.rs:328`)

```rust
pub struct App {
    pub ui_state: UiState,
    pub session_state: SessionState,
    pub prompt_state: PromptState,
    pub messages_state: MessagesState,
    pub dialog_state: DialogState,
    pub agent_state: AgentState,
    pub command_registry: CommandRegistry,
    pub sidebar: SidebarWidget,
    pub panel_host: crate::tui::panels::SidePanelHost,
    pub status_bar: StatusBarWidget,
    pub policy_ui: PolicyUiState,
    pub session_store: Option<Arc<SessionStore>>,
    pub message_store: Option<Arc<MessageStore>>,
    pub memory_store: Option<Arc<MemoryStore>>,
    pub run_store: Option<Arc<dyn RunStore>>,
    pub preferences: Option<UserPreferences>,
    pub core_client: Option<Arc<dyn CoreClient>>,
    pub config_watcher: Option<ConfigWatcher>,
    pub theme_registry: Arc<ThemeRegistry>,
    pub subagent_pool: Option<Arc<SubAgentPool>>,
    pub focus_manager: FocusManager,
    pub busy_spinner: SpinnerWidget,
    pub active_goal: Option<GoalSnapshot>,
    pub lsp_tool: Option<Arc<LspTool>>,
    pub search_runtime: Option<SearchRuntimeContext>,
    pub lsp_status_cache: Option<String>,
    pub security_review_running: Option<SecurityReviewTaskState>,
    pub shell_store: ShellOutputStore,
    pub command_run_store: CommandOutputStore,
    pub shell_handles: HashMap<u64, ShellHandle>,
    pub interactive_terminals: InteractiveTerminalController,
    pub pending_turn_submission: Option<PendingTurnSubmission>,
    pub turn_submit_request: AsyncUiRequestState,
    pub task_registry: TuiTaskRegistry,
    pub file_tree_coordinator: FileTreeScanCoordinator,
    pub plugin_ui_state: PluginUiState,
    pub plugin_manager: Option<PluginManager>,
    pub remote_sequence: u64,
    // ... viewport, scroll, click, hover, border areas, etc.
}
```

The struct carries roughly 95 public fields; the listing above names the
load-bearing ones and the elided tail is the viewport/scroll/click/hover/border
geometry plus the per-turn submit plumbing. Two of the named fields are the
admission seam worth knowing about: `pending_turn_submission` and
`turn_submit_request` hold the submit that the event loop will hand to the
core, and `interactive_terminals` owns the live PTY surfaces.

### State Domains (`crates/codegg-tui/src/app/state/`)

State modules in `crates/codegg-tui/src/app/state/` (the verified module count lives in `architecture/overview.md#verified-counts`):

| Module | Purpose |
|--------|---------|
| `agent.rs` | Agents, models, selection, plan mode, project asset snapshot |
| `async_request.rs` | `AsyncUiRequestState` reusable state machine |
| `change_review.rs` | M006-E agent-change review state machine |
| `chat.rs` | Project-scoped chat projection |
| `diagnostics.rs` | `TuiDiagnostics` runtime counters |
| `dialog.rs` | All dialog instances, async request states, pending operations |
| `editor.rs` | M006-A editor attachment, status, and notice presentation |
| `execution_context.rs` | Explicit project execution context |
| `file_tree.rs` | M006-D project-scoped file tree view state |
| `manifest.rs` | Manifest handling |
| `messages.rs` | Message history, toasts, spinner |
| `observe.rs` | Read-only session observation |
| `persistence.rs` | State persistence |
| `plugin_ui.rs` | Plugin dialog/panel/status storage |
| `presence.rs` | Collaborator presence projection |
| `project_picker.rs` | Project picker state (Milestone 2) |
| `project_tabs.rs` | Multi-project tab state (Milestone 1) |
| `projection_client.rs` | Projection client state |
| `prompt.rs` | Prompt text, completions |
| `restore.rs` | State restore |
| `routing.rs` | Route routing helpers |
| `session.rs` | Session, token counts, history, changed files, git sidebar, rate limits |
| `session_work.rs` | Session work-surface state |
| `snapshot.rs` | Remote snapshot building |
| `subagent_addressee.rs` | C007: who the composer is addressed to |
| `center_tabs.rs` | Center tab set over the main buffer (Shift+N/P/X) |
| `subagents.rs` | SubagentRow projection rows and strip/buffer view state |
| `tasks.rs` | Ctrl+T tasks overlay rows (todos, subagents, jobs) |
| `ui.rs` | Theme, layout, routes, dialog, input mode, keybindings, TTS, diagnostics |
| `view_switch.rs` | Active-view switch coordinator |
| `work_orders.rs` | M003/C001 task + work-order state, `ComposerMode` |
| `workspace_changes.rs` | M004 daemon-owned workspace change projection, request fence and strict ancestor directories |
| `workspace_dashboard.rs` | M005 Workspace primary-view cache |

### Durable agent-run inspection (M006)

Naming note: this "M006" is the TUI's own durable-agent-run milestone and
is unrelated to the Desktop Frontend and IDE Foundation roadmap, whose
M006 was decomposed into M006-A through M006-E. Renaming either is a
terminology amendment, not a corrective edit; see the M006 TUI
presentation audit, section 12.

The sidebar consumes the canonical session projection's bounded durable-run,
worktree, and group summaries. It shows concurrent child status, stable run
identity, agent, branch/worktree, result commit, and attention state without
loading transcripts or logs. Reconnect and resync replace the same projection
state, so the TUI does not maintain a second run tree. Detailed worktree
inspection and cleanup continue through the existing authorized commands.

### The session checkout surface (M006, agent-workstream-blackboard)

The session dialog answers *where a session runs*. Each row carries the
checkout the session is bound to: a CodeGG-managed checkout's **branch**, or
`root` for the project's own working tree, and a `⚠` when the checkout
needs an operator — an *orphaned* record with a `git_error` health is the
shape a failed `git worktree add` leaves. A fork's row names the session it
came from, by title: the parent's id is a fact the user cannot use.

The checkout facts arrive with the session list. `start_reload_sessions`
issues `CoreRequest::ManagedWorktreeList` alongside the session list, and the
completion carries a map keyed by the **checkout's path** — a session's
`directory` is the join key, because a launch binds the session's directory
to the checkout's path. A failure to list the checkouts is not a failure of
the session list: the sessions are still shown, they just carry no
annotation.

Three actions place a session in a checkout. They are keys on the session
dialog, and the hint line advertises all three:

| Key | Action |
|---|---|
| `n` | A new session in a **new** managed checkout. |
| `w` | A new session in the selected session's **existing** checkout. |
| `F` | A fork of the selected session into a **new** managed checkout. |

Starting a session in an existing linked worktree must not create another
one, so the reuse path names the checkout. When the selected session runs in
the project's root there is no checkout to reuse, and the action says so
rather than quietly allocating one.

The lowercase `f` is untouched: it is the pre-existing plain fork, which
copies history into the parent's workspace. `F` is a different act — a fork
into an isolated checkout — and neither meaning may take the other's key.

A **new** session stays cheap and default. Nothing in the ordinary
new-session path allocates a checkout, and no prompt forces one; a checkout
is allocated only when the user asks for it by name.

The launch runs as a registered background task and reports itself in a
toast when it lands. The dialog stays open while it runs: closing the
dialog cancels the task that reports it, so the result would be lost.


`/files` opens a **navigator** box over the workspace root, and `Files` is a
hosted panel so the same box docks into the side column with `Shift+L`. It is
one implementation: the box, the hosted panel, and the editor-side Ctrl+T
pane all read the *same* navigation, so a fix in one is a fix in all three.

### The `/files` navigator: the ownership split

`App::file_tree_state` is the single **authority** for the navigator's tree
*structure*: its nodes, its expansion set, its scope, its selection and its
pending cursor. A surface may hold a read-only `FileTreeStructure` of that
structure — a distinct type, so a surface structurally cannot hold a
field it might mutate — and may not hold a second mutable copy of it.

The authority also owns the **Ctrl+T tree pane's** own state, because that
pane *is* this value's surface: the pane's live filter, its insert mode, its
scroll offset and its measured viewport. Every *other* surface owns its own:
the `/files` box keeps a **box-local** filter, its own insert mode and its own
scroll offset, and pages against its **own** measured viewport height. Two
filters and two scroll offsets, one structure, one selection.

The selection is a **path**, not an index, so it does not depend on a filter
or on two copies agreeing about a row number. Every verb is a path-bearing
intent — `FilesDescend`, `FilesAscend`, `FilesSelect` — resolved against the
authority by `commands::file_tree`. `h` resolves "the parent of this row"
against the **unfiltered** row set, because that is a structural question and
the surface's own filtered view cannot answer it.

The structure is **already flattened**: `FileTreeState` owns the one row
vocabulary — the flatten of the listing and the pane's own filter over it —
and rebuilds it when its revision moves, so `structure()` hands each surface
the *unfiltered* rows and no surface re-derives the tree. The `/files` box
narrows that copy with its own filter and **does not re-flatten**: it caches
its filtered rows against `(view revision, filter)` and the render path reads
the cached slice. A box that flattened the tree itself would be a second
producer of the rows, and the two surfaces' filters would drift apart by
construction.

The structure reaches every mounted surface through one refresh, in
`App::render`, ahead of the tree pane, the side panel and the modal dialog.
The refresh is gated on `FileTreeState::revision`, which every
render-changing mutation bumps: an unchanged frame costs no copy, and a
mutation cannot be forgotten — which is exactly how the listing mirror used to
go stale. The refresh reaches the **docked** panel as well as the modal box,
through a typed seam on the panel host: a docked box is owned by the panel
host, not by the focus manager, and a refresh that only knew about the modal
stack left the docked panel showing a frozen copy of the tree.

| Key | Meaning |
|---|---|
| `j` / `k`, `↓` / `↑` | move the cursor |
| `Ctrl+d` / `Ctrl+u` | page down / page up — two thirds of the box's viewport |
| `Enter` | **toggle**: a directory opens when closed and closes when open, and the **cursor never moves**; a file is opened in the editor. Stepping in and out are `l` and `h` |
| `l` / `→` | **peek into** that directory: a closed folder opens in place and the **cursor stays on the folder**; an open one is entered. On a **file** it opens the file — the key is never dead |
| `h` / `←` | **close** the open directory the cursor is on, wherever it is; otherwise **up one level**: from inside a directory, to its parent row; from a top-level row, the scope slides up one level |
| `i` | type a **filter** into the pane — the rows narrow as you type |
| `n` | **new file**: start an inline file input by the icon inside the selected directory (the selected file's parent, or the scope when nothing is selected) |
| `d` | **new directory**: start an inline directory input at the same insertion point |
| `r` | **rename** the selected row inline: the name field replaces the row by its icon |
| `u` | **undo** the last daemon-journaled rename in this workspace |
| `Shift+U` | **redo** the last undone rename in this workspace |
| `Shift+D` | **duplicate** the selected row in its directory |
| `Shift+C` | **copy name** to the clipboard and mark the selected row as the paste source |
| `Shift+P` | **paste** the marked source into the selected directory |
| `Delete` | **trash** the selected row: confirmed, recoverable, and undoable |
| `Shift+Delete` | **delete permanently**: confirmed as not recoverable and never undoable |
| `Ctrl+r` | **refresh**: re-walk the current root |
| `Esc` | leave insert mode, **keeping the filter**; cancel an inline create or rename; in Normal mode, clear it |
| `q` | close the **box** — in the side panel it does **nothing** |
| `Shift+Q` | close the box; **leave** the side panel |

The **inline name field** is one shared piece of state — `FileTreeState::inline_edit`
with `InlineEditKind::{NewFile, NewDirectory, Rename}` — so the modal box and the
docked panel draw and edit the same field. The tree pane renders it through
`components::file_tree::inline_edit_line`, the box through
`components::dialogs::files`; both draw it by the file/folder icon: a create field
sits as the first child row of the selected directory (or the scope root), and a
rename field replaces the row's name in place. While a field is open it owns
**every** key before paging, the filter and the normal verbs: printable characters
(space included) edit the name, `Backspace` deletes, `Enter` submits and `Esc`
cancels. A blank `Enter` or `Esc` removes the field without issuing a request — a
blank rename never deletes the row — and an unchanged rename cancels the same way.
Local shape checks (`.`/`..`, `/` or backslash, control characters) warn and keep
the field open; every other rule is the daemon's.

**Submitting is a daemon request, never a local filesystem call.** `Enter` emits a
`CoreRequest::WorkspaceFileMutation` with a fresh request id through
`commands::file_tree::request_workspace_file_request`, fenced by
`FileMutationFence` (serial, request id and workspace root); a stale or foreign
completion is dropped. A completed result refreshes the listing through the one
rebuild and selects the returned workspace-relative path; a refusal or transport
error shows the daemon's message (and relative path, never an absolute daemon
path) through the toast path and leaves the listing in place. With no attached
core client the command warns instead of falling back; an older daemon answers
`Unsupported` and that refusal is reported the same way. `u` and `Shift+U` always
send `WorkspaceFileUndo` / `WorkspaceFileRedo` and mirror the daemon result's
`undo_available` / `redo_available` rather than predicting them locally. The
journal is daemon-owned and in-memory: at most `MAX_WORKSPACE_FILE_UNDO_DEPTH`
(32) entries per `(project_id, workspace_id)`, cleared when the workspace is
archived or the daemon restarts, and a successful mutation clears the redo branch.
`scripts/check_tui_files_no_local_fs.py` proves the files-panel modules contain no
local filesystem mutation call.

**Duplicate, copy/paste, and delete are daemon mutations, never local calls.**
`Shift+D` emits `WorkspaceFileOperationDto::Duplicate { from }`; `Shift+C` writes the
selected row's basename to the system clipboard through the existing `arboard`
path and records the selected workspace-relative path in
`FileTreeState::paste_source` (presentation state only — a clipboard failure
shows an informational toast and still marks the source). `Shift+P` resolves the
target from the selection (a directory is itself, a file's parent, none means
the current scope root) and emits `Copy { from, into_directory }`; with no
marked source it is a no-op with no request, and a completed paste keeps the
source so repeated pastes work. `Delete` and `Shift+Delete` open the shared
`Dialog::Confirm` dialog through `push_dialog`: the pending payload
(`DialogState::pending_workspace_file_delete`) names the kind, row, workspace
and root, and `TuiMsg::ConfirmResult(Some(true))` re-validates the live
selection and workspace before sending `MoveToTrash` or `DeletePermanent`.
Cancel sends nothing; a changed selection or workspace cancels with a warning
instead of acting on the new target. `Delete` is recoverable through the
daemon journal (`u` / `Shift+U` restore/redo through the recorded trash
identity while the daemon runs); `Shift+Delete` is confirmed as not
recoverable and never enters undo/redo. Completions refresh the listing and
select the returned workspace-relative path; completions report trash undo
availability, permanent deletion and ignore-append targets, while undo/redo
completions stay silent even when the journaled operation echoes
`MoveToTrash`. `paste_source` lives only in memory and is cleared on a
workspace-root change, project reset, or app restart. A completed trash or
permanent delete clears a matching source or descendant; a completed rename
remaps it, including descendants. Undo reverses a rename remap and preserves a
restored trash source; redo applies the forward rename or clears a trashed
source again. Refused and stale completions leave it unchanged. Reconciliation
is textual presentation state only: the daemon still validates every `Shift+P`
source, and a refusal reports the daemon's own message and relative path, never
an absolute path. Duplicate and copy completions report through the refreshed
selection.

**The files panel's space menu publishes its own nested submenus.** The tree
pane and the docked Files panel share `files_space_entries`,
`files_submenu_entries` and `handle_files_space_menu_key`: root `p` (`path`)
opens `f` (copy full path) / `r` (copy relative path), and root `g` (`git`)
opens `i` (add to `.gitignore`) / `e` (add to `.git/info/exclude`). Entries
that need a selected non-root row are disabled rather than hidden; full-path
copy also requires a bound workspace root (`files_bound_workspace_root`), so an
unbound surface disables only `f` and keeps `r`. `p`/`g` push onto
`SpaceMenuState::submenu_path` (title `space p` / `space g`); a leaf runs and
closes the menu, a disabled entry closes it without acting, `Esc` closes it
before any other Escape handling, and retargeting to another panel recomputes
the root entries and clears the submenu path. `AppendIgnore` resolves the
repository's `info/exclude` from the daemon's binding; the client never sends a
gitdir path. Clipboard writes are presentation only; the full path is composed
from the bound display root plus the relative path. Path and name copies report
their result or clipboard unavailability through informational status toasts.

`h` closes the **open** directory the cursor is on, at every depth and in every
scope, and that check comes first. A scoped pane's top-level row used to slide
the scope away instead, so a folder opened there had no gesture left to close
it, and a nested folder closed its parent rather than itself. A row that is not
an open directory keeps the older meaning: up one level.

`Enter` and `l` are **one** verb. `Enter` used to reveal a directory's contents
in place and leave the cursor alone, which at the listing window's edge
expanded a directory that has no children in the listing — an "empty
directory" rather than a move. Both now open the directory in place and keep
the cursor on it, both step into it when it is already open, and both slide the
scope when the directory's children fall outside the daemon's three-level
listing window.

**Opening a folder is not a move.** The rows an opening adds sit *below* the
folder's own row, so the row the cursor is on is the same row before and after.
The cursor used to step into the first child, which dropped the selection a
row every time a folder opened and made the folder the user was aiming at
impossible to come back to. `FileTreeState::expand_in_place` therefore opens
the directory and leaves the selection alone; `FileTreeState::enter_directory`
is the *other* verb, the one that steps in, and `l` reaches it only when the
directory is already open. The scope slide is the same story: the relist lands
with the directory open in the new scope, and the pending cursor names the
**directory** rather than its first child.

The slide lands on the directory's **grandparent**, not its parent: the
grandparent is the *shallowest* scope in which the directory's children fit
back inside the window, so the user keeps the widest context — the directory's
parent stays visible beside the directory's siblings. The workspace root never
changes: the scope is a view carried in the listing request's prefix, not a
working directory.

A slide also has to **open the chain down to the directory**. In the new scope
the directory's *ancestors* are the rows, and they arrive collapsed — so
expanding only the target leaves the row the user pressed `l` on off screen:
the pane has changed scope and shown nothing new, which is the same "empty
directory" symptom the slide exists to remove.
`FileTreeState::expand_ancestors_of` opens the chain between the new scope and
the directory, and the directory is expanded with it.

The listing's **depth window is not a truncation**. The walker stops at three
levels because that is the shape of one request, not because entries were lost,
and the panel slides around it — so the panel does not report it as a cut
listing. Every other bound (the node budget, the examined-entry budget, the
wire budget) hides entries the panel genuinely cannot show, and those are still
reported.

The box's own hotkey row is gone. The row above the composer carries the
panel's keymap, and a second copy at the bottom of the panel was noise.

**`l` peeks; it does not re-root.** A closed directory whose children are still
inside the listing window opens **in place** and the cursor **stays on the
directory**, so the parent and the siblings stay on screen and the reader can
see where they are. An open one is stepped into instead, the cursor landing on
its first child. Only a directory at the window's edge — the daemon's listing
reaches three levels — slides the scope to the directory's **grandparent**,
where the children fit back inside the window; the directory opens there and
the cursor stays on it. `h` is the mirror: it closes the open directory the
cursor is on, wherever it is, and the cursor stays on it; from a row that is
not an open directory it moves the cursor to the parent row and collapses that
directory; from a top-level row it slides the scope up one level, with the old
scope root expanded in the new scope. The pair reads as a horizontal Helix
motion — `l` goes right (deeper), `h` goes left (shallower).

The **scope** therefore carries the absolute depth while the **indent** stays
relative to it (`FileTreeState::display_depth`), so a deep scope does not
flatten into a wall of guides; the breadcrumb in the title is what says how
deep the reader is.

That also means the pane has **one** keyboard axis for scope
(`FileTreeState::root_history`, whose last entry is the current root) rather
than a prefix field and an expansion set that can disagree. `h` walks back out
along the way it came; a jump outside the current root resets the chain,
because a chain claiming the pane arrived from a directory it never listed
would make `h` go somewhere unpredictable.

Re-rooting is a **daemon round-trip**, not a local filter. The scope travels
as `WorkspaceDirectoryListRequestDto::prefix`, the daemon walks that subtree
with the same bounded walker, and the echoed prefix is checked against the
one the request asked for — `l` twice in quick succession issues two requests
whose generations may both still be current, and only the scope says which
answered. Filtering the already-loaded listing would have been free, and
wrong: it would silently drop everything the original walk hit its bounds on
and present the remainder as if it were the directory.

Three rules keep this a navigator rather than a second document surface:

1. **The box holds no file text and performs no reads.** The listing arrives
   as daemon-origin metadata; `Ctrl+r` emits `TuiMsg::FilesRefresh` and the
   command layer owns the async daemon round-trip. Rendering never touches
   the filesystem.
2. **Opening a row is an intent, not an attachment.** `Enter` on a file emits
   `TuiMsg::FilesOpenSelected { path }`, handled in `App::process_msg` by
   calling `open_editor` — the same seam `/open` and the Ctrl+T pane use, so
   lexical validation and daemon authorization are not restated here. Only a
   *file* emits an intent; a directory has no document to open. Re-rooting is
   an intent for the same reason: `l`/`h` emit `TuiMsg::FilesDescend` /
   `TuiMsg::FilesAscend` rather than mutating the box's own copy.
3. **A widget cannot reach `App` from `render`, so the box holds a copy of the
   shared state**, seeded from `App::file_tree_state` at open time — which is
   why `/files` resumes where a previous browse left off — and re-synced from
   the generation-guarded completion in `commands::file_tree::apply_listing`.
   The copy is made only when a box is actually mounted.

Authority is unchanged from the Ctrl+T pane: the listing request and the
open both resolve the tab binding through `App::project_execution_context()`,
never `session_state.project_dir` or the process cwd — and the listing
itself is enumerated on the daemon host, never the TUI host. Files opened
from `/files` are therefore `DocumentScope::Workspace`, and the editor's
`[project]` badge is the honest reading.

#### Depth is display arithmetic

`TreeNode::depth` counts from **the walk's own root**, and
`walk_directory(&root.join(prefix), prefix, ..)` gives a subtree walk a fresh
count. A scoped listing's top-level rows therefore have the same depth as
workspace-root top-level rows. That is expected: the indent describes the
listing **relative to its current scope**; the title breadcrumb carries the
absolute path.

`FileTreeState::display_depth` clamps the relative `row.depth` to
`MAX_INDENT_DEPTH`. It deliberately does not add the scope's workspace depth:
doing so would make deeper scopes flatten against the indent cap. It is a read:
it touches no expansion, no selection and no scroll, which keeps display
arithmetic out of navigation.

`FileTreeState::indent_for` pairs that depth with last-ness (`└─` over `├─`) in
one place, because both renderers need them together. Last-ness reads the
**immediately next** row: deeper means the row has children still coming,
same-or-shallower means it was the last entry in its directory. The rows are a
pre-order flattening, so that is the whole question — and testing the rest of
the slice instead would close every level at once.

`file_icons::tree_indent` turns the pair into glyphs and sizes them. Box drawing
only (`│` `├` `─` `└`, all BMP), deliberately **not** behind `CODEGG_FILE_ICONS`:
"which directory does this row belong to" cannot depend on a patched font the
user may not have, so `plain` and `nerd` render the same hierarchy. When the
column is too narrow, levels are dropped from the outside in — the guide to the
immediate parent is what tells a reader what the row belongs to, so that is the
part that survives — and the guide goes away entirely before the name does. The
name is content; the guide is orientation.

Both renderers call that one function. They used to carry their own
`"  ".repeat(row.depth.min(8))` and their own private `MAX_INDENT_DEPTH`, which
is how the box and the pane came to draw different ladders for one tree.

The box's title is a **breadcrumb** — `workspace › src › tui` — for the same
reason. The flat `Files · crates/codegg-tui/src (n shown)` carried the same information and
hid which component `h` steps back through, so stepping out looked arbitrary.

### Workspace change awareness (M004, ADR-0102)

Uncommitted changes are a **daemon read, painted by the TUI**. The TUI never
runs `git`, never calls `egggit`, never reads `.git` and never computes a diff
for this highlighting. The only source is `CoreRequest::GitRead` with
`GitReadOperationDto::WorkspaceChanges` and `workspace_id: Some(id)` — the
existing `DirectProject` + `GitRead` authorization, with additive request JSON
(`workspace_id` is omitted when absent, so Status/Diff/Branches requests are
unchanged). The daemon resolves the named workspace from the durable project
binding and its git root, merges `egggit::status_v2::rich_repo_status`
(staged/unstaged/untracked/conflicted) with
`egggit::diff::changed_line_ranges`, converts repository paths into
workspace-root-relative paths (excluding anything outside the workspace), and
returns `GitReadResultDto::WorkspaceChanges(GitWorkspaceChangesDto)`: bounded
`GitWorkspaceChangedFileDto` rows with `kind`, inclusive 1-based `line_ranges`,
`line_ranges_total` and `line_ranges_truncated`, plus `total_files`, `truncated`
and the weakest consistency class. Kind precedence is Deleted > Renamed/Copied
> Modified > Added/untracked; untracked text files get a bounded prefix scan
(64 KiB / 4096 lines, binary or over-bound → no ranges with
`line_ranges_truncated = true`). Bounds are `MAX_GIT_READ_ROWS` file rows,
`MAX_GIT_CHANGED_LINE_RANGES_PER_FILE` (256) and `MAX_GIT_CHANGED_LINE_RANGES`
(4096); no patch text or absolute daemon path is returned. An absent, unknown
or wrong-project workspace is a typed refusal (`git_read_workspace_required` /
`git_read_not_found`), never a fallback to another workspace.

**TUI state and fencing.** `app/state/workspace_changes.rs::WorkspaceChangesState`
is keyed on `(project_id, workspace_id)` with a generation fence, an in-flight
reservation, a monotonic `revision` and `files: BTreeMap<String,
WorkspaceChangedFile>`. A successful `apply_response` replaces both `files`
and the derived strict `directories` set **wholesale** — an empty answer clears
every highlight — normalizes workspace-relative paths (absolute, `..` or
malformed paths are dropped) and sorts/merges valid ranges. A failed apply
keeps the previous projection and records `last_error` quietly; it never
crashes the panel and never falls back to local git. A same-key request in
flight coalesces, a key change or `reset()` clears both sets and bumps the
generation, and a late answer for another generation or workspace is dropped.
`reset()` runs on shutdown, state reset and bootstrap identity bind; both tab
switches (`project_session::switch_active_tab`, `commands/project_picker::switch_active_tab`)
reset the state.

**One request path and its triggers.** `commands/workspace_changes.rs`
(`refresh`/`refresh_at`) builds request id `workspace-changes-{generation}`,
spawns a registered `TuiTaskKind::FileTree` task (`"workspace_changes"`) scoped
to the active tab, and maps the completion into
`TuiCommand::WorkspaceChangesLoaded` → `apply_loaded`; a spawn failure releases
the reservation. With no project binding, command channel or core client it
clears/keeps state quietly rather than probing locally. Every trigger shares
that path: opening the files box (`open_file_picker`, which also adopts the
changes), `TuiMsg::FilesRefresh` (`Ctrl+r` and the space refresh), showing the
tree pane (`toggle_tree`), completing a workspace file mutation, tree focus
entry and leaving it to the active editor (`set_focus`), focusing the docked
`Files` panel (`focus_panel` / `focus_panel_at`), blurring a panel back to the
editor view (`blur_panel`), opening an editor document and a successful Save
completion (`apply_editor_opened`, `apply_editor_operation_finished`).

The **bounded tick** reuses the existing idle-loop animation interval, with no
second timer: `commands::workspace_changes::tick_interval` returns
`Some(WORKSPACE_CHANGES_REFRESH_INTERVAL)` (1000 ms) only when the active tab
has a bound `(project_id, workspace_id)` **and** a projection-bearing surface
is open — a visible tree pane, an editor path, `Dialog::Files`, or a visible
docked `SidePanelId::Files` on any placement — and `None` otherwise.
`animation_interval` feeds the existing cadence; the event-loop tick calls
`service_refresh`, whose `refresh_due` gate throttles to one request per
interval and never overlaps an in-flight read. Explicit triggers bypass the
throttle but still coalesce per in-flight workspace key.

**Highlighting is foreground-only and one token.** `Theme.changed`
(`theme.rs`) is the single colour: semantic themes project it from
`diff.modified` (`theme_projection.rs`), and the legacy `ThemeData::to_theme`
palettes derive it from their warning amber. File rows and strict ancestor
directory rows use it for the name (and icon) foreground in both files-panel
surfaces — `FileTreeView::with_changes` for the `Ctrl+T` pane and
`FilesDialog::adopt_changes` for the modal `/files` box and the docked hosted
`Files` panel, both fed through `App::refresh_file_tree_surfaces` keyed on the
projection revision. A selected changed row keeps its `selection` background
and BOLD weight with only the foreground changed; clean and unlisted rows keep
their existing style. In the editor, `EditorWidget.changed_lines` (from
`WorkspaceChangesState::ranges_for(path)`) recolours **only the numeric gutter
cell** — the line number including its trailing padding space — of lines
covered by a range, using `theme.changed`; the gutter marker cell, the
current-line background/weight, the document text and clean or empty-projection
rows render byte-identically to before, and the gutter width does not jitter.
Unsaved buffer edits are never diffed locally: the gutter reflects the last
daemon answer and refreshes on save; a commit or revert clears the highlight on
the next successful refresh because each answer replaces wholesale. Truncation
flags are reported honestly (`truncated`, `line_ranges_truncated`) and do not
drop the entries the daemon included; an older daemon refusing the unknown
operation degrades to no highlight with no local fallback.

### Git panel and commit-message editor (GP002, ADR-0107)

`Dialog::Git` hosts the Git box (`components/dialogs/git.rs::GitDialog`) and
contributes `SidePanelId::Git` to the panel registry through the `dialog_map!`
arm `Git: Dialog::Git => Dialog::Git => Some(SidePanelId::Git)`.
`SidePanelId::Git` is a hosted full panel (title `GIT`, config key `git`, hint
`changes · commit`). Every fact and mutation is daemon-owned: the panel never
runs `git` or reads `.git`; `commands/git_panel.rs` issues
`CoreRequest::GitRead`, `GitStage`, `GitCommit`, `GitPush` and
`GitCommitMessageGenerate`, and applies their completion commands.

**State and fencing.** `app/state/git_panel.rs::GitPanelState` is keyed on
`(project_id, workspace_id)` with monotonic generations for Changes, History,
staging, generation and notice. It retains no buffer text;
`GitPanelDisplay` (`commands/git_panel.rs::compute_display`) is a bounded
per-frame projection (500-row Changes ceiling, 200-row History ceiling, 4 KiB /
6-row / 120-char commit preview, 240-char notice, 8 KiB pending commit
candidate). `GIT_PANEL_REFRESH_INTERVAL` (1000 ms) drives the bounded tick
while a Git box or docked panel is visible; `GIT_COMMIT_DEBOUNCE` (2000 ms)
arms one generation-fenced request only after a refresh shows the staged set
changed, never on the first baseline load. Stale completions are dropped by
generation, and a sync-key change resets projections while counters stay
monotonic.

**Changes and History.** `GitDialog` lists collapsible Tracked/Untracked groups:
`j/k`, `g/G` (and arrows/Home/End) move, `←`/`→` fold and unfold (`h` stays
History), `Enter`/Space toggles the selected row or whole group through
`GitStage`, `d` opens the selected file's diff or the all-changes browser,
`c` opens the commit confirm overlay, `r` refreshes, `Tab` activates the pending generated message
and opens the Preview overlay (`Enter` commits, `e` edits, `q` backs out), `n`
blanks the message, `e`/`i` focuses the commit editor in Insert mode, `p` opens
the push-choice overlay (Normal, SetUpstream, ForceWithLease, PullRequest;
nothing is pushed until Enter), `m` opens `/models` in
`ModelTarget::CommitMessage` mode, and `q`/Esc closes the overlay or box. The
History view lists commits with `j/k`, toggles a local graph glyph column with
`t`, returns to Changes with `c`, refreshes with `h` or `r`, and opens the
commit diff with `Enter` or `d`.
`GitPushChoice::PullRequest` dispatches the push and reports that PR automation
is unavailable; it opens no PR.

**Commit-message editor.** The message is a daemon-owned document under
`DocumentScope::CommitMessage` at `COMMIT_MESSAGE_VIRTUAL_PATH`
(`COMMIT_EDITMSG`), opened through the standard `DocumentController` path rather
than a tab-local string. One `FileTab` (`FileTabId::new(COMMIT_EDITMSG,
CommitMessage)`) is reused: closing it parks the `EditorState` with its daemon
attachment and undo history in `GitPanelState::retained_commit_editor`, and
`e`/`i`/`n` take it back without a second daemon open. `:w` shows the no-op
notice `Commit message is not saved to disk; it stays with this tab` and starts
no save; `:q`/`:wq` close the view into retained state without closing the
daemon document. `apply_editor_opened` routes commit-scope completions to
`git_panel::after_commit_document_opened`, including a completion that lands
after the tab closed (found by generation through
`App::editor_state_for_generation`). A generated candidate is applied only when
Tab activates it, as one whole-document undoable `TextTransaction`
(`replace_in_state`); `n` blanks the document the same way. The commit request
reads the current buffer snapshot (or a queued activation when the document is
not materialised yet) plus checked paths (`Some(paths)` when non-empty, else
`None`); the daemon refuses an empty message with
`git_commit_invalid_message`. The footer shows the actual model/reasoning labels
via `GitPanelState::display_labels`; the panel's commit-model pick lives only in
panel state and never mutates the session model or its durable selection.

### Editable split diff and read-only diff browsers (GP003, ADR-0107)

`commands/diff_viewer.rs::open_diff` routes the Git panel's `d` and History
`Enter`/`d`: a working-tree file opens in `Route::Editor` with an editable
split, while the aggregate change set, a commit and a commit file open as
read-only browsers in the hosted `SidePanelId::Diff` panel. The daemon
`GitDiff` request carries `path`/`commit`/`staged`; `apply_diff_finished`
fences stale completions by request id (`DiffViewState::take_request`) and by
the editor generation/path/scope for working files.

**Editable split.** `app/state/diff_view.rs::EditableSplit` is App-owned and
holds only the baseline (`old_content`) and the computed changed ranges —
never live text. The right pane is the standard editor route:
`render_editor_view` draws `components/diff.rs::render_baseline_pane` on the
left, a separator and `EditorWidget` on the right over the same
`DocumentSnapshot`. `EditableSplit::apply_result` records `old_changed` and
`new_changed`, and `EditableSplit::refresh_changed` recomputes the live ranges
from the baseline and the snapshot text, memoized by `DocumentRevision`.
`DiffViewState::editable_split_active` requires the open document's path, scope
and generation to match. Edits go through `handle_editor_key` and
`DocumentController::apply_local`, and save through `save_editor`, so the file
keeps dirty/conflict semantics. In Normal mode, Esc closes the split and
returns to the Git panel (`GitDiffReturnToPanel`); in Insert mode, Esc remains
the mode step. The split hides the file tree.

**Read-only browsers.** `components/dialogs/diff.rs::DiffBrowserDialog` uses
`DiffViewer::from_patch` per file for aggregate and commit diffs, shows binary
notices, applies a single-file `DiffViewer` directly, and renders a
`from_message` state for empty/error answers. Its Esc returns to the Git panel
through `TuiMsg::GitDiffReturnToPanel`, clearing the hosted Diff content and
focusing Git or reopening the Git box.

### `/git` and `/panels` wiring (GP004, ADR-0107)

`BuiltinSlashAction::Git` dispatches through
`App::dispatch_frontend_action(FrontendAction::OpenGitPanel, argument)`;
`frontend_action.rs::FrontendAction::OpenGitPanel` is a `NonMutating`
`FrontendEffect` serving all eight `("git", …)` forms (`""`, `changes`,
`history`, `diff`, `stage`, `unstage`, `commit`, `push`).
`commands/git_panel.rs::dispatch_git` splits the form through
`command_route::split_form("git", argument)`: bare and `changes`/`history` open
`Dialog::Git` and choose `GitPanelView`, `diff` calls
`commands/diff_viewer.rs::open_diff`, `stage`/`unstage` require a path and call
`toggle_stage` from the Changes view, and `commit`/`push` open the panel with
`GitPanelOverlay::CommitPreview` or `GitPanelOverlay::PushOptions`.
`GitPanelOverlay` is an App-owned one-shot request in `GitPanelState`; the next
frame's `App::refresh_git_surfaces` takes it and passes it to `GitDialog::adopt`,
which opens the dialog's existing `Overlay::Confirm` or `Overlay::Push` box, so
commit and push still wait for their normal confirmation. Missing paths and
extra arguments leave the panel open with a usage notice and issue no daemon
mutation. The panel is also in `SidePanelId::ALL`: `/panels` lists and selects
`SidePanelId::Git`, and `commands/panels.rs::open_panel_box` opens `Dialog::Git`
with `PanelFill::Filled` so selection docks the same box without a modal overlay.

### Debug panel and `/debug` (DBG002, ADR-0108)

`Dialog::Debug` hosts the Debug box (`components/dialogs/debug.rs::DebugDialog`)
and contributes `SidePanelId::Debug` through the `dialog_map!` arm
`Debug: Dialog::Debug => Dialog::Debug => Some(SidePanelId::Debug)`.
`SidePanelId::Debug` is a hosted full panel in `SidePanelId::ALL` (label
`Debug`, title `DEBUG`, config key `debug`, manager hint
`sessions · breakpoints`). `/panels` lists and selects it, and
`commands/panels.rs::open_panel_box` opens `Dialog::Debug` with
`PanelFill::Filled` so selection docks the same box without a modal overlay.
`App::refresh_debug_surfaces` (`app/render.rs`) adopts the cached
`DebugPanelState` into the modal and hosted dialog on every frame; the render
path performs no I/O.

**Authority and fencing.** Every debuggee fact, breakpoint and session
transition is daemon-owned. `app/state/debug_panel.rs::DebugPanelState` is keyed
on `(project_id, workspace_id)` via `sync_scope`; `commands/debug_panel.rs::issue_operation`
builds `DebugRequestDto { project_id, workspace_id, operation }` and chooses
`CoreRequest::DebugControl` when `operation.is_control()` holds and
`CoreRequest::DebugRead` otherwise. Responses arrive as
`CoreResponse::Debug` → `TuiCommand::DebugLoaded` and are applied only when
request id and scope generation are current (`begin_request`, `apply_loaded`,
`request_failed`). The TUI never spawns an adapter and never synthesizes
debuggee state. A failed request preserves the last snapshot and sets a bounded
notice naming the error code (`format_debug_error`); a daemon-terminated session
clears the active session and returns the panel to the launcher with the reason.
`DEBUG_PANEL_REFRESH_INTERVAL` drives `tick_interval`/`service_refresh` while
`surface_open` (modal, mounted dialog or visible hosted panel) and nothing is
pending; focusing the panel calls `on_panel_focused`.

**`/debug` wiring.** `BuiltinSlashAction::Debug` dispatches through
`App::dispatch_frontend_action(FrontendAction::OpenDebugPanel, argument)`;
`OpenDebugPanel` is a `NonMutating` `FrontendEffect` mapping all 18
`("debug", form)` pairs (`""`, `launch`, `attach`, `sessions`, `continue`,
`pause`, `next`, `step-in`, `step-out`, `stop`, `breakpoints`, `threads`,
`stack`, `variables`, `watch`, `console`, `adapters`, `configs`).
`commands/debug_panel.rs::dispatch_debug` splits the form through
`command_route::split_form("debug", argument)`; every form opens the dialog
first, an invalid form or argument leaves it open with a usage/refusal notice,
and no form mutates state without a daemon request. `launch`/`attach` resolve
the optional label from the daemon's `ConfigurationList` before requesting
`SessionLaunch`/`SessionAttach`; `breakpoints [file] [line]` requests
`BreakpointsGet` or, when the daemon cache is loaded, `SetBreakpoints`;
`watch <expr>` and `console [command]` issue `Evaluate` or `ConsoleInput`.

**Dialog keys and states.** `DebugDialog::adopt` copies only the bounded
daemon-owned projections (breakpoints, sessions, configurations, active session,
threads, frames, scopes, variables, console, watches, selected ids, notice) and
preserves a launcher picker while no session is active. The launcher lists
stored breakpoints, sessions and four actions: New Session opens the
configuration picker (`ConfigurationList`), Edit debug.json opens
`.codegg/debug.json` through the project-document path, Debugger Docs sets a
notice naming `docs/debug.md`, and Debugger Extensions toggles the adapter list
(`AdapterList`). The picker moves with `j`/`k`, launches with `Enter`
(`DebugPanelLaunch`), backs out with `Esc`/`q`, and refreshes with `r`. With an
active session, `c`/`p`/`n`/`i`/`o`/`s` request the matching
`DebugControlActionDto` or stop; `w` and `:` open bounded watch and console
prompts; `d` removes the highlighted watch; `Tab`/`BackTab` cycle
Threads/Call Stack/Variables/Watches/Console; `j`/`k` move; `Enter` selects a
thread or frame; `r` refreshes; `q` closes. `dialog_esc_disposition` is
`PreserveInsert` while a picker or prompt is open and `CloseInNormal`
otherwise; `handles_tab` is true; `keymap_hint_line` publishes the active verbs.
The console renders a bounded tail (eight rows plus an earlier-line count) and
scrolls one row per `k`/`j`; empty sections name what is missing.

**Editor gutter and F9.** Normal-mode `F9` in `commands/editor.rs::handle_editor_key`
sets and immediately drains `EditorPendingEffect::ToggleBreakpoint`, calling
`commands/debug_panel.rs::toggle_editor_breakpoint`; Insert-mode `F9` keeps
`request_editor_semantic_tokens`. The toggle refuses non-`DocumentScope::Workspace`
documents, missing paths and missing lines with an editor notice; otherwise it
toggles the cursor line against the cached daemon breakpoint set, first issuing
`BreakpointsGet` with a pending set-breakpoint when the cache is stale, then
`SetBreakpoints` with the resulting line set. `app/render.rs::render_editor_view`
derives `EditorWidget::breakpoints` from `DebugPanelState::breakpoint_lines` and
`EditorWidget::execution_line` only when the active daemon session is `Stopped`
and its `source_path` equals the open document's path. Gutter precedence is
execution `▶` (`theme.warning`) > breakpoint `●` (`theme.error`) > diagnostic
marker; the execution row takes `theme.selection` unless it is the current line,
the current line keeps `alternate_bg`, and changed line numbers keep
`theme.changed`.

### Swappable side panel (`crates/codegg-tui/src/panels/`)

The panel column is a **panel host**, not a widget chosen by an `if` in the render
path. `SidePanelHost` (`crates/codegg-tui/src/panels/mod.rs`) owns three pieces of state: which
edge each panel is docked to, which edge the keyboard gestures act on
(`selected`), and whether that edge's panel holds focus.

#### Edges and slots

`PanelPlacement` is `{Right, Left, Bottom}`, with **`Right` the default** — the
layout that shipped first, so a user with no stored preference sees no change.
`Bottom` is a full-width row beneath the main input box.

`SidePanelHost` holds **one `PanelSlot` per edge**, and a slot is
`{panel, visible, history}`. Panel *state* stays keyed by `SidePanelId` (one
`ChatPanel`, one `SessionPanel`, …); the slot only records which edge is
showing which id. That split is what lets a panel move between edges without
losing its cursor, filter or scroll: the state travels with the id.

`visible` is **per-slot, not a global flag**. The whole point of a swap is that
the edge a panel left and the edge it arrived at can be in *different* states
at the same time — one up, one collapsed. A shared bool would collapse both or
neither. `ui_state.sidebar_visible` survives only as a derived mirror of
`any_visible()`, because the session manifest persists a sidebar-visibility
preference that predates placements; **no behavior branches on it**, since a
read there silently answers a coarser question than "which edge is up".

#### The swap

`SidePanelHost::dock(id, target)` is the only way a panel changes edges, and it
**moves** rather than copies. A panel is therefore never loaded on two edges at
once, which is what stops one widget state rendering twice.

The edge being vacated pushes its current state onto its own bounded history
(`PANEL_HISTORY_DEPTH`, 3 — a convenience memory, not an undo stack) and then
**restores** what it remembers, collapsed-ness included. An edge with an empty
history restores to collapsed, which is the honest answer: nothing was there
before, so there is nothing to bring back.

So `/chat` then `Shift+H` with the chat panel on the right *walks it left*, and
the right column comes back to whatever it was — the session panel if that was
up, collapsed if the user had put it away. Re-docking a panel to the edge it is
already on is a no-op rather than a self-push, or the next swap would "restore"
a panel that never left.

#### Resize mode: outward only, and the chord that arms it

`Ctrl+N` arms a yazi-style resize mode. `Esc`, `Ctrl+N` again, or `Enter` leave
it; it stays armed across repeated keys, because the gesture is "drag several
borders in one visit" rather than "press a key, get one step". Normal mode only,
like the panel manager — `h/j/k/l` are ordinary letters while composing, and a
frame-level mode that could be armed mid-sentence would swallow the next four.

`Ctrl+N` was `NewSession`; it is now the bare `n`, which the binding map already
carried, so the remap costs nothing. The chord is deliberately **not** an
`InputAction`: the frame is not a composable action, and a configurable binding
would let it be pinned to a key a panel already owns.

While armed, `h`/`j`/`k`/`l` name the focused surface's *own* border in that
direction, and drag it **outward only**:

| subject | `h` | `j` | `k` | `l` |
|---|---|---|---|---|
| right-docked panel | left border out → grows | frame edge | frame edge | frame edge |
| left-docked panel | frame edge | frame edge | frame edge | right border out → grows |
| bottom-docked panel | frame edge | frame edge | top border up → grows | frame edge |
| main buffer (`LLM`) | left panel shrinks | bottom panel shrinks | nothing is above it | right panel shrinks |

Two rules make this one rule rather than four cases. **Only shared borders
move**: a column already owns its left edge to the frame, so a right-docked
panel grows with `h` and *not* with `l` — the mirror of a left-docked panel
growing with `l`. **Growth is relative**: the border belongs to both surfaces,
so growing one shrinks the other. `resolve_resize` answers "which panel's size
changes, and in which direction", so the same key cannot mean two things
depending on which side the reader was standing on.

The geometry is `crates/codegg-tui/src/panel_resize.rs`, which knows nothing about `App`, and
it is resolved **ahead of the focused panel** in `App::on_key`. Both orderings
are forced: a focused panel consumes every key it is shown, so `h/j/k/l` would
otherwise move the terminal cursor instead of a border; and the main buffer is
the other half of the gesture, so `Ctrl+N` has to work with the keyboard *out*
of a panel too. A resize key naming a frame edge is consumed and ignored rather
than passed through — letting `l` resize on some rows and navigate on others is
what makes a mode feel haunted.

Column widths are **per edge** (`LayoutConfig::{left,right}_panel_width`,
falling back to the shared `sidebar_width`), because "make the right column
wider" and "make the left column wider" are different requests and one number
can only satisfy one at a time. The bottom panel keeps `bottom_panel_ratio` as
its *default* shape and records an exact `bottom_panel_rows` the first time its
edge is dragged: the ratio is integer-divided against the frame height, so a
one-point change is 0 rows on a short frame and 2 on a tall one — a key that
appears dead for no stated reason. `TuiLayout::observe_frame` records the last
rendered height purely so that conversion has a denominator. Sizes are
runtime-only for this pass.

**The docked layout — placement and the panel on each edge — is persisted.**
`panel_placement` names the edge the keyboard drives; `panel_layout` maps
`right`/`left`/`bottom` to the panel's `config_key`. `SidePanelHost::with_layout`
restores both at startup. Saving happens on the acts that **arrange** the frame
— a dock, a swap or a cycle — not on every selection: a config read and write
per `Enter` in the manager is a filesystem round trip behind a keypress, and
in-session the slot already keeps whatever was loaded into it. Only the selected edge is revealed: restoring *which* panel an edge
holds is a preference, while starting with no column at all reads as a broken
frame. An unknown panel name drops that one edge to its default, the same
tolerance `panel_hotkeys` applies to a typo.

`select(id)` goes through `slot.occupy`, so displacing a panel by selecting
another one is remembered exactly as docking is. A user who walks to Chat in
the manager and then pushes it left gets their session panel back.

This replaced a deliberate **refusal**: a directional naming an empty edge used
to be turned down with a toast naming the key that worked instead. That was
honest but a dead end — the user had said where they wanted the panel, the
frame had a good place to put it, and the answer was "no". Swapping keeps the
gesture truthful: pushing a box left *moves* it left.

| Placement | Panel region | Enters with | Leaves with | List cycles with |
|---|---|---|---|---|
| `Right` | column, `sidebar_width` wide | `Shift+L` / `Shift+→` | `Shift+H` / `Shift+←` | `Shift+J`/`K`, `Shift+↓`/`↑` |
| `Left` | column, `sidebar_width` wide | `Shift+H` / `Shift+←` | `Shift+L` / `Shift+→` | `Shift+J`/`K`, `Shift+↓`/`↑` |
| `Bottom` | full-width row, `bottom_panel_ratio`% (min 8, floor 12 for main) | `Shift+J` / `Shift+↓` | `Shift+K` / `Shift+↑` | `Shift+L`/`H`, `Shift+→`/`←` |

The rule is **geometry resolved against what is on screen**, not a per-side
branch. `move_directionally` asks in order:

1. a box is open → dock it to the edge the direction names (`dock_open_box`);
2. the keyboard is in the main buffer and the direction names an edge that is
   **showing** a panel → take the keyboard there, re-pointing `selected` if it
   is a different edge;
3. the keyboard is in a panel and the direction is the one leading **away** from
   its edge → return to the main buffer;
4. otherwise `cycle_step(dir)` → walk the panel types, **loading** each one it
   lands on through `select_panel` — the same loader a manager commit, a saved
   hotkey, a dock and the reveal use.

Walking used to change only the slot, so it landed on a hosted panel that said
"Nothing loaded. Open it from the panel manager" — the trip the gesture exists
to save. Every stop now materializes: Terminal starts its shell, Chat binds its
project and asks for the channel list, and the file tree and Files open their
boxes. A panel therefore cannot be usable from one route and inert from
another. The one cost is deliberate: an asynchronous panel (Research, Task
View) opens its box when the walk reaches it, exactly as committing it from the
manager does.

**The main buffer is a stop, not a gap.** The second column is not "the other
end of the line" from the first — the buffer sits *between* them. So step 3
fires even when the far column is populated: two `Shift+H` from Chat reach
Terminal, and one lands in the buffer the user was sitting in. That is the
difference between "go left" and "go to the left panel", and it is why the
dispatcher asks *where the keyboard is* rather than which edge is selected —
the answer is a position on a line, not a pair of edges.

Step 2 is what makes a second column reachable with the same keys that moved
the first one there. Step 3 is also what preserves the single-column behavior:
with one right-hand panel, `Shift+H` finds nothing to the left and returns to
the composer. `Shift+K` names no edge at all (`PanelPlacement::named_by`
returns `None`), so it can never shadow the way out of a bottom panel.

`TuiLayout::split` returns a **named** `PanelRegions { main, left, right,
bottom }` rather than a positional `Vec<Rect>`. A vector cannot express "left
*and* right are both up" without the caller guessing which index means which
edge, and a caller that guesses wrong paints the panel over the transcript.
Named regions make that a compile error instead of a mangled frame.

Splitting still refuses when the frame cannot host a panel honestly — too
narrow for another column, or shorter than `MIN_MAIN_PANEL_HEIGHT +
MIN_BOTTOM_PANEL_HEIGHT` — matching the original no-dead-strip rule: a panel
that cannot render is not shown. A second column therefore yields to the
transcript's floor rather than squeezing it.

Placement is persisted as `ui.panel_placement` (`right` / `left` / `bottom`),
read at startup into `SidePanelHost::with_placement` and written by
`persist_panel_placement`. An unknown value falls back to `Right` rather than
failing the boot — the same tolerance a bad panel hotkey gets.

The panel manager carries a **display-only layout strip** above the panel list,
with `p` cycling the edge. It is deliberately not rows in the navigable list:
which edge the panel lives on and which panel is loaded are different
questions, and merging them would renumber every panel row and make `Enter`
mean something new depending on cursor drift. The bracketed edge also names
its own collapsed state (`[Left collapsed]`) — only the live edge does, because
three states in a 44-column box wrap, and a wrapped strip loses the entry the
user has not tried yet.

**Opening the manager must not change the frame.** It used to force the selected
edge visible, on the reasoning that a strip describing a collapsed column is
confusing. The cost was that a panel the user had deliberately put away with
`Ctrl+B` came back by itself the moment they reached for `Shift+S`, which reads
as the TUI undoing their last action. Naming the state is the honest fix;
changing the frame to match a strip is not.

#### Panels

The **bespoke** panels (`SidePanelId::is_bespoke`) own live projections
or a controller and need their own key model:

| Panel | Title badge | Holds |
|---|---|---|
| `Session` | `[SESSIONS]` | the `SidebarWidget` projection |
| `Chat` | `[CHAT]` | interactive project chat |
| `Terminal` | `[TERMINAL]` | the live PTY view |
| `Help` | `[HELP]` | the keybinding reference |

Every other registry entry is **hosted**: each is a `/` command that brings up
a box, and the panel holds that box's component rather than a lookalike. They
are one implementation (`panels/hosted.rs`):

| Group | Panels |
|---|---|
| Lists | `Workspace` `Tree` `Sessions` `Tasks` `Plan` `Goal` `Collaborators` `Memory` `Research` |
| Reports | `Logs` `Context` `Cost` `Usage` `Stats` `Doctor` `ShellShow` `Security` |
| Pickers | `Models` `Agents` `Mcp` `Keybinds` `Themes` `Plugins` `Team` `Control` `TaskView` `Diff` `Review` |
| Browsers | `Files` `Repos` |
| Git | `Git` |

Agent rows omit the description column when fewer than 20 columns remain for it,
and cap that column at 60.

Which panel is loaded is chosen by the **panel manager box**
(`Shift+S` in Normal mode, or `/panels`) — a dialog, not an overlay drawn
inside the column. It replaces the old two-column grid selector, which could
not be filtered and showed unlabelled buttons in 30 columns. It renders
[`SidePanelId::ALL`] directly, so the list it shows *is* the registry.

#### Two tiers, one registry

`SidePanelId::class()` splits the registry into `Full` and `Detail`.
`Full` is the set of surfaces a user lives in — each fills the column with
something to drive — and `Detail` is a view *of* one of them: a cost breakdown
belongs to the usage panel, a diff belongs to review. `parent()` names the full
panel a detail panel belongs to, and the fold map is total in both directions
(a detail panel always names a full parent; a full panel names none), which a
test enforces.

The tier is **presentation, not capability**. `PanelListState` lists the full
panels by default, reveals a detail panel when the filter names it, and lists
everything behind `A`; the manager renders a folded row as `→ Parent` rather
than dropping it. A detail panel still docks, still takes focus, and still
answers its `/` command and its saved hotkey. Hiding a panel from the default
list is never the way a feature quietly disappears — that is why the fold map
is a match with a total test rather than a hand-filtered list at the render
site.

Adding a **hosted** panel is an enum variant, an entry in `SidePanelId::ALL`,
a `class`/`parent` arm when it is a view of another panel, and
`label`/`title`/`hint`/`load_command`/`config_key` arms, **plus an arm in
`commands::panels::open_panel_box`** — that match has no catch-all, so it is
the one site outside this file that fails to compile if missed — and a
`dock_target` arm in `App` so `L` knows where the box goes. `title` must be
all-ASCII uppercase and `config_key` snake_case and unique; both are enforced.
The host constructs the backing `HostPanel` from `ALL` filtered on
`SidePanelId::is_bespoke()`, so there is no host field, no `panel()` arm and no
render-path branch. Adding a **bespoke** panel means adding it to
`is_bespoke()`, writing a `SidePanel` impl, adding a host field, and adding arms
in `panel()`, `panel_is_empty()` and `composer_hints()`.

That filter is **load-bearing, not bookkeeping**. `materialize_hosted_panel`
proceeds only for a panel whose `hosted_panel_has_content` is `Some(false)` —
a hosted panel with no box adopted — and its first move is `open_panel_box`,
which returns through `select_panel` into `materialize_hosted_panel` again. A
bespoke panel that keeps a hosted placeholder therefore answers `Some(false)`
and loops: `/agents` overflowed the stack and aborted the process. `is_bespoke`
is the single list both the constructor and the bespoke-or-hosted test read,
because when they were two separate `matches!` literals they drifted the moment
a fifth bespoke panel was added, and the test agreed with the bug by comparing
against the same stale literal.

#### One panel chrome

Every panel edge — the bespoke panels and the hosted fan-out — is painted
by `PanelChrome` (`crates/codegg-tui/src/panels/chrome.rs`). It is the one producer of four
decisions: **whether** chrome is drawn, the border style, the title string and
the title style. The policy is fixed here, not by each panel:

| | focused | unfocused |
|---|---|---|
| border | `theme.primary` | `theme.border` |
| title | `theme.primary` | `theme.muted` |
| marker | trailing `●` inside the title | absent |

`Modifier::BOLD` is deliberately not part of the signal: the Agents panel
applied it unconditionally, and a style that is always on cannot mark a
difference. The title is `SidePanelId::label()`, padded and marked — a panel
does not spell its own name, and a caller of `render_hosted` passes the label
and the focus flag rather than a finished string, so it cannot re-encode the
focus decision.

Chrome is drawn when the column is at least 12×4 (`has_chrome`). Below that a
panel paints borderless into the whole area: a border plus a title in a
three-row column consumes the content it frames. `PanelChrome::draw` returns
the inner rect, so no caller re-derives the inset.

`ChromeStyles::resolve` is public because the dialog frame (`Section`, M003)
reuses this resolution rather than restating it; `crates/codegg-tui/tests/tui_render/invariants/`
asserts I3b (a focused surface differs from an unfocused one in border or title
**style**) for every panel at 20×6, 40×12, 80×24 and 120×40.

#### One dialog frame

Every dialog's outer frame comes from `Section`
(`crates/codegg-tui/src/components/section.rs`), the dialog's counterpart to `PanelChrome`.
It resolves its border and title styles through the **same** policy —
`ChromeStyles::resolve(theme, focused)` — rather than spelling a second pair
out, so a dialog edge and a panel edge cannot drift apart. That is the
interface M002 and M003 were ordered on.

`Section` also owns the title string. A caller passes `"Files"`; the primitive
trims it, drops a caller-supplied `●` (leading or trailing), applies Title
Case, and then pads the result through `chrome_title`. The three drifts the
milestone exists to remove — an unpadded `" Job detail"`, a sentence-case
title, and a dot the caller placed itself — therefore cannot come back through
a new caller. `Section::draw(area, buf)` answers the inner rect and
`Section::inner(area)` answers the same rect without painting, so no dialog
re-derives its own inset. The hint sits on the bottom edge, padded and never
marked: it names verbs, and the marker names the focused surface.

**A `Section` never paints the `●`, and `focused` does not ask it to.** The
marker names the **column** that holds the keyboard, which is a fact about a
panel host that has just framed a docked dialog — so it is the host's job.
`focused` selects the border and title **colour** only: a modal passes `true`
because it is the surface holding the interaction, and gets a primary edge and
primary title. The two decisions were once conflated: a modal that passed
`focused: false` merely to avoid painting a dot it did not own also got a muted
title it had not asked for, which is why the muted reading cost contrast
whereas the primary reading removed it. No modal renders a `●` on its own
frame; `crates/codegg-tui/tests/tui_render/invariants/docked.rs` renders every fixture through
the modal path and asserts the outer ring carries none.

**A title that is data rather than a label uses `Section::verbatim`.** A file
breadcrumb (`"Files · crates/codegg-tui/src (3 shown)"`) and a caller-supplied node title are
not labels; re-casing them would corrupt the path or the name. The verbatim
arm still owns the padding and still strips a caller-supplied marker — only
the casing is the caller's. `Section::new` is for labels and cases them.

**A docked dialog draws no outer border.** The panel host has already painted
the border, the panel's name and the `●` into the same rect — and that rect
*includes the border cells* — so a dialog that paints its own edge over it does
not layer, it overwrites all three, and a focused column then renders
identically to an unfocused one. `SectionFrame::Hosted` is that rule as a
variant: it writes **no cell at all** and answers the rect the host's edge
leaves — not a background fill either, because the host's border cells are
inside that area. `Component::render_in_panel` is the seam that selects it — a
dialog's `render` builds the `Owned` section and its `render_in_panel` builds
the `Hosted` one, so the docked path cannot paint an edge it does not own. The
trait default stays "delegate to `render`", which is right for a widget with no
chrome of its own; a dialog that draws a frame overrides the seam, and the
variant makes the reason visible at the override instead of in a comment.
`AgentDialog` was the live instance: `docks_as_viewer` was `true`, its `render`
painted a border, and the file had no `render_in_panel` at all.

The sweep is **39 of the 40 dialog files** — the files under
`components/dialogs/` that implement `Component`. `panel_list.rs` is list state
with no `Component` impl and `mod.rs` only declares the modules, so neither is
a surface and neither is counted. Every one of the 39 builds its outer frame
and title through `Section`, and every dockable one selects
`SectionFrame::Hosted` from `render_in_panel`. A box that groups content keeps
its own edge, and a footer drawn as a rule plus a row of text (`command.rs`'s
hint bar) keeps that shape because the separator is M005's.

The single exception is `permission.rs`, and the gap is on its title row rather
than its frame. That row carries a second, right-aligned badge — the request's
tool icon and risk class, painted in the risk's own colour. `Section` owns one
title, styled from the focus policy alone, so the badge is not expressible:
folding it into the title loses the right alignment (the badge then clips
before the tool name at narrow widths) and drops the only paint of
`ToolRisk`'s colour, while moving it into the body would add a content row. The
file keeps its hand-built frame until the primitive grows a title adjunct.

**The verbs moved onto the bottom edge (M002).** Every modal used to append
its verbs as a **body line** — a row of text inside the box, under the content.
The frame already had a bottom edge, and a footer drawn as a rule plus a row of
text kept a shape the frame did not own, so the verbs sat one row above the
border and the box's height was a function of how many of them there were.
`Section::hint` puts them **on** the bottom border instead: the hint is padded
and never marked, it names verbs, and the marker names the focused surface.
The migration moved every modal's verbs onto that edge, and
`scripts/check_dialog_frame_conformance.py` is what keeps them there.

The guard reads the tree rather than a list, so a new modal that forgets the
hint is a finding rather than a review question. It reports **45 modules** with
**one recorded exception**, and the exception is a manifest entry
(`docs/dialog-frame-exceptions.toml`) rather than a suppression inside the
guard: the manifest may only shrink, and a stale entry — a module that stopped
hand-rolling a frame, a renamed symbol, a symbol that gained or lost a frame —
fails the guard as loudly as an unmigrated dialog. Its `--self-test` injects
each violation into a temporary copy of the tree and proves the guard rejects
it, so a green run is not vacuous.

Two things did **not** move. `permission.rs` keeps its hand-built frame,
because its title row carries a second, right-aligned badge that `Section` has
no room for. And no dialog **width** moved: D7 is still open, so the `/models`
box keeps the 60% of the frame it has always had. The `/worktree` picker's
verbs did move — down one row, onto the border its own frame already owned.

`crates/codegg-tui/tests/tui_render/invariants/docked.rs` is the harness-wide assertion: every
fixture with `docks_as_viewer` true is rendered through `render_hosted` and must
leave the host's border, title and `●` intact, and a wrapper that recreates the
pre-fix shape (dockable, no seam override) must fail it.

**A box and its panel open in different modes.** `HelpDialog::new_with_mode`
takes the starting mode from its caller, and the two callers disagree on
purpose. `/help` arrives in **Insert** — it is opened to type a query. The
docked Help panel arrives in **Normal** — it is read and scrolled first, and
`i`/`a`/`Enter` reach the filter in one keystroke when the user wants it. In
Insert `j`/`k` are filter text, so a panel hardcoded to Insert does not
"refuse" to scroll; it types `j` into a filter nobody is watching, which is
indistinguishable from a dead pane. The panel owns no copy of this logic: it
hosts the dialog and hands it a mode.

**Stepping onto Chat or Terminal takes the keyboard.** They are the two panels
with an input surface, so `step_panel` focuses the host for them and for nothing
else: a chat panel that says "press i to write" must receive that key (without
focus it fell through to the app's insert verb and armed the *agent* composer,
badge `[build][LLM]`), and a terminal opens ready for its first command.
`apply_terminal_attach_finished` then focuses the PTY, so the shell lands INS
rather than demanding `i`; `Esc` leaves INS for NOR and `i` returns. Every other
panel keeps the walk's no-seize rule, and a *programmatic* selection — the
Workspace view showing chat, say — is not a step and never seizes the composer.

**The Terminal panel always has a way in.** `i` routes through
`type_intent()`: with a handle it emits `TerminalPanelFocus`, and the command
layer decides what that means. A live process that merely lost its attachment
is re-attached; an exited or gone one is replaced with a fresh shell. With no
handle at all the panel emits `TuiMsg::StartTerminal` instead. The distinction
lives in the command layer because only it can tell the cases apart, and a
panel is structurally unable to see app state. `App::terminal_panel_spawn`
carries *which surface* the result lands on across the asynchronous
create → attach pair, so the panel is not covered by a box it did not ask for;
every terminal failure path clears it, because a flag left set by a failed
create would divert the next unrelated terminal into the panel.

**`/terminal` produces a terminal.** With no live view behind it the command
starts `default_shell_argv()` (`$SHELL`, falling back to `sh`/`cmd.exe` — the
same answer `shell::ShellRuntime` gives human `!cmd`) and shows the result. An
*explicitly named* handle is still honoured as typed, so `/terminal <handle>`
never silently substitutes a shell for a command the user actually asked for.

`PanelCtx` grants a panel the state it renders from and nothing else. The
Terminal panel is granted `&mut InteractiveTerminalController` — the *same*
object the `/terminal` box drives, because two VT parsers for one PTY would
disagree about what is on screen. That grant carries presentation state only:
no client, no locator, no authority to choose a project or a terminal.

**A focused PTY claims the host's exit key.** `owns_exit_key` takes `ctx`
because the claim depends on state the panel does not own. The Terminal panel
returns true for `Shift+Q` **only while its view is focused**, so it routes
into `handle_key` instead of `SidePanelHost::blur`. Declining it split the two
focus flags: the host dropped panel focus while `TerminalFocus::Focused` stayed
set on the view, so the exit looked like it happened and the PTY still held the
keyboard — and because `panel_active` requires `is_focused()`, the panel then
saw no keys at all while still reporting INS.

A bare `q` is never claimed. In INS the panel *is* a terminal, and `q` is a
character the user is typing; claiming it meant the shell could never receive
the most common letter in most commands. `q` is the program's quit key now,
and `Shift+Q` is the only key that can mean "leave".

**The panel exit is `Shift+Q`, and `Esc` is the mode switch.** `Esc` never
returns the selection to the main LLM: it is the key that leaves insert mode
(keeping a filter), and in Normal mode it does nothing at all. A panel keeps
the keyboard and the selection until the user moves the panel selection with
`Shift+H/J/K/L`, and leaves with `Shift+Q`. A quit key that also meant "leave
this panel" was two meanings for one press, and `q` is now the program's quit
key — gated behind a second press like `Ctrl+C`.

The panel's own verbs never mention the exit — they say what the panel *does* —
so `SidePanelHost::composer_hints` adds `⇧Q leave` to a **focused** panel's
hints. One place adds it, so no panel can forget it and none can advertise a
different exit; it leads the hints so it stays visible in the menu box. The
Terminal in INS is the exception: there `Shift+Q` is program
input that reaches the shell, so that row keeps saying `Esc read` and the exit
is offered again once the reader is back in NOR.

**A panel that fronts a process claims Insert-mode keys.**
`SidePanel::claims_insert_keys` is the opt-in that makes `panel_active` consult
a focused panel in Insert as well as Normal. The host's default is right for
every panel that renders its own text field — there, Insert means "type into
that field" and the composer is the correct target — but it is exactly wrong
for the Terminal panel, which renders a *process`. Without the opt-in, docking
the terminal with `Shift+L` and typing sent every keystroke to a composer the
user was not looking at, and the panel looked frozen. The claim is scoped to
the focused panel only, so it cannot take keys from an unrelated surface, and
it is keyed on `ctx.terminal.is_focused(...)` so a terminal that is still
attaching or has exited leaves those keys visible and recoverable in the
composer instead of dropping them.

`handle_key` owns the exit and ends in `TuiMsg::TerminalPanelBlur`, the one call
that clears the view's focus. In NOR the panel declines, so the host's own blur
is right — nothing is typing — and `Esc` is the mode key that leaves INS, not
the key that leaves the panel.

**A focused panel owns navigation, not text — and only in Normal mode.** Two
rules replace the original "consumes every key" contract:

1. **Mode gate.** The host is consulted only when `input_mode == Normal` (or
   the selector overlay is up). This is load-bearing, not an optimisation: the
   host claims `Shift+Q` as the focus exit, so consulting it in Insert mode
   would make `Shift+Q` untypable into a PTY. In Insert mode the composer owns
   the keyboard, which is what lets one bottom composer deliver to two
   destinations.
2. **Navigation vs text.** While focused in Normal mode the panel consumes
   arrows, `j`/`k`, paging, channel switching and its own verbs, so a stray
   `j` is never read as a keystroke elsewhere. It does not own text. A verb
   with nothing to prefill (`i`, `a`, `Enter`) returns
   `PanelKey::PassThrough` so the shared composer's `FocusPrompt` opens Insert
   mode; a verb that carries context (`r`, `e`) returns
   `PanelKey::Intent(TuiMsg::ChatComposerSeed)` instead, because falling
   through would strand the reply target or the body being replaced.
   `PassThrough` is only legal for a panel that holds no draft of its own —
   the chat panel has none, and a panel with a live buffer must still consume
   everything so falling text is never edited in one buffer while rendered in
   another.

**Panels advertise their own keys through the space menu.**
`SidePanel::composer_hints` is the generalisation seam: a panel declares the
verbs it owns, and `App::panel_hint_entries` turns those items into the
panel's contextual space-menu entries when the menu is open on that panel.
Items are separated by `HINT_SEPARATOR` and built through `HintLine`; the
overlay sizes its own box, and no row is painted above the composer. It takes
a narrow `PanelHints` (`focused`, `placement`, `chat_project`, `input_mode`)
rather than the full `PanelCtx`, so the menu provider can ask for a string
without taking `&mut` borrows of the sidebar and chat state. Adding the next
panel — a multiplexer-style region that brings up a box where `/chat` used to
— is still an enum variant, an entry in `SidePanelId::ALL`, and one
`SidePanel` impl.

**A hosted box's verbs come from the box, not from the host.** `HostPanel`
holds a `Box<dyn Component>`, and a widget that knows its own keymap answers
`Component::keymap_hint()` — the string sits next to the `handle_key` arms that
implement it, so the two cannot disagree. The host only keeps a generic
`"j/k scroll · i act"` fallback for widgets that answer `None`. That fallback is
not a default worth keeping in place: it named `i`, and `i` is not a verb any
adopted box dispatches, so every box-derived panel advertised keys that did
nothing. `/files` re-roots with `l`, expands with `enter` and pages with
`^d`/`^u`, and its panel now says so; the `InfoDialog` family says `j/k scroll`,
with `a publish` added only for `/project-init`, which is the one `InfoType`
that arms it.

**A hint describes the *hosted* verb set, which is not the modal one.** More arms
of a widget's `handle_key` are unreachable in a column than M002a first found, and
a hint that named them would be teaching keys that do not work:

- `Esc` never arrives. `SidePanelHost::handle_key` claims `Esc`/`q` as the
  universal exit and blurs before the panel is consulted, and a hosted panel
  does not override `owns_exit_key`.
- `Enter` arrives and closes nothing. Docking *pops* the box off the modal
  stack, so `TuiMsg::CloseDialog` runs `close_dialog()` against an empty stack.
  `Shift+←` is the way back to a modal, and the host already says so.
- **The arrow keys and bare uppercase `H`/`J`/`K`/`L` never arrive either.**
  `SidePanelHost::handle_key` resolves a panel `InputAction` and routes it to
  `MoveDirection` *before* the panel is consulted, and
  `insert_panel_direction_bindings` binds the four arrows plus bare **and**
  shifted `H`/`J`/`K`/`L`. This is the finding that made the keymap half of
  M002b non-trivial: every `↑/↓ navigate` in the twelve dockable boxes was dead,
  and so was `/tasks`'s advertised `J/K reorder` and `/security-review`'s
  `H copy hunk`. Lowercase `j`/`k` are *not* panel directions and do arrive, which
  is why every hint spells them that way.
- `Home`, `End`, `PageUp` and `PageDown` are not panel directions, so a widget
  that dispatches them does deliver them from a column.

For the same reason a `set_custom_footer` string is **not** replayed into the
hint: `/project-init`'s `"a: publish   Esc: cancel"` and `/shell show`'s
six-verb footer describe the modal box, where `Esc` really does close.
Reusing them would re-advertise exactly the dead `Esc` the hint exists to stop
describing. M002b retired twelve in-panel footers and four copies of a
border-title keymap on the same reasoning. The one widget that used to keep a
footer this way — `PanelPicker` — was retired with its last caller, so there is
no surviving exception.

**The host owns the chrome, the widget owns the rows.** `render_hosted` paints
the border and the ` ● Files ` title — the `●` being the only thing on screen
that says which panel has the keyboard — and then calls
`Component::render_in_panel`, which defaults to `render`. A widget that draws a
border and a title of its own overrides `render_in_panel` instead: painted over
the same rect, its chrome did not layer but *overwrite*, taking the title and
the focus dot with it, so a focused panel and an unfocused one rendered
identically. `/files` also drops its in-box keymap footer there, because the
panel's contextual space menu carries those keys and a column too narrow to
hold a keymap gives its rows to the listing instead.

Every dockable box has now adopted this: fifteen `render_in_panel` overrides
(thirteen dialogs plus `Placeholder`) and fourteen `keymap_hint` overrides,
counted by grepping `src/` for the method names and excluding
`components/component.rs` where the seam is declared. `GENERIC_KEYS` remains as
the fallback for the bespoke panels, where the host owns the whole surface, and
it is now correct for no dockable box at all.

**One hint vocabulary.** `crates/codegg-tui/src/components/hint_line.rs` is the single
producer of a **hint row** — a painted row of `<key> <verb>` items. No hint row
is composed from a hand-formatted string, a `format!`, an opaque row fragment,
or a caller-supplied footer string; a caller with items hands the box the
items, and the box renders them at its own width. The composer has no hint
row: its contextual keys use the shared `components/space_menu.rs` overlay. A
surface spells `(key, verb)` items and the builder decides the rest:

- the item form is `<Key> <verb>`, and the separator is ` · ` (space, U+00B7,
  space) — the dialect the panel row has used all along;
- the builder never touches the key half of an item: `Esc`, `Enter`, `Tab`,
  `PgUp`, `PgDn`, `Home/End`, `⌫` and the arrows are proper names, so
  `push("Enter", "Select")` renders `Enter select` — the verb is the only half
  the builder owns. A surface still spelling an advertised key lowercase is a
  content defect, not a formatting one: the I4 baseline is keyed by **spelling**,
  so re-spelling an advertised key re-banks that ratchet rather than fixing a
  layout;
- an empty verb renders the key alone, which is how a row carries a *value*
  (`30s/5min/2h/1d`, `1-10 of 40`) rather than a verb.

`Component::keymap_hint()` keeps its signature. What changed is what an
implementation returns: `hint().render(0)`, a built `HintLine`, instead of a
hand-formatted string.

**What the criterion excludes, and why.** Four kinds of surface name a key and
are not hint rows. Converting them would satisfy the words and lose what the
surface is for:

- **tooltips** — a prose line attached to a cell (the sidebar's
  `tooltip_text`), with no item list and no exit key;
- **status rows** — the terminal's status header and the footer's
  always-visible notices, whose priority order the builder's required-first
  ordering cannot express;
- **value rows** — `focus: … (Esc leaves focus …)` in a diagnostics dump;
- **dead strings** — a footer a box discards by its own rule
  (`InfoDialog::renders_caller_footer`), which is not rendered at all.

**A hint row is painted in a reserved row or chunk, never as the tail of a body
that clips.** A declared row that no frame contains is a failure, and the
painted-frame scan counts *rows*, so it never sees one. Two layout traps are
worth naming because both were live in shipped builds:

- a chunk that reserves `Constraint::Length(1)` and hands it to a bordered
  `Section` spends the row on the border: `Block::inner` answers height 0 and
  the paragraph is written into nothing. `Section::owned_height` exists for
  this arithmetic — `owned_height(1)` is 3;
- a footer appended to the `Paragraph` that carries the body is not painted at
  all once the body is taller than its rect. `/keybind`'s row was line 59 of a
  57-entry list drawn into 28 rows, 31 rows below the last visible line, so no
  frame contained it. The footer gets its own chunk, and the body keeps its
  own minimum.

**The declaration and the painted row are both scanned.** A surface advertises
twice: it *declares* a keymap through `Component::keymap_hint()`, which the
panel host paints and I4 measures, and it *paints* footers that are the box's
own — a mode-specific row, a parenthesised border title, a `Paragraph` line
appended after the body. The two are different advertisements, and a scan that
read only the declaration could not see a footer written by hand. So
`crates/codegg-tui/tests/tui_render/invariants/vocabulary.rs` reads both:

- the declared rows, from `keymap_hint()`, and the side panels' rows, from
  `composer_hints()`; and
- the painted rows, out of the **rendered frame**. A frame row is split at the
  column rules first (`│`), because a screen row is not a widget row — a
  split-diff body row is two columns joined by a rule, and reading it whole made
  `-  1  │ let x = 1;` look like two one-character hint items. Each column is
  then split at every separator a hint has ever been written with (` · `, `|`,
  two or more spaces) and a column is an advertisement only when at least **two
  of its items are `<key> <verb>`**. That floor is what separates a hint from a
  help body's `j/k    Move up/down` table row (one item) and from a row of
  labelled values (`Policy: ask · workspace: main`, none).

There is deliberately **no** source-regex guard over Rust strings: regex
scanning of Rust misreads it, which is why `scripts/rust_test_scan.py` exists.

Both reads reject a second separator, a colon that joins a key to its verb
(`Enter: cancel` — a colon inside a value is the value's punctuation), a Title
Case verb, a hand-spaced row, and an exit key that is not first. The exit rule
is applied to a row that is **bounded** — one the frame can clip — and it is
applied to the row's *items*, not its first byte: a row may legitimately open
with a label (`Confirm …`) or a value (`Question 1/1 …`), and the rule begins at
the first item that names a key and a verb.

**A footer is the declaration plus the key that leaves.** Where a surface both
declares a keymap and paints a modal footer, the footer's items are the declared
ones — same key alias, same verb — plus the modal exit, which the declaration
must not carry because a docked box is popped off the stack by the host's
gesture rather than by `Esc`. That is the one *contextual* difference the
unification preserves: a modal footer names the key that leaves it, a panel row
names the gesture that docks and undocks it. Everything else about the two rows
is one vocabulary, and `/session`'s bulk-mode block and `/job-detail`'s four
state rows are the same rule applied to state: the items change with the state,
the form does not.

**Three items, one row, and which one leads.** A few rows carry a status value
next to their verbs — `/info`'s `Showing 1-22 of 60`, `/plugin`'s line range,
`/source-preview`'s line count. Those are built as items with an **empty verb**,
and `/info` renders its footer with the footer's own width as the budget rather
than unbounded: the row is one line at 44 columns, `fit_parts` drops whole items
from the end, so the order is the priority. The exit leads because the key that
leaves must survive; the position follows because the surface documents it as
the only signal that there is more below; the verbs come last because they are
the one part a reader can recover from the help. A row rendered unbounded there
would be clipped mid-item by the frame instead, and the position would vanish
below ~50 columns with nothing failing.

**The required part, and the empty row.** `fit_parts` joins whole parts and
drops the ones that do not fit; it never cuts one, because a row that ends
mid-key names a key that does not exist. `HintLine::push_required` marks the
item that must survive and `render` orders it first, so truncation from the end
cannot remove it. When the required item alone does not fit, the row renders
**empty** — the deliberate resolution of the conflict between "never drop the
exit key" and "never render a partial key". A blank row costs a reader nothing
they cannot recover: the key is still documented one keypress away, and the
surface stays exitable. A half-key costs them a keypress that does nothing.

A hint describes a key; it never decides which stage claims the chord. That is
ADR-0042's, and the two key-authority guards are its arbiter. The vocabulary is
a rendering concern: the line says what the configuration bound, not what the
binding is.

**I4: an advertised key is handled, and the measurement means something.** The
invariant is "pressing the key a surface advertises changes that surface", and
`crates/codegg-tui/tests/tui_render/invariants/baseline.rs` is its only measurement. Two things
about it are load-bearing.

*The declaration is the subject; the painted row is the cross-check.* A surface
declares its keymap in `Component::keymap_hint_line()`, or in
`Component::advertised_hints()` when it advertises in a footer instead of a panel
keymap. I4 presses the keys of those `HintLine` items: they are the structured
`(key, verb)` pairs the producer holds, so the measurement no longer has to parse
them back out of a string. The rendered rows are read as well, and every key they
name that the declaration does not is reported as `painted_outside` — a surface
that advertises outside its own declaration is a finding, and a surface that
declares nothing is still measured from its row. The two layers are not
interchangeable: without the declaration the measurement is a parser over pixels,
and without the row a surface could stop declaring and quietly measure less than
the screen shows.

*Both advertisement sources are authoritative.* A surface advertises in a
`keymap_hint` **and** in a painted footer, and when they disagree that
disagreement is itself a finding rather than a tie to break. `diff` and
`security_review` were the recorded case: their hints said `^d/^u page` while no
`CONTROL` arm existed and their own footers, a few rows below, already named the
keys `handle_key` answers. Correcting the hint to `PgUp/PgDn` fixed a
contradiction inside one surface, not a missing binding.

*The measurement must be able to press the key.* A key recorded as inert because
the probe mounted an empty list, or started at a scroll boundary, or pressed it
after an earlier key had changed the mode, is a statement about the probe. So
the harness mounts a **fresh fixture per advertised key**, uses a
content-bearing fixture table for the list surfaces it measures, and prints a
per-key report — `cargo test --test tui_render -- invariants::baseline
--nocapture` names every surface, every announced spelling and every verdict, so
the recorded set can be read back out of the run rather than guessed at.

The recorded residue is **four rows**, each carrying a `reason` the guard
requires and rejects the absence of:

- `Model`/`Tab` and `WorkspaceDashboard`/`Tab` — `FocusManager::handle_key`
  intercepts `Tab` before any dialog sees it (ADR-0042) unless the mounted
  component declares `Component::handles_tab()`, so the dialog's own arm
  is unreachable through production dispatch. A focus-ring rotation would not
  deliver either advertised verb, so this is the ownership contract, not a
  missing widget feature. Multi-field forms (`Snippets`, the `SshDialog` add
  form) own `Tab` through that hook.
- `SecurityReview`/`H` — the verb copies a hunk to the **system clipboard**. A
  render measurement must not mutate the operator's pasteboard, and it has no
  injection point, so the key cannot be exercised.
- `SecurityReview`/`h` — arming a hunk also arms `H` for the same press set, so
  `h` cannot be measured without that write.

Those four are the honest limit of what a render harness can prove. Everything
else the surfaces announce repaints, and a fifth row appearing means a surface
started advertising something it does not do.

**Seven advertised spellings are outside the parser.** `Home`, `End`, `PageUp`/
`PgUp`, `PageDown`/`PgDn`, `Backspace`/`⌫`, `[` and `]` appear in hints and
footers, and `baseline.rs::key_of` cannot turn them into a key.
`UNREADABLE_SPELLINGS` names them and a test holds that list, so the blind spot
is enumerated rather than silent. Widening the parser is not a parser change:
every newly readable key becomes a pressed key, and most of them cannot act on
the fixture that advertises them — `Diff`/`Home` and `Diff`/`PgUp` start at the
top, `ProjectChat`/`[ ]` needs a second channel, `SecurityReview`/`]` needs hunk
context, `WorkspaceDashboard`/`Ctrl+R` needs a daemon — so the recorded set
moves.

Reading a **painted** row rather than a declaration also invents keys a surface
never advertised. `Permission`'s footer truncated at 100 columns reads as
`Esc c`: the `l` of `cancel` is gone, and `c` is a key nothing advertises. That
is the fragility the structured read removes, and it is why the declaration, not
the row, is the subject.

**A box's colours come from the theme it is handed, never from one it cached.**
`Component::render` and `render_in_panel` receive the live `&Arc<Theme>` on every
frame. A body that stores an `Arc<Theme>` and refreshes it only when the box is
opened goes stale the moment the user changes theme: seven sites reassign
`UiState::theme` and none of them re-pushes it into an open box, so the rest of
the UI follows the new theme while the box keeps the old one. Four boxes did
exactly that — `review`, `plugin`, `security_review`, and the `diff` dialog via
`DiffViewer`.

Two shapes of the same mistake look different in a source count but are the
same hazard. `mcp` and `research` cached a theme *and* reassigned it from inside
their own render body, so they were correct — a cache the render overwrites
every frame. They were also the two highest `self.theme.` read counts in the
codebase, which is how a source-count audit ranks the defect's "worst
instances" as the two boxes that are actually fine. Read against a rendered
buffer they pass; read against grep they lead the chart.

`Widget` cannot carry a theme at all, so a widget that is *only* a `Widget` has
no way to reach the live one. That is why `DiffViewer::render_in`,
`PlanDialog::render_legacy` and `DiffDialog::render_legacy` are inherent methods
rather than trait impls: a trait impl would have to read a cached field, which
is the defect. They render byte-identically to the impls they replaced.

The picker is the deliberate exception: `/theme` previews each candidate
palette, so its column deliberately paints colours that are not the active
theme's. "Everything follows the live theme" would destroy the feature.
`crates/codegg-tui/tests/tui_render/tui_theme_source_of_truth.inc` encodes both rules — each box must follow a
theme change, and the picker must keep showing candidates.

**A chrome-free body must still compute one viewport.** `InfoDialog` overrides
both seams by passing a flag to a single private routine rather than writing a
second render path, and that is load-bearing rather than tidy. Its `Down`/`j` arm
deliberately does not bound `scroll`, and `scroll_to_end` stores a `usize::MAX`
sentinel instead of an offset, because a line that wraps occupies several rows
and the reachable maximum is not `lines.len()`. Both hand the clamp to the
render pass. Two passes — one clamping against the modal rect, one against a
column inset by a different amount — reach a different last wrapped row, and
nothing reports it: the panel just stops scrolling early, with no error and
nothing to show in a screenshot. One routine makes the number the clamp uses and
the number the paragraph paints into the same value by construction.

M002b carried that rule to the whole set, and it caught a second instance of the
identical defect. `ResearchBrowserDialog`'s report view stored a row offset that
no render path clamped, so its `Home` arm — which sets `usize::MAX` — reached
ratatui as `u16::MAX` through the field's `as u16` and rendered the report
**blank**, with no way back out because the offset only ever grew. The clamp now
lives in the shared body routine, in both paths, against the rect actually being
filled. This is the one place in M002b where modal output changes, in one state
(after `Home`), and it is the milestone's own structural rule rather than a new
feature: the alternative was shipping a box whose End key erases its content.

The general rule for a viewport, since the widgets do not agree on who owns it:

- **Render-derived.** `/files` and `/diff` compute their visible-row count from
  the rect they are filling on every pass, so the modal and the column are both
  correct by construction.
- **Externally-owned.** `/tree` and `/theme` carry a `visible_height` field that
  **no production code ever sets** — only `crates/codegg-tui/tests/tui_render/tui.inc` calls
  `set_visible_height`, so it stays at its `new()` default of 10 however tall the
  box is. A 12-row `/tree` modal therefore offers 10 rows into 6 usable ones and
  ratatui clips the tail. That mismatch predates this work and was deliberately
  left alone: re-deriving the field from the rect would change modal rendering,
  and a single field shared by the render pass and the selection clamp is still
  one source of truth, so the two paths cannot disagree with each other. It only
  disagrees with the box's own height.

**Dead render paths, not dead widgets.** Five dialogs still carry a legacy
`impl Widget for &XDialog` that duplicates the whole modal render, and `/diff` and
`/plan` still expose a public `render(&self, frame, area)` alongside
`Component::render`. None of them is called from anywhere in `src/` or `tests/`.
They were left in place deliberately: they are duplicated surface rather than a
hosted path, and removing them is the later de-duplication milestone's work, not
this one's.

**Key ownership precedence** in `App::on_key`: modal dialogs (`FocusManager`) →
timeline → command mode → completions → change review → **side panel (Normal
mode only)** → Workspace view → Editor view → composer. The panel sits above
the non-modal primary views because those also claim printable keys, and a
chat panel must see them as navigation rather than as dashboard input.

**Panels are presentation plus intent**, exactly like `Component` dialogs.
`PanelCtx` grants named borrows only — theme, clock, the sidebar widget, the
chat state, and a resolved `chat_project`. There is deliberately no `&App`,
so a panel cannot reach a locator or a client. Every mutation is an emitted
`TuiMsg` routed by `App::process_msg` into an existing command seam; the chat
panel uses the same `start_chat_*` seams as the `/chat` window, so there is
one send path rather than two that could disagree.

**Project binding** is resolved by `commands/panels.rs`, never by a panel:
the Workspace dashboard's selected row when that view is open, otherwise the
active tab's explicit project id. `App::chat_panel_project` stays the single
field the chat commands read; the panel's `bound` flag is kept in step with
it so `SidePanelHost::focus` (which has no app access) can refuse focus to an
unbound chat panel. Changing the binding drops the panel's per-view state, so
a composer buffer cannot survive into a different project's channel list.

**Focus moves and the input target.** Two things are deliberately *not* stored
state. `App::input_target()` is derived from the host on every read
(`Chat` iff the Chat panel is focused), and `SidePanelHost::focused` decides
which region has the keyboard. Because the target is derived rather than
latched, moving focus away re-arms `Build` automatically — there is no path
that leaves the composer pointed at chat after the user has left the panel.

| Key | Action | Mode |
|---|---|---|
| `Shift+Right` / `Shift+L` | `FocusSidePanel` | Normal only |
| `Shift+Left` / `Shift+H` | `FocusMainBuffer` | Normal only |

These are **Normal-mode gestures**, enforced by `is_normal_only` in
`handle_key_with_bindings`: the binding map is shared across modes, so without
that guard a `Shift+H` would claim the letter in Insert mode. They are
Shift-*qualified* so bare arrows keep their existing meaning — `Up`/`Down`
scroll the transcript, `Left`/`Right` move the caret. `Shift+Up`/`Down` and
`Shift+J`/`K` are deliberately left unbound until a layout with stacked panels
exists; binding keys that cannot change anything would advertise a capability
the UI does not have.

Each letter is bound twice, with and without the `SHIFT` modifier, because
terminals disagree about how to encode a shifted letter. Binding both is safe
(uppercase `H`/`L` are otherwise unbound in Normal mode) and is the same
legacy-encoding hazard that made every `Ctrl+Shift+X` chord undecodable — see
`crates/codegg-tui/tests/tui_render/modifier_chords.inc`.

**A built-in `Shift+<capital>` is composed text in Insert mode.** Every mnemonic
in this file is a single capital letter, which is exactly what makes it
dangerous: it is a letter the user is in the middle of typing. Two separate
guards keep that true, and they are not interchangeable.

`is_normal_only` is keyed on the **action**, so it can only say "this action is
Normal-only" — it cannot say "this *spelling* is". It is right for the panel
directions, for `OpenPanelManager`, for the bare panel toggles `[`/`]`/`\`
(`ToggleLeftRepos`, `ToggleRightSession`, `ToggleFocusView`) and for
`NextCenterTab`/`PreviousCenterTab`/`CloseCenterTab`. It is wrong for
`OpenWorkspaceDashboard`, because that action also owns a `Ctrl` chord (`Ctrl+O`)
that must keep working in Insert mode; listing it would have silently taken the
chord out too. `OpenProjectPicker` is not listed either: its bare `F` and
`Shift+F` spellings are common capitals, so they stay typeable in Insert
through the built-in shifted-capital rule at the key, while `F`/`Shift+F` still
open the picker in Normal. `ToggleAgentRun` is absent for the same action-level
reason: its only spelling is now a chord, which Insert does not need protected
from.
The shifted-capitals rule therefore lives in the Insert branch of
`handle_key_with_bindings`, at the **key**: a text-modifier key whose binding
matches either shipped map (`DEFAULT_BINDINGS` or `VIM_BINDINGS`) is text.
Both maps matter — `Shift+G` exists only in the vim one. Comparing the binding
rather than the map's identity is what keeps the neighbouring arm's promise: an
explicit *user* binding for a shifted capital still fires. The old gate was
`bindings.is_none()`, which is dead in the real app: `App::on_key` always passes
`Some(&self.ui_state.bindings)`, so the guard never ran and a capital `F`
mid-word opened the project picker in the **default** configuration.
`builtin_shift_letters_are_composed_text_in_insert_mode` sweeps both keymaps so
the next mnemonic inherits the fix rather than rediscovering the hole; the
sweep also asserts it saw all thirteen letters, so deleting a binding cannot
make it pass vacuously, and
`a_user_binding_for_a_shift_letter_still_fires_in_insert_mode` asserts the fix
was not bought by making text unwinnable.

**The composer is the only input surface.** The chat panel holds no composer
buffer; verbs that need text hand the keyboard to the bottom composer. The
composer renders `[NOR|INS] [agent] [BUILD] [CHAT]` with the armed target
emphasised, and `send_prompt` reads the same derived value, so the badge and
the dispatch cannot disagree. When the chat target is armed, text routes
through `commands::chat::route_composer_to_chat` using
`App::chat_panel_project` — never a path or the process cwd — and if the
target is armed but unbound the text is **dropped with a warning** rather than
rerouted to the agent, since that silent reroute is the exact mistake the
badge exists to prevent.

### Repositories panel (RP001, ADR-0103)

`/repos` opens `Dialog::Repos` (`components/dialogs/repos.rs::ReposDialog`).
The box is a viewer of the daemon-owned `ReposPanelSnapshotDto`
(`crates/codegg-protocol/src/dto.rs`); `app/state/repos.rs::ReposState` caches
the last snapshot and fences each mutation, and `commands/repos.rs` owns
refresh, pin, remove/restore, directory browse/mkdir, new-session options and
start, and session activation. No local filesystem or Git read occurs in the
TUI for this surface: directory listing and creation go through
`CoreRequest::ReposDirectoryList` and `ReposDirectoryCreate`
(`src/core/daemon_repos.rs`), bounded by
`MAX_REPOS_DIRECTORY_ENTRIES = 500`,
`MAX_REPOS_DIRECTORY_PATH_BYTES = 4096` and
`MAX_REPOS_DIRECTORY_NAME_BYTES = 255`.

Rows are `Pinned` (slot label, bubble and title; empty state `No pinned`) and
`Repositories` in snapshot order: the daemon's local repos (`snapshot.repositories`)
first, then each active remote host row (`▾ <label> <status glyph> (repo count)`
with `status_detail`) and its remote repos nested with their sessions indented
further. A repository label is the basename of its root
(`daemon_repos.rs::repo_label_for_root`). Remote projects live only under their
active host group (`repos_panel_snapshot`, `RepoGroupSlot`): a tombstoned host
hides its repo groups and pinned rows while storage, projects and pins are
preserved, so re-adding the same endpoint makes the original repos/sessions
visible again without re-registration. `RemoteHostStatusChanged` and
`RemoteHostRemoved` core events refresh an open repos panel. Session rows show the
activity bubble and a single-line spinner toward the right border while a turn
is active; `crates/codegg-tui/src/theme.rs::traffic_light` owns the fixed
traffic-light policy independent of a theme's semantic slots (the default Cyber
Red theme maps `success` to crimson and `error` to blue, which would invert
green/red meaning): good green `#50c878`, partial blue `#78b4ff`, error red
`#ff5050`, inactive gray `#64646e` (light-background variants are darker). The
same policy colours session bubbles
(`components/dialogs/repos.rs::activity_bubble_color`), `/ssh` host status
glyphs (`●` connected, `✕` error, `○` disconnected via
`components/dialogs/ssh.rs::status_glyph`) and repos remote-host groups
(`repos.rs::host_status_display`); the spinner uses `#c1deff` on the 100 ms
`components::spinner` cadence. `src/core/repos_activity.rs::ReposActivityRegistry`
is memory-only (`observe` on turn/subagent events, `snapshot` per session), so
a daemon restart reports every previously active outcome as open/gray until
new live events arrive.

Browse keys (Normal): `j`/`k` and arrows move, `g`/`G` jump to the edges,
`h`/`l` and Left/Right collapse/expand or descend, `Enter` activates a session
or toggles a repo/host fold, `p` pins/unpins a session, `r` starts inline
rename (Enter saves, Esc cancels, blank Enter cancels), Delete/Backspace
confirms a session delete or local repository removal, `a` confirms archive,
`f` forks into the same worktree, `Shift+F` forks into a new managed worktree,
`n` opens the new-session box, `Shift+A` opens the add-repository target
choice, Ctrl+d/u page, Ctrl+r refreshes, and `q`/Esc closes. Pinned sessions
keep every session key and remain owned by their repo. Pin order is durable
(`session_pin`, migration v106) with 24 visible slot labels
`1..9,0,-,=,!,@,#,$,%,^,&,*,(,),_,+` (`protocol::dto::REPOS_PIN_LABELS`)
followed by unnumbered pins; in main composer Normal mode a bare label key
(`commands/repos.rs::is_quick_switch_label`, `quick_switch`) activates the
matching visible pinned session and an empty slot is a no-op. Archived or
deleted pinned sessions stay hidden and keep their pin row so relative order
survives restore (`daemon_repos.rs::repos_panel_snapshot`).

`Shift+A` offers `Local directory` / `Remote host` (`ReposMode::RemoteHosts`
for the remote picker). The local path opens the daemon-backed directory picker
at the daemon user's home (`~`) with `h`/`l` for parent/enter, `j`/`k`/`g`/`G`,
Ctrl+d/u paging, Ctrl+r refresh, `d` for an inline `New folder:` field,
Enter/`a` to select (Enter on a file selects the current directory), and Esc
back. The remote host picker lists active hosts with shared traffic-light
status glyphs, status label, detail and repo count plus an `Add new host…` row:
`j`/`k`/`g`/`G` move, Enter/`l`/Right opens the remote directory picker for
that host (`Host: <label> <glyph>  Path: …`), `a` (or Enter on the add-new row)
starts the `/ssh` add-form hand-off, Esc returns to the add-target choice and
`q`/`Q` close. The hand-off sets `ReposState::pending_remote_add` and opens the
`/ssh` modal in Add mode; a successful add closes the SSH box and opens the
remote directory picker for the new host with a fresh `ReposDirectoryList
{ host_id: Some(..), path: None }` request (refresh with Ctrl+r if the host is
not connected yet). Closing or cancelling the SSH box clears the pending
hand-off; a failed add keeps it for retry. Directory requests, creates and
selections carry `host_id: Option<String>`; `ReposState::directory_host_id`
clears the previous listing on a target switch and rejects a mismatched-host
listing with a typed error, and `ReposDirectoryCreated` completions whose host
no longer matches are ignored. Esc in a remote directory picker returns to the
host picker (local returns to the add-target choice).

Selecting a local or remote directory opens the shared Confirm box
(`Add Remote Repository` for remote hosts, naming the host and stating sessions
start at the remote root). Confirmed local adds register a workspace then
project; confirmed remote adds send `CoreRequest::WorkspaceRegisterRemote {
host_id, root }` on the `Register` slot and finish through
`ReposRegisterFinished` + refresh. Re-adding a local path or a remote
directory restores the archived project and only sessions whose
`archive_cause` is `project_removal`, while user-archived sessions stay
archived (`crates/codegg-core/src/project_catalog.rs::restore_project_for_panel`).
Repository removal (Delete/Backspace on a local or remote repo row) confirms
first and calls `ReposProjectRemove`, which archives the project and its active
sessions with cause `project_removal` without deleting files, workspaces or
worktrees (`project_catalog.rs::remove_project_for_panel`). Session delete is
the existing soft delete; archive is the existing session archive.

The new-session box (`ReposMode::NewSession`) is three columns — repository,
worktree, branch — driven by `ReposNewSessionOptions` and
`ReposNewSessionStart` (ADR-0103 D7): `h`/`l` or Left/Right switch columns
(`h`/Esc steps back), `j`/`k` and Up/Down move, `g`/`G` edges, Ctrl+u/d page,
`i` enters the NOR/INS filter for the active column, Enter chooses/advances
and starts on the last step, and `a` starts with the current selections from
any step. The repository column merges local repos with every active remote
host's repos (remote rows suffixed `  · <host label>`; the filter also matches
the host label). Worktree choices are `New worktree` plus existing managed
worktrees or `Local root`; existing-worktree and local-root branch steps show
the current branch read-only, while `New branch…` opens an inline base/target
field (`Base: <branch>  New branch:` with Enter start / Esc cancel). Defaults
come from `ReposConfigDefaults::from_config` over `[repos]`:
`new_session_worktree` (`new` default, `local` override — any other value
falls back to `new`), `new_session_branch` (preferred base, `main` default)
and `default_repository`; the box resolves its repository as selected
row/project, then last-worked, then configured default, then first
alphabetical (`app/state/repos.rs::resolve_default_project_id`). From a pinned
row `n` opens the default repository rather than binding to the pinned
session's repo.

For a remote repository the daemon returns only the remote root option
(`worktrees = [local "Remote root"]`, empty branches, `default_branch` none,
`default_worktree_kind = "local"`, plus an R006 `limitation`). The box always
selects `local` for a remote repo even when `[repos].new_session_worktree =
new`, renders `Remote root` / `remote root`, the notes `Managed worktrees
unavailable (R006)` and `Current branch: unavailable (R006)`, and shows
`options.limitation` in the status area; `a` on the repository step emits
`worktree_kind = "local"`. The daemon refuses `new`/`existing` for a remote
project with `remote_worktree_r006_dependency`.

Docking: `DialogType::Repos` maps to `SidePanelId::Repos` in
`dialog_map.rs` (`SidePanelId::Repos` is a full panel with hint
`pinned · sessions`), so the shared `Shift+H/J/K/L` gesture can dock the box
through `Component::docks_as_viewer`. `ReposDialog::docks_as_viewer` returns
false while any inline text entry is active (rename, filter, branch target,
mkdir field) so letters type as text instead of moving the box. Temporary
`[`/`]`/`\` overrides and focus view are described in [Temporary panel toggles
and focus view](#temporary-panel-toggles-and-focus-view-rp002).

Dialog lifecycle rules: closing via Esc/`q` clears pending confirm payloads
when `TuiMsg::CloseDialog` closes a `ConfirmDialog` (`app/input.rs`), so a
cancelled remove/archive/delete cannot execute from a later confirm;
`ConfirmDialog` wraps long messages and grows its height with
`Paragraph::line_count`. Switching from an existing active session to another
clears `messages_state.messages` (`App::set_session_with_workspace_root`),
while a draft (`None`) creation preserves optimistic local rows.

Core validation/refusals and authorization/audit for these requests live in
`src/core/daemon_repos.rs::handle_repos_request` and the authorization policy
descriptors; the panel projection is bounded by
`MAX_REPOS_PANEL_SESSIONS = 2000`.

### SSH hosts box (RP003, ADR-0104, ADR-0105)

`/ssh` (`crates/codegg-core/src/command_catalog.rs`, `FrontendAction::OpenSshDialog`)
opens `Dialog::Ssh`/`DialogType::Ssh` (`components/dialogs/ssh.rs::SshDialog`), a
modal box over `CoreRequest::RemoteHost{List,Add,Delete,Connect}`. `app/state/ssh.rs::SshState`
owns the cached `RemoteHostSummaryDto` list, request fences (`SshMutationSlot`),
delete/connect error slots and the revision `SshDialog::adopt` reconciles, so stale
list replies and errors for older requests are discarded. `commands/ssh.rs` owns the
`spawn_registered_tui_task` requests and toasts; no SSH process, key read or secret
storage exists in the TUI.

Rows show display name, endpoint (`user@host:port`) and status (`connected`,
`error`, `disconnected`) with the shared `theme.rs::traffic_light` status glyphs
(`●` green, `✕` red, `○` gray) independent of theme semantic tokens. Browse mode
supports j/k/Up/Down, PageUp/PageDown/Ctrl+u/d, h/l/Left/Right detail
collapse/expand, `Enter` forced connect, `d` immediate delete request (no TUI
confirm; R003 stops/removes the credential/tombstones with no archive), `a` add form,
`i` shared `ListFilter` NOR/INS filtering (Enter returns Normal keeping the query;
Normal Esc closes), `r`/Ctrl+r refresh, and `q`/Shift+Q close. Expanded detail lines
show endpoint, auth mode, config source and status, typed error detail
(`host.status_detail`), and for `unknown_host_key` or non-empty
`unauthenticated_fingerprints` the unauthenticated fingerprints plus a
`codegg remote trust` CLI hint; there is no in-dialog trust action.

The add form (`SshMode::Add`) holds nine fields (Name, Host, Port, User, Password,
Identity kind, Identity path, Config source, Node binary) with
`Component::handles_tab() == true` only in Add mode so `FocusManager` forwards
`Tab`; Tab/Up/Down/BackTab walk fields, Left/Right/Space cycle selectable enums,
Enter submits and Esc cancels. The write-only password lives only in the
`SshAddForm` buffer, renders as a fixed eight-bullet mask, and is cleared on submit,
cancel, close and error; validation errors stay in the form. Submitting sends
`RemoteHostAdd` through `SshAddSubmit`; daemon status events
(`CoreEvent::RemoteHostStatusChanged`) update status, detail and
`unauthenticated_fingerprints` without polling.

### Temporary panel toggles and focus view (RP002)

Three Normal-mode shortcuts in the main composer adjust the side columns without
touching the persisted layout. They are the actions `ToggleLeftRepos`,
`ToggleRightSession` and `ToggleFocusView` in `input.rs`, bound to `[`, `]` and
`\` in both built-in maps, and gated by `App::main_composer_normal_context` —
the app is not on the Workspace route, `App::composer_holds_keyboard` is true,
and `App::composer_input_mode` resolves to `Normal`. Insert mode types all three
as text; a focused panel, an open dialog, the editor route/buffer and the
Workspace route keep their own keys (editor `[`/`]` prefixes and dialogs are
consulted before the action match).

`SidePanelHost` owns the temporary layers: `FocusViewSnapshot` (the three
`PanelSlot`s plus `selected` and `focused`) and `left_override`/`right_override`
(each an `Option<PanelSlot>`). A slot snapshot is the whole `PanelSlot` — panel
identity, visibility and history — so restoring it brings back a hidden edge as
hidden, the prior panel, or no panel at all.

- `[` (`commands::panels::toggle_left_repos`,
  `SidePanelHost::toggle_left_repos`) snapshots the left slot and shows
  `SidePanelId::Repos` visible. The first press materializes the hosted Repos
  component through `materialize_hosted_panel`; if it cannot be filled, the
  override rolls back to the captured state and a bounded usage notice says
  why. The second press restores the snapshot and clears the override.
- `]` (`toggle_right_session`, `SidePanelHost::toggle_right_session`) does the
  same for the right edge and `SidePanelId::Session`; a right edge that had no
  panel is restored to no panel (hidden), not to a visible Session.
- `\` (`toggle_focus_view`, `SidePanelHost::toggle_focus_view`) snapshots all
  three slots, `selected` and `focused`, hides every edge and drops focus; the
  second press restores the snapshot exactly. A modal dialog may open over a
  focus view without ending it: closing the dialog returns to the hidden
  layout, and the next `\` restores it.

While focus view is active, `[` or `]` exits focus view first (restoring the
hidden layout) and then shows Repos or Session on its edge. If that edge
already holds the override, the press only reveals it and keeps the override
active; the next press restores the pre-override state.
`settle_temporary_layout` restores focus view and both overrides; `dock`,
`cycle_placement`, `set_panel_placement`/`move_manager_panel` and the manager's
`p` settle before mutating layout. `SidePanelHost::select` leaves an override
in place when the requested panel is already active; selecting a different panel
settles only the selected edge's override, and a restored base equal to the
requested id is activated with the override cleared. `set_visible_at`,
`select_placement`, `focus`/`focus_at` and `blur` exit focus view without dropping
an override snapshot.

Temporary layers are frontend state only: `SidePanelHost::layout_map` returns
the persisted layout through `persisted_panel_at`, ignoring overrides and the
focus snapshot; the toggles never call `persist_panel_placement` and never
write `ui_state.sidebar_visible` (the manifest preference), and a restart opens
the persisted layout with no temporary override or focus view.

The project picker moved off bare `\`: it remains on `Shift+F`/`F` in Normal
mode, and there is no `Ctrl+\` picker chord. Repos also appears in `/panels`
as a full panel and `/repos` opens the same box; the shared docking gesture
(`Shift+H/J/K/L`) works on the Repos box while `ReposDialog::docks_as_viewer`
is true.

### One chat browser, two surfaces (`crates/codegg-tui/src/chat_browser.rs`)

`/chat` (`ChatDialog`) and the chat side panel (`ChatPanel`) are two
renderings of **one** browser. `ChatBrowser` owns everything the two
previously duplicated: the message cursor, the channel highlight, the armed
redact, the Normal-mode keymap and what each key means, row rendering, the
viewport anchor, and the key hints.

They were peers once, with the keymap copied between them, and drifted until
the panel could neither reply nor edit and opened scrolled to the oldest
message so a populated channel looked empty. A fix applied to one surface and
not the other is a fix that comes back; there is now one place to fix.

What the browser deliberately does not own is **text entry**. It holds no
text. A verb that needs typing resolves to `ChatKeyAction::Compose` carrying a
`ChatComposeSeed`, and the host materializes the editor:

| Host | `Compose` becomes |
|---|---|
| `ChatDialog` | its own bounded composer (`ChatMode::Compose` / `Edit`) |
| `ChatPanel` | `TuiMsg::ChatComposerSeed` — arms the shared composer |

That is the entire difference between the surfaces: where the caret lives,
not what the keys do.

**The armed seed.** `PromptState::chat_seed` records what the composer's text
*means* (a reply target, or a body being replaced with its captured
revision) — not a second draft. While armed it **outranks panel focus** in
`App::input_target`: pressing `r` means "this is a reply to *that* message",
so honouring a later focus move would turn the pre-filled `@name ` into an
agent prompt. The badge shows `[CHAT]` plus `[REPLY]`/`[EDIT]` for exactly as
long as the seed is armed, and `Esc` in Normal mode cancels it — clearing the
*meaning*, never the text. `route_composer_to_chat` consumes the seed and
clears it after the `start_chat_send`/`start_chat_edit` seam runs, so the
target belongs to exactly one send.

**`Esc` in the chat panel cancels the context, not the focus.** The browser's
`ChatKeyAction::Exit` means "leave this surface", and the two surfaces read it
differently: the `/chat` window closes, while the panel cannot — `Esc` is the
mode switch and never takes the keyboard away from a panel. So the panel maps
it to `TuiMsg::CancelChatComposer`, which drops the armed seed and keeps the
typed text. The browser stays the single owner of the keymap and the app stays
the single owner of the context; the panel names an intent rather than
reaching into prompt state.

A bare `q` inside the chat panel is **inert**. The browser maps `q` to its own
`Exit` so the `/chat` window can be closed with it, and the panel filters the
key out rather than inheriting a gesture meant for a different surface: `q` is
the program's quit key, `Shift+Q` is the panel exit, and a focused panel owns
the keyboard, so `q` there does neither.

**`@` is not the same trigger in both destinations.** Against the agent
session `@` opens the agent/file completion popup and Enter accepts. Against
chat it is a mention. The completion layer claims Enter first, so leaving the
popup enabled in chat would make Enter insert an agent name instead of
sending — and since `r` seeds the composer with `@author `, every reply
started by one keypress would have had its Enter eaten. `update_completions`
skips the `@` branch when `input_target() == Chat`.

**Selection contrast.** `theme.selection` is a *background*; every selected
surface in the TUI pairs it with a foreground. The chat surfaces used it as a
foreground, which painted the author's name dark-on-dark — styled, and
unreadable. Selection is now `fg(foreground).bg(selection)` and padded to the
row width so it reads as a full-width bar. Unselected bodies are `foreground`
rather than `muted`: dimming the whole transcript whenever nothing was unread
made the common case the unreadable one.

**Tail-follow.** `ChatBrowser::follow_tail` starts `true`, so a surface opens
on the newest message and keeps following arrivals. `k` unpins (history stops
moving under the user), `j` past the newest re-pins, `G` re-pins. `sync` runs
on every render and every snapshot, not just on navigation, so a message
arriving while the user is pinned moves them with it.

**One producer of the rows.** `ChatBrowser::rows` is the only producer of
`ChatRow`s. It caches the whole model against `(sequence, unread, channel,
width, cursor, theme)` — `sequence` is the reducer's own counter on the panel
and the applied-snapshot revision in the window — and hands both surfaces a
borrow of it plus the viewport anchor it derived when the model was built.
Both surfaces draw through `window_lines`, which **borrows** the cached text:
`Paragraph` needs an owned `Vec<Line>`, so a draw materializes the visible
window once, but it allocates no `String`. A frame that changed nothing
therefore wraps nothing, rebuilds nothing and reverse-scans nothing, while a
redaction or an edit — which moves the sequence without changing the window's
length, the marker, the width or the cursor — is re-rendered on the next
frame. The two surfaces keep **separate** caches because each browser owns its
own cursor; a shared cache would serve one surface's selection to the other.

**Contextual keys live in the space menu, not above the input.**
`SidePanel::composer_hints` returns the verbs the active panel owns and
`App::panel_hint_entries` exposes them as that panel's contextual space-menu
entries. On the composer the menu shows the live composer verbs, `y copy
selection` when a selection exists, `? help` and the turn stop/start control;
on the editor route it shows the configured `EditorKeymap` menu; on the file
tree it shows the tree keys; a surface with no contextual actions paints
`(no actions)`. The files tree and docked Files panel menu additionally
publishes nested `p` (`path`: `f` full path / `r` relative path) and `g`
(`git`: `i` add to `.gitignore` / `e` add to `.git/info/exclude`) submenus
whose entries follow the selected row and bound-root availability. The menu is
toggled by bare `space` in a navigation surface
(`App::open_space_menu_on` / `App::close_space_menu`), closes on `Esc`, a
modal, a route/tab/session switch or a blocked text field, and stays open
while panel-selection chords retarget it to the newly selected panel (a
retarget clears the submenu path and recomputes the root entries).
`App::reconcile_space_menu` is the single visibility authority and
`render_space_menu_overlay` paints the shared
`components::space_menu::render_space_menu` last, anchored lower right, so it
sits on top of every panel and never reserves layout.

**A docked panel advertises itself before you go in — but only a *hosted* one.**
The host used to return `None` for any unfocused panel, so a docked `/files`
showed its keymap only after the user had already guessed the keys correctly. It
now asks every panel regardless of focus and passes honest focus state plus the
edge it is docked to, so the hints can lead with the gesture that makes the verbs
live — `Files · Shift+→/Shift+L in · j/k move · …` — and swap that for
`Shift+← back` once the panel holds the keyboard. The gesture comes from
`PanelPlacement::toward`/`away` and `PanelDirection::gesture_key`, the same
values the dispatcher parses, so it cannot name a key that does not work there.

**The exception is by kind, and the Terminal panel is on the declining side.**
That "advertise without the keyboard" contract belongs to a **hosted** panel —
an adopted box whose verbs exist nowhere else. A **bespoke** panel holds a live
projection the reader can already see and whose chrome names it, so it declines
when it does not hold the keyboard, and its hints are absent. The terminal panel
was the one panel keeping an unfocused branch, and the branch outlived its
reasoning: `"TERM · focus to scroll, select and type"` — and the
`Shift+←/→` gesture it advertised — all need the keyboard the composer had just
taken, so the hints persisted above the LLM buffer describing a terminal the
reader was not in. `TerminalPanel::composer_hints` now answers `None` when
`!hints.focused`.

**The layout does not move for a menu or a panel switch.** `session_layout`
gives the prompt chunk a fixed, bottom-anchored height; with the hint row
removed, the strips carved from its top are the todo strip, tasks overlay,
deliverable card and transient banner, in that order. Opening or closing the
space menu, or switching panels while it is open, changes no claim and no
rect: the overlay paints over the frame and the transcript and composer stay
where they are.

What each panel does when it does *not* have the keyboard is the panel's own
decision, and the split is deliberate. The session, chat, help and agents
panels decline — a pre-docked session column is on screen from the first frame
of every session, and making it announce itself would put a key line nobody
asked for permanently under the composer. A panel the user *docked* speaks.
An empty panel says nothing either way: `focus` refuses one, so its verbs are
unreachable and naming the command that would load it is advice for someone who
is not in that column.

**Panel manager** (`Shift+S`): a box listing every
registered panel with its `label`, its `hint`, and the digit already bound to
it. It carries **NOR/INS**, like every other dockable box, because it has to
answer two questions whose keys collide. It opens in **Normal** — it is reached
with a Normal-mode chord and is read before it is typed into, and opening it in
Insert made `j`/`k` filter text, which is indistinguishable from a dead pane.

- **Normal** — `j`/`k`/`↑`/`↓`/`PgUp`/`PgDn` move the highlight;
  `Shift+H/J/K/L` or `Shift+←/→/↑/↓` **put the highlighted panel on that edge**;
  `Enter` loads it onto the bracketed edge; `1`-`9`/`0` bind and persist it;
  `p` steps the bracketed edge; `i`/`a` starts the filter.
- **Insert** — type to filter, `Backspace` edits, `Esc` returns to Normal with
  the query intact. `Esc` from Normal clears the filter first and closes only
  when there is nothing to clear.

The Normal directional is the reason the box needs a mode of its own. `Shift+H`
is the letter `H`, so resolving it as a gesture unconditionally is wrong in a
box with a query buffer — but gating it on Normal buys something the other
boxes do not have, because there the gesture is free to mean *move the
highlighted panel* rather than *dock this box*. It is deliberately **not**
`TuiMsg::MoveDirection`: that resolves the keyboard position between the edges
already in use, which is the wrong question while the manager is modal, since
no panel is focused to move.

Moving and loading stay separate acts (`MovePanelTo` vs `SelectPanel`) for the
same reason walking the panel list never materializes an empty panel: a gesture
that silently starts a daemon load is not a positioning gesture. The box stays
open across a move — arranging three panels is one continuous act, and closing
would throw away the list mid-arrangement.

The highlight indexes [`SidePanelId::ALL`], not the filtered view, so filtering
narrows what is *visible* without renumbering what `Enter` and the digits act
on.

Three ordering rules, all load-bearing:

- **The manager hotkey is answered before the panel and before the modal.**
  A focused panel would otherwise swallow the manager key and trap the user
  inside the panel they opened it to leave; a *dialog* would swallow it too
  and stack a second manager behind the first. `App::on_key` therefore
  intercepts `InputAction::OpenPanelManager` ahead of the modal
  short-circuit when the manager is the active dialog, and
  `commands::panels::handle_panel_key` matches it before delegating to the
  panel. This is load-bearing rather than tidy: `Ctrl+Alt+W` is retired, so
  `Shift+S` is the only *chord*, and a panel that consumed it would leave no
  way to reach the switcher from inside a panel at all. `/panels` is the
  second route — the chord alone would strand the manager in Normal mode,
  since `Shift+S` is the letter `S` in Insert and has to stay typeable.
- **A toast is a floating overlay at the frame's top right, never a composer
  strip.** `FrameClaims::toast_rows` bounds its height and `FramePlan::toast`
  publishes the rect — flush right, starting at the transcript's first row — so
  it covers panel columns and transcript rows instead of taking a row from
  either. `/logs` retains the durable record.
- **Opening the manager does not take focus; committing does.** If opening
  stole the keyboard, a user who pressed it from the composer and then
  cancelled would find their next keystroke going to a panel they never
  chose.
- **A panel refuses focus only when it has nothing at all to show.** Chat with
  no bound project leaves the keyboard in the composer rather than swallowing
  it. Terminal is deliberately the exception: `i` either takes the keyboard of
  a terminal that exists or starts a shell, so it always has something to do.
  Refusing there was the dead end — an empty panel takes no keys, so the `i`
  that would have fixed it never arrived.

**Saved hotkeys.** The manager's digits persist as `panel_hotkeys` in
`codegg.json` (`{"1": "chat"}`), written through `Config::save_global` — the
theme's path, because a panel hotkey is a per-user preference and
`Config::save` would confine it to the nearest project config. They are
recalled with `Ctrl+1`…`Ctrl+0`, resolved in `App::on_key` *before* the
focused panel: a panel that swallowed the only key that leaves it would trap
the user. An unbound slot is consumed anyway, so the digit range stays the
manager's and never leaks into the composer.

These bindings are deliberately **not** in the static binding table. That
table is keyed by key name and configurable via `ActionKey`; these are
assigned at runtime by digit, which no `ActionKey` can express.

**Why `Ctrl`, not `Cmd`.** `Cmd+1` is the natural spelling and it cannot work
in a terminal — crossterm reports no Super/Meta modifier here, `parse_key`
understands only CONTROL/SHIFT/ALT, and terminals that pass a meta byte
through disagree about the encoding. `Ctrl` is the family that is reliably
delivered, the same reason the chord family is `{CONTROL, ALT}`.

Committing to Chat also re-resolves the project binding first: the host has
no app access, so it would otherwise find the panel unbound and refuse to
focus it, leaving the selection looking inert.

`Ctrl+B` toggles the panel on the **selected** edge and focuses it; it leaves
every other edge alone, and only hands back the keyboard when the edge it
collapsed was the one holding it. `InputAction::ToggleSidebar` keeps its
original name so persisted user keybindings do not break. `Ctrl+Alt+S`
enters sidebar focus; `Shift+S` (Normal mode only) or `/panels` from anywhere
opens the panel manager.

**Chord contract.** Multi-modifier chords are `{CONTROL, ALT}` only. A bare
`Ctrl+<letter>` is unusable because every free bare Ctrl letter is a terminal
control character (Ctrl+H backspace, Ctrl+I tab, Ctrl+J newline, Ctrl+M enter,
Ctrl+V literal-next, Ctrl+Z suspend). `Ctrl+Shift+<letter>` is **also**
unusable, for a subtler reason: the app never pushes keyboard-enhancement
flags (`crates/codegg-tui/src/terminal.rs` enables raw mode, bracketed paste, and mouse
capture only), so the terminal is in legacy xterm encoding where
`Ctrl+Shift+W` and `Ctrl+W` are the same byte `0x17`. crossterm reports
`Char('w')` with CONTROL only, the `(CONTROL|SHIFT, Char('W'))` binding is
unreachable, and the key silently falls through to whichever action owns the
bare-Ctrl twin — the panel switcher fired `CloseSession`. `Ctrl+Alt+<letter>`
has no such collision: legacy encoding sends `ESC` plus one control byte, so
crossterm reports CONTROL|ALT and the pair is unambiguous against both bare
`Ctrl+W` and bare `Alt+W`. `crates/codegg-tui/tests/tui_render/modifier_chords.inc` asserts the whole set
stays disjoint from their unshifted twins.

This affects every multi-modifier chord, not just the panel switcher: sidebar
focus (`Ctrl+Alt+S`), model cycling (`Ctrl+P` / `Ctrl+Alt+P`), TTS stop
(`Ctrl+Alt+Y`), fullscreen (`Ctrl+Alt+F`), and project-tab navigation
(`Ctrl+Alt+N` / `Ctrl+Alt+B`). Function keys and `Ctrl+]` were rejected as
fallbacks: F1–F12 are intercepted by macOS for brightness/volume unless
"Use F1, F2 as standard function keys" is enabled, and `Ctrl+]` is already
the leave-terminal-focus chord.

Entering `Route::Workspace` still auto-selects the Chat panel, preserving the
M005 behaviour, but the choice is the user's afterwards: `Shift+S` can
switch away and back without re-entering the view.

### Chat side panel (`crates/codegg-tui/src/panels/chat.rs`)

A peer of the `/chat` window (`components/dialogs/chat.rs`) — the same
workflow in a more convenient place — built on the **same**
`ChatBrowser`, not a parallel implementation. The slash commands stay
available so the two can be compared. Both read the same `ChatState`
projection and emit the same `TuiMsg` intents through the same `start_chat_*`
seams, and both have the full verb set: `j`/`k` move, `g`/`G`/`Home`/`End`
jump, PageUp/PageDown and `Ctrl+U`/`Ctrl+D` page, `r` reply, `e` edit, `X`
redact, `m` mark-read, `u` load older, `R` refresh, `[`/`]` switch channel.

In the Workspace route, the tree remains the single project-selection authority:
movement and filter-clamped selection rebind this panel and request history through
the existing chat seam. A bound project with no cached entry paints its typed status
(loading, error, or unavailable) rather than treating absence as refusal.

**The panel holds no composer buffer — and that is the only difference.**
The bottom composer is the single input surface for both targets, and two live
text buffers would put two cursors on screen with nothing to say which one
`Enter` would use. `i`/`a`/`Enter` (nothing to prefill) pass through to the
composer; `r`/`e` emit `TuiMsg::ChatComposerSeed`, which arms the composer and
switches it to Insert — see
[One chat browser, two surfaces](#one-chat-browser-two-surfaces-src-tuichat_browserrs).

Bodies hard-wrap through `wrap::wrap_to_strings` with continuation lines
indented under the first body column. The panel has **no in-panel keybar**:
its keys are exposed through `SidePanel::composer_hints` and appear in the
panel's contextual space menu, so they sit beside the input they modify
rather than inside the panel they apply to.

Invariants carried over from the window:

- **The destination row is unconditional and names the armed target.** It
  draws `▸ CHAT ↵ sends here · Shift+← back` when focused and bound, drops the
  `▸` marker when blurred, and shows `No project bound` in the body rather
  than an armed-looking row when nothing is bound. Collapsing this row is what
  previously made "which panel has the keyboard" unobservable.
- **The panel's own `bound` flag gates rendering**, not just the context's
  project. `sync_chat_panel_project` sets both in lockstep, but a panel that
  has been told it is unbound must not render an armed `CHAT` destination.
- **Paging anchors on the selected message's last wrapped line.** A long
  message can span more rows than the body has, so anchoring on its first
  line would scroll the selection off-screen entirely.

Deliberate presentation divergences from the `/chat` window — the
*interaction* is now identical, and every one of these is about fitting a
narrow column:

- **Enter on an empty composer emits nothing.** `start_chat_send` rejects an
  empty body with a warning toast, so forwarding it would make a stray Enter
  on an untouched composer shout about a message the user never wrote.
- **The status row leads with `✗` and no "send failed:" label.** At 28 inner
  columns the label would push the reason — the part the user needs — off the
  end of the row.
- **There is no manual refresh key.** The `/chat` window keeps `R`; the panel
  does not.

**The destination row is unconditional** — see the chat panel section above. It
replaced the panel's own `NOR`/`INS` composer row once the panel became a
viewer; the badge moved to the bottom composer, which now renders
`[NOR|INS] [agent] [BUILD] [CHAT]` and owns both the mode and the armed
destination.

**The `/chat` window keeps its own mode badge and composer.** It reserves the
composer row in *both* modes (it previously reserved zero rows in Normal mode)
and draws an inverse-video `NOR`/`INS` badge, with `press i to type` in Normal
mode. Two further rules there are load-bearing:

- The composer renders `before + caret + after`. It used to assign the buffer
  into a `text` local and then drop it: the empty case rendered a bare caret
  and the non-empty case rendered only the slice *after* the caret, so every
  character typed left of the cursor was never drawn. That, not the missing
  row, is why "typing in the input box does not display" reproduced even in
  Compose mode.
- The placeholder is a fallback shown only when the buffer is empty, dimmed so
  it cannot be mistaken for typed text.

Making either visible is a support-question fix, not decoration: a mode the
user cannot observe is indistinguishable from a broken input.

**Refresh is event-driven.** The panel renders `ChatState` live rather than
holding a snapshot, and `refresh_chat_panel` re-binds the panel to the current
project before returning. Daemon events (`on_chat_message_committed` /
`_edited` / `_redacted`) already push into the reducer, so a message committed by
another client appears without a keystroke. `R` was removed because a visible
refresh command implies a staleness the projection does not have — a manual sync
is still available as `/chat history`.

#### Help dialog search

`HelpDialog` is a **searchable** keybinding list, not a scrolling wall of text.
Finding one binding used to require scrolling an undifferentiated list, which is
the wrong shape for a list whose length is set by the build.

Layout is four rows: title, filter, content, footer. The filter row is always
visible and reads `type to filter keybindings…` when idle, so the affordance is
discoverable without pressing anything first. While filtering it shows the query,
a caret, and an `n/total` match count.

- **Printable keys filter.** Whitespace-separated terms are ANDed against the
  key, action, section, and condition fields, case-insensitively, so `ctrl alt`
  narrows rather than widens. `j`/`k` are typeable rather than navigational —
  they have to be searchable to find "jump" — so scrolling is on arrows,
  PageUp/PageDown, Home, and End.
- **Esc is two-stage.** The first Esc clears the filter; the second closes. A
  single Esc never discards a query the user is midway through typing.
- **The query is bounded** at 64 characters so a held-down key cannot grow
  dialog state without limit.
- **New query resets scroll to the top.** A narrowed list is otherwise left
  scrolled past its own end.

Rows come from `help_entries_for_mode`, with the vim-mode gating rule applied
identically to `build_help_lines` so filtering cannot surface an entry the
unfiltered view hides. When the query is empty the dialog renders
`build_help_lines` output unchanged, so the idle view is byte-identical to the
pre-filter dialog.

`HelpDialog::new` accepts pre-rendered `Vec<String>` lines and therefore has no
structured rows; filtering is inert there and scrolling still works.

### Keyboard sidebar and subagent inspection (M009)

### Session panel vitals and ordered sections (P001)

`App::build_session_vitals` prepares display-only facts from cached session, projection, and agent state. `SessionVitals::paint` turns those facts into lines; `SidebarWidget::content_lines` adds them to the existing panel content model. The panel continues to use its one paragraph, scroll clamp, and scrollbar.

| Readout | Source and rule |
|---|---|
| Status | `App::build_status_summary().status`, using the existing status vocabulary. |
| Last turn | The newest completed `TurnProjection.updated_at`; if the projection has not recorded the matching completion, use the selected session's `CoreEvent::TurnCompleted` receipt time. Never use another session's event. |
| Session | `Session.id`, shortened to its first eight characters. |
| Model / provider | `agent_state.current_model`, split at `/`; empty components are absent. |
| Thinking | The selected reasoning mode's existing detail label. |
| Context | Session context tokens plus live output tokens; the limit comes from the active turn, falling back to the session limit. No meter or percentage without a resolved positive limit. |
| Cache | Prefer the active or most recent projection turn's input and cached-token fields; when its completed-turn projection is missing, use the selected session's `CoreEvent::TurnCompleted` usage. Show only with both values and positive input; READ is cached tokens, NEW is saturating `input - cached`, and HIT is cached/input rounded to the nearest integer and bounded to 100. No cache-write count is available. |
| Speed | Prefer projection throughput: output tokens divided by the completed turn's positive `updated_at - started_at` span and rounded to nearest integer tokens/second. If the completed projection is missing, use CoreEvent output tokens only when the same `(session_id, turn_id)` has a `TurnStarted` monotonic start; `working_since` is watchdog-only and never a speed source. This is whole-turn wall-clock throughput, not provider decode speed. The projection sparkline uses recent completed turns (up to 24 valid samples) and needs at least two samples. |

`recent_turns` is a bounded window, not a total-turn count; do not present its length as a session total. `context_percentage` is the single arithmetic site shared with the footer, whose rendered row remains unchanged. The default vitals block is bounded by `SESSION_VITALS_ROW_BUDGET` (20 rows), required, and placed before selectable sections. `SessionPanelSelection` preserves configured order, requires `vitals`, and drops unknown IDs; selection controls the order of the remaining blocks.

`SidebarWidget` is a bounded projection/index, not an owner of run, job, or
worktree state. Its `SidebarFocusTarget` identities are logical rows (section,
subagent task, job, MCP server, file-change, tool-program, convergence, snippet
or skill IDs), so keyboard navigation and mouse hit testing resolve the same
target even when scrolling or collapse changes rendered line positions. Paint,
hit testing and keyboard focus all walk the same `SessionPanelSelection` order,
so the rows a user walks are the rows they see. Selection is presentation-only
and is cleared when the active project scope changes.

**A focusable row has an action** (invariant I5). The focus list is built
from the rows whose activation is not a no-op, and the `SidebarFocusTarget`
variants are exactly that set — a variant that cannot be produced would be a
variant that lied. A **todo row** is not one of them: `activate_focused`
resolved it to `SidebarActivation::None`, so the selection highlight was
painted on a row where `Enter` did nothing and `j`/`k` walked through every
one of them. The `Todos` **section header** stays focusable and still folds
the section; the rows do not. The mouse map (`line_targets`) is a different
map and keeps its todo entries, so hovering, tooltips, and click resolution on
a todo row are unchanged. A hovered todo therefore resolves to the **header**
rather than to a target the focus list cannot produce — resolving it to
nothing would clear the focus and make the next navigation key jump to index
0, yanking the panel to the top. The `Ctrl+T` overlay is the deliberate
opposite: there a todo row *is* actionable, so it stays selectable there.

Normal-mode `Space` opens help — a **searchable** keybinding list (see
[Help dialog search](#help-dialog-search)) — and `Ctrl+Alt+S` enters
sidebar focus; `j/k` or the arrow keys move and wrap at the first and last
focusable row, PageUp/PageDown move by a bounded viewport step, `h/l`
collapse/expand the focused section, Space toggles a collapsible section,
Enter activates the focused row (toggling a section, opening a subagent tab,
job detail or the MCP servers dialog, activating a skill, or inserting a
snippet), and Esc returns focus to the prompt. `Ctrl+B` toggles the sidebar
and focuses it when opened; `Ctrl+T` is reserved for the todo strip above the
input. `Ctrl+Alt+S` is used for sidebar focus under the chord contract above.
Modal dialogs remain above this surface under the canonical `FocusManager`.

The Session panel's primary sections are **Todos, Subagents, Jobs, MCP
servers, Skills and Snippets**, in that order in the default
`SessionPanelSelection`; the section editor can reorder them, and paint,
hit-testing and keyboard focus all follow the selection order. Every one of
the six uses the same collapsible header (`collapsible_header_for`), focus
highlight (`with_row_style`) and row layout: its header is focusable, Enter or
Space toggles collapse, `h`/`l` folds or unfolds it, and a collapsed section
keeps its header while hiding its rows. Empty or unavailable sections keep
their header and render their existing empty-state row. MCP server rows are
focusable and Enter opens the MCP servers dialog (`TuiMsg::OpenMcpDialog`);
Skills rows activate the named skill; Snippet rows insert their title; a
toggled section header returns to the same activation. The former **Agent
Runs** section is removed from the sessions panel: `agent-runs` is no longer a
registered section ID, its paint, hit targets, focus targets and activation
variant are gone, and Subagents is the panel's single delegated-run surface.
The projection's `agent_runs`, `run_groups` and `agent_tree` fields remain
available to other surfaces, including the run-detail dialog opened from the
sessions overlay.

**Subagent and job sections** sit between `Todos` and the MCP/Skills/Snippets
sections, so the three "what is this waiting on" surfaces read as one block and
match the overlay's todos → subagents → jobs order. Rows come from the **same
`SubagentRow` vector** already handed to `SubagentState::set_rows` for the main
buffer strip and the overlay: one derived value rendered three ways, which is
what guarantees one name per subagent across surfaces. Jobs come from
`snapshot.jobs` filtered by the shared `state::tasks::is_live_state`, so
"waiting on" is one rule rather than two that drift.

Three properties here are deliberate, and each has a test named after it:

- **A job row opens job detail.** `Enter` on a job row resolves to
  `SidebarActivation::InspectJob` → `TuiMsg::OpenJobDetail`, the same lazy
  job-detail dialog the overlay opens; it never reaches the composer.
- **Job focus targets key on `job_id`, not list index.** Jobs are upserted
  *and* filtered to live states, so an earlier job finishing shifts every
  later index down by one; an index-keyed target would silently move focus onto
  a different job and then activate it. Todos and file changes still use
  indices because the projection only appends to them.
- **The subagent section keeps terminal rows.** Filtering here — as the overlay
  does — would make a finished subagent vanish while its tab may still be open,
  which is the exact failure D3 asks to watch for. Status is drawn per row
  instead, and when the projection drops the subagent the row goes and the tab
  shows its `Detached` state. This settles D3 in favour of agreement with the
  tab set.

A missing snapshot does **not** clear the subagent section: `set_subagents` is
called only with rows an arriving snapshot reported, matching
`SubagentState::set_rows`. A projection that has not spoken is not evidence that
no subagents exist. Jobs do clear, consistent with the sidebar's neighbouring
setters.

Routing is the ordinary panel path — `SidebarActivation::InspectSubagent` →
`PanelKey::Intent(TuiMsg::OpenSubagentTab)` → `App::open_subagent_tab`. The
panel never calls `process_msg` itself; only `App::on_mouse`'s
`ClickTarget::Sidebar` arm does, which is what keeps the click and Enter routes
identical (`a_clicked_subagent_row_opens_the_same_tab_as_enter`).

### Session panel section editor (P003)

The focused Session panel owns plain `e` in Normal mode and opens the section
editor over the panel. The editor has its own dialog identity —
`Dialog::SessionPanelSections` and `DialogType::SessionPanelSections` — so it
is not the status-line box, is not a double-click confirm, and never docks as
a panel. `SessionPanelSectionsDialog` holds a copy of the selection it opened
with; the preference itself stays owned by `commands/appearance.rs`.

| Gesture | Effect |
|---|---|
| `Space` | Toggles the highlighted section in the live selection. The required `vitals` section refuses with a visible notice and the live selection is unchanged. |
| `J` / `K` | Moves the highlighted **selected** section one position within the flat ordered list of selected sections. A section that is not selected refuses with a visible notice. |
| `h` / `l` | Pages the list. Read only in Normal mode; in the filter's Insert mode they are text. |
| `Ctrl+U` / `Ctrl+D` | Page outcomes of the shared `ListFilter`, so every list box that consumes the filter pages. |
| `Enter` | The only writer: it routes the live ids to `commit_session_panel_sections` and closes the box. |
| `Esc` | Leaves the filter's Insert mode first; in Normal mode it restores the ids and the order captured on open. |

The selected sections form one flat ordered list; `J`/`K` reorders within that
list. Unselected sections cannot be reordered and remain in registry order.

The **live preview** is the one deliberate divergence from `/statusline`.
`/statusline` previews a composed footer row; a panel's section set has no
composed artefact, so the preview is the panel itself: a toggle writes the
live selection immediately through `TuiMsg::SessionPanelSectionsPreview`, and
the panel behind the box repaints before `Enter`. `Enter` remains the only
writer, as it is for `/statusline`, and a failed write leaves the live
selection changed and toasts — a rollback would contradict what the user can
see. `Esc` restores the ids it opened with, including their order.

The editor declares `DialogEscDisposition::PreserveInsert`, so the modal host
does not close the box out from under a filter that is still in Insert mode.
`e` is a Normal-mode panel gesture: the Session panel does not claim
Insert-mode keys, so `e` typed while the composer owns Insert stays composer
text, and `e` typed into the editor's own filter is filter text.

### MCP server summary section (P002)

The Session panel obtains its MCP summary through `CoreRequest::McpServersGet` at
active-session binding, not while rendering. An unchanged binding is
deduplicated; reconnect forces a fresh read. The TUI accepts a completion only
when both its session and request identity still match, so a late result cannot
restore rows from a previous session.

The section renders the daemon-provided name, origin, state, error text when
applicable, and tool count. The daemon and sidebar each bound rows to 64
(`MAX_MCP_SERVER_SUMMARIES`, `MAX_SIDEBAR_MCP_ROWS`); `total_count` remains the
full table size. The header counts painted rows, and a remainder line states how
many rows were omitted. An authoritative empty table says "No MCP servers"; a
missing service, refusal, unexpected response or transport failure says "MCP
servers unavailable". Neither state is represented as a zero count. The header
is collapsible and each row is focusable; Enter on a row resolves to
`SidebarActivation::OpenMcp` → `TuiMsg::OpenMcpDialog` and opens `/mcps`'s MCP
servers dialog, which consumes the same daemon-backed list cached by
`SidebarWidget::mcp_server_list`: an unavailable snapshot is distinct from an
authoritative empty list. The section itself does not connect, disconnect or
mutate servers. The daemon summary does not include tool/resource names or
OAuth capability, so the dialog marks those details unavailable rather than
reporting an empty inventory.

### Skills catalogue section (P002)

The Session panel reads Skills from the **daemon's skill catalogue**, not from
the agent asset snapshot. `crates/codegg-tui/src/commands/skills_sidebar.rs::refresh_for_binding`
issues `CoreRequest::SkillCatalogueList` with a `SkillCatalogueRequestDto` naming the
bound project and the row bound; the daemon answers `CoreResponse::SkillCatalogueList`
carrying a `SkillCatalogueDto`. The read is issued at binding and deduplicated
against the current binding; a late completion is applied only when the
session, project and request identity still match, so a previous session's
catalogue cannot restore rows.

The daemon handler `src/core/daemon_reads.rs::handle_skill_catalogue_request`
resolves the project's workspace root from its durable bindings and builds the
catalogue with `build_skill_catalogue`, which discovers through
`crate::skills::AssetRegistry`. A client may narrow the entry bound but never
widen it: the daemon clamps `max_entries` to `MAX_SKILL_CATALOGUE_ENTRIES`.
`total` is the full registry size; the rows carry name, description, source and
content digest. The source label distinguishes project, global, configured,
plugin and native kinds.

The operation is authorized as `skill_catalogue_list` with `ScopeKind::DirectProject`
and `Capability::ProjectRead` — project-scoped inert metadata, never a body or
a path.

The section renders a bounded row per skill. A missing catalogue (absent
daemon, refusal, unexpected response, or a catalogue for another project) says
"Skills unavailable"; an authoritative empty catalogue says "No skills";
otherwise the header counts the rows shown and a remainder line states how many
were omitted. The section never reports a loaded-skill count. Its header is
collapsible and each row is focusable; Enter on a row activates the named
skill through `SidebarActivation::Skill` and `dispatch_skills`.

### UiState (`crates/codegg-tui/src/app/state/ui.rs:41`)

```rust
pub struct UiState {
    pub theme: Arc<Theme>,
    pub layout: TuiLayout,
    pub sidebar_visible: bool,
    pub tree_focused: bool,
    pub auto_scroll: bool,
    pub show_thinking: bool,
    /// The extended-thinking selection (`/reasoning`), projected from the
    /// **daemon-owned** selection.
    ///
    /// The daemon resolves the selection at every turn-admission path, so
    /// this is a projection: it is corrected from the daemon's response
    /// whenever the two differ, and the daemon's value wins.
    ///
    /// When the selected mode actually requests reasoning
    /// (`ReasoningMode::requests_reasoning`) and the selected model's provider
    /// strips `reasoning_effort` on the wire, the confirmation is raised as a
    /// warning instead of an info toast. The provider is derived from the
    /// first segment of the `provider/model` string via
    /// `App::selected_provider_strips_reasoning`, which consults
    /// `ProviderCapabilities::for_provider` — never a TUI-maintained list. An
    /// unresolvable provider stays silent rather than warning speculatively.
    pub reasoning_mode: ReasoningMode,
    /// The reasoning capability the daemon published for each model it has
    /// resolved, keyed by model id. A model with no entry has **no published
    /// capability**, which reads as "not established" — never as "this model
    /// accepts nothing".
    pub reasoning_capabilities: HashMap<String, ReasoningCapabilityDto>,
    /// The daemon's preference revision, used as the compare-and-set
    /// revision for a reasoning write.
    pub reasoning_preference_revision: Option<u64>,
    /// Request generation for the reasoning read/write path. A stale
    /// completion is dropped rather than applied.
    pub reasoning_request: AsyncUiRequestState,
    pub show_timestamps: bool,
    pub routes: RouteManager,
    pub dialog: Dialog,
    pub command_mode: bool,
    pub input_mode: InputMode,
    pub shutdown_tx: Option<broadcast::Sender<()>>,
    pub help_lines: Vec<String>,
    pub bindings: HashMap<(KeyModifiers, KeyCode), InputAction>,
    pub keybinds: Option<KeybindConfig>,
    pub vim_mode: bool,
    pub mode: AppMode,           // Embedded | RemoteCore { endpoint }
    pub remote_status: Option<String>,
    pub running: bool,
    pub timeline_visible: bool,
    pub timeline_selected: usize,
    pub render_panic_count: usize,
    pub last_render_error: Option<String>,
    pub tts: Tts,
    pub tts_enabled: bool,
    pub fullscreen: bool,
    pub dirty_regions: Vec<Rect>,
    pub resize_debounce: Option<std::time::Instant>,
    pub tts_via_daemon: bool,
    pub diagnostics: TuiDiagnostics,
    pub plugin_ui_caps: PluginUiCapabilities,
    pub subagents: SubagentState,
}
```

### SessionState (`crates/codegg-tui/src/app/state/session.rs:94`)

```rust
pub struct SessionState {
    pub session: Option<Session>,
    pub session_status: SessionStatus,
    pub working_since: Option<Instant>,
    pub running_tool: Option<String>,
    pub active_turn_id: Option<String>,
    pub stopped_turn: Option<String>,
    /// Latched turn failure. Cleared only by `TurnStarted`; `report_turn_error`
    /// writes here, and shell/clipboard/theme feedback must not.
    pub last_error: Option<String>,
    pub token_in: u64,
    pub token_out: u64,
    pub live_output_tokens: u64,
    pub live_output_text: String,
    pub reasoning_tokens: usize,
    pub cached_tokens: u64,
    pub history: VecDeque<HistoryEntry>,
    pub history_pos: Option<usize>,
    pub indexed_files: Arc<RwLock<Vec<String>>>,
    pub project_dir: String,
    pub last_edited_file: Option<String>,
    pub changed_files: Vec<ChangedFile>,
    pub mcp_servers: Vec<(String, String)>,
    pub context_tokens: usize,
    pub context_limit: usize,
    pub compaction_count: usize,
    pub rpm_limit: Option<u64>,
    pub tpm_limit: Option<u64>,
    pub rpm_remaining: Option<u64>,
    pub tpm_remaining: Option<u64>,
    pub permission_pending: bool,
    pub subagent_count: usize,
    pub git_sidebar: GitSidebarState,
    pub user_prompt_queue: VecDeque<String>,
    pub root: Option<String>,
    pub branch: Option<String>,
    pub dirty: bool,
    pub staged_count: usize,
    pub unstaged_count: usize,
    pub untracked_count: usize,
    pub conflicted_count: usize,
    pub ahead: usize,
    pub behind: usize,
    pub operation_state_label: Option<String>,
    pub available_actions: Vec<String>,
    pub conflicted_paths: Vec<String>,
}
```

`context_limit` starts at **0**, and `0` means "unknown" — every reader
(the footer, the stats dialog, the timeline readout) treats it as unknown
rather than dividing by it. `last_error` is the latched turn failure: it is
cleared only by `TurnStarted`, and `report_turn_error` is for turn failures
alone, not for shell, clipboard, or theme feedback.

### AgentState (`crates/codegg-tui/src/app/state/agent.rs:6`)

```rust
pub struct AgentState {
    pub snapshot: Option<Arc<ProjectAssetSnapshot>>,
    pub agents: Vec<Agent>,        // Legacy cache; prefer snapshot
    pub current_agent: usize,
    pub current_model: String,
    pub models: Vec<String>,
    pub model_idx: usize,
    pub plan_mode: bool,
    pub plan_topic: Option<String>,
}
```

### DialogState (`crates/codegg-tui/src/app/state/dialog.rs`)

`DialogState` owns non-visual request metadata, pending authorization, and
async request generations. Mounted modal components are owned by
`FocusManager`; it is the only writable owner used for render and input.
The command palette remains prompt-completion state rather than a modal.

Async request states (all 21 `AsyncUiRequestState` fields):
`import_request`, `research_request`, `session_reload_request`,
`task_list_request`, `task_delete_request`, `task_sheet_request`,
`work_order_create_request`, `work_order_list_request`,
`work_order_reorder_request`, `work_order_mutation_request`,
`work_order_occurrence_request`, `task_model_pref_request`,
`team_request`, `control_request`, `trigger_create_request`,
`trigger_manage_request`, `template_create_request`,
`session_mutation_request`,
`session_messages_request`, `test_run_request`, `terminal_request`.

`DialogState` also holds the M003 Task sheet draft
(`task_schedule_draft`, `None` = closed), the bounded project Task
view cache (`task_view`: rows/summary/lanes/selection/generation —
display only, daemon owns truth), and the M005 Workspace primary-view
cache (`workspace_dashboard: Option<WorkspaceDashboardState>` — rows,
filter/selection, generation, one inline expansion; `None` = view
closed, display only, daemon owns truth). The selected project is an
explicit routing locator (`selected_project_id`, generation + reconnect
guarded); `workspace_focus` (`Composer`/`Chat`) owns input focus while
`Route::Workspace` is active.

Pending fields: `permission_perm_id`, `permission_queue` (approvals waiting
behind the one on screen — see *Pending approvals are a queue*),
`question_session_id`,
`pending_delete_session`, `pending_archive_session`,
`pending_bulk_delete`, `pending_bulk_delete_ids`,
`pending_bulk_archive`, `pending_bulk_archive_ids`,
`pending_shell_command`, `pending_connection_lifecycle`,
`shell_detail_id`, `terminal_detail_handle`.

Plugin dialogs stored in `PluginUiState`, not `DialogState`.
A single `Dialog::Plugin` variant handles all plugin dialogs.

### Dialog Variants (`crates/codegg-tui/src/app/types.rs:4`)

```rust
pub enum Dialog {
    None, Model, AgentsInfo, Agents, Session, Help(HelpRoute), Tree, Files, Repos,
    Theme, Question, Permission, PanelManager, Mcp, Keybind,
    Share, Import, Template, Connect, ConnectionSelection,
    Context, Cost, Usage, Stats, Goto, Plan, Diff, Confirm,
    ProjectAgentTrust, Review, ResearchBrowser, SecurityReview, SourcePreview,
    ShellShow, Terminal, TaskList, GoalShow, MemoryResults,
    DoctorReport, Logs, Plugin, RunDetail, TestRunHistory, JobDetail, ProjectPicker,
    WorktreePicker, Collaborators, ProjectChat, Team, Control, TeamTokenSecret,
    TaskSchedule, TaskView, TriggerSecret, WorkspaceDashboard, PolicySelector, Queue,
    StatusLine, Snippets, SessionPanelSections,
}
```

60 variants.

The `Terminal` dialog renders one interactive terminal view (M003): an
`InfoDialog` with `InfoType::TerminalShow` driven by the live
`FocusManager` component and `DialogState::terminal_detail_handle`. It is a
projection of the M002 protocol, not a PTY widget: headers describe
link/focus/size/cursor state, output shows the newest bounded lines,
and keyboard bytes reach the process only under explicit focus
(`i` focuses, `Esc` unfocuses, `Esc` again closes with detach).

### DialogType (`crates/codegg-tui/src/components/component.rs::DialogType`)

```rust
pub enum DialogType {
    Share, Model, Agent, Session, Help, Tree, Files, Repos,
    Theme, Permission, PanelManager, Mcp, Question, Diff, Import,
    Template, Connect, ConnectionSelection, Keybind, Context, Cost, Usage,
    Stats, Goto, Plan, Review, Confirm, ProjectAgentTrust, ResearchBrowser,
    SecurityReview, SourcePreview, ShellShow, Terminal, TaskList, GoalShow, MemoryResults,
    DoctorReport, Logs, Plugin, RunDetail, TestRunHistory, JobDetail, Collaborators,
    ProjectChat, Team, Control, TeamTokenSecret, ProjectPicker, WorktreePicker, TaskSchedule,
    TaskView, TriggerSecret, WorkspaceDashboard, PolicySelector, Queue, StatusLine, Snippets,
    SessionPanelSections, Agents, None,
}
```

The mapping table in `crates/codegg-tui/src/dialog_map.rs` derives both
`Dialog` conversions and the optional dock target from one row per variant.
`Dialog::Help(HelpRoute)` carries the route enum, which after ADR-0100 has the
single `HelpRoute::Command` variant; converting through `DialogType::Help`
constructs that same read-only help box, which never copies.

`TaskSchedule` is the WorkOrder scheduling sheet
(`components/dialogs/task_schedule.rs`): seeded buffers for
delay/not-before/repeat, sequential + lane cycling, All/Any join,
catalog-bounded model cycling, policy/workspace/queue summaries, and a
disabled external-trigger row. Tab/Shift+Tab move sheet focus (consumed
by the modal, never the agent selector); `j`/`k` stay unbound. Enter on
Confirm emits `TuiMsg::TaskScheduleConfirm` for App-side validation.

### `/connect` vs `/connections`

`/connect` (`components/dialogs/connect.rs`) adds and configures provider
connections: catalog loading state, provider-list selection with keyboard
(arrows/`j`/`k`/`Enter`/`Esc`) and mouse hit-testing, then the typed form
for the chosen entry (secret-only, optional endpoint override, required
endpoint, or the Eggpool host/port/TLS preset, plus an API-key/bearer
choice when the catalog admits both). Completion is secret-free with
operation-ID stale protection and refreshes the existing
connections/model projections. `/connections`
(`components/dialogs/connection_selection.rs`) only inspects, manages,
and selects already-durable connections; it never collects secrets.
While `loading` is true the dialog renders only the
"Loading connections and models…" placeholder, so `handle_key` accepts
dismissal alone — `d` (delete) and `p` (purge) are single-key destructive
actions with no confirmation, and a blind press during the load window must
not be able to act on rows the user cannot see.

`TaskView` is the project Task view
(`components/dialogs/task_view.rs`): renders the `TaskViewSnapshot`
synced from `DialogState.task_view` (RUNNING / FUTURE-WAITING /
NEEDS-ATTENTION / RECENT). `j`/`k`/arrows navigate, Shift+J/K reorder
waiting lane members, Enter opens materialized sessions (future rows
fetch detail), `r`/`d`/`x`/`u` refresh/detail/cancel/resume.

`WorkspaceDashboard` is the M005 Workspace primary view
(`Route::Workspace`, `commands/workspace_dashboard.rs`,
`app/state/workspace_dashboard.rs`): a non-modal top-level view that
keeps the ordinary bottom Session/Task composer editable and shows
project chat for the selected project in the sidebar region (existing
`ChatState`/`chat.v1`, no second cache). One `WorkspaceDashboard`
aggregate per refresh (never N+1); Up/Down/PgUp/PgDn/Home/End and
Normal-mode `j`/`k`/`g`/`G` navigate, Normal-mode unbound text filters,
`Space` expands one project's running tasks (single bounded
`WorkOrderList`, `Tab` stays composer-mode owned), `Ctrl+R` refreshes,
`Enter` with empty prompt descends to the Task view while `Enter` with
text submits the composer for the selected project, `Esc` blurs chat to
the composer first and leaves the view only from composer focus.
While Workspace is active, composer actions target the selected project, not
the active tab. A missing project **tab** is never a user-visible refusal
(`resolve_composer_target`, `begin_composer_target_resolution`,
`ComposerRefusal`). The resolver reads the target project (explicit Workspace
selection, else the active tab’s project, else the launch project), reuses an
existing matching tab when one exists, or materializes one from an unambiguous
registered workspace binding with a canonical root **before** building the
`UiRouteToken`; an action must never build a route for a tab it has not created
or activated yet. If a current-generation cache is stale or missing and
capacity permits, the view starts or reuses its bounded `ProjectGet` to load the
project’s registered workspace bindings. An explicit workspace/worktree
selection disambiguates multiple workspaces and wins over another tab of the
same project; without one, only a single workspace is unambiguous. Refusals are
data/state only: `NoProject` (no project data), `TabCapacity` (at
`ProjectTabs::is_at_capacity`), `WorkspaceUnavailable` (no unambiguous
registered workspace/root), and `ResolutionInProgress`. Capacity never closes a
user’s tab. The resolver never registers a project or guesses a root, and a
project with no workspace identity is reported rather than materialized into an
empty scope. `ProjectGet` has a three-second local deadline; timeout completes
with an error and clears loading.

A pending action captures the selected project/row/workspace/detail and the
view, generation, and reconnect identities. It resumes only for the matching
completion and unchanged selection, consumes its captured intent once, and
cancels rather than retargeting after a selection change. Outside Workspace,
composer routing still uses the active tab. Chat focus owns draft editing and
Enter-send per project. An empty tab state is defensive in the normal App
lifecycle: construction seeds a compat tab and closing the last tab installs an
empty compat fallback; `ProjectTabs` can still be empty in isolated states. A
missing active tab is reported as missing project data, not as an instruction to
open a tab first.
Event hints mark rows dirty without focus theft; reconnect resyncs; revocation
clears the row and that project's chat cache. Opened by `/projects` and the configurable
`OpenWorkspaceDashboard` action (`Ctrl+O`). The obsolete
`Dialog::WorkspaceDashboard` modal is retained only as a compatibility
shim and is never pushed for normal navigation.

**Workspace cancellation ownership** (post-closure M002): leaving the
view (`leave_workspace_view` or the legacy `Dialog::WorkspaceDashboard`
teardown) cancels only `TuiTaskKind::Workspace` tasks — the dashboard
refresh and inline-expansion fetches spawned by
`commands/workspace_dashboard.rs`. Unrelated generic `Command` tasks
(chat, team administration, control, provider, project/session,
diagnostics, WorkOrders) keep running, per-project chat drafts/cache in
`ChatState` survive, and no daemon turn/job is ever cancelled.
Cancellation is best-effort resource hygiene; the correctness boundary
remains generation/request/reconnect fencing, so a completion racing
with close observes the dropped dashboard state and does nothing.

`Dialog` and `DialogType` have exhaustive compatibility conversions. The
canonical lifecycle identity is the live component's `DialogType`; the
`ui_state.dialog` value is only a derived compatibility mirror.

### Component Trait (`crates/codegg-tui/src/components/component.rs:215`)

```rust
pub trait Component: Send + Any + AsAny {
    fn handle_key(&mut self, key: KeyEvent) -> Option<TuiMsg>;
    fn handles_tab(&self) -> bool { false }
    fn docks_as_viewer(&self) -> bool { false }
    fn keymap_hint(&self) -> Option<String> { None }
    fn render_in_panel(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        self.render(frame, area, theme);
    }
    fn handle_paste(&mut self, _text: String) -> Option<TuiMsg> { None }
    fn preferred_area(&self, available: Rect) -> Rect {
        centered_rect(60, 50, available)
    }
    fn update(&mut self, msg: TuiMsg) -> Option<TuiMsg>;
    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>);
    fn dialog_type(&self) -> DialogType;
    fn is_modal(&self) -> bool { self.dialog_type().is_modal() }
    fn hit_test(&self, _rel_y: usize) -> Option<usize> { None }
    fn set_selected(&mut self, _idx: usize) {}
    fn focus_next(&mut self) {}
    fn focus_prev(&mut self) {}
    fn focusable_count(&self) -> usize { 1 }
    fn focused_index(&self) -> usize { 0 }
    fn set_focused(&mut self, _idx: usize) {}
}
```

Four of these defaults are load-bearing:

- `handles_tab` — `FocusManager::handle_key` forwards `Tab` to the mounted box
  when this is `true` instead of rotating its focus ring; a multi-field form
  moving its own field focus owns `Tab` this way (ADR-0042's interception stays
  the default).
- `docks_as_viewer` — `App::handle_dialog_key` intercepts `Shift+←/→/↑/↓`
  **only** when this is `true`, which is how the plain viewer boxes dock into
  the side column without each re-implementing the check. A dialog with a
  composer, a filter, or its own mode tracking must answer the gesture
  itself, so the default `false` is the safe one.
- `keymap_hint` — the verbs this widget owns, spelled the way this widget
  spells them. The panel host asks for it so the contextual space menu for
  this panel describes **this box** rather than a host-side paraphrase.
- `render_in_panel` — defaults to the modal render. A widget that draws its
  own border, title, or keymap footer overrides this instead of `render`,
  because the host has already painted a border and a title into the same
  rect.

`centered_rect(percent_x, percent_y, area)` lives in the same module and is
the single definition of the centred-popup shape; it was duplicated in
`app/mod.rs` and `components/dialogs/run_detail.rs` before it was lifted
here. It is also the default `preferred_area`, so the percentage shape is
still one function.

### List state and scroll-follow (M009)

A list surface owns its cursor through `ListCursor`
(`crates/codegg-tui/src/components/scroll.rs`): a clamped index plus the `CenteredScroll`
offset it follows, with `ScrollPolicy` naming the rule at the call site.
`Clamp` is the default; `Wrap` exists only for a surface that means it.

Clamped-index and scroll-follow are **one** rule, not two. `index(len)` clamps
on read, so a list that shrinks under a cursor cannot leave it out of range,
and `follow` moves the window only when the index leaves it — composing
`CenteredScroll`, not reimplementing its centring rule. A converted surface
therefore has one arithmetic, one window, and a policy test that names it:
`keybind`, `completion_overlay`, `agent`, `template` and `tree`.

A surface whose rule is genuinely different keeps its own and says why; the
non-adoption list, with a concrete difference per entry, lives in
`plans/closure/tui-modularity-and-render-invariants/009-status.md`. The one
this document names is `McpDialog`: it dispatches over `browse_mode` and
`action_mode` to separate selection fields, which is two lists sharing a box,
not one list with a scroll rule. The plan's third control case,
`ProjectPickerDialog`, is a non-adopter for a different reason: it derives its
window per render instead of storing and following an offset, so the type's
offset would have no reader and adopting that offset would move painted rows.
The worked arithmetic is in the same record.

### Dialog sizing (`crates/codegg-tui/src/components/dialog_size.rs`)

A dialog states a **preference**; the host clamps it. Two verbs, two places,
and neither is optional:

- `Component::preferred_area(&self, available: Rect) -> Rect` is the dialog's
  statement. The default is `centered_rect(60, 50, available)` — the legacy
  popup — so a dialog that does not override it renders exactly as before and
  adoption is a deliberate edit. A preference is a function of `available` and
  the dialog's own state only; it must never read the rect it was last given,
  or a dialog resizes between frames on a live terminal.
- `App::dialog_rect` is the one caller. It asks the mounted dialog for its
  preference and runs it through `dialog_size::clamp_area` once, before
  anything is painted. The rect that is drawn into and the rect the hit test
  reads are the same value because both come from that call, which is what
  lets `ProjectPicker` stop being a special case: it states its bounded
  geometry through the seam like every other dialog.

`clamp_area` is the only code that applies the bounds:

| bound | value | why |
|---|---|---|
| minimum | 20×6 | the I2 size; below it a dialog's own layout declines |
| maximum | 90% of `available`, per axis | a dialog may not take the frame it sits in |
| placement | centred in `available` | the dialog states a size, not a position |

The bounds can cross on a frame narrower than the minimum. The floor wins and
is itself capped by the frame, so the answer is always inside `available`: at
10×3 it is 10×3, and at 20×6 the dialog gets the whole 20×6 frame.

A dialog that adopts the seam states a content height and keeps the legacy
60% width (`dialog_size::preferred_rows`), so adoption never costs a column:

| dialog | preference |
|---|---|
| `ConfirmDialog` | three boxes of 2 + 2 + 3 content rows |
| `QuestionDialog` | title 1 + `max(3, body rows)` + hint 1 |
| `GotoDialog` | 3 rows: input, status, help |
| `ImportDialog` | 10 rows, the busiest state, so the box does not resize as it moves input → preview → done |
| `InfoDialog` | `max(legacy height, 8 + line count)`; a viewer keeps the legacy height as a floor because its content changes while it is open |
| `ProjectPickerDialog` | its existing bounded 64×18 geometry, now reached through the seam |

`Section::owned_height(content_rows)` is where a box's border is counted.
`Section::draw` spends exactly those two rows, so a dialog that sums one
height per box and splits the same rows into layout chunks cannot subtract
the border twice — the failure that silently disabled list scrolling when an
inner rect was passed to something that inset again.

`PermissionDialog` does **not** adopt the seam, and the reason is stated
rather than implied: its detail box holds wrapped text whose row count is a
function of the width it is given, and measuring that during sizing would be
a second measure of the dialog's content per frame. A fixed budget would lose
detail rows at large frames on the approval surface. It declares no
preference and gets the legacy popup.

### FocusManager (`crates/codegg-tui/src/components/component/focus.rs`)

```rust
pub struct FocusManager {
    stack: VecDeque<Box<dyn Component>>,
}
```

Key methods: `push(component) -> bool`, `pop()`, `top()`/`top_mut()`,
`with_dialog(_mut)`, `with_component`, `handle_key(key)`,
`active_dialog_type()`, `len()`. `push` returns `false` and refuses the push
when a component of the same `DialogType` is already mounted, so an async
refresh or a rapid reopen cannot create a hidden second owner. Focus belongs to each component, so nested
push/pop preserves the underlying modal's selection. `Tab` and `Shift-Tab`
wrap against the current component count, including zero and one-control
dialogs.

### TuiMsg (`crates/codegg-tui/src/app/types.rs:155`)

164 variants — synchronous intent from TUI to App, consumed by
`App::process_msg`. The table below groups the principal intents; it is a
grouping, not the full 164-variant list.

| Group | Variants |
|---|---|
| Prompt/navigation | `SubmitPrompt`, `NavigateUp`/`Down`/`Left`/`Right`, `PageUp`, `PageDown`, `Search`, `SearchNext`, `SearchPrev`, `ClearSearch`, `FocusPrompt`, `StashPrompt`, `RestorePrompt` |
| Exit | `Quit` (`q` in Normal mode, `/exit`, Ctrl+Q), `ForceQuit` (Ctrl+C) |
| Text editing | `CharInput`, `Backspace`, `Delete`, `CursorLeft`/`Right`/`Home`/`End` |
| Dialog opening | `OpenModelDialog`, `OpenAgentDialog`, `OpenSessionDialog`, `OpenHelpDialog`, `OpenTreeDialog`, `OpenThemeDialog`, `OpenShareDialog`, `OpenImportDialog`, `OpenDiffDialog`, `OpenSourcePreview`, `OpenRunDetail`, `OpenProjectPicker`, `OpenWorkspaceDashboard`, `CloseDialog` |
| Dialog selection | `SelectModel`, `SelectAgent`, `SelectSession`, `SelectTheme`, `ThemePreviewChanged`, `ThemeCommit`, `ThemeRevert`, `KeybindChanged`, `SelectTemplate`, `GotoMessage`, `CopyShareUrl`, `McpAction`, `ConnectionLifecycle`, `ProviderConnectionsUpdated`, `ProviderConnectionModelsUpdated`, `OpenConnectionRotation` |
| Dialog submit/confirm | `SubmitConnect`, `SubmitPermission`, `SubmitQuestionAnswers`, `SubmitImportPreview`, `ConfirmImport`, `ConfirmResult`, `ConfirmDeleteSession`, `ConfirmArchiveSession`, `ConfirmBulkDelete`, `ConfirmBulkArchive`, `SubmitSelectionUpdate`, `SessionSelectionUpdated` |
| Session lifecycle | `NewSession`, `CloseSession`, `ClearSession`, `CycleAgent`, `CycleModelForward`, `CycleModelBackward`, `ForkSession`, `ForkTreeSession`, `SelectTreeSession`, `UndoDelete`, `Quit` |
| Toggles | `ToggleSidebar`, `ToggleTasksList`, `ToggleFullscreen`, `ToggleReasoning`, `ToggleTts`, `ToggleComposerMode` |
| Project tabs | `NextProjectTab`, `PreviousProjectTab`, `CloseProjectTab`, `SelectProjectTabByIndex` |
| Research/shell/git | `ResearchOpenRun`, `ResearchRefreshRuns`, `ResearchLoadSection`, `SecurityReviewJump`, `ReviewOpenDiff`, `ExternalEditor`, `CopyMessage`, `ShellInclude`, `ShellAsk`, `ShellRerun`, `ShellKill`, `RunRerun`, `RunPromote`, `RunCopyId` |
| Workspace dashboard | `WorkspaceDashboardMove`, `WorkspaceDashboardOpen`, `WorkspaceDashboardRefresh`, `WorkspaceDashboardToggleExpand` |
| Task view | `TaskViewMove`, `TaskViewReorder`, `TaskViewOpen`, `TaskViewRefresh`, `TaskViewCancel`, `TaskViewResume`, `TaskViewDetail` |
| Task schedule / triggers | `TaskScheduleConfirm`, `TaskScheduleMove`, `TaskTriggerSetup`, `TaskTriggerRevoke`, `TaskTriggerRotate`, `TaskTriggerRefresh`, `TriggerSecretClose`, `TeamTokenSecretClose` |

### TuiCommand (`crates/codegg-tui/src/app/commands.rs:56`)

### Esc never quits; exiting is explicit

`Esc` is `InputAction::Cancel`, and `App::cancel()` unwinds exactly one
layer — close the top dialog, else dismiss the completion popup, else
Insert → Normal, else discard a non-empty draft — and then stops. It has
no exit branch. That is deliberate: `Esc` is the reflexive "get me out
of this" key, and binding the last layer to program exit meant one stray
press in Normal mode tore down the whole session and its scrollback.

Exiting is a separate, explicit action with its own binding:

| Key | Action | Notes |
|---|---|---|
| `q` | `Quit` | Normal mode only; Insert mode skips bare-char bindings so `q` still types |
| `/exit` | `Quit` | `command.rs:488`; `quit` and `q` are aliases |
| `Ctrl+C` | `ForceQuit` | Clears the input, then arms the exit |

**Both exits are two-press.** Leaving the program is destructive and one
keystroke away from a stray press, so `q` and `Ctrl+C` each need a **second
press of the same key inside three seconds** (`EXIT_ARM_WINDOW`). The first
`Ctrl+C` clears the field the user was typing into — the meaning the key has
always had on an input — and arms the exit; the second one leaves. The row
above the composer names the key to press again (`press ctrl+c again to exit`,
`press q again to quit`), and the arm expires on its own if the user walks
away.

The expiry needs the event loop to be awake, so `animation_interval` treats an
armed exit as a contributor: without it the timed arm parks on `pending()` and
the confirmation would outlive the window it was made in, and the second press
would be read as a *first* press.

`Ctrl+C` and `Esc` are distinct `InputAction`s (`ForceQuit` was added
for this) so the back-out key and the terminate key cannot drift into
the same behavior again. `Ctrl+C` still dismisses an open dialog before it
arms, so a dialog needs two presses to leave.

### Model selection is durable

The daemon resolves every turn from its durable `SessionSelection`, not
from what the TUI displays. Committing a choice in the `/model` dialog
therefore performs two distinct writes:

1. `App::persist_model_selection` — the last-used **preference**
   (`KEY_MODEL_LAST_USED`), which the next launch restores.
2. `App::persist_durable_model_selection` — `CoreRequest::ModelSelect`,
   the compatibility adapter over the durable `SelectionService` that maps
   a `provider/model` catalog id onto the explicit connection + model the
   daemon stores. It carries the same authorization, audit and CAS
   revision checks as a `SessionSelectionUpdate`.

Only (2) makes the choice take effect on the next turn. When it existed
before (1) alone, the status line, the tab and the preference all showed
the newly chosen model while the turn still ran the previously durable
one — a silent divergence with no error anywhere. A refusal is reported
through `TuiCommand::ModelSelectPersisted`, which re-synchronizes the
display with the authoritative durable value instead of leaving a model
on screen that will not run.

`App::adopt_persisted_tab_model` still restores the launch manifest's
last-used model before a session exists; once the daemon answers,
`App::reconcile_durable_selection` is the inbound direction: the daemon's
durable selection converging on the display. It records a
`DurableModelSelection { session_id, connection_id, connection_display_name,
provider_kind, model_id }` (`app/state/agent.rs`) and resolves the catalog
entry through `ModelDialog::resolve_durable_catalog_entry`, which matches the
bound connection id first and otherwise a compatible provider kind plus model
id while excluding a sibling connection. There is no cross-provider or
suffix-only fallback: when the catalog cannot answer,
`App::reconcile_durable_selection` paints
`ModelDialog::runtime_identity_label` — the normalized provider, qualified as
`provider:connection` only when several active connections share the kind,
plus the model id — rather than leaving a stale previous model on screen. The
label and selection are written to `agent_state.current_model`, the active
tab and both `ModelDialog` copies; the session panel, status bar and sidebar
read `agent_state.current_model`, so they cannot drift apart.

Convergence runs at every point the daemon's answer can change: a
`SessionSelectionLoaded` reply for the active session (another session's
reply can clear only a stored selection matching that session and never
overwrites the active display), a catalog refresh through `App::set_models`,
`TurnStarted` for the active session (which also refreshes the authoritative
selection), and `App::set_session`, which drops the previous session's stored
selection on a session change so it cannot leak into the next session.

Pinned by `scripts/check_model_select_convergence.py` and
`crates/codegg-tui/tests/tui_render/tui_model_selection_persist.inc`.

### The `/models` box: the mode owns the keys, the model owns the levels

The `/models` box (`components/dialogs/model.rs`) is a **filter box with a
mode**, and the mode — not whether a query happens to be typed — decides
what a key means:

| Mode | Keys |
|---|---|
| Normal (the box opens here) | `i`/`a` enter the filter, `↑/↓`/`j`/`k` move across model rows and provider headers, `h`/`l` and `←/→` move the thinking level, `Ctrl+↑/↓` and `PgUp/PgDn` page, `f` toggles the selected model/reasoning combo as a favorite, `Ctrl+f` cycles favorite combos, `Ctrl+r` cycles the highlighted model's reasoning, `Ctrl+p` cycles all filtered models, `Enter` selects a model or collapses/expands the highlighted provider header, `Esc` clears a live filter and closes when there is none |
| Insert | printable characters type into the filter (including `f`), `Backspace` edits it, `↑/↓` navigate, `←/→` move the thinking level, `Ctrl+f`/`Ctrl+r`/`Ctrl+p` still cycle and never type their letter, `Esc` returns to Normal **with the filter intact** |

Three decisions are load-bearing, and each one is a rule about the
operator's hands rather than about the code:

- **The box opens in Normal.** It is read and navigated first; the filter
  is entered deliberately. A box that opened in Insert would take every
  printable key as a filter character and the navigation verbs would be
  unreachable.
- **Esc out of Insert keeps the filter.** The filter is what the operator
  is selecting *through*, so it survives until it is cleared deliberately —
  and the gesture that clears it is Esc again in Normal, which is why the
  footer says "Esc clear filter" while a filter is live. This is the same
  contract the `/help` box answers, and it is why the normalised
  `NOR`/`INS` badge is drawn on the filter row: without the badge, a
  keystroke that does nothing is indistinguishable from a keystroke that
  was swallowed.
- **The level gesture is advertised only when it acts.** A model that
  publishes no ladder offers no level, so the footer names `h/l` only
  while the highlighted model has levels to move through. A footer that
  named a key the box ignores is the I4 invariant's finding, not a
  convenience.

**Favorites are global, daemon-owned preferences (M008).** `/models` opens
with `TuiCommand::ModelFavoritesLoad`; `CoreRequest::ModelFavoritesGet` and
`ModelFavoritesSet { favorites, expected_revision }` read and replace the
principal-scoped list from `ModelFavoriteStore` (migration v105
`model_favorites`, see `architecture/session.md`). A favorite key is
`(connection_id, model_id, reasoning)` — the same model id on another
connection or with another reasoning level is a different favorite. The
dialog never invents a favorite locally: `f` on a model row emits
`TuiMsg::ToggleModelFavorite`, the app sends `TuiCommand::ModelFavoritesSet`
with the last confirmed revision, and only the daemon's
`CoreResponse::ModelFavorites { favorites, revision }` updates
`ui_state.model_favorites`, its revision and both dialog copies. A stale
revision returns `preference_conflict`; the dialog reports
`Favorites not saved: …` in its notice line and enqueues a fresh
`ModelFavoritesLoad`, adopting the daemon's list instead of the guessed one.
A load failure preserves the previous list and reports
`Favorites unavailable: …`. Toggling while the list is still loading queues
a reload and tells the operator to try again; favorites use the dialog
notice rather than a toast site. Favorites paint in a pinned
`★ Favorites (N)` block above the models, each row naming the provider (and
connection display name when distinct) resolved from the connection
projection plus the model and reasoning, marking a combo absent from the
catalog as `(unavailable)` and summarizing overflow rows. Favorites are
independent of collapse state, and collapse never deletes a favorite.

**Provider grouping collapses without deleting state.** Every provider header
is a row in the display model: `↑/↓`/`j`/`k` can land on a header
(`ModelDialog::header_cursor`), and `Enter` there toggles the group's entry in
the session-local collapsed set instead of selecting a model. A collapsed
group paints `▸ {label} (collapsed)` and hides its models; `f` and `Ctrl+r`
on a header explain that a model must be selected, and filtering re-parks the
cursor on a collapsed matching header. Collapse state is per dialog session
and is never persisted or sent to the daemon.

**Cycling chords own their letters in both modes.** `Ctrl+f` walks the
favorite combos in order with wrap, expands a collapsed group to reveal the
target, and reports `No favorites yet — press f on a model to add one` or
`Favorite unavailable: …` without selecting another model; `Ctrl+r` cycles
the highlighted model's reasoning level through the same `cycle_level` path
as `h`/`l`/`←/→`, and `Ctrl+p` cycles all filtered models with wrap (`Ctrl+m` is
byte `0x0D`, Enter, under the chord contract above, so the cycle-all chord uses
`p`, matching the app's `Ctrl+p` model cycle). These
chords are handled before the mode match, so Insert keeps typing literal
`f`/`r`/`m` while the chords still cycle and never enter the filter (or the
Configure tab's add-model fields).

The levels themselves are the **model's own**: the daemon publishes each
model's capability with the catalog, and the box shows exactly that ladder
(`low · high · max` for a model whose gateway publishes `low, high, max`).
A model the daemon published **no** capability for is not shown as having
none: the box renders the known-label ladder and **marks it as a fallback**,
because a muted dash claimed the model accepts no level at all. The known-label
ladder is a convenience vocabulary, not a statement about the model — and
presenting it as the model's option set is what hid `max` from a model that
accepts it. The fallback is therefore marked as one, and a published
capability renders exactly the labels it published and nothing else.

**The map is loaded when the box opens (M001).** The capability map was filled
only by `SessionSelectionLoad`, which the connection dialog's own load
happened to issue — `/models` never asked for it. A session that had never
opened that dialog therefore painted **every** row on the fallback ladder,
including rows whose model the daemon had published a real capability for.
`App::ensure_model_capabilities` asks for the map when the model dialog opens
and the map is incomplete, and the box paints from a snapshot taken at open,
so the snapshot is never half a map. `ModelDialog::ladder` is the one
derivation: `reasoning_options(capability)`, which always yields at least
`Inherit`, so an empty option list is not a state this box may show.

**The mode badge holds a column (M001).** The badge used to be appended
directly behind the typed query, so it moved on every keystroke and a long
query pushed it onto a second row. The body is a wrapped `Paragraph`, so the
badge is now painted at a **fixed column** and the query is clipped to the
room the badge leaves — the badge names the mode in the same place on every
row. The query itself is untouched; only its display is clipped.

A level picked for a model that is not running yet is held in the box and
travels with the selection on Enter (`TuiMsg::SelectModel { reasoning }`),
because the daemon owns **one** selection. A model picked *without* a
level carries none, so re-selecting the model that is already running never
rewrites the daemon's stored choice.

The thinking level is also reachable from the composer: `Ctrl+Alt+T`
(`InputAction::CycleReasoningLevel`) walks the current model's own ladder
through the same command the `/reasoning` slash command reaches, so the
key and the command cannot offer different levels. The chord is bound in
**both** keymaps and is listed in `/help`.

Async commands sent via channel — 245 variants covering: session CRUD,
archive, fork, bulk ops, share, export, rename, undo delete, import,
template creation, session message loading, subagent spawn, task/worktree
operations, memory operations, goal lifecycle, research browser, doctor,
security review, git sidebar, plugin commands, test run, shell operations,
provider connection lifecycle, project catalog, file diff stats, and
completion/result variants for each async operation. Interactive
terminal operations (M003) follow the same pattern:
`TerminalShow` (synchronous render) plus `TerminalCreateFinished`,
`TerminalListFinished`, `TerminalAttachFinished`,
`TerminalResumeFinished`, and `TerminalOpFinished`
(input/resize/detach/terminate/remove) completions, all guarded by
`DialogState::terminal_request` so stale completions are dropped.

Project Work Orders M003 completions follow the same pattern through
`crates/codegg-tui/src/commands/work_orders.rs`: `TaskSheetPrefetched`,
`WorkOrderCreated`, `TaskViewRefreshed`, `TaskOccurrenceLoaded`,
`LaneReordered`, `TaskMutationFinished`, `TaskSessionFocus`,
`TaskModelPrefetched`, `TaskModelPrefSaved`, plus C001 trigger
completions `WorkOrderTriggerCreated`, `WorkOrderTriggersListed`, and
`WorkOrderTriggerRevoked`. Every completion carries its captured
`UiRouteToken` plus request/generation identity; stale ones (tab
switch/close, rebind, reconnect, superseding refresh) drop at apply
time. Slash surface: `/tasks` opens the WorkOrder Task view (capability-gated,
legacy fallback with diagnostic), `/schedules` keeps low-level schedule
diagnostics. The former `/task` spelling retired in M003: the box has one
identity, and a second spelling for the same box is the duplication M003
exists to remove.

### The `/themes` box is a list of names

`/themes` used to be two rows per theme, and the second row was five
`render_color_swatch` chips of `" {hex} "`. The row budget was
`2 + (selected ? 1 : 0)` against `area.height - 6`, while the body rendered
through `Wrap { trim: true }` — so a **wrapped** row was a visual row the
budget could not see, and at an inner height of 6 the budget yielded zero
themes: an empty body with no message. There was no filter, and
`select_up`/`select_down` clamped at both ends.

**A theme is a name.** The box is now one row per theme, carrying the marker
and the display name and **none of the theme's own colours**. A candidate is
shown by the **live preview** — moving the highlight repaints the whole
interface in the candidate theme — and a swatch painted a chip of a colour the
owner was about to see for real, at the cost of a row each. The swatch and
its four helpers are gone, and `scripts/check_no_hardcoded_selection_colours.py`
loses its `theme.rs` exemption with them; that guard **cannot detect a stale
exemption**, so the removal is deliberate and re-running the guard is the
proof.

**The list is a ring, and a page is a window.** `ListCursor` is built with
`ScrollPolicy::Wrap`, which had **no production caller** before this — the
policy existed and nothing used it. Stepping the highlight one listed row
wraps at both ends: from the last theme one `j` reaches the first, and from
the first one `k` reaches the last. Paging uses the same cursor and
**clamps**, because a page is a window rather than a step, and a page that
wrapped would jump the owner past the end of the list.

**The filter is the shared one.** `components/list_filter.rs` was extracted
from `panel_list.rs` and is now the filter grammar every list box uses, so
this box does not invent a third one: `i` enters it, the query narrows the
list by name, and `Esc` clears it. The visible count is derived **once**,
from the painted height, and the cursor's window arithmetic reads that number
— so the row the owner sees and the row `Enter` commits cannot disagree.

### The status line is a set of segments, and `/statusline` edits it

The footer row used to be self-describing: it held thirteen fact fields and a
label map, and it parsed its own chip strings back into typed fields
(`"subagents:"`, `"goal:"`, `"lsp:"`). A display string was therefore an
interface between the two halves of one widget, and "what does this chip mean"
had no single answer.

`components/status_segments.rs` answers it once. `SPECS` is the registry of
everything the row can show — **18 ids** across three slots — `compose` turns
the app's typed facts plus a persisted selection into rendered segments, and
`parse_chip` is the only place that knows a chip is `tag:value`. The bar
partitions the result into `LEFT` / `MIDDLE` / `RIGHT` and paints it, so the
bar holds no vocabulary and cannot disagree with the box that lists the same
ids.

| Slot | Elements |
|---|---|
| `LEFT` | `status`, `undo` (both **pinned**), `project`, `cwd` |
| `MIDDLE` | `agent`, `model`, `reasoning`, `policy`, `lsp`, `branch`, `goal`, `subagents`, `tasks`, `mem`, `activity` |
| `RIGHT` | `tokens`, `context`, `cost` |

`status` and `undo` are **pinned**: the first is the row's identity and the
second is its only handle on a destructive action, so neither is offered as an
option. Everything else is a preference, and the **defaults** reproduce the row
that shipped before the table existed, so a first launch sees the same footer
it always saw.

**The compact forms are the point.** A footer is one row shared with the
transcript, so an element says the shortest thing that is still unambiguous:
`build` rather than `agent:build`, `minimal` rather than `reasoning:minimal`,
`tasks 3` rather than `tasks:3`.

**Model and reasoning are adjacent regardless of stored order.** When both
segments render, `compose` applies `place_reasoning_after_model`: visible
reasoning is placed immediately to the right of the visible model, whether the
persisted selection stored them reversed or separated. An absent model or
reasoning fact still drops only itself.

**A segment owns its word, and nothing else says it twice.** The row's
segments and the activity chain used to overlap: the footer rendered `build`
(the agent segment) *and* `agent build` (the raw `agent:build` chip leaking
through the activity segment). The rule is **derived**, never hand-listed: the
`SPECS` table owns its ids, and the status segment owns the word it is
currently speaking. A chip is rendered by the activity segment only when **no
segment of the row already speaks that word** (`chip_is_owned(tag, facts)`),
so a new segment cannot silently double a word that is already on the row, and
removing one cannot orphan a chip that was only suppressed because a list
named it. The list that drifted is gone; there is no list to keep.

One consequence is load-bearing. The shell count used to live only in the
activity chain (`shell:2`); the segment table has no `shell` element, so the
count had exactly one home. When the status segment began to speak `shell` for
a running shell, the chip and the segment would have said it twice, and
suppressing the chip would have made the count **invisible** rather than
duplicated. `StatusKind::ShellRunning` therefore carries the count and the
segment renders `shell 2`, the same shape `bg 3` already used. The same
derivation removes the `security` duplication.

**The `/statusline` box.** `/statusline` opens a box over the footer with a
**live preview** line at the top: every edit is applied to the preview before
it is committed, so the owner sees the row they are about to get. The rows are
grouped by slot, each with a checkbox; the pinned rows carry `·` and cannot be
toggled. `space` toggles the highlighted row, `J`/`K` reorder it inside its
slot, `Enter` commits, `Esc` cancels, and `i` enters the filter — which is
M006's shared `components/list_filter.rs`, not a second filter.

**The selection is global and it survives a restart.** It is stored under the
`statusline.segments` key in the `user_preferences` store
(`crates/codegg-core/src/storage/preferences.rs`), written like `theme.active`
and read once at startup. Socket mode has no preference store of its own —
`App::set_preferences` ignores the store in `AppMode::RemoteCore` — so the
selection is **mirrored into the global config** exactly the way the theme is
(`App::persist_theme_selection`, `Config::save_global()`), and the SQLite row
wins when it is present. This is a global frontend display setting, not an
execution preference: no daemon request, no protocol change, no
authorization surface.

### Routes (`crates/codegg-tui/src/route.rs`)

```rust
pub enum Route {
    Home,
    Session(String),
    Workspace,  // Team Collaboration M005
    Editor,     // Desktop Frontend M006-A
}
```

`Workspace` and `Editor` are non-modal primary views: both keep the
ordinary Session/Task composer editable and the sidebar rendering while
they are active, and both identify themselves only by this route plus
their own state record. A route never confers project authority; the
project and workspace come from the active tab's explicit
`ProjectExecutionContext`.

### Document editor (M006-A)

The `Route::Editor` primary view renders a buffer from the shared M005
`DocumentController` optimistic replica. The ownership model is ADR-0011:
the daemon owns canonical text, the controller owns the local replica, and
the frontend owns presentation and undo/redo.

**Single-buffer invariant.** The frontend holds no text. Every render reads
the replica through `DocumentController::try_snapshot()`, whose
`DocumentSnapshot` is a handle to the controller's own buffer and is dropped
with the frame. `try_attachment_info()` returns line count, writer lease,
and conflict flags for chrome that must survive a frame, and carries no
text. `scripts/check_tui_editor_text_authority.py` fails the build on a
whole-document field or a filesystem read anywhere in the editor path, and
passes for a scoped `&DocumentSnapshot` borrow and for the bounded
`TextTransaction` undo history.

**Presentation record.** `TuiDocumentPresentation` owns cursor byte,
selection range, viewport line and column, buffer mode, a two-byte pending
command prefix, the open insert session, and the **edit history**. The
history is a **tree**, not a list and not two stacks. `EditorUndoEntry`
carries a stable identity (`created`), the `parent` it was created from, and
the child it was last walked to (`last_child`); `history` is the arena
holding every retained node in creation order, `history_cursor` is the
**identity** of the node whose text is on screen, and `history_next` is the
monotonic source of new identities, so a pruned node's identity is never
reused. `0` is the root state — the text before the oldest retained entry.
A node never moves and cannot lose the direction it is not currently using,
and an edit made after an undo becomes a **sibling** of the branch it
interrupted instead of destroying it: the abandoned branch stays reachable.

Undo entries are capped at **256 entries and 4 MiB in total** — one cap over
the whole tree, not one per direction — and retain *both* the forward and
inverse transactions, so a traversal in either direction is exact. The
two-stack model enforced the bounds twice, so its worst case was twice this;
the single history is what makes the code match the documented bound.

Pruning takes the **oldest leaf** first; a leaf has no child, so a child a
retained node still needs can never be dropped. A history that is one
unbranched chain has only one leaf — the node the cursor is on — so pruning
drops the chain's oldest node and re-parents its single child to the root,
which is "drop the oldest entry" in structure-preserving form. If even that
cannot fit the budget the history is **cleared and disclosed**: the banner
says so, because a history that silently shortened is one the reader cannot
reason about. The same rule is what makes the byte budget a bound on the
tree rather than a bound per branch.

**One history and a time cursor.** `u` and `U` move the cursor back and
forward one entry. `Alt+u` and `Alt+U` — Helix's `earlier` and `later` — do
the same and **report** their boundary: `Alt+u` at the oldest change says
"no earlier change", and `Alt+U` at the newest says "no later change". `u`
and `U` stay silent at the boundary, as they always have. That divergence is
a CodeGG convention, not a Helix behaviour — in Helix all four are the same
movement — and it is recorded as one.

The cursor's position is **observable**: while it is not at the tip, the
editor's bottom status row says `history <at>/<of>`, and at the tip it says
nothing, so the ordinary case draws exactly what it drew before the cursor
existed. A cursor nobody can see is a rename.

The cursor moves **only after** the apply is accepted. A refused apply
leaves the document, the history and the cursor exactly where they were: a
cursor that moved without a matching change of text would leave the history
describing a document that does not exist.

**A typing burst is one undo step.** The open insert session
(`TuiDocumentPresentation::insert_session`) accumulates the edits of one
`INS` burst and commits them as a single `EditorUndoEntry` when insert mode
ends, so `u` after leaving `INS` takes back the whole burst rather than its
last keystroke. That is Helix's undo checkpoint at the same granularity, and
it is why the session exists at all: without it, every character of a word
would be a separate step, and one `u` would take back one letter.

A run is **one contiguous insertion**. A deletion, a replacement, or an
insertion anywhere but the end of the run ends it, and the parts become
separate steps, because they are separate edits. The session keeps the
individual `TextTransaction`s it was given and never a copy of the text they
produced; the merged insertion is built once, at commit time.

**The first edit of a run is asked the same question as every later one.**
`absorb_insert_edit` asks whether an insertion continues the run by comparing
its start with the end of the run so far. The *first* edit had no such
question asked of it — it opened the run wherever it landed — and the
open-line verbs are the first edit to need one. `o` inserts its newline at the
**end** of the line it opens and leaves the cursor at its **start**, so the
text the reader types goes in *before* the newline. A run whose text does not
end where the cursor is cannot be continued, so `submit_edit` now asks
`typing_run_continues` before folding an edit into a run: the cursor must end
where the inserted text ends. The open-line edit is therefore not a typing
edit — it is its own undo step, and the typing that follows opens the run. The
question is on the **cursor**, not on the mode: a mode check would also have
excluded the open-line edit, but it would have excluded the literal insertion
as well, and the literal insertion is how the model's own burst test drives a
run.

A reconciliation **discards** an open session rather than committing it. The
text the session described is the pre-reload text, and committing it would
record a step that restores a document the reader is no longer looking at.
Opening a session does **not** discard the branch the reader abandoned: a
reader who undoes and then types gets a new sibling branch, and the branch
they left stays reachable by creation order. A history that deleted the tail
on the next keystroke would destroy work the reader could still have
returned to — which is the parity gap the tree exists to close.

**Reconciliation clears history.** Open, reload, resync, reconnect, and
close all clear undo and redo. Save does not: it writes the same local text,
so undo stays meaningful. A divergent draft is retained by the controller in
a recovery state; the editor surfaces that state and never auto-reloads,
auto-replays, or auto-discards.

**One mode axis, not two.** The editor route used to carry an `EditorFocus`
(`Composer`/`Buffer`) *beside* `EditorMode`, and the two could disagree. They
did: a fresh open defaulted to `Composer`, which made `handle_editor_key` claim
nothing except `Ctrl+E` while the bare-text gate swallowed every printable —
so the file rendered and no key reached it, which reads as "the editor does not
work" rather than as two toggles. `EditorFocus` is gone.

The single axis is `App::ui_state.input_mode`, the same `NOR`/`INS` the
composer badge and every dockable box already show. On `Route::Editor`:

| Mode | Keyboard | Typing goes to |
|---|---|---|
| `Insert` | the document | the text box — the cursor is drawn there |
| `Normal` | the Helix verbs (`hjkl`, arrows, `Ctrl+d`/`Ctrl+u`, `e`/`b`, `v`, `x`, `d`, `space y`, `0`, `$`, `gg`, `G`, `:`, `/`, `n`, `N`, `i/a/I/A/o/O`, `u`, `U`, `Alt+u`, `Alt+U`) | the bottom input box |

The `Insert` row's keyboard is the document's own: printable characters, the
arrow keys, and the Helix insert-mode chords — `Ctrl+h`, `Ctrl+d`, `Ctrl+j`,
`Ctrl+k`, `Ctrl+u`, `Ctrl+w`, `Alt+Backspace`, `Alt+d`, `Alt+Delete` — plus
`Ctrl+x` for the completion popup. A chord may mean one thing in `Normal` and
another in `Insert` (`Ctrl+d` pages down in one and deletes one character
forward in the other); each still has exactly one owner, and the owner is
the stage that claims it.

**A file opens in `Normal`, not `Insert`.** This is the same choice
`/terminal`, the panel manager, and the chat box make: they are read before
they are typed into, and `i` is one keystroke away. The editor used to enter
`Insert` on open, which cost two concrete things. The first keystroke of a
mistaken open became an edit to the file. And the reader arrived on a
surface that looks like a reader and answers `j` by inserting a newline —
every navigation key silently became an edit key until `Esc`, a chord
nothing on screen named. `open_document` and `:new` both call
`enter_editor_normal`; nothing puts a freshly opened document in `Insert`.

**Normal returns `BufferKey::Unhandled` for every key it does not own**, which
is the mechanism, not a fallback: the editor claims navigation and editing and
everything else stays a composer keystroke. This is the same contract the
interactive terminal runs on — NOR reads, INS types — and the same rule
`focus_panel` follows for a side panel.

**Insert is the same contract, and so is every panel.** In `Insert` a
printable is text, and it reaches the document whatever else is on screen. The
completion popup and the LSP diagnostics panel used to claim bare characters
and `Enter` regardless of mode, so a reader typing into a file with a panel
open lost the character to a panel that had no claim on it. Both are now
mode-aware: their `j`/`k`/`r`/`Enter` claims are Normal-mode claims, and in
`Insert` the popup's `Enter` inserts a newline, its `↑`/`↓` move the cursor,
and its `Tab`/`Shift+Tab` move the candidate selection.

`Esc` is a **mode step, never an exit**. Insert → Normal. Normal → a toast
naming `:q`. It never leaves the route: the only ways out are `:q` and `:wq`,
and the frame says so. `Esc` closes an open `/` search line first, then an
open `:` command line, then steps the mode — most recent request first.

**`/` searches the document, not the command catalog.** On this route the
composer arms bare text with `:` (`composer_refuses_bare_text`), so an
unclaimed `/` used to become `:/` and resolve to no command: a key that looks
like it should do something and silently did not. `handle_normal_key` claims
it, seeds the line from the word under the cursor, and owns every key while
open — the same modal contract as `:`, including the mode-independent `Ctrl`
chords, because a leaked printable must not edit the document behind a line
the user believes is capturing it.

It searches **as you type** (`/host` → `/host_status` → `/host_status fn`),
which is the whole interaction: a needle being refined one character at a
time is not a reason to make every intermediate refinement its own round
trip. `Enter` accepts and leaves the matches painted; `Esc` abandons the whole
search, highlight included, because the match set is derived state the user
has just disowned. `n`/`N` then walk the accepted matches and are claimed
**only while a search exists**, so an `n` with no search still reaches the
composer as the start of a session name. Matches are bounded
(`MAX_EDITOR_SEARCH_MATCHES`, `MAX_EDITOR_SEARCH_BYTES`) and a partial result
says so in the status row rather than reading as a complete one.

`Ctrl+d` **continues to the last line** when a half-page would land past the
end. Half a window from the last page is an ordinary place to be, and a
motion that quietly refuses there reads as a dropped keypress rather than as
the end of the document.

Insertion entries (`i`/`a`/`I`/`A`/`o`/`O`) return `BufferKey::EnterInsert`
and the App layer adopts `Insert` mode; a read-only attachment returns
`Unhandled` so the refusal is visible rather than a dead key.

**Helix, not vi.** The buffer speaks the same dialect `/terminal` speaks in its
viewing mode, so the two surfaces share one set of instincts. vi's `dd`/`dw`
are gone — `x` then `d` is the same gesture in Helix — and `D` stays as
delete-to-end-of-line because it has no Helix meaning here. Bare `d` is
**claimed even with nothing selected**, so an empty delete is consumed as a
no-op. `space y` is remembered prefix state, not a chord, because
legacy xterm encoding delivers it as two events.

#### Key dispatch authority: ordered stages, one owner per chord

`editor_buffer_key` (`crates/codegg-tui/src/commands/editor.rs`) is a **sequence of ordered
stages**, and a chord declared in a later stage is unreachable the moment an
earlier stage claims it. The order is the contract:

1. **Modal lines.** An open `/` search line, then an open `:` command line. Each
   owns *every* key, including the mode-independent chords — a half-typed `:q`
   must not be written to the file by `Ctrl+S`.
2. **Mode-independent chords.** `Ctrl+S` → `RequestSave`, `Ctrl+R` →
   `RequestResync`. Both in every mode. Stage 2 used to claim a third, the
   Normal-only `R` → `RequestReload`; M004 removed it, because Helix gives `R`
   to `replace_with_yanked` and a Normal-only guard-block `R` would have
   shadowed the verb while surviving it. Reload is `:e`
   (`EditorCommandName::Reload`), which reaches `reload_editor` directly.
   Helix gives `Ctrl+s` an undo checkpoint and `Ctrl+r` a register prompt in
   `Insert` mode. CodeGG declines both: the checkpoint is covered by the
   insert session's commit, and a document has no register to prompt for.
3. **Mode dispatch.** `handle_insert_key`, or `handle_normal_key`.

The rule that follows: **every chord has exactly one owner, and that owner is
the first stage that claims it.**

This was not a prose promise. `handle_normal_key` declared
`(KeyModifiers::CONTROL, KeyCode::Char('r')) => editor_redo`, which stage 2
already owned — so the arm was dead code and Normal mode had undo (`u`) with no
reachable redo. The suite stayed green because all three redo tests called
`editor_redo(&mut state)` **directly** instead of pressing a key: a binding test
that bypasses dispatch tests the helper, not the binding.

Redo is now `U`, which is Helix's own chord (`u` undo, `U` redo; Helix binds
`Ctrl+r` in *Insert* mode only). That keeps `Ctrl+R` as resync in every mode
with no invented chord and no second owner, so `RequestSave`/`RequestResync`
never lose a path. Two things enforce the rule:

- `scripts/check_tui_editor_key_authority.py` attributes every chord to its
  stage and fails when a mode table re-declares a chord an earlier stage owns,
  or when one table declares the same chord twice. It treats an arm shape it
  cannot resolve as an **error**, never as a pass, and asserts the stages still
  exist so it cannot pass vacuously. Its conflict rule compares **exact
  modifier bitmasks**, not modifier names: an arm that accepts exactly `ALT`
  and one that accepts exactly `ALT | SHIFT` are disjoint, exactly as Rust's
  `==` on the bitflags says they are, and the guard must not call them a
  duplicate.
- `scripts/check_tui_editor_leaf_authority.py` polices the **leaf tables**,
  which the key-authority guard scopes itself away from. It fails on a
  duplicated glyph inside one table, on a glyph that is not printable ASCII,
  on one glyph claimed by two tables of the same prefix, on a leaf whose chord
  the guard block already claims, and on a table no prefix binds. It reads the
  guard-block chords through the key-authority guard rather than re-parsing the
  dispatch chain, because two parsers for one shape is two models of it. A
  **leaf** is consulted only while its prefix is armed, and the resolver
  disarms before consulting it, so a leaf cannot shadow a directly-bound
  chord — the earlier rule that said otherwise was demonstrably false on the
  shipped tree and was replaced.
- The dispatch-path tests in `crates/codegg-tui/src/commands/editor.rs` drive every
  Normal-mode arm through `editor_buffer_key` and assert both the reported
  `BufferKey` and the observable state change, so a shadowed arm fails on the
  state change even when the reported effect looks plausible. An
  Insert-mode sweep separately asserts that no Normal-mode binding reaches the
  Insert path and swallows a printable character, in all three spellings a
  terminal may send a capital (`Char('R')` with `NONE` *or* `SHIFT`).

**The capital-encoding rule.** A terminal may report a capital letter as the
shifted glyph (`Char('U')`) or as the plain glyph plus a `SHIFT` modifier
(`Char('u')` with `SHIFT`), and the two are not the same key event. Every
arm that claims a capital therefore accepts both spellings — `U` takes
`Char('U')` with `NONE` *or* `SHIFT`, and `Alt+U` takes `Char('U')` with
`ALT` *or* `ALT | SHIFT` **and** `Char('u')` with `ALT | SHIFT`. The two
spellings of `Alt+U` differ in the *key code*, not only in the modifier, so
they cannot share one arm; a chord that is live on one terminal and dead on
the next is the M013 failure mode, and the tests drive both.

One stage sits above this chain: `handle_editor_key` answers the App layer's
Normal-only pane gestures (`Shift+L`/`Shift+H`) before the buffer sees the key.
That overlap is deliberate and is documented at its call site.

#### The pending-prefix grammar: one prefix, one terminal key

A multi-key gesture is *remembered state*, not a chord: `space y` arrives as
two key events in legacy xterm encoding, exactly as it does in `/terminal`.
That state lives in one field, `TuiDocumentPresentation::pending_prefix`, typed
`EditorPrefix` (`crates/codegg-tui/src/editor.rs`).

**The rule: one pending prefix, one terminal key consumed.** A key arriving
while a prefix is armed either matches a leaf or disarms it; nothing consumes a
second key, and no prefix is ever armed on top of another.
`TuiDocumentPresentation::arm_prefix` therefore *replaces* rather than stacks.

The resolution is deliberately a separate function,
`resolve_pending_prefix`, rather than a block at the top of
`handle_normal_key`: the key-authority guard scopes itself to that function's
first `match (key.modifiers, key.code)`, and a prefix resolution shaped like a
key table would make it parse the wrong one.

**The two migrated gestures disagreed, and still do.** `gg` **consumes** an
unmatched second key — it is half of a chord, so the key belongs to the chord
whether or not it completes it. `space y` **disarms and retries** it — the
prefix modifies the next key, so an unmapped second key is an ordinary
normal-mode verb. That is why `EditorPrefix::swallows_unmatched` is a property
of the *prefix* rather than a single machine-wide rule: collapsing the two
would have changed a gesture while looking like a refactor.

| Prefix | Armed by | Leaves | Unmatched key | Indicator |
|---|---|---|---|---|
| `Goto` | `g` | `g`, `s`, `e`, `h`, `l`, `j`, `k` | consumed | `g` |
| `Space` | `space` | `y` (`space y`) | retried | `space` |
| `OpenBracket` | `[` | none until M006 | retried | `[` |
| `CloseBracket` | `]` | none until M006 | retried | `]` |
| `FindNext`/`FindPrevious`/`FindTillNext`/`FindTillPrevious` | `f`/`F`/`t`/`T` | none — the next key is data | retried | the key itself |
| `ReplaceChar` | `r` | none — the next key is data | retried | `r` |
| `Match` | `m` | `m`, `s`, `r`, `d`, `a`, `i` | retried | `m` |
| `MatchArg(arg)` | `m` then a command | none — the next key is data | retried | `m s`, `m r`, `m r (`, `m a`, `m i` |

The unimpaired prefixes retry rather than swallow because their leaves are two
milestones away: swallowing there would mean a `[` followed by a letter lost
that letter on its way to the composer, and a prefix that cannot be escaped is
worse than one that occasionally passes a key through.

**Leaves are a table, not one glyph.** `EditorPrefix::leaves() -> &'static
[PrefixLeaf]` replaced M002's `leaf() -> Option<char>`. The one-glyph shape was
correct only while goto mode had exactly one leaf; Helix's has twenty and space
mode has thirty, and a single `Some` would have meant either a special case per
prefix or a second mechanism beside the state machine — which is precisely the
regression M002 deleted. A leaf row pairs a glyph with a `PrefixAction`, which
is `Motion(EditorCommand)` or `YankSelection`: a motion resolves against the
document and returns nothing, while a yank must hand a byte range back out to
the owner of the clipboard, so collapsing the two would have meant inventing a
command whose resolution is a side effect.

Every goto leaf resolves through the **raw** motion path (`editor::apply_motion`),
not the Helix selection machine. That is how `gg` has always behaved, and
routing the newer leaves through the selection machine instead would have made
`gg` the odd one out. `apply_motion` does not touch `selection` at all, so a leaf
neither extends a held selection the way `j`/`w` do nor clears one.

**That last point is a known divergence from Helix**, where a goto collapses the
selection. It is recorded rather than fixed: `apply_motion` is shared with the
bare `G`, `w` and `b`, so clearing the selection there is a change to existing
behaviour well beyond this milestone. `every_goto_leaf_leaves_a_held_selection_exactly_as_gg_does`
pins the contract that *is* owned here — parity with `gg` — so a future change
to `apply_motion` cannot quietly make the new leaves behave differently from
the old one.

**Goto leaves provided by the LSP read surface.** `gd`/`gy`/`gr`/`gi` route
to warm-only language-server reads. `gf`/`ga`/`gm`/`gn`/
`gp` and `g|` need alternate buffers or a count entry point. `gt`/`gc`/`gb` —
top, middle and bottom **of the screen** — are excluded for a reason worth
stating: motions resolve against `NOMINAL_VISIBLE_LINES`, a fixed guess at the
viewport height, so "the top of the screen" would be a line that is not the top
of the screen. Binding them before the real viewport is threaded through would
ship a key that looks broken; the omission is recorded here rather than left as
silence.

**Disarm points.** A prefix is retired whenever the thing it was aimed at
stops being the thing on screen. A prefix that outlives its target is a
gesture applied to the wrong buffer — the "relative path resolved against the
wrong root" defect in gesture form.

| Trigger | Disarmed at |
|---|---|
| Opening a document | `TuiDocumentPresentation::reset_for_open` |
| Reconciliation (`resync`, `reload_from_disk`, `close`) | `editor::clear_history` |
| Leaving the editor route | `leave_editor_view` |
| Focus moving to the tree pane | `file_tree::toggle_tree`, `file_tree::set_focus` |

Two consequences worth stating. `clear_history` disarming the prefix is not a
coincidence of naming: the gesture was aimed at text that reconciliation has
just replaced underneath it. And before M002 that disarm covered only
`pending_command` — a `space` typed before a reload stayed armed and yanked in
the reloaded buffer, so the merged path removes that asymmetry rather than
preserving it.

**The indicator is part of the contract.** `space` previously had no indicator
at all, because its state was a `bool` with nothing to render. Every pending
prefix now renders a distinct label bounded by `MAX_EDITOR_PENDING_PREFIX`, and
`space` renders as the word because a literal space would put nothing on
screen. A pending prefix the user cannot see is a prefix they cannot predict.

The terminal panel (`crates/codegg-tui/src/commands/interactive_terminal.rs`) keeps its own
`prefix_pending`/`YankPrefix` for the same gesture. Converging the two onto
one shared state machine is desirable and deliberately **not** done here.

**Terminal-panel parity for the M005 surface is an explicit exemption, not an
omission.** The panel spells the same keys (`e`/`b` by word, `space y` to copy)
but resolves them through its **own** machinery: `next_word_end`/`prev_word_start`
scan a `&str` by column index over scrollback, not by byte offset over a
document, so they are not the editor's `word_end`/`word_backward` and never
were. It does **not** gain `W`/`B`/`E` or any goto leaf, and does not need to:
it has no `g` prefix at all, its `j`/`k` scroll a viewport rather than moving
through document lines, and "first non-whitespace" has no meaning over a cell
grid. `long_word_*` was deliberately **not** introduced there — a second
word-end definition for a surface that has no long-word key would create
exactly the divergence the roadmap forbids. The one consequence to record: M005
fixed the editor scanners for non-ASCII, which does **not** fix the panel's, so
the two surfaces now agree on ASCII and may differ on multi-byte scrollback.
That is a known gap, owned by M008's panel verification, not a claim of parity.

`scripts/check_tui_editor_prefix_state.py` keeps the deletion honest: it fails
if `pending_command`, `yank_prefix_pending`, `MAX_EDITOR_PENDING_COMMAND`,
`bounded_pending`, or `push_pending` reappear anywhere under `src/`, and — the
part a fixed name list cannot express — if `TuiDocumentPresentation` declares
any prefix field other than exactly one `pending_prefix`. It ignores comments,
because the type's own doc comment is where the history of those two fields
belongs.

#### Word motions, WORD motions, and the desired column

Three scanners resolve word-shaped motions against the local replica, and the
difference between the first two is a **classification choice**, not an
optimisation:

| Helper | Classifier | Helix |
|---|---|---|
| `word_forward` / `word_backward` / `word_end` | `classify_byte`: word content (ASCII alphanumeric, `_`, or `>= 0x80`), punctuation, whitespace | `w` / `b` / `e` |
| `long_word_forward` / `long_word_backward` / `long_word_end` | `is_long_word_byte`: anything that is not ASCII whitespace | `W` / `B` / `E` |
| `first_non_whitespace` | ASCII whitespace, bounded by `bounded_prefix_end` | `gs` |

`classify_byte`'s `>= 0x80` clause is deliberate for its own scanner: it lets a
scan classify a multi-byte character without decoding it. It is **wrong** for a
WORD, because it would make every non-ASCII byte and every ASCII punctuation
mark part of the same word as its neighbours — collapsing `W` onto `w` on
precisely the text where the distinction matters.

Punctuation is a third class rather than a separator, and that is the whole of
the difference between this editor's `e` and a stalling one: a punctuation run
is a word in its own right, so `e` walks it like any other and never stands
still inside it.

**All six scanners classify with `leading_byte`, never a one-byte read.**
`read_bytes(offset, offset + 1)` needs a character boundary at *both* ends, so
it is `Err` for every byte of a multi-byte character — its **first** byte as
much as its interior. Every scanner read that as "not a word byte" and walked
straight past every non-ASCII character: on `日本語 text`, `w` from byte 0
landed on the **end of the document** instead of on `text`, and `e` did the
same. It was invisible because ASCII single-byte characters are the only kind
that reads back, so the surface had no non-ASCII test at all. This is the
defect class M003 eliminated in `find_char` (see its closure); the word
scanners were never given the fix, and a `word_end` doc comment asserted the
opposite — that walking `offset + 1` "can cross the interior of a multi-byte
character and still classify it correctly" — which was not true of the code it
described.

Both `*_end` scanners step **one whole character at a time** for the same
reason. Probing `cursor + 1` was doubly wrong: the byte is unreadable inside a
multi-byte character, and `next_char_boundary` returns `None` (not
`Some(len_bytes())`) when the remaining bytes are one multi-byte character, so
the `.unwrap_or(cursor)` fallback had nowhere to advance and spun. That was an
unbounded loop on any document ending in a multi-byte character, found by
sampling the running test binary's stack rather than by reading the code.

`first_non_whitespace` inherits the C002 discipline of `line_content_end`: it
scans at most the line's *rendered* prefix (`bounded_prefix_end`, i.e.
`MAX_RENDER_LINE_BYTES`) and stops there. A line indented past that bound
resolves to the last visible byte, and such a line is already drawn with
`TRUNCATED_LINE_SUFFIX`, so the answer is disclosed on screen rather than
silently wrong. A blank line resolves to its own start, so `gs` round-trips with
`0` instead of appearing stuck.

**The desired column is kept, not re-derived.** `TuiDocumentPresentation::desired_column`
is `Option<usize>`, rewritten by every motion in exactly one place
(`desired_column_after`), with an asymmetry that is the whole feature:

- `MoveLeft` / `MoveRight` **re-seed** it from the column the cursor landed on —
  that is the column the reader has chosen.
- `MoveUp` / `MoveDown` **keep** the column they were aiming for. Landing on a
  short line clamps the cursor to that line's end; re-seeding there would mean
  `j` past a short line quietly rewrote the target, so `k` would return to the
  short line's end instead of to where the run started.
- Everything else clears it. `gg`, `G`, `w`, `e`, `$`, `gs`, a find, a page, a
  search jump and a LSP jump all say "this is not part of a vertical run", and a
  column carried across them would aim the next `j` at a column chosen for a line
  the cursor no longer sits on.

`apply_helix_verb` resolves motions on a **throwaway probe** and writes the real
presentation once, so the desired column is seeded into the probe and copied back
unconditionally — unlike the find record, which is written only when the motion
was a find. The column is also cleared by `reset_for_open` and `clear_history`
alongside the prefix: after a reconciliation a column measured against the *old*
text is not an error the user can see, it just aims the next `j` at a column of a
line that is no longer there. At use time `offset_on_line` clamps it into the
target line and back onto a character boundary, so a stale value can never place
the cursor outside a line or mid-codepoint.

#### Capture prefixes: `f`/`t`/`F`/`T` and `r` take their next key as data

`f`, `F`, `t` and `T` are `EditorPrefix` variants, so they arm through the same
machine and disarm at the same points. They are one case where the grammar's
"one terminal key" is **data** rather than a leaf glyph: after `f`, the character
typed is the target. `r` is the second such case — after `r`, the character
typed is the one to write. `EditorPrefix::leaves` is empty for all five, so there
is no glyph that could complete them, and `capture_char` in `commands/editor`
does the capture for both. It is deliberately a different path from the
leaf lookup — a key that is a capture never resolves against the keymap, and a
key that is a leaf never becomes a character.

`EditorPrefix::is_capture` is the single classification. Two answers —
`is_find` plus an `== ReplaceChar` test at each call site — would let a third
capture grammar be added to the dispatch without also being added to the
classifier, and it would then reach the leaf lookup and swallow a keystroke.
`scripts/check_tui_editor_prefix_state.py` asserts both `ReplaceChar` and
`is_capture` by name for exactly that reason.

Three rules that are easy to get wrong and are each covered by a test:

- **A non-character key is retried, not swallowed.** `f` then `Left` moves left,
  and `r` then `Left` does the same. An armed `f` that ate the arrow would be an
  arrow the composer never sees, on a route where unclaimed keys are supposed to
  fall through to it.
- **`:` and `/` outrank a pending target.** They open their modal lines rather
  than becoming the character to search for or write. This is stricter than
  taking the next key literally; the counter-argument (a colon after `f` *should*
  mean find-colon) is recorded in the M003 closure record, and `r :` inherits
  the same trade rather than diverging from its sibling grammar.
- **Insert mode never captures.** `handle_insert_key` does not consult the
  prefix, so the armed `f` is left intact for Normal mode rather than disarmed.

**The scan is bounded and the bound is disclosed.** `MAX_EDITOR_FIND_BYTES` is
`MAX_EDITOR_SEARCH_BYTES` rather than a second number to reason about, but it is
measured *from the cursor* — `[cursor, cursor + MAX)` forward,
`[cursor - MAX, cursor)` back — because a find jumps toward a target rather than
enumerating the document. `FindOutcome` keeps `Absent` (the whole direction was
scanned) distinct from `Bounded` (the window ran out), and `FindNote` renders the
difference in the bottom status row. Reporting both as "not found" would be a search
that lies by omission, which is the `search_partial` defect one layer down.

**Read in aligned chunks, never a byte at a time.** `DocumentSnapshot::read_bytes`
refuses a range that does not start *and* end on a character boundary, so a
per-byte scan cannot read byte 1 of `"aé…"` at all — it would walk past every
multi-byte target. The first implementation of `find_char` did exactly that and
failed silently on any document containing a non-ASCII character. It now reads
`FIND_SCAN_CHUNK`-sized windows with a `target.len_utf8() - 1` overlap so a
multi-byte target straddling a chunk edge is still wholly inside one of them.
Overlapping means a target can be seen twice, which is harmless: the first
occurrence is returned and the scan stops.

**`t`/`T` land on the target, as `f`/`F` do.** In Helix the head of a till-motion
lands *past* the match so the selection covers it; with a single cursor that
translates to "cursor on the target". The two pairs therefore differ in nothing
observable at this milestone, and the distinction belongs to M007's selection
set. It is spelled out in the `EditorCommand` doc comments rather than collapsed,
because collapsing the two arms would have quietly adopted the vi reading the plan
rejects.

**`Alt-.` is a single motion slot, not a find stack.** `last_find` holds one
`FindMotion`, written by `apply_motion` on every find — including one that found
nothing, because Helix sets the repeat slot by *running* the command. Every other
Normal-mode motion clears it through `note_motion`, which is why `f x`, `j`,
`Alt-.` repeats nothing. `note_motion` is deliberately not folded into
`editor_motion`: that is also Insert mode's cursor nudge, and an arrow inside a
sentence is not a gesture `Alt-.` should forget. `apply_helix_verb` carries the
record and the note back from its throwaway probe alongside the cursor, because a
find is the one motion that also writes state about the *attempt*.

`Alt-.` is claimed only while a `last_find` exists, for the same reason `n` is
gated on an existing search: a binding that consumes the key and then does
nothing is indistinguishable from a hung editor, and it steals the keystroke from
the composer.

**Where this keymap is published, and where it is not.** The authoritative
user-facing statement of the editor's chords is `docs/tui.md` ("Editor
language features") plus the table above. The shipped `/help` surface
(`components::dialogs::help::HelpDialog`, fed by `input::default_help_entries`)
lists global bindings only and names no editor chord at all, so it cannot
drift here or there. Note also that `crates/codegg-tui/src/components/help_overlay.rs`
existed only as dead source — it was absent from `components/mod.rs`, so it was
never compiled, and its `editor_bindings()` table advertised `Ctrl+R (redo)`
and a `dd dw` row for bindings that do not exist. C001 deleted it and moved its
one unique asset, the editor key table, into `docs/tui.md`.

**Selection is the shared state machine.** `tui::helix_selection::SelectionState`
is instantiated with `EditorPoint { byte, line }` — byte offsets plus the line
each byte sits on — and `SelectionState::restore` lets the editor drive it
while keeping its own byte-offset cursor. The *rules* (`v` is a mode, `x` is an
action, movement extends only in character mode) therefore cannot drift from
the terminal; `editor.rs` owns only the geometry, which is what the shared
module deliberately does not know. `editor::selection_range` resolves a held
`Selection` to the byte range the two effects and the renderer consume:
character mode is inclusive of the head, line mode spans whole lines including
their terminators so a delete leaves no trailing blank line.

**Hard wrap.** One logical line is exactly one screen row, with horizontal
scrolling for long lines. This is what makes the line-number gutter, the
current-line highlight, and cursor arithmetic deterministic. Soft wrap
changes the line-to-row mapping and is deferred.

**Bounded per-frame work.** Only the visible slice is materialized, bounded
by viewport height, and each visible line is read with one bounded
`read_bytes` call. A multi-megabyte file renders exactly like a small one.
A whole-document `Vec<Line>` is never built, which the static guard also
enforces.

**The cursor is drawn, and it is drawn last.** `line_spans` resolves four
layers into one set of spans, each overriding only the fields it owns:

1. **Syntax** — an LSP semantic token where a language server supplied one,
   otherwise the built-in scan below. Foreground only.
2. **Search** — a `/` match, `selection_dim` background.
3. **Selection** — a held Helix selection, `selection` background.
4. **Cursor** — painted *last*, so nothing can bury the position.

**Every background layer pins the foreground to `theme.foreground` at the
same time.** A themed background carrying a syntax foreground chosen for a
*different* background is exactly the dark-on-dark case, so "patch only the
background" was never a safe compromise — it was the same bug one layer
down. Two concrete defects came out of this:

- The current line used to render as `fg(theme.alternate_bg)` — a
  *background* colour used as a foreground. On every dark theme that is
  near-black on near-black, so the cursor's own line was the one line a
  reader could not read. Since a file opens in `Normal`, this was the
  default state, not an edge case. It is now `bg(theme.alternate_bg)`: a
  tint that says "this one" and leaves the syntax colours alone.
- The **document area had no theme background at all.** The block paints
  `theme.background`, then `render_text` renders `Clear` over the text area
  — which resets every cell to the terminal's own default — and a bare
  `Paragraph` on top of it inherits that default. Both `Paragraph`s now
  restate `bg(theme.background).fg(theme.foreground)`.

**The cursor paints differently per mode, for a reason.** In `Normal` it is
**reverse video** — `fg(theme.background)` on `bg(theme.foreground)`. The
cursor must stay legible over whatever the highlighter painted underneath,
and a fixed accent background cannot promise that: a dark syntax foreground
over a dark accent is the unreadable pairing again, one layer down. Swapping
the theme's own two colours guarantees contrast for every token color and
every theme without the renderer having to know which of them is light. In
`Insert` it is a thin bar (`fg(primary)` + `UNDERLINED`), because a block
would cover the character being typed over — the one thing Insert exists to
show.

A cursor sitting **past the last character** still owns a cell, rendered as
one space past the end of the text. That is the position a reader reaches
most often — the end of a line they are about to append to — so it is the
one that must never be invisible. It is only drawn when the row is
horizontally in view, so a cursor scrolled off to the left does not become a
ghost.

**Syntax highlighting has a server-free floor.** LSP semantic tokens stay
authoritative, but a language server is optional: with none installed, every
file rendered flat, which made "syntax highlighting" a property of the
machine rather than of the editor. `tui::editor_highlight::EditorHighlight`
is a bounded `syntect` scan underneath the tokens, keyed by path, code
theme, and document revision. It lives on `EditorState::highlight`, is
passed to the widget as a scoped `&mut`, and holds no document text — only
byte ranges and colors, so the text-authority guard is unaffected.

Its scan is **sequential and forward-only** because `syntect`'s parser is a
state machine: line N depends on whether line N-1 opened a block comment.
Already-scanned lines are cached; a backwards scroll or a jump resets the
machine and replays from the top, bounded by `MAX_HIGHLIGHT_SCAN_LINES`
(5000), past which highlighting switches **itself off** and says so. An
unknown extension is a plain render, not an error. `theme.code_theme` is
already light/dark-correct (`select_code_theme`), so the scan's palette
cannot invert against the surrounding UI.

The default grammar and theme sets are **loaded off the render thread**
(`ensure_highlight_assets`, started when an editor attaches and kicked by the
first span request). A frame never waits for them: until the load lands the
editor paints plain text plus the gutter, which is the same degradation as a
file with no bundled grammar, and `EditorHighlight`'s draw path can only read
the handle (`assets()`), never force it. A bounded
`wait_for_highlight_assets` exists for integration tests, which link the
library without the `cfg(test)` loader; the shipped path has no such wait.

**A frame comparison must not straddle the load.** A frame drawn before the
grammar sets land paints plain text, and a frame drawn after them paints
syntax colours, so two frames of the *same* state differ when the load falls
between them — the difference is the load's timing, not the renderer. An
integration test that compares frames therefore waits for the load **before
the first frame**, and the editor's cost fixtures wait in the constructor
every frame goes through, rather than in one test that happens to need it.

**The semantic read is a viewport window, not a file dump.**
`request_editor_semantic_tokens` sends
`textDocument/semanticTokens/range` for a bounded window from
`presentation.viewport_line` (`SEMANTIC_TOKEN_VIEWPORT_LINES`, 160 lines),
so an ordinary 800-line file is coloured past the point a 1000-token
full-document response would have been cut. A scroll arms the same quiet
period an edit uses, so a scroll burst is one read. The response still
respects `MAX_LSP_SEMANTIC_TOKENS`: a window that truncates page-sized token
density keeps the existing "highlighting truncated" caveat, the cap is not
raised, and lines the response did not cover stay on the syntect floor.

**Async discipline.** Every controller round trip (open, save, reload,
resync, close) is spawned with `spawn_scoped_registered_tui_task` and carries
both a request id and a generation counter. A completion whose generation
does not match the current attachment is discarded, so a late result can
never be applied to a later document.

**Project authority.** `/open <project-relative path>` resolves the project
and workspace from the active tab's `ProjectExecutionContext` and refuses
when they are absent. The command performs only a *lexical* path check — no
filesystem access, no path resolution; containment, `file.read`
authorization, and symlink policy remain the daemon's decision in
`DocumentOpen`.

#### The `m` grammar: one prefix, two levels, one field

Helix's `m` is the only **two-level** grammar in this editor: `m` names a
command, and for most of those commands the key after it names an argument
(`m s (`, `m r ( [`, `m a w`). One pending-prefix field cannot hold that
directly — but it does not have to.

**The sub-state rides in the variant.** `EditorPrefix` is
`EditorPrefix::Match` for the first level and `EditorPrefix::MatchArg(arg)`
for the second, with `MatchArg` carrying *which* argument is pending. The
presentation still has exactly one prefix field, so
`scripts/check_tui_editor_prefix_state.py` stays green — and the alternative
(a second `pending_*` field) is what that guard exists to prevent.

**The leaf table does not carry the verb.** `MATCH_LEAVES` pairs a glyph with
a `PrefixAction`, and the two-level commands' leaves carry
`PrefixAction::Capture(MatchArg)`, which says **which argument is being
waited for** and nothing else. The verb is produced when the *capture*
resolves. That is what keeps `PrefixAction` and `PrefixLeaf` `Copy` and the
leaf tables `const`: the payload is a `Copy` enum, not a `HelixVerb` — which
is not `Copy`, because the regex verbs carry a `String`.

**The two halves of `m r` must not look alike.** `m r` takes two characters.
`MatchArg::SurroundReplaceFrom` and `::SurroundReplaceTo(ch)` would both
render `"m r"`, and a reader who cannot tell them apart cannot predict what
the next key does — so `EditorPrefix::display()` returns a
`Cow<'static, str>` and the second half renders `"m r ("`, with the
character already captured. `"m r ("` is five bytes, which is exactly
`MAX_EDITOR_PENDING_PREFIX`, so the indicator bound is unchanged.

**A capital is reconciled, not passed through.** The object vocabulary
includes `W`, and terminals disagree about how a capital is encoded: some
send `Char('W')` with no modifier, others `Char('w')` plus `SHIFT`. The
`m`-grammar capture upper-cases a `SHIFT` glyph, the way `leaf_lookup_char`
does for a capital leaf. The find and replace captures take a character as
*data* and do **not** reconcile case — a latent difference, recorded rather
than fixed, because changing the find capture's behaviour is not this
milestone's to change.

**The `m` grammar retries, it does not swallow.** `m z` is not a gesture, so
`z` is what the reader asked for: the key reaches the composer and the
machine is left disarmed. `EditorPrefix::Match::swallows_unmatched` is
`false` for that reason.

**Pair scanning is byte-derived and bounded.** `crates/codegg-tui/src/editor_match.rs` owns
the delimiter table (`PAIRS`: `(`, `[`, `{`, `<`, `'`, `"`, `` ` ``) and the
scans. Every scan runs inside a **window** of at most
`MAX_SET_VERB_READ_BYTES` (256 KiB) centred on the cursor and snapped to
character boundaries, so one keystroke cannot cost more than one screenful
of the document. The window's offsets are window-relative and are mapped
back with the window's base.

**`m m` is a delimiter match, not a syntax match.** Helix marks it `TS`; this
editor counts brackets over bytes. The divergence is deliberate and
recorded — the alternative is a key that does nothing. A syntax-aware `m m`
is M014's slice, behind ADR-0034.

**Three refusals, not one.** "No bracket under the cursor" and "no matching
bracket" are different answers and both are reported: the first says *move
the cursor*, the second says *the code is unbalanced*. The disclosure lives
on `TuiDocumentPresentation::match_note`, beside the find and paragraph
notes, and is lifted into the notice by `lift_motion_notes` immediately
after the motion — so it describes exactly one keystroke and cannot outlive
it.

**The surround verbs edit through the shared funnel, and then hold a
selection.** `submit_edit` clears every selection on success, because a
selection is a set of byte offsets into text that no longer exists. The
surround verbs mean to leave one behind — `m s` grows it over the new
delimiters — so `HelixVerbOutcome::EditAndSelect` carries the members, and
the caller applies them **after** the submission. The members are in
post-edit coordinates, and they are computed rather than read: a post-edit
offset past the old end of the document cannot be read from the pre-edit
snapshot at all, because `clamp_offset` would pull it back to the old end.

**`m d` and `m r` disagree about which pair they mean, on purpose.** `m r`
replaces the **outermost** enclosing pair, so the nesting inside survives
(`(a(b))` → `[a(b)]`). `m d` removes the **innermost** pair, which is the
one immediately around the selection, so unwrapping is local.

**A text object is a selection, and it is gated like one.** `m a` and `m i`
enlarge what the reader holds, so they are refused on a read-only
attachment, for the same reason `v` and `x` are.

#### The change verbs, and why `p` reads the system clipboard

`r`, `R`, `~`, `` ` ``, `Alt-` `` ` ``, `p`, `P` and bare `y` are M004. Six of
the eight change the text, and all six reach it through one funnel.

**There is no editor-local register.** `y` and `space y` are the *same* code
path — `yank_range` reports a byte range, `yank_editor_range` copies it — and
both write to the OS clipboard through `crate::util::clipboard`, which is
`arboard` behind a `Result`/`Option`. Nothing in `TuiDocumentPresentation`
stores yanked text. Two consequences a maintainer should not have to
rediscover:

- `p` pastes **whatever is on the OS clipboard**, including text copied from
  another application. That is Helix's own behaviour with system-clipboard
  integration, and it is the reason Helix's `R` is `replace_with_yanked`
  rather than a register operation: with no register, the clipboard *is* the
  yanked text.
- The clipboard is **not editor state**, so it is read by the App layer. The
  buffer reports `BufferKey::PasteAfter` / `PasteBefore` / `ReplaceWithClipboard`
  carrying a `ClipboardVerb`, exactly as it reports `YankRange` carrying a
  range. A second clipboard abstraction was not invented.

Three outcomes are reported separately, because a `p` that silently does
nothing is indistinguishable from a keypress that was never delivered: a
read-only or busy buffer (the same notice every edit verb uses), a **failed**
read (`None` from the system), and an **empty** clipboard (`Some("")`, a
successful read of nothing). `apply_clipboard_text` takes the read as a
parameter rather than calling `read_from_clipboard` itself, which is what makes
all three reachable in a test without a test writing to — and stealing — the
developer's real clipboard.

**`r`, `R`, `~`, `` ` `` and `` Alt-` `` share one target rule.** Each acts on
the held selection when there is one, and on the character under the cursor
when there is not: Helix names the target as *the selection*, and a bare cursor
in this editor is an offset rather than a selection. With nothing selected the
two readings coincide for a single character, which is why `~` flips one letter
or a whole phrase by the same code. At the end of the buffer there is no
character, so the range is empty and all five are no-ops — the same answer
`DeleteChar` gives.

**`~` flips; `` ` `` and `` Alt-` `` set.** One `case_range` with a `CaseMode`
drives all three, and the modes differ in a way that is observable on the second
press: `Flip` maps each character to the other case, so `~ ~` returns the
original, while `Lower`/`Upper` map to a named case, so pressing them again is
a no-op and is *reported* as one rather than submitted as an edit that pushes an
undo entry changing nothing.

Unicode case mapping **expands**, and the two families handle that differently.
`Lower`/`Upper` use the whole expansion (`ß` → `SS`, `İ` → `i` + U+0307),
because they name the whole thing. `Flip` takes only the first character of an
expansion, because `ß` has no lowercase form to become and a flip that grew
would never return to the original — it would stop being a toggle. That is a
real, stated asymmetry (`Alt-` ` on `ß` gives `SS`; `~` on `ß` gives `S`), not
an oversight, and both are pinned by tests.

**Those six go through `editor_editing_verb`, not `resolve_edit`.** Same
read-only gate, same snapshot, same `EditorEdit`, same `submit_edit` funnel; one
difference, and it is the reason the helper exists at all: they resolved their
target *from* the selection, so they must clear it. `submit_edit` deliberately
leaves `presentation.selection` alone — most verbs have no business touching it
— and a selection left over a replaced range is a highlight painted over text
that is no longer there. Expressing the clipboard payload in `EditorCommand`
instead would have meant a data-carrying verb enum that the motion machine and
the `Alt-.` recorder must also know about, so the verb enum stayed a key
identity.

**Character safety is inherited, not re-derived.** Every transform reads
through `clamp_offset` on both ends and never calls
`read_bytes(offset, offset + 1)`, which refuses inside a multi-byte character —
the defect M005 found in `w`/`b`/`e`. An edit whose inserted text is longer than
the range it replaces is safe precisely because `submit_edit` clamps
`cursor_after` against the **post**-edit snapshot.

One trap is worth naming because it is invisible: `next_char_boundary(0)` on a
document that is a *single character* returns `None`, which reads correctly at
the end of a document and wrongly at the start of one. `char_end` resolves it to
the document length, which is what tells those two cases apart. It is the same
`None`-versus-`Some(len)` distinction M005 hit in `long_word_end`.

**Cursor placement is the same for every verb here: the last byte written.** In
Normal mode the cursor sits *on* a character, so leaving it one past the edit
would put it on whatever followed — and `p p` would step over the character
between the two pastes instead of appending. It is `insert_text`'s `true` that
is the exception, because there the cursor is a bar between characters.

None of these is `stay_insert`: they are Normal-mode verbs, and an accepted
edit must not hand the keyboard to the document.

#### One binding moved: `R`

`R` used to reload from disk and throw the local draft away, as a Normal-only
**guard-block** chord. Helix gives `R` to `replace_with_yanked`, and a
guard-block chord is answered *before* mode dispatch — so leaving it would have
shadowed the new verb while surviving it, which is the one failure this
dispatch chain is arranged to make impossible. The chord and the
`BufferKey::RequestReload` variant are gone; reload is `:e`
(`EditorCommandName::Reload`), which already reached `reload_editor` directly.

The capability survived the rebinding. The *keystroke* did not, which is the
observable cost, and it is why `scripts/check_tui_editor_key_authority.py`
now asserts the two remaining guard-block chords by name instead of three.

### The editor's inline assist (ADR-0066)

The editor can ask a model for an insertion at the cursor. The contract is
ADR-0066; the implementation is
`crates/codegg-tui/src/editor_inline_assist.rs` (the state) and
`crates/codegg-tui/src/commands/editor.rs` (the verbs).

**The gesture.** `space`, `q`, `a` in the editor's Normal table opens
the prompt field. It is a key *sequence*, not a chord: `space` is Helix's
root minor mode, `q` is the menu this configuration added, and `a` is the
entry inside it. Each level paints the menu it is waiting in, so the reader
sees `q` and then `a` instead of having to remember the path.

The remaining inline-assist chords keep the `{CONTROL, ALT}` family: the app
never pushes keyboard-enhancement flags, so `Ctrl+Shift+X` is
indistinguishable from `Ctrl+X`, while `Ctrl+Alt+X` is not.

**The field owns the keyboard.** While it is open, the prompt field is asked
before every other editor surface, so a keystroke cannot reach the document
behind a line the reader believes is capturing it. The field has its own
NOR/INS mode, its own multi-line text, and its own model and thinking level
for that request only. It does not share the composer's claim table: on the
editor route the composer refuses bare text, so a field that leaned on it
would never see a keystroke.

**The field is a document-flow band, not a dialog.** It is spliced into the
line flow directly under the cursor's line, spans the text area's whole width,
and consumes its own rows from the viewport, so the document below it moves
down and nothing is covered. Its rows carry no gutter and no line numbers — the
border occupies the gutter columns — which is what tells the reader the band is
an input rather than file text. When the cursor is near the bottom, the render
window shifts down by the deficit (a render-local adjustment; the stored scroll
position is untouched) so the whole band stays visible. A window too small to
host the band plus the cursor's line omits the band rather than falling back to
a floating box.

The field's buffer reuses the composer's multi-line text *model* as a type —
one implementation of word motions, selection and a bounded undo history —
but it holds its own instance and its own keyboard. What it borrows is the
buffer's mechanics; what it never borrows is the composer's claims.

`Esc` in insert mode is the Helix mode step, which is the only way the
field's normal-mode verbs become reachable. `Esc` in the field's normal
mode clears the instruction and dismisses the field in one press: the
instruction goes with it, so a dismissed prompt leaves no residue for a
later undo to resurrect. `Enter` submits, `Shift+Enter` starts a new line,
`Tab` cycles the model and `Shift+Tab` cycles the thinking level. The
catalog is read from the daemon's published list at the moment of the
keystroke rather than held by the field, so the field holds no list of
strings at all.

**The pending region is not document text.** The answer is held in a bounded
payload (`MAX_EDITOR_INLINE_PAYLOAD_BYTES`, `MAX_EDITOR_INLINE_PAYLOAD_LINES`)
anchored at a document byte offset and at the revision it was asked against.
The document's bytes, the file on disk, the language server and the undo
history see nothing until the operator approves. The renderer draws it as a
differentiated region spliced into the line flow; the region's bytes do not
enter the cursor's byte arithmetic, the selection ranges, the search matches
or the undo history.

`scripts/check_tui_editor_text_authority.py` was amended with exactly one
allowance for this payload: a field named `generated_text` is permitted
only as a plain `String` in a file that declares the payload bound, and the
guard's self-test proves both halves — the same field name in a file with no
declared bound is rejected, and a payload held in a container is rejected.

**The fence.** An answer is applied only when the request id, the editor's
document generation and the document's **daemon** revision all still match,
and only for the document the request named. The revision is the daemon's,
not the frontend's local buffer counter: the two are different counters
with different lifetimes — the local buffer's revision counts local edits
and resets to zero when the buffer is replaced by a daemon snapshot, while
the daemon's revision is the document's own version and is what the daemon
itself compares the request against. Comparing one against the other
retires every region at once, which is why the request, the renderer and
the approval all read the same one.

The region's applicability is **one predicate**, computed once and used by
all three surfaces that can see it: the renderer draws the region only when
it applies, the review menu is raised only when it applies, and the
approval refuses it when it does not. A surface that disagrees with
another is a surface that claims keys the reader cannot see: the menu's
`a`, `d` and `e` are live exactly when the menu is drawn.

A newer request supersedes an older one, and the older answer is dropped.
Every drop is reported in the editor's notice, because a silent drop reads
as a hang. The pending payload is frontend state and is **not** durable: a
daemon restart discards it, which is a stated fact rather than a defect,
because an unapproved insertion has no durable meaning.

**Approve and discard.** Approval revalidates the anchor against the
document's current daemon revision **and** against the document's identity,
builds exactly one insertion edit and submits it through `submit_edit`, so
the editor's undo, cursor and history semantics apply unchanged and one `u`
takes the whole insertion back. A refused submission leaves the payload in
place and the document unchanged. Discard drops the payload with no edit, no
undo entry and no write. There is no second apply path: the region never
rides `LspPreviewApply`, which refuses a dirty document.

Approval is a **Normal-mode verb**, exactly like a paste: the insertion does
not hand the keyboard to the document, so the editor stays in Normal and the
app's key routing stays with it. A presentation in Insert with the routing
still in Normal is a cursor that looks editable and swallows nothing; and an
approval that entered Insert would take `u` with it, so the one keystroke
that takes the whole insertion back would have become a typed `u`.

**The review menu is derived, never latched.** Moving the cursor onto the
region's anchor raises a floating menu offering `a` (accept), `d` (deny)
and `e` (edit). Its visibility is recomputed every frame from the
cursor's byte position against the region's anchor, so a menu that is on
screen is on screen *because* the cursor is in the region; nothing latches
it and nothing can leave it stranded. The comparison is in document
coordinates: the region's own bytes are not document bytes, so the
region's display height does not enter it.

**The geometry comes from the editor's own viewport.** The anchor is the
cursor's *display column* on its *screen row*, computed from the editor's
viewport and the row's horizontal scroll offset. A byte offset is not a
column, so tabs and wide characters are accounted for, and a cursor
scrolled out of the horizontal window opens no menu. The menu is drawn on
the row after the region's block, flipping above the cursor when that row
would leave the text area, and it is clamped rather than clipped. It never
reserves a row, so the document's rows do not move when the menu opens.

**The placement is after the region, not on it.** The milestone plan places
the menu "below and to the right of the cursor". The region is spliced into
the line flow immediately below the cursor's row, so a menu on the
cursor's next row would cover the payload it exists to review. The menu is
therefore placed after the region's own rows: it keeps the cursor's display
column, so it stays anchored to the cursor, and it leaves the generated
text readable. Like the editor's other floating surfaces — the command
palette, the completion popup, the language-server panel — it is an overlay:
it covers document pixels rather than reserving rows, and the document's row
positions are unchanged. This is the one place where the implementation
follows the plan's *intent* (a cursor-anchored floating menu that never
reflows the document) over its letter, and the reason is recorded here.

**The menu owns three keys and no more.** While it is open it claims `a`,
`d` and `e`; every other key falls through to the editor's Normal table,
which may move the cursor and thereby dismiss the menu. `a` and `d` are
M001's approve and discard actions — the menu adds a surface, not a second
apply path with different semantics. `e` is new: it discards the region,
cancels an in-flight request for that same region, and re-opens the prompt
field with the previous instruction, so a revised attempt needs no
retyping. The superseded request's answer is dropped by the existing
request-id and generation fence.

**The answer travels on the request's response.** ADR-0066 says the answer
arrives as a new event. The implementation answers the request with
`CoreResponse::EditorInlineGenerated` instead, and the reason is delivery:
the editor route has no session, the daemon's event stream is session-scoped,
and every other editor document flow (`DocumentOpen` →
`CoreResponse::DocumentSnapshot`, `DocumentChange` →
`CoreResponse::DocumentChanged`) is request/response rather than
event-driven. The Decision's substance is unchanged — one-shot request, no
turn, no session, no tool loop, a payload that carries the request id, the
document identity and revision, the model, the effort label and the text —
and only the channel differs. The deviation is recorded in the milestone's
closure record.

### The editor's configurable keymap (Helix-style configuration)

The editor's **minor modes** are configurable, in Helix's own configuration
format: a TOML file whose tables nest, one table per mode and one table per
nested minor mode. `[keys.normal.space.q]` with `a = "llm_insert"` means:
in Normal mode, `space` opens the space menu; inside it, `q` opens a menu of
its own; inside that, `a` runs the command named `llm_insert`. A table value
is always a nested minor mode and a string value is always a command name, so
the table form and the inline form (`q = { a = "llm_insert" }`) parse to the
same tree.

**Three layers, base first.** The shipped defaults
(`crates/codegg-tui/assets/editor.toml`, embedded with `include_str!`) are the
base; the global file (`<config dir>/codegg/editor.toml`) is laid over them;
the project file (`.codegg/editor.toml`) is laid over that. A layer that
cannot be read or parsed is **reported, not raised**: a broken user file
degrades to the defaults rather than refusing to start the TUI. The problems
are carried on `EditorKeymap::problems`.

**The parser is not the editor's.** `codegg-config` owns the format —
`crates/codegg-config/src/editor.rs` parses the TOML into `EditorConfigFile`
and resolves the two file paths — because a configuration file is a
configuration concern and the config crate is where the layered discovery
order already lives. It keeps the key spellings as **text**: what `C-x` means
is the frontend's business, and the config crate must not own key semantics.
`crates/codegg-tui/src/editor_keymap.rs` interprets them.

**One grammar, one path.** The space menu and its nested menus are one
grammar, so the pending prefix carries the **path** rather than a level
counter: `EditorPrefix::Space` is the root and `EditorPrefix::SpaceMenu(path)`
is a nested menu, and `EditorPrefix::space_menu_path` is what tells the
resolver which menu's entries the next key is matched against. The path is a
`Copy` value with a bounded depth (`MAX_MENU_DEPTH`), so the prefix stays
`Copy` and the presentation keeps exactly one pending-prefix field — the
property `scripts/check_tui_editor_prefix_state.py` polices.

**One resolver, three consumers.** `codegg-config` owns parsing and flattening
(`EditorConfigFile::{flatten_focus,flatten_legacy_modes}`); `EditorKeymap` in
the TUI compiles every flattened leaf against `EditorKeyAction` (the editor's
command names, Helix motions/verbs/mode entries and global `ActionKey` names)
into one keyed tree per focus and mode. A focus-scoped table nests under
`[keys.<focus>.<mode>.<key sequence...>]` for focuses `global`, `editor`,
`composer`, `panel`; the legacy `[keys.normal...]` spelling is parsed as the
editor's Normal mode and overlaid below the canonical table.

**Configured bindings run before the built-in leaves.** In the editor's Normal
mode `handle_normal_key` consults the resolver first: a configured single
chord or a multi-key sequence rooted at any key replaces the built-in Helix
binding for the same key or prefix, a sequence arms
`EditorPrefix::Keymap(path)` in the one pending-prefix field, and an unmatched
key retries into ordinary resolution (`swallows_unmatched` stays `Goto`,
`View`, `Register`). Every configured action runs through the existing
funnels: `execute_key_action` sends motions to `helix_motion`, edits through
`apply_helix_edit`, insert entries through `enter_insert`, colon commands as
`EditorPendingEffect::RunCommand`, and global actions through
`App::run_keymap_global_action`. The space menu and its nested tables remain
one grammar on `EditorPrefix::Space`/`SpaceMenu(path)`; a configured leaf
inside one may name any `EditorKeyAction`.

**Global, composer and panel maps.** `EditorKeymap::apply_global` and
`apply_composer` overlay `ui_state.bindings`; `apply_panel` overlays
`ui_state.panel_bindings`, which a focused side panel consults. The overlay is
applied after `build_bindings`, so precedence is project over global file,
canonical over the legacy `[keys.normal...]` alias, and both over the legacy
`codegg.jsonc` `keybinds` map. The editor route consults the global map
(`global_action_for` → `App::run_keymap_global_action`) before its buffer
keymap in Normal mode, reusing the App's existing action entry points.

**Diagnostics are startup toasts, never silent.** Unknown actions,
unsupported modes, unparseable keys and an action/prefix conflict at the same
key are recorded in `EditorKeymap::problems`; `App::with_config` surfaces each
as a toast and the previous or default binding remains in force.

**Help is generated from the active resolver.** `HelpDialog::with_keymap`
appends an `Active bindings` section from `EditorKeymap::help_rows`, one row
per configured binding with its focus; the docked help panel receives the same
resolver through `PanelCtx::keymap`. Rows keep the `HelpRow` shape, so the
filter searches them like the static rows.

**The menu is a window in the lower right.** It is anchored to the bottom
right of the text area, flush with the pane's right edge, and it lists the
keys the open menu offers with a one-line label for each. It never reserves
a row, so the document does not reflow when it opens. The lower-right corner
is the one deliberate divergence from Helix, whose menu floats at the cursor:
the corner is where the editor's own chrome already sits, so the menu never
covers the text being edited.

**The root menu merges the built-in leaves with the configured ones.** The
Helix glyphs the editor answers to are listed alongside whatever a
configuration file adds, and a configured key wins on a clash. A leaf the
build cannot honour is listed too, dimmed, so the menu never hides a key
that exists. The window is titled by its level (`Space`, `Space q`) and its
bottom border carries the pop-back key (`<space>`), so a nested menu says how
to leave it.

### The editor's VIM profile and the global switch

The editor has two keymap profiles behind one buffer: Helix (default) and VIM.
`App.ui_state.vim_mode` is the global source of truth; the config key
`vim_mode` seeds it at construction, and `EditorState.vim_mode` is synced from
it in `crates/codegg-tui/src/commands/editor.rs::dispatch_editor_key` before a
key is routed, so an editor opened or restored after a switch follows the
active profile rather than the profile it was created under.

**Dispatch ownership.** `editor_buffer_key` sends the buffer to
`crates/codegg-tui/src/commands/editor_vim.rs::vim_buffer_key` when
`EditorState.vim_mode` is set and the buffer mode is anything other than
Insert. In VIM Normal, `vim_normal_keymap_key` resolves a configured
`editor.toml` editor binding — including a multi-key prefix — before VIM
motions, unless a VIM visual selection, pending gesture, operator or count is
armed; an unclaimed key falls through to `vim_buffer_key`. The Helix grammar
in `handle_normal_key` is untouched when the profile is off; the editor
route's configured global binding check is skipped in VIM Normal. In
`App::on_key_inner` a VIM editor in Normal or Visual owns ordinary keys ahead
of the center-tab chords (modified chords still take the ordinary lookup
first); Insert always hands keys to the existing insert path. Visual selection
uses the editor's Select presentation while the App's input mode stays Normal.

**State is gesture state, not a second prefix machine.** `VimState` on
`EditorState.vim` holds only the pending gesture: `VimPending` (`Goto`,
`TextObject`, `Find`, `ReplaceChar`, `Register`), the waiting
`VimOperator` (delete, change, yank), operator and motion counts,
`register`, `VimVisual` (char, line, block) with its anchor and column, and
`VimFind` for `;,`. The Helix `EditorPrefix` and its single
`pending_prefix` field remain the one prefix machine; blur clears VIM's
partial gesture and attaching a different document resets `VimState`.

**Grammar coverage.** Motions cover `h/j/k/l`, arrows, `w/W/b/B/e/E`,
`ge/gE`, `0`, `^`, `$`, `_`, `g_`, `gg/G/count+%/`, `g0/g$/gj/gk`,
`f/F/t/T` with `;` and `,`, `(/`/`)`, `{/}`, `H/M/L`, `Ctrl+d/u/f/b`, and
counts (with VIM's doubled-operator line ranges). Operators `d`, `c`,
`y`, `>`, `<`, `g~`, `gu` and `gU` take motions, text objects or a doubled
key (`dd/cc/yy`, `>>/<<`, `g~~/guu/gUU`); text objects are `iw/aw`,
`iW/aW`, `i(/a(/i)/a)/ib/ab`, `i[/a[/i]/a]`, `i{/a{/i}/a}/iB/aB`,
`i</a</i>/a>`, `i"/a"`, `i'/a'`, ``i`/a` ``, `ip/ap` and `is/as`.
Direct edits are `x/X/D/C/Y/S/s/r/J/~`, `gJ` (join without a space),
`Ctrl+a`/`Ctrl+x` and `p/P`; insert entries are `i/I/a/A/o/O` (`o/O`
reuse `editor_open_line`). Visual char/line/block (`v/V/Ctrl+v`) accepts
`o/O` end swap, `i/a` text objects, `d/x/D/X/c/s/C/S/y/Y`, `></<`
indent/outdent, `r<char>` replace, `~/u/U` case changes, `p/P` and
`zz/zt/zb` view alignment. Registers use the existing register store (`"`
target, named, unnamed, black-hole, system clipboard); the search register is
refused with the read-only notice and oversized writes report a truncation
notice. Search is `/ ? n N * #`, the command line is `: ` (including the
editor's commands and the profile switches below), history is `u` and
`Ctrl+r`, `.` returns `BufferKey::RepeatInsert` through the existing repeat
path, `z` followed by `z/t/b` sets the viewport through
`editor::view_align_line` without moving the cursor, and `Esc` exits Visual
or cancels a pending gesture. Leaving Insert runs `finish_insert` to clear
the gesture and step the cursor back onto the last inserted character,
matching Vim's cursor convention. Every mutation goes through `submit_edit` /
`editable` and the existing undo funnel; a read-only document refuses mutating
entries with the existing read-only notice. Line motions clamp to
`last_reachable_line`, the last line the cursor can occupy rather than the
phantom line after a trailing newline; `count+%` uses VIM's ceiling rounding.

**Parity extensions and deliberate limits.** The tandem parity audit shares
helpers between profiles: `editor::detect_indent_unit` (four-space fallback)
drives `>`/`<`, `editor_vim::increment_number_at_cursor` drives
`Ctrl+a`/`Ctrl+x` in both Helix and VIM (preserving hex/octal digit width and
leaving decimal output unpadded), and `transform_case` plus
`apply_char_operator`/`apply_line_operator` and the visual helpers own the
case, indent and visual-line commands. An indent operator with an empty range
falls back to the cursor line; delete-plus-indent doubled sequences such as
`d>>` stay no-ops as in stock Vim. Helix Normal adds `Home`/`End`/`Ctrl+b`/`Ctrl+f`
and Insert adds `Home`/`End`/`PageUp`/`PageDown`. VIM's `.` repeats only the
last insert, `R` is unbound in VIM (Helix `R` still replaces from the
register), and macros, marks, numbered registers, the full ex language,
window commands and Visual increment remain out of scope. Helix `End`/`$`/`gl`
use the shared `LineEnd` content-boundary contract (stock Helix selects the
last character), Helix `Ctrl+a`/`Ctrl+x` use the shared number-token rules
rather than stock selection-text increment, `>`/`<` use the detected indent
unit rather than Vim's `shiftwidth`, and VIM `gq` reflow is unbound.
Helix-only multi-selection and tree-sitter surfaces stay Helix-only. Stock
divergences are recorded in `docs/tui.md` and the K003 parity receipt; do not
silently bind one without updating this contract.

**Switching is immediate, global and persisted.** The profile switch is
`commands/editor_vim.rs::switch_vim_profile`, which calls
`apply_vim_profile_with(app, enabled, persist, save)`. The switch sets
both `ui_state.vim_mode` and `editor_state.vim_mode`, resets
`EditorState.vim`, leaves Insert for Normal through `enter_editor_normal`
and `finish_insert` when enabling while typing, clears a Select
presentation, rebuilds `ui_state.bindings`, `ui_state.panel_bindings` and
`ui_state.help_lines` through `build_bindings` with the `EditorKeymap`
overlays and `build_help_lines`, and records the editor notice
`Editor profile switched to VIM|Helix`. Persistence writes the boolean
`vim_mode` through `codegg::config::config_write::ConfigDelta` and
`apply_delta(ConfigLayerKind::Global, ...)`. A failed write keeps the live
switch, emits an error toast and puts the failure on the editor notice; the
next restart reloads the last persisted value. Tests set
`App.persist_vim_mode_to_config` false (or call `apply_vim_profile_with`)
so they never touch a real config file.

**Surface wiring.** The catalog registers `/vim` and `/helix` (alias
`/hx`), mapped to `FrontendAction::EnableVimMode` and `DisableVimMode`,
and the TUI's `BuiltinSlashAction::Vim`/`Helix` dispatch to the same switch.
The editor ex command line parses `:vim` and `:helix`/`:hx` as
`EditorCommandName::VimMode` and `HelixMode`. The editor chrome shows the
active profile through `EditorWidget.profile` (weighted as
`ClusterWeight::Profile`); a transient editor notice takes the row ahead of it
and the profile label returns after the next edit clears the notice. Help shows
`Editor profile: VIM|Helix` in both the static help lines (`build_help_lines`)
and the searchable help rows
(`components/dialogs/help.rs::searchable_help_rows`).

### The editor's Helix UX surface

The editor's chrome, motions, and selection policy, after the Helix UX
improvement roadmap (`plans/subsystems/tui-editor-helix-ux-improvement-roadmap.md`).

**One bottom row.** `CHROME_ROWS` is `1`. The block's top border carries **no
label** — it used to carry `{path} · {mode} · {status}`, and all three moved:
the path and the status to the single bottom row, the mode to the badge above
the input box. The bottom row has a **left slot** (the file's path, or the
modal `:`/`/` line when one is open) and a **right slot** (the status cluster).
The line number and the column are gone: they restated the caret, which is
already on screen.

**The cluster reads as one story, left to right.** The **persistent signals**
come first — the modified state, the language-server state, the scope badge,
writable or read-only, the LSP semantic-coverage note, the "line too long"
marker — then the **transient disclosure** (the find note, the search count,
the history position), then the **notice**, then the **armed prefix**. The armed prefix is **last**, at the far
right of the row: it is the one element that appears and disappears on its
own, so it gets a home nothing else competes for, and "did my `g` register?" is
a question that has to be answered at a glance.

The server-state word is `lsp…` while publication or diagnostics are warming;
`lsp` requires both a `Synced` document witness and `Ready` diagnostics.
`lsp degraded`, `lsp unavailable`, and `no lsp` remain distinct. A legacy
snapshot without a sync witness is not labeled warming. A **safety status**
(a disk conflict, a lost document, a dead transport, a resync requirement, or a
read-only attachment) is a *caveat*, not routine status: it takes the caveat
weight, so it outranks the server-state word instead of being squeezed out by
it. `EditorStatus::is_caveat` is the single classifier, and the renderer reads
it through `EditorWidget::status_caveat`. The `F2` list stays manual. The TUI has no bounded editor-readable `$/progress` source, so indexing
and progress prose are skipped rather than inferred.

**The Insert-mode completion request is a schedule, not an accept path**
(M004). After an Insert-mode edit changes a workspace document,
`handle_editor_key` arms one deadline (200 ms,
`EDITOR_COMPLETION_DEBOUNCE`) on the editor state.
A newer edit, leaving Insert, closing or switching the document, a generation
bump, or any explicit trigger (`F8`, Insert `Ctrl-x`, `:complete`) cancels it,
and the explicit triggers call `start_editor_completion` immediately instead.
`service_editor_completion_debounce` re-checks the generation, the active
editor view, the Insert mode, the local document revision and the completion
scope before it issues anything; a mismatch drops the schedule without a
request. Only a workspace-scoped document can arm completion:
`commands/editor.rs::current_completion_scope` rejects every scope other than
`DocumentScope::Workspace` with `CompletionScopeError::Unavailable`, so the
virtual `COMMIT_EDITMSG` document never schedules debounce or issues an LSP
request. The fired request reuses the explicit path and the existing popup.
Acceptance is unchanged: nothing is inserted on arrival, and a candidate
applies only on the explicit key through the revision witness. The timer is
what arms the idle timed loop — without that, the deadline would not fire
until the next keypress, the same trap as the exit-arm window.

**The two slots never overlap, and the cluster is fitted by rank.** The path
keeps what it needs up to a third of the row and the cluster takes the rest;
when the cluster still does not fit, `fit_cluster` drops the **least important
group** first (`ClusterWeight` in `crates/codegg-tui/src/components/editor.rs`) — busy, then
the modified state, then the server state, then the writability marker, then
the scope badge, then the disclosure — and a group that is still too wide on
its own is cut from the
**right**, because the head of a sentence is the part that answers the question
("3 matches · partial" beats "· n/N next/prev"). A caveat ("line too long",
"highlighting truncated") outranks all of them: dropping a caveat is not a
smaller truth but a **misleading** one — a truncated prefix that reads as the
whole line is worse than a missing footnote.

**The `:` line takes the bottom row**, and the path is erased while it is open,
because the reader is looking at what they are typing. The command's fuzzy
match list renders as a **floating overlay** on the row above rather than as an
allocated row: allocating one would change the text area's height, which
changes the visible line count, which re-resolves the viewport and can move the
caret's screen row under the reader's first keystroke.

**The scrollbar** renders in the column the viewport has always reserved —
`text_columns = area_width - gutter - 1` — and which nothing ever drew in. The
thumb is sized by how much of the document is visible and placed by where the
view starts, so it maps the document rather than pointing at the caret.

**`scrolloff` is 5** (`editor::SCROLL_OFF`), Helix's `editor.scrolloff` default.
The one reveal rule lives in `editor::reveal_cursor`: the caret rests between
row `scrolloff` and row `H - scrolloff - 1`, so the page stands still while the
caret walks the last few rows and moves only when the caret would leave the
margin. At the two ends of the document the margin gives way, so the caret can
reach the first and last lines. `resolve_viewport` uses the same rule, so a
jump to a match lands where a jump to the end of the buffer lands.

**A page is a page.** `PageDown`/`PageUp` are their own commands; `Ctrl+d` and
`Ctrl+u` are half of one. They used to be the same motion behind two names, so
`PageDown` moved half a screen. A page moves the **view** by a page and the
caret with it, so the caret keeps its screen row — and the page is measured
against the **real** pane height, which the renderer publishes on the
presentation, not against a fixed guess.

**View mode** (`z`) is the one grammar whose leaves move the *view* rather than
the caret: `c` centres, `t` and `b` align the top and the bottom, `j` and `k`
scroll a line at a time. The view offset rides on the presentation and any
caret motion re-attaches the view. `gt`/`gc`/`gb` are bound goto leaves: the
caret moves to the top, the middle, and the bottom of the **screen**. They were
on the omission list because they resolve against the real viewport, which is
what the renderer now publishes.

**`:50` jumps to a line.** `EditorCommandName::GotoLine` is in the `:`
registry, and the parser recognises a **numeric** line *before* it looks for a
name — `:50` has no name to match. The completion path short-circuits the
fuzzy matcher for a numeric query, because "5" is a subsequence of
"split-regex" and of "complete", so `:5` used to offer those two ahead of the
line jump the reader asked for. The number is one-based, and `:0` is refused
rather than clamped.

**`SEL` is a mode, and the badge says so.** `EditorMode` gains `Select`; `v`
enters it and arms a character selection, and `v` again or `Esc` leaves it and
drops the selection. Outside select mode a movement **drops** a held selection;
inside it a movement grows it. A selection that outlives the movement that
made it reads as "something is still selected" long after the reader thought it
was gone. The composer badge reads `[NOR]`, `[INS]`, or `[SEL]`.

**`e` and `b` select the word they land on.** The selection's head is on the
caret and its anchor on the word's other end, so `b` produces a backwards
selection and the highlighted span is the word either way. `w` does not select:
it is a positioning motion, and a reader who pressed it wanted to be
somewhere rather than to have a word highlighted.

**`x` on an empty line highlights the line.** A line-mode selection is a
*row* fact, and the byte range of an empty line is a single terminator byte the
row has no cell for — so the range alone cannot say "this row is selected".
`editor::line_selection_covers_line` answers that, and the renderer paints the
row's whole background.

**`space ?` opens the command palette** — a centred box with a filter bar, a
match count, and the editor's own commands. `Enter` runs the selected
command, or hands a command that takes an argument to the `:` line
pre-filled. The palette is modal: while it is open it owns every key, so the
filter never types into the document behind it.

Its rows are two kinds. A **command** is runnable, and it is filtered by its
own long snake_case name — `goto` finds `goto_line`. A **key** is the
editor's own binding, listed so it can be looked up, and it is filtered by the
binding itself or by what it does — `word` finds *next word start*.
Selecting a key says that it is a key rather than pretending to run it.

**The keymap box is retired.** It used to be a floating catalogue of the
editor's keys in the bottom-right corner, and it carried the same information
the palette's key rows carry, scrolled rather than searched. Its rows now
live in `crates/codegg-tui/src/editor_palette.rs` as `EDITOR_KEYMAP`, so
nothing was lost: the key that was supposed to answer "what can I press
here?" still does, in a box the reader can search.

**The composer has no hint row; its keys live in the space menu.** The
contextual space menu carries the composer's live verb entries and `? help`;
the `[NOR]`/`[INS]` badge directly above the input still names the mode. The
editor surface uses its configured `EditorKeymap::menu_view` through the same
shared overlay renderer, so one grammar and one box serve both surfaces and
neither claims a second visible hint row.

### Project-scoped file tree (M006-D)

`Route::Editor` renders a workspace file tree in a pane to the left of the
buffer, shown with `Ctrl-T` and hidden by default so the M006-A surface is
unchanged until the user asks for it. `src/directory_listing.rs` holds the
single shared walk, `crates/codegg-tui/src/file_tree.rs` the presentation node model
(delegating to the shared walk), `crates/codegg-tui/src/app/state/file_tree.rs` the view
state, and `crates/codegg-tui/src/components/file_tree.rs` the widget.

**The tree follows the agent.** A `FileChanged` event does not rebuild inline.
`FileTreeScanCoordinator::schedule_file_change_refresh` records the active tab's
canonical scope and a 100 ms quiet deadline, and the event loop's quiet-time
pump issues the rebuild once the stream has been quiet. A burst therefore
produces one rebuild, and a refresh whose captured scope no longer matches the
active tab is discarded instead of being written into another workspace's tree.
The token and context readouts are **turn-completion data**: they are assigned
from turn events (`ContextUpdated`, and the turn-completion path in
`app/mod.rs`) and reset on a session switch, not sampled continuously.

**The tree is a navigator, not a content path.** It enumerates directory
*entries* and never reads file bytes. Opening an entry calls the existing
`open_editor` verbatim, so the tree inherits that command's lexical
validation, its already-open short-circuit, its daemon-authorized
attachment, and its request/generation discipline rather than duplicating
any of them. Document text remains owned by the M005 controller, which is
why `scripts/check_tui_editor_text_authority.py` stays green and
non-vacuous: that guard's `SCANNED_FILES` list is fixed at the five editor
modules, and this feature does not widen it.

**Bounded on every axis.** The walk caps the embedded depth window (3), total
entries (4096), and per-entry name length, and records which bound stopped it
so the pane can render a truncation notice instead of presenting a partial
tree as complete. The depth figure is a *window*, not a navigation limit —
one listing is scoped, and `l` re-walks a selected directory as a new root
against the same budget, so a three-level embed bounds a response rather than
a workspace. See "Depth is a window, not a navigation limit" under the C004
walk budget below for why the window is what keeps every top-level row
inside the 512 KiB wire cap. An unreadable subdirectory is skipped rather
than treated as fatal, so a permission-denied folder cannot blank the tree.
Only the rows that fit the pane are materialized, so per-frame cost is a
function of the viewport rather than of the workspace.

**Symlinks are never followed**, at any depth, including directory
symlinks. The test is on the raw entry, because `canonicalize` resolves a
symlink and would then report the target as an ordinary directory. Paths are
built from validated component names rather than by joining arbitrary
strings, so a tree-derived path is always workspace-relative and cannot
contain `..`.

**Authority (C005/ADR-0022).** Directory enumeration is daemon-owned: the
command layer sends `CoreRequest::WorkspaceDirectoryList` carrying the
tab's canonical project/workspace binding, and the daemon resolves its own
canonical root, enforces `DirectProject + FileRead` containment, and walks
with the single shared walker. The TUI displays only daemon-origin
metadata keyed to the echoed daemon workspace identity plus the existing
generation/root/request fencing — it never walks its own filesystem, in
any mode including standalone. A same-spelled local path can describe a
different machine's directory, so there is deliberately no local `read_dir`
fallback: an unavailable daemon listing is an explicit error, and
`scripts/check_daemon_listing_authority.py` rejects reintroducing TUI-side
enumeration on the listing path. The tab's `workspace_root` remains only
fencing state (which workspace the pane believes it shows). There is no
`current_dir()` read and no path-as-identity, so
`scripts/check_tui_project_authority.py` holds by construction.

**The session's own root survives the restore.** `tab.workspace_root` is
mutable state, and the tab manifest is *user*-scoped
(`default_tui_state_root`), not workspace-scoped — so it can legitimately
name a project from an earlier session. `apply_restore_plan` clears every tab
before installing restored ones, which meant launching `codegg` in a git
worktree could silently activate a tab rooted in whatever checkout the
previous session used, with nothing on screen saying so. Because that root
anchors every relative path in the session (tools, `@` completions, the file
tree), it is the same failure class as a tool reading the daemon's launch
directory: the session gets retargeted into a tree the user never opened.

`restore::LaunchBinding::capture` snapshots the root, identities, model, and
agent off the active tab **before** the plan clears the container — whatever
the session was actually anchored to, including a daemon-canonicalized form
that differs from the frontend's launch directory.
`restore::preserve_launch_binding` then either leaves an agreeing restore
untouched (keeping the plan's heavy session load), focuses an already-restored
tab for that root, or re-establishes the tab — and drops the heavy load in the
latter two cases, because it targets a session the user is no longer looking
at. The disagreement is reported as a restore diagnostic plus a warning toast
naming the root that was preserved. Reporting rather than silently correcting
is deliberate: the user may have meant to resume the older project, and
discarding their restored tabs would be the opposite mistake — what is never
acceptable is the two disagreeing invisibly. A `None` root is compat mode
(the launch directory could not be canonicalized) and preserves nothing. Reporting rather than silently
correcting is deliberate: the user may have meant to resume the older project,
and discarding their restored tabs would be the opposite mistake — what is
never acceptable is the two disagreeing invisibly.

**The editor locator is persisted, and it is not a path authority.** The
manifest carries an optional `editor` locator —
`crates/codegg-tui/src/app/state/manifest.rs::PersistedEditor` — holding a
workspace-relative `path`, the daemon-confirmed `project_id` and
`workspace_id`, and the presentation offsets `cursor_byte`,
`viewport_line` and `view_scroll`. It never holds file content and never an
absolute path: `is_safe_relative_path` refuses an absolute path, a `..`
component, and a Windows drive or UNC prefix — the last lexically on every
host, because a manifest written on Windows can be read on Unix, where
`Path::components` does not recognize the prefix — at load, and the bounding
keeps the tabs while dropping the locator. The locator is recorded from `attachment_info()` only while the
attachment's scope is `DocumentScope::Workspace`, so a global-scope document
and an unsaved buffer are never persisted.

The restore ordering is the part that has to hold.
`crates/codegg-tui/src/commands/manifest_restore.rs::maybe_restore_editor`
opens only when the locator's `project_id` and `workspace_id` match the
**active** tab and that tab's `workspace_root` is bound; otherwise it retains
the locator and issues no request, and the tab-switch, session-activation and
project-picker seams retry it. The open itself is one `open_editor` naming
`DocumentScope::Workspace`, so the daemon's `DocumentOpen` remains the only
containment authority — the TUI resolves no root and joins no path.

The presentation is applied after the open settles, and it waits on `App`
rather than on `EditorState`: opening a document calls `activate_center_tab`,
which swaps the target tab's own `EditorState` in, so a position queued on
the outgoing state is parked with the tab it came from and the completion
finds nothing to apply. `App::pending_editor_presentation` is taken exactly
once by `apply_pending_editor_presentation` after `reset_for_open`, with the
byte clamped to a UTF-8 boundary and the line clamped to the last line. A
refused open clears the retained locator so the next save does not re-record
a file that did not open, and a delete suppresses the live locator before the
close.

**Focus and layout.** The layout split degrades to the full-width editor on a
narrow terminal rather than producing a degenerate pane. While the tree is
focused it claims a strict subset of keys — `j`/`k` to move, `Ctrl+d`/`Ctrl+u`
to page, `l`/`→` to **peek into** that directory, `h`/`←` to go **up** one
level, `Enter` to open a file or enter a directory, `r` to re-walk, `Esc` to
leave the tree — and every other key falls through unchanged, so a focused
tree never swallows composer or editor input. `Esc` returns focus to the
editor buffer without changing the route, preserving the non-modal composer
contract.

`Ctrl+d`/`Ctrl+u` carry `Char('d')`/`Char('u')` codes, so the tree's modifier
check runs before its character arms; the editor's own half-page motions are
untouched because the tree only claims keys while focused. A page is two
thirds of the pane, from the viewport the renderer measured and published as
`FileTreeState::viewport_rows` — the widget returns its `PaneLayout` rather
than writing into the state it borrows, so the number stays next to the
layout that produced it. An unmeasured pane (a key arriving before the first
frame) falls back to `FALLBACK_PAGE_ROWS` rather than making the verb inert.

**The pane has a root, and it says which one.** `root_history`'s last entry
is the directory being listed; the title leads with it and names the
workspace after it, because a pane scoped with `l` showing a workspace-root
title would misdescribe every row under it. Rows carry a per-type icon from
the one table in `crates/codegg-tui/src/file_icons.rs` — the folder glyph doubles as the
expansion state, so there is no second caret column in a 22-column pane — and
the selected row repaints rather than recolors, so the type colour that
distinguishes a `.rs` from a `.md` survives the cursor landing on it. Icons
are Nerd Font glyphs by default and `CODEGG_FILE_ICONS=plain` selects the
pre-Nerd caret markers for a terminal without a patched font; that is an
environment switch rather than a config key because it answers a
terminal-capability question, and a wrong-shaped key in a layered config
discards more than it selects.

**Async discipline.** The listing is a daemon round-trip on a scoped
`TuiTaskKind::FileTree` task. A completion carries the request id, the
tree generation, the root it was issued for, and the scope it was issued for;
a completion that is stale, cancelled, for another workspace, or answered for
a different subtree is discarded rather than rendered. Failures arrive as an
explicit `FileTreeFailed` completion and are fail-visible in the pane.
Switching projects resets selection, expansion, and the root, because a path
from the previous project is meaningless in the next. Advisory daemon
statuses stay visible: `busy` names the retry key, and bound hits carry their
truncation reason.

### Command mode and agent management (M006-F)

M006-F adds the `:` command line to the editor buffer and turns `/agents`
into a management panel. M004 **completes** that panel: it routes bare
`/agents` to it, deletes the selector that used to stand between the user
and the panel, and gives the panel the three scopes and the key map the
owner asked for.

#### `/agents` opens the management panel, and the selector is deleted

Bare `/agents` opens the **Agents side panel** — the management surface
where agents and subagents are added, edited, scoped, disabled, restored
and deleted. It does not open a box, and it never *selects* an agent:
opening it leaves `agent_state.current_agent` exactly as it was, and no
key inside it changes it. Switching stays `Ctrl+A` (`SwitchAgent`),
which is the one gesture for it.

This is a **routing change, not a second implementation**. The panel
already existed and already owned the rows and the verbs, so `/agents`
and `/panels` → Agents now open the same surface through the same one
key map. Two key maps for one management surface is the defect this line
exists to remove.

The **selector modal is deleted, not hidden** (D5).
`components/dialogs/agent.rs` is gone, and with it `TuiMsg::SelectAgent`,
its handler, its dispatch arm, the selector variant of `Dialog::Agent`,
and `FrontendAction::SelectAgent` (slug `select_agent`). That action
lost its only producer, and the repo forbids dead-code allowances, so
keeping it would assert a capability no surface can reach.
`scripts/check_frontend_action_set.py` is the guard that says whether the
declared set and the dispatchable set still agree — run it, do not
reason about it.

`Dialog::Agent` did double duty: `InfoType::Agents` — the text report
behind `/agents show`, `--all`, `diff`, `validate` and `reload` — mapped
onto the same variant. That half survives as `Dialog::AgentsInfo`,
carrying the `InfoDialog` widget, so the text forms keep working while
the selector half of the variant is gone.

`PanelPickerDialog` was **retired** with the original route. It had
exactly one caller, and its selection half hard-coded
`SidePanelId::Agents`, so it was a one-off shim for `/agents` rather than
a general placement tool; leaving it in place would have been dead code
that clippy’s `-D warnings` rejects and that no surface could reach. Its
list mechanics were never duplicated: the manager shares
`PanelListState` (`components/dialogs/panel_list.rs`) directly, which is
where the shared `move_cursor`/`scroll`/`matches`/`mode_badge` behavior
now lives alone.

The picker commits through the **same** `TuiMsg::SelectPanel` the manager
emits; there is no second route into panel selection.
`App::pending_panel_picker_subject` is what gives the selection its second
half: the manager selects a panel and stops, while this box exists to have
the chosen content *loaded* into the chosen panel afterwards. It is spent
on commit, so a picker the user abandoned cannot load its content into
the next panel they pick.

`AgentsPanel::handle_key` had **no `Enter` arm** — it fell through to the
catch-all and returned `Consumed` without emitting a message, so selecting
a row consumed the key and did nothing. `Enter` now means the same as `e`:
open that agent’s config. The verbs stayed provenance-checked in the
command layer, so adding a key does not widen what a built-in allows. It
consumes the `document.v1` surface the earlier editor milestones
established; the one *additive* protocol change is the create/delete pair
described below.

#### The `:` command line is modal, bounded, and one registry

`:` opens the command line from **Normal mode only** — in Insert a colon is
document text, and swallowing it would make a URL untypable.
`editor::EditorCommandName::ALL` is the single command registry: the parser,
the fuzzy palette, and the help line all read that list, so a command that
cannot be discovered also cannot be run by muscle memory alone.

| Behavior | Rule |
|---|---|
| Palette query | Matches the **command name only**, never the argument, so `:open <TAB>` completes the command while the path is still being typed. |
| Empty query | Offers the whole registry in declared order — that is the discovery path for a user who has never pressed `:`. |
| Stray argument | `:wq now` is **refused**, not silently run as `:wq`. Half of what was asked for is worse than refusing it. |
| Exiting | `Esc` closes without side effects; it is the only exit that can never run anything. |
| Modal capture | The line owns *every* key while open, including the mode-independent `Ctrl+S` chords. A leaked printable would insert into the document behind a line the user believes is capturing it. |
| Bound | `MAX_EDITOR_COMMAND_LINE` (64), checked at the keystroke. The field holds a command *name*, never document text, so it is exempt from the editor text-authority guard for the same reason `pending_command` is. |

`fuzzy_score` returns `0` for both an empty query and a total miss, so a score
of zero cannot separate them. `complete_editor_command` therefore keeps exact
prefix matches explicitly and requires a non-zero score for everything else —
without that, `:qz` would offer commands that do not contain the query.

#### `:wq` closes after the write, never before

`EditorState::close_after_save` defers the close to the save completion.
Closing eagerly would detach the controller and discard the very draft the
user asked to keep; not setting it would strand the editor open after a
successful write. The flag is cleared in `detach()` so a failed save cannot
leave a stale close armed for the *next* document.

A plain `:q` with an unflushed draft is refused with a message naming both
escapes (`:w` first, or `:q!` to discard) — `:q!` is only reachable because
that refusal exists.

#### The editor replaces the main buffer; the composer arms with `:`

While `Route::Editor` is active and the route is in **Normal** mode,
`composer_refuses_bare_text()` is true and `App::on_key` turns the first
character into `:` + that character. The gate sits on the single
`InputAction::Char` arm, so every path that could type a character is
covered by one rule rather than by the keymap alone.

It is scoped narrowly on purpose: a focused side panel is a *different*
destination with its own composer, and chat is a conversation, so both stay
freely typeable. The test is `input_mode == Normal` because the buffer holds
the keyboard exactly when it is `Insert` — the one axis, read once.

#### The directionals stay live in the buffer

With the buffer focused in **Normal mode**, `Shift+H/J/K/L` and the arrow
twins select or dock a panel. This routes through
`panels::handle_normal_only_action` — the *same* entry point `App::on_key`
uses for its five direction arms — so `Shift+L` means the same thing whether
the keyboard is in the composer or in the buffer. Two dispatchers for one
gesture family is exactly how a box and its panel drift.

#### `/agents` is a management panel, and it has exactly one key map

`crates/codegg-tui/src/panels/agents.rs` holds presentation only (cursor,
viewport, armed action); every action becomes `TuiMsg::AgentPanelAction`
and is resolved in `commands/agent_editor.rs`, which re-checks provenance
so a verb the panel could not offer is still refused if it arrives another
way.

| Key | Verb | Meaning |
|---|---|---|
| `a` | add | ask the scope first — global / project / worktree, default **project** — then open the editor on the full template |
| `e`, `Enter` | edit | open that agent’s config in the editor |
| `d` | delete or disable | two-press confirm; a custom agent’s file is deleted, a built-in is disabled by an override, a disabled built-in is re-enabled |
| `r` | restore | drop the override, leaving the built-in |
| `s` | scope | move the agent between global / project / worktree |
| `j`, `k`, `g`, `G` | navigate | move the cursor |

`t` (deactivate) **retired into** `d`. "Stop using this agent" and "remove
this agent" are the same question to a user, and one key that means one
of two things is worse than two keys that each mean one thing.
`AgentSelection` therefore reads `Edit`, `Delete`, `Restore`, `New` and
`Scope` — `ToggleDisabled` is gone.

`d` is the only verb here that removes work, so it is **armed**, not
immediate: `d` then `d` acts, and anything else cancels. What the second
press does depends on what the row is:

| Row | `d` (after the confirm) |
|---|---|
| custom agent — a file the user wrote | delete that file through the document controller |
| built-in with no override | write an override carrying `disable = true` at the **global** scope — a built-in is global by construction (ADR-0078 R3) |
| built-in that is disabled | remove the flag; **no confirmation** to re-enable |
| built-in with an override | delete the override and leave the built-in; the toast says **which** one it removed |

`r` is offered exactly when the stack holds more than the built-in, and it
removes the override. A built-in has **no file of its own** — it is
compiled into `generated.rs` — so deleting one would only remove its
override and leave the agent present, which is worse than offering no
delete at all. Restore is exact precisely because the default has no saved
copy to go stale: removing the override falls back to the compiled
definition.

#### Create and delete are additive, contained, and never overwrite

`DocumentOpen` requires the target to already exist
(`canonical_target.is_file()`), so "create this file" was not expressible.
`DocumentCreate` and `DocumentDelete` are the additive pair. Both live in
`src/lsp/mutation.rs` next to `checked_workspace_text_write` and borrow
**every** containment check it applies — validated relative path,
symlink-free components, canonical root prefix — because "delete this config"
is as dangerous as "create a file outside the workspace" if the path can
escape. Four additions of their own:

- **No overwrite.** An existing target is `AlreadyExists`; the file is not
  touched. Opening an existing file stays `DocumentOpen`'s job, so there is
  one way to reach an existing file and it never rewrites it.
- **Bounded parent creation.** Missing directories are materialized to
  `MAX_CREATE_DEPTH` (16) components, each canonicalized *after* creation so
  a directory that is a symlink is caught at the level it appears.
- **`create_new(true)`.** A file that appears between the existence check
  and the write is not destroyed by the race.
- **Refuse to delete what is open.** The daemon rejects an unlink for a
  live attachment; a client-side `remove_file` would leave a replica writing
  to a path that no longer exists.

Both carry `Capability::FileModify` in `authorization/policy.rs`. Grading
either as a read would let a read-only attachment create or destroy files.

#### Scope: three authorities, and the UI always says which

An agent config lives in one of three places, and they are not
interchangeable:

| Scope | `DocumentScope` | Location | Who sees the edit |
|---|---|---|---|
| worktree | `DocumentScope::Workspace` | `<checkout>/.codegg/agents/<name>.toml` | this checkout |
| project | `DocumentScope::ProjectAgent` | `<project primary checkout>/.codegg/agents/<name>.toml` | every checkout of this project |
| global | `DocumentScope::GlobalAgent` | `~/.config/codegg/agents/<name>.toml` | **every project on this machine** |

`DocumentOpen` is workspace-contained by design, and a global agent is
outside every workspace, so workspace containment can never reach it. The
answer is **not** to relax that containment. `DocumentScope` establishes
separately named authorities (`src/core/global_agent_authority.rs`,
`src/core/project_agent_authority.rs`) with their own roots and their own
write gates, and both are **stricter** than the workspace scope, never
wider:

| | Workspace | GlobalAgent | ProjectAgent |
|---|---|---|---|
| Allowed shape | any workspace-relative path under the root | exactly `<name>.toml`, one level, no separators | exactly `<name>.toml`, one level, no separators |
| Name rule | `validate_relative` (no `..`, no absolute) | `[A-Za-z0-9_-]{1,64}`, bounded | `[A-Za-z0-9_-]{1,64}`, bounded |
| Write gate | that workspace’s repository lock | a process-wide mutex for the agent directory | a per-project gate for the project agent root |
| LSP managed document | yes | **no** — it is not a workspace document | **no** — it is not a workspace document |
| External-disk refresh | yes | no | no |

**A create attaches, so a writer that does not edit must release.** The
daemon attaches whatever `DocumentCreate` makes — that is what gives the
editor's new-file flow its buffer without a second round trip. A surface
that writes a file it never opens (the agents panel writing a
`disable = true` override, or a scope move creating the target before
deleting the source) must release that attachment with
`TuiDocumentSession::close`, because the delete path refuses a live
attachment — under the global and project scopes with "this global agent
is open in the editor". Without the release the panel could write an
override it was then unable to remove, which is the cycle
`d` → `d` → `d` walks straight into. The live receipt found it: the
toast claimed the override was removed and the file was still there.

The narrow rule runs in `DocumentScope::validate_global_agent_filename`
and `DocumentScope::validate_project_agent_filename` *before* any
filesystem work, and then the shared checks still run: every
create/write/delete goes through `src/lsp/mutation.rs` exactly as a
workspace write does. An extra authority adds a root and a gate; it
never replaces a containment check with a cheaper one.

**These are separate match arms, not one arm with a conditional root.** The
authorities differ in containment, locking, *and* side effects; folding
them together is how a "just this once" LSP sync or repository lock ends
up applied to a path outside the workspace it was written for. The global
and project handlers live in their own `impl CoreDaemon` blocks in
`src/core/daemon_documents.rs`.

The **project root** is the catalog project’s *primary checkout* — the
project workspace that is not one of the project’s managed worktree
workspaces — and the daemon resolves it itself
(`crates/codegg-core/src/project_agent_root.rs`), so the frontend never
needs the path in order to write there. When the active checkout **is**
that primary checkout there is no separate project layer: the project
scope and the worktree scope are the same directory, and the panel says
so rather than offering two names for one place. When the project root
cannot be resolved in the current session the project scope is
**unavailable** — the scope question says so and offers the scopes that
do exist. The TUI never guesses a path: it does not substitute the
workspace root for the project root, does not read the process cwd, and
does not read a catalog database the daemon owns.

A **scope move** is create-then-delete, in that order, through the same
checked document path: the file is created at the target first, and the
source is deleted only once the target exists. A failure at create leaves
the source in place and reports the target error, because the opposite
order would destroy the agent on a failed write.

`DocumentScope` is part of the attachment key
(`DocumentKey::key_string`), because a global `build.toml`, a project
`build.toml` and a worktree `build.toml` are different documents under
different roots — collapsing them would let one be served from the
other’s root. It travels on the wire rather than being inferred
server-side, because it is also the discriminator the future admin
authorization check needs (§ *One daemon, many agents* below).

#### The blast radius is always on screen

`build.toml` reads the same at either scope, but `:wq` means "this project"
in one case and "every project" in the other. The scope is therefore shown, not
remembered:

- the editor status row carries a `[project]` / `[global]` badge, warning-
  coloured when global (`crates/codegg-tui/src/components/editor.rs`);
- the `/agents` row badge is `default` / `project` / `worktree` / `global`,
  with global in the warning colour, and the authority axes are visible
  beside it — `subagent` and `disabled` — so a disabled default is both
  visible and actionable (`crates/codegg-tui/src/panels/agents.rs`);
- the new-agent template states its scope in a header comment, so the
  distinction is still there after the buffer is closed.

`is_agent_config_path(path, scope)` is **scope-qualified**. Matching on the
path alone would treat a workspace file that happens to be called
`build.toml` as a global agent and refresh the wrong registry after a save.

#### Choosing a scope when creating

`a` asks the **scope** first — global / project / worktree — and defaults
to **project**. The question marks the scope the row already lives at, and
it refuses to proceed when the chosen scope is unavailable in this session
— the project scope is unavailable when the session cannot resolve the
catalog project’s primary checkout — saying why rather than offering a
scope that would fail later.

The text forms keep working beside it: `:new <name>` creates a project
agent (the historical behaviour) and `:new global <name>` creates a global
one. `split_scope_word` consumes a leading `global`/`project` only when a
name follows it, so `:new global` is still an agent *named* `global` — no
agent name is unreachable.

When the name already exists, `:new` opens the file that actually defines the
agent rather than creating a second, shadowed definition: `:new global build`
with a project `build` opens the project file, because that is the definition
in effect. When a default carries overrides at more than one scope the row
presents the one in effect, for the same reason.

#### One daemon, many agents (future)

Today one daemon serves one OS user, so "who owns this file" and "who is
asking" are the same question; an explicit authorization tier would be
theatre, and adding one now would be untestable. The forward contract is
recorded rather than assumed:

- the global root is **shared** state — one agent's edit changes every
  project and the user — so the requirement is per-**request**, not
  per-document;
- an admin capability must gate `DocumentOpen`, `DocumentCreate`,
  `DocumentDelete`, and the save/reload path;
- the audit trail must distinguish a global mutation from a workspace one so
  an operator can attribute it;
- every call resolves through `global_agent_authority::ensure_root` /
  `existing_root`, which is the single seam where the check belongs.

`DocumentScope` already travels on the request and the snapshot, so adding
the gate later is additive rather than a rewrite of the containment rules.

#### Saving refreshes the panel

A successful save of a file matching `is_agent_config_path(path, scope)`
triggers the same daemon `AssetRefresh` `/reload` already uses, so `:wq`
makes the new agent appear without a second command, at either scope. A delete does the same. `set_rows`
preserves the cursor **by name**, which is what makes a save-then-refresh
feel stable: the list behind the cursor changes, the row under it does not.

### Agent change review (M006-E)

`/review <preview-id>` opens a modal review of a pending LSP change candidate
and waits. It applies nothing on open. The user accepts with `a` or rejects with
`Esc`. `crates/codegg-tui/src/unified_diff.rs` parses the candidate's patches,
`crates/codegg-tui/src/app/state/change_review.rs` holds the state machine,
`crates/codegg-tui/src/components/change_review.rs` renders, and
`crates/codegg-tui/src/commands/change_review.rs` owns the commands.

**Scope: saved documents only.** This milestone reviews changes destined for
*saved* files. The dirty-buffer question — whether an apply may merge into a
buffer with unsaved edits — is deferred to a future ADR, and
`src/lsp/mutation.rs` is deliberately unchanged. The existing rejection
(`"{path} has unsaved editor changes; save and regenerate the preview"`) is
correct as written; the review surface *surfaces* it rather than relaxing it.
A user who hits it is told to save and regenerate, which is the right answer.

**There is one apply path, and it is structural.**
`change_review::build_apply_request` is the only function that turns a preview
id into a `CoreRequest::LspPreviewApply`. Both `/lsp-preview-apply` and the
review's accept call it, so the legacy command was refactored to route through
it rather than keeping a private copy. "One apply semantics" therefore cannot
drift into two — there is no second constructor to drift. The review adds a
*step*, never a *meaning*.

The testable consequence is that **what the user reviews is what gets applied**:
`the_reviewed_change_and_the_applied_request_are_the_same_change` stages a real
candidate in a real `LspTool` registry, resolves the real request, and asserts
the review's hunks are a parse of that request's own patch text, under the same
digest, revision, and base hash. If a future change re-derived the displayed
diff from disk, or opened the review from a different source than the apply,
the user would be approving something other than what lands — and this fails.

**The daemon keeps the authority.** The frontend decides only preconditions —
no session, no workspace, no client, no such candidate. Whether an apply is
*legal* is the daemon's judgement, and its message is recorded **verbatim** in
the review rather than paraphrased or replaced. The review stays open on a
refusal so the message remains readable next to the diff it refused. The
trajectory test quotes the daemon's exact dirty-buffer string, so a change to
that rejection is a visible diff in the test rather than a silent divergence.

**Stale and spent candidates fail closed.** A candidate whose base no longer
matches is refused *before* a review is built — showing a diff that no longer
corresponds to the candidate would invite approving the wrong thing. An
already-applied candidate is refused by the same builder the legacy path uses,
so a spent id cannot be applied twice from either path.

**Bounded parsing.** `unified_diff` caps patches (64), patch bytes (512 KiB),
hunks per patch (256), and lines per hunk (2000), and records which bound
stopped it so the view can say the diff is partial rather than presenting it as
complete. Byte cuts land on UTF-8 character boundaries. An empty change
(`"(no changes)"`) is treated as known-empty, not malformed — a real no-op must
not read as a parse failure.

**Rendering reuses `DiffViewer`.** The view constructs the existing widget and
replaces its public `hunks` rather than forking diff rendering, so review and
the ordinary diff panel cannot disagree about how a change looks.

**The one modal surface in M006.** While open, the review takes over the
viewport, because accept-versus-reject is a decision that should not be made
while typing. It claims a strict subset of keys (`a`, `Esc`, `j`/`k`); every
other key falls through unchanged, so it never swallows composer input. An
async completion carries the request id and review generation, and a
completion for a review already rejected or superseded is discarded rather than
applied.

### InputMode (`crates/codegg-tui/src/input.rs`)

```rust
pub enum InputMode {
    Insert,
    Normal,
}
```

`InputMode` stays a text-editing/Vim concern. The M003 prompt
submission mode is the separate `ComposerMode::Session | Task`
(`crates/codegg-tui/src/app/state/work_orders.rs`). C001 owns bare Tab at root
prompt focus for `Session <-> Task` in both keymaps; `SwitchAgent`
migrates to `Ctrl+A` (configurable/discoverable, with `Ctrl+G` as a
backward-compatible composer alias) and Shift+Tab stays
permission-mode cycling. Modal-local Tab focus consumes Tab before
root routing.

### InputAction

61 variants (`crates/codegg-tui/src/input.rs:137`): `Send`, `Newline`, `Cancel`,
`NavigateUp`, `NavigateDown`, `SwitchAgent`, `SelectModel`, `ClearSession`,
`NewSession`, `ToggleAgentRun`, `ToggleSidebar`, `FocusSidebar`,
`OpenPanelManager`, `DirectionLeft`, `DirectionRight`, `DirectionUp`,
`DirectionDown`, `ToggleTasksList`, `ToggleSection`,
`CloseSession`, `Help`, `FocusPrompt`, `StashPrompt`, `RestorePrompt`,
`CopyMessage`, `CycleModelForward`, `CycleModelBackward`, `ToggleReasoning`,
`Quit`, `ForceQuit`, `ExternalEditor`, `Char`, `Backspace`, `Delete`,
`Left`, `Right`,
`Home`, `End`, `PageUp`, `PageDown`, `Search`, `SearchNext`, `SearchPrev`,
`ClearSearch`, `Command`, `ToggleTts`, `StopTts`, `ToggleFullscreen`,
`TogglePermissionMode`, `OpenDiff`, `GoToTop`, `GoToBottom`,
`OpenProjectPicker`, `NextProjectTab`, `PreviousProjectTab`,
`CloseProjectTab`, `NextSubagentTab`, `PreviousSubagentTab`,
`CloseSubagentTab`, `ToggleComposerMode`, `OpenWorkspaceDashboard`.

The four `Direction*` variants are the resolved direction of a chord whose
final key decides the axis, so the handler that consumes them never has to
re-derive the axis from the key that was pressed. The three `*SubagentTab`
variants drive the center tab set over the main buffer (Shift+N/P/X);
`CloseProjectTab` is the workspace-project equivalent and is a different
verb.

### New session (`Ctrl+N`, `/new`)

`NewSession` and `/new` (alias `/clear`) both route through
`App::new_session` (`crates/codegg-tui/src/app/mod.rs`), which clears the composer view and
then calls `sessions::start_new_session`. That spawns a registered
`TuiTaskKind::Command` task issuing `CoreRequest::SessionCreate`, guarded by
`dialog_state.new_session_request` and completed by
`TuiCommand::NewSessionCreated` → `apply_new_session_created`, which attaches
the new session via `set_session` and ignores stale request ids.

The session is created eagerly rather than left implicit. Clearing
`session_state.session` without creating a replacement left the TUI with no
session at all: `/models`, `/sessions` and the session tree had nothing to bind
to, and `Ctrl+N` looked like a dead key because pressing it again was a no-op on
already-empty state. Creating the session is what makes those surfaces work
before the first prompt.

With no core client available (daemon unreachable) the action reports an error
toast instead of silently doing nothing; a failed creation never fabricates a
session. Covered by `apply_new_session_created_*` in `crates/codegg-tui/src/mod.rs`.

### The launch directory starts its own session (`ensure_launch_session`)

`App::ensure_launch_session` (`crates/codegg-tui/src/app/project_session.rs`) runs once from
`main.rs`, after the launch-directory bootstrap and the initial-session load,
and is a no-op whenever a session is already bound. It exists because the
inproc (`--standalone`) startup branch only acted for an explicit
`--fork`/`--session`/`--continue`, so a plain `--standalone` launch reached the
event loop with **no session at all**.

That is the same defect `NewSession` above was written for, reached by a
different door: every session-scoped surface — chat, files, agents, models —
resolves its binding through the active session, so a launch that leaves
`session_state.session` as `None` looks like a broken install rather than a
missing keystroke, and the user's first action is `Ctrl+N`.

It reuses `sessions::start_new_session`, so the request carries the **typed**
`(project_id, workspace_id)` pair the daemon can resolve — not the bare
directory locator the initial-session path uses. It is deliberately not
`App::new_session`: that clears the transcript, resets the route, and can open
a template picker, none of which belong in a launch with nothing to clear.
Gated on `!cli.no_session`.

### An action that needs a session binds one (`session_seam`)

No surface refuses an action because a session is absent (ADR-0085). A session is an identity the
daemon mints, not a permission it grants, so a control that says "no active session" is reporting the
absence of a name as though it were the absence of a right.

`commands::session_seam::with_session(app, action)` returns `true` and runs the action immediately
when a non-empty session is bound, and otherwise `true` after queueing it. The queue is bounded at
`MAX_DEFERRED_ACTIONS` (8) and drained in order once the create lands, so the second of two
immediate presses does not mint a second session. `DeferredAction` names what was asked for
(`OpenConnectionSelection`, `OpenGoalPanel`, `OpenControlPanel`, and the control and task verbs);
a variant is a verb, never a place.

Three properties are load-bearing:

- **The refusal vocabulary names causes, not sessions or tabs.** `SessionCreateRefusal` covers
  `CoreClientUnavailable`, `CommandChannelUnavailable`, and
  `ProjectContextUnavailable(reason)`. The seam resolves through the materializing composer
  target (see "A project tab is not a permission" below); a missing project tab is never a
  refusal. A user reading one learns what is actually missing.
- **The scope is captured at arm time and re-validated at completion.** A tab switch during the
  round trip refuses the queued actions instead of applying them to the project the user moved to.
- **`false` means the action did not happen, and always comes with a rendered reason.** The seam
  never returns `false` silently; a full queue and a failed create both report, because a dropped
  control that looks identical to a working one is the defect this module exists to remove.

What the seam deliberately does not do: it does not make an effect session-independent, and it does
not weaken a daemon-side `NeedsSession` answer. The frontend supplies an identity; the daemon still
judges whether the request is well formed. Proved by `commands::session_seam::tests`, including
`two_immediate_actions_share_one_session_create` and `daemon_failure_is_reported_and_clears_the_queue`.

### Sessionless refusals name data, a permission, or a transport (S006)

Every production refusal literal is recorded in `docs/refusal-disposition.toml` through
`scripts/check_no_session_named_refusals.py --write --decisions FILE`; `--report` lists one line
per recorded disposition, and the guard fails on an unrecorded site and on a stale entry. The
recorded dispositions are data-state, binds-on-demand, authorization, transport, removed and
TabCapacity; a retired session-named literal stays as a tombstone whose rule says where the
condition is now stated. No refusal names a session or conversation, and the frontend never
tells the user to go choose an existing one.

- **`/reload` is project-scoped.** `commands::agents::refresh_assets_for_session` resolves the
  active project/workspace and sends the same `AssetRefresh` scope as `project_init`; the
  editor-save trigger sends `session_id: None`, and the command route carries no session when
  none is bound. Only a missing project/workspace binding refuses.
- **Session verbs open the chooser.** With no bound session, `/share`, `/unshare` and `/export`
  (`commands::sessions::dispatch_share`/`dispatch_unshare`/`dispatch_export`) open
  `Dialog::Session` instead of printing guidance.
- **Shell promotion binds through the seam.** `handle_shell_include` and the automatic `!!`
  promotion use `DeferredAction::PromoteShellOutput` when no session is bound; after the seam
  creates the session the promotion resumes only for a sessionless run in the same workspace.
  `submit_shell_ask_standalone` names the missing daemon or remote connection, and observer
  refusals name observer mode.
- **`/test history` and `/rerun` are workspace-scoped.** `commands::test` parses `/test history`
  and `commands::run_rerun::start_test_run_history` captures the active composer or TaskView
  route, validates the returned `RunList` workspace identity, keeps `kind == "test"` summaries,
  and mounts `Dialog::TestRunHistory`. Selecting a run sends its validated workspace with the
  rerun message. `start_run_rerun` reuses only a bound session with that workspace id; otherwise
  it reserves `run_rerun_in_flight` and creates a `SessionOrigin::Action` locator through
  `SessionCreate` before sending `RunRerun { session_id: Some(locator) }`. The marker is held
  across create and rerun, coalesces duplicate same-parent requests, and is cleared only on a
  definite outcome. A denial after create reports the retained locator; an ambiguous create or
  rerun reports that an action session may remain and blocks automatic replay. No source-session
  id is shown or returned.
- **The Goal panel states absence.** `commands::goals::start_goal_show(..., panel: true)`
  carries the panel origin to `GoalOperationFinished`; a completed inactive read sets
  `PlaceholderState::Empty("the current project has no goal")` so the hosted panel body renders
  "Nothing to show." with that scope instead of remaining `Loading`. A live read stays loading
  until its response, and a failed panel read sets `Failed`.


### Stopping, retrying, and carrying on (`/stop`, `/retry`, `/start`, `x`)

`CoreRequest::TurnCancel` is addressed by `(session_id, turn_id)` and the
daemon **rejects** a mismatch (`turn_id_mismatch`) rather than ignoring it, so
stopping a turn is impossible without the id. Both wires that carry one —
`CoreEvent::TurnStarted` and the submit receipt — used to be discarded, which
is why nothing in the TUI could interrupt a running agent. `TurnStarted` now
binds `SessionState::active_turn_id`; every terminal turn event clears it.

A cancelled turn arrives as an ordinary `TurnCompleted` with an unrecognised
`stop_reason`, so `SessionStatus` alone cannot distinguish "I stopped this"
from "the agent finished". `SessionState::stopped_turn` carries that, and it
**survives** `TurnCompleted` deliberately: the stopped badge and `/start` are
still what the user should see until they resume or send a new prompt. A new
`TurnStarted` clears it.

`/stop` marks `stopped_turn` optimistically and only undoes it when the
request genuinely fails — the daemon's cancel is cooperative, so waiting for
`TurnCompleted` would leave a visible lag between the keypress and the badge,
and a user who presses twice needs the second press to be a no-op.
`no_active_turn` and `turn_id_mismatch` are absorbed as "it had already
finished" rather than reported as errors; punishing that common race would be
worse than the silence.

There is no protocol-level resume-a-stopped-turn, so `/start` **re-submits**
(`turn_control::start`): the cancelled turn's work is gone and the transcript
carries the context. A `/start` that claimed to revive the dead turn would
silently run something the user did not ask for.

The spelling is `/start`, not `/resume`, because `/sessions` has owned the
`resume` alias for switching sessions all along and the registry rejects a
name/alias collision rather than letting one silently shadow the other.

`/retry` is a daemon-effect command (catalog version 25) addressed by the
failed turn's durable id. `CoreRequest::SessionRetry { session_id, expected_turn_id }` is admitted
through ordinary turn admission and its
request id is the idempotency key. The daemon reads the latest failed
`turn_admission_receipt`, recomposes the prompt from `retry_payload_json`,
and admits one new turn. The model comes from the session's current durable
selection; when the session has never recorded a durable selection, the
failed turn's recorded `model` is the fallback (`TurnSubmit` stores the model
the frontend named on the admission receipt). A durable selection — including
`LegacyUnresolved`, which refuses `model_unresolved` — is never bypassed by
the fallback. A stale expected turn id (`retry_turn_changed`), an active turn
(`turn_already_active`), no failed turn (`no_failed_turn`), a receipt
without a retry payload (`retry_payload_unavailable`), or a session with
neither durable selection nor recorded model (`model_unselected`) is a typed
refusal, not a second turn. A repeated request id for the same retry converges
on the admitted receipt rather than creating another turn.

`TurnFailed` and an error `TurnCompleted` latch `SessionState::stopped_turn`
and `SessionState::failed_turn_id`; `TurnStarted`, a successful completion, a
draft session start, and a session switch clear them. The TUI refuses `/retry`
locally while the session is `Working` and sends `expected_turn_id` only from
`failed_turn_id`; a successful result adopts the active turn and clears the
failed/stopped state, while a refusal preserves the failed turn and reports
why. The composer hint advertises `/retry` only while a failed turn id is
present.

`/retry` never restarts subagents. Every terminal child outcome is persisted as
a durable notice and injected at the next turn boundary, including after a
parent provider failure, `/retry`, or a follow-up turn; the retried turn sees
the failed-child notice and must call the task tool explicitly to continue a
child.

`x` (`InputAction::ToggleAgentRun`) covers both directions in one key because
the state already says which applies. Stopping is the destructive direction, so
it is gated behind a second press of the same key inside `STOP_ARM_WINDOW`
(3s); an accidental `x` while reaching for a chord must not kill a turn. The
arm is expired by the render pump, not only on the next keypress, so a
confirmation nobody acts on clears itself. Bare-char binding, so Insert mode
types the letter — asserted by
`a_single_x_in_insert_mode_is_typed_rather_than_stopping_the_agent`.

## Directory Structure

```
tui/
├── app/
│   ├── mod.rs              # App composition root, construction, facade, shutdown
│   ├── types.rs            # Dialog, TuiMsg, and stable app-facing values
│   ├── commands.rs         # TuiCommand effect requests/completions
│   ├── render.rs           # Cached render composition and view preparation
│   ├── input.rs            # Synchronous TuiMsg intent routing
│   ├── project_session.rs  # Active project/session and projection lifecycle
│   ├── prompt_turn.rs      # Prompt submit and route-safe turn start
│   ├── modal.rs            # FocusManager-backed modal lifecycle
│   ├── plugin_ui.rs        # Validated plugin UI effect application
│   ├── turn_submit.rs      # Prompt submit admission and turn start
│   └── state/              # 33 state domain modules + mod.rs
│       ├── agent.rs        # AgentState (models, agents, snapshot)
│       ├── async_request.rs # AsyncUiRequestState
│       ├── change_review.rs # M006-E review state machine
│       ├── chat.rs         # Project-scoped chat projection
│       ├── diagnostics.rs  # TuiDiagnostics
│       ├── dialog.rs       # DialogState (all dialog instances)
│       ├── editor.rs       # M006-A editor presentation state
│       ├── execution_context.rs # Explicit project execution context
│       ├── file_tree.rs    # M006-D file tree view state
│       ├── manifest.rs     # Manifest handling
│       ├── messages.rs     # MessagesState (messages, toasts, spinner)
│       ├── observe.rs      # Read-only session observation
│       ├── panel_hotkeys.rs # Side-panel Ctrl+digit hotkey bindings
│       ├── persistence.rs  # State persistence
│       ├── plugin_ui.rs    # PluginUiState
│       ├── presence.rs     # Collaborator presence projection
│       ├── project_picker.rs # Project picker (Milestone 2)
│       ├── project_tabs.rs # Multi-project tabs (Milestone 1)
│       ├── projection_client.rs # Projection client state
│       ├── prompt.rs       # PromptState (prompt, completions)
│       ├── restore.rs      # State restore
│       ├── routing.rs      # Route routing helpers
│       ├── session.rs      # SessionState (session, history, git info)
│       ├── session_work.rs  # Session work-surface state
│       ├── snapshot.rs     # Remote snapshot building
│       ├── subagent_addressee.rs # C007: who the composer is addressed to
│       ├── center_tabs.rs # Center tab set over the main buffer (Shift+N/P/X)
│       ├── subagents.rs    # SubagentRow projection rows + strip/buffer view state
│       ├── tasks.rs        # Ctrl+T tasks overlay rows (todos, subagents, jobs)
│       ├── ui.rs           # UiState (theme, layout, routes, keybindings)
│       ├── view_switch.rs  # Active-view switch coordinator
│       ├── work_orders.rs  # Task/work-order state, ComposerMode
│       └── workspace_dashboard.rs # M005 Workspace primary-view cache
├── commands/               # 41 command handler submodules + mod.rs
│   ├── mod.rs              # Re-exports
│   ├── agents.rs           # Asset refresh, agent operations
│   ├── change_review.rs    # M006-E review commands
│   ├── chat.rs             # Project chat commands
│   ├── control.rs          # Shared-session control (M004)
│   ├── diagnostics.rs      # Doctor, diagnostics, tool contracts
│   ├── editor.rs           # M006-A document open/save/reload
│   ├── file_tree.rs        # M006-D tree walk
│   ├── git_sidebar.rs      # Git sidebar refresh
│   ├── goals.rs            # Goal lifecycle, session state refresh
│   ├── import.rs           # Import preview, confirm
│   ├── interactive_terminal.rs # Interactive terminal attach/resume
│   ├── manifest_restore.rs # Manifest restore operations
│   ├── memory.rs           # Memory summary, search, remember, forget
│   ├── observe.rs          # Read-only session observation
│   ├── plugin_management.rs # Plugin management operations
│   ├── plugins.rs          # Plugin command run, UI effect
│   ├── policy.rs           # Approval mode / sandbox profile
│   ├── presence.rs         # Collaborator presence commands
│   ├── project_catalog.rs  # Project catalog refresh
│   ├── project_picker.rs   # Project picker navigation
│   ├── prompt.rs           # Prompt/session continuation commands
│   ├── provider_connections.rs # Provider connection lifecycle
│   ├── queue.rs           # /queue box: open, refresh, delete (M004); add/edit/reorder
│   │                      # (M005); send-now (M006)
│   ├── research.rs         # Research list runs, load run, load section
│   ├── run_rerun.rs        # Historical run reruns
│   ├── security.rs         # Security review dispatch
│   ├── session_selection.rs # Session selection refresh/load
│   ├── sessions.rs         # Session CRUD, archive, fork, bulk ops, rename, share
│   ├── shell.rs            # Shell list, include, rerun, kill, show, ask
│   ├── tasks.rs            # Task/worktree/template/notification/file-diff
│   ├── team.rs             # Team administration (M003)
│   ├── test.rs             # Test run lifecycle
│   ├── work_orders.rs      # WorkOrder/TaskSheet/TaskView operations
│   └── workspace_dashboard.rs # M005 Workspace primary-view fetches
├── runtime/
│   ├── mod.rs              # Re-exports
│   ├── event_loop.rs       # Main event loop (select loop, render, terminal)
│   ├── command_dispatch.rs # Main TuiCommand dispatch match
│   ├── app_events.rs       # Bus event handling (AppEvent subscription)
│   └── render_recovery.rs  # Render panic recovery (progressive fallback)
├── components/
│   ├── component.rs        # Component trait, DialogType enum
│   ├── component/
│   │   ├── focus.rs        # FocusManager for modal focus stack
│   │   └── context.rs      # AppContext for overlay dialogs
│   ├── dialogs/            # 41 modal dialogs + mod.rs (all implement Component)
│   │   ├── agent.rs        # AgentDialog
│   │   ├── command.rs      # CommandPalette (query/selection model only —
│   │   │                     # it no longer renders; see "One popup" below)
│   │   ├── confirm.rs      # ConfirmDialog
│   │   ├── connect.rs      # ConnectDialog (provider-neutral /connect:
│   │   │                     # setup-catalog selection + typed per-provider
│   │   │                     # credential forms; Eggpool is one proxy preset)
│   │   ├── connection_selection.rs # ConnectionSelectionDialog
│   │   ├── device_secret.rs # DeviceSecretDialog (LocalOwner credential render-once)
│   │   ├── diff.rs         # DiffDialog
│   │   ├── goto.rs         # GotoDialog
│   │   ├── help.rs         # HelpDialog (searchable keybinding list)
│   │   ├── import.rs       # ImportDialog
│   │   ├── info.rs         # InfoDialog (Context/Cost/Usage/Stats/etc.)
│   │   ├── keybind.rs      # KeybindDialog
│   │   ├── mcp.rs          # McpDialog
│   │   ├── model.rs        # ModelDialog
│   │   ├── permission.rs   # PermissionDialog
│   │   ├── plan.rs         # PlanDialog
│   │   ├── plugin.rs       # PluginDialog (generic plugin UI)
│   │   ├── project_picker.rs # ProjectPickerDialog
│   │   ├── question.rs     # QuestionDialog
│   │   ├── queue.rs        # QueueDialog (M004 list/delete; M005 add/edit/reorder;
│   │   │                  # M006 send-now)
│   │   ├── research.rs     # ResearchBrowserDialog
│   │   ├── review.rs       # ReviewDialog
│   │   ├── run_detail.rs   # RunDetailDialog
│   │   ├── security_review.rs # SecurityReviewDialog
│   │   ├── session.rs      # SessionDialog (sessions + Subagents/Jobs sections)
│   │   ├── share.rs        # ShareDialog
│   │   ├── source_preview.rs # SourcePreviewDialog
│   │   ├── task_schedule.rs # TaskScheduleDialog (WorkOrder sheet)
│   │   ├── task_view.rs    # TaskViewDialog
│   │   ├── template.rs     # TemplateDialog
│   │   ├── theme.rs        # ThemePickerDialog
│   │   ├── tree.rs         # TreeDialog
│   │   ├── trigger_secret.rs # TriggerSecretDialog (render-once secret)
│   │   ├── ui_node.rs      # UiNodeDialog (generic, reuses Plugin slot)
│   │   └── workspace_dashboard.rs # WorkspaceDashboardDialog (compat shim)
│   ├── change_review.rs    # M006-E review component
│   ├── completion_overlay.rs # Slash/file/agent completion popups
│   ├── diff.rs             # DiffViewer
│   ├── editor.rs           # M006-A buffer widget
│   ├── file_tree.rs        # M006-D file tree widget
│   ├── image.rs            # ImageViewer (image rendering via ANSI)
│   ├── messages.rs         # MessagesWidget (message display, streaming)
│   ├── messages/           # MessagesWidget submodules
│   │   └── layout.rs       # Row index: drawn rows → scroll offsets
│   ├── notification.rs     # NotificationManager
│   ├── plugin_renderer.rs  # Compat alias for UiNodeRenderer
│   ├── ui_node_renderer.rs # UiNodeRenderer (UiNode → ratatui/line)
│   ├── prompt.rs           # PromptWidget
│   ├── scroll.rs           # CenteredScroll, ListCursor (index + follow)
│   ├── sidebar.rs          # SidebarWidget
│   ├── spinner.rs          # SpinnerWidget
│   ├── status_bar.rs       # StatusBarWidget
│   ├── toast.rs            # ToastManager
│   └── tool_output.rs      # ToolOutput
├── input.rs                # Key event handling, keybindings, InputMode
├── layout.rs               # Layout calculations, TuiLayout
├── panels/                 # Swappable side-panel host (Shift+S manager)
│   ├── mod.rs              # SidePanelId registry, SidePanel trait, SidePanelHost
│   ├── agents.rs           # Agent-tree panel
│   ├── hosted.rs           # Hosted (plugin-provided) panel slot
│   ├── chat.rs             # Interactive project-chat panel
│   ├── terminal.rs         # Live PTY panel (NOR/INS, starts a shell on `i`)
│   ├── help.rs             # Keybinding-reference panel (hosts HelpDialog)
│   └── session.rs          # Session panel (delegates to SidebarWidget)
├── route.rs                # Route/RouteManager (Home, Session, Workspace, Editor)
├── selection.rs            # Terminal text selection over the rendered frame buffer
├── helix_selection.rs      # Helix selection state machine (coordinate-agnostic)
├── panel_resize.rs         # Outward-only panel resize rules + key→border geometry
├── theme.rs                # TUI-local Theme (ratatui projection)
├── terminal.rs             # TerminalGuard lifecycle, AppTerminal
├── chat_browser.rs         # One chat browser, two surfaces (main buffer + chat panel)
├── composer_claims.rs      # Composer claim/state helpers
├── composer_text.rs        # Composer text editing helpers
├── editor.rs               # M006-A editor presentation record/state
├── editor_completion.rs    # Editor completion popup model
├── editor_effect.rs        # M010 editor-level pending effect + clipboard verb
├── editor_highlight.rs     # Editor semantic highlight projection
├── editor_keymap.rs        # The Helix-style editor keymap and its menus
├── editor_lsp.rs           # Editor LSP presentation (M006-C)
├── editor_match.rs         # Editor match/search state
├── editor_palette.rs       # The editor's command palette and its key rows
├── document_session.rs     # TuiDocumentSession (DocumentController seam)
├── file_diff.rs            # Async diff stats for sidebar
├── file_icons.rs           # File-kind icon mapping
├── file_tree.rs            # M006-D directory walk + node model
├── file_tree_coordinator.rs # File-tree refresh/lazy-load coordinator
├── interactive_terminal.rs # Interactive terminal projection
├── unified_diff.rs         # Bounded patch/hunk parser
├── task_lifecycle.rs       # TuiTaskRegistry for background task tracking
├── text_geometry.rs        # Shared text measurement helpers
├── wrap.rs                 # Text wrapping primitives
├── async_cmd.rs            # spawn_tui_task, spawn_registered_tui_task
├── command.rs              # Slash command registry (168 built-in)
├── ui_builders/            # Pure UiNode builder functions
│   ├── mod.rs
│   ├── stats.rs            # stats_node for /tui-stats
│   ├── plugins.rs          # Plugin management builders
│   └── shell.rs            # shell_detail_node for /shell show
└── mod.rs                  # TUI entry point, module declarations, re-exports
```

### App ownership and message direction

`App` remains the sole TUI composition root. The `app/` modules are
responsibility-oriented implementation families, not alternate coordinators or
state stores:

| Responsibility | Owner | Boundary |
|---|---|---|
| Composition, construction, facade, shutdown | `app/mod.rs` | owns the `App` aggregate |
| Render composition/view preparation | `app/render.rs` | cached state only; no I/O or async work |
| Component/user intent | `app/types.rs`, `app/input.rs` | `TuiMsg` is synchronous UI intent |
| Effect requests/completions | `app/commands.rs` | `TuiCommand` crosses the runtime channel |
| Project/session/projection lifecycle | `app/project_session.rs` | active-tab and reconnect guards |
| Prompt/turn start | `app/prompt_turn.rs` | immutable route capture before continuation |
| Modal lifecycle | `app/modal.rs` | M007 `FocusManager` is the live owner |
| Plugin UI effects | `app/plugin_ui.rs` | bounds/ownership validation and lowering |
| Runtime routing | `runtime/command_dispatch.rs` | one top-level dispatcher |

`TuiMsg` describes an intent already on the synchronous UI side; it may mutate
cached UI state or enqueue an explicit `TuiCommand`. `TuiCommand` carries an
effect request to the runtime or a typed asynchronous completion back to the
`App` state owner. Completions do not enter through `process_msg`, and render
code never starts asynchronous work.

### UiNode Builders (`ui_builders/`)

Pure functions converting domain data into `UiNode` trees. Free of `App`
and ratatui dependencies for testability.

| Module | Responsibility |
|--------|----------------|
| `stats.rs` | `stats_node(diagnostics, task_summary, shell_handles_count) -> UiNode` |
| `plugins.rs` | Re-exports plugin management builders from `crate::plugin::management_ui` |
| `shell.rs` | `shell_detail_node(entry) -> UiNode` for `/shell show` |

### Shared `UiNode` Surface

The portable `UiNode` schema (`codegg_protocol::ui`) is used for both
plugin UI and selected first-party surfaces:

```
Domain data -> UiNode builder -> UiNodeRenderer -> ratatui / line output
```

- **Builders** live in `crates/codegg-tui/src/ui_builders/`.
- **Renderer** (`UiNodeRenderer` in `crates/codegg-tui/src/components/ui_node_renderer.rs`)
  is the single lowering adapter.
- **Generic dialog** (`UiNodeDialog` in `crates/codegg-tui/src/components/dialogs/ui_node.rs`)
  accepts `UiNode`, supports scroll/page/jump, reuses `DialogType::Plugin`
  slot in FocusManager.

Use `UiNode` for: read-only informational surfaces (tables, key-value
lists, text/code dumps, scrollable summaries, plugin dialogs).

Do NOT use `UiNode` for: interactive components needing focus management
(permission, question, command palette, diff, tree, shell interactive).

## Configuration Surface

No direct TUI config keys in the CodeGG config file (`codegg.jsonc`,
`codegg.json`, or `config.json`; the annotated example is
`codegg.example.jsonc`). TUI state is driven by:
- Theme selection via `[theme]` config
- Keybindings via `[keybindings]` config
- Vim mode via config
- Agent/model selection stored in session

`ActionKey::all()` and `ActionDescriptor` in `crates/codegg-tui/src/input.rs` are the single
exhaustive catalog for configurable actions. The keybinding dialog and
keyboard help consume that catalog; prompt characters remain an explicit
non-configurable exception. Exported bindings use the same snake_case names
accepted by config import, and collision checks reject overwriting another
action.

## Invariants & Gotchas

- **`bool::then_some` is eager; `bool::then` is not.** This killed the TUI on
  the first message of a new session. The render throttle read `elapsed` twice
  per loop iteration — once for `should_render`, once to compute how long
  remained — and the work in between (starting a turn, dispatching a submit)
  makes the second read larger. Written as
  `(elapsed < render_interval).then_some(render_interval - elapsed)`, the
  subtraction ran *before* its own guard, and `Duration`'s `Sub` panics on
  underflow rather than wrapping: `overflow when subtracting durations`. It is
  `render_delay_after` in `runtime/event_loop.rs` now, lazy *and*
  `saturating_sub`. Two rules follow: never put arithmetic in `then_some`, and
  remember that the render's `catch_unwind` only covers `render_app` — the
  throttle maths sits outside it, so a panic there takes the process down
  rather than degrading.
- **An empty authoritative load must not delete local rows.**
  `apply_session_messages_loaded` used to `clear()` unconditionally. A
  brand-new session has no persisted rows yet, so the first load after sending
  returned zero and erased the optimistically-rendered prompt. It now clears
  only when the load carries rows, or when there is nothing local to lose.
- **The chat viewport is centred on the selection, not clamped to it.** It
  used to end on the selected message's last row, so scrolling up left a
  screen of blank rows *below* the selection and made every later message
  unreachable. `chat_browser::window` centres and clamps; tail-follow still
  lands on the newest message.
- **The composer names one destination: the surface with the keyboard.**
  `App::composer_destination_title` → `[LLM]` / `[CHAT]` / `[SESSIONS]`, via
  `SidePanelId::title`. The row used to render `[BUILD]` *and* `[CHAT]`
  unconditionally alongside the agent name (`[INS] [build][BUILD] [CHAT]`):
  two badges about one axis, one of them permanently lit. A panel that has no
  title is a destination the user cannot name, so `title()` is mandatory for
  every `SidePanelId`, not decoration.
- **The directionals are one gesture family with two meanings.** `Shift+←/→/↑/↓`
  and the vim `Shift+H/J/K/L` twins all resolve to `InputAction::Direction*`
  and then to a single contextual dispatcher,
  `commands::panels::move_directionally`: **a dockable box is open → the box is
  moved into the side panel and the box goes away**; **no box is open → the
  direction selects a pane** (`→` takes the keyboard into the column, `←`
  returns it to the main buffer, `↑`/`↓` cycle which panel type is loaded).
  The key says *which way*; the surface underneath says *what is there*.

The same handoff applies to command-opened views. `/toast` opens Notifications in a Logs-targeted box, and placing it adopts that same view into Logs. When `/chat` is invoked from Workspace, it opens a Chat box for the selected project; while the box owns keyboard input, Workspace retains Chat as its destination intent without claiming the panel has focus. Placing the box adopts that same Chat view into the Chat panel.
  Resolving this once is what keeps a box and its panel from implementing the
  same rule twice and drifting — and it is why `ChatDialog`, `HelpDialog` and
  the terminal view can all be dockable without any of them knowing what
  "dock" means.
- **A modal short-circuits key routing, so a box must recognise the
  directional itself.** `App::on_key` returns into `handle_dialog_key` before
  the binding map is consulted whenever a dialog is open. A box therefore calls
  the shared matcher `panels::direction_of` in its own Normal-mode handler and
  emits `TuiMsg::MoveDirection`; the main buffer arrives at the same dispatcher
  via the `InputAction` arms. One matcher, two doors.
- **`Shift+Up/Down` and `Shift+J/K` are no longer reserved.** They used to be
  deliberately left unbound for a stacked-pane layout, on the grounds that
  binding an inert key advertises a capability the UI does not have. They are
  bound now because they are no longer inert: with a two-pane layout `↑`/`↓`
  cycle the loaded panel type. `the_vertical_pair_is_now_bound_rather_than_reserved`
  in `crates/codegg-tui/tests/tui_render/modifier_chords.inc` is the test that says so.
- **Uppercase letters only; bare lowercase is never the directional.** A
  terminal reports `Shift+L` as `Char('L')` with or without SHIFT, but never as
  `Char('l')`. Binding lowercase would claim the plain within-surface vim verbs
  for a gesture the user did not make.
- **Boxes open in Insert, and that is why they track a mode.** `/chat` and
  `/help` open ready to type: the box is opened in order to write in it or
  search in it, and a mode switch before the first keystroke taxes the common
  case. Normal exists for the gestures that need a non-typable key — above all
  the directional, which in Insert is the letter `L` and must stay typeable so
  it can be searched for. The mode badge (`INS`/`NOR`) is identical across the
  chat and help boxes on purpose.
- **`/chat` flips to Insert *after* the first snapshot.**
  `ChatDialog::apply_snapshot` adopts the shared project draft only while the
  window is in Normal mode — the guard that stops a live event from clobbering
  a half-typed message. Flipping the mode first would silently drop a draft the
  user wrote and never sent.
- **The box→panel map is one table in `crates/codegg-tui/src/dialog_map.rs`.**
  `DialogType::dock_target` reads the same rows as both `Dialog` conversions;
  everything else returns `None` and the gesture warns rather than silently
  navigating. A dockable box with no panel counterpart is a bug, not a silent
  no-op. `DialogType::Control` exists separately from `DialogType::Team` for
  exactly this reason — both are `InfoDialog`, but they are different panels,
  so they cannot share an identity.
- **The docking gesture is intercepted once, for every box.**
  `App::handle_dialog_key` resolves `Shift+←/→/↑/↓` before handing a key to
  the mounted modal, gated on `Component::docks_as_viewer()`. A viewer box
  owns no text buffer, so `Shift+L` is free to mean "dock me" — and 28
  dialogs do not each re-implement the same check. Two boxes (`/models`,
  `/sessions`) own a live filter, so they declare `docks_as_viewer() == false`
  and answer the gesture themselves under the same "filter is empty" guard
  that already governs their `j`/`k`. That guard is the dialog's existing
  rule, not a second one.
- **A panel with nothing to show refuses focus.** Chat with no bound project,
  Terminal with no handle: the host routes *every* key to the active panel, so
  a panel that cannot act would swallow the composer's keystrokes. `select`
  activates a panel *before* asking whether it is empty, so a panel that
  adopts its content on activation (Terminal adopts the controller's active
  handle) is not judged empty for exactly one frame.
- **Clearing a terminal is local and must not fake a resync.**
  `InteractiveTerminalController::clear_scrollback` drops the scrollback and
  resets the emulator but deliberately preserves `next_seq`: the daemon keeps
  streaming, and resetting the sequence would make the next honest chunk fail
  the gap check and print a "history expired" notice the user did not cause.
- **The help panel hosts the dialog, it does not reimplement it.**
  `HelpPanel` owns a `HelpDialog` and paints it with `HelpDialog::render_into`,
  a `Buffer`-level method `Component::render` adapts over. That is the whole
  difference between "docking moves the box" and "docking gives you a similar
  panel" — with a shared widget there is nothing to keep in sync, so the box
  and the panel cannot drift the way the previous chat pair did.
- **Docking a hosted box is a move, not a re-open.**
  `App::close_dialog` returns the component it unmounted and
  `SidePanelHost::adopt` installs it in the target panel, so the column starts
  with the same filter, cursor, scroll offset and selection the box was
  showing a frame earlier. A panel with nothing adopted that cannot be
  materialized (no pending plan confirmation, no security receipt) still
  renders a placeholder — an empty bordered box is indistinguishable from a
  rendering bug — but the placeholder describes **state**, never instructions.
  **Hosted panel bodies have exactly three states.** `panels::hosted::PanelBody`
  is Loading, Empty with a named scope, or Failed with a reason. Empty is only
  produced after a completed load; a missing adopted box is not evidence of
  emptiness. The manager's `PlaceholderState::Cannot(reason)` is presented as
  Failed with that reason. It used to read "Run `<cmd>` to open it, then
  Shift+← to move it here", which described a workflow the surface does not
  have: the panel is already in place, so there is nothing to move into it, and
  `Shift+←` names a different edge on every placement.
- **Selecting a hosted panel loads it: one step, not two.**
  `commands::panels::select_panel` materializes an empty hosted panel before
  selecting it, through the same seams as its `/` command
  (`materialize_hosted_panel`/`open_panel_box`). A synchronous snapshot box
  is opened and adopted immediately, so `Shift+S` + `Enter` lands on live
  content with focus — the behaviour the bespoke panels always had. A
  live-loading box (Research, Task view) stays open as a modal instead:
  adopting its spinner would freeze it and cancel the load, so it keeps the
  keyboard until its data arrives. Panels with genuinely nothing to show
  (Plan with no pending confirmation, Security with no receipt) are selected
  and show why. `Shift+↑/↓` walking deliberately does not materialize: cycling
  all entries would fire dozens of loads for panels the user only glanced at.
- **`PanelFill` is the contract, not `dock_target`.**
  `open_panel_box` used to return `()` and its caller re-read
  `App::dock_target()` to infer which of three things had happened — with a
  fourth, "the panel did nothing", looking identical to the first. The
  mid-load special case lived in `matches!(id, Research | TaskView)` at the call
  site, so a panel arm could not state its own answer. Every arm now returns a
  [`PanelFill`]: `Filled`, `Loading`, `StillLoading`, `OpenedAs(other)`,
  `Cannot(reason)`, or `Bespoke`. The `StillLoading` variant *is* the old
  literal list, moved next to the work that needs the protection.
- **`render_hosted` is a bridge, not the destination.**
  `SidePanel::render` receives a `&mut Buffer` while every `Component::render`
  takes a `&mut Frame`, and ratatui's `Frame` has no public constructor. The
  bridge renders the widget into an in-memory backend the size of the column
  and copies the cells out, so a dockable box can be adopted without
  rewriting that box's render path. A widget needing real cursor or clipping
  semantics in the column should still grow its own `render_into`, as
  `HelpDialog` did.
- **Dialog::Info doesn't exist**: `Dialog::Info` is NOT in the Dialog
  enum. `components/dialogs/info.rs` exists but `InfoDialog` uses
  `DialogType::Context`, `Cost`, `Usage`, `Stats`, `ShellShow`,
  `TerminalShow`, etc. via `dialog_type_for_info_type()`. One widget, one
  file, and therefore one seam override covering every one of them — but not
  all 16 `InfoType`s are reachable as a hosted panel. `TerminalShow` resolves
  to `DialogType::Terminal`, a bespoke panel that owns its own `SidePanel`
  impl and never renders through `render_hosted`; `Agents` resolves to
  `DialogType::Agent`, bespoke *and* the one panel
  `discards_a_docked_box()` names, so docking would throw the component away.
  Fourteen remain reachable-hosted, and `ProjectInit` shares `DialogType::Team`
  with `Team` — two content types, one panel, which is why `keymap_hint` is
  written per `InfoType` and no test here may key on `DialogType`.
- **DialogType in component.rs**: `DialogType` lives in
  `crates/codegg-tui/src/components/component.rs` (not `types.rs`, and not a
  `component/component.rs` — that directory holds only `context.rs` and
  `focus.rs`).
- **Dialog::Plugin is generic**: A single `Dialog::Plugin` variant
  handles all plugin dialogs. `UiNodeDialog` also reuses this slot.
- **Dispatch is async-capable, not async-free**: `dispatch_tui_command` is
  `pub(crate) async fn` with five `.await` points, all in the durable-editor
  `Edit*` arms. Most arms remain synchronous.
- **Git sidebar is cached, not live**: Render reads from
  `session_state.git_sidebar`; never shells out to git.
- **Remote TUI is event/state-driven**: `RenderFrame` is unsupported.
- **State domains are 27 modules**: Not the 6 listed in older revisions;
  the domain model expanded across multiple milestones.
- **Async command stale-completion tests**: Each guarded handler has a
  stale-completion test in `crates/codegg-tui/src/mod.rs::async_cmd_tests`.
- **The focus manager owns the painted dialog, not `dialog_state`**: 
  `open_dialog` pushes a `clone()` of the dialog onto `FocusManager`, and
  `render_dialog` draws whatever the focus manager holds. Filling only the
  App-owned `dialog_state` field therefore leaves the *painted* instance on
  the empty snapshot captured at open time. Any async path that populates
  a dialog must write through `focus_manager.with_dialog_mut::<D, _>(..)`
  (or `dialog_mut`) as well. `/sessions` shipped broken for exactly this
  reason — see `reload_fills_the_painted_focus_manager_instance` in
  `crates/codegg-tui/src/commands/sessions.rs`. The C002 subagent/job sections obey the
  same rule on open *and* on every live refresh
  (`App::refresh_sessions_dialog_pending_rows`), and
  `crates/codegg-tui/tests/tui_render/tui_sessions_pending_sections.inc::both_instances_receive_the_sections`
  reads the painted clone rather than the App-owned field.
- **The terminal's own text selection is unavailable**: `EnableMouseCapture`
  (`crates/codegg-tui/src/terminal.rs`) makes the terminal stop offering drag-select, so
  the TUI implements its own over the rendered frame buffer
  (`crates/codegg-tui/src/selection.rs`). `App::finish_render` retains the frame buffer
  each pass; drag inside `ClickTarget::Viewport` sets
  `selection_anchor`/`selection_focus`, mouse-up copies via `arboard`, and
  `Ctrl+C` copies a live selection (falling through when none exists).
  Selection is deliberately scoped to the viewport so the sidebar,
  scrollbar, dialogs, completion popup, and prompt keep their click
  behaviour.
- **The bottom border gets its own row, carved off before layout**:
  `TuiLayout::frame_outer` splits the last row of the main pane out of the
  bordered main area *before* `session_layout` runs and records it as
  `FramePlan::bottom_border`; `finish_render` paints a `Borders::BOTTOM`
  block into it. Anchoring the edge on the footer's last row instead — as
  `render_outer_borders` originally did — painted over the only row the
  status bar ever had, because `footer_height` is 1 and `StatusBar` takes a
  border-less early path at that height. The status line disappeared
  entirely.
- **One completion popup, not two**: `CommandPalette::render` used to paint
  a second, narrower slash popup over the prompt whenever `command_mode`
  was set, while `update_completions` deliberately left `show_completions`
  false in that mode. Typing `/logs` cold showed the old box; backspacing
  to a bare `/` cleared command mode and showed `render_completions`
  instead — one interaction, two visually different boxes with two
  independently fuzzy-scored orderings. `render_completions` is now the
  only popup and `handle_command_key` navigates `completion_rows()`, so the
  highlighted row is always the row Enter executes. The popup also scrolls
  (`completion_scroll_offset`) so a selection past the 8-row window stays
  on screen and click hit-testing matches the drawn window.
- **The chat tail carries a live activity line**: `MessagesWidget::activity`
  renders a spinner, label and elapsed seconds while the agent works — a
  bounded thinking phrase on the one 100 ms cadence for `Thinking`/`Writing`,
  and the exact phase label for approval wait, retries, tools and queued work —
  and a finished reasoning block's collapsed header reads `Thought for 3.2s`
  (`reasoning_durations`, click to expand via `message_has_reasoning` ->
  `toggle_reasoning`). Both frames and phrases are pure functions of elapsed
  time and the phase seed, not per-frame counters, so renders are frame-rate
  independent and reproducible under a `TestBackend`.
- **Completion popups resolve foreground against the selection fill**:
  `render_completions` picks label/description foregrounds via
  `readable_on`, not by trusting the theme palette. Themes set
  `ui.selection` from a widget slot rather than deriving it from the
  background, so an accent and the selection fill can share a luminance —
  resolving against the popup background renders the highlighted row as an
  unreadable block.
- **An accepted run belongs to the daemon, not the TUI process.** Closing the
  TUI detaches the frontend; it does not cancel the accepted turn. The turn
  may continue and complete while no TUI is attached. Reopening the same
  session reattaches to that turn.
- **One Escape key closes a box.** The modal host consults
  `Component::dialog_esc_disposition` before ordinary dialog key dispatch.
  `CloseInNormal` closes immediately; `PreserveInsert` lets the active
  input/filter state consume `Esc` to leave Insert while retaining its text,
  after which Normal-mode `Esc` closes; `AuthorizationAnswer` routes `Esc`
  through the component's explicit authorization outcome.
- **A filterable box enters its filter with `i`** from Normal mode (an
  existing `a` alias may remain). Its mode badge derives from the same state
  used by filter dispatch; do not maintain a second badge-only mode.
- **`q` is never the only exit.** It may remain only as a non-required alias
  outside text-entry states, and a printable `q` remains data while an input
  owns the keyboard. `Shift+Q` panel exit is unchanged.
- **Permission and question boxes answer `Esc`.** Permission `Esc` means
  `DenyOnce`, except that it cancels a pending persistent-grant confirmation.
  Question `Esc` submits the explicit decline payload `{"declined":true}`.
  Neither is a silent dismissal.

## Testing

```bash
cargo test --test tui_render      # 99 render regression tests
cargo test --test tui              # integration tests
```

### Render Regression Tests (`crates/codegg-tui/tests/tui_render/tui_render.inc`)

Uses `ratatui::backend::TestBackend` across terminal sizes:
tiny (40×12), small (60×20), normal (100×32), wide (160×40),
tall (100×60).

Coverage: empty/home state, active session with messages, streaming,
tool calls, sidebar file changes, all 30+ dialog variants, completion
overlay, toasts, pathological content, component panic injection,
combined states.

Key patterns: `render_app_to_buffer(app, w, h)`,
`assert_render_ok(app, w, h)`, `text_in_buffer(buffer)`,
`buffer_contains(buffer, needle)`.

## Related Docs

The `TuiDocumentSession` M005 seam wraps `codegg-client::DocumentController`
for future editor flows. It owns only presentation cursor/selection/viewport
placeholders; the shared controller is the single local text replica. M005
does not add editor widgets, keybindings, or a second TUI text buffer.

- [agent.md](agent.md) — AgentLoop that processes TUI commands
- [bus.md](bus.md) — GlobalEventBus and event types
- [session.md](session.md) — Session storage

## Source verification

Checked 2026-12-18 the WP-D cross-session attention contract against
`crates/codegg-protocol/src/core.rs::{AttentionClass,CoreEvent::AttentionNotification}`,
`src/core/attention.rs::{attention_source,compose_attention_label,CoreDaemon::start_attention_forwarder}`,
`src/core/event_log.rs::{event_matches_filter,event_matches_raw_filter,should_persist}`,
`crates/codegg-config/src/schema.rs::NotificationConfig::cross_session`,
`crates/codegg-tui/src/app/mod.rs::{apply_config_notifications,apply_core_event}`,
and the tests `attention_notification_renders_origin_label_and_never_switches_session`,
`attention_notification_for_the_active_session_does_not_double_render`,
`cross_session_gate_off_suppresses_attention_and_does_not_queue_it`,
`attention_notification_reaches_foreign_live_subscriber_without_replay`,
`attention_notifications_are_raw_live_only_and_never_persisted`,
`attention_notification_has_no_projection_mapping`, and
`crossing_attention_toast_renders_class_phrase_and_origin_label`.

Checked 2026-12-18 the shared contextual space menu and the retired composer
hint row against `crates/codegg-tui/src/components/space_menu.rs::render_space_menu`,
`crates/codegg-tui/src/app/state/space_menu.rs::SpaceMenuState`,
`crates/codegg-tui/src/app/space_menu_dispatch.rs::{App::reconcile_space_menu,App::composer_space_entries,App::panel_hint_entries,App::status_notices}`,
`crates/codegg-tui/src/app/render.rs::render_space_menu_overlay`,
`crates/codegg-tui/src/layout.rs::{FrameClaims,FramePlan}`,
`crates/codegg-tui/src/components/status_segments.rs::StatusNotice`,
`crates/codegg-tui/src/input.rs::space_is_not_help_and_question_mark_remains_help`,
and the render tests
`crates/codegg-tui/tests/tui_render/tui_main_buffer.inc::no_composer_hint_row_is_reserved_or_painted_in_any_mode_or_route`
and
`crates/codegg-tui/tests/tui_render/tui_main_buffer.inc::the_footer_carries_the_safety_facts_the_hint_row_used_to_hold`.

Checked 2026-12-18 the files-panel inline create, rename and undo/redo contract against
`crates/codegg-tui/src/app/state/file_tree.rs::{FileTreeState,InlineEdit,InlineEditKind,FileMutationFence}`,
`crates/codegg-tui/src/commands/file_tree.rs::{handle_panel_key,handle_inline_edit_key,submit_inline_edit,apply_workspace_file_mutation}`,
`crates/codegg-tui/src/components/dialogs/files.rs::{HINT,FilesDialog::handle_key}`,
`crates/codegg-tui/src/components/file_tree.rs::inline_edit_line`,
`crates/codegg-protocol/src/workspace_files.rs::MAX_WORKSPACE_FILE_UNDO_DEPTH`,
`src/core/daemon_workspace_files.rs::{CoreDaemon::handle_workspace_file_mutation,CoreDaemon::handle_workspace_file_undo,CoreDaemon::handle_workspace_file_redo}`,
`scripts/check_tui_files_no_local_fs.py`, and `scripts/check_tui_files_keymap_drift.py`.

Checked 2026-12-18 the files-panel duplicate, copy/paste, trash and permanent-delete
keys and nested space submenus against
`crates/codegg-tui/src/commands/file_tree.rs::{duplicate_selected,copy_selected_name,paste_into_selected,confirm_trash_selected,confirm_permanent_delete_selected,apply_pending_delete_confirmation,report_workspace_file_completion}`,
`crates/codegg-tui/src/app/space_menu_dispatch.rs::{App::files_space_entries,App::files_submenu_entries,App::files_space_menu_view,App::handle_files_space_menu_key}`,
`crates/codegg-tui/src/app/state/file_tree.rs::{FileTreeState,FileMutationFence}`,
`crates/codegg-tui/src/app/state/dialog.rs::PendingWorkspaceFileDelete`,
`crates/codegg-tui/src/components/dialogs/files.rs::{HINT,FilesDialog::handle_key}`,
`crates/codegg-tui/src/components/dialogs/confirm.rs::ConfirmDialog`,
`crates/codegg-protocol/src/workspace_files.rs::WorkspaceFileOperationDto`,
`src/core/daemon_workspace_files.rs`, and `src/core/daemon_workspace_trash.rs`.

Checked 2026-12-18 the M004 daemon-owned workspace change projection and highlighting contract against
`crates/codegg-protocol/src/git.rs::{GitReadOperationDto,GitReadRequestDto,GitReadResultDto,GitWorkspaceChangesDto,GitWorkspaceChangedFileDto,GitLineRangeDto,MAX_GIT_CHANGED_LINE_RANGES_PER_FILE,MAX_GIT_CHANGED_LINE_RANGES}`,
`src/core/daemon_reads.rs::{CoreDaemon::workspace_change_facts,CoreDaemon::resolve_workspace_git_root,git_read_facts}`,
`crates/egggit/src/diff.rs::{changed_line_ranges,ChangedLinesSummary,ChangedFileLines,LineRange}`,
`crates/codegg-tui/src/app/state/workspace_changes.rs::{WorkspaceChangesState,WorkspaceChangedFile,WORKSPACE_CHANGES_REFRESH_INTERVAL}`,
`crates/codegg-tui/src/commands/workspace_changes.rs::{tick_interval,refresh,refresh_at,service_refresh,apply_loaded}`,
`crates/codegg-tui/src/runtime/event_loop.rs::animation_interval`,
`crates/codegg-tui/src/app/render.rs::App::refresh_file_tree_surfaces`,
`crates/codegg-tui/src/components/file_tree.rs::FileTreeView::with_changes`,
`crates/codegg-tui/src/components/dialogs/files.rs::FilesDialog::adopt_changes`,
`crates/codegg-tui/src/components/editor.rs::EditorWidget::changed_lines`,
`crates/codegg-tui/src/theme.rs::Theme::changed`, `crates/codegg-tui/src/theme_projection.rs::Theme::from`,
and the tests `apply_replaces_wholesale_and_empty_clears_every_highlight`, `derives_strict_ancestor_directories_for_nested_paths`, `drops_stale_generation_and_other_workspace_answers`, `switching_key_clears_projection_and_start_fresh_request`, `reset_invalidates_in_flight_and_failure_keeps_previous_projection`, `normalizes_paths_and_line_ranges_and_reports_truncation`, `refresh_due_throttles_by_interval_and_failed_spawn_releases_reservation`, `changed_files_and_ancestor_directories_are_highlighted_and_clean_rows_are_not`, `changed_rows_and_ancestor_directories_highlight_in_both_surfaces_and_clear_on_empty_projection`, `changed_line_numbers_use_the_changed_token_without_touching_text_or_clean_rows`, `workspace_changes_reports_uncommitted_files_and_clears_after_commit`, `workspace_changes_refuses_absent_unknown_and_wrong_project_workspaces`, `workspace_changes_converts_paths_for_a_nested_workspace_and_excludes_outside_paths`, `workspace_changes_caps_rows_and_reports_truncation`.

Checked 2026-12-18 the WP-C notification-surface contract against
`crates/codegg-tui/src/app/modal.rs::{show_short_or_info,open_info_dialog}`
(persistent InfoDialog), `crates/codegg-tui/src/app/render.rs::render_prompt`
(shell-ask `ASK #{id}` badge, placeholder, and warning destination style),
`crates/codegg-tui/src/app/mod.rs::composer_hint_text_bounded` (shell-ask hint),
`crates/codegg-tui/src/commands/shell.rs::begin_shell_ask` and
`crates/codegg-tui/src/commands/turn_control.rs::toggle_stop_or_resume` (no toast),
`crates/codegg-tui/src/components/dialogs/session.rs`
(`delete {count} empty session(s)? C again confirms`),
`scripts/check_toast_disposition.py` (alert-only live disposition, writer
transitions/tombstones, `--self-test`), and the render tests
`crates/codegg-tui/tests/tui_render/tui_main_buffer.inc::a_pending_shell_ask_arms_the_composer_badge_placeholder_and_hint`
and
`crates/codegg-tui/src/components/dialogs/session.rs::dialog_frame::the_armed_empty_cleanup_renders_its_count_and_confirming_key`.

Checked 2026-12-17 the project/workspace copy boundary against
`plans/001-terminology-and-domain-model.md` (Workspace),
`crates/codegg-tui/src/app/prompt_turn.rs::send_prompt_with_target`,
`crates/codegg-tui/src/commands/workspace_dashboard.rs`
(`selected_workspace_target`, `workspace_composer_context`),
`crates/codegg-tui/src/commands/prompt.rs::project_vocabulary_prompt_target_must_match_the_live_active_tab`,
and `scripts/check_project_vocabulary.py`.

Checked 2026-12-17 the `/open <project-relative path>` project-authority note, the `space F` / `space D` unavailable-leaf rows, and the `editor.rs` key hints against `crates/codegg-tui/src/commands/editor.rs` (`dispatch_open_document`, `normalize_relative_path`, `run_editor_command`), `crates/codegg-tui/src/editor.rs` (`help` and the space-leaf hint tables), and `crates/codegg-tui/src/command.rs::built_in_commands`.

Checked 2026-12-15 the plan-002 display polish against
`crates/codegg-tui/src/components/status_segments.rs` (`compose`,
`place_reasoning_after_model`),
`crates/codegg-tui/src/components/dialogs/project_agent_trust.rs`
(`ProjectAgentTrustDialog::{preferred_area, render, handle_key}`),
`crates/codegg-tui/src/components/spinner.rs` (`THINKING_PHRASES`,
`PHRASE_HOLD_FRAMES`, `thinking_phrase`),
`crates/codegg-tui/src/components/messages.rs` (`ActivityIndicator::line_at`,
`MessagesWidget::{begin_activity, end_activity}` and activity-row reservation),
`crates/codegg-tui/src/app/mod.rs` (Esc on an active subagent tab selects
`CenterTabRef::Main`), `crates/codegg-tui/src/app/render.rs`
(`render_subagent_view`, `render_vertical_scrollbar`), and
`crates/codegg-tui/src/app/state/center_tabs.rs` (`subagent_scrollbar_geometry`).

Checked 2026-12-15 the sessions-panel six-section contract against
`crates/codegg-tui/src/components/sidebar.rs` (`content_lines`, `line_targets`,
`focus_targets`, `order_sidebar_rows`, `collapsible_header_for`, `toggle_section`,
`move_focus`), `crates/codegg-tui/src/components/session_sections.rs::SPECS`,
`crates/codegg-tui/src/panels/session.rs::SessionPanel::handle_key`,
`crates/codegg-tui/src/app/input.rs` (`TuiMsg::OpenMcpDialog`), and
`crates/codegg-tui/src/app/render.rs` (sidebar population no longer reads
`snapshot.agent_runs`, `run_groups` or `agent_tree`).

Checked 2026-12-14 the S007 project-tab non-permission contract against
`crates/codegg-tui/src/commands/workspace_dashboard.rs`
(`resolve_composer_target`, `begin_composer_target_resolution`,
`ComposerRefusal`, `find_workspace_target_tab`),
`crates/codegg-tui/src/commands/session_seam.rs` (`SessionCreateRefusal`,
`start_pending_session_create`),
`crates/codegg-tui/src/app/prompt_turn.rs` (`send_prompt_with_target`),
`crates/codegg-tui/src/commands/work_orders.rs` (`capture_route`,
`target_tab_candidates`, `preferred_target_tab`,
`defer_task_view_action_if_needed`, `apply_task_project_materialized`,
`apply_task_schedule_project_materialized`,
`confirm_task_schedule_captured`), and the S007 library/render regressions.

Checked 2026-12-14 the toast manifest writer against `scripts/check_toast_disposition.py --write --decisions FILE`, its self-test, and `docs/toast-disposition.toml`; the live guard and `scripts/verify.sh quick` pass on the candidate worktree.

Checked 2026-12-13 the Workspace composer target against
`crates/codegg-tui/src/commands/workspace_dashboard.rs` (`resolve_composer_target`,
`begin_composer_target_resolution`, `composer_selection_snapshot`,
`take_composer_target_completion`, `resume_pending_composer_target`),
`crates/codegg-tui/src/commands/workspace_view.rs`
(`start_project_workspaces_load`, `apply_project_loaded`,
`workspace_project_get_timeout_clears_loading_and_reports_error`),
`crates/codegg-tui/src/app/state/workspace_view.rs`
(`ComposerSelectionSnapshot`, `PendingComposerTarget`),
`crates/codegg-tui/src/app/mod.rs` (`App` construction),
`crates/codegg-tui/src/app/state/project_tabs.rs` (`ProjectTabs::from_compat`,
`close_fallback_tab`), and
`crates/codegg-tui/src/commands/project_picker.rs::close_active_project_tab`.

Verified 2026-12-11 the situational row's composition against
`crates/codegg-tui/src/app/mod.rs` (`situational_facts`,
`composer_hint_text_bounded`), `crates/codegg-tui/src/components/hint_line.rs`
(`fit_parts` returns `String::new()` when the first part overflows),
`crates/codegg-tui/src/wrap.rs` (`ellipsize_to_width`) and
`crates/codegg-tui/src/app/render.rs` (`render_composer_hints`), with the
regression test in `app/turn_submit.rs` and receipts
`trust2-20261211T035830` (16/16) and `narrow-20261211T040110` (80 columns:
the fact ellipsizes, the failure yields).

Verified 2026-12-10 the `session_seam` contract against
`crates/codegg-tui/src/commands/session_seam.rs` (`with_session`,
`DeferredAction`, `SessionCreateRefusal`, `MAX_DEFERRED_ACTIONS`) and its
test module, together with the three call sites in `commands/panels.rs` and
`app/mod.rs` that bind instead of refusing.

Verified 2026-12-09 that the assistant-prose link builder emits no OSC-8
against `crates/codegg-tui/src/components/messages.rs` and the buffer
assertion in its test module.

Verified the toast box height against the painted rows on 2026-12-07 against `crates/codegg-tui/src/components/toast.rs::toast_height`, `crates/codegg-tui/src/components/toast.rs::wrapped_line_count` and `crates/codegg-tui/src/wrap.rs::wrap_to_strings`.
Verified the editor locator's refusal set on 2026-12-08 against `crates/codegg-tui/src/app/state/manifest.rs::is_safe_relative_path` and `crates/codegg-tui/src/app/state/manifest.rs::has_windows_drive_or_unc_prefix`, and re-measured `cargo test -p codegg-tui --lib manifest` (23 passed).

Verified the transcript's tool-call identity on 2026-12-08 against `crates/codegg-tui/src/components/messages.rs::MessagesWidget::add_tool_call`, `crates/codegg-tui/src/components/messages.rs::MessagesWidget::update_tool_call`, `crates/codegg-tui/src/components/messages.rs::MessagesWidget::mark_tool_call_running` and the shared encoder's `src/wire/adaptation.rs::validate_tools`, and with the restored-session lane whose receipt is `plans/closure/agent-findings-corrective/receipts/wpd-restored-session-lane-20261208T022255Z.json`.

Verified the toast's opaque background on 2026-12-08 against `crates/codegg-tui/src/components/toast.rs::ToastManager::render`, the clear and the block style it gives the toast's own box, and the paint order that puts the toast after the panels and before the dialog in `crates/codegg-tui/src/app/render.rs::App::render`.

Verified Session panel turn-vitals fallback on 2026-12-05 against `crates/codegg-tui/src/app/state/session.rs::CompletedTurnVitals`, `crates/codegg-tui/src/app/mod.rs::App::apply_core_event`, and `crates/codegg-tui/src/app/render.rs::App::build_session_vitals`.

Re-verified the daemon-backed editor diagnostics lifecycle on 2026-10-27
against `crates/codegg-tui/src/commands/editor.rs`, `crates/codegg-tui/src/editor_lsp.rs`,
`crates/codegg-tui/src/app/project_session.rs`, and `crates/codegg-client/src/lsp.rs`:
the editor subscribes after opening/saving/F2, marks a retained view stale on
stream loss, and uses a separate diagnostics pull to establish readiness.

Verified 2026-10-06 against `crates/codegg-tui/src/`: `app/mod.rs` line count
(14,358), the 27 `app/state/` modules (28 `.rs` files), `App` at
`app/mod.rs:222`, `Component` at `components/component.rs:183`,
`TuiMsg` (116 variants) at `app/types.rs:123`, `Dialog` (46) at
`app/types.rs:2`, `DialogType` (46) at `components/component.rs:22`,
`TuiCommand` (203 variants) at `app/commands.rs:15`, `InputAction`
(50) at `input.rs:102`, `TuiTaskKind` (13) and `TuiTaskRegistry`
(`task_lifecycle.rs:133`), `GitSidebarState` (`session.rs:134`),
`UiState` (`ui.rs:40`), `SessionState` (`session.rs:71`),
`AgentState` (`agent.rs:6`), `AsyncUiRequestState`
(`async_request.rs:20`), the 22 `DialogState` async-request fields,
`ComposerMode` (`work_orders.rs:25`), `Route` (`route.rs:2`), and the
five `.await` points in `dispatch_tui_command`
(`runtime/command_dispatch.rs:84`). Render-regression test count (99
`#[test]` in `crates/codegg-tui/tests/tui_render/tui_render.inc`) confirmed.

Re-verified during the subagent/job visibility roadmap against `crates/codegg-tui/src/`:
`app/mod.rs` line count (18,815), the **31** `app/state/` modules (32 `.rs`
files incl. `mod.rs`), `TuiMsg` (149 variants) at `app/types.rs:123`,
`InputAction` (62) at `input.rs`, and the render-regression test count (111
`#[test]` in `crates/codegg-tui/tests/tui_render/tui_render.inc`). The Directory Structure counts below were
corrected in the same pass: `commands/` (37 submodules), `components/dialogs/`
(40 dialogs), `command.rs` (167 built-ins), and `app/state/` — which had been
missing `panel_hotkeys.rs`, `subagents.rs`, `subagent_tabs.rs`, and `tasks.rs`
entirely, so the map silently understated the module count.

Re-verified 2026-10-06 against `crates/codegg-tui/src/` and
`scripts/check_tui_*`. Corrected the Invariants entry that placed
`DialogType` at `crates/codegg-tui/src/components/component/component.rs` — that path does
not exist; the enum is at `crates/codegg-tui/src/components/component.rs:22`, and
`components/component/` contains only `context.rs` and `focus.rs`. Replaced
`RemoteTuiMessage::PluginUiEffect` with `TuiMessage::PluginUiEffect`;
`RemoteTuiMessage` is only a local import alias
(`crates/codegg-tui/src/app/mod.rs:79`) for the `TuiMessage` wire enum, which derives
`Serialize`/`Deserialize`, whereas `TuiCommand` (`app/commands.rs:14`) is the
in-process runtime channel and is never serialized. Corrected the
`app/mod.rs` line count to 14,358. Re-confirmed accurate: the five
`.await` points in `dispatch_tui_command` (`runtime/command_dispatch.rs:84`,
at 2109/2160/2214/2268/2320, all inside the `EditUndoLatest` /
`EditReapplyLatest` / `EditUndo` / `EditReapply` / `EditCheckpointList`
arms), `TuiCommand` (203) and `InputAction` (50) counts, the 46-variant
`Dialog`/`DialogType` pairing, and both static guards
(`check_tui_project_authority.py` scanning `session_state.project_dir` and
`std::env::current_dir()`; `check_tui_editor_text_authority.py` rejecting
second text buffers and direct filesystem reads).

Verified 2026-10-23 (deep-dive pass) against `crates/codegg-tui/src/`
(`app/mod.rs`, `app/types.rs`, `app/commands.rs`, `app/state/*.rs`,
`app/state/dialog.rs`, `components/component.rs`,
`components/component/focus.rs`, `input.rs`, `task_lifecycle.rs`,
`command.rs`, `runtime/command_dispatch.rs`), `crates/codegg-tui/tests/tui_render/`, and
`scripts/check_tui_*`. This document is large (7000+ lines), so the
load-bearing numeric, structural, and API-surface claims were verified
rather than every line.

Corrected:
- **Stale file-size claim**: "Where It Lives" said `crates/codegg-tui/src/app/mod.rs` is
  "~14,358 lines". It is now ~20,300 lines, and `crates/codegg-tui/src/` as a whole is
  196 `.rs` files / ~202,400 lines. The section now carries the real
  numbers and points at the Directory Structure tree.
- **Stale module counts in the Directory Structure tree**: `app/state/` is
  **33** modules (34 `.rs` files), not 31 (32); `commands/` is **41**
  submodules, not 37; `components/dialogs/` is **41** dialogs, not 40.
  `command.rs` holds **168** built-in commands, not 167 (the count asserted
  by `built_in_command_count_matches_release_docs`, `crates/codegg-tui/src/command.rs:1217`).
- **Stale tree entries**: removed `components/help_overlay.rs` (deleted;
  the tree still listed it as "removed in C001"), and added the modules the
  tree did not mention at all — `app/turn_submit.rs`, `app/state/session_work.rs`,
  `panels/agents.rs`, `panels/hosted.rs`, and the top-level
  `chat_browser.rs`, `composer_claims.rs`, `composer_text.rs`,
  `editor_completion.rs`, `editor_highlight.rs`, `editor_lsp.rs`,
  `editor_match.rs`, `file_icons.rs`, `file_tree_coordinator.rs`,
  `text_geometry.rs`, `wrap.rs`.
- **Stale line anchors**: `App` is at `app/mod.rs:328` (not `:222`);
  `SessionState` at `app/state/session.rs:94` (not `:71`);
  `Component` at `components/component.rs:215` (not `:183`);
  `TuiMsg` at `app/types.rs:155` (not `:123`); `TuiCommand` at
  `app/commands.rs:56` (not `:15`); `Dialog` at `app/types.rs:4` (not `:2`);
  `InputAction` at `crates/codegg-tui/src/input.rs:137` (not `:102`);
  `dispatch_tui_command` at `crates/codegg-tui/src/runtime/command_dispatch.rs:87`
  (not `:84`). The `dispatch_tui_command` reference is now stated by symbol
  name as well, so it survives further drift.
- **Stale variant counts**: `TuiMsg` is **164** variants (not 116);
  `TuiCommand` is **245** (not 205/203); `InputAction` is **61** (not 52);
  `Dialog` and `DialogType` are **53** each (not 51/46) — `JobDetail` and
  `Queue` were missing from both listings.
- **Incomplete `Component` trait listing**: the listing omitted
  `docks_as_viewer`, `keymap_hint`, and `render_in_panel`, which are the
  three defaults the docking contract depends on. They are now listed with
  what each one means.
- **Incomplete `LspService`-style listings**: the `App` struct listing
  omitted `command_registry`, `policy_ui`, `search_runtime`,
  `lsp_status_cache`, `interactive_terminals`, `pending_turn_submission`,
  `turn_submit_request`, and `file_tree_coordinator`; the `SessionState`
  listing omitted `last_error` (the latched turn failure),
  `working_since`, `running_tool`, `active_turn_id`, `stopped_turn`,
  `user_prompt_queue`, and the git-summary fields. The `UiState` listing
  omitted `tree_focused` and `subagents`.
- **Wrong config filename**: the Configuration Surface section referred to
  `opencode.jsonc`. This repo has no such file — the config files are
  `codegg.jsonc`, `codegg.json`, and `config.json`, and the annotated
  example is `codegg.example.jsonc`.
- **Stale `GitSidebarState` anchor**: it is at `app/state/session.rs:222`,
  not `:134`.

Confirmed accurate, no change needed:
- `TuiTaskKind` (13 variants) and `TuiTaskRegistry`
  (`crates/codegg-tui/src/task_lifecycle.rs:133`), `AsyncUiRequestState`
  (`app/state/async_request.rs:20`), `ComposerMode`
  (`app/state/work_orders.rs:25`), and `Route` (`crates/codegg-tui/src/route.rs:2`).
- `dispatch_tui_command` is `pub(crate) async` with exactly **five**
  `.await` points, all inside the durable-editor arms —
  `EditUndoLatest` / `EditReapplyLatest` / `EditUndo` / `EditReapply` /
  `EditCheckpointList` (`runtime/command_dispatch.rs:2687`, `:2738`,
  `:2792`, `:2846`, `:2898`).
- `EXIT_ARM_WINDOW` is three seconds
  (`crates/codegg-tui/src/app/state/prompt.rs:126`), and the "two deliberate presses" rule
  for `q` and `Ctrl+C` is documented correctly.
- The render-regression count is 111 `#[test]` in
  `crates/codegg-tui/tests/tui_render/tui_render.inc`.
- `FocusManager` is `stack: VecDeque<Box<dyn Component>>`, and `push`
  returns `bool` and refuses a duplicate `DialogType` — the doc's listing is
  now explicit about that, because a hidden second owner is the failure it
  prevents.
- The Invariants & Gotchas section already states the load-bearing rules
  correctly: no working strip and nothing reserved between transcript and
  composer, `Esc` as the mode switch, the composer naming exactly one
  destination, the single directional dispatcher, and the one-time docking
  gesture interception gated on `Component::docks_as_viewer()`.

Verified 2026-10-23 (repository audit corrective C001) against
`crates/codegg-tui/src/app/mod.rs`, `src/mcp/cli.rs`, `crates/codegg-cli/src/main.rs`,
`crates/codegg-tui/tests/tui_render/nested_runtime_command_dispatch.inc`, and the vendored
`tokio` 1.52.3 sources (`runtime/context/runtime.rs`,
`runtime/context/runtime_mt.rs`, `runtime/scheduler/multi_thread/mod.rs`,
`runtime/handle.rs`). Confirmed: `crates/codegg-cli/src/main.rs` declares
`#[tokio::main(flavor = "multi_thread")]`, and that is the runtime the TUI
event loop and `codegg mcp debug` both run on; `context::enter_runtime` is the
only thing that sets `EnterRuntime::Entered`, and `Runtime::enter()` does not
call it — which is why the existing `lsp_doctor` unit tests could not
reproduce the nested-entry panic; `Handle::block_on` and `Runtime::block_on`
both call `enter_runtime` and both panic when the context is already entered;
and `block_in_place` clears the entered flag (`exit_runtime`) around the
closure, so the inner `block_on` re-enters rather than nests. The 21 call
sites are now `tokio::task::block_in_place` waits, and
`scripts/check_no_nested_runtime_block_on.py` fails the build on any
`Handle::block_on` outside one.

### Editor LSP presentation (M006-C)

The editor consumes the daemon-owned `LspDiagnosticsGet` and `LspReadGet`
surfaces. Diagnostics are subscribed to when a document opens, after a
successful save, and on F2. The TUI installs its loss-aware event receiver
before the project subscription, then performs an authoritative
`LspDiagnosticsGet`; the status-free subscription snapshot is only a stream
baseline and can never be shown as `Ready`. F2 opens a bounded list with
severity, message, and source range; the editor also underlines the covered
text with a theme severity color while keeping the gutter marker. This inline
underline is presentation of that same retained Ready snapshot, not another
authority. A `Ready` result replaces the complete current-file set,
including clearing it when empty. `NotReady`, request failure, stream gap,
and transport loss preserve the last complete set and mark it stale where
one exists. Underlines use the existing bounded UTF-16 position conversion,
clip to the line slice already read for the viewport, and refuse an over-budget
line without allocating another row. A gap releases and recreates the
authorized subscription; there is no frontend readiness polling.

F3 requests hover, F4 definition, F5 references, F6 document symbols, and F7
workspace symbol search for the word at the cursor. Results are bounded and
rendered as text. A location is navigable only when it includes the optional
daemon-validated `workspace_relative_path`; the TUI passes that candidate to
the existing `DocumentOpen`, which performs final containment and
`file.read` authorization. Older or outside-workspace locations remain
display-only.

Daemon-backed diagnostics, reads, and completion requests enter the shared
`codegg-client::LspRequestCoordinator`. It collapses equivalent pending
gestures, bounds outstanding work, and drops responses superseded by a newer
gesture or attachment. The TUI still owns the presentation result and applies
its editor-generation, revision, and completion-epoch checks before painting.

The presentation state is bound to session, project, workspace, path, and
editor generation. Semantic-token overlays are accepted only for the same
controller snapshot revision and valid non-overlapping UTF-16 ranges;
unknown token types and malformed/stale results render as plain text. The
TUI retains no document text outside the controller snapshot.

**Semantic refresh is ambient.** The debounced semantic-token refresh
(`commands/editor.rs::service_editor_semantic_refresh` →
`request_editor_semantic_tokens`) never opens or closes an LSP panel: it
waits while `EditorLspState::panel` is `Some` or `read_loading` is set, and
a semantic response (`EditorLspState::apply_semantic_read`) updates semantic
state only, never `panel`, `selected_index` or `preview_candidate`. A
semantic failure never opens a panel either. Explicit reads still open the
read-result panel and report a failure there; `read_opens_panel` keeps that
branch explicit.

**Diagnostics and hover render as plain rows.** `bounded_diagnostic_views`
flattens newlines in a server message to single spaces, so a multi-line
diagnostic stays one row without running its sentences together. Hover text
is rendered through `editor_lsp::hover_lines`, which drops markdown fence and
blank lines and draws one row per content line. `render_lsp_panel` picks a
compact title when the full hint does not fit the popup
(`EditorWidget::lsp_panel_title`), so the close key stays visible at narrow
widths.

### Editor LSP keymap and its degradation contract (M013)

M013 bound Helix's LSP gestures into the M005 leaf tables
(`crates/codegg-tui/src/editor.rs`: `SPACE_LEAVES`, `GOTO_LEAVES`) rather than adding a
second prefix mechanism. `PrefixAction::Effect(EditorPendingEffect)` is a
fourth arm rather than a bool or an `EditorCommand`, because an LSP leaf moves
no cursor and edits no text. (M010's W1 generalized the arm: it was
`PrefixAction::Lsp(EditorLspLeafEffect)` until then, and the effect enum was
LSP-typed because a file picker is not an LSP fact. The arm, the enum and the
pending slot now live in `crates/codegg-tui/src/editor_effect.rs`.)

| Key | Effect |
|---|---|
| `space k` | hover |
| `space s` | document symbols |
| `space f` | open the workspace file browser |
| `space ?` | open the editor's own `:` command palette |
| `space y` | copy every selection |
| `space Y` | copy **only** the primary selection |
| `space p` / `space P` / `space R` | paste after / paste before / replace with the clipboard |
| `space S` | workspace symbols, queried with the token at the cursor |
| `space d` | refresh and open the active-file diagnostics panel |
| `space D` | open the bounded workspace diagnostics view from the project diagnostics pull/stream |
| `space h`, `gr` | references |
| `gd` | definition |
| `gi` | implementation |
| `]d` / `[d` | next / previous active-file diagnostic, cursor moves |
| `gy` | type definition, through the warm-only read surface |
| `space F` | **unavailable**: one project root, and `space f` opens it |
| `space b` | **unavailable**: one document is attached at a time |
| `space j` | **unavailable**: no visited-position history |

| `space c` / `space C` | toggle the line comment / wrap the range in the block pair, using the edited buffer's own grammar tokens; refused, with the extension named, when the syntax declares no token |
| `space '` | **unavailable**: the pickers are not fuzzy, so there is no query to recall |
| `space a` | the **code-action read** — the actions the server would offer at the cursor, each with the diff of its own edit; the panel is the picker |
| `=` | the **format preview** — what the formatter would change, and the change review when it can be applied |
| `space r` | the **rename preview** — what a rename would touch, and the change review when it can be applied |

**The two halves of a leaf run at different authority levels.** The prefix
resolver holds `&mut EditorState` and can decide *what* was asked for; only
the App holds a core client, a task registry and toasts, so it owns *how* the
request runs. The leaf parks its effect on `EditorState::pending_effect` and
`handle_editor_key` drains it on the very next statement. It is one hop, not a
queued channel: a leaf can never leave a request armed, and a document change
discards it — the effect is not LSP state, so an LSP scope change no longer
clears it, but a *document* change does, because an effect aimed at a document
the editor no longer shows is stale.

**The effect enum is editor-level, not LSP-level** (M010). It was
`EditorLspLeafEffect` while the only leaves were LSP reads, which left a file
picker and a clipboard verb with nowhere to live: they are not LSP facts, and
`EditorLspState` is reset wholesale on a scope change, which is the wrong
fate for an effect that is not about the language server at all. The type
moved to `crates/codegg-tui/src/editor_effect.rs` and now carries `Clipboard`,
`YankPrimary`, `OpenFilePicker` and `OpenCommandPalette` beside the reads.

**The file browser is daemon-owned, so the editor's gesture is a *request* for
a root, not a walk.** The listing is resolved from the active tab's canonical
project/workspace binding (ADR-0022, C005); the TUI never walks its own
filesystem, and the local root is only fencing state. So `space f` checks the
binding **before** it opens anything: with no workspace root, or with a root
that has no canonical project/workspace ids, it says so and opens nothing —
a browser that opens empty is a key that appears to do nothing. When the
binding is there, the browser is seeded from the shared tree state, and its
title is a breadcrumb over that state's own root, so it names the root it is
browsing. `App::open_file_picker` is the one place that knows how to seed it,
so `/files` and `space f` cannot disagree.

**The space menu has no dead keys** (M010). Every Helix space glyph is either
bound, bound to `Unavailable` with a reason, or documented as out of scope
with its reason. `space f` used to be a *second* binding of `space s`, which
left the file browser unreachable from the editor route and gave the symbols
panel two names for one request; the reclaim is a binding change, not a
rename, and `CHANGELOG.md` records it under `### Changed`.

**A preview is a read, and — when it is complete — the editor's preview can
apply** (M015, M016). `=` and `space r` reach `LspReadOperation::FormatPreview`
and `LspReadOperation::RenamePreview` — the two operations M013 delivered with
daemon arms and panel renderings and **no key**. They show what would change,
and since M016 a preview that is complete enough carries the **material the
apply path consumes**, so the chord leads to the change review rather than
only to a picture of it. The difference from Helix is deliberate and recorded:
its `=` formats and its `space r` renames.

The apply path is **ADR-0008's, and it is accepted** —
`CoreRequest::LspPreviewApply`, authorized `via_session` + `file.modify`,
applying a digest-bound candidate through the change-review surface or the
model-facing preview-apply tool. The editor reaches it by **carrying** the
candidate: the daemon mints it into the read result, the editor holds it, and
the review's accept builds the one request through `build_apply_request` — the
single place a `CoreRequest::LspPreviewApply` is constructed, which
`scripts/check_tui_editor_apply_path.py` enforces structurally. Nothing is
registered, and no registry is needed: `apply_preview` recomputes the digest
over the request's own patches, so a candidate altered in transit fails the
check.

`=` is a **Normal-mode** chord with no prefix, so it is attributed by the
key-authority guard as one — the count moves. `space r` is a **prefix leaf**,
and it is not a read: the read follows the prompt, so the leaf names the
*step* (`EditorPendingEffect::RenamePrompt`) and the request is issued when
the `:` line is submitted. The new name is collected through the `:` command
line, M008's precedent, rather than through a second input mode; an empty
name and an over-long one are refused before a request is spent on them.

`space a` is the **code-action read**, and it is bound to a read: the server
capability exists, and `LspReadOperation::CodeActionPreview` now asks for it.
The leaf is a *point* operation, so the request carries the cursor's line and
column and the range is zero-width there.

**A code action is a choice, so the panel is the picker.** The read answers
with a *list*, and the editor does not open a review on the first entry: it
would be choosing for the reader. `j`/`k` move the selection (the panel's row
count is the action count), and `Enter` opens the change review on the
**selected** action's candidate — the same carried review M016 built, reached
through a picker instead of through a single preview. `candidate_of` does
*not* lift a code-action candidate out of the payload, which is what keeps the
review from opening before a choice is made.

**The reason an action cannot be applied is per action, not per result.** One
action in a list can be command-only while the one beside it is perfectly
applicable, so a result-wide flag could only say "something was cut" and the
reader would not know which. The reason is therefore carried on the action
itself, and the panel and the `Enter` handler read it through **one** helper
(`code_action_unavailable_reason`) so the two cannot drift apart: the panel
says why in the list, and pressing `Enter` says the same thing in the place
the key was pressed.

**The window follows the selection.** The panel is at most twelve rows tall,
and a server can offer more actions than that. The code-action arm renders a
window of eight that **ends on the selected action**, and the panel's scroll
offset becomes that window's offset rather than the selection's index. This is
the one payload that overrides the panel's standing scroll, and it does so for
a reason the other payloads do not share: here `Enter` applies a *change*, so
an off-screen selection would offer to apply something the reader could not
read. The other pickers in the panel (diagnostics, locations, symbols,
highlights, signature help, rename files) keep the standing behaviour, which
shows the first rows and the marker on the selected one; a selection beyond
the visible rows is invisible in those panels too. That is a **pre-existing**
panel property, inherited rather than introduced, and changing it for the
other payloads is a separate concern with its own milestone.

**One request, many previews.** The alternative shape — summaries first, then a
second request naming the chosen action — has a hazard this shape does not: an
action's *index* is only meaningful for the list the server returned in that
moment, and a second request may return a different list, so the index would
name a different action than the user picked. One request removes the index
entirely, and the candidate is computed from exactly the action that is
shown. The request count is measured, not assumed: the egglsp integration test
reads the fake server's own transcript and asserts that it saw exactly one
`textDocument/codeAction`.

**The preview/apply transition landed, and it was registered before it did.**
M015 recorded the change of meaning while the preview was what a reader
learned; M016 built the bridge, so `=` and `space r` open the change review
on the candidate. The chords do not move, so the change is invisible to
anyone who did not learn the preview — which is why the roadmap, the closure
record and the `CHANGELOG.md` record it, and why the preview panel says
*ready to apply* rather than *not applied*.

**The apply writes to disk, so the editor reloads what it wrote.** The apply
is the daemon's checked path — its checkpoint, its hash revalidation, its
rollback and its LSP re-synchronization — not an editor edit, so the editor's
buffer is not the thing that changed. A clean buffer is reloaded after a
successful apply; a buffer with a draft is **not**, because a reload discards
the local draft and the daemon's dirty-document check is not the editor's:
the editor is a replica, so the daemon can believe a document is clean while
the replica holds edits it has not yet pushed. Discarding those edits to make
the screen tidier would lose work, so the editor keeps them and says the file
changed on disk.

**Degradation is a status row, not a toast.** `EditorPendingEffect::Unavailable`
carries the reason an unavailable leaf cannot act. `gy` is a warm-only read: a
`NotReady` result prints "Language server not ready", an `Ambiguous` result
names the candidate servers, and an `Unsupported` result names the missing
server capability. None falls through to "No results", which would read as a
clean workspace.

**Capital leaves resolve on both terminal conventions.** `PrefixLeaf::glyph`'s
doc always claimed the dispatch reconciled `Char('S')`+`NONE` with
`Char('s')`+`SHIFT`; the lookup gated on `NONE` alone, so `space S` and `space
F` would have been live on one terminal and dead on another. `leaf_lookup_char`
now upper-cases under `SHIFT`, which makes the doc true.

F2–F9 stay in the function-key `match` in `handle_editor_key`, before
`editor_buffer_key` runs, and a leaf is a *second* key after a prefix, so the two
cannot collide. `F9` is mode-split: Insert mode refreshes semantic tokens, while
Normal mode emits `EditorPendingEffect::ToggleBreakpoint` for the daemon-owned
breakpoint toggle (see "Debug panel and `/debug`").

### Completion popup and transactional acceptance (M004)

The popup is drawn **at the cursor**: its left edge is the caret's own
column, and it opens on the row below the caret's line, flipping above only
when there is no room below. It is **content-sized** — the box is as wide as
its widest candidate, not a fixed panel across the middle of the screen — and
it appears **only when the server has something to offer**: a `Ready` answer
with no candidates draws nothing rather than a box saying that there is
nothing.

A candidate that cannot be applied says **why**. The row names the reason
the server gave — `· snippet`, `· needs extra edits`, `· has a server
command`, `· out of range`, `· too large`, `· insert and replace` —
instead of a flat *unavailable*, so a reader can tell a candidate the editor
will not apply from one the server has not finished describing.

The acceptance lands **at the cursor**: the range the server sends is the
range that is applied, resolved against the current snapshot, so the text
changes on the caret's own line at the caret's own word. The `[editor]`
section of the editor configuration carries `completion-popup`, and with it
set to `false` no completion request is made at all.

The completion popup consumes the M003 `LspCompletionGet` surface and
nothing else. The trigger is `F8` (claimed inside `handle_editor_key` in
**both** modes, so it never falls through to the global bindings) and
`:complete` from Normal mode; terminals that cannot send `F8` always have
the command spelling. `F8` is spoken for here — the Insert-mode syntax-highlight
retry is `F9`, because a highlight refresh that silently took `F8` would
make completion unreachable from a terminal that can send function keys. While open, the popup owns exactly `Up`/`Down`
(`j`/`k` only in Normal mode, where they are navigation rather than text),
`Enter`, and `Esc`; every other key dismisses first and processes normally,
so a keystroke is never both typed and interpreted as popup input. `Esc`
dismisses and preserves the editing mode — it never quits the editor — and
a re-trigger supersedes the in-flight request by request id.

The debounced Insert-completion path schedules the same request after a
200 ms quiet interval following a document-changing edit; a newer edit resets
the deadline. It is a request schedule, not an accept path. The due timer is
serviced by the event-loop timed pump, which wakes while a schedule is pending
without requiring another keypress, then calls the existing
`start_editor_completion` path. Explicit `F8`, Insert `Ctrl-x`, and
`:complete` supersede the idle schedule. Mode/route/document changes cancel it.
The reply remains advisory and no candidate is inserted on arrival.

The selection is advisory until acceptance. `Enter` re-validates scope,
generation, attachment identity, and revision against the current state,
resolves the DTO's UTF-16 range against the current snapshot, and submits
the single forward/inverse pair through the shared `submit_edit` path: one
controller edit, one undo unit, redo replays the forward text. Non-applicable
candidates, identity mismatches, stale revisions, lost writer leases, and
unresolvable ranges are refused with a notice and change nothing. The popup
clears on edit, undo/redo, save, reload, resync, close, detach, tab switch,
and reconnect; a late, superseded, or wrong-scope answer drops in the state
guard and never paints. Untrusted labels, details, and error strings render
as sanitized literal spans, and the popup hides (keys still live) on
terminals too narrow to fit it.

C003 status and fencing corrections (`crates/codegg-tui/src/editor_completion.rs`).
Identity binding is split from status-specific revision policy: the
document id is verified for every status, but only `Ready` requires the
exact requested revision (plus a consistent sync witness when present).
`NotReady` keeps its constructor placeholder revision and `Stale` its
newer daemon-current echo — both render their typed states instead of the
generic revision Error. Every non-ready answer is disarmed (candidates
cleared), so a hostile or malformed peer can never smuggle suggestions
into a warming/stale/unsynced/unsupported popup, and a malformed Ready
(wrong revision, inconsistent witness) is an Error, never actionable.

Request fencing is a process-lifetime epoch, not just a counter: every
path that resets the request id (`clear`, `reset_for_scope`) bumps
`epoch`, and completions carry the epoch they were issued under
(`TuiCommand::EditorCompletionFinished.completion_epoch`). A queued
pre-reset answer can never satisfy a post-reset request even when scope
and request id coincide — the exact shape a reconnect leaves behind,
since reconnect clears completion without touching generation or scope.
Telemetry exposes counts only; no result contents, paths, or source text
are logged.

C003 trigger budget (`crates/codegg-document`). The F8 cursor resolves
through `utf16_column_bounded`, which walks borrowed rope chunks with a
32 KiB prefix cap matching the C002 line-render budget — no prefix
materialization, exact surrogate-pair counting. Past the budget F8
refuses visibly ("Line too long for completion at this position") rather
than sending a truncated or wrong UTF-16 cursor; ordinary lines resolve
exactly as before.

### Semantic token fidelity (C001)

Structural validation (`crates/codegg-tui/src/editor_lsp.rs::validate_semantic_tokens`)
is separated from style mapping (`crates/codegg-tui/src/components/editor.rs::token_style`)
and bounded drawing (`line_spans`). The frontend received-token cap is
`MAX_EDITOR_SEMANTIC_TOKENS`, which mirrors the protocol maximum
`MAX_LSP_SEMANTIC_TOKENS` (1000); the 100-item `MAX_EDITOR_READ_ITEMS` cap
applies only to read-panel item lists. Responses with 101/500/1000 valid
tokens highlight normally; only a response exceeding 1000 fails closed as a
whole.

Well-formed unknown token types (including ordinary `variable`,
`parameter`, `property`, and `namespace`) are accepted structurally and
render as plain text while valid neighbors keep their themed styles.
Malformed spans (zero length, out-of-range line, split surrogate,
out-of-range UTF-16, empty/inverted byte range, overlap, oversized line)
are dropped individually without shifting later absolute offsets; only the
over-cap case rejects the whole response. The daemon `truncated` flag is
preserved in `EditorLspState::semantic_truncated`, and any local drop,
whole-response rejection, or daemon truncation sets
`semantic_incomplete` and shows `highlighting truncated` / `highlighting
partial` in the status row. A truncated result is never represented as
complete coverage. A `Ready` with zero tokens is a valid empty highlight
(`revision=Some`, both flags false), never `NotReady`.

Supported classes map through `Theme` slots (keyword→primary bold,
string→success, number→warning, comment→muted italic,
function/method/macro→secondary, type/class/enum/struct/interface/
typeParameter/namespace→primary, variable/parameter/property and other
standard kinds→foreground) so highlighting stays legible on dark and light
themes; patching preserves the current-line background and diagnostic
gutter. Local edit, undo, redo, reload, resync, save, attachment switch,
and reconnect clear stale semantic state via `clear_semantic`; late
completions after any of those are discarded by generation, scope, and
snapshot-revision checks with no server calls on the render path.

### Bounded rendering and tree scheduling (C002)

Per-frame editor work is bounded in input bytes, not output rows.
`MAX_RENDER_LINE_BYTES` (32 KiB) caps source bytes examined for one visible
logical line; `MAX_FRAME_SOURCE_BYTES` (256 KiB) caps the frame total across
`render_text` and `longest_visible_width` together. `line_content_end`
inspects at most the last two bytes for a terminator instead of reading the
line; `line_slice`/`line_spans` read at most the 32 KiB prefix window;
`display_column`/`offset_at_column`/`resolve_viewport` saturate at the window
instead of scanning a multi-megabyte line. `measure_frame_cost` mirrors the
render loop exactly so tests assert deterministic budgets rather than
wall-clock time.

M005 leaves that bound in place and tightens it. `measure_frame_cost`'s
accounting is unchanged — a row is still charged its `MAX_RENDER_LINE_BYTES`
prefix against the frame budget — while the bytes actually read fall: the
horizontal clamp is measured once per `(revision, first line, height, width)`
rather than once per frame, and a row's read is its column window's bytes
rather than its line's. A cursor at the far end of a multi-megabyte line still
costs a bounded prefix; it is now a smaller one, and it is read once.

A line past the per-line budget renders its prefix as plain text (no
per-token spans, which would cost the whole line) with a warning-styled
`…[too long]` row suffix; rows past the frame budget render as the marker
alone with zero content bytes read. The status row adds `line too long —
showing prefix` when the cursor line or cursor column is past the window, so
a truncated frame is never presented as complete. Cursor and selection byte
offsets stay exact; horizontal motion past the prefix clamps to the prefix
end. Ordinary short lines render exactly as before.

The tree walk counts *examined* entries independently of retained nodes
(`MAX_TREE_EXAMINED` 100,000 vs `MAX_TREE_NODES` 4096): ignored, symlink,
special, unreadable, and iterator-error entries consume the examined budget
while retaining nothing, and the truncation reason names which budget fired.
Iterator `Err`s are counted via `account_one_entry` (C004): the old
`entries.flatten()` silently dropped errors without counting work or checking
cancellation, letting an error flood bypass both bounds. `TreeListing`
carries the examined count as result metadata.

**Depth is a window, not a navigation limit.** `MAX_LISTING_DEPTH` is 3,
single-sourced into the TUI as `MAX_TREE_DEPTH`. One listing is scoped:
`WorkspaceDirectoryList` carries a `prefix`, and `l` re-walks the selected
directory as a new root, so a three-level embed bounds one response rather
than the workspace. It was 12, and the deep embed made the *wrong* budget
bind. The wire enforcer keeps the longest **top-level prefix** that fits
512 KiB, so one directory with a deep subtree monopolises the budget and
every sibling root is trimmed away — measured on a 75,956-entry repository
at depth 12, that left exactly **one** root node, and `/files` rendered a
single unselectable row with no second row to move to. Raising
`MAX_TREE_NODES` does not fix it (65,536 nodes still yielded 4 roots): the
binding constraint was bytes, not node count. At depth 3 the same repository
retains all 37 roots in 290 KiB. `LISTING_IGNORED_DIRS` also gained
`.codegg` — this application's own per-project runtime state, 21,482 entries
in a CodeGG checkout and, being second alphabetically, a consumer of the
entire retained-node budget before any source directory was walked. The other
walkers here (`python_script::snapshot`, `python_script::executor`,
`research::sources::local_repo`) already skipped it; the list had drifted.

C004 single-flight admission (`crates/codegg-tui/src/file_tree_coordinator.rs`): at most
one blocking scan executes (global cap 1, preferred per plan), with at most
one coalesced latest-only pending intent. The permit is held from event-loop
`try_admit` until the blocking work's completion arrives; aborting the async
waiter never frees capacity early, so the old "one live task" registry count
(which counted waiters, not workers) is replaced by instrumentation
(`running`/`peak_running`) proving peak actual workers ≤ 1 across 100
superseding rebuilds. A rebuild arriving while a scan is active supersedes
intent immediately (generation bump + cancel flag) but spawns nothing and
aborts nothing; the active scan drains as one accounted, finite-budget prior
operation, then the pending latest runs. The newest request shows an explicit
`Waiting` state ("waiting for prior scan…") while the prior scan drains; the
event loop stays responsive. Every scan is fenced to
request/generation/project/tab/root and revalidated before the delayed scan
and again before display, so late A after a switch to B never renders and
`/files` shares the one guarded state. A stale completion never cancels the
current request (that would strand the queued intent). Shutdown signals the
flag once, drops the queue, force-clears admission, aborts waiters, and
reports a bounded policy: a worker stuck in a kernel syscall is not joined
and no deadline is claimed; its `RunningGuard` still releases on exit and its
late completion mismatches and is discarded. Diagnostics (`diagnostics()`)
expose counts only, never paths. Walks run on `spawn_blocking` inside a
generation-scoped async task; the blocking scan checks a cooperative flag on
every entry, superseded by `begin_rebuild`, `reset_for_project`, and
`prepare_shutdown`, so a superseded scan exits within one *completed* entry —
not a wall-clock bound, since one syscall cannot be preempted. Stale
completions are still refused by generation/root/request. With no command
channel the UI reports an explicit error instead of requesting synchronously
on the event loop.

C005 daemon-owned listing (ADR-0022, accepted): the TUI no longer walks at
all. `crates/codegg-tui/src/commands/file_tree.rs` sends `WorkspaceDirectoryList` with
the tab's project/workspace binding over the attached core client; the
daemon resolves its canonical root, verifies the project/workspace binding,
validates the prefix, and runs the single shared walk
(`src/directory_listing.rs`, extracted verbatim from the TUI walker) on a
`spawn_blocking` worker under a per-daemon single-flight semaphore.
Contended scans answer `busy`; the permit is held from admission until the
blocking walk completes. The wire response echoes `workspace_id`/`prefix`
and carries inert nested entries plus `truncated`/`truncated_reason`/
`examined`/`status`; responses over the 512 KiB serialized cap are trimmed
from trailing top-level nodes with an explicit reason. TUI-side single
flight is unchanged (one round-trip in flight, latest-only pending,
`Waiting`, generation/root/request fencing) with one addition: the echoed
daemon workspace identity must match the request before anything renders,
and failures arrive as `FileTreeFailed` with no local fallback in any mode.
`local_walk_root` remains only as the retired client-side refusal point
(kept with its tests, never called on a listing path); the new invariant
is enforced by `scripts/check_daemon_listing_authority.py`, which rejects
`read_dir`/`build_tree*`/`local_walk_root` on the listing path outside the
two walker homes. The background `@`-mention indexer in `tui/app/mod.rs`
(`index_files_sync`) is a separate client-side index explicitly deferred
by the C005 plan, not covered by that guard.

C005 flush fix: hitting a walk bound previously `return`ed out of the walk
before the retained-entry flush loops, so a node-budget truncation always
presented an empty tree alongside its (correct) reason. Bound hits now
`break` to the flush, keeping everything retained up to the bound with the
explicit reason. Pre-set cancellation still returns empty; mid-walk cancel
keeps retained-so-far as a truncated listing rather than blanking it.

C006 worker-owned admission and full-response cap (post-C005 corrective):
the daemon's single-flight `OwnedSemaphorePermit` is moved into the
`spawn_blocking` closure, so aborting the async waiter cannot free a
scanner that is still alive — the permit releases only when the blocking
closure exits, including error and panic unwind. Contention still answers
`busy`; abnormal exits surface sanitized `unavailable`. Actual worker
entry/exit is instrumented per daemon (`DirectoryListingProbe`:
`active`/`peak` counters plus a test-only blocking gate; production
installs no gate). The 512 KiB cap is enforced on the complete serialized
`CoreResponse::WorkspaceDirectoryList` (discriminator + `workspace_id` /
`prefix` + `status` + `examined` + combined walker/wire truncation reason
+ retained nodes) via the same `serde_json` serializer the socket/stdio
transports use — never a nodes-only estimate. Trimming removes trailing
whole top-level nodes in prefix order, down to zero retained roots if even
the last nested root cannot fit; an all-roots-removed `Ready` carries
`truncated=true` with a bounded wire reason and is visibly distinct from a
genuinely empty `Ready`. If even that cannot fit, the daemon fails closed
to `unavailable` (then a bounded `Error`), never an oversize payload. The
enforcer binary-searches the longest fitting prefix in `O(log n)` full
serializations, never `O(n)` pops. ADR-0022 Option B is unchanged; its
acceptance-date provenance is marked unverified (see its C006 note).

### The connection dialog's model pane is per-connection

`/connections` fetches a catalog for exactly one connection at a time, so
which connection the pane belongs to is part of the contract, not a detail.

`start_selection_refresh` resolved the focus only from an existing
`SessionSelectionDto::Selected`. A session with nothing bound therefore
rendered an empty model pane — and because the pane is the only way to bind
one, that is a closed loop: no models to pick, so nothing to bind, so still
no models. Focus now falls back to an `active` connection, then to the first
row, and `SessionSelectionRefresh { focus_connection_id }` carries the
user's highlight across the fetch.

The highlight arm matters for correctness, not just freshness. `Up`/`Down`
emit `TuiMsg::ConnectionFocusChanged`, which re-drives the refresh for the
newly highlighted row; without it the dialog kept the previous connection's
models on screen while `pending_update` paired them with the newly
highlighted connection, so Enter would have bound one connection's model to
another connection.

**The pane's `catalog_revision` must be the daemon's, never a local
placeholder.** `fetch_models` used to discard the `catalog_revision` the daemon
returned and mint a literal `"0"` for every row. `pending_update` forwards that
value verbatim as `expected_catalog_revision`, and `update_selection` compares
it against `catalog_revision_for(current revision)`, so the bind failed with
`selection_catalog_stale` every single time — the dialog could list a
connection's models and still never bind one. The value was manufactured
locally rather than observed as stale, so no refresh (`r`) and no daemon
restart could change the outcome. Guarded by
`fetched_models_carry_the_daemons_catalog_revision`.

Model navigation is `Tab`/`BackTab` (`move_model`), while `Up`/`Down` move the
connection highlight.

Re-verified 2026-10-25 against `crates/codegg-tui/src/command_route.rs` (`route_for`,
`scope_for`, `command_execute`, `send_command`, `unwrap_inner_response`),
`crates/codegg-tui/src/app/prompt_turn.rs:36`, `:71` and `:116`, `crates/codegg-tui/src/app/commands.rs`,
`crates/codegg-tui/src/command.rs` and `crates/codegg-core/src/command_catalog.rs`: the
three `/`-recognition sites are the three questions they are documented as,
and the cached built-in rows and `BuiltinSlashAction` variants are unchanged
from `origin/main` (`cb4ceed9d`).

Re-verified 2026-11-29 for CSC M003 against `crates/codegg-core/src/command_catalog.rs`,
`crates/codegg-tui/src/app/state/observe.rs`, and the TUI observer tests: the documented
family forms match the catalog, and `is_observer_allowed_command` checks folded commands
by form. `read_only_policy_blocks_every_control_family` and
`observer_insert_routes_to_chat_with_zero_control_requests` cover allowed chat forms,
blocked shell/terminal/plugin mutations, and observer text routing without turn control.

Re-verified 2026-12-03 against `crates/codegg-tui/src/input.rs`,
`crates/codegg-tui/src/app/mod.rs`, `crates/codegg-tui/src/app/state/file_tree.rs`,
`crates/codegg-tui/src/components/messages.rs`, and
`crates/codegg-tui/src/components/messages/layout.rs`: the default `Ctrl+Alt+D`
spelling is absent, `OpenDiff` dispatch is inert, tree indentation clamps row depth
relative to its scope, and transcript click resolution checks part-row ranges after
excluding rendered search chrome.

Re-verified 2026-12-03 against `crates/codegg-tui/src/layout.rs` (`FrameClaims`,
`plan_frame`, and `FramePlan`), `crates/codegg-tui/src/app/render.rs` (toast
painting), `crates/codegg-tui/src/components/dialogs/agents.rs` (description-column
bounds), `crates/codegg-tui/src/components/component/focus.rs` (modal component
authority), and `crates/codegg-tui/src/app/mod.rs` (`dock_target`): banner
placement, transcript floor, width limits, and queue docking match the contract.
Hint-row fitting was checked against `crates/codegg-tui/src/app/mod.rs`
(`hint_line::fit_parts`).

Re-verified 2026-12-04 against `crates/codegg-tui/src/panels/hosted.rs`
(`PanelBody`, `PlaceholderState::Cannot`), `crates/codegg-tui/src/components/toast.rs`
(`ToastManager::add`, `ToastOrigin::caller`), `crates/codegg-tui/src/layout.rs`
(`TuiLayout::plan_frame`, `FramePlan::toast`) and `crates/codegg-tui/src/app/render.rs`
(the `plan.toast` painting): the hosted panel body states, the toast identity rule
and the toast-strip placement match the code.

Checked 2026-12-04 against `crates/codegg-tui/src/command_route.rs`
(`scope_for`) and `src/core/daemon_commands.rs` (`command_workspace_root`,
`CommandWorkspaceRoot`, `workspace_binding_refusal`,
`REFUSAL_WORKSPACE_UNRESOLVED`): the sessionless command scope, the attached
session's precedence, the logged tab mismatch and the daemon's refusal of an
unbound or unresolvable workspace match the code.

Checked 2026-12-04 for the workspace-owned terminal routing against
`crates/codegg-tui/src/commands/interactive_terminal.rs::resolve_terminal_workspace`,
`crates/codegg-tui/src/app/project_session.rs::App::project_execution_context`,
`crates/codegg-protocol/src/interactive_process.rs::InteractiveProcessCreateRequest`,
and `src/core/daemon.rs::interactive_execution_context`: an attached session's
workspace binding stays authoritative, the active project tab's daemon-assigned
workspace ID is used when no session is attached, and a missing canonical identity
is refused rather than derived from a path or process cwd.

Checked 2026-12-04 for the session panel vitals and ordered sections against
`App::build_status_summary` and `App::build_session_vitals` in
`crates/codegg-tui/src/app/render.rs`; `context_percentage`,
`SessionVitals::paint`, and `SESSION_VITALS_ROW_BUDGET` in
`crates/codegg-tui/src/components/session_vitals.rs`; `SPECS` and
`SessionPanelSelection` in `crates/codegg-tui/src/components/session_sections.rs`;
and `SidebarWidget::content_lines` / `render_with_title` in
`crates/codegg-tui/src/components/sidebar.rs`. The startup seam is in
`App::with_config` and `App::apply_persisted_preferences` in
`crates/codegg-tui/src/app/mod.rs`.

Verified 2026-12-04 for the accepted-run-survives-the-TUI wording against the
final C006 receipt at
`plans/closure/sessionless-workspace-authority-corrective/receipts/c006-20261204T151715Z-8869/`
and its closure record `plans/closure/sessionless-workspace-authority-corrective/006-status.md`.
The receipt records the same turn accepted before the close, completing while no
TUI was attached, and completing after the reopen, with a durable transcript row
persisted during the closed interval.

Checked 2026-12-04 for the one-close-key contract against
`crates/codegg-tui/src/components/component.rs::DialogEscDisposition`,
`crates/codegg-tui/src/app/mod.rs::App::handle_dialog_key`,
`crates/codegg-tui/src/components/dialogs/question.rs::QuestionDialog::handle_key`
(with `escape_submits_the_explicit_decline_outcome`),
`crates/codegg-tui/src/components/dialogs/permission.rs::PermissionDialog::handle_key`,
and `crates/codegg-tui/src/components/list_filter.rs::ListFilter::handle_key`. The two live
authorization receipts at 150x45 and 240x45 are still outstanding and are recorded as open
in `plans/closure/tui-absence-and-box-behaviour-corrective/002-status.md`.

Verified 2026-12-04 for the P002 Session panel sections against
`crates/codegg-tui/src/commands/mcp_sidebar.rs::refresh_for_session` and
`crates/codegg-tui/src/commands/skills_sidebar.rs::refresh_for_binding`,
`catalogue_from_response` and `apply_skills_catalogue_loaded`,
`crates/codegg-tui/src/components/sidebar.rs::set_mcp_servers`,
`set_skills_catalogue`, `skills_catalogue_read_is_for_binding`,
`begin_skills_catalogue_read` and `apply_skills_catalogue_read`, the
`MAX_SIDEBAR_MCP_ROWS` and `MAX_SIDEBAR_SKILL_ROWS` bounds, the daemon handler
`src/core/daemon_reads.rs::handle_skill_catalogue_request` with
`build_skill_catalogue`, and the `skill_catalogue_list` and
`mcp_servers_get` descriptors in
`crates/codegg-core/src/authorization/policy.rs`. The Skills section reads the
daemon's skill catalogue; the agent asset snapshot is not its source.

Checked 2026-12-04 for the section editor wording against
`crates/codegg-tui/src/components/dialogs/session_panel_sections.rs::SessionPanelSectionsDialog`
(`handle_key`, `dialog_esc_disposition`, `toggle_highlighted`,
`move_highlighted`), the `Dialog::SessionPanelSections` and
`DialogType::SessionPanelSections` variants in
`crates/codegg-tui/src/app/types.rs` and
`crates/codegg-tui/src/components/component.rs`,
`crates/codegg-tui/src/components/list_filter.rs::ListFilter::handle_key`,
`crates/codegg-tui/src/components/session_sections.rs::SPECS`, and
`crates/codegg-tui/src/panels/session.rs::SessionPanel::composer_hints`.
`App::dock_target` has no arm for the editor, so it is a modal box.

Re-verified 2026-12-04 for the snippet milestone: checked `crates/codegg-tui/src/components/dialogs/snippet.rs::SnippetDialog` and `SnippetListState`, `crates/codegg-tui/src/commands/snippet.rs::SnippetIntent` and `insert_body`, `crates/codegg-tui/src/components/session_sections.rs::SectionId` and `SPECS`, `crates/codegg-tui/src/components/sidebar.rs::set_sections` and `set_snippets_unavailable`, and `crates/codegg-tui/src/panels/session.rs::PanelKey::Intent`. The daemon-side request and response variants for the snippet corpus are still in flight and are not described here. Checked 2026-12-05 against `SidebarWidget::toggle_focused`, `activate_focused`, `focus_at` and `SidebarSnippetState`; `App::dispatch_sidebar_activation`, `on_click` — whose `ClickTarget::Sidebar` arm focuses through `focus_at`, so a click resolves the row it landed on and needs no preceding move —, `argument_source_rows`, `handle_slash_enter` and `accept_completion`; `SessionPanel::handle_key`; `SnippetDialog::handle_key`, `deletion_lines` and `paint_state`; and `apply_snippets_loaded`, `resolve_title`, `apply_resolution`, `insert_body` and `apply_write_finished`. Regression tests cover shared keyboard/pointer insertion, the list states, completion bounds and conflict re-listing.

Re-verified 2026-12-05 for the sessionless git-probe trigger: read `crates/codegg-tui/src/app/mod.rs::ensure_tui_cmd_channel`, `App::arm_startup_work`, `App::reissue_pending_startup_work` and the `pending_startup_work` field, `crates/codegg-tui/src/runtime/event_loop.rs::run_event_loop`, `crates/codegg-tui/src/commands/git_sidebar.rs::start_refresh_git_sidebar`, `crates/codegg-tui/src/app/project_session.rs::active_workspace_root`, and the shared-channel readers `crates/codegg-tui/src/commands/snippet.rs::apply_sidebar_list` and `crates/codegg-tui/src/commands/project_init.rs::recv_matching`.

Checked 2026-12-05 for Session panel vitals arithmetic, MCP list sharing and
section ordering against `App::build_session_vitals` and
`completed_turn_metrics_convert_projection_milliseconds_to_seconds` — since
renamed `turn_completed_projection_envelope_populates_session_vitals`, which
drives the reducer and then the same renderer — in
`crates/codegg-tui/src/app/render.rs`, `SessionVitals::paint` in
`crates/codegg-tui/src/components/session_vitals.rs`,
`SidebarWidget::mcp_server_list` and `McpDialog::set_server_list`, and
`SessionPanelSectionsDialog::move_highlighted` plus
`uppercase_j_and_k_reorder_within_the_selected_sections`. The cache, speed,
availability and flat selected-list descriptions follow those implementations.

Verified the notification-policy additions on 2026-12-10 against the owner-supplied criteria; checked the existing manifest and guard references in `docs/toast-disposition.toml` and `scripts/check_toast_disposition.py`.

Checked 2026-12-05 for transcript-load guards and graceful shutdown against
`crates/codegg-tui/src/commands/sessions.rs::start_load_session_messages`,
`apply_session_messages_loaded`, `client_driven_load_for_an_inactive_session_is_ignored`,
`client_driven_load_records_the_caller_session_id_in_its_request`,
`crates/codegg-tui/src/app/mod.rs::App::prepare_shutdown`, and
`crates/codegg-tui/src/lib.rs::prepare_shutdown_does_not_issue_core_requests_for_a_running_turn`.

Verified 2026-12-14 the observer binding, snapshot-before-replay, cursor-resume fallback,
sequence-gap resync and revocation cleanup against
`crates/codegg-tui/src/commands/observe.rs` (`resume_observe`, `apply_observe_resumed`,
`after_observer_projection_event`, `reconnect_without_a_bound_local_base_falls_back_to_fresh_subscribe`,
`valid_bound_base_uses_cursor_resume`, `replay_completion_installs_snapshot_before_folding_events`,
`resumed_snapshot_rejects_project_and_session_binding_mismatches`,
`authorization_revocation_clears_observer_state_without_evicting_primary`,
`projection_sequence_gap_triggers_resync_and_fresh_subscribe`), and
`crates/codegg-tui/src/app/state/projection_client.rs::observer_cleanup_preserves_the_primary_subscription`.
Verified viewport ownership and observer-only header/content against
`crates/codegg-tui/src/app/render.rs` (`App::viewport_owner`, `App::render_observed_session`,
`observer_view_replaces_change_review_and_subagent_viewports`) and
`crates/codegg-tui/tests/tui_render/tui_render.inc`
(`observer_lifecycle_status_is_visible_on_each_route`,
`observer_status_survives_workspace_without_dashboard_and_early_returns`).

Checked 2026-12-15 for S006: `commands/agents.rs::refresh_assets_for_session`,
`commands/sessions.rs::{dispatch_share, dispatch_unshare, dispatch_export}`,
`commands/shell.rs::{handle_shell_include, handle_deferred_shell_include, submit_shell_ask_standalone}`,
`commands/run_rerun.rs::{start_test_run_history, apply_test_run_history_loaded, start_run_rerun, create_locator_and_rerun}`,
`commands/goals.rs::{start_goal_show, apply_goal_operation_finished}`,
`components/dialogs/test_run_history.rs`, `scripts/check_no_session_named_refusals.py`, and
`docs/refusal-disposition.toml`.

Verified 2026-12-16 for `/retry`, stopped/failed turn state, and failed-child
notices against `crates/codegg-core/src/command_catalog.rs`,
`crates/codegg-protocol/src/core.rs::CoreRequest::SessionRetry`,
`src/core/daemon_turns.rs` (the retry admission, recorded-model fallback, and
refusal codes), `src/core/daemon_commands.rs` (the `retry` command form),
`crates/codegg-core/src/session_control.rs` (`latest_failed_turn_receipt`),
`crates/codegg-tui/src/commands/turn_control.rs` (`retry`,
`apply_retry_result`, and `retry_tests`),
`crates/codegg-tui/src/app/mod.rs::llm_buffer_key_hints`, and
`src/agent/job_notification_recovery.rs`.

Verified 2026-12-16 for truthful model display and `/models` favorites
against `crates/codegg-tui/src/app/state/agent.rs::DurableModelSelection`,
`crates/codegg-tui/src/app/mod.rs` (`reconcile_durable_selection`,
`reconcile_stored_durable_selection`, `clear_durable_selection_for_session`,
`set_models`, `set_session_with_workspace_root`, `toggle_model_favorite`,
`apply_model_favorites_loaded`, `apply_model_favorites_set_finished`),
`crates/codegg-tui/src/runtime/command_dispatch.rs`
(`SessionSelectionLoaded`, `ModelFavoritesLoad`/`Loaded`/`Set`),
`crates/codegg-tui/src/components/dialogs/model.rs`
(`resolve_durable_catalog_entry`, `runtime_identity_label`, `favorite_section`,
`select_model_extras`, `handle_key`, `toggle_selected_favorite`,
`toggle_header_collapse`, `cycle_favorite`, `cycle_reasoning_shortcut`,
`cycle_all_models`), `crates/codegg-core/src/approval.rs::ModelFavoriteStore`,
`crates/codegg-protocol/src/core.rs::{ModelFavoriteDto,
CoreResponse::ModelFavorites, CoreRequest::ModelFavoritesGet,
CoreRequest::ModelFavoritesSet}`, `src/core/daemon_ops.rs`,
`scripts/check_model_select_convergence.py`, and
`crates/codegg-tui/tests/tui_render/tui_model_selection_persist.inc`.

Verified 2026-12-16 for shared runtime-preference revisions against
`crates/codegg-core/src/approval.rs::RuntimePreferenceStore`,
`crates/codegg-tui/src/app/mod.rs::adopt_runtime_preference_revision`,
`crates/codegg-tui/src/commands/reasoning.rs::{apply_preference_updated,apply_preference_loaded}`,
`crates/codegg-tui/src/commands/policy.rs::{apply_snapshot_loaded,apply_policy_updated}`,
`crates/codegg-tui/src/commands/work_orders.rs::{apply_task_model_prefetched,apply_sheet_prefetched,apply_task_model_pref_saved}`,
`crates/codegg-tui/src/app/commands.rs::TuiCommand::TaskModelPrefSaved`, and
`crates/codegg-tui/src/runtime/command_dispatch.rs`.

Verified 2026-12-18 for the dialog identity map against
`crates/codegg-tui/src/dialog_map.rs` (`dialog_map!`, `DialogType::dock_target`,
both `From` conversions), `crates/codegg-tui/src/app/types.rs::Dialog::is_open`,
`crates/codegg-tui/src/components/component.rs::DialogType`,
`crates/codegg-tui/src/components/dialogs/help.rs::HelpRoute`,
`crates/codegg-tui/src/components/dialogs/info.rs::InfoDialog::dialog_type_for_info_type`,
`crates/codegg-tui/src/app/mod.rs::App::dock_target`,
`crates/codegg-tui/src/commands/panels.rs::control_and_team_mount_their_own_docking_panels`,
and `crates/codegg-tui/src/components/component/focus.rs::active_dialog_type_follows_the_stack_for_distinct_panel_identities`.

Checked 2026-12-19 the RP001 repositories panel against
`crates/codegg-tui/src/components/dialogs/repos.rs::{ReposDialog,docks_as_viewer,activity_bubble_color,handle_browse_key,handle_new_session_key,handle_directory_key}`,
`crates/codegg-tui/src/commands/repos.rs::{quick_switch,is_quick_switch_label,activate_session}`,
`crates/codegg-tui/src/app/state/repos.rs::{ReposConfigDefaults,resolve_default_project_id}`,
`crates/codegg-tui/src/app/input.rs::TuiMsg::CloseDialog`,
`crates/codegg-tui/src/app/mod.rs::App::set_session_with_workspace_root`,
`crates/codegg-tui/src/components/dialogs/confirm.rs`,
`crates/codegg-protocol/src/core.rs::{CoreRequest::ReposPanelQuery,CoreRequest::ReposPinToggle,CoreRequest::ReposProjectRemove,CoreRequest::ReposDirectoryList,CoreRequest::ReposDirectoryCreate,CoreRequest::ReposNewSessionOptions,CoreRequest::ReposNewSessionStart}`,
`crates/codegg-protocol/src/dto.rs::{REPOS_PIN_LABELS,ReposPanelSnapshotDto}`,
`src/core/daemon_repos.rs::{handle_repos_request,repos_panel_snapshot,repo_label_for_root,MAX_REPOS_DIRECTORY_ENTRIES,MAX_REPOS_DIRECTORY_PATH_BYTES,MAX_REPOS_DIRECTORY_NAME_BYTES,MAX_REPOS_PANEL_SESSIONS}`,
`src/core/repos_activity.rs::{ReposActivityRegistry,observe,snapshot}`,
`crates/codegg-core/src/project_catalog.rs::{remove_project_for_panel,restore_project_for_panel}`,
`crates/codegg-config/src/schema.rs::ReposConfig`,
`crates/codegg-tui/src/dialog_map.rs` and `crates/codegg-tui/src/panels/mod.rs::SidePanelId::Repos`.
The `Dialog` and `DialogType` variant lists were re-read from
`crates/codegg-tui/src/app/types.rs` (60 variants) and
`crates/codegg-tui/src/components/component.rs` (60 variants) to include `Repos`.

Checked 2026-12-19 the RP002 temporary panel toggles and focus view against
`crates/codegg-tui/src/panels/mod.rs::{SidePanelHost::layout_map,SidePanelHost::persisted_panel_at,SidePanelHost::toggle_left_repos,SidePanelHost::toggle_right_session,SidePanelHost::toggle_focus_view,SidePanelHost::settle_temporary_layout,FocusViewSnapshot,SidePanelId::is_bespoke}`,
`crates/codegg-tui/src/commands/panels.rs::{toggle_left_repos,toggle_right_session,toggle_focus_view,move_manager_panel,set_panel_placement,cycle_panel_placement,materialize_hosted_panel,open_panel_box}`,
`crates/codegg-tui/src/input.rs::{ActionKey::ToggleLeftRepos,ActionKey::ToggleRightSession,ActionKey::ToggleFocusView,is_normal_only,default_bindings_internal,vim_bindings_internal,insert_panel_direction_bindings,default_help_entries}`,
`crates/codegg-tui/src/app/mod.rs::{App::main_composer_normal_context,App::composer_input_mode,App::composer_holds_keyboard}`,
`crates/codegg-tui/src/commands/editor.rs` (local `[`/`]` arms),
`crates/codegg-tui/src/commands/editor_tests.rs::panel_toggle_keys_do_not_steal_the_editor_route_bindings`,
`crates/codegg-tui/src/components/dialogs/panel_manager.rs::the_list_shows_the_full_panels_and_folds_the_detail_views`,
and the render tests in `crates/codegg-tui/tests/tui_render/tui_panel_placement.inc`
(`the_manager_lists_and_selects_repos`, `the_repos_command_opens_the_repos_box_and_docks_to_left_and_bottom`,
`left_repos_toggle_shows_repos_and_restores_files_and_hidden_left_edges`,
`right_session_toggle_restores_another_panel_and_no_right_panel`,
`focus_view_hides_every_panel_and_restores_the_frame`,
`brackets_and_backslash_are_text_while_composing`,
`focused_panel_and_modal_own_the_panel_toggle_keys`) and
`crates/codegg-tui/tests/tui_render/tui_panel_docking.inc::every_viewer_box_docks_from_the_one_shared_gesture`.
The bespoke/hosted split was re-read from `SidePanelId::is_bespoke` (4 bespoke, 31 hosted of `SidePanelId::ALL`).

Checked 2026-12-20 for RP003 WP-A `/ssh`: `Component::handles_tab` in
`crates/codegg-tui/src/components/component.rs`; `FocusManager::handle_key`
forwarding in `crates/codegg-tui/src/components/component/focus.rs::FocusManager::handle_key`;
`SnippetDialog::handles_tab`; `SshDialog::{handles_tab,handle_key}`; the
`tab_is_forwarded_when_the_component_owns_tab_fields` focus test; and the `/ssh`
add-form focus path.

Checked 2026-12-20 for the `/ssh` hosts box and shared status colours:
`crates/codegg-tui/src/theme.rs::{traffic_light,is_light_background}`;
`crates/codegg-tui/src/components/dialogs/ssh.rs::{SshDialog,status_glyph,status_label,host_detail_lines,trust_command,SshAddForm,handle_browse_key,handle_input_key,handles_tab}`;
`crates/codegg-tui/src/components/dialogs/repos.rs::{activity_bubble_color,host_status_display}`;
`crates/codegg-tui/src/app/state/ssh.rs::{SshState,SshMutationSlot}`;
`crates/codegg-tui/src/commands/ssh.rs`;
`rendered_host_glyphs_keep_traffic_light_colors_under_cyber_red_theme` and
`remote_host_status_glyphs_use_traffic_light_policy_colors`.

Checked 2026-12-20 for RP003 WP-B remote repositories: `src/core/daemon_repos.rs::{repos_panel_snapshot,RepoGroupSlot}`; `src/core/remote_hosts.rs::{panel_groups,handle_workspace_register_remote}`; `crates/codegg-tui/src/app/state/repos.rs::{ReposState::all_repositories,ReposState::begin_directory_request,ReposState::apply_directory,ReposState::directory_host_id,ReposState::pending_remote_add,ReposState::take_pending_remote_add}`; `crates/codegg-tui/src/app/state/dialog.rs::PendingReposAction::AddRemoteRepository`; `crates/codegg-tui/src/app/types.rs::{TuiMsg::ReposAddRemoteHost,TuiMsg::ReposDirectoryRequest,TuiMsg::ReposDirectoryCreate,TuiMsg::ReposDirectorySelect}`; `crates/codegg-tui/src/commands/repos.rs::{register_remote_repository,request_directory,create_directory,apply_directory_created,request_directory_selection,request_remote_add_confirmation,open_add_remote_host,open_remote_directory_picker}`; `crates/codegg-tui/src/commands/ssh.rs::apply_add_finished`; `crates/codegg-tui/src/app/mod.rs::{App::apply_core_event,App::close_dialog}`; `crates/codegg-tui/src/components/dialogs/repos.rs::{ReposMode::RemoteHosts,ReposDialog::open_remote_directory_picker,ReposDialog::handle_remote_hosts_key,ReposDialog::new_session_repos,ReposDialog::repo_is_remote,ReposDialog::default_worktree_kind_for,ReposDialog::new_session_start_shortcut,render_remote_hosts,repo_column_lines,worktree_column_lines,branch_column_lines}`; and tests `remote_host_picker_lists_status_and_browses_host_folders`, `empty_remote_host_picker_points_at_add_host`, `remote_directory_picker_carries_host_and_returns_to_host_list`, `remote_repository_header_removes_and_opens_new_session`, `remote_new_session_defaults_to_remote_root_and_shows_r006_limitation`, `remote_directory_and_registration_requests_carry_host_id`, `remote_directory_rejects_listing_for_another_host`, `repos_add_host_handoff_opens_ssh_add_and_cancels_with_the_dialog`, `remote_host_events_refresh_an_open_repos_panel`, `add_from_repos_picker_handoff_opens_remote_directory_picker`, and `same_remote_root_on_two_hosts_registers_two_workspaces_and_survives_host_delete`.

Checked 2026-12-20 for selection-update preference revision adoption:
`CoreResponse::SessionSelectionUpdated` in
`crates/codegg-protocol/src/core.rs`, the `SessionSelectionUpdate` arm in
`src/core/daemon_sessions.rs`, `TuiCommand::SessionSelectionLoad` and its
dispatch in `crates/codegg-tui/src/runtime/command_dispatch.rs`, and the tests
`a_successful_selection_update_reloads_the_connection_catalog` and
`a_selection_update_revision_reaches_the_next_yolo_request`.

Checked 2026-12-20 the configurable editor keymap against crates/codegg-config/src/editor.rs::{KeymapFocus,ScopedKeyBinding,EditorConfigFile::flatten_focus,parse_editor_config,merge_config}, crates/codegg-tui/src/editor_keymap.rs::{EditorKeyAction,KeymapPath,BindingNode,KeyLookup,EditorKeymap::apply,EditorKeymap::help_rows}, crates/codegg-tui/src/editor.rs::EditorPrefix::Keymap, crates/codegg-tui/src/commands/editor.rs::{resolve_pending_prefix,execute_key_action,editor_buffer_key}, crates/codegg-tui/src/app/mod.rs::App::run_keymap_global_action and crates/codegg-tui/src/components/dialogs/help.rs::HelpDialog::with_keymap.

Checked 2026-12-20 the VIM profile and global switch against
`crates/codegg-tui/src/commands/editor_vim.rs::{VimState,VimPending,VimOperator,VimVisual,VimFind,vim_buffer_key,step_key,finish_insert,escape_normal,switch_vim_profile,apply_vim_profile_with,refresh_profile_bindings,last_reachable_line}`,
`crates/codegg-tui/src/app/state/editor.rs::{EditorState::vim_mode,EditorState::vim,EditorState::detach,EditorState::disarm_prefix}`,
`crates/codegg-tui/src/commands/editor.rs::{dispatch_editor_key,editor_buffer_key,editor_open_line}`,
`crates/codegg-tui/src/app/mod.rs::{App::on_key_inner,App::dispatch_frontend_action,App::persist_vim_mode_to_config}`,
`crates/codegg-tui/src/input.rs::build_help_lines`,
`crates/codegg-tui/src/components/editor.rs::{EditorWidget::profile,ClusterWeight}`,
`crates/codegg-tui/src/components/dialogs/help.rs::searchable_help_rows`,
`crates/codegg-tui/src/editor.rs::{EditorCommandName::VimMode,EditorCommandName::HelixMode,parse_editor_command}`,
`crates/codegg-tui/src/command.rs::{BuiltinSlashAction::Vim,BuiltinSlashAction::Helix}`,
`crates/codegg-core/src/command_catalog.rs`, `crates/codegg-core/src/frontend_action.rs::{FrontendAction::EnableVimMode,FrontendAction::DisableVimMode}`,
`docs/tui.md`, `.opencode/skills/tui/SKILL.md`, and the K002 VIM tests in
`crates/codegg-tui/src/commands/editor_tests.rs`.

Checked 2026-12-20 for the Helix/VIM parity audit against
`crates/codegg-tui/src/commands/editor_vim.rs::{VimPending,VimOperator,VimMotion,transform_case,ranges_covered_lines,apply_char_operator,apply_line_operator,motion_result,increment_number_at_cursor,step_operator_pending,step_visual,step_normal,step_key,join_lines,replace_visual_char}`,
`crates/codegg-tui/src/commands/editor.rs::{handle_normal_key,handle_insert_key}`,
`crates/codegg-tui/src/editor.rs::{IndentUnit,detect_indent_unit,outdent_bytes,view_align_line}`,
the K003 tests in `crates/codegg-tui/src/commands/editor_tests.rs`, and the
stock Vim 9.1 / Helix 25.07 comparison receipt
`/Users/davidbowman/projects/screenshots/workorder6/receipts/k003-parity/`.

Checked 2026-12-21 for GP002 (ADR-0107) the hosted Git panel and commit-message editor against
`crates/codegg-tui/src/app/state/git_panel.rs::{GitPanelState,GitPanelView,GitPushChoice,PendingCommitAction,PendingCommitMessage,GIT_PANEL_REFRESH_INTERVAL,GIT_COMMIT_DEBOUNCE,MAX_PENDING_COMMIT_MESSAGE_BYTES,MAX_GIT_NOTICE_CHARS}`,
`crates/codegg-tui/src/commands/git_panel.rs::{compute_display,tick_interval,service_refresh,refresh,refresh_history,toggle_stage,confirm_commit,execute_push,spawn_generation,activate_generated_preview,blank_commit_message,edit_commit_message,ensure_commit_document,after_commit_document_opened,on_commit_open_failed,commit_message_text}`,
`crates/codegg-tui/src/commands/editor.rs::{apply_editor_opened,save_editor,close_editor,close_file_tab,run_editor_command}`,
`crates/codegg-tui/src/app/mod.rs::App::editor_state_for_generation`,
`crates/codegg-tui/src/components/dialogs/git.rs::{GitDialog,Overlay,Group,ChangeRow}`,
`crates/codegg-tui/src/panels/mod.rs::SidePanelId::Git`, `crates/codegg-tui/src/dialog_map.rs`, and the focused
tests in `crates/codegg-tui/src/commands/git_panel.rs::tests`,
`crates/codegg-tui/src/components/dialogs/git.rs::tests`,
`crates/codegg-tui/src/app/state/git_panel.rs::tests`,
`crates/codegg-tui/src/commands/editor_tests.rs`, and
`crates/codegg-tui/src/command_route_tests.rs`.

Checked 2026-12-21 for GP003 (ADR-0107) the editable split diff and read-only
diff browsers against `crates/codegg-tui/src/app/state/diff_view.rs::{DiffRequestKind,DiffViewState,EditableSplit,changed_ranges}`,
`crates/codegg-tui/src/commands/diff_viewer.rs::{open_diff,apply_diff_finished,apply_editable_finished,return_to_git_panel}`,
`crates/codegg-tui/src/components/diff.rs::{DiffViewer::from_patch,render_baseline_pane}`,
`crates/codegg-tui/src/components/dialogs/diff.rs::DiffBrowserDialog`,
`crates/codegg-tui/src/app/render.rs::App::render_editor_view`,
`crates/codegg-tui/src/commands/editor.rs::{dispatch_editor_key,handle_editor_key,save_editor,apply_editor_operation_finished}`,
`crates/codegg-tui/src/unified_diff.rs::parse_patch`, and the
`commands::diff_viewer`, `components::diff`, `components::dialogs::diff`, and
`unified_diff` tests.

Checked 2026-12-21 for GP004 (ADR-0107) the `/git` and `/panels` wiring against
`crates/codegg-core/src/command_catalog.rs` (`/git` forms),
`crates/codegg-core/src/frontend_action.rs::{FrontendAction::OpenGitPanel,FrontendAction::ALL}`,
`crates/codegg-tui/src/command.rs::BuiltinSlashAction::Git`,
`crates/codegg-tui/src/app/mod.rs::App::dispatch_frontend_action`,
`crates/codegg-tui/src/commands/git_panel.rs::dispatch_git`,
`crates/codegg-tui/src/app/state/git_panel.rs::GitPanelOverlay`,
`crates/codegg-tui/src/components/dialogs/git.rs::GitDialog::adopt`,
`crates/codegg-tui/src/commands/panels.rs::open_panel_box`, and
`crates/codegg-tui/src/dialog_map.rs`.

Checked 2026-12-21 for workspace-only completion scoping:
`crates/codegg-tui/src/commands/editor.rs::current_completion_scope` rejects
every scope except `DocumentScope::Workspace`, and
`commands::editor::tests::commit_message_edits_never_arm_insert_completion`
pins that Insert edits in the virtual `COMMIT_EDITMSG` document arm no
debounce and issue no LSP completion request.

Checked 2026-12-21 for the LSP editor keymap against `GOTO_LEAVES` and
`SPACE_LEAVES` in `crates/codegg-tui/src/editor.rs`,
`EditorPendingEffect::OpenWorkspaceDiagnostics` and `refresh_editor_diagnostics`
in `crates/codegg-tui/src/commands/editor.rs`, and `bounded_diagnostic_views`
with `render_lsp_panel` in the TUI state and renderer.

Checked 2026-12-21 for DBG002 (ADR-0108) the hosted Debug panel, `/debug`
forms, dialog keys, failure/termination semantics and editor gutter/F9 contract
against `crates/codegg-core/src/command_catalog.rs` (`/debug`),
`crates/codegg-core/src/frontend_action.rs::FrontendAction::OpenDebugPanel`,
`crates/codegg-tui/src/command.rs::BuiltinSlashAction::Debug`,
`crates/codegg-tui/src/commands/debug_panel.rs::{dispatch_debug,issue_operation,apply_loaded,tick_interval,service_refresh,on_panel_focused,toggle_editor_breakpoint}`,
`crates/codegg-tui/src/app/state/debug_panel.rs::DebugPanelState`,
`crates/codegg-tui/src/components/dialogs/debug.rs::{DebugDialog,adopt,handle_key,dialog_esc_disposition,keymap_hint_line}`,
`crates/codegg-tui/src/panels/mod.rs::SidePanelId::Debug`,
`crates/codegg-tui/src/dialog_map.rs`,
`crates/codegg-tui/src/app/render.rs::{App::refresh_debug_surfaces,App::render_editor_view}`,
`crates/codegg-tui/src/components/editor.rs::EditorWidget`,
`crates/codegg-tui/src/commands/editor.rs::{EditorPendingEffect::ToggleBreakpoint,handle_editor_key}`,
and the tests in `crates/codegg-tui/tests/tui_render/tui_debug_panel.inc` and
`crates/codegg-tui/src/commands/editor_tests.rs`.

Checked 2026-12-22 the ambient semantic refresh, plain-row diagnostics and
hover, and compact panel titles against
`crates/codegg-tui/src/commands/editor.rs::{service_editor_semantic_refresh,request_editor_semantic_tokens,read_opens_panel,apply_editor_lsp_read}`,
`crates/codegg-tui/src/editor_lsp.rs::{apply_semantic_read,single_line_diagnostic_message,hover_lines,bounded_diagnostic_views}`,
`crates/codegg-tui/src/components/editor.rs::{EditorWidget::lsp_panel_title,EditorWidget::render_lsp_panel}`,
and the tests `a_semantic_refresh_never_closes_an_open_lsp_panel`,
`closing_the_workspace_diagnostics_panel_keeps_the_editor_route`,
`multi_line_diagnostic_messages_flatten_to_one_spaced_line`,
`hover_markdown_fences_become_plain_rows` and
`a_narrow_lsp_panel_uses_the_compact_title_so_escape_stays_visible`.

Checked 2026-12-22 for R002 deletion-only changed-line anchors and file-tree paste-source reconciliation against `crates/egggit/src/diff.rs::parse_changed_lines`, `crates/codegg-tui/src/app/state/file_tree.rs::{FileTreeState::reconcile_paste_source,FileTreeState::begin_pending_history,FileTreeState::finish_pending_mutation_with_history}`, `crates/codegg-tui/src/commands/file_tree.rs::apply_workspace_file_mutation`, `crates/codegg-tui/src/app/state/workspace_changes.rs::WorkspaceChangesState::{is_changed_file,ranges_for}`, and the focused parser, file-tree and workspace-change tests.

Checked 2026-12-22 for R005 VIM Normal configured bindings against `crates/codegg-tui/src/commands/editor.rs::{editor_buffer_key,vim_normal_keymap_key}` and `crates/codegg-tui/src/commands/editor_tests.rs::vim_mode_honors_configured_editor_binding_and_falls_back_to_vim_motion`.
