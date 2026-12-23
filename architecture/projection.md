# Session Projection Contract

Status: implemented (M1 — projection contracts and canonical reducer;
M2 — scoped subscriptions, durable replay, daemon integration;
M005 — remote transport isolation; M006 — atomic control delivery;
agent-run/worktree M006 — durable run/worktree/group projection and closure).

Long-term references:

- `plans/000-long-term-specification.md#8-read-only-session-observation`
- `plans/000-long-term-specification.md#14-acp-integration`
- `plans/subsystems/session-projections-roadmap.md`

## Purpose

The projection is a **derived** frontend contract — never a second
session execution authority. The reducer never performs I/O, network,
filesystem, or provider calls. All frontends (local TUI, remote TUI,
observer clients, ACP adapters) consume the same logical session
model rather than re-implementing event interpretation per frontend.

Delegated-run mailbox and journal records are authoritative execution state,
not projection events. A projection or notification may summarize a child
completion for an active owning session, but reconnecting clients recover
from the durable run/control state. Projection consumers must not replay a
journal event as a provider turn or tool invocation.

The same holds for the **delegated-run transcript** (ADR-0051 option B,
`codegg_core::agent_run_transcript`): it is authoritative durable state,
keyed by the run's `AgentRunId`, and it is **not** projected. Nothing about
it crosses a wire today — the store's read API is a Rust API only, and a
delegated run has no `session` row, no session enumeration and no
session-scoped snapshot. The milestone that follows this one (C003) extends
the projection to carry the transcript; until it lands, a frontend that
wants a delegated run's conversation reads the store directly and accepts
that it is not a projection.

## Where It Lives

| Path | Role |
|------|------|
| `crates/codegg-protocol/src/projection/mod.rs` | Module root, re-exports |
| `crates/codegg-protocol/src/projection/caps.rs` | Version/capability negotiation |
| `crates/codegg-protocol/src/projection/limits.rs` | Payload and collection bounds |
| `crates/codegg-protocol/src/projection/dto.rs` | Bounded projection DTOs |
| `crates/codegg-protocol/src/projection/event.rs` | `ProjectionEnvelope`, `ProjectionEvent` (47 variants) |
| `crates/codegg-protocol/src/projection/snapshot.rs` | `SessionProjectionSnapshot` |
| `crates/codegg-protocol/src/projection/reducer.rs` | Deterministic canonical reducer |
| `crates/codegg-protocol/src/projection/adapters.rs` | Bridges `CoreResponse`/`CoreEvent` into projection |
| `crates/codegg-protocol/src/projection/fixtures.rs` | Golden fixtures for tests |
| `crates/codegg-protocol/src/projection/replay.rs` | Durable replay transport types |
| `crates/codegg-protocol/src/projection/controller.rs` | Frontend projection client controller |
| `crates/codegg-protocol/src/projection/consumer.rs` | Non-TUI headless reference consumer |
| `crates/codegg-protocol/src/projection/workstream.rs` | Bounded workstream view adapter |

The durable half of the subsystem lives in `codegg-core`:

| Path | Role |
|------|------|
| `crates/codegg-core/src/projection_replay/mod.rs` | Module root, re-exports |
| `crates/codegg-core/src/projection_replay/store.rs` | SQLite stream/event/checkpoint storage |
| `crates/codegg-core/src/projection_replay/service.rs` | Publish / subscribe / resume / ack service |
| `crates/codegg-core/src/projection_replay/subscription.rs` | In-memory subscription registry |
| `crates/codegg-core/src/projection_replay/publication.rs` | Core-event → projection-event mapping |
| `crates/codegg-core/src/projection_replay/safe_publication.rs` | Visibility classification gate |
| `crates/codegg-core/src/projection_replay/seam.rs` | The daemon's publication seam |
| `crates/codegg-core/src/projection_replay/policy.rs` | Disclosure policy and decisions |
| `crates/codegg-core/src/projection_replay/redactor.rs` | Field-level redaction |
| `crates/codegg-core/src/projection_replay/retention.rs` | Count/age/byte retention and pruning |
| `crates/codegg-core/src/projection_replay/context.rs` | Principal / client / capability context |
| `crates/codegg-core/src/projection_replay/artifacts.rs` | Artifact handles and read outcomes |
| `crates/codegg-core/src/projection_replay/artifact_registry.rs` | Artifact handle registry |
| `crates/codegg-core/src/projection_replay/agent_runs.rs` | Durable run/worktree/group summaries |
| `crates/codegg-core/src/projection_replay/metrics.rs` | Bounded observability counters |
| `crates/codegg-core/src/projection_replay/handle.rs` | Daemon-level `Arc`-wrapped publication helper |

## How It Works

### Versioning and Capability Negotiation

Two constants define the contract surface:

- `PROJECTION_PROTOCOL_VERSION` (`u32 = 1`) — current version.
- `PROJECTION_PROTOCOL_VERSION_MIN` (`u32 = 1`) — minimum
  interoperable version.

`ProjectionCapabilities` carries a `min_version..=max_version` range plus
two booleans: `supports_incremental_events` and `supports_unknown_fields`
(both default `true` via serde). The negotiated version is the
intersection of the two sides' ranges. Versions outside the range produce
`ReducerError::UnsupportedProtocolVersion`.

The capability identifier is `PROJECTION_CAPABILITY =
"session_projection.v1"`.

### Bounded Payload and Collection Limits

All projection DTOs honour explicit caps declared in
`projection::limits`:

| Constant | Bound |
|----------|-------|
| `MAX_PROJECTION_SESSIONS` | 16 |
| `MAX_PROJECTION_MESSAGES` | 256 per turn |
| `MAX_PROJECTION_RECENT_TOOLS` | 32 per turn |
| `MAX_PROJECTION_PENDING_PERMISSIONS` | 16 |
| `MAX_PROJECTION_PENDING_QUESTIONS` | 16 |
| `MAX_PROJECTION_RUNS` | 32 |
| `MAX_PROJECTION_ARTIFACTS` | 32 |
| `MAX_PROJECTION_JOBS` | 32 |
| `MAX_PROJECTION_TOOL_PROGRAMS` | 32 |
| `MAX_PROJECTION_CALL_PAGE_SIZE` | 32 |
| `MAX_PROJECTION_TOOL_PROGRAM_CALLS` | 128 |
| `MAX_PROJECTION_NOTIFICATION_BOUND` | 16 |
| `MAX_PROJECTION_SUBAGENTS` | 16 |
| `MAX_PROJECTION_SESSION_SUBAGENTS` | 32 |
| `MAX_PROJECTION_DISPLAY_NAME_BYTES` | 32 |
| `MAX_PROJECTION_DESCRIPTOR_BYTES` | 256 |
| `MAX_PROJECTION_SUBAGENT_DESCRIPTOR_BYTES` | 8,192 (`SUBAGENTS × DESCRIPTOR_BYTES × 2`) |
| `MAX_PROJECTION_AGENT_RUNS` | 64 |
| `MAX_PROJECTION_WORKTREES` | 32 |
| `MAX_PROJECTION_RUN_GROUPS` | 32 |
| `MAX_PROJECTION_CONVERGENCES` | 32 |
| `MAX_PROJECTION_DIAGNOSTICS` | 32 |
| `MAX_PROJECTION_DIFF_LINES` | 64 |
| `MAX_PROJECTION_STRING_BYTES` | 4,096 |
| `MAX_PROJECTION_TOOL_ARGS_BYTES` | 8,192 |
| `MAX_PROJECTION_TOOL_OUTPUT_BYTES` | 8,192 |
| `MAX_PROJECTION_RUN_SUMMARY_BYTES` | 2,048 |
| `MAX_PROJECTION_TRUNCATION_MARKER_BYTES` | 64 |
| `MAX_PROJECTION_TRANSCRIPT_PAGE_BYTES` | 8,192 (M002 tail-read page) |
| `MAX_PROJECTION_TRANSCRIPT_PAGE_ROWS` | 64 (M002 tail-read page) |
| `MAX_PROJECTION_TRANSCRIPT_WATERMARKS` | 64 (M002 per-run watermarks) |

Strings exceeding their bound are truncated with
`TRUNCATION_MARKER` (`"\u{2026}[truncated]"`) rounded to the nearest
UTF-8 char boundary. Tool arguments/outputs exceeding caps become
`TruncatedArguments` / `TruncatedOutput` variants.

### Visibility Classification

Every payload field carries a `VisibilityClass` tag:

- `Public` — visible to any frontend (default).
- `ClientLocal` — active client only (subagent task ids, diagnostics).
- `Internal` — never serialized (reducer drops before publishing).
- `Sensitive` — must be redacted before leaving daemon (Milestone 3
  lands the full policy).

### Canonical Reducer

`ProjectionReducer` is pure and deterministic. It accepts a bounded
`SessionProjectionSnapshot` and an ordered stream of
`ReducerEventInput`. Each input yields one `ApplyOutcome`:

| Outcome | Meaning |
|---------|---------|
| `Applied` | Snapshot updated. |
| `Duplicate` | `event_seq` at or below snapshot's. |
| `ScopeMismatch` | `session_id` does not match. |
| `Reconciled` | Impossible transition; diagnostic recorded. |
| `ResyncRequired { from_event_seq, current_seq }` | Full resync requested. |
| `Error(ReducerError)` | Protocol version or seq regression. |

Lifecycle invariants:

- Persisted row sequence is the stream-local authority. Stored
  envelopes are rewritten to their own stream's row sequence on
  persist, and the same rewritten envelope feeds live delivery, so
  replay and live agree on cursors, gap detection, and replay ranges.
  The daemon-global log sequence never appears on the wire as a
  stream cursor (M004 live-turn: global seqs on stream rows made every
  post-snapshot event look like a history gap).
- A replay/continuation on an already-live owned subscription is a
  continuation, not a birth: the daemon delivers the batch and leaves
  the live receiver/forwarder untouched instead of re-running
  activation (which trips `InvalidLifecycle(Live)` and destroys the
  healthy subscription).

- Two compliant reducers with the same `(snapshot, events)` produce
  equivalent serialized snapshots.
- Out-of-order transitions do not panic; they record a diagnostic
  and return `Reconciled`.
- The reducer never performs I/O.
- Concurrent readers may share immutable snapshot clones; one writer
  applies ordered events per projection instance.

`ProjectionState` is the public extension trait that exposes the
snapshot helpers (`upsert_secondary`, `push_recent_turn`). External
implementations MUST go through these helpers.

### ProjectionEvent (48 variants)

| Family | Variants |
|--------|----------|
| Session | `SessionActivated` |
| Turn | `TurnStarted`, `TurnCompleted`, `TurnFailed` |
| Message | `MessageAppended`, `ReasoningAppended` |
| Tool | `ToolStarted`, `ToolCompleted`, `ToolFailed` |
| Permission | `PermissionPending`, `PermissionResolved` |
| Question | `QuestionPending`, `QuestionResolved`, `LspDiagnosticsUpdated` |
| Subagent | `SubagentStarted`, `SubagentProgress`, `SubagentCompleted`, `SubagentFailed` |
| Durable agent run | `AgentRunUpserted`, `AgentRunProgress`, `AgentRunTerminal`, `AgentRunControlUpdated`, `AgentRunTranscriptAdvanced` |
| Worktree/group | `WorktreeUpserted`, `AgentRunGroupUpserted` |
| Convergence | `ConvergenceUpserted` |
| File | `FileChanged` |
| Run | `RunStarted`, `RunProgress`, `RunArtifactCreated`, `RunCompleted`, `RunDenied` |
| Job | `JobUpserted`, `JobRemoved` |
| Tool Program | `ToolProgramSubmitted`, `ToolProgramTerminal`, `ToolProgramAdmitted`, `ToolProgramStarted`, `ToolProgramProgress`, `ToolProgramWaitingForCall`, `ToolProgramWaitingForJob`, `ToolProgramRetryBackoff` |
| Selection | `TokenUsageUpdated`, `ModelSelected`, `AgentSelected` |
| Meta | `Diagnostic`, `ResyncRequired`, `Unknown` |

Subagent events carry a generation-safe `child_instance_id` minted at worker
dispatch and an optional immutable `originating_turn_id`. The session snapshot
keeps a separately bounded `subagents` collection (32 entries); the bounded
per-turn `agent_tree` remains a conversational compatibility view. Durable
`run_id` and `job_id` associations are explicit and never inferred from the
numeric worker task id. A daemon-local active-child registry supplies late
session snapshots for ephemeral workers; it starts empty after restart, while
AgentRunStore and JobStore rebuild durable work. Capacity is live-first and
reports an omission diagnostic when all retained child slots are live.

### Adapter Layer

`projection::adapters` bridges existing `CoreResponse` snapshot
variants and `CoreEvent` families:

- `snapshot_from_snapshot_session` — builds projection from
  `CoreResponse::SnapshotSession`.
- `snapshot_from_daemon` — from `CoreResponse::SnapshotDaemon`.
- `snapshot_from_session_snapshot` — from `SessionSnapshot`.
- `projection_events_from_core` — converts `CoreEvent` into
  projection events.
- `projection_envelopes_from_core` — wraps events in envelopes.

Adapters never replace existing core events. They add the projection
surface as an additive layer.

### Replay and Durable Subscriptions (M2)

`projection::replay` defines the transport-neutral replay protocol:

- `ProjectionStreamId`, `ProjectionSubscriptionId` — opaque IDs.
- `ProjectionStreamDescriptor` — durable stream metadata.
- `ProjectionCursor` — client-held cursor for resume.
- `ProjectionReplayBatch` — batch of replayed events with optional
  snapshot.
- `ProjectionSnapshotBundle` — `One`, `BoundedSessionList` (with a
  `truncated` flag) or `LspDiagnostics` (a diagnostics subscriber has no
  session snapshot, so it carries the project-scoped content and starts
  from the resync authority rather than an empty view).
- `ProjectionAck` — acknowledgement of processed events.
- `ProjectionArtifactReadRequest/Response` — bounded artifact reads.

Replay caps: `MAX_REPLAY_EVENTS = 512`, `MAX_REPLAY_BYTES = 1 MB`,
`MAX_REPLAY_EVENT_BYTES = 64 KB`.

### Frontend Controller (M2)

`ProjectionClientController` is a transport-neutral state machine
that:

1. Negotiates projection capabilities with the daemon.
2. Selects a `ProjectionMode` (`ProjectionPrimary`,
   `RawCompatibility`, or `Unsupported`).
3. Subscribes to scoped projection streams.
4. Applies events through the canonical reducer.
5. Acknowledges cursors with bounded cadence.
6. Handles resync / restart / version mismatch.

Key constants: `MAX_CONTROLLER_SUBSCRIPTIONS = 16`,
`MAX_OUTSTANDING_LAG = 1024`, `DEFAULT_ACK_CADENCE = 16`.

### Headless Reference Consumer (M008)

`projection::consumer::HeadlessProjectionConsumer` is a small non-TUI
consumer of the canonical `CoreResponse` projection surface. It is intended
for automation, observer clients, and protocol acceptance tests. The
authenticated transport remains responsible for establishing the connection;
the consumer negotiates projection capabilities, installs a single-session
snapshot, applies ordered events, and emits typed subscribe/resume/ack/artifact
requests for the transport to send.

The consumer retains only bounded ephemeral state and the last accepted
`ProjectionCursor` across a disconnect. It treats duplicate events as
idempotent, turns sequence gaps and stream mismatches into explicit resync
state, ignores internal reasoning and non-public diagnostics, and accepts
artifact bodies only when the handle is project-scoped and the read is within
the 64 KiB protocol limit. `session_is_terminal()` and
`run_is_terminal()` expose terminal observation without creating execution
authority or importing TUI state.

### Remote Transport Isolation (M005)

`ProjectionConnectionState` is a transport-neutral transient owner
shared by Unix socket, `/core`, and `/tui` adapters. It bounds
subscriptions, artifact reads, diagnostics, and reconnect generations.

Raw event forwarders explicitly discard
`CoreEvent::ProjectionStreamEvent`. Projection-private envelopes
originate only from the receiver owned by the matching authenticated
connection.

Discarding is a **transport boundary** rule, not a rule that projection
data is never consumed. A generic forwarder must not carry one
connection's envelopes into another connection's frame, because the
envelopes are scoped to a subscription that connection itself
established and the daemon authorized. The frontend that *owns* such a
subscription is required to consume its envelopes — it is the only party
allowed to see them.

### Daemon-attached seeding and live delivery

Two frontends consume projections and they must both seed the controller:

- **WS-attach** receives `ProjectionReplay` / `ProjectionEvent` frames on
  `remote_event_rx` and installs them via `install_replay`.
- **Daemon socket** (`codegg`, the default) establishes the subscription
  through `ProjectionSubscribe` and receives live envelopes as
  `CoreEvent::ProjectionStreamEvent` on the core-event channel.

`ProjectionSubscribed` carries an authoritative
`ProjectionSnapshotBundle`. That snapshot must be installed, not
discarded: the daemon sends current state *at subscribe time*, so a
frontend that drops it knows only what changed after it attached, and an
otherwise healthy session projects as empty until some unrelated live
event happens to arrive.

Two consequences are load-bearing:

- `apply_core_event` must have a `ProjectionStreamEvent` arm. Falling
  through to a catch-all `_ => false` silently discards live envelopes,
  which looks identical to a projection that has nothing to report.
- `active_snapshot()` must not require `active_tab_id`. The
  daemon-attached TUI subscribes per session and never switches a project
  tab, so that id is legitimately `None`. With exactly one live
  subscription the stream is unambiguous and must be returned; with two or
  more it must stay `None`, because guessing would attribute another
  session's jobs to the visible one.

### Atomic Control Delivery (M006)

Remote projection control responses are critical writer operations.
The adapter serializes the frame, enqueues on a bounded control channel,
and waits for a bounded writer receipt. `Initializing -> Live` completes
only after that receipt.

The bound is `CRITICAL_DELIVERY_TIMEOUT` = 500 ms
(`src/core/transport/projection.rs:25`), applied by
`bounded_critical_delivery` to every critical send. A control frame is
never treated as delivered merely because it was serialized or queued: the
owning writer must acknowledge the write. A timeout yields
`CriticalDeliveryError::Timeout`, which rolls the subscription back
rather than leaving a half-activated stream behind.

### Durable Replay Storage (codegg-core)

The protocol crate owns the *contract*; `codegg-core/src/projection_replay/`
owns the *durability*. Three SQLite tables back the subsystem
(`crates/codegg-core/src/session/schema.rs`):

- `projection_stream` — one row per stream (`kind` is `session` or
  `project`), carrying `next_seq`, `retention_floor_seq`,
  `high_water_seq`, `latest_checkpoint_seq`, `binding_revision`,
  `projection_version` and a `lifecycle` (`active`, `rebound`,
  `invalidated`).
- `projection_event` — the durable event log, one row per published
  envelope, carrying `event_seq`, `event_kind`, `visibility_class`,
  `payload_json`, `payload_bytes` and `source_core_seq`.
- `projection_checkpoint` — bounded snapshots
  (`snapshot_json`, `snapshot_bytes`) that let a reader skip replaying
  from the stream head.

`ProjectionReplayService` owns event publication: it maps core events
through the M1 adapters, persists each accepted event transactionally
**before** live delivery, then fans out to the in-memory
`SubscriptionRegistry`. Sequence allocation and subscriber lifecycle
are also service responsibilities; retention maintenance prunes events and
checkpoints.

The daemon writes one checkpoint after each durable terminal turn event
(`src/core/daemon_refresh.rs::checkpoint_terminal_projection`), using that
event's stream sequence. During session snapshot construction,
`src/core/daemon_refresh.rs::projection_snapshot_for_session` seeds turn
history and its cursor from the newest checkpoint at or below high water,
then reduces forward within the existing replay caps. Missing retained events produce a
bounded `history_gap` diagnostic; a stream without a checkpoint keeps the
existing empty-turn seed. TUI rendering does not read the checkpoint store.

`ProjectionPublicationSeam` is the daemon-facing wrapper: it resolves
the stream binding (`resolve_binding`), applies the disclosure context,
and publishes. The daemon installs it in `src/core/daemon_construct.rs`
when a SQLite pool is available, and spawns a background task that calls
`maintenance_tick` every 300 s.

Disclosure is gated before anything is written: `safe_publication`
classifies each `CoreEvent` into a `SafePublicationClass` and maps it to
a `VisibilityClass`; `ProjectionAccessPolicy` (default
`DefaultAccessPolicy`) returns a `DisclosureDecision` with a
`DisclosureReason`; and `ProjectionFieldRedactor` redacts the fields the
decision allows. `ProjectionAccessContext` carries the principal,
client id, capability set and transport class that the decision is
evaluated against.

Retention defaults (`RetentionPolicy::default()`): 20,000 events / 64 MiB
/ 7 days per session stream, 50,000 events / 128 MiB / 7 days per project
stream, a 64 KiB hard per-event byte cap, and at most 4 checkpoints per
stream. Maintenance prunes checkpoints; terminal turns produce them.

### Durable delegated-run projection (agent-run/worktree M006)

`AgentRunSummary`, `WorktreeSummaryProjection`, and
`AgentRunGroupSummaryProjection` are bounded, additive frontend summaries of
the authoritative `AgentRunStore`, `WorktreeService`, and group service. They
carry typed opaque IDs, lifecycle/control state, authoritative durable depth,
branch/base/result commit, validation and attention summaries; prompts,
mailboxes, hidden reasoning, credentials, and full artifacts are not projected.
The daemon builds reconnect/resync snapshots from those stores,
while scheduler and group transitions publish the same summaries as projection
events.

#### The delegated run's transcript (C003)

`AgentRunSummary` carries one body field: `transcript`, the delegated run's
**recorded conversation**, as the durable transcript store (ADR-0051 option B)
recorded it.

- **The bound is on the type.** `AgentRunTranscriptProjection::MAX_BYTES` is
  `MAX_PROJECTION_TRANSCRIPT_BYTES` (8 KiB of body) and `MAX_ROWS` is
  `MAX_PROJECTION_TRANSCRIPT_ROWS` (64 rows). `AgentRunTranscriptProjection::checked`
  **refuses** a payload over either bound; it is never silently shortened, and
  `AgentRunSummary::normalise` drops an over-bound payload rather than
  shipping a shortened one that reads as the whole conversation.
- **The read is bounded at the store.** The adapter
  (`codegg_core::projection_replay::agent_run_summary_with_transcript`) asks the
  store for one page and honours the DTO's bound at the seam. It never loads a
  whole transcript in order to truncate it afterwards.
- **Completeness is a statement, not an implication.**
  `AgentRunTranscriptProjection` is `Absent`, `Complete { entries }` or
  `Truncated { entries, truncation }`, and the truncation carries the ordinal
  the next entry would carry, how many recorded entries are omitted, and
  whether the run's own recording stopped at the store's per-run bound.
  "Absent" and "complete" are different facts: a reader must be able to tell
  "nothing was recorded" from "everything that was recorded is here".
- **`None` is a fourth thing.** The field is `Option<...>` and defaults to
  absent, so a summary built for a lifecycle event — or written by a daemon
  older than this milestone — carries no transcript at all, and the client
  degrades to the run inspector. An older client that does not know the field
  ignores it.
- **Redaction happens once, at write.** The stored body is already redacted.
  Nothing at the seam redacts again: a second recogniser is a second set of
  holes.
- **The routing is the session snapshot's.** The transcript is attached by
  `CoreDaemon::projection_snapshot_for_session`, the session-scoped snapshot
  builder, and by nothing else. The snapshot lists the session's runs by
  `session_id`, so a client bound to another session cannot receive another
  session's runs — and therefore not their transcripts.
  `scripts/check_projection_publication_seam.sh` pins the single producer.
- **The wire bound is covered.** `scripts/check_websocket_bounds.py` proves the
  worst case — `MAX_PROJECTION_AGENT_RUNS` runs each carrying
  `MAX_PROJECTION_TRANSCRIPT_BYTES` — fits inside `WS_MAX_MESSAGE_SIZE`.

Run-group summaries include an additive owner discriminator (`turn` or `run`)
and, for turn-owned groups, bounded originating session/turn identifiers.
Older snapshots deserialize with the fields absent. These fields describe
ownership only; they do not grant control authority, which remains enforced by
the durable group/control services.

Member-terminal reconciliation publishes an `AgentRunGroupUpdated`
`AppEvent` (`crates/codegg-core/src/bus/events.rs:396`), which the
adapter projects as `AgentRunGroupUpserted`, for the authoritative
recomputed summary, including terminal summaries reached
without a later status_group request. The event's session routing comes from
the persisted turn owner or the owner run's originating task. Terminal live
follow-up delivery is separately claim-gated by durable group notification
state, so replay can refresh projections without duplicating user messages.

### The delegated-transcript advisory (M002)

M002 adds two things to this surface: an **authorized tail read** of a
delegated run's recorded transcript, and a **body-free advisory** that says
the transcript grew.

#### The advisory

`ProjectionEvent::AgentRunTranscriptAdvanced { run_id, ordinal,
recording_stopped, at }` is the projection form of
`CoreEvent::AgentRunTranscriptAdvanced`. It is body-free by contract: a run
id, the run's committed high-water ordinal, and a flag. It carries no text,
no tool arguments, no provider reasoning, and no credentials. The transcript
itself crosses only through the authorized page read, which is gated on
ownership and on the `session.read` capability.

The reducer's job here is deliberately small. It updates a **bounded dirty
watermark** — `SessionProjectionSnapshot::transcript_watermarks`, at most
`MAX_PROJECTION_TRANSCRIPT_WATERMARKS` entries — and nothing else. It never
invents a transcript entry, and it never claims a run's transcript is
complete. The watermark is monotonic per run: the canonical storage ordinal
dominates, so a duplicate or out-of-order advisory never moves it backwards,
and a run whose recording stopped stays stopped.

A watermark does not require the run to be known to the snapshot: a hint can
legitimately arrive before the run's summary does, and dropping it would lose
the signal for no reason.

#### The producer's coalescing, and the quiet-run bound

The advisory is published **after** the row is committed, and a run that
appends in a tight loop does not produce one advisory per row: the
coalescer in `src/agent/transcript_publisher.rs` collapses a run's appends
under a bounded row cap (`ADVANCE_ROW_CAP`) and a bounded interval
(`ADVANCE_INTERVAL`), and a run's recording-stopped state publishes
immediately because it is that run's last word.

Coalescing has a cost, and the producer pays it deliberately. A run that
commits one to seven rows and then goes **quiet** — a child blocked inside a
tool — would otherwise hold those rows until the next append, the
recording-stopped state, or the run's completion. A follower that already
read the run's first high-water has no reason to read again, so the
watermark would never arrive.

The producer therefore owns **one** bounded timer. It waits for the earliest
deadline at which a coalesced advance becomes due, publishes what is due,
and waits again, so a quiet run's committed watermark reaches its
subscribers within one interval of the run's last published advisory — with
no further append and no run completion. This is a *producer* timer, not a
frontend poll: the TUI still reads only on a hint, a tab boundary, or a
terminal run, and there is still no timer on the TUI side.

The timer is bounded in the ways that matter: it is **one** task per
publisher and never one per append; it holds no state of its own — the
coalescing map is the state — and it ends when the publisher is dropped; it
never holds the coalescing lock across an `await`; and it publishes only the
highest committed ordinal, never one below the watermark already published
for that run.

#### Forward compatibility of the additive variant

The audit this change required, in full:

- `ProjectionEvent` is `#[serde(tag = "kind", rename_all = "snake_case")]`.
  There is **no** `#[serde(other)]` and **no** custom `Deserialize`. Serde's
  internally-tagged enums *error* on an unknown tag — they do not ignore it.
- `CoreEvent` is `#[serde(tag = "type", rename_all = "snake_case")]`, with
  the same property.
- The repository's stated policy — "Unknown variants map to `Unknown
  { variant_name, notice }`" — is implemented **server-side**: the
  projection adapter's fallback arm maps an unmapped `CoreEvent` to
  `ProjectionEvent::Unknown`, and the reducer records a bounded diagnostic
  for it. It does not, on its own, make an old *client* tolerant of a new
  wire tag.
- What does make an old client tolerant is the **transport**: an
  undecodable frame is skipped with a warning rather than fatal
  (`crates/codegg-client/src/local.rs`, `src/core/transport/daemon_socket.rs`
  — `if let Ok(frame) = …`), and the legacy `/tui` protocol drops a
  `CoreEvent` it has no arm for (`src/server/ws.rs`,
  `convert_core_event_to_tui`).
- `PROJECTION_PROTOCOL_VERSION` stays at **1**. The negotiated version is
  not threaded into the publication path (the envelope's `protocol_version`
  is stamped literally), so a version-gated emission is not currently
  expressible; and the new variant changes no existing variant's shape, so a
  consumer that cannot parse it skips it instead of mis-parsing it.

**Therefore**: an additive variant is *ignored* by an older consumer rather
than fatal, and it is never fatal to the connection. A newer consumer
handles the new arm explicitly, and an older consumer of a newer daemon
simply does not receive the hint — which is exactly the intended
degradation, because the hint is advisory and the durable store remains the
truth. The one thing that must not happen is a new variant *changing* an
existing variant's shape; that is why the advisory is a **new** variant and
not a new field on `AgentRunSummary`.

### Bounded workstream view (agent-workstream-blackboard M002)

`projection::workstream::project_workstream` derives an `AgentWorkstreamSnapshot`
from one already authorized `SessionProjectionSnapshot`. Its revision is the
source snapshot's `event_seq`, so reconnect and restart use the existing
snapshot/replay cursor and do not introduce another journal or polling loop.
The pure adapter joins a run group to at most 16 run, job, and worktree facts;
missing or mismatched run facts are listed as unavailable, and linked jobs or
worktrees distinguish unavailable records from observed state. The response
omits task descriptions, job summaries, terminal prose, paths, prompts, and
logs. It grants no control authority and performs no storage access.

Agent Workstream Blackboard M003 adds `project_workstream_with_claims`, which
accepts bounded claims and dependency summaries supplied by the authorized
group reader. It filters them to the source project/workspace/group and caps
claims at 128 and projected dependency edges at 512. This is a derived view;
the daemon claim store remains authoritative for revisions and ownership.

M004 adds claim/dependency summaries to authorized run-group projection
updates for display. A complete refresh carries `workstream_claims_updated_at`;
ordinary group lifecycle updates preserve the last complete board, while an
explicit refresh with empty lists clears released claims. These fields confer
no authority. Child loops receive same-group global-bus events only as
push hints, reduced to an allowlist and injected as untrusted user data at a
provider boundary. They restore membership from the durable group store after
restart, filter by the originating session, and emit a continuity-gap notice
when the bounded event stream has a gap. The task board remains the canonical
read path and identifies itself as snapshot-only when no replay cursor exists.

The reducer only upserts derived state. It never sends a message, cancels a
run, allocates a worktree, or submits a job. Existing numeric subagent events
and `task get` remain compatibility adapters for the migration window; new
clients should use typed run IDs, `wait`/group joins, and push notifications.
Older snapshots deserialize with empty durable-run/worktree/group collections
because the new fields are serde-defaulted, and older clients ignore the
additive fields/events through the existing negotiated protocol.

### Fixtures and Independent Consumers

`projection::fixtures` provides golden snapshots and event scripts:
`idle_snapshot`, `active_turn_snapshot`, `completed_snapshot`,
`permission_pending_snapshot`, `project_summary_fixture`,
`active_turn_event_script`, `permission_event_script`,
`completed_event_script`, `subagent_event_script`,
`file_change_event_script`, `job_event_script`,
`question_event_script`, plus `fixture_reducer_config` and
`envelope_from_event`.

The canonical reducer and the headless consumer are the production owners of
projection interpretation. Two independent consumers are exercised by the
test corpus:

1. In-crate reducer tests in `projection::reducer::tests`.
2. Root integration test `tests/core_daemon/headless_projection_consumer.inc` drives
   `HeadlessProjectionConsumer` with typed capability, subscribe, replay,
   resume, terminal-state, and artifact responses.

The former `tests/session_projection_consumer.rs` binary was consolidated
into `tests/session_family/projection_consumer.inc` (M004) and is now
reachable through the `session_family` target. It remains a bounded
equivalence fixture for the existing TUI-shaped adapter; it is not the
headless consumer or a second projection protocol.

## Key Types & APIs

| Type | File:line | Purpose |
|------|-----------|---------|
| `ProjectionCapabilities` | `caps.rs:40` | Version negotiation |
| `SessionProjectionSnapshot` | `snapshot.rs:29` | Bounded session snapshot |
| `ProjectionReducer` | `reducer.rs:236` | Canonical pure reducer |
| `ReducerEventInput` | `reducer.rs:143` | Lightweight reducer input |
| `ApplyOutcome` | `reducer.rs:112` | Reducer application result |
| `ProjectionEvent` | `event.rs:128` | 47-variant event enum |
| `ProjectionEnvelope` | `event.rs:54` | Event envelope with metadata |
| `ProjectionStreamScope` | `event.rs:40` | Session/Project/Workspace/Daemon |
| `ProjectionClientController` | `controller.rs:219` | Frontend state machine |
| `HeadlessProjectionConsumer` | `consumer.rs` | Non-TUI snapshot/replay/resume/artifact consumer |
| `ProjectionMode` | `controller.rs:83` | ProjectionPrimary/RawCompat/Unsupported |
| `ProjectionStreamId` | `replay.rs:41` | Opaque stream identifier |
| `ProjectionCursor` | `replay.rs:107` | Client cursor for resume |
| `ProjectionReplayBatch` | `replay.rs:177` | Replay event batch |
| `ToolProgramSummary` | `dto.rs:928` | Background tool program state |
| `ToolProgramDetail` | `dto.rs:1053` | Full tool program inspection |
| `ToolProgramCallPage` | `dto.rs:1024` | Paginated call history |
| `VisibilityClass` | `dto.rs:28` | Public/ClientLocal/Internal/Sensitive |
| `ProjectionReplayService` | `projection_replay/service.rs:78` | Publish/subscribe/resume/ack service |
| `ProjectionReplayStore` | `projection_replay/store.rs` | SQLite stream/event/checkpoint storage |
| `SubscriptionRegistry` | `projection_replay/subscription.rs:77` | In-memory subscription registry |
| `ProjectionPublicationSeam` | `projection_replay/seam.rs:147` | Daemon-facing publication seam |
| `RetentionPolicy` | `projection_replay/retention.rs:6` | Count/age/byte retention bounds |
| `ProjectionAccessPolicy` | `projection_replay/policy.rs:146` | Disclosure policy trait |
| `DisclosureDecision` | `projection_replay/policy.rs:84` | Allow / deny with a reason code |
| `ProjectionFieldRedactor` | `projection_replay/redactor.rs:312` | Field-level redaction |
| `ProjectionAccessContext` | `projection_replay/context.rs:281` | Principal/client/capability context |
| `ProjectionArtifactRegistry` | `projection_replay/artifact_registry.rs` | Artifact handle registry |
| `ProjectionReplayMetrics` | `projection_replay/metrics.rs:9` | Bounded observability counters |

## Configuration Surface

No runtime configuration. All limits, versions, and caps are
compile-time constants. The projection protocol version is bumped
when additive changes land that the reducer MUST interpret.

## Background job visibility

The default `/core` TUI owns one projection subscription for its active
session. It negotiates projection support, installs the authorized
`ProjectionSubscribed` snapshot, applies only envelopes matching that
subscription and stream, and acknowledges at the controller's existing
cadence. Events arriving while the UI loop is applying the subscribe response
are retained in a bounded queue and drained after snapshot installation. A
switch or reconnect clears the prior generation and takes a fresh snapshot.
The TUI presents loading and unavailable states separately from an
authoritative empty snapshot. `/observe` remains an independent read-only
subscription.

`JobSubmissionService` publishes `JobCreated` after durable creation and
successful scheduler enqueue, covering direct tool submissions and the
`CoreRequest::JobSubmit` path through the same seam. Scheduler admission and
release events publish owner-scoped started and terminal transitions after
resolving the durable `JobRecord`; ownerless lifecycle events are dropped with
a diagnostic. Session snapshot assembly queries `JobStore` by owner, selects
live jobs before recent terminals, and reports bounded truncation or read
failure diagnostics. `JobUpserted` merge rules prevent delayed created/running
events from regressing a later state, while a new retry attempt may reopen a
terminal job.

This lifecycle stream complements the durable
`SessionEvent::JobTerminalNotification` completion history. It does not add a
frontend database query or polling loop. The `job` model tool continues to
provide cancel/wait/inspect over the same store. Reconnect currently obtains a
fresh snapshot rather than resuming from a retained primary-TUI cursor.

C004 adds one additive live hint on the same durability: a persisted,
session-scoped `CoreEvent::BackgroundJobCompleted` (identity, kind,
terminal status, bounded redacted summary; `Safe` publication) published
immediately after the notice commits, without waiting for the next turn.
Reconnect and daemon restart replay the identical notice id/status exactly
once via `core_event_log`; the notice row (plus next-turn session event)
remains the authority and the toast is never a second database.

The hint adapts to the existing session job list for projection
consumers (ADR-0031 slice): `projection_events_from_core` maps
`BackgroundJobCompleted` to `ProjectionEvent::JobUpserted` (terminal
state/summary, session-scoped; `workspace_id` empty by the same
convention as the `JobStarted`/`JobCompleted` arms — the envelope
carries no workspace and adapters must not fabricate one), so
desktop/remote clients observe the terminal on their authorized
`ProjectionSubscribe`/`Resume` stream with no new event type and no new
authority. The native TUI renders the same event as a session-scoped
info toast (`apply_core_event`; foreign sessions never toast). Crash
between the notice commit and the hint publish heals by bounded startup
reconciliation (`reconcile_idle_completion_hints`, deduped by notice
id — never a second notice, never a turn); the forwarder skips hints
already persisted (cross-instance duplicate absorption).

## Invariants & Gotchas

1. **Derived, not authoritative**: The projection is never a second
   session execution authority. The reducer never performs I/O.

2. **Deterministic**: Two compliant reducers with the same
   `(snapshot, events)` MUST produce equivalent serialized snapshots.

3. **Additive-only**: New `ProjectionEvent` variants MUST NOT cause
   existing reducers to reject older events. Unknown variants map to
   `Unknown { variant_name, notice }`.

4. **No credentials in DTOs**: The adapter layer never imports
   `SecretInput` / `SecretInputRef` types. Tool outputs exceeding
   bounds become `TruncatedOutput`.

5. **Transport isolation**: Raw event forwarders discard
   `ProjectionStreamEvent`. Projection-private envelopes originate
   only from the matching authenticated connection's receiver. The
   connection's **own** frontend still consumes them — see "Daemon-attached
   seeding and live delivery".

6. **Publication is retried, not dropped**: `SeamProjectionSink::publish`
   (`src/core/daemon_construct.rs`) retries bounded times (3 attempts,
   50 ms apart) when the failure is transient SQLite lock contention,
   and gives up immediately otherwise.
   The daemon's pool runs several connections against one WAL database, so
   a writer can collide with a reader's snapshot; `busy_timeout` does not
   cover the WAL snapshot-conflict variant (`SQLITE_BUSY_SNAPSHOT`, 517).
   Logging a warning and discarding was how the projection ended up
   permanently short of job and subagent lifecycle events: `JobUpserted`
   stopped appearing entirely while jobs kept being created, and the
   frontend then had nothing to show for work that was genuinely running.

7. **RenderFrame unsupported**: The `/tui` protocol does not support
   `RenderFrame`. It is event/state-driven via `TuiCommand`.

8. **Protocol version 5**: The `/tui` protocol version is 5.
   Projection-primary clients negotiate before using resume,
   acknowledgement, or unsubscribe.

## Testing

```bash
# Inline unit tests (caps, limits, dto, event, snapshot, reducer,
# adapters, fixtures, controller)
cargo test -p codegg-protocol

# Independent consumer equivalence test (member of the session_family family)
cargo test --test session_family -- projection_consumer

# Headless reference consumer and canonical CoreResponse flow
# (member of the core_daemon family)
cargo test --test core_daemon -- headless_projection_consumer

# Adversarial tests (member of the command_git family)
cargo test --test command_git -- context_projection_adversarial

# Projection replay family (consolidated binary, M003 pilot): 11 modules
cargo test --test projection_replay

# Remote transport tests (member of the server_feature family;
# needs the server feature)
cargo test --features server --test server_feature -- projection_transport_real

# Lint
cargo clippy -p codegg-protocol --all-targets --all-features -- -D warnings
```

## Static Guards

```bash
bash scripts/check_projection_disclosure.sh
bash scripts/check_projection_publication_seam.sh
python3 scripts/check_projection_transport_isolation.py
python3 scripts/check_projection_transport_lifecycle.py
python3 scripts/check_websocket_bounds.py
```

## Related Docs

- `architecture/server.md` — HTTP/WebSocket server
- `architecture/tui.md` — local TUI
- `architecture/acp.md` — ACP adapter
- `architecture/bus.md` — event bus

## Source verification

Verified 2026-12-06 against `src/core/daemon_control.rs::spawn_turn_reaper`,
`src/core/daemon_refresh.rs::checkpoint_terminal_projection` and
`src/core/daemon_refresh.rs::seed_projection_turn_history`,
`crates/codegg-core/src/projection_replay/retention.rs::RetentionPolicy`, and `crates/codegg-core/src/session/schema.rs`'s checkpoint primary key.

Verified 2026-10-23 against `crates/codegg-protocol/src/projection/`,
`crates/codegg-core/src/projection_replay/`,
`crates/codegg-core/src/session/schema.rs` (projection tables),
`src/core/daemon_construct.rs`, `src/core/transport/projection.rs` and
`src/core/daemon_bootstrap.rs`.

Changes made in this pass:

- **The whole durable half of the subsystem was missing from "Where It
  Lives".** `crates/codegg-core/src/projection_replay/` (16 files, ~7.5 k
  lines) — the SQLite store, the publish/subscribe/resume/ack service, the
  subscription registry, the disclosure policy, the field redactor, the
  retention policy, the artifact registry and the publication seam — had
  no entry in the table and no section describing it. Added a second
  table for the crate, a new "Durable Replay Storage (codegg-core)"
  section, and the `codegg-core` key types to the API table. Also added
  the missing `crates/codegg-protocol/src/projection/workstream.rs` row.
- **The limits table was missing three constants**:
  `MAX_PROJECTION_DISPLAY_NAME_BYTES` (32),
  `MAX_PROJECTION_DESCRIPTOR_BYTES` (256) and
  `MAX_PROJECTION_SUBAGENT_DESCRIPTOR_BYTES` (8,192, computed as
  `SUBAGENTS × DESCRIPTOR_BYTES × 2`).
- **`ProjectionCapabilities` was described with one boolean.** It carries
  two — `supports_incremental_events` and `supports_unknown_fields`.
- **`ProjectionSnapshotBundle` was described with two variants.** It has
  three: `One`, `BoundedSessionList` and `LspDiagnostics`.
- **`ApplyOutcome::ResyncRequired` is a struct variant**
  (`{ from_event_seq, current_seq }`), not a unit variant.
- **Corrected `file.rs:line` refs**: `VisibilityClass` `dto.rs:27` →
  `:28`; `ToolProgramSummary` `dto.rs:822` → `:928`;
  `ToolProgramCallPage` `dto.rs:918` → `:1024`; `ToolProgramDetail`
  `dto.rs:947` → `:1053`.
- **Corrected the `AgentRunGroupUpdated` bus ref**
  `crates/codegg-core/src/bus/events.rs:365` → `:396`.
- **Fixed three Testing commands that targeted nonexistent binaries.**
  The root package's integration tests are families, so a member is
  selected by name after `--`:
  `headless_projection_consumer` → `--test core_daemon -- headless_projection_consumer`;
  `context_projection_adversarial` → `--test command_git -- context_projection_adversarial`;
  `projection_transport_real` → `--features server --test server_feature -- projection_transport_real`.
- **Named the mechanisms** the Atomic Control Delivery and publication
  retry invariants describe: `CRITICAL_DELIVERY_TIMEOUT` = 500 ms and
  `bounded_critical_delivery` (`src/core/transport/projection.rs:25,246`),
  and `SeamProjectionSink` (`src/core/daemon_construct.rs`).
- **Completed the fixtures list** with `active_turn_snapshot`,
  `permission_pending_snapshot`, `completed_event_script`,
  `fixture_reducer_config` and `envelope_from_event`.

Verified accurate and left unchanged: the `ProjectionEvent` count (47
variants, re-diffed against `event.rs:128`), every other limit value,
the three replay caps (512 events / 1 MiB / 64 KiB), the three controller
caps, `PROJECTION_PROTOCOL_VERSION` / `PROJECTION_PROTOCOL_VERSION_MIN`
= 1, `PROJECTION_CAPABILITY`, the six `ApplyOutcome` variants, the four
`ProjectionStreamScope` variants, `REMOTE_TUI_PROTOCOL_VERSION` = 5, the
`ProjectionState` trait and its two helpers, the workstream caps
(16 members / 128 claims / 512 dependency edges), the
`BackgroundJobCompleted` → `JobUpserted` adapter mapping
(`adapters.rs:865`), the `ProjectionLifecycleBoundary` checkpoints and
the `Initializing -> Live` activation ordering, the five static-guard
scripts (all present in `scripts/`), and the `projection_replay` family's
11 modules.

### Earlier passes

Verified 2026-10-06 against `crates/codegg-protocol/src/projection/`.
Corrected the `ProjectionEvent` variant count 46 → 47 and added the two
missing variants: `LspDiagnosticsUpdated` (listed under Question; the
reducer turns it into a diagnostic because it belongs to the project
projection stream) and `ConvergenceUpserted` (new Convergence family
row). Added the missing `MAX_PROJECTION_CONVERGENCES` = 32 row to the
limits table. Corrected `file.rs:line` refs: `ProjectionStreamScope`
`event.rs:38` → `:40`, `ProjectionCursor` `replay.rs:106` → `:107`,
`ProjectionReplayBatch` `replay.rs:161` → `:177`, `VisibilityClass`
`dto.rs:26` → `:27`. Clarified that `AgentRunGroupUpdated` is a bus
`AppEvent` (`crates/codegg-core/src/bus/events.rs:365`) that the adapter
projects as `AgentRunGroupUpserted`. Verified accurate: every other
limit value, the three replay caps (512 events / 1 MiB / 64 KiB), the
three controller caps, `PROJECTION_PROTOCOL_VERSION` /
`PROJECTION_PROTOCOL_VERSION_MIN` = 1, `PROJECTION_CAPABILITY`, the six
`ApplyOutcome` variants, the four `ProjectionStreamScope` variants, and
`REMOTE_TUI_PROTOCOL_VERSION` = 5. Retargeted the two references to the
deleted `tests/session_projection_consumer.rs` binary (M004 consolidated
it into `tests/session_family/projection_consumer.inc`): the Testing entry
now runs `--test session_family`, and the fixture paragraph names the
consolidated module. All five static guards pass today.
