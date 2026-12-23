# ACP v1 Adapter

`codegg acp` is a stdio Agent Client Protocol v1 agent. It is a presentation
adapter, not an execution mode: the daemon owns sessions, turns, providers,
permissions, cancellation, and durable projection replay. With no policy flags
the adapter leaves the daemon preference unchanged. Explicit unattended
overrides use the canonical `RuntimePolicySet` and `ExecutionPolicyGet`
contracts and require `CODEGG_DAEMON_HOME`; they never silently target the
default user daemon.

## Purpose

Translate between the ACP v1 JSON-RPC wire format and CodeGG's native
daemon protocol. The adapter owns only framing and event translation; all
state and execution live in the daemon.

## Where It Lives

| Artifact | Path |
|----------|------|
| Adapter | `src/acp.rs` |
| Entry point | `src/acp.rs::run` |
| CLI | `codegg acp` subcommand |

## How It Works

### Startup and Daemon Attachment

1. Reads JSON-RPC frames from stdin line-by-line (BufReader). A frame
   longer than `MAX_FRAME_BYTES` (1 MiB) is rejected with `-32600` before
   parsing; a frame that is not valid JSON is rejected with `-32700`; a
   frame whose `jsonrpc` is not `"2.0"` is rejected with `-32600`.
2. Responds to `initialize` with protocol version 1, agent info, and
   capabilities (text prompts only; no image/audio/embeddedContext). A
   `protocolVersion` other than 1 is rejected with `-32602`. Every other
   method is gated on `initialize` having succeeded.
3. Daemon attachment is **lazy**: `ensure_client()` calls
   `connect_or_start_daemon()` on first session operation. Initialization
   and diagnostics remain usable when the daemon is unavailable.
4. Explicit policy flags require both `--approval-mode yolo` and
   `--sandbox full-host|workspace-write`. The adapter holds an OS advisory
   lease for the lifetime of the connection, applies policy through the
   daemon, and reads back the effective snapshot before admitting a session
   request. A narrower or unavailable policy fails closed. Harness trials
   use one ACP client per private daemon; external policy writers are outside
   that lease and must not share the trial daemon.

### JSON-RPC Error Codes

| Code | Meaning |
|------|---------|
| `-32700` | Invalid JSON frame |
| `-32600` | Invalid request: frame over 1 MiB, or `jsonrpc` != `"2.0"` |
| `-32602` | Invalid params, including unsupported prompt blocks or non-empty client-supplied `mcpServers` |
| `-32601` | Unsupported request method |
| `-32001` | Daemon unavailable or the connection failed |
| `-32000` | A second concurrent `session/prompt`, or a native daemon rejection |
| `-32002` | Turn admission was not accepted |
| `-32010` | Native turn failed, with bounded failure and usage data |

### Session Lifecycle

The adapter advertises `loadSession` and the supported `close`, `list`,
and `resume` session capabilities. It advertises text-only prompt support
(image, audio, and embedded context are not supported); `mcpCapabilities`
is omitted. A non-empty or malformed `mcpServers` value on `session/new`
is refused with `-32602` before a native session is created. An empty
array is accepted; no client MCP server is launched.

| Method | Behavior |
|--------|----------|
| `session/new` | Requires absolute, existing `cwd`; registers workspace and project, then creates a native session and projection subscription bound to this connection. New bindings are refused at the per-connection session limit. Returns the default mode and may emit available commands from the daemon catalog. |
| `session/load` | Loads a native session and binds it to this connection, replays its snapshot, and emits available commands when the catalog is available. A new binding is refused at the per-connection limit. |
| `session/resume` | Loads and binds without snapshot replay; emits available commands when available. A new binding is refused at the per-connection limit. |
| `session/list` | Returns only sessions opened or loaded on this connection, ordered by creation and bounded by the per-connection limit. Each entry includes known `cwd` and `title`. |
| `session/set_mode` | Accepts only the advertised `default` mode for a session bound to this connection; emits `current_mode_update`. Other modes or unbound sessions are rejected. |
| `session/prompt` | Requires a session bound to this connection; an unbound id is rejected with `-32602` before daemon attachment or turn submission. Supports `text` and display-only `resource_link` prompt blocks; all other block types are named in a `-32602` error. Only one active prompt is supported per connection. |
| `session/cancel` | Requires a session bound to this connection, denies its pending permission requests, then requests native turn cancellation; a notification receives no response frame. |
| `session/close` | Requires a session bound to this connection, denies pending permission requests, requests cancellation, unsubscribes its current projection, and suppresses later updates. It does not delete the native session. |
| `shutdown`, `exit` | Shutdown returns null then exits; exit has no response. |
| `$/cancel_request` | Idempotently denies the matching pending permission and requests cancellation for that prompt. |

Session bindings are connection-local. `session/load` and `session/resume` may bind an
existing native session below the per-connection cap; rebinding an id is allowed
and unsubscribes its previous projection only after the replacement subscription
succeeds. Other per-session control methods require a binding in this connection.

Unknown notifications produce no response frame. Unknown requests return
`-32601` with their request id.

### Turn Lifecycle and Correlation

The adapter supports one active prompt per connection. Before submitting a
turn it drains the event queue and records the highest observed native event
sequence as `submission_event_floor`. After daemon admission, only events
strictly after that floor and for the exact requested session can bind the
prompt.

Turn identity comes from an accepted `CoreResponse::TurnAdmissionReceipt`
or the first eligible `TurnStarted` event through `ActivePrompt::bind_turn`.
Projection updates and terminal events must match that turn. Pre-floor,
neighboring-session, stale-turn, and replayed events are ignored. Projection
matching additionally requires the exact subscription id, session id, an event
sequence above the projection cursor, and an unbound or matching turn id.

`session/cancel`, `$/cancel_request`, and `session/close` share the
idempotent `cancel_if_ready` path. Cancellation received before turn binding
is deferred until the matching turn is identified.

### Event Mapping

The adapter maps daemon and projection events into ACP session updates:

| Native source | ACP update |
|-------------|------------|
| Public `ProjectionEvent::MessageAppended` | `agent_message_chunk` or `user_message_chunk`; private and reasoning messages are omitted |
| `ProjectionEvent::ToolStarted` | `tool_call` with a mapped kind and bounded safe fields |
| `ProjectionEvent::ToolCompleted` / `ToolFailed` | `tool_call_update` with completed/failed status and bounded output text |
| `CoreEvent::TurnStarted` | Turn binding only |
| `CoreEvent::TurnCompleted` | Terminal result; requested cancellation is distinguished from ordinary completion |
| `CoreEvent::TurnFailed` | JSON-RPC error `-32010` with bounded failure and usage data |
| `ProjectionEvent::WorkPlanUpdated` / `CoreEvent::TodoListUpdated` | ACP `plan` entries with bounded text and mapped status |
| Projection turn usage | `usage_update` only when both token counts and context limit are available |
| Daemon command catalog | `available_commands_update` when the catalog is available on new/load/resume |
| `session/set_mode` | `current_mode_update` for `default` |

A tool terminal update is emitted only for a tool call previously recorded as
started in the active prompt. Output and message text are bounded; unknown
native events are ignored. The update payload is nested under the session id.
`codeggArgumentsSha256` is an optional CodeGG extension and does not expose
raw tool arguments. A successful prompt result may include `codeggUsage`
with native turn id and provider-reported counts; absent metrics remain null.
The extension includes no estimated cost.

### Failed-turn evidence

A native turn failure is the JSON-RPC error `-32010` whose `data` payload
carries the redacted failure class and the usage provenance:

| Field | Meaning |
|---|---|
| `kind` | Always `turn_failed`. |
| `sessionId`, `turnId` | The session and turn correlation, unchanged. |
| `codeggFailureCategory` | One allowlisted `TurnFailureCategory` value. `native_failure_unspecified` when the native side projected no category. |
| `codeggUsage` | The token counts observed before the failure, or `null` when no count was available. |
| `codeggUsageReason` | Why the counts are present or absent: `reported`, `not_observed`, `not_provided`, `lost_at_projection`, or `unspecified`. |

The three provenance states are distinct facts and must stay distinct: a turn
that ended before any provider response is `not_observed`; a provider response
that carried no token counts is `not_provided`; a turn that reported token
counts is `reported`. `codeggUsage` is `null` whenever no count is available,
so a missing measurement is never read as zero usage.

The failure payload **never** carries `CoreEvent::TurnFailed.message`. That
message embeds upstream provider text and can carry credentials; it stays in
the local transcript. The category is derived from the typed native error, and
the usage aggregate covers every provider response in the failed run — a turn
that made two metered calls and then failed spent both.

`codeggFailureCategory` and `codeggUsageReason` are CodeGG extensions on an
existing error code. The ACP protocol version, method names, error codes, and
the successful result shape are unchanged.

### Terminal Detection

`event_is_terminal` accepts matching native or projection terminal events
for the bound turn. Known ACP stop reasons pass through; unknown native reasons
map to `end_turn`. Native failures remain JSON-RPC `-32010` errors and are
never fabricated as cancellation or success.

### Permission Bridge

A matching native `PermissionPending` produces one adapter-to-client
`session/request_permission` request per prompt. The request contains the
session id, a bounded tool-call description and path when available, and four
options: `allow_once`, `allow_always`, `reject_once`, and
`reject_always`. Selected options map to native `allow`,
`always_allow`, `deny`, and `always_deny` choices.

Only one permission request may be outstanding for a prompt; a second native
request is denied and the prompt is cancelled. Unknown or late response ids
are ignored. A cancelled or invalid response, JSON-RPC error, or 120-second
timeout sends native `deny` and requests turn cancellation. Session/prompt
cancellation, close, and connection teardown deny pending native requests and
request cancellation where a turn is bound. If the permission request cannot
be written to stdout, the adapter also denies the native request and attempts
turn cancellation before returning the transport error. Native permission
ownership and authorization remain in the daemon.

### Prompt Content Blocks

`prompt_text` accepts text blocks and `resource_link` blocks. A resource
link becomes bounded prompt text containing its name and URI, with bounded
optional description and MIME type. The adapter never reads or fetches the
linked URI. Unsupported block types return an explicit `-32602` error naming
the type. The concatenated prompt remains bounded to 1 MiB.

### Snapshot Replay

`replay_snapshot` replays a `session/load` snapshot in turn order, emitting
only public user and assistant messages. Tool, system, and reasoning messages
are skipped.

### Cleanup on Exit

On orderly shutdown or input disconnect, the adapter denies pending native
permissions, requests cancellation of an active turn, and unsubscribes all
projection subscriptions. Closing a session performs the same permission and
turn cleanup for that session while preserving the durable native session.

## Key Types & APIs

| Type / Function | Purpose |
|----------------|---------|
| `RpcRequest`, `RpcResponse` | Parse request and permission-response JSON-RPC frames |
| `ActivePrompt`, `PendingPermission`, `SessionBinding` | Track prompt correlation, one outstanding permission, and connection-bound sessions |
| `run` | ACP stdio loop, dispatch, permission response handling, timeout and cleanup |
| `permission_request_frame`, `permission_response_decision`, `deny_pending_permissions` | Build and resolve the permission bridge fail-closed |
| `prompt_text` | Convert supported prompt blocks to bounded text without fetching links |
| `acp_agent_capabilities`, `acp_session_list`, `mcp_servers_unsupported` | Build truthful capabilities, bound session listing, and refuse MCP servers |
| `emit_projection_tool_start`, `emit_projection_tool_finish`, `handle_event` | Map correlated projection and native events, deduplicating tool terminals |
| `emit_available_commands`, `acp_plan_entries`, `acp_usage_update` | Map command, plan, and usage updates |
| `terminal_failure_data`, `terminal_usage`, `map_acp_stop_reason` | Produce bounded terminal failure/usage data and ACP stop reasons |

## Configuration Surface

| Constant | Value |
|----------|-------|
| `ACP_PROTOCOL_VERSION` | `1` |
| `MAX_FRAME_BYTES` | `1 MiB` |
| `MAX_ACP_SESSIONS` | `256` per connection |
| `PERMISSION_RESPONSE_TIMEOUT` | `120 seconds` |
| `ACP_TURN_FAILED_CODE` | `-32010` |

The adapter reads resolved configuration for agent selection. No ACP-specific
configuration keys exist. The `model` parameter in `session/prompt`
defaults to `agent::EMERGENCY_DEFAULT_MODEL`.

Explicit unattended overrides are CLI flags, require `CODEGG_DAEMON_HOME`,
and are applied through `RuntimePolicySet` / `ExecutionPolicyGet`. With no
policy flags the adapter leaves daemon preferences unchanged.

## Invariants & Gotchas

- **Presentation only:** daemon requests own session, turn, provider, and permission authority.
- **One active prompt and one pending permission:** duplicate prompt requests are refused; duplicate permission requests fail closed.
- **Resource links are references only:** the adapter represents them as bounded text and never reads or fetches the URI.
- **Client MCP is refused:** no client-supplied server is launched and no MCP capability is advertised.
- **Session listing is connection-bound:** it does not enumerate sessions owned by another ACP connection.
- **Cancellation is fail-closed:** permission timeout, invalid/error/cancelled response, session cancellation, close, and disconnect deny pending native requests and request turn cancellation when possible.
- **No global cwd mutation:** `session/new` canonicalizes an absolute path; the adapter does not call `std::env::set_current_dir()`.
- **Durable sessions survive disconnect:** close removes the ACP subscription, not the native session.
- **Event floors and turn identity are strict:** pre-floor and mismatched events cannot bind or update the active prompt.
- **Event gaps are visible:** a dropped event is reported rather than treated as a complete observation.
- **The policy lease is per daemon root:** concurrent ACP policy trials cannot silently fight over a shared daemon policy.

## Reporting a hole in the event stream

A consumer that pairs a tool call with its completion must be able to tell
"the tool never finished" from "the completion notification was dropped".
The adapter therefore reports a gap in the daemon's event stream on an
**optional**, namespaced session-update kind:

```json
{"sessionUpdate": "codegg_event_gap", "dropped": 12, "source": "daemon_event_stream_gap"}
```

and, when the gap happened during a turn, the turn's own result carries the
count:

```json
{"stopReason": "end_turn", "codeggUsage": {...}, "codeggEventGap": {"dropped": 12}}
```

Both are **additive and optional**:

- no ACP v1 field became **required**;
- a consumer that does not know the `codegg_event_gap` kind ignores it;
- a consumer that does not read `codeggEventGap` sees the same result it saw
  before.

The rule a consumer must follow: **a trial whose observation had a hole in it
is unmeasured.** It is never scored as a completed trial and never scored as a
failure of the subject — it is re-run, under a bounded number of re-runs.
The harness implements that rule in `dev/harness_lab/`.

The two gap sources are different facts and both are carried: a **daemon**
gap is the daemon telling the consumer it dropped events from the stream it
sends, and a **client broadcast** lag is the consumer itself falling behind
the shared broadcast.

## Testing

Focused checks:

```bash
cargo test -p codegg --lib acp
cargo test -p codegg-cli --test cli_protocols acp
cargo test -p codegg-cli --bin codegg acp_policy
python3 -m unittest discover -s dev/harness_lab/tests
```

Inline ACP tests cover event correlation and lifecycle, permission request and
response mappings, the one-pending-per-prompt and timeout helpers, connection-
bound session listing, capabilities and mode/MCP/plan/usage mappings, tool
terminal status, resource-link conversion, unsupported prompt-block errors,
and the aggregate prompt bound.

## Related Docs

- [core.md](core.md) — `CoreClient`, `SocketCoreClient`, daemon lifecycle
- [server.md](server.md) — HTTP/WebSocket transport (separate from ACP)
- [protocol.md](protocol.md) — `CoreRequest`, `CoreResponse`, `CoreEvent`

## Source verification

**2026-12-21** — inspected the current `src/acp.rs` adapter, ACP CLI entry
point, and harness seam. Rechecked the `run`, `permission_request_frame`,
`permission_response_decision`, `prompt_text`, `acp_agent_capabilities`,
`acp_session_list`, `handle_event`, and terminal mapping behavior against
the implementation. Current validation and outstanding environment blockers
are recorded in the ACP v1 parity corrective closure records.

**2026-12-22** — rechecked the session dispatch arms and `MAX_ACP_SESSIONS` in
`src/acp.rs`, plus the `cli_protocols` ACP fixture and harness gate; updated the
connection-binding, cap, and projection-unsubscribe contract above.
