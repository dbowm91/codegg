# ACP v1 Parity Corrective Milestone 001 — Permission Bridge and Prompt Content Blocks

Status: implemented

Repository baseline: `65cc901b9`

Source roadmap:

- `plans/subsystems/acp-v1-parity-corrective-addendum.md` §3, ACPC001

Applicable ADRs:

- `plans/adrs/ADR-0109-acp-permission-bridge-and-explicit-refusals.md` —
  **accepted 2026-12-21**, the hard gate.

Primary class: capability

## 1. Objective

Replace the permission-pending cancellation with an ACP
`session/request_permission` bridge to native `PermissionRespond`, and accept
`resource_link` prompt blocks.

## 2. Why this milestone is ready

ADR-0109 is accepted. Native permission events and answers already exist:
`CoreEvent::PermissionPending { id, session_id, turn_id, tool, path }` and
`CoreRequest::PermissionRespond { id, choice }` with choices `allow`,
`always_allow`, `deny`, `always_deny` (`src/core/daemon_turns.rs`).

## 3. Current implementation evidence

`src/acp.rs`: `event_is_permission_pending` matches the event; the prompt loop
cancels the prompt and answers `-32011`. `prompt_text` refuses every non-text
block. `ActivePrompt` holds `session_id`, `turn_id`, and `request_id`.

## 4. Invariants that must not regress

- One active prompt per connection; cancellation still returns one terminal
  response or error for the prompt request.
- Stdout stays one JSON-RPC frame per line; the adapter never writes logs there.
- Native permission ownership and controller checks remain authoritative; the
  adapter never calls the permission registry directly.
- A `resource_link` block never causes a file read in the adapter.

## 5. Scope

### In scope

- `src/acp.rs` permission request/answer correlation; prompt block parsing;
  focused unit tests; any harness fixture that asserted the old `-32011` outcome
  updated with baseline attribution.

### Explicitly out of scope

- Client-supplied MCP servers (refused in ACPC002).
- Capability negotiation, session methods, and event mapping (ACPC002).
- Live receipt and docs (ACPC003).

## 6. Required production changes

### Runtime and concurrency

- Add an outstanding-request map for adapter-to-client requests keyed by a
  JSON-RPC id, so a response line (no `method`, has `id`) resolves the
  pending permission rather than being parsed as a request.
- When an event matches `event_is_permission_pending` for the active prompt,
  send a JSON-RPC request `session/request_permission` with
  `sessionId`, a `toolCall` object naming the tool (and bounded path when
  present), and options `allow_once`, `allow_always`, `reject_once`,
  `reject_always`. Record the native event `id` and the `request_id`.
- On a response: `selected` maps the option id to `allow` /
  `always_allow` / `deny` / `always_deny` and sends
  `CoreRequest::PermissionRespond { id, choice }`; `cancelled`, an error, or
  a timeout sends `deny` and cancels the turn (native cancellation path).
- Only one outstanding permission per prompt; a second waits or is refused
  explicitly. Clear the pending permission when the prompt finishes or is
  cancelled; a late response is ignored.
- Remove the `-32011` branch from the prompt loop.

### Prompt blocks

- `prompt_text` accepts `type: "text"` (existing) and
  `type: "resource_link"`; a resource link contributes a bounded text line
  naming `uri`, `name`, and optionally `description` and `mimeType`,
  never reading the target. Any other type returns an explicit error naming the
  type (`-32602` at the response boundary if the error carries through).
- Keep the 1 MiB aggregate bound.

## 7. Ordered work packages

### Work package A — Permission bridge

Acceptance evidence: unit tests for the emitted request shape, each option
mapping, cancelled answer, error answer, timeout fail-closed as `deny`, and a
second permission refusal.

### Work package B — Prompt content blocks

Acceptance evidence: unit tests for text + resource_link + unsupported type;
bound enforcement.

## 8. Failure, cancellation, restart, and contention semantics

A client disconnect or closed prompt sends `deny` when a connection still
exists and otherwise drops the pending request; the native turn is cancelled.
A response for an unknown id is ignored.

## 9. Compatibility and migration

No native change. Harness fixtures that asserted the old cancellation are updated
only with recorded baseline attribution.

## 10. Required tests

### Focused unit tests

- `cargo test -p codegg --lib acp`
- `cargo test -p codegg-cli --test cli_protocols acp`

### Security and negative tests

- A resource link with a non-workspace URI is not fetched.

## 11. Required verification commands

```bash
cargo test -p codegg --lib acp
scripts/verify.sh quick
```

## 12. Acceptance

- Permission bridge and prompt block tests pass; no `-32011` permission path
  remains; `scripts/verify.sh quick` green.

## Source verification

**2026-12-21** — inspected `src/acp.rs`, `crates/codegg-protocol/src/core.rs`,
and `src/core/daemon_turns.rs` at baseline `65cc901b9`.
