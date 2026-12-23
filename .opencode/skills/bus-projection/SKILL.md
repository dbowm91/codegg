---
name: bus-projection
description: Global event bus, permission/question registries, and frontend-neutral session projection in codegg
version: 1.0.0
tags:
  - bus
  - events
  - projection
  - collaboration
  - presence
---

# Bus and Projection Guide

Operational guide for changing events and derived views. The full
contracts live in `architecture/bus.md`, `architecture/projection.md`,
`architecture/collaboration.md`, and `architecture/presence.md`; this
skill covers the sync/async and authority boundaries that are easy to
violate.

## Ownership Map

| Layer | Location | Role |
|-------|----------|------|
| Bus | `crates/codegg-core/src/bus/global.rs`, `events.rs`, `mod.rs` | `GlobalEventBus` (tokio broadcast, cap 4096, sync `publish()`) in `global.rs`; `AppEvent` in `events.rs`, which owns the current event set; `PermissionRegistry` + `QuestionRegistry` (sync) in `mod.rs` |
| Projection contract | `crates/codegg-protocol/src/projection/` | `ProjectionEnvelope`/`ProjectionEvent` (`event.rs`), `SessionProjectionSnapshot` (`snapshot.rs`), deterministic canonical reducer (no I/O, `reducer.rs`), plus `caps`/`limits`/`dto`/`adapters`/`consumer`/`controller`/`replay`/`fixtures`/`workstream`; `project_workstream_with_claims` is a pure bounded view over one authorized snapshot plus group-authorized claim summaries, not a new store or authority; M004 group projection merges preserve the last complete claim refresh unless an explicitly marked refresh replaces it; the projection enum owns the current variant set |
| Replay | `crates/codegg-core/src/projection_replay/` | Durable replay for reconnect/resume |
| Daemon seam | `src/core/daemon_projection.rs`, `src/core/daemon.rs` | Projection request family handler; the compatibility SSE route (`src/server/routes/event.rs`) reads the global bus, and there is no per-state `event_bus` field |
| Collaboration | `crates/codegg-core/src/collaboration.rs`, `crates/codegg-tui/src/app/state/chat.rs` | Project channels/messages (threads, mentions, refs, edits/redactions, read markers, retention, bounded sync); bodies stay inert text |
| Presence | `crates/codegg-core/src/presence.rs`, `src/core/daemon.rs` | Ephemeral leases (heartbeat/idle/expiry); liveness-only, never authorizes work |

## Hard Rules

1. **Registries are sync; order matters.** `register`/`respond`/
   `answer_question` are `fn`, not `async`. Register the responder
   BEFORE publishing the Pending event.
2. **The reducer never performs I/O.** No network, filesystem, provider,
   or clock reads inside `reducer.rs`; all frontends (local TUI, remote
   TUI, observers, ACP) consume the same derived model.
3. **Projection is derived, never authoritative.** Mailbox/journal run
   records are execution truth; projection may summarize but never replay
   a journal event as a turn or tool call. Reconnect recovers from durable
   run/control state. Ephemeral subagent workers have a separate bounded
   session-owned projection keyed by trusted `child_instance_id`; their
   parent turn may finish first. The registry is daemon-process local and
   starts empty after restart, while durable AgentRuns/jobs are rebuilt from
   their stores. Never attach stale lifecycle events. Terminal checkpoint and seed contract: see `architecture/projection.md`.
4. **Chat bodies stay inert; presence stays liveness-only.** Collaboration
   text never executes; presence never gates work. Both ride the
   daemon-owned, authorized, privacy-preserving event path.
5. **Transport isolation holds.** Raw broadcast and identity seams are
   guarded; scoped subscriptions + durable replay are the only remote
   history path (guards below).

## Static Guards

```bash
python3 scripts/check_projection_transport_isolation.py  # raw-broadcast/identity guard
bash    scripts/check_projection_disclosure.sh           # disclosure seam
bash    scripts/check_projection_publication_seam.sh     # publication seam
python3 scripts/check_projection_transport_lifecycle.py  # transport lifecycle
python3 scripts/check_websocket_bounds.py                # WS bounds
```

All five run in `scripts/verify.sh quick` (the plain tier) and the CI
`verify` job; `check_projection_transport_isolation.py` and
`check_projection_transport_lifecycle.py` also carry self-tests in `full`
and the hosted guard step. Run all five when you touch
`crates/codegg-protocol/src/projection/`, `crates/codegg-core/src/projection_replay/`,
a transport adapter, or a WS route. All five pass on the current tree.

`check_projection_transport_lifecycle.py` splits each Rust source at its
test module so `#[cfg(test)]` fixtures are not scanned as production
transport. The gate is any `cfg` predicate mentioning `test`, not just
the bare `#[cfg(test)]` — `src/core/transport/daemon_socket.rs` gates its
module with `#[cfg(all(test, unix))]`.

## Testing

```bash
cargo test -p codegg-core bus::
cargo test -p codegg-protocol projection
cargo test --test core_daemon -- collaboration_m001_chat
cargo test --test core_daemon -- collaboration_m002_chat_policy
cargo test -p codegg-tui --test tui_render -- collaboration_m002_chat_tui
cargo test --test core_daemon -- collaboration_m003_chat_actions
```

The root package's integration tests are **families** — one cargo executable
per subject area, under `tests/<family>/`. `cargo test --test <member>` names
no target, selects zero tests, and still exits 0. The correct form is
`cargo test --test <family> -- <member>`. Note the family split here:
three collaboration members live in `core_daemon`, but
`collaboration_m002_chat_tui` is a `tui_render` member, not a `core_daemon`
one.

## See Also

- `architecture/bus.md`, `architecture/projection.md`
- `.opencode/skills/core/SKILL.md` — projection request family on the daemon
- `.opencode/skills/server/SKILL.md` — `/tui` WS event/state protocol (no `RenderFrame`)
- `.opencode/skills/tui/SKILL.md` — sidebar/run-tree joins by exact canonical task IDs

## Source verification

Checked 2026-12-18: the five projection guards' `verify.sh`/CI wiring; `src/core/daemon_refresh.rs::{checkpoint_terminal_projection,projection_snapshot_for_session}`; `crates/codegg-tui/tests/tui_render/mod.rs::collaboration_m002_chat_tui`.
