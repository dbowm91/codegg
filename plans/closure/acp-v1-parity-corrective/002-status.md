# ACP v1 Parity Corrective Milestone 002 — Closure Status

Status: **closed** (2026-12-21)

Source implementation plan:

- `plans/implementation/acp-v1-parity-corrective/002-capability-truth-and-event-mapping.md`

Source subsystem roadmap:

- `plans/subsystems/acp-v1-parity-corrective-addendum.md#3-milestones`

Applicable ADR:

- `plans/adrs/ADR-0109-acp-permission-bridge-and-explicit-refusals.md` — **accepted 2026-12-21**

Repository baseline reviewed: `65cc901b9` (the changes remain uncommitted).

Implementation commits or pull requests:

- None — no commit was requested in this scope.

## 1. Executive finding

ACPC002 is complete. The adapter advertises only supported capabilities,
implements connection-bound `session/list` and the advertised `session/set_mode`,
refuses non-empty or malformed `mcpServers` before session creation, and maps
tool, plan, usage, command, mode and public-message events into ACP updates.
Unknown notifications are ignored and unknown requests return `-32601`. Focused
ACP unit tests (32), the CLI protocol test (1) and the CLI policy test (1) pass.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Advertise supported capabilities; connection-bound `session/list`; advertised mode | `src/acp.rs` `acp_agent_capabilities`, `acp_session_list`, `session/list` and `session/set_mode`; `session_capabilities_and_bound_session_list_match_supported_methods` | pass | `cargo test -p codegg --lib acp`: 32 passed. |
| Refuse non-empty or malformed `mcpServers` before session creation | `src/acp.rs` `mcp_servers_unsupported`; `session/new`; `mode_mcp_plan_and_usage_mappings_are_truthful_and_bounded` | pass | No server is launched; malformed or non-empty values are rejected. |
| Map tool, plan, usage, command, mode and public-message updates | `src/acp.rs` `handle_event`, `emit_projection_tool_start`, `emit_projection_tool_finish`, `emit_available_commands`, `acp_plan_entries`, `acp_usage_update` | pass | Tool starts/terminals are idempotent; terminal updates require a recorded start; private/reasoning messages stay suppressed. |
| Unknown notifications produce no response; unknown requests return `-32601` | `src/acp.rs` request dispatch; `cargo test -p codegg-cli --test cli_protocols acp` | pass | 1 protocol purity test passed. |
| Documentation reconciled | `architecture/acp.md` | pass | Capabilities, session methods, MCP refusal, event mapping and bounds documented. |

## 3. Production implementation evidence

`src/acp.rs` advertises `loadSession` and supported `close`, `list` and `resume`
capabilities; its only advertised mode is `default`. Session listing is limited to
bindings held by the connection. A non-empty or malformed MCP server value is
refused before session creation. Projection tool starts and terminals, public
messages, plans, usage, command catalog and mode updates are translated into ACP
updates; terminal updates require a recorded start. Unknown notifications emit no
response and unknown request methods return `-32601`.

## 4. Verification executed

### Commands run

```bash
cargo test -p codegg --lib acp
cargo test -p codegg-cli --test cli_protocols acp
cargo test -p codegg-cli --bin codegg acp_policy
rustfmt --check src/acp.rs
```

### Results

- `cargo test -p codegg --lib acp`: 32 passed, 0 failed.
- `cargo test -p codegg-cli --test cli_protocols acp`: 1 passed.
- `cargo test -p codegg-cli --bin codegg acp_policy`: 1 passed.
- `rustfmt --check src/acp.rs`: passed.
- `scripts/verify.sh quick` ran on the final tree after ACPC003: 151 guards passed, 0 failed, and `cargo check --workspace --locked` passed.

## 5. Invariant review

- Only supported operations are advertised; unsupported request methods keep the
  `-32601` path.
- Session listing is connection-bound and never enumerates other connections'
  sessions.
- Client-supplied MCP servers are refused; no server launch or MCP capability is
  added.
- Private and reasoning messages remain suppressed; unknown events do not break the
  stream.

## 6. Failure and recovery review

Session method errors preserve request correlation. Events arriving after a prompt
closes are ignored, and malformed or unrecognized events emit no fabricated
updates. Tool terminal updates require a recorded start, so no unmatched terminal
is projected.

## 7. Migration and compatibility review

No native protocol or database migration is added. Capability and update fields are
additive. ACP v2, image/audio/embedded content and client MCP execution remain
out of scope.

## 8. Security review

Session enumeration is per connection, malformed or non-empty MCP configuration is
refused before session creation, and event content is bounded and
visibility-filtered.

## 9. Documentation and operations

`architecture/acp.md` documents current capabilities, session methods, MCP
refusal, event mapping, bounds and related helper symbols.

## 10. Unresolved findings

None for ACPC002. ACPC003's live receipt and pre-existing harness trust-fixture
errors are recorded there.

## 11. Roadmap disposition

ACPC001–ACPC003 closed. ACPC003's live receipt and harness attribution are
recorded in `003-status.md`.

## 12. Registry updates

`plans/registry.md` records ACPC001–ACPC003 closed.

## Source verification

**2026-12-21** — inspected `src/acp.rs`, `architecture/acp.md`, and
`plans/adrs/ADR-0109-acp-permission-bridge-and-explicit-refusals.md`; ran the
commands above at baseline `65cc901b9` with uncommitted changes.
