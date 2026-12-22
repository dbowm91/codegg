# Workorder Review Corrective Milestone R001 — Session Event-Stream Resubscription Continuity

Status: ready for handoff

Repository baseline: `bbd7fb55b`

Source roadmap:

- `plans/subsystems/workorder-review-corrective-addendum.md#milestone-r001--session-event-stream-resubscription-continuity`

Long-term requirements:

- `plans/000-long-term-specification.md#26-reliability-and-recovery`
- `plans/001-terminology-and-domain-model.md#6-session-and-interaction-terms`
- `plans/002-long-term-roadmap.md#cross-phase-execution-rules`

Applicable ADRs:

- None. The correction uses the existing `CoreFrame::Subscribe` `from_event_seq` field and existing event replay semantics; no protocol shape or authority changes.

Primary class: capability (with invariant)

## 1. Objective

Make session event-stream subscription idempotent per connection and session, and resume re-subscription from the last event sequence the TUI applied instead of replaying the whole session history.

## 2. Why this milestone is ready

The Workorder 9 Goal 1 audit confirmed the defect spans Workorders 1, 2, and 3. No dependency is open: the protocol already carries `from_event_seq` on `CoreFrame::Subscribe`, `EventEnvelope` already carries `event_seq`, and `EventLog::replay_from` already returns events strictly after the supplied sequence.

## 3. Current implementation evidence

- `crates/codegg-tui/src/app/mod.rs` `App::ensure_session_event_stream` always calls `client.subscribe_session_events(session_id, None)` inside a spawned task. Its doc comment currently says a repeated call is safe because the daemon appends another filter.
- `src/core/transport/daemon_socket.rs` `CoreFrame::Subscribe` builds a session `EventFilter`, appends it to the connection's `filters` vector without checking for an existing filter, calls `daemon.clients.attach_session(&client_id, sid)`, then replays `from_event_seq.unwrap_or(0)` via `daemon.event_log.replay_from` and writes every matching event.
- `crates/codegg-tui/src/runtime/event_loop.rs` reads `envelope.event_seq` only for logging and calls `app.apply_core_event(envelope.payload)`, dropping the sequence before App state can use it. The drain loop does the same for queued envelopes.
- `src/core/event_log.rs` `EventLog::replay_from` filters `event_seq > from_event_seq` and is called both by the socket subscription handler and the catch-up `Resume` path. The `Resume` path is not changed by this milestone.
- Existing regression context: `plans/closure/sessionless-ide-surface-corrective/008-status.md` records a second prompt in one session re-subscribing from zero and replaying an earlier persisted `QuestionPending` over the live question dialog.

## 4. Invariants that must not regress

- A new connection's first subscription for a session starts from sequence zero so it can reconstruct that session.
- The `Resume` request and its coverage/ring/DB replay semantics remain unchanged.
- Global and session filter matching keep the current `include_global` semantics; a session subscription still includes global events.
- A stale subscription completion cannot overwrite the cursor or filter of a newer session or a new connection generation.
- Event application order per connection stays monotonic; replay deduplication must not drop events with a higher sequence.

## 5. Scope

### In scope

- Per-connection, per-session filter replacement in the daemon socket `CoreFrame::Subscribe` handler.
- TUI tracking of the last applied `event_seq` for the active session subscription, scoped to the connection.
- Passing the tracked sequence to `subscribe_session_events` on a repeat subscription and resetting it on a new connection or deliberate session-state reset.
- Focused TUI and daemon-socket regression tests.

### Explicitly out of scope

- `CoreRequest::Resume`, its snapshot/replay contract, or the event log's storage/ring policy.
- Changing `EventFilter` or `CoreFrame` shapes.
- Replaying or pruning stored events; no history is deleted.
- Replacing the TUI event-drain loop or its coalescing limits.

## 6. Required production changes

### Core/domain

- Keep `EventLog::replay_from` behavior unchanged; only its caller's cursor changes.

### Storage and migrations

- None. No schema or persisted event data changes.

### Protocol and DTOs

- Use `CoreFrame::Subscribe`'s existing `from_event_seq` field. Do not add a new frame or field. `EventEnvelope::event_seq` is already present and remains the cursor source.

### Runtime and concurrency

- In the daemon socket `Subscribe` arm, inspect the connection's filter set before appending. If an equal filter already exists, keep one. For a session-scoped subscribe, replace or update the existing filter for that `session_id` rather than adding a second matching filter. Preserve the existing behavior for a global subscription (`session_id: None`).
- Replay only events strictly after the effective cursor. Do not replay events at or before the supplied `from_event_seq`; a caught-up subscriber must receive an empty replay.
- In the TUI, retain the highest applied `event_seq` for the active session stream, along with the session id and connection identity/generation. Update it only from an accepted envelope in the event loop's apply/drain paths. Clear it when the core client/connection is replaced or when the session view state is deliberately reset without replay.
- `App::ensure_session_event_stream` passes `Some(last_sequence)` only when the tracked session matches and the connection is current; otherwise it passes `None` so a fresh subscription starts from zero. Guard the spawned task against a stale session id or connection: do not send a subscribe frame after the session or connection has changed.
- Keep the existing warning when a subscribe frame fails; do not swallow it.

### Frontend or operator surface

- No new dialog, toast, or user-visible error. The visible result is that reopening or resubmitting to a session does not replay already-seen prompts/questions.
- Update the `ensure_session_event_stream` doc comment to describe the idempotent, resumable behavior rather than saying the daemon appends another filter.

### Security and authorization

- No authority change. Subscription filters remain scoped to the daemon-issued connection client id, and session attachment stays as it is.

### Documentation and static guards

- Update any architecture or skill text that documents session event subscription behavior if it states the old append-and-replay-from-zero behavior. Keep the change small and aligned with `architecture/` and the matching skill if a contract statement changes.

## 7. Ordered work packages

### Work package A — Daemon filter replacement and cursor replay

Intent:

Keep one filter per `(connection, session_id)` and replay from the supplied cursor.

Required changes:

- Update the `CoreFrame::Subscribe` handler in `src/core/transport/daemon_socket.rs` to deduplicate or replace a same-session filter in the connection's `filters` vector before replay.
- Ensure the replay loop uses the effective `from_event_seq` and still applies `event_matches_raw_filter`; repeated subscription with the current sequence yields no old events.
- Add a focused test that sends two Subscribe frames for one session and proves the connection has one matching filter and the second replay starts after the cursor.

Acceptance evidence:

- A repeat subscribe with the same session id does not grow the filter list; the second replay contains only events after the cursor. A fresh subscribe with `None` still replays from zero.

### Work package B — TUI sequence tracking and connection scoping

Intent:

The TUI records the last applied sequence and sends it on repeat subscription.

Required changes:

- Thread the envelope `event_seq` from `crates/codegg-tui/src/runtime/event_loop.rs` into App's session-stream state in both the single-event and drain paths.
- Store the cursor with the session id and connection generation; reset it at the connection/client replacement boundary and at a deliberate session-state reset.
- Change `App::ensure_session_event_stream` to send `Some(cursor)` for the same current session and `None` otherwise, and to discard a spawned subscribe whose session or connection is no longer current.
- Add a TUI test that drives an event, calls `ensure_session_event_stream` again, and asserts the recorded subscribe cursor.

Acceptance evidence:

- The first subscribe carries `None`; after applying an event, a repeat subscribe carries that event's sequence; a new connection starts with `None`; a changed session cannot receive the previous session's cursor.

## 8. Failure, cancellation, restart, and contention semantics

- A subscribe frame that fails leaves the prior cursor and filter state intact and logs the existing warning.
- A stale spawned subscribe after a session switch must not mutate current state. If the daemon receives it, its filter and replay are still per connection and session-scoped.
- The first event after a fresh connection may replay from zero by design; after applying it the cursor advances monotonically.
- Concurrent subscribe frames for the same session must not produce two filters; a replacement is idempotent.

## 9. Compatibility and migration

No persisted data or protocol migration. Existing clients that send `from_event_seq: None` retain the current replay-from-zero behavior. Existing global subscription semantics are unchanged. The changed behavior applies only to repeat session subscriptions that supply a cursor or repeat a session filter.

## 10. Required tests

### Focused unit tests

- TUI: first subscription sends no cursor; repeat subscription after an applied event sends the last sequence.
- TUI: connection replacement or session reset clears the tracked sequence.
- Daemon socket: repeat subscribe for one session keeps one filter.

### Integration tests

- Subscribe, receive events, subscribe again with the last sequence, and assert the second replay contains no event at or before that sequence.
- Subscribe with `None` and assert replay starts at the first matching event.

### Restart and recovery tests

- A new connection for the same session starts at sequence zero; no state from the previous connection is reused.

### Contention and cancellation tests

- A stale session-switch subscribe does not overwrite the active session's cursor or filter; an aborted subscribe does not leave a duplicate filter.

### Security and negative tests

- A subscription for a different session cannot replay another session's events; the existing daemon-issued `client_id` ownership path stays the only attachment authority.

### Migration and compatibility tests

- Existing `Resume` tests in `src/core/event_log.rs` and the daemon resume tests remain green; a `Subscribe` with `None` still behaves as before.

## 11. Required verification commands

```bash
cargo test -p codegg-tui --lib -- ensure_session_event_stream
cargo test -p codegg --lib -- daemon_socket
cargo test -p codegg --lib -- event_log
scripts/verify.sh quick
```

Use the narrowest available filters first; run only commands that actually apply. Do not claim a command was run in the closure record if it was not.

## 12. Documentation updates

- Update the `App::ensure_session_event_stream` doc comment and any session event-stream contract text in `architecture/` and its matching skill only if they state the old behavior. Update `docs/` only if user documentation describes session replay.

## 13. Acceptance criteria

- Re-subscribing the same session on the same connection leaves one daemon filter and replays only events strictly after the last applied sequence.
- A new connection or new session starts from sequence zero and can reconstruct history once.
- No duplicate replay appears for an already-applied event when the TUI resubscribes; stale question/permission dialogs are not reopened from replay.
- Focused tests and `scripts/verify.sh quick` pass; no `Resume` or protocol regression.

## 14. Stop conditions

- The protocol cannot carry the required cursor without changing `CoreFrame` or `EventFilter`; stop and report.
- The TUI has no reliable place to observe the connection generation or event sequence without changing unrelated lifecycle ownership; stop and report the design conflict.
- Fixing the repeat subscribe would require redefining replay semantics for `Resume` or deleting stored events; stop and report.
- A focused test shows a stale replay is required for correctness in an existing flow; record the conflict before choosing another design.

## 15. Closure evidence required

Record the implementation commit, the changed paths/symbols, the filter-state assertion, the resume-cursor assertion, exact focused test results, `scripts/verify.sh quick` result, and any unverified flows (such as a real daemon socket reconnect) with reasons.

## 16. Handoff notes

- The daemon socket handler is shared by every `CoreFrame::Subscribe` caller; grep all callers before changing filter vector semantics.
- `EventLog::replay_from` already filters strictly after the cursor; do not change the event log if only the caller is wrong.
- `crates/codegg-tui/src/runtime/event_loop.rs` applies both single and drained envelopes; both paths must advance the cursor.
- Preserve the existing guarded tests and do not weaken the daemon's connection ownership checks.

## Source verification

2026-12-22 — re-read `App::ensure_session_event_stream`, the `CoreFrame::Subscribe` handler, `EventLog::replay_from`, and the TUI event loop at `bbd7fb55b`; confirmed the protocol carries `from_event_seq` and the event envelope carries `event_seq`. No Cargo, build, test, or formatting command was run during planning.
