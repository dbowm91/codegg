# ADR-0109: ACP Permission Bridge and Explicit Unsupported-Capability Refusals

Status: accepted

Date: 2026-12-21

Decision owners: project maintainers

Related specification sections:

- `plans/000-long-term-specification.md#23-acp-boundary`
- `plans/000-long-term-specification.md#24-protocol-and-storage-requirements`
- `plans/000-long-term-specification.md#27-security-requirements`
- `plans/000-long-term-specification.md#29-system-invariants`

Affected subsystem roadmaps:

- `plans/subsystems/acp-v1-parity-corrective-addendum.md`
- `plans/subsystems/agent-runtime-model-adaptation-acp-roadmap.md`

## Context

The Workorder 8 ACP v1 review at `65cc901b9` found the stdio adapter truthful about
initialize but incomplete on surfaces it already reaches:

- A native `PermissionPending` event cancels the active prompt and answers
  `-32011` in `src/acp.rs` (`event_is_permission_pending`, the prompt loop).
  The adapter never sends ACP `session/request_permission`, so an ACP client
  cannot approve a permission-gated tool. ACP exists for editors; an editor that
  runs a CodeGG agent must be able to answer its permission requests.
- `prompt_text` rejects every block whose type is not `text`. ACP v1 makes
  `resource_link` a valid prompt content block, so a spec-compliant editor
  sending a file reference is refused.
- `sessionCapabilities` is omitted although `session/resume` and
  `session/close` are handled; `session/new` advertises modes but
  `session/set_mode` returns `-32601`.
- Projection tool events are explicit no-ops in `handle_event`, and the
  `tool_call` / `tool_call_update` payloads carry no `kind`, `content`,
  `locations`, or `rawInput`, so an editor cannot render file edits or
  terminals with their standard widgets.
- Non-empty client `mcpServers` in `session/new` are silently ignored.

The adapter is a thin bridge over native daemon authority. Two questions are new
authority decisions: whether the adapter may relay a client's permission decision
into the daemon's native permission registry, and whether a client may ask the
daemon to start an MCP server process. Silent treatment of either is not a
decision.

## Decision drivers

1. Native daemon sessions, permission registry, scheduler, and projections stay
   the only authority; the adapter adds no runtime, store, or scheduler.
2. A permission prompt must be answerable; an unanswered permission must fail
   closed through the existing native response path, never hang.
3. Optional ACP surfaces are either implemented honestly or refused explicitly.
   Advertised capabilities match handled methods.
4. Client-supplied processes are not launched without an explicit decision and
   the daemon's MCP trust rules.
5. Stdout stays protocol frames only.

## Considered options

### Option A — Keep cancelling on permission pending and document it

Benefits: no new protocol surface. Costs: an editor driving CodeGG loses every
permission-gated tool, which is most file and command work; the ACP integration
cannot complete real tasks under default approval modes. Rejected.

### Option B — Permission bridge plus explicit refusals (selected)

The adapter sends `session/request_permission` for a native `PermissionPending`
event and maps the client's answer to `CoreRequest::PermissionRespond` with the
existing choices (`allow`, `always_allow`, `deny`, `always_deny`). It
accepts `resource_link` prompt blocks as a bounded text reference. It advertises
`sessionCapabilities` for the session methods it handles and implements
`session/set_mode` or stops advertising modes. It maps projection tool events
and message/todo/usage events. Client `mcpServers` and unsupported prompt block
types are refused explicitly with typed JSON-RPC errors because editor-supplied
MCP process launching has no accepted trust contract.

Benefits: editors can approve tools and complete real work; unsupported inputs
fail loudly instead of silently; no new process-launch authority is created.
Costs: a pending permission now has a new asynchronous wait and correlation path
in the adapter, and the ACP harness expectations must be rebaselined.

### Option C — Accept client `mcpServers` and launch them

Benefits: full editor-configured MCP. Costs: launches an arbitrary process named
by the editor connection inside the daemon with no trust decision for
editor-authored MCP configuration, bypassing the daemon's MCP configuration and
approval path. Rejected in this decision; a later ADR may define a trusted
project-scoped MCP ingestion contract.

## Decision

Adopt Option B.

1. **Permission bridge.** When `event_is_permission_pending` matches the active
   prompt, the adapter sends an ACP `session/request_permission` request to the
   client with the tool name and bounded path, correlated by a JSON-RPC id and
   the native permission event id. A `selected` answer maps
   `allow_once` → `allow`, `allow_always` → `always_allow`,
   `reject_once` → `deny`, `reject_always` → `always_deny`, and is sent as
   `CoreRequest::PermissionRespond`. A `cancelled` answer, a client error, a
   client disconnect, or a closed prompt sends `deny` and cancels the turn.
   The turn is not answered with `-32011` while a permission is pending.
   Only one permission request is outstanding per prompt; a second is refused
   until the first resolves. The bridge never calls the daemon permission
   registry directly.

2. **Prompt content blocks.** `prompt_text` accepts `text` blocks and
   `resource_link` blocks. A `resource_link` contributes a bounded textual
   reference naming its `uri`, `name`, and optionally its description and
   MIME type; the adapter does not read the referenced file. Any other block
   type returns `-32602` naming the type, never a silent drop. The aggregate
   prompt bound stays `MAX_FRAME_BYTES` (1 MiB). `image`, `audio`, and
   `embeddedContext` stay advertised `false`.

3. **Capability truth.** `agentCapabilities` gains
   `sessionCapabilities` advertising exactly the handled session methods
   (`list`, `resume`, `close`, and `loadSession` stays as is). The
   adapter implements `session/list` returning bounded session identities that
   belong to this connection's project bindings, and `session/set_mode`
   answering with the current mode or `-32602` for an unknown mode. It does
   not advertise a capability it cannot serve. `session/delete` and
   `session/set_title` are advertised only if implemented in the same change.

4. **Projection event mapping.** `handle_event` maps
   `ProjectionEvent::ToolStarted` and `ToolCompleted` (and `ToolFailed`)
   into ACP `tool_call` / `tool_call_update` updates with `toolCallId`,
   `title`, `status`, `kind`, `content` (bounded text), `locations`
   when the tool names a workspace file, and `rawInput` only when the safe
   projection provides it. Message chunks map to `agent_message_chunk` with
   visibility preserved; private reasoning stays unprojected. Todo updates map to
   `plan` entries; usage maps to `usage_update`; available commands map to
   `available_commands_update`; mode changes map to `current_mode_update`.
   Unknown native events remain ignored without breaking the stream.

5. **Explicit refusals.** A non-empty `mcpServers` array in `session/new`
   returns `-32602` with a message saying client-supplied MCP servers are not
   supported, and `agentCapabilities.mcpCapabilities` is omitted. An
   unsupported `session/load` mode or option is refused explicitly. Unknown
   notification methods receive no error frame with `id: null`; a notification
   is answered with no frame. `session/cancel` notification receives no
   JSON-RPC result frame.

6. **Harness and verification.** The ACP harness failures at the baseline are
   attributed before fixes: one documented drift is `resolve_acp_agent_index`
   rejecting a selectable agent; each remaining failure or error is either fixed
   in this line or recorded with its baseline attribution. A live stdio drive
   proves `initialize`, `session/new`, a permission-gated tool answered
   through `session/request_permission`, a `resource_link` prompt, a tool-call
   update with `kind`, and `session/list`.

## Consequences

### Positive

- An ACP editor can approve permission-gated tools instead of losing the turn.
- Spec-valid prompt blocks no longer fail for a non-text block.
- Advertised capabilities and handled methods agree.
- Editors get structured tool-call updates for their native widgets.
- No new process-launch authority is introduced.

### Negative

- The adapter gains an outstanding-request map and a pending-permission state
  with timeout and disconnect handling.
- Editor-configured MCP servers and multimodal prompt blocks remain unavailable
  and require explicit refusal handling in clients.

### Neutral or deferred

- Client-supplied MCP servers, image/audio/embedded content, and ACP v2 are
  deferred to later decisions.

## Compatibility and migration

No native protocol, storage, or capability changes. ACP responses only gain
additive capability fields and updates types defined by ACP v1. Existing harness
fixtures that assert the `-32011` cancellation are updated with the new behavior
and baseline attribution recorded.

## Security and reliability implications

The ACP client's permission answer is relayed through the daemon's existing
`PermissionRespond` contract, so native ownership, controller checks, and audit
remain authoritative. Timeout or disconnect fails closed as a denial and cancels
the turn. No file is read for a `resource_link`. No process is launched from
client-supplied MCP configuration. Stdout carries one frame per line only.

## Verification

Focused ACP unit tests for permission request/answer mapping and fail-closed
timeout, `resource_link` acceptance and unsupported block refusal, capability
advertisement, `session/list` and `session/set_mode`, projection tool/plan/
usage mapping, and the `mcpServers` refusal; the existing `cargo test -p codegg
--lib acp` and `cargo test -p codegg-cli --test cli_protocols acp` suites;
one live stdio receipt under `/Users/davidbowman/projects/screenshots/workorder8/receipts/acp-live/`;
`python3 -m unittest discover -s dev/harness_lab/tests` with baseline
attribution recorded; `scripts/verify.sh quick` green.

## Acceptance record

Accepted by the repository owner on 2026-12-21 under the workorder 8 directive
after review of the draft against repository baseline `65cc901b9`. Acceptance
authorizes ACPC001 through ACPC003 only; client-supplied MCP servers remain
refused.

## Supersession

None.

## Source verification

**2026-12-21** — inspected `src/acp.rs` (`run`, `prompt_text`,
`handle_event`, `event_is_permission_pending`, `resolve_acp_agent_index`),
`crates/codegg-protocol/src/core.rs` (`PermissionPending`,
`PermissionRespond`), `src/core/daemon_turns.rs` (permission choice mapping),
`architecture/acp.md`, and `dev/harness_lab/tests` at baseline `65cc901b9`.
