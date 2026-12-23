# ADR-0099: Lax provider inactivity defaults and stream-activity liveness

Status: accepted — 2026-12-17 (owner work order 2 slow-provider direction; corrective pass)
Date: 2026-12-17
Accepted: 2026-12-17

Decision owners: repository owner (David Bowman)

Related specification sections:

- `plans/000-long-term-specification.md#11-daemon-owned-provider-connections-and-eggpool`
- `plans/000-long-term-specification.md#26-reliability-and-recovery`

Affected subsystem roadmaps:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md` — M005, M019.

## Context

ADR-0095 removed any total inference deadline and selected per-phase inactivity bounds
with defaults of 300 s setup, 300 s first event and 180 s between events. Those defaults
were chosen before OpenScale's queue waits and long tool-call streams were exercised live.

WP C iteration 2 on OpenScale `deepseek/deepseek-v4.1-flash` at max reasoning
(`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-2`)
falsified both defaults:

- **First event:** eight pre-output attempts timed out at the 300 s first-event bound with
  `decoded_event_count=0`. The retry that followed received its first event 15–297 s
  later, and successful first events reached 296.3 s. Each timeout restarted the queue
  wait and consumed an attempt.
- **Inter-event idle:** after five `text_delta` events the stream produced no further
  `ChatEvent` for 180 s, so the turn was interrupted after visible output and could not
  retry. The run failed admission after 3 h 14 min with no `agentfindings.md`, while the
  model was writing that report.

The second failure exposes a liveness defect in the bound itself.
`push_event` in `crates/codegg-providers/src/wire.rs` accumulates
`CanonicalEventType::ToolCallArgumentsDelta` into a completed `ChatEvent::ToolCall` and
emits nothing until the call closes, and `normalize_openai_event` filters private
`ReasoningDelta` events. `stream_once_inner` in `src/agent/provider_turn.rs` resets its
inactivity timer only when `stream.next()` yields a `ChatEvent`, so an actively
streaming response can look idle for minutes while bytes arrive.

## Decision drivers

- Never fail a healthy slow call solely because a total wall-clock deadline exists.
- A provider that is actively sending chunks is live even when no user-visible
  `ChatEvent` is emitted yet (buffered tool-call arguments, filtered reasoning).
- Keep the bound configurable and keep the no-replay-after-visible-output invariant.
- Keep pre-output retry policy, Retry-After handling and prompt cancellation unchanged.

## Considered options

### Option A — Lax 30-minute defaults plus a non-visible stream-activity signal (chosen)

Raise the default setup, first-event and inter-event inactivity bounds to
1,800,000 ms (30 minutes). Add `ChatEvent::StreamActivity`, emitted by the shared
stream adapters when a non-empty chunk or a filtered decoded event produces no
user-visible event. The agent layer treats it as liveness only: it resets the inactivity
timer, does not set visible output, is not persisted in the transcript, and does not
change the retry or no-replay policy.

### Option B — Only raise the defaults

Rejected: an active tool-call stream or hidden-reasoning phase that exceeds any fixed
default still times out despite bytes arriving. Raising the bound alone hides the
liveness defect without fixing it.

### Option C — Disable inactivity bounds by default

Rejected: a genuinely dead upstream would then hang until the user cancels, and
ADR-0095 explicitly kept real inactivity bounded. Lax bounded waits and prompt
cancellation are the correct combination.

### Option D — Emit partial `ChatEvent::ToolCall` fragments

Rejected: consumers would have to distinguish partial and complete calls, and a partial
tool call could be executed or persisted. A dedicated activity signal carries no
content and cannot be mistaken for a command.

## Decision

Provider inference keeps no total wall-clock deadline. Setup, first-event and
inter-event inactivity bounds default to 1,800,000 ms each and remain overridable
through `provider.<id>.timeout` with positive millisecond values; `retry_attempts`
stays at 3 (ceiling 8). `ChatEvent::StreamActivity` is a non-visible liveness signal
emitted by the shared stream adapters for non-empty chunks or filtered decoded events
that produce no other `ChatEvent`. Activity resets the inactivity timer but never
counts as visible output, never triggers replay and is never stored in a transcript.
The pre-output retry policy, Retry-After cap and cancellation behavior from ADR-0095
are unchanged.

## Consequences

### Positive

- OpenScale queue waits, long reasoning phases and long tool-call argument streams no
  longer fail healthy calls.
- Active streaming is distinguished from a stalled connection.
- The bounds remain tunable for operators who want faster failure.

### Negative

- A genuinely dead upstream is observed only after the 30-minute inactivity bound
  unless the user cancels.
- The public `ChatEvent` enum gains a variant that every exhaustive match must
  ignore.

### Neutral or deferred

- Per-connection timeout overrides beyond the existing provider-config field are not
  added; this ADR changes only the defaults and the liveness signal.

## Compatibility and migration

No stored state migration is required. Existing config files that omit `timeout` pick
up the new defaults; explicit `setup_ms`/`first_event_ms`/`idle_ms` values are
unchanged. A consumer that exhaustively matches `ChatEvent` must add an ignore arm
for `StreamActivity`.

## Security and reliability implications

Activity carries no content and is not persisted, so private reasoning and partial tool
arguments remain hidden. A stream that is genuinely silent still times out; visible
output still prevents replay; cancellation still aborts setup, idle waits and active
streams promptly. No provider fallback is introduced.

## Verification

Focused tests in `crates/codegg-config/src/schema.rs` pin the 1,800,000 ms defaults;
`src/agent/provider_turn.rs` proves activity resets the bound without marking visible
output; `crates/codegg-providers/src/wire.rs` proves buffered tool-call argument
deltas and filtered reasoning deltas emit activity. Live WP C iteration 3 on OpenScale
must complete with no timeout log lines and produce `agentfindings.md`.

## Supersession

This ADR supersedes ADR-0095 only for the default bound values and the added liveness
signal. ADR-0095 remains the record for the no-total-deadline decision, per-phase
bounds, pre-output retry policy, Retry-After cap and cancellation semantics.
