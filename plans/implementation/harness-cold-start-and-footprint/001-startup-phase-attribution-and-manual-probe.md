# Harness Cold-Start and Footprint Milestone 001 — Startup phase attribution and manual probe

Status: proposed

Repository baseline: `6ae3610f090959551d57cb1ffbda7a16b45b553a`

Source roadmap:

- `plans/subsystems/harness-cold-start-and-footprint-roadmap.md#7-milestones` (CSF001)

Long-term requirements:

- `plans/000-long-term-specification.md#28-observability`
- `plans/000-long-term-specification.md#24-protocol-and-storage-requirements`
- `plans/000-long-term-specification.md#26-reliability-and-recovery`

Applicable ADRs:

- None. This milestone adds no schema, protocol, configuration key, authority, or
  durable data. It adds opt-in debug tracing and a development-only manual probe.

Primary class: infrastructure

Baseline evidence:

- `plans/validation/harness-cold-start-and-footprint/local-baseline-2026-12-24.md`

## 1. Objective

Make the harness startup budget attributable and reproducible without changing default
behavior: emit content-free debug phase timings through the existing tracing surface,
and provide a manual local probe that isolates roots, uses a loopback fixture, and
records startup/memory samples for version, exec, and daemon modes.

## 2. Why this milestone is ready

No hard or interface dependency. The baseline record already fixes the measured local
starting point on this repository and demonstrates the probe shape. The existing
tracing initialization and `RUST_LOG` selection are stable and require no new
configuration. Existing daemon lifecycle tests pin the startup phases that must remain
ordered; this milestone only observes them when debug logging is enabled.

## 3. Current implementation evidence

At baseline `6ae3610f090959551d57cb1ffbda7a16b45b553a`:

- `crates/codegg-cli/src/commands/daemon.rs::run_daemon` performs config load, lock
  acquisition, socket probe, `init_migrated_daemon_catalog`, `MemoryStore` creation,
  `resolve_agents_with_context`, provider registration, subagent pool construction,
  `bootstrap_search_runtime`, `CoreDaemon::with_deps_and_identity`, recovery calls,
  socket binding, metadata write, and the readiness line in one sequence. No phase
  duration is emitted.
- `src/exec.rs::ExecMode::run` performs config, provider registration/credential
  resolution, agent resolution, permission setup, search bootstrap, tool registry
  construction, and loop setup; no phase duration is emitted.
- `crates/codegg-client/src/connect.rs::connect_or_start_local_daemon` performs
  verified connect attempts and fixed-interval sleeps; no attempt timing or count is
  emitted.
- `crates/codegg-cli/src/main.rs::main` configures tracing after Clap parsing. When
  `RUST_LOG` is set (or verbosity >= 2), logs go to the debug log file under the
  resolved daemon paths; otherwise tracing is a no-op or stderr default. In the isolated
  probe environment the log path is predictable under `CODEGG_DAEMON_HOME`.
- The baseline record shows the current local totals: `--version` ~19.6 ms; `exec`
  first request ~29.4 ms disabled and ~43.5 ms enabled; daemon ready ~103.9 ms fresh /
  ~42.4 ms warm disabled and ~122.9 ms fresh / ~60.4 ms warm enabled. Those totals do
  not split the work inside each phase.

**Why existing verification missed the breakdown.** Tests assert behavior and ordering,
not per-phase duration. The only prior measurement was whole-process wall time and RSS
external to the repository.

## 4. Invariants that must not regress

- **Default silence and behavior are unchanged.** With `RUST_LOG` unset and no verbose
  flags, no phase event reaches stdout/stderr or a file; daemon readiness output,
  recovery order, protocol behavior, and exit paths are unchanged.
- **Opt-in through existing logging only.** Use existing tracing and `RUST_LOG` target
  filtering. Do not add a config key, environment toggle, protocol field, metrics
  endpoint, or schema change.
- **Content-free fields.** Timing events carry only a fixed phase/event name, elapsed
  milliseconds, and optional small counts (for example attempt number). They carry no
  file paths, endpoint URLs, environment values, command arguments, model names,
  prompts, session/project identifiers, or secrets.
- **No benchmark gate or CI lane.** The manual probe is development tooling; it is not
  wired into `scripts/verify.sh`, CI, or a threshold check. Its exit status reports
  setup/run failure, not whether a timing target was met.
- **Isolation.** The probe never reads or writes the real user home/config/data/daemon
  paths, never starts a live provider, and binds only to loopback.
- **No side effects from instrumentation.** Phase timing must not spawn work, change
  ordering, delay readiness beyond negligible clock reads, or hold locks across
  measurements.

## 5. Scope

### In scope

- Debug-level phase timing events for `run_daemon` startup, `ExecMode::run` startup,
  and client connect attempts/readiness.
- A small development-only manual probe under `dev/startup_probe/` with a README:
  isolated root creation, loopback non-tool OpenAI-compatible SSE fixture, config
  templates for search disabled/enabled/missing-sidecar, fresh/warm daemon catalog modes,
  version/exec/daemon modes, sample aggregation (median/min/max and raw JSONL), safe
  process-group cleanup, and leftover-process reporting.
- Focused tests for the timing helper (debug-only/content-free) and a probe self-check
  for summary/config/isolation helpers.
- A short source-verified note in `dev/startup_probe/README.md` and, if useful, a
  pointer in `docs/debug.md` to the debug-log `RUST_LOG` selection.

### Explicitly out of scope

- Applying any optimization to the measured phases (CSF002/CSF003 own the two evidenced
  ones).
- Changing CLI argument parsing, Tokio runtime construction, daemon startup order,
  config loading, memory-store loading, agent resolution, SQLite migration, event-log
  capacity, or search bootstrap behavior.
- A live provider, Bedrock, Lambda, or Strands reproduction.
- Any CI job, benchmark assertion, binary-size gate, coverage gate, or stored baseline
  threshold.

## 6. Required production changes

### Core/domain

No domain model change. Add a small internal timing facility (or inline debug events
with a helper) in the binary/client modules that need it:
`crates/codegg-cli/src/commands/daemon.rs`, `crates/codegg-cli/src/commands/exec.rs`
or `src/exec.rs` as appropriate, and `crates/codegg-client/src/connect.rs`. Use
`tracing::debug!` with target `codegg::startup` (or the nearest existing target
convention), fixed phase names and integer microseconds or milliseconds. Keep the
helper tiny and do not introduce a new crate or dependency.

### Storage and migrations

None. Do not instrument by writing timing rows to SQLite or files. Debug logs are the
only output.

### Protocol and DTOs

None.

### Runtime and concurrency

- Daemon: record a start instant at the beginning of `run_daemon` (after tracing is
  initialized) and emit one phase event at each boundary: lock acquisition, socket
  probe, storage init, session store, memory store, agent resolution, provider
  registration, subagent pool, search preparation/bootstrap, daemon construction,
  recovery state, recovery jobs, Git publication reconciliation, and socket bind/ready.
  Each event includes its own phase duration and elapsed since `run_daemon` start.
- Exec: the same pattern for config/provider preparation, agent resolution, permission
  setup, search preparation/bootstrap, tool registry construction, and loop ready.
- Client connect: emit attempt index/outcome class and elapsed, final readiness elapsed,
  and total attempts on success/failure. Never log the endpoint path or daemon log path.
- Do not instrument inside per-event hot loops or wrap the whole process in a span that
  changes propagation.

### Frontend or operator surface

No TUI or CLI output changes. The probe prints its own JSON/text summary to stdout when
run manually.

### Security and authorization

Timing fields must exclude secrets, paths, endpoints, env values, prompts, and IDs.
Probe configs contain only a synthetic loopback key and fixture model; process
environment strips provider keys and uses a restricted `PATH`. Probe refuses to run if
required binary/config paths are missing and cleans up process groups on interrupt.
No permissions or sandbox behavior changes.

### Documentation and static guards

- Add `dev/startup_probe/README.md` with exact manual invocation, isolation statement,
  what each metric means, the local-only/no-gate boundary, and a dated
  `## Source verification` note.
- Optionally add a brief pointer in `docs/debug.md` to selecting
  `RUST_LOG=codegg::startup=debug`; add its dated `## Source verification` note if edited.
- Do not edit generated assets or hand-edit any guard manifest. Follow repository
  comment rules; use sanctioned banking only if a guard requires it.

## 7. Ordered work packages

### Work package A — Phase timing events

Intent: make startup phases visible only when debug logging is requested.

Required changes:

- Add the minimal timing helper/events listed in §6.
- Keep phase names fixed and content-free; include elapsed and phase duration; emit via
  the existing tracing subscriber.
- Ensure exec/daemon startup logs do not change default outputs or error paths.

Acceptance evidence:

- A focused test captures a timing event at debug and asserts the fixed phase name,
  numeric durations, and absence of path/env/secret substrings; another asserts no event
  is emitted above debug level.
- An existing daemon readiness/lifecycle test still passes with and without
  `RUST_LOG` set.

### Work package B — Manual probe

Intent: give maintainers a repeatable local measurement command without a gate.

Required changes:

- Create `dev/startup_probe/startup_probe.py` (and `README.md`) supporting version,
  exec, and daemon modes; search disabled/enabled/missing-sidecar; fresh/warm daemon
  catalog; configurable sample count and output JSONL path.
- Build every case under a fresh temporary root with isolated `HOME`, XDG dirs,
  `CODEGG_DAEMON_HOME`, `CODEGG_DATA_HOME`, `CODEGG_TUI_CONFIG`, `TMPDIR`, and
  restricted `PATH`; drop provider env keys.
- Start a loopback OpenAI-compatible SSE fixture that records the first request
  timestamp and returns a short non-tool completion. Reuse the existing
  `dev/harness_lab` fixture style or a self-contained minimal server; do not depend on a
  live provider.
- Measure parent `wait4` peak RSS and sampled process-tree RSS; for daemon readiness
  detect the existing `Core daemon listening` line and optionally time
  `daemon status`; terminate process groups and report leftovers.
- Discard one warm-up sample per case by default, compute median/min/max, and print raw
  values. Never fail based on a timing threshold.
- Validate with a `--self-check` path that exercises statistics and isolated config
  generation without spawning codegg.

Acceptance evidence:

- `--self-check` passes; one manual run per mode completes and reports raw values plus
  medians; interrupting a run leaves no unowned process group; no user home path is
  touched.

### Work package C — Record the measured breakdown

Intent: turn the baseline totals into phase-attributed planning evidence.

Required changes:

- Run the probe against a release build at the implementation commit and record the
  phase breakdown/raw values in `plans/validation/harness-cold-start-and-footprint/`
  as a dated addendum to the baseline (not a new gate).
- Compare with the 2026-12-24 baseline and list which phases are material (>2 ms or
  notable memory) as candidates for future plans.

Acceptance evidence:

- Dated validation record names binary SHA, environment, sample counts, raw data, and
  the phase conclusion; no production optimization is bundled into this milestone.

## 8. Failure, cancellation, restart, and contention semantics

- Phase timing is observation only; if the tracing sink is unavailable, existing
  behavior is unchanged.
- Probe interruption must terminate spawned child process groups and remove only its own
  temporary root. A daemon already listening on a probe path must not be killed unless
  it was spawned by that probe run.
- Probe failures (missing binary, fixture failure, nonzero codegg exit, leftover child)
  return nonzero and are printed; they are not treated as timing verdicts.
- No persistent state survives a probe run except an explicitly requested output file.

## 9. Compatibility and migration

No compatibility or migration change. Old logs simply lack the new debug events; no
consumer depends on them. No config/protocol/schema version changes. Removing the probe
later requires no migration.

## 10. Required tests

### Focused unit tests

- Debug timing helper/events: emit only at debug level, fixed phase names, numeric
  elapsed fields, and no paths/env/secret/prompt/ID substrings.
- Probe helper self-check: statistics, config generation, root isolation, and
  process-group cleanup planning.

### Integration tests

- Existing daemon readiness/lifecycle test runs unchanged with logging unset; optional
  smoke assertion that `daemon start` stdout still contains only the readiness line and
  no timing event.
- Existing client connect tests remain green; connect instrumentation does not change
  errors or timing bounds.

### Restart and recovery tests

No new restart path; run the existing daemon startup/recovery ordering test
(`bootstrap_phases_match_documented_order`) to prove instrumentation does not alter
phase order.

### Contention and cancellation tests

Probe interruption test or manual check with a deliberately slow fixture: child process
group is terminated, temporary root is cleaned, and no live fixture remains. No
production concurrency change.

### Security and negative tests

- Timing output contains no configured synthetic secret, env value, workspace path, or
  endpoint path.
- Probe refuses missing binary/config and reports leftover processes instead of silently
  passing.

### Migration and compatibility tests

None required beyond existing startup tests; no schema or protocol changed.

## 11. Required verification commands

```bash
# focused tests first
cargo test -p codegg-cli
cargo test -p codegg-client --test client_surface
cargo test --test core_daemon -- bootstrap_phases_match_documented_order

# probe self-check and one manual local sample set
python3 dev/startup_probe/startup_probe.py --self-check
# (manual, after a release build) see dev/startup_probe/README.md

# static guards and formatting
cargo fmt --all -- --check
scripts/verify.sh quick
```

Record actual commands and results in the closure record. Do not claim commands that
were not run. If the test-portfolio or comment-budget guard requires re-banking, use
only the sanctioned repository scripts and never hand-edit the manifests.

## 12. Documentation updates

- `dev/startup_probe/README.md` — new manual probe documentation and dated source
  verification.
- `docs/debug.md` — optional short pointer to debug-log startup phase selection; add a
  dated `## Source verification` note if edited.
- No architecture contract changes. Update the baseline validation addendum with the
  phase-attributed measurements.

## 13. Acceptance criteria

1. Debug phase events are emitted only when requested through existing tracing
   configuration, with fixed phase names and numeric durations, and contain no sensitive
   or variable content.
2. Default `codegg --version`, `exec`, and `daemon start` output, exit codes, readiness
   behavior, and recovery order are unchanged.
3. The manual probe produces isolated version/exec/daemon samples with search
   disabled/enabled/missing-sidecar and fresh/warm catalog modes, reports peak parent and
   tree RSS plus first-request/ready timing, and leaves no surviving child process.
4. The probe is not wired into CI or `scripts/verify.sh` and imposes no timing threshold.
5. A dated phase-attribution record identifies material phases against the 2026-12-24
   baseline and proposes evidence-based candidates without implementing them here.

## 14. Stop conditions

Stop and report rather than improvise when:

- a phase cannot be timed without adding a config key, protocol change, or cross-crate
  dependency;
- emitting debug timing changes default output, logging destinations, or startup order;
- the probe would require live provider access, real user directories, or a permanent
  CI/benchmark gate;
- repository evidence shows a measured phase is dominated by a subsystem owned by
  another roadmap and the work would need that subsystem's contract changed.

## 15. Closure evidence required

The closure record must live at
`plans/closure/harness-cold-start-and-footprint/001-status.md` and contain:

- a requirement-to-evidence matrix for §13;
- the exact files added/changed and confirmation no config/protocol/schema/authority
  changed;
- §11 commands and actual results, distinguishing any not-run or failed command;
- the focused timing-event test evidence and probe `--self-check` result;
- one manual probe run summary and the dated validation addendum;
- confirmation the probe is absent from CI/verify and no threshold gate was added;
- roadmap/registry disposition and a dated `## Source verification` note.

## 16. Handoff notes

- Implement against the current baseline and re-check the current source before editing;
  preserve unrelated user changes.
- Keep the timing helper minimal; do not turn this into a general metrics framework.
- Never log raw `Config` values or environment; phase names must remain fixed strings.
- The local baseline was measured on macOS arm64 with warm filesystem cache and a local
  fixture; do not generalize it into cloud or live-provider claims.
- Do not run Cargo/build/format commands before handoff unless the plan is approved for
  implementation; the commands above are for implementation verification.

## Source verification

**2026-12-24** — checked the repository at
`6ae3610f090959551d57cb1ffbda7a16b45b553a`: read
`crates/codegg-cli/src/{main.rs,commands/daemon.rs,commands/exec.rs,commands/launch.rs}`,
`src/exec.rs`, `src/core/{daemon_construct,daemon_bootstrap,event_log}.rs`,
`crates/codegg-client/src/connect.rs`, `src/core/instance.rs`,
`dev/harness_lab/{provider_fixture,supervisor}.py`, and the local baseline evidence
`plans/validation/harness-cold-start-and-footprint/local-baseline-2026-12-24.md`. A
release build was run to obtain the baseline measurement binary; no test, formatting,
production-code, live-provider, or credential command was run for this proposed plan.
