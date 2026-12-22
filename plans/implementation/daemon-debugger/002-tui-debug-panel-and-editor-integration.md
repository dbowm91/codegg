# Daemon Debugger Milestone 002 — TUI Debug Workspace, Editor Integration, `/debug` and `/panels`

Status: implemented

Repository baseline: `65cc901b9`

Source roadmap:

- `plans/subsystems/daemon-debugger-roadmap.md` §5, DBG002

Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/000-long-term-specification.md#4.4-frontends-render-projections`

Applicable ADRs:

- `plans/adrs/ADR-0108-daemon-owned-debug-sessions-and-dap-adapter-boundary.md`
  — **accepted 2026-12-21**, the hard gate.
- `plans/adrs/ADR-0107-daemon-owned-human-git-panel-and-editable-split-diff.md`
  — the hosted-panel and `/git` precedent.

Primary class: capability

## 1. Objective

Render the daemon-owned debugger in the TUI: a hosted `Debug` side panel,
`/debug` with subcommands, `/panels` registration, a Breakpoints section and
session launcher before a session (the Zed reference layout), an active-session
workspace with execution controls, threads, call stack, variables/scopes, watches,
and console, plus editor gutter breakpoint marks, an execution line, and an F9
toggle-breakpoint gesture.

## 2. Why this milestone is ready

DBG001 supplies `DebugRequestDto` / `DebugResultDto`, `CoreRequest::DebugRead`
and `DebugControl`, and the daemon manager. The panel host
(`SidePanelHost`, `materialize_hosted_panel`, `HostPanel`), the dialog map,
`SidePanelId::ALL`, and the command catalog are stable. The GP004 commit
`7e25c2820` shows the exact wiring file list for a hosted panel.

## 3. Current implementation evidence

At `65cc901b9` there is no `SidePanelId::Debug`, no `DebugDialog`, no
`/debug` command, and no breakpoint mark in `crates/codegg-tui/src/editor.rs`.
The Git panel files `crates/codegg-tui/src/commands/git_panel.rs`,
`crates/codegg-tui/src/app/state/git_panel.rs`,
`crates/codegg-tui/src/components/dialogs/git.rs`,
`crates/codegg-tui/src/commands/panels.rs`, `crates/codegg-tui/src/dialog_map.rs`,
`crates/codegg-tui/src/app/render.rs`, and `crates/codegg-tui/src/command.rs`
are the pattern. The panel tests live in
`crates/codegg-tui/tests/tui_render/mod.rs` (include `.inc` files) and
`crates/codegg-tui/src/commands/panels.rs` unit tests.

## 4. Invariants that must not regress

- The TUI never spawns an adapter and never reads debuggee state: every value in
  the panel comes from a `CoreResponse::Debug` result.
- `SidePanelId::Debug` is hosted (`is_bespoke` false), appears in
  `SidePanelId::ALL`, and its config key is `debug`.
- `/debug` and its subcommands are canonical catalog entries and the
  frontend action set stays in lockstep.
- No keymap guard is weakened; the F9 gesture is a declared leaf and the
  keymap hint names the verbs the panel dispatches.

## 5. Scope

### In scope

- Panel host and registry: `SidePanelId::Debug`, label `Debug`, title
  `DEBUG`, config key `debug`, manager description, `Dialog::Debug` and
  `dialog_map` mapping, hosted placeholder behavior.
- New `crates/codegg-tui/src/components/dialogs/debug.rs` with
  `DebugDialog` implementing `Component`: sections, key handling, and
  `keymap_hint_line`.
- New `crates/codegg-tui/src/app/state/debug_panel.rs` for bounded panel
  view state (selected configuration, selected thread/frame, active session id,
  console scroll, notice) and `app/state/mod.rs` wiring.
- New `crates/codegg-tui/src/commands/debug_panel.rs` issuing
  `CoreRequest::DebugRead` / `DebugControl` on demand and refreshing while
  a debug surface is open; `app/render.rs` adoption; `app/mod.rs` dispatch.
- `/debug` command entry in `crate::command` and `BuiltinSlashAction::Debug`,
  with subcommands: bare (open panel), `launch [label]`, `attach [label]`,
  `sessions`, `continue`, `pause`, `next`, `step-in`, `step-out`,
  `stop`, `breakpoints [file] [line]`, `threads`, `stack`, `variables`,
  `watch <expr>`, `console [command]`, `adapters`, `configs`.
- `crates/codegg-core/src/command_catalog.rs` and
  `crates/codegg-core/src/frontend_action.rs` entries for `/debug`.
- Editor: `EditorPendingEffect::ToggleBreakpoint`, F9 in Normal mode, gutter
  breakpoint mark (`●`) and execution-line mark (`▶`) with the execution
  line highlighted when the open file matches the daemon's stopped source path;
  editor renders from the debug panel state, never from a local read.

### Explicitly out of scope

- Agent tools, collaborative control, advanced inspection, durable breakpoints
  (roadmap §3).
- New conditional/log/function breakpoints and exception filters.

## 6. Required production changes

### Frontend or operator surface

**Panel before a session** (reference layout): a `Breakpoints` section listing
stored breakpoints (`path:line`) or `No Breakpoints Set`; a session launcher
with `New Session` (opens the configuration picker from `ConfigurationList`,
starts with `SessionLaunch`), `Edit debug.json` (opens
`.codegg/debug.json` through the existing workspace document open path),
`Debugger Docs` (opens the Help dialog on a debug entry or sets a notice
naming `docs/debug.md`), and `Debugger Extensions` (lists adapters from
`AdapterList` with availability).

**Panel with an active session**: header (`label`, state, stop reason);
controls line (`c` continue, `p` pause, `n` next, `i` step-in, `o`
step-out, `s` stop); `Threads` section (selectable rows); `Call Stack`
section for the selected thread (rows with `file:line`); `Variables` section
for the selected frame's scopes with expandable variables; `Watches` (add with
`w` prompt, evaluate, remove with `d`); `Console` output lines plus input
line (submit sends `ConsoleInput` or `Evaluate`). Empty sections state what
is missing (`No threads while running`, etc.).

**Commands**: `/debug` opens the hosted panel. Subcommands route through
`split_form("debug", argument)` exactly like `/git`; each performs its typed
request and opens the panel. `/debug breakpoints <file> <line>` sets a
breakpoint; `/debug launch <label>` resolves the configuration label from the
daemon's configuration list and launches.

**Editor**: add `ToggleBreakpoint` to `EditorPendingEffect`; on F9 send
`DebugControl` `SetBreakpoints` for the current file's workspace-relative
path with the toggled line set (request the current file breakpoints from
`BreakpointsGet` first if cached state is stale); gutter renders a mark beside
lines with a stored breakpoint and an execution marker plus row style for the
stopped line. The editor reads only panel state the daemon populated.

**Panel tests**: unit tests for `SidePanelId::Debug` membership, label,
config key, manager selection/materialization; render tests in
`tui_render/tui_debug_panel.inc` (include it from `mod.rs`) for the empty
panel, configuration picker, active session sections, stopped state, console
lines, and narrow-width behavior; command-route tests for every `/debug`
subcommand; editor tests for F9 and gutter marks.

### Documentation and static guards

- `docs/tui.md` and `architecture/tui.md` section for the Debug panel and
  `/debug`; update command catalog docs as `/git` did. No guard weakened.

## 7. Ordered work packages

### Work package A — Panel host, dialog, and `/debug` catalog

Required changes: `SidePanelId::Debug` with label/title/config key/hint;
`Dialog::Debug` plus `dialog_map`; `DebugDialog` skeleton with sections;
command catalog entry and `BuiltinSlashAction::Debug`; dispatch arm; hosted
materialization. Acceptance evidence: panels registry tests, command-route tests,
panel manager selection test.

### Work package B — Daemon request loop and panel behavior

Required changes: `commands/debug_panel.rs` reads/configurations/sessions/
launch/stop/control/threads/stack/variables/watch/console; periodic refresh
while a debug surface is open (like `tick_interval`); notices for typed errors;
no local synthesis. Acceptance evidence: unit tests with a fake core
client response stream for each subcommand and error.

### Work package C — Editor gutter and F9

Required changes: `EditorPendingEffect::ToggleBreakpoint`, Normal-mode F9
leaf, gutter marker and execution-line rendering, breakpoint cache populated
from `DebugResultDto::Breakpoints`. Acceptance evidence: editor unit tests for
the mark, the execution line, the toggle request payload, and no mark when the
file is not in the daemon list.

## 8. Failure, cancellation, restart, and contention semantics

- A failed request leaves the panel showing the previous snapshot and a bounded
  notice naming the failure code; it never clears the active session on a
  transient read error.
- A session terminated by the daemon changes the panel to the launcher state and
  says why.
- No keyboard input in a panel is forwarded to the composer (`HostPanel`
  consumes it).

## 9. Compatibility and migration

No storage change. Existing panels, commands, and keymaps unchanged except the
new additive F9 leaf.

## 10. Required tests

### Focused unit tests

- `cargo test -p codegg-tui --lib -- panels`
- `cargo test -p codegg-tui --lib -- command_route_tests`
- `cargo test -p codegg-core command_catalog`

### Render tests

- `cargo test -p codegg-tui --test tui_render -- debug`
- `cargo test -p codegg-tui --lib -- debug_panel`

### Static guards

- `python3 scripts/check_command_catalog_ownership.py`
- `python3 scripts/check_frontend_action_set.py`
- `python3 scripts/check_command_argument_contract.py`

## 11. Required verification commands

```bash
cargo test -p codegg-tui --lib -- panels
cargo test -p codegg-tui --lib -- command_route_tests
cargo test -p codegg-tui --test tui_render -- debug
scripts/verify.sh quick
```

## 12. Acceptance

- The panel, `/debug`, `/panels`, and editor marks pass their tests.
- The panel is driven live in DBG003.
- `scripts/verify.sh quick` is green; no guard is weakened.

## Source verification

**2026-12-21** — inspected `crates/codegg-tui/src/panels/mod.rs`,
`crates/codegg-tui/src/commands/panels.rs`,
`crates/codegg-tui/src/commands/git_panel.rs`,
`crates/codegg-tui/src/app/state/git_panel.rs`,
`crates/codegg-tui/src/components/dialogs/git.rs`,
`crates/codegg-tui/src/command.rs`,
`crates/codegg-tui/src/editor.rs` (`SPACE_LEAVES`, `PREFIX_LEAVES`),
`crates/codegg-tui/src/dialog_map.rs`, and `crates/codegg-tui/src/app/mod.rs`
at baseline `65cc901b9`.
