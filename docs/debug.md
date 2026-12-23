# Debugging

CodeGG can run a debug session and show its state in the terminal UI: stored breakpoints, execution threads, call stack, variables, watches and console output. The daemon owns every session and talks DAP to the adapter; the TUI only renders daemon answers. See [architecture/debug.md](../architecture/debug.md) for the module contract.

There is no model-facing debug tool and no collaborative debugging in this version; see [Deferred](#deferred).

## Install an adapter

CodeGG launches a debug adapter from a compiled registry. Each entry names an executable resolved on `PATH` (or an absolute path); CodeGG does not download adapters and refuses any configuration that names its own command.

| Adapter id | Languages | Command |
|---|---|---|
| `lldb-dap` | C, C++, Rust, Swift, Objective-C | `lldb-dap` |
| `debugpy` | Python | `python3 -m debugpy.adapter` |
| `dlv` | Go | `dlv dap` |

Install the adapter yourself and put it on `PATH`. `/debug adapters` reports each adapter as `available` or `unavailable` with the reason; an unknown adapter id is refused with `debug_adapter_unavailable`.

## Declare launch configurations

Launch configurations live in `.codegg/debug.json` at the workspace root. The file is a JSON array of objects:

```json
[
  {
    "label": "debug demo",
    "adapter": "dlv",
    "request": "launch",
    "program": "src/main.rs",
    "args": [],
    "cwd": ".",
    "env": { "DEBUG": "1" },
    "stopOnEntry": false
  }
]
```

| Key | Meaning |
|---|---|
| `label` | Required, 1–128 characters after trimming; the name shown in the picker and session header. |
| `adapter` | Required; one of the compiled adapter ids in the table above. |
| `request` | Required; `launch` or `attach`. |
| `program` | Workspace-relative path; required for `launch`, optional for `attach`. |
| `args` | Optional argument list (at most 128 entries, each at most 8 KiB). |
| `cwd` | Optional workspace-relative directory. |
| `env` | Optional string map (at most 64 entries), passed to the adapter. |
| `stopOnEntry` | Optional boolean. |
| `port` | Optional attach port. |

A key whose name contains `command` or `executable`, or any key outside the table, refuses that entry; the rest of the file still loads. A path that leaves the workspace, a file larger than 256 KiB, more than 64 entries, or invalid JSON is reported as a configuration problem instead of a configuration.

## Open the panel

`/debug` opens the hosted **Debug** panel (title `DEBUG`, config key `debug`); `/panels` lists it as **Debug** and selecting it docks the same surface. `/debug` and the editor F9 gesture send only `DebugRead` and `DebugControl` requests; nothing in the panel spawns a process or reads debuggee state.

**Subcommands**

| Form | Effect |
|---|---|
| `/debug` | Open the panel. |
| `/debug launch [label]` | Launch a configuration, by label or the first one. |
| `/debug attach [label]` | Attach to a configuration. |
| `/debug sessions` | List sessions. |
| `/debug continue`, `pause`, `next`, `step-in`, `step-out` | Control the active session. |
| `/debug stop` | Stop the active session. |
| `/debug breakpoints [file] [line]` | List stored breakpoints, or toggle one. |
| `/debug threads`, `stack`, `variables` | Read the active session's threads, the selected thread's frames, the selected frame's scopes and variables. |
| `/debug watch <expr>` | Evaluate a watch expression in the selected frame. |
| `/debug console [command]` | Show console output, or send a console command. |
| `/debug adapters`, `configs` | List adapters and their availability, or list configurations and their problems. |

**Panel keys**

Before a session the panel lists stored breakpoints, existing sessions, and the launcher: **New Session** opens the configuration picker (`j`/`k` select, `Enter` launches, `Esc` or `q` returns, `r` refreshes); **Edit debug.json** opens the file through the project-document path; **Debugger Docs** points here; **Debugger Extensions** lists the adapters. With an active session the panel shows the session state and stop reason, the controls (`c` continue, `p` pause, `n` next, `i` step-in, `o` step-out, `s` stop), Threads, Call Stack, Variables, Watches (add with `w`, remove with `d`) and Console (input with `:`). `Tab`/`BackTab` cycle sections, `j`/`k` move, `Enter` selects a thread or frame, `r` refreshes, `q` closes, `Esc` cancels a prompt.

**Failures and termination.** A failed read or control keeps the last snapshot and shows a bounded notice naming the error code. A terminated or failed session returns the panel to the launcher and states the reason; `debug session terminated` stays visible across later refresh reads.

**Editor.** The gutter draws `●` beside stored breakpoints and `▶` plus a highlighted row for the stopped line when the open file matches the stopped source. In Normal mode `F9` toggles a breakpoint on the cursor line: the editor loads the daemon's breakpoint list when its cache is stale, then sends the full line set. A document outside the project is refused with an editor notice. In Insert mode `F9` keeps the syntax-highlight refresh.

## Limits

| Bound | Value |
|---|---|
| Sessions | 8 |
| Configurations | 64 |
| Threads / frames / scopes | 256 / 128 / 128 |
| Variables | 512 |
| Console lines | 512, each at most 8 KiB |
| Breakpoints per source | 256 |
| Evaluate expression | 4 KiB |

A truncated thread, frame, scope, variable or console result says so in the result; it is not silently shortened.

## Deferred

Not in this version: a model-facing debug tool, collaborative debugging or control-lease transfer, memory/register/disassembly/Tokio runtime inspection, durable breakpoints across daemon restarts, adapter download, conditional or log breakpoints, function breakpoints, and exception filters.

## Source verification

**2026-12-22** — verified against `debug_adapter_definitions`, `resolve_adapter`, `adapter_availability` and `spawn_adapter` in `src/debug/adapter.rs`; `load_project_configurations` and `parse_entry` in `src/debug/config.rs`; `DebugRequestDto`, `DebugOperationDto`, `DebugResultDto` and the `MAX_DEBUG_*` constants in `crates/codegg-protocol/src/debug.rs`; `handle_debug_request` in `src/core/daemon_debug.rs`; the `debug` command descriptor in `crates/codegg-core/src/command_catalog.rs`; the `SidePanelId::Debug` entry and `DebugDialog` in `crates/codegg-tui/src/components/dialogs/debug.rs`; and the editor F9/gutter path in `crates/codegg-tui/src/editor.rs`.
