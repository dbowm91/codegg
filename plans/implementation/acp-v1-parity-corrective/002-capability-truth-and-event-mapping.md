# ACP v1 Parity Corrective Milestone 002 — Capability Truth, Session Methods and Event Mapping

Status: implemented

Repository baseline: `65cc901b9`

Source roadmap:

- `plans/subsystems/acp-v1-parity-corrective-addendum.md` §3, ACPC002

Applicable ADRs:

- `plans/adrs/ADR-0109-acp-permission-bridge-and-explicit-refusals.md` —
  **accepted 2026-12-21**, the hard gate.
- `plans/adrs/ADR-0001-programmatic-tool-execution-authority.md` — unchanged.

Primary class: capability

## 1. Objective

Make the ACP adapter's advertised capabilities and emitted updates match what
it actually does: `sessionCapabilities`, `session/list`, `session/set_mode`,
projection tool/plan/usage/command/mode updates, and explicit refusal of
client `mcpServers` and unsupported notifications.

## 2. Why this milestone is ready

ACPC001 owns the request/response bridge in `src/acp.rs`. Native projection
events already exist (`crates/codegg-protocol/src/projection/event.rs`) and the
adapter already receives them through `handle_event`. ACP v1 method names and
payload shapes are fixed by the published specification; the worker confirms
each against the ACP v1 schema before implementing it.

## 3. Current implementation evidence

`src/acp.rs::run`: `initialize` answers `loadSession: true`,
`promptCapabilities {text: true, image: false, audio: false, embeddedContext: false}`,
and `authMethods: []`; `session/new` answers `modes {currentModeId: "default", availableModes: [...]}`;
`session/set_mode` and `session/list` return `-32601`;
`handle_event` maps only native `ToolStarted`/`ToolCompleted` and public
`MessageAppended`; project events are no-ops; `mcpServers` is ignored; unknown
notifications get an error frame with `id: null`; `session/cancel` gets `{}`.

## 4. Invariants that must not regress

- Only handled methods are advertised; an unhandled method returns `-32601`.
- Private reasoning is never emitted; visibility stays authoritative.
- `session/list` answers only sessions bound to this connection (never a
  project/principal enumeration oracle).
- No new native capability or process launch is added.

## 5. Scope

### In scope

- `src/acp.rs`: initialize capabilities, session/list, session/set_mode,
  session/delete or session/set_title only if implemented honestly, event mapping,
  tool_call payload fields, notification handling, and explicit errors.
- Unit tests in `src/acp.rs` and CLI protocol tests.

### Explicitly out of scope

- Client-supplied MCP servers: refused explicitly, not launched.
- `image`, `audio`, `embeddedContext`.
- ACP v2.
- Permission bridge (ACPC001) and live receipt (ACPC003).

## 6. Required production changes

### Protocol and DTOs

- `initialize` adds `sessionCapabilities` to `agentCapabilities`;
  the exact shape follows the ACP v1 schema for the implemented methods.
  `mcpCapabilities` is omitted. A non-empty `mcpServers` on `session/new`
  returns `-32602` with a message naming client-supplied MCP as unsupported.
- Session method table gains `session/list` and `session/set_mode`:
  - `session/list`: return the sessions bound in this connection, each with
    `sessionId`, `cwd` (when known), and `title` (when known), ordered
    by creation; bounded.
  - `session/set_mode`: accept the advertised mode ids only
    (`default` or any additional mode the adapter truly supports); an
    unknown mode is `-32602`. On success emit `current_mode_update` and
    return `{}`. Do not advertise modes that `set_mode` cannot select.
- If `session/delete` or `session/set_title` is implemented, advertise it
  and call the native session request that owns it; otherwise do not advertise.

### Event mapping

- `handle_event` maps `ProjectionEvent::ToolStarted` and `ToolCompleted`
  (and `ToolFailed` if present) to `tool_call` / `tool_call_update`:
  `toolCallId`, `title`, `status`, `kind` (from the tool's name/class,
  e.g. `read`, `edit`, `delete`, `move`, `search`, `execute`,
  `fetch`, `think`, `other`), bounded `content` (text), `locations`
  for a workspace file, and `rawInput` only from safe projection data.
- `MessageAppended` keeps the visibility rule: public messages only.
- `TodoListUpdated` maps to ACP `plan` entries; terminal usage maps to
  `usage_update` if the adapter has a current value; available commands map to
  `available_commands_update` from the daemon command catalog; mode change to
  `current_mode_update`.
- Unknown native events are ignored without breaking the stream.

### Runtime and concurrency

- Track mapped tool calls per prompt so a terminal update without its start
  does not fabricate a tool; a terminal update always closes the entry.
- Notifications: an unknown notification method produces no response frame;
  `session/cancel` as a notification produces no frame; an unknown request
  still returns `-32601` with its id.

## 7. Ordered work packages

### Work package A — Capability truth and session methods

Acceptance evidence: unit tests for `initialize` capability JSON, `session/list`
output, `session/set_mode` accept/refuse, mcpServers refusal, and notification
framing.

### Work package B — Event mapping

Acceptance evidence: unit tests for a tool start/complete pair producing
`tool_call` + `tool_call_update` with `kind` and `content`, private
message suppression, plan and usage mapping, and unknown event ignore.

## 8. Failure, cancellation, restart, and contention semantics

An event after the prompt closed is ignored. A malformed event is ignored without
a stdout write. A session/list failure returns the core error rather than an empty
fabricated list.

## 9. Compatibility and migration

Additive ACP fields and updates only; no native change.

## 10. Required tests

### Focused unit tests

- `cargo test -p codegg --lib acp`
- `cargo test -p codegg-cli --test cli_protocols acp`

### Security and negative tests

- A non-empty `mcpServers` is refused before any session is created.

## 11. Required verification commands

```bash
cargo test -p codegg --lib acp
scripts/verify.sh quick
```

## 12. Acceptance

- Capability, session method, event mapping, and refusal tests pass; quick is
  green.

## Source verification

**2026-12-21** — inspected `src/acp.rs`, `architecture/acp.md`,
`crates/codegg-protocol/src/projection/event.rs`, and
`crates/codegg-cli/tests/cli_protocols` at baseline `65cc901b9`.
