# Workorder Review Corrective Milestone 001 — Closure Status

Status: **closed** (2026-12-22)

Source implementation plan:

- `plans/implementation/workorder-review-corrective/001-session-event-stream-continuity.md`

Source subsystem roadmap:

- `plans/subsystems/workorder-review-corrective-addendum.md#12-milestone-status`

Repository baseline reviewed: `f0e063c8a` (HEAD; worktree carries the Workorder 9 Goal 2 changes).

Implementation commits or pull requests:

- Local Workorder 9 Goal 2 commit on `feat/auto-20261217-8ab62ae2` (no push); this record lands with it.

## 1. Executive finding

R001 is complete. The TUI records the last applied session event sequence and a connection generation, applies both single and drained event envelopes through one cursor-aware path, resets on a new connection or session, and fences stale subscription completions. The daemon socket handler replaces an existing `EventFilter` for the same session on that connection instead of appending a duplicate; a repeat `Subscribe` with a cursor replays only events strictly after it. No `CoreFrame`, `EventFilter`, `EventLog::replay_from` or `Resume` shape changed. Focused tests pass and `scripts/verify.sh quick` passed 151 guards, 0 failed.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Re-subscribe same session on same connection leaves one filter and replays only after last applied sequence | `App::apply_core_event_envelope` and `App::reset_session_event_stream_state` in `crates/codegg-tui/src/app/mod.rs`; `replace_subscription_filter` in `src/core/transport/daemon_socket.rs`; `ensure_session_event_stream_resumes_and_resets_its_cursor`, `repeated_session_subscribe_replaces_filter_and_replays_after_cursor`, `repeated_session_subscribe_frames_resume_after_cursor` | pass | The socket regression sends two real `Subscribe` frames followed by a `Ping` barrier and asserts replay and live delivery |
| A new connection or session starts from sequence zero and reconstructs once | `connection_generation`, `App::reset_session_event_stream_state`, `ensure_session_event_stream_resumes_and_resets_its_cursor` | pass | `Resume` untouched |
| No duplicate replay of an applied event; stale question/permission dialogs are not reopened | cursor-aware apply in `crates/codegg-tui/src/app/mod.rs`; both `crates/codegg-tui/src/runtime/event_loop.rs` paths; `event_log` regression | pass | Applied envelopes advance the cursor; replay filters strictly after it |
| Focused tests and `scripts/verify.sh quick` pass; no protocol regression | commands in §4 | pass | 1 / 22 / 22 focused; quick 151 passed, 0 failed |

## 3. Production implementation evidence

- `crates/codegg-tui/src/app/mod.rs`: adds connection-generation and last-applied-sequence state, `App::apply_core_event_envelope`, and `App::reset_session_event_stream_state`; the subscription completion carries the generation so a stale completion cannot overwrite a newer session's state.
- `crates/codegg-tui/src/runtime/event_loop.rs`: both the single-envelope and drained-envelope paths apply through the cursor-aware method.
- `src/core/transport/daemon_socket.rs`: `replace_subscription_filter` replaces a same-session filter in place and deduplicates global-only filters; `EventLog::replay_from` still returns events strictly after the supplied cursor.
- `crates/codegg-tui/src/lib.rs`: the focused regression binds the initial session before calling `App::ensure_session_event_stream`.

## 4. Verification executed

### Commands run

```bash
cargo test -p codegg-tui --lib -- ensure_session_event_stream
cargo test -p codegg --lib -- daemon_socket
cargo test -p codegg --lib -- event_log
scripts/verify.sh quick
```

### Results

- `ensure_session_event_stream`: 1 passed.
- `daemon_socket`: 22 passed, including the new real Unix-socket regression.
- `event_log`: 22 passed.
- `scripts/verify.sh quick`: 151 guards passed, 0 failed.

## 5. Invariant review

- A session event subscription remains scoped to one connection and one session; the filter list holds at most one filter per session and deduplicates global-only filters.
- Re-subscribing advances only strictly after the last applied sequence; already-applied events are not replayed.
- A new connection or session resets the generation and cursor to zero and can reconstruct once.
- `Resume`, `EventLog::replay_from`, and the daemon's existing connection-ownership checks are unchanged.

## 6. Failure and recovery review

- A reconnect or session reset clears the previous cursor and generation; an old subscription completion is rejected by the generation fence.
- A duplicate frame is applied at most once because the envelope's sequence is checked against the applied cursor before dispatch.
- Daemon restart/reconnect behavior is covered by the transport tests; a live daemon restart outside the test harness was not run (see §10).

## 7. Migration and compatibility review

No storage layout, migration, wire DTO or protocol variant changed. Existing `Subscribe` frames without `from_event_seq` still replay from zero; `Resume` behavior is unchanged.

## 8. Security review

No new authority was added. Subscription ownership checks remain in place; the TUI cursor is presentation state only and cannot widen session visibility or event scope. No secrets or logging changes.

## 9. Documentation and operations

No user or architecture contract text stated the old duplicate-filter/replay behavior; the existing `from_event_seq` and `event_seq` descriptions remained accurate. The `App::ensure_session_event_stream` doc was left unchanged where it did not describe the old behavior. No operator diagnostics changed.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | A full live daemon restart/reconnect was not exercised outside the in-process Unix-socket regression. | The wire-level two-`Subscribe` behavior is covered by the daemon-socket test; a live daemon lifecycle is not. | None required by R001; keep the live reconnect observation as an optional environment-dependent check. |

## 11. Roadmap disposition

Milestone R001 closed. R002–R007 are independent and closed in the same local Workorder 9 Goal 2 pass.

## 12. Registry updates

Updated the roadmap status table and `plans/registry.md` row to closed with this record; Workorder 9 progress recorded locally. No push was performed.

## Source verification

**2026-12-22** — re-read `App::ensure_session_event_stream`, `App::apply_core_event_envelope`, `EventLog::replay_from`, and the `CoreFrame::Subscribe` handler; ran the focused commands above and `scripts/verify.sh quick` on the worktree at baseline `f0e063c8a` with the Goal 2 changes uncommitted.
