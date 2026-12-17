# Harness Usability and Provider Resilience Milestone 019 — Lax provider inactivity defaults and stream-activity liveness

Status: implemented
Repository baseline: `65c9cddef`

Source roadmap: `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md#11-daemon-owned-provider-connections-and-eggpool`
- `plans/000-long-term-specification.md#26-reliability-and-recovery`

Applicable ADRs:

- `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`
- `plans/adrs/ADR-0099-lax-provider-inactivity-defaults-and-stream-activity.md`

Original plans and closures:

- `plans/implementation/harness-usability-and-provider-resilience/005-slow-provider-resilience.md`
- `plans/closure/harness-usability-and-provider-resilience/010-status.md` (recorded the
  unmeasured queue-wait risk)

Primary class: capability

## 1. Objective

Make slow or queued provider inference stop timing out spuriously: raise the default
setup, first-event and inter-event inactivity bounds to 30 minutes, and reset the
inactivity timer on stream activity (including buffered tool-call argument deltas and
filtered private reasoning) without treating that activity as visible output.

## 2. Why this milestone is ready

WP C iteration 2 at `65c9cddef` produced the failing receipt
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-2`:
8 first-event timeouts at 300 s with `decoded_event_count=0` (each retried; retries
received first events 15–297 s later; successful first events reached 296.3 s), and one
180 s inter-event timeout after five `text_delta` events while the model was writing the
report, which failed the turn after 3 h 14 min. The outputs and gaps are in the receipt
`daemon-log.txt` and `db/turn-request-ledger.txt`. ADR-0095's no-total-deadline
contract is unchanged; ADR-0099 supplies the default and liveness corrections.

## 3. Current implementation evidence

- `DEFAULT_PROVIDER_SETUP_TIMEOUT_MS`, `DEFAULT_PROVIDER_FIRST_EVENT_TIMEOUT_MS` and
  `DEFAULT_PROVIDER_IDLE_TIMEOUT_MS` in `crates/codegg-config/src/schema.rs` are
  300,000 / 300,000 / 180,000.
- `stream_once_inner` in `src/agent/provider_turn.rs` calls
  `stream_idle_timeout(decoded_event_count, bounds)` around `stream.next()`; only a
  yielded `ChatEvent` resets the timer.
- `push_event` and `normalize_openai_event` in `crates/codegg-providers/src/wire.rs`
  buffer tool-call argument deltas and filter private reasoning deltas without emitting a
  `ChatEvent`.

## 4. Invariants that must not regress

- No total provider inference deadline.
- Retry only before visible output; no replay after visible output.
- `retry_attempts` default 3, ceiling 8; Retry-After honored up to 60 s.
- Cancellation aborts setup, first-event, idle and retry waits promptly.
- Activity carries no content, is never persisted, and never marks visible output.

## 5. Scope

In: the three default constants, `ChatEvent::StreamActivity`,
`wire::shared_stream` emission, `provider_turn` handling, exhaustive-match ignore arms,
tests and docs/ADR/source verification.

Out: per-connection timeout overrides beyond `provider.<id>.timeout`, a total deadline,
provider fallback, streaming partial tool calls, changes to subagent wall-clock policy.

## 6. Required production changes

- `crates/codegg-config/src/schema.rs`: set the three default constants to
  `1_800_000`.
- `crates/codegg-providers/src/provider_core.rs`: add `ChatEvent::StreamActivity` and
  document that it is a content-free liveness signal.
- `crates/codegg-providers/src/wire.rs`: emit `ChatEvent::StreamActivity` from
  `shared_stream` when a non-empty byte chunk produces no `ChatEvent`, and when a
  decoded event is filtered by the reasoning policy.
- `src/agent/provider_turn.rs`: ignore `ChatEvent::StreamActivity` in
  `chat_event_kind` and `stream_once_inner`; restart the inactivity wait without
  incrementing `decoded_event_count`, setting `visible_output` or pushing the event.
- Every exhaustive `ChatEvent` match in the workspace ignores `StreamActivity`.
- Update `architecture/provider.md`, `docs/providers.md`, `docs/configuration.md`,
  `crates/codegg-providers/src/provider_core.rs` doc comment and any provider-auth
  skill rule that cites the defaults.

## 7. Ordered work packages

1. **A — defaults:** raise the constants and update schema/provider-turn default tests.
2. **B — activity signal:** add the variant, emit it in `shared_stream`, handle it in
   `provider_turn`, fix exhaustive matches.
3. **C — tests:** pin 1,800,000 ms defaults; prove activity resets first-event and
   inter-event waits without visible output; prove buffered tool-call deltas and filtered
   reasoning emit activity.
4. **D — docs:** update the three docs and append dated source verification entries.
5. **E — verification:** `cargo fmt`, focused tests, `scripts/verify.sh quick`, commit.

## 8. Failure, cancellation, restart, contention semantics

A silent stream still times out at the active phase bound; activity restarts that bound.
Pre-output timeout retries within `retry_attempts`; a post-visible timeout remains a
superseded failure with no replay. Cancellation is unchanged. Restart/continue paths
consume the same terminal outcome.

## 9. Compatibility and migration

No storage migration. Configs without `timeout` pick up the new defaults; explicit
bounds are unchanged. `ChatEvent` gains a variant; exhaustive consumers add an ignore
arm.

## 10. Required tests

- Schema: default resolve equals 1,800,000 ms for all three phases; partial config keeps
  new defaults.
- provider_turn: `stream_activity_resets_the_first_event_bound_without_visible_output`
  (activity then stall retries; second script succeeds) and
  `stream_activity_resets_the_inter_event_bound` (gap above the idle bound split by
  activity succeeds).
- wire: buffered tool-call argument deltas emit `StreamActivity` before the completed
  `ToolCall`; filtered private reasoning emits `StreamActivity` and no
  `ReasoningDelta`.
- Update the existing default-bound test to a long wait above the old 300 s bound.

## 11. Required verification commands

```bash
cargo test -p codegg-config --lib -- provider_timeout
cargo test -p codegg-providers --lib -- wire
cargo test -p codegg --lib -- provider_turn
cargo fmt
scripts/verify.sh quick
```

## 12. Documentation updates

- `architecture/provider.md`: stream liveness paragraph, configuration table, code
  comment, and a dated `## Source verification` entry.
- `docs/providers.md`: slow-provider bullets and example timeout values.
- `docs/configuration.md`: `provider.<id>.timeout` defaults row.
- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md` and
  `plans/registry.md`: register M019 active and later closure.
- `.opencode/skills/provider-auth/SKILL.md`: only if a rule or dated verification
  cites the changed defaults; verify against source.

## 13. Acceptance criteria

- No first-event or inter-event timeout fires during a healthy streamed response that
  keeps sending chunks, including a long tool-call argument stream.
- Defaults resolve to 1,800,000 ms for setup, first event and idle; explicit configs
  still override them.
- Stream activity never marks visible output and never replays a visible-output failure.
- WP C iteration 3 on OpenScale completes with the exact prompt and writes
  `agentfindings.md`.

## 14. Stop conditions

Stop and report if a change would add a total deadline, would execute or persist partial
tool calls, or if a live iteration still times out with stream bytes arriving.

## 15. Closure evidence required

Focused test output, quick guard result, commit SHA, receipt path and verdict for WP C
iteration 3, and a closure record at
`plans/closure/harness-usability-and-provider-resilience/019-status.md`.

## 16. Handoff notes

The failure receipt is iteration 2 of WP C. The driver must keep `TURN_TIMEOUT_SECS`
large enough for a multi-hour slow-provider run (iteration 2 took 3 h 14 min); fix the
driver timeout only in the receipt, not in the harness.
