# ADR-0095: Provider inference idle bounds and pre-output retry policy

Status: accepted — owner acceptance recorded 2026-12-15

Date: 2026-12-15
Accepted: 2026-12-15

Decision owners: repository owner (David Bowman)

Related specification sections:

- `plans/000-long-term-specification.md#11-daemon-owned-provider-connections-and-eggpool`
- `plans/000-long-term-specification.md#26-reliability-and-recovery`

Affected subsystem roadmaps:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md` — M005.

## Context

Provider turns currently apply fixed stream setup (120 s), first-event (240 s) and inter-event
idle (120 s) timeouts, a three-attempt loop cap, and a 300 s / 6-attempt retry context chain cap.
`architecture/provider.md` and `architecture/retry.md` still cite older values. OpenScale's
`deepseek/deepseek-v4.1-flash` is intentionally slow (about 30 TPS, TTFS observed above 220 s,
queue waits under a two-call concurrency bound). A total request deadline or a short first-event
bound kills legitimate queued calls; retries after visible output would corrupt a stream, and
provider fallback would violate selection. The owner selected no total deadline and a long idle
bound, cancellable at any time.

## Decision drivers

- Never fail a healthy slow call solely because of a total wall-clock deadline.
- Bound only real inactivity, with defaults larger than observed queue+TTFS and configurable.
- Retry only failures before visible output starts, honoring Retry-After, bounded by attempts.
- Preserve the selected provider; cancellation must abort promptly during any wait.

## Considered options

### Option A — No total deadline, long configurable idle bounds, pre-output attempts (chosen)

Remove any total inference deadline. Keep optional per-phase inactivity bounds: setup (default
300 s), first event (default 300 s), and inter-event idle (default 180 s), overridable through
provider timeout configuration. Retry only before visible output, bounded by attempt count (default
3) with full-jitter exponential backoff (cap 30 s) and Retry-After honored up to 60 s; remove the
wall-time retry-chain cap. Cancellation aborts waits/streams promptly. No provider fallback.

### Option B — Raise a total request deadline

Rejected: any fixed total deadline eventually kills a queued slow call or a long tool/reasoning
response, contrary to the owner's answer.

### Option C — Keep timeouts and only add more retries

Rejected: retries do not fix a first-event bound that fires before TTFS and can duplicate queued
calls.

## Decision

Provider inference imposes no total wall-clock deadline. Only setup, first-event and inter-event
idle bounds apply; defaults are long (300 s / 300 s / 180 s) and configurable at provider level,
with per-connection overrides where existing provider configuration allows. Retry policy applies
only to transient failures before any visible output; attempts are bounded (default 3) with
exponential backoff and full jitter capped at 30 s; Retry-After is honored up to 60 s; no wall-time
retry-chain cap applies. Retry stops permanently once output becomes visible. No cross-provider
fallback is introduced. Turn cancellation aborts setup, queue wait, first-event wait, retry sleeps
and active streams.

## Consequences

### Positive

- Slow queued providers and local inference complete reliably.
- Configuration can still tune bounds for operators who want faster failure.

### Negative

- Genuinely dead upstreams are observed only after the long idle bound unless the user cancels.
- Retry behavior differs from the old wall-time cap; docs and tests must be updated.

### Neutral or deferred

- Adaptive provider-specific timeouts are out of scope.

## Compatibility and migration

Existing provider timeout configuration is honored; new optional fields default to the new long
values. `architecture/provider.md` and `architecture/retry.md` are corrected to the implemented
values. No storage migration is required unless an existing config schema needs additive optional
fields; those stay backward-compatible.

## Security and reliability implications

Long waits remain bounded by idle timeouts and explicit cancellation, limiting resource leaks from
dead streams without imposing a total deadline. Retries are restricted to the same selected
provider and pre-output failures, avoiding duplicate visible streams and data exposure to another
provider. Backoff and Retry-After caps prevent tight retry loops.

## Verification

Unit tests for timeout classification, idle reset on stream events, retry before/after visible
output, Retry-After handling, attempt bounds, cancellation during each wait phase and config
overrides; architecture docs re-checked; a live OpenScale `deepseek/deepseek-v4.1-flash` call with
long TTFS completes without timeout and is captured in receipts.

## Acceptance record

Accepted by the repository owner (David Bowman) on 2026-12-15 under work order 2, after the owner answered the design question: no total deadline and a long idle bound, cancellable at any time. Acceptance authorizes M005 only.

## Supersession

None.

## Source verification

Verified 2026-12-15 against `src/agent/provider_turn.rs`, `crates/codegg-providers/src/retry.rs`,
`crates/codegg-providers/src/error.rs`, `crates/codegg-config/src/schema.rs`,
`architecture/provider.md` and `architecture/retry.md` at `7d6ecfe39`, and OpenScale provider
documentation/model limits.
