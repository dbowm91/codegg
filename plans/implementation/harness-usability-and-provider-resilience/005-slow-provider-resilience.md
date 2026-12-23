# Harness Usability and Provider Resilience Milestone 005 — Slow-provider resilience

Status: closed

Closure record: `plans/closure/harness-usability-and-provider-resilience/005-status.md`

Repository baseline: `work/workorder2-20261215` at `7d6ecfe39`

Source roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md#11-daemon-owned-provider-connections-and-eggpool`
- `plans/000-long-term-specification.md#26-reliability-and-recovery`

Applicable ADRs:

- `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`

Primary class: capability

## 1. Objective

Remove total inference deadlines and make provider timeout/retry behavior resilient for very slow
queued providers: long configurable setup/first-event/inter-event idle bounds, pre-output-only
retries bounded by attempts with Retry-After support, prompt cancellation, and no provider fallback.

## 2. Why this milestone is ready

Provider turn timeout/retry logic is isolated in `src/agent/provider_turn.rs` and
`crates/codegg-providers/src/retry.rs` with existing tests and config plumbing; ADR-0095 fixes the
policy. No storage migration is required.

## 3. Current implementation evidence

- `src/agent/provider_turn.rs` uses fixed `STREAM_SETUP_TIMEOUT` (120 s),
  `FIRST_EVENT_IDLE_TIMEOUT` (240 s), `STREAM_IDLE_TIMEOUT` (120 s), a three-attempt loop, and
  transient-only retry with exponential full-jitter backoff capped at 30 s and Retry-After capped
  at 30 s; retry stops after visible output starts. No cross-provider fallback exists.
- `crates/codegg-providers/src/retry.rs` `RetryContext::for_operation()` imposes a 300 s /
  6-attempt chain cap, also used by loop/turn-completion operations; `ProviderConfig` has
  `timeout: Option<ProviderTimeout>` but provider_turn does not consume configurable long bounds.
- `architecture/provider.md` still cites 90 s idle/120 s first-event setup and
  `architecture/retry.md` cites a 180 s chain; both are stale against code.
- OpenScale `deepseek/deepseek-v4.1-flash` has ~30 TPS, TTFS observed above 220 s and queue waits
  under a two-call concurrency bound. OpenScale base `https://api.openscale.so/v1`; model supports
  context ~1,048,568, max output 384,000, reasoning_effort values none/low/high/max.

## 4. Invariants that must not regress

- No total inference wall-clock deadline; only inactivity bounds and explicit cancellation stop a
  waiting call.
- Retry never occurs after any visible assistant output has started; no provider fallback.
- Cancellation aborts setup, queue/first-event waits, retry sleeps and active streams promptly.
- Attempt count bounds retries without imposing a wall-time retry chain cap on provider inference.
- Timeout/retry changes do not affect non-inference retry contracts beyond what ADR-0095 states.

## 5. Scope

### In scope

- Configurable provider timeout bounds consumed by provider turns, with long defaults.
- Removal of total/chain deadlines for provider inference; retry policy updates (attempts,
  Retry-After cap, no wall-time chain cap).
- Tests and documentation for the changed contract; live OpenScale slow-call proof support.

### Explicitly out of scope

- Provider fallback routing, stream resumption, or queue position inspection.
- Changing unrelated operation retry budgets (e.g., git/network) except where shared
  `RetryContext` callers rely on the removed provider chain cap.

## 6. Required production changes

### Core/domain and config

- Extend `ProviderTimeout`/provider config additively so setup, first-event and inter-event idle
  bounds are configurable per provider (and inherited defaults) with defaults 300 s / 300 s / 180 s;
  optional retry attempts default 3 and Retry-After cap 60 s if exposed. Validate bounds are
  positive and no field accepts a total deadline.

### Runtime and concurrency

- Replace fixed constants in `provider_turn.rs` with resolved provider bounds; reset the idle
  bound on each streamed event; enforce only inactivity. Update retry loop/`RetryContext` so
  provider inference retries are bounded by attempts, not elapsed chain time, keep full-jitter
  backoff capped at 30 s, honor Retry-After up to 60 s, stop retrying once output is visible, and
  abort promptly on cancellation in every wait phase. Ensure the selected provider is never swapped.

### Provider adapters

- No wire format change; ensure long SSE/chat-completions/Responses streaming uses per-event idle
  timers correctly and does not buffer-block beyond idle detection.

### Documentation and static guards

- Correct `architecture/provider.md` and `architecture/retry.md` (and any cited config docs)
  to the implemented values and the no-total-deadline rule; verify provider resilience ownership
  guard `check_provider_resilience_ownership.py`.

## 7. Ordered work packages

### Work package A — Configurable idle bounds and no total deadline

Intent: slow setup/first-event/inter-event waits succeed with long defaults.

Acceptance evidence: config/timeout unit tests with small overrides and injection harness.

### Work package B — Retry policy and cancellation

Intent: pre-output retries, Retry-After, no wall-time chain cap, prompt cancellation.

Acceptance evidence: retry/cancellation unit tests and mock-provider integration tests.

### Work package C — Documentation and live OpenScale proof

Intent: align docs and prove a real slow call completes.

Acceptance evidence: doc diff plus live receipt of `deepseek/deepseek-v4.1-flash` max-reasoning
request with measured TTFS and no timeout; recorded in provenance.

## 8. Failure, cancellation, restart, and contention semantics

Idle expiry produces a typed transient timeout subject to retry only before output; exhaustion
surfaces a typed provider error with attempt count. Cancellation during backoff/wait/stream returns
promptly and does not schedule another attempt. Daemon restart aborts in-flight HTTP streams as
today; durable turn state remains unchanged. Concurrent turns have independent timers; no shared
mutable timeout state.

## 9. Compatibility and migration

Existing provider config shapes remain valid; new optional fields default to long values. Existing
timeout env/config overrides remain honored where defined. No storage migration. Docs corrected to
match code.

## 10. Required tests

### Focused unit tests

- Idle reset on events; setup/first-event/inter-event expiry using configured bounds.
- Retry before output vs no retry after visible delta; attempt cap; Retry-After honoring; backoff
  jitter bounds; no wall-chain termination.
- Cancellation during setup wait, first-event wait, backoff sleep and streaming.

### Integration tests

- Mock slow provider whose first event exceeds old 240 s logic (using small configured bounds to
  prove behavior) streams to completion; a queued/no-event stream times out only at idle bound.
- Retry-after-429/no-output retries same provider and succeeds; visible-output error fails without
  duplicate request.

### Contention and cancellation tests

- Concurrent turns on slow provider both complete with independent timers; cancel one leaves other.

### Security and negative tests

- Provider URL/model identity unchanged across retries; no fallback even when multiple connections
  exist; error text redacts credentials.

## 11. Required verification commands

```bash
cargo test -p codegg --lib -- provider_turn
cargo test -p codegg-providers --lib -- retry
cargo test -p codegg-config --lib -- timeout
python3 scripts/check_provider_resilience_ownership.py
python3 scripts/check_provider_wire_boundary.py
scripts/verify.sh quick
```

## 12. Documentation updates

- `architecture/provider.md` — timeout phases/defaults, no total deadline, cancellation.
- `architecture/retry.md` — attempt-based pre-output retry, Retry-After cap, chain semantics.
- `docs/providers.md` / `docs/configuration.md` — timeout configuration fields and defaults.
- `codegg.example.jsonc` if example config exposes these fields.

## 13. Acceptance criteria

- No total provider inference deadline exists; setup/first-event/inter-event idle bounds default to
  300 s/300 s/180 s and are configurable.
- Retries occur only before visible output, are attempt-bounded, honor Retry-After up to 60 s, and
  cancellation aborts promptly in all phases.
- A live OpenScale `deepseek/deepseek-v4.1-flash` call with long TTFS completes without timeout
  and is receipted.

## 14. Stop conditions

- If removing provider chain caps breaks an unrelated retry invariant guarded by tests, stop and
  scope the exception rather than deleting the guard.
- If provider config cannot express these bounds without a breaking schema change, stop and report.

## 15. Closure evidence required

Timeout/retry/cancellation test output, guard results, updated docs, and live OpenScale receipt
(timing, model, max reasoning, no timeout) under the work-order provenance directory.

## 16. Handoff notes

Never log or commit the OpenScale key; read it at runtime from the work-order file or inject via
environment into an isolated config. Real TTFS can exceed 220 s, so live calls may take several
minutes; do not use short polling loops that violate timeouts. The default shell cwd is a different
worktree; use absolute candidate paths.
