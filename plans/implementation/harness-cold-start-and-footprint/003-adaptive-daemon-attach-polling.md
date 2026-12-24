# Harness Cold-Start and Footprint Milestone 003 — Adaptive daemon attach polling

Status: proposed

Repository baseline: `6ae3610f090959551d57cb1ffbda7a16b45b553a`

Source roadmap:

- `plans/subsystems/harness-cold-start-and-footprint-roadmap.md#7-milestones` (CSF003)

Long-term requirements:

- `plans/000-long-term-specification.md#24-protocol-and-storage-requirements`
- `plans/000-long-term-specification.md#26-reliability-and-recovery`
- `plans/000-long-term-specification.md#29-system-invariants`

Applicable ADRs:

- None. No protocol, config key, schema, authority, or daemon readiness contract
  changes. The change is confined to retry scheduling inside the existing local daemon
  client.

Primary class: capability

Baseline evidence:

- `plans/validation/harness-cold-start-and-footprint/local-baseline-2026-12-24.md`
  (fresh daemon ready in ~104 ms disabled / ~123 ms enabled; warm in ~42–60 ms; fixed
  100 ms client poll and 200 ms desktop poll).

## 1. Objective

Reduce avoidable post-readiness attach latency for an autostarted daemon by replacing
the fixed `poll_interval` sleep in `connect_or_start_local_daemon` with a bounded early
retry schedule that grows to the existing `poll_interval` ceiling, while preserving the
verified daemon-identity handshake, `startup_timeout`, lock/refusal rules, competing
launcher behavior, and all error variants.

## 2. Why this milestone is ready

No hard dependency. `crates/codegg-client/src/connect.rs::connect_or_start_local_daemon`
already owns a bounded retry loop with a verified handshake and a caller-supplied
`poll_interval` option. Existing `client_surface` tests exercise healthy reuse, a stale
unresponsive endpoint, and early child exit, and can host the new timing/attempt tests.
CSF001 is a soft evidence dependency only.

## 3. Current implementation evidence

At baseline `6ae3610f090959551d57cb1ffbda7a16b45b553a`:

- `crates/codegg-client/src/connect.rs::connect_or_start_local_daemon` first calls
  `verified_connect` and returns immediately if a healthy daemon answers. Otherwise, if
  autostart is enabled, it spawns `codegg daemon start --endpoint <arg>
  --force-take-lock` with a detached process group and loops:
  1. `verified_connect`;
  2. if the child exited, a competing-launcher loop that repeatedly calls
     `verified_connect` then sleeps `poll_interval` until the deadline, returning
     `ClientError::ChildExited` at deadline;
  3. a deadline check that kills/reaps the child and returns
     `ClientError::StartupTimeout`;
  4. `tokio::time::sleep(options.poll_interval)`.
- `LocalDaemonOptions` exposes `startup_timeout`, `poll_interval`, `endpoint`,
  `endpoint_argument`, `lock_path`, `log_path`, `executable`, and `autostart`.
- `src/core/instance.rs::ConnectOrStartOptions::for_default_paths` sets
  `poll_interval: Duration::from_millis(100)`; `crates/codegg-cli/src/commands/launch.rs`
  sets 100 ms explicitly; `apps/desktop/src-tauri/src/lib.rs` sets 200 ms; ACP uses the
  default. Tests override `poll_interval` to 10 ms or 50 ms.
- `verified_connect` performs a connect, HELLO `daemon_id`, and `SnapshotDaemon`
  identity match within a per-attempt timeout of `min(remaining, 1 s)`. A stale endpoint
  that never answers is bounded, and a lock-held/inconsistent endpoint must remain
  refused.
- The baseline probe measured daemon ready lines at ~103.9 ms (fresh disabled) to
  ~122.9 ms (fresh enabled), and ~42.4–60.4 ms on a warm catalog. With no readiness
  event, a fixed 100 ms or 200 ms sleep can delay attach by up to one full interval after
  the daemon is listening.

**Why existing verification missed it.** Existing tests set a tiny poll interval and
assert only outcome/error classification and a broad stale-endpoint time bound; none
measures the wait between actual readiness and successful attach or asserts the early
retry cadence.

## 4. Invariants that must not regress

- **Verified identity only.** Attach still requires the HELLO `daemon_id` and matching
  `SnapshotDaemon` response. Faster polling never skips or reorders this probe.
- **Deadline and cleanup semantics.** `startup_timeout` remains the total bound; the
  child is killed and reaped on timeout; an early child exit returns
  `ClientError::ChildExited` after continuing to probe a competing launcher until the
  deadline; autostart disabled returns the existing not-found/inconsistent errors;
  `verified_connect`'s per-attempt timeout remains bounded.
- **Options contract preserved.** `LocalDaemonOptions` and
  `ConnectOrStartOptions` fields, defaults, and environment/executable resolution are
  unchanged. `poll_interval` remains the maximum retry delay (ceiling), including for
  callers/tests that pass small values or set a larger desktop value.
- **No extra daemon protocol or readiness output.** No new frame, field, socket, event,
  or readiness line is added. No frontend gets a private readiness channel.
- **No busy spin or connection storm.** The early schedule starts at a small positive
  delay, grows geometrically to the ceiling, and is bounded by both the deadline and a
  finite attempt cadence. A single attempt keeps its existing 1-second cap; an endpoint
  that hangs cannot turn faster polling into overlapping probes.
- **No log/stdout regression.** No new default output; debug timing/attempt events, if
  added using CSF001's content-free helper, exclude endpoint paths, PIDs, and daemon
  log paths where not already logged by existing paths.

## 5. Scope

### In scope

- Retry schedule/helper used by both the normal wait loop and competing-launcher loop in
  `crates/codegg-client/src/connect.rs`.
- Focused tests in `crates/codegg-client/tests/client_surface/` for earlier attach,
  ceiling cap, timeout, stale endpoint, early child exit, and competing launcher.
- Optional debug-only attempt/timing event aligned with CSF001.
- Updates to the polling descriptions in `architecture/core.md`,
  `architecture/client.md`, and any matching skill text, with dated source
  verification.

### Explicitly out of scope

- Daemon readiness notifications, event streams, protocol capability negotiation, or a
  new `wait_ready` RPC.
- Changing daemon startup phases, readiness output, lock semantics, or socket paths.
- Changing `ConnectOrStartOptions`/`LocalDaemonOptions` defaults or removing
  `poll_interval`.
- Changing the desktop app's 200 ms ceiling, the plain CLI's 100 ms ceiling, or the ACP
  caller's options; they inherit the improved early schedule through the same function.
- Reducing startup time of the daemon itself (separate roadmap milestones) or adding a
  benchmark/CI assertion.

## 6. Required production changes

### Core/domain

No domain model change. Add a small, pure retry-schedule helper (returning the next
sleep duration given the attempt index or previous delay and the configured ceiling) so
the cadence is unit-testable. Suggested shape: initial 5 ms, double on each attempt,
clamped to `max(poll_interval, 0)`, with a floor to avoid zero-delay busy spin when a
caller passes a zero/small interval. Any equivalent schedule is acceptable if it starts
materially below a 100 ms ceiling, reaches the ceiling within a few attempts, and never
exceeds `poll_interval`.

### Storage and migrations

None.

### Protocol and DTOs

None. No core frame, DTO, field, error variant, or readiness line changes.

### Runtime and concurrency

- Replace each fixed `tokio::time::sleep(options.poll_interval)` in
  `connect_or_start_local_daemon` with the scheduled delay, capped by the remaining
  deadline (`min(next, deadline.saturating_duration_since(now))`). Use the same
  schedule in the normal child-running loop and the competing-launcher loop, resetting
  on each new attempt only as appropriate to preserve the ceiling.
- Before each attempt, keep the existing deadline check and child status handling. Do
  not overlap attempts: one `verified_connect` runs to completion/timeout before the
  next sleep.
- Preserve `probe_timeout = min(remaining, 1 s)` inside `verified_connect`.
- Optional: emit a debug event per attempt with attempt number and outcome class only
  when debug logging is enabled (no endpoint path), matching CSF001's content-free
  rule.

### Frontend or operator surface

No TUI/CLI/desktop UI change. Autostarted launches from the plain CLI, ACP, and desktop
simply succeed sooner after the daemon starts listening.

### Security and authorization

No authority change. Faster polling does not bypass lock checks, identity verification,
or autostart-disabled behavior. Keep per-attempt timeout and deadline bounds so a
hostile/stale socket cannot cause unbounded work; do not log endpoint or environment
contents in any new debug event.

### Documentation and static guards

- Update `architecture/core.md` where it documents `ConnectOrStartOptions` and the
  100 ms default polling behavior to state that the interval is the retry ceiling and
  attach uses a bounded early backoff.
- Update `architecture/client.md`'s `connect_or_start_local_daemon` description and any
  matching `.opencode/skills/core/SKILL.md` sentence; add one dated
  `## Source verification` note per edited doc/skill.
- Keep comments minimal and follow comment-budget rules; do not add generated assets.

## 7. Ordered work packages

### Work package A — Schedule helper and loop integration

Intent: make the cadence testable and thread it through both connect loops.

Required changes:

- Add the pure helper and unit tests for the schedule (initial delay, growth, ceiling
  clamp, zero/tiny ceiling floor, deadline cap).
- Use it in `connect_or_start_local_daemon` for both loops; keep all existing error,
  timeout, child-reaping, and verification behavior.

Acceptance evidence:

- Unit tests pass for the schedule; existing `client_surface` tests pass unchanged; no
  overlapping probes or busy spin under a zero/small `poll_interval`.

### Work package B — Attach timing and attempt tests

Intent: prove the earlier attach and retained bounds.

Required changes:

- Add a fake delayed daemon fixture that starts answering only after a delay and a
  failing child launcher that records probe attempts/timings; assert attach completes
  shortly after readiness with the default 100 ms ceiling (for example, a 60–80 ms
  daemon appears before one 100 ms tick).
- Add tests for: unresponsive endpoint still bounded by `startup_timeout` and per-probe
  cap; early child exit still returns `ChildExited`; competing launcher is probed
  through the same schedule; autostart disabled still errors without spawning; ceiling
  is respected (no sleep exceeds `poll_interval`).

Acceptance evidence:

- The new timing test fails against the fixed-sleep baseline and passes after the
  change; all existing client tests pass.

### Work package C — Docs, skill and manual evidence

Intent: keep contracts truthful and record the local effect.

Required changes:

- Update `architecture/core.md`, `architecture/client.md`, and the matching skill text
  as in §6.
- Use CSF001's manual probe (or equivalent autostart measurement) on a release build to
  record a before/after attach latency sample and raw attempts, in a dated validation
  note under `plans/validation/harness-cold-start-and-footprint/`; no gate.

Acceptance evidence:

- Docs/skills updated with dated source verification; manual note records raw values
  and binary SHA.

## 8. Failure, cancellation, restart, and contention semantics

- **Timeout:** at `startup_timeout`, the child is killed/reaped exactly as today and
  `StartupTimeout` returned; the faster schedule never extends the total bound.
- **Child exits early:** the competing-launcher loop continues with the same schedule
  until the deadline and returns `ChildExited` with its status, unless a verified daemon
  answers first.
- **Competing launchers:** multiple clients attaching to the same starting daemon each
  follow their own bounded schedule; exactly one daemon owns the singleton lock, and a
  competing child exit never triggers double-start or lock override.
- **Cancellation of the awaiting task:** dropping the future must not kill a daemon it
  did not own beyond existing child-kill-on-timeout behavior; existing ownership rules
  stay unchanged (the child is reaped after readiness by a spawned task where
  applicable). No new background task is added.
- **Stale/foreign endpoint:** `verified_connect` still times out per attempt and never
  returns an unverified client; the schedule cannot cause overlapping connection
  attempts to one hanging socket.

## 9. Compatibility and migration

No compatibility or migration change. Callers passing a small `poll_interval` (tests)
keep the same ceiling; callers with 100 ms/200 ms ceilings see a shorter first delay
and the same eventual interval. No config, protocol, or stored state changes. Removal of
the old fixed-delay path needs no migration.

## 10. Required tests

### Focused unit tests

- Schedule helper: starts below the ceiling, doubles/grows monotonically, clamps to
  `poll_interval`, handles a zero/tiny ceiling without zero-delay spin, and every delay
  is capped by remaining deadline.

### Integration tests

- Fake delayed daemon (listening after ~60–80 ms) with `poll_interval` 100 ms: attach
  completes well before 150 ms and close to the ready time; the fixed-sleep baseline
  would wait roughly a full 100 ms tick.
- Healthy daemon already running: immediate attach, unchanged.
- Child exits before readiness: `ChildExited` with status, both with and without a
  competing daemon that becomes ready.
- `autostart: false` with no daemon: existing error, no child spawned, no sleep loop
  beyond initial probe; lock-held inconsistent endpoint still refused.
- Unresponsive/stale endpoint: bounded by `startup_timeout`/`probe_timeout`, no
  overlapping probes (fixture counts accepted connections and timestamps).

### Restart and recovery tests

Existing daemon attach/startup tests remain green; no daemon restart behavior changes.

### Contention and cancellation tests

- Two clients autostarting concurrently with a slow-starting fake daemon: both attach
  using the schedule, only one child/daemon survives, and neither skips identity
  verification.
- Cancellation/dropped waiter test if the fixture supports it: no extra daemon or
  orphan process beyond the existing behavior.

### Security and negative tests

- A foreign socket that answers with a mismatched daemon id is still refused (never
  returned as attached) under the faster cadence.
- New debug output, if any, contains no endpoint path or environment value.

### Migration and compatibility tests

None required; options fields and defaults are unchanged. Existing tests passing
unchanged is the compatibility check.

## 11. Required verification commands

```bash
# focused tests first
cargo test -p codegg-client --test client_surface
cargo test -p codegg --lib core::instance

# static guards and formatting
cargo fmt --all -- --check
scripts/verify.sh quick
```

Remove any command that does not apply to the implemented tree; record the exact
invocations and results in the closure record. Do not claim unrun commands and do not
add a benchmark gate. A release-build manual attach measurement uses the CSF001 probe.

## 12. Documentation updates

- `architecture/core.md` — `ConnectOrStartOptions`/`poll_interval` described as a
  ceiling with bounded early backoff; readiness/verified-attach invariants stated.
- `architecture/client.md` — `connect_or_start_local_daemon` retry schedule.
- Matching skill text in `.opencode/skills/core/SKILL.md` (and any `server` skill
  sentence if it restates polling) updated together; dated `## Source verification`
  note.
- Dated validation note under `plans/validation/harness-cold-start-and-footprint/`.

## 13. Acceptance criteria

1. With the default 100 ms `poll_interval`, an autostarting client attaches shortly
   after a daemon becomes ready instead of waiting for the next fixed tick, and no
   sleep ever exceeds the configured `poll_interval`.
2. The verified HELLO/`SnapshotDaemon` identity handshake, `startup_timeout`, child
   kill/reap, `ChildExited`, autostart-disabled errors, lock-held refusals, and
   per-attempt timeout are all unchanged and covered by tests.
3. The same schedule applies to the normal wait loop and the competing-launcher loop;
   no overlapping probes occur and no busy spin occurs for zero/tiny intervals.
4. No protocol, config, schema, readiness-output, or options-field change exists; the
   desktop 200 ms and CLI 100 ms ceilings and test-specified small intervals keep their
   meaning as ceilings.
5. New debug output (if added) is content-free; docs/skills carry dated source
   verification; manual evidence records the local before/after attach sample.

## 14. Stop conditions

Stop and report rather than improvise when:

- earlier attach would require a new daemon protocol frame, readiness signal, socket,
  or event stream, or a change to daemon startup ownership;
- the schedule cannot bound per-attempt time or would cause overlapping probes/connection
  storms on a stale or hostile endpoint;
- a required caller depends on the first sleep being exactly `poll_interval` (would
  need an explicit contract decision);
- verification requires credentials, a live provider, or adding a benchmark/CI gate.

## 15. Closure evidence required

The closure record at
`plans/closure/harness-cold-start-and-footprint/003-status.md` must contain:

- a requirement-to-evidence matrix for §13;
- exact files changed and confirmation of no protocol/config/schema/options-field change;
- §11 commands and actual results (distinguishing not-run/failed);
- schedule-helper tests and attach-timing/attempt test evidence (including the failing
  baseline check if captured);
- stale/foreign endpoint, child-exit, competing-launcher, timeout, and autostart-disabled
  test evidence;
- docs/skill updates with dated source verification and the manual attach measurement;
- roadmap/registry disposition and dated `## Source verification` note.

## 16. Handoff notes

- Re-read `crates/codegg-client/src/connect.rs` and its `client_surface` fixtures before
  editing; there may be unrelated changes.
- Keep the schedule helper pure and small; do not add a dependency or a tunable config.
- Preserve `poll_interval` as a ceiling; test callers use 10 ms/50 ms and must continue
  to work without becoming zero-delay loops.
- Do not change daemon readiness output, `ConnectOrStartOptions` defaults, or the
  desktop caller's 200 ms value.
- Do not claim an overall cold-start metric from this milestone alone; report attach
  timing separately from daemon ready time.

## Source verification

**2026-12-24** — checked the repository at
`6ae3610f090959551d57cb1ffbda7a16b45b553a`: read
`crates/codegg-client/src/connect.rs`, `src/core/instance.rs`,
`crates/codegg-cli/src/commands/launch.rs`, `apps/desktop/src-tauri/src/lib.rs`,
`crates/codegg-client/tests/client_surface/`, `architecture/{core,client}.md`, and the
local baseline evidence
`plans/validation/harness-cold-start-and-footprint/local-baseline-2026-12-24.md`. A
release build was run to obtain the baseline measurement binary; no test, formatting,
production-code, live-provider, or credential command was run for this proposed plan.
