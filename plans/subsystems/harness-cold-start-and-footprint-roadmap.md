# Harness Cold-Start and Footprint Roadmap

Status: proposed

Repository baseline reviewed: `6ae3610f090959551d57cb1ffbda7a16b45b553a`

Long-term references:

- `plans/000-long-term-specification.md#24-protocol-and-storage-requirements`
- `plans/000-long-term-specification.md#26-reliability-and-recovery`
- `plans/000-long-term-specification.md#28-observability`
- `plans/000-long-term-specification.md#29-system-invariants`
- `plans/001-terminology-and-domain-model.md#3-deployment-terms`
- `plans/002-long-term-roadmap.md`
- `plans/003-planning-process.md`

Related ADRs:

- None required for the proposed milestones. They change no persisted schema, wire
  protocol, authorization rule, config key, or subsystem ownership. If lazy search
  implementation would change MCP service ownership, add a config key, or alter a
  protocol-visible status contract, the milestone stops and an ADR is registered first.
- `plans/adrs/ADR-0032-agent-workstream-coordination-and-shared-checkout-ownership.md`
  and `plans/adrs/ADR-0003-long-horizon-work-state-and-context-epochs.md` bound the
  wider shared-write and context boundaries; this line does not amend them.

Baseline evidence:

- `plans/validation/harness-cold-start-and-footprint/local-baseline-2026-12-24.md`

Predecessor work not reopened:

- `plans/subsystems/runtime-safety-resource-footprint-roadmap.md` and its closed M007
  binary-topology milestone. The release profile is already size-optimized and no
  binary-size or topology change is proposed here.
- `plans/subsystems/harness-token-efficiency-and-latency-corrective-addendum.md` owns
  token efficiency, prompt caching, progressive disclosure, and live measurements.
  This line borrows none of its authorizations and makes no token claim.
- No closed roadmap or closure record is reopened.

## 1. Purpose and ownership boundary

This line owns startup, attach, and resident-footprint work on CodeGG's existing Rust
harness after the 2026-12-24 local comparison with the Strands Harness SDK. It owns:

1. opt-in startup phase attribution and a repeatable manual local probe;
2. deferring the managed eggsearch sidecar connection and its startup diagnostics until
   a feature needs it, while keeping doctor/status/raw-MCP behavior truthful;
3. replacing fixed-interval daemon autostart polling with a bounded early schedule that
   preserves the verified daemon identity handshake and startup deadline.

It consumes the existing CLI/daemon composition, `SearchRuntimeContext` and
`McpService`, daemon startup and recovery sequence, and the client
`connect_or_start_local_daemon` contract.

It does **not** own:

- the Strands Harness SDK, its benchmark, AWS Lambda packaging, Bedrock, or any live
  provider measurement;
- agent-loop prompting, context packing, compaction, tool selection, prompt caching, or
  token efficiency (EFF line);
- daemon lifecycle ownership, singleton locking, recovery ordering, SQLite migration
  semantics, scheduler, session projection, or event replay window semantics;
- search-provider implementations, eggsearch behavior, MCP protocol/client changes, or
  search result quality;
- TUI visual design, startup project binding, or frontend feature changes;
- binary size/topology (closed M007) or a permanent benchmark/CI/coverage gate.

## 2. Work classification

### Invariants

- **No feature loss for speed.** Existing tools, permissions, approval modes, sandbox
  containment, host-scoped repository retrieval, explicit MCP entries, raw MCP exposure,
  plugin MCP contributions, diagnostic hints, recovery ordering, and event replay count
  semantics remain unchanged.
- **One shared search transport.** At most one eggsearch server process exists per
  process; concurrent first use shares one connection attempt; failure is non-fatal and
  does not respawn on every tool call.
- **Daemon identity is verified before attach.** Polling changes may never bypass the
  `SnapshotDaemon` daemon-id match, skip a lock/refusal check, or extend past
  `startup_timeout`.
- **Measurements are manual evidence.** No benchmark runs in CI, `scripts/verify.sh`, or
  a test gate; no threshold blocks a merge. Raw numbers are recorded with binary SHA,
  environment, sample count, and isolation.
- **No secret or content leakage in timing.** Startup timing fields are content-free:
  phase name and duration/count only, never paths, endpoints, prompts, environment
  values, or tokens.
- **No ownership or contract drift.** No schema, protocol, config key, or durable state
  change is introduced by these milestones.

### Capabilities

- A user on a fresh or existing install gets a usable default session without paying
  for a search sidecar that no turn has needed; the first search/retrieval call still
  works transparently.
- A frontend that autostarts the daemon attaches shortly after the daemon becomes ready
  rather than waiting for the next fixed poll tick, while retaining all timeout and
  competing-launcher behavior.
- A maintainer can see which startup phases consume the local budget and reproduce the
  baseline with one manual probe command.

### Infrastructure

- Debug-level, content-free startup phase events through the existing tracing surface.
- A development-only manual startup probe with isolated roots, a loopback fixture, and
  raw JSON output.
- A cancellation-safe, single-flight lazy connection state for eggsearch shared across
  runtimes and turn-scoped MCP views.
- Adaptive attach retry scheduling inside `connect_or_start_local_daemon`.

### Polish

- Clearer first-use search error/hint behavior when the lazy connection fails, matching
  the doctor's installation guidance without changing error classes.
- Updated architecture/skill documentation that distinguishes preparation from eager
  connection.

## 3. Non-goals

- Importing Strands features, shrinking CodeGG's tool/security/daemon surface to match a
  two-tool harness, or claiming a Lambda comparison from local macOS numbers.
- Changing the model call, provider transport retry policy, prompt size, or cold
  invocation billed duration.
- Removing SQLite, daemon singleton locking, recovery, asset resolution, project catalog,
  permissions, or MCP support to reduce startup.
- Redesigning fresh-root schema migration, reducing the default event-log capacity,
  changing replay guarantees, or preallocating less at the cost of dropping events.
- Adding a config key, environment-controlled production feature flag, protocol field,
  telemetry backend, or schema migration.
- Adding benchmark gates, CI lanes, performance assertions against wall-clock time,
  binary-size gates, or coverage gates.
- Fixing unrelated pre-existing baseline test failures (for example the stale tool
  catalog comparison or the built-in agent count tests recorded in earlier plans).

## 4. Current state

All code facts were checked against the repository baseline; performance facts are
local measurements from
`plans/validation/harness-cold-start-and-footprint/local-baseline-2026-12-24.md`.

### 4.1 Local baseline versus the reported Strands figures

The Strands blog (2026-11-30) reports, for the same agent on Amazon Nova Lite via
Bedrock in AWS Lambda arm64 at 1,024 MB, median of 100 cold starts: **50 ms Rust / 635 ms
TypeScript / 2,428 ms Python** cold initialization, **48 / 195 / 192 MB** peak memory,
relative initialization **1x / 12.7x / 48.6x**, and billed cold invocation
**~2.1 s / ~2.2 s / ~4.6 s**. The author caveats: "Init Duration is the time before the
handler runs", the Rust harness came from a pre-release branch while Python/TS were
0.6.0, the sample is one agent/model, and the benchmark script/raw results were still
pending. Warm answers were 1.2–2.1 s and model latency dominates the Rust/TS billed
duration.

At the baseline commit, isolated local macOS arm64 measurements with a loopback fixture
gave:

- `codegg --version`: **19.6 ms** total, 13.5 MiB parent peak RSS (runtime floor).
- `codegg exec` with search disabled: **29.4 ms** to first provider request, 41.0 ms
  total, 47.1 MiB parent RSS / 44.1 MiB sampled tree RSS.
- `codegg exec` with search enabled (managed sibling present): **43.5 ms** to first
  request, 61.6 ms total, 49.5 MiB parent / 50.2 MiB tree RSS.
- `codegg daemon start` fresh root: **103.9 ms** ready, 41.5 MiB tree RSS with search
  disabled; **122.9 ms**, 61.5 MiB with search enabled.
- `codegg daemon start` warm root (existing catalog): **42.4 ms**, 40.2 MiB tree RSS
  disabled; **60.4 ms**, 60.5 MiB enabled.

**Conclusion.** On local checks CodeGG's `exec` harness initialization and peak memory
are already in the same order of magnitude as the reported Strands Rust 50 ms / 48 MB,
not 12x/48x behind it; the warm daemon is also near that range. Fresh-root schema
creation is a one-time ~62 ms cost, and the enabled eggsearch sidecar is the largest
avoidable delta: ~18–20 ms and ~20 MiB sampled tree RSS. Strands' billed duration is
model-dominated and cannot be compared without a live run, which this line does not
authorize.

### 4.2 Search bootstrap is eager on every entry point

`src/search_backend/bootstrap.rs::bootstrap_search_runtime` calls
`bootstrap_search_backend` and `bootstrap_eggsearch`. When the effective backend is
`eggsearch`, `bootstrap_eggsearch` creates an `McpService`, optionally connects an
explicit `[mcp.eggsearch]` entry, calls `probe_managed_sidecar` (which spawns
`codegg-eggsearch --version`), resolves the managed or legacy command, calls
`connect_stdio_host_scoped` (spawns the server and performs MCP discovery), installs the
service into the process-global `state` slot, then calls `provider_status` with up to
a 15 s timeout and computes required/recommended coverage. A failed connection still
installs an empty service and lets startup continue.

That eager call is made by the daemon bootstrap (`crates/codegg-cli/src/commands/daemon.rs::run_daemon`
and other daemon command paths), TUI launch in non-socket modes
(`crates/codegg-cli/src/commands/launch.rs::launch_tui`), CLI exec
(`crates/codegg-cli/src/commands/exec.rs` and `src/exec.rs::ExecMode::run`), headless
runs (`src/headless.rs`), subagent workers (`src/agent/worker.rs`), and turn runtime
construction (`src/agent/turn_runtime.rs`). `crates/codegg-cli/src/commands/doctor.rs::cmd_doctor`
calls `bootstrap_search_backend` for its diagnostics report. Search leaves are
registered statically regardless of connection, and dispatch returns
`eggsearch_unavailable` when the context has no service.

The surrounding contracts are sensitive:

- `src/search_backend/context.rs::SearchRuntimeContext` is an immutable config snapshot
  plus an optional shared `Arc<RwLock<McpService>>`; tools use it, not the deprecated
  global slots.
- `src/agent/request_preparation.rs::build_tool_definitions` hides raw eggsearch tools
  unless `[search].expose_raw_mcp_tools = true`, and
  `tool_definition_surface_token` fingerprints the MCP catalog.
- `src/agent/turn_runtime.rs` clones configured servers from the shared service into a
  turn-scoped `McpService`, then reconciles plugin MCP servers into that turn view.
- `src/core/daemon_ops.rs` answers `CoreRequest::McpServersGet` from
  `deps.search_runtime.mcp()` (returning `mcp_unavailable` when absent).
- `architecture/mcp.md` currently documents startup connection; `architecture/exec.md`
  has an invariant that the MCP service is bootstrapped before the loop.

### 4.3 Startup attribution is absent

`crates/codegg-cli/src/main.rs::main` starts a multi-thread Tokio runtime before Clap
parses arguments. `crates/codegg-cli/src/commands/daemon.rs::run_daemon` loads config,
acquires the lock, initializes the migrated catalog, creates the `SessionStore` and
`MemoryStore`, resolves agents and providers, builds the subagent pool and search
runtime, constructs `CoreDaemon`, runs `recover_state` / `recover_jobs` /
`reconcile_git_index_publications`, binds the socket, and prints readiness.
`src/core/daemon_construct.rs::CoreDaemon::with_deps_and_identity` loads config a second
time; `src/core/daemon_bootstrap.rs::initialize_recovery_sequence` pins the canonical
hydrate -> bridge -> recover order in `bootstrap_phases_match_documented_order`.
`src/core/event_log.rs::EventLog` preallocates both a retained `VecDeque` and a
broadcast ring to `daemon.event_log_capacity` (default 4096), measured at ~2.9 MiB
parent RSS versus capacity 64. None of these phases currently emits a phase duration;
the measurements above attribute only whole-process and whole-daemon totals.

### 4.4 Attach polling waits on a fixed interval

`crates/codegg-client/src/connect.rs::connect_or_start_local_daemon` makes an initial
verified connect attempt, spawns `codegg daemon start --endpoint ... --force-take-lock`
with `process_group(0)`, then loops `verified_connect` + `sleep(poll_interval)` until
`startup_timeout`. `ConnectOrStartOptions::default` sets `poll_interval` to 100 ms in
`src/core/instance.rs`; `crates/codegg-cli/src/commands/launch.rs` sets 100 ms
explicitly; the desktop client sets 200 ms; ACP uses the default. Readiness requires a
`SnapshotDaemon` daemon-id match against the HELLO identity. With measured fresh-daemon
ready times of 104–123 ms and warm ready times of 42–60 ms, a fixed 100/200 ms poll can
add tens to ~100 ms after the daemon is actually listening. The competing-launcher
branch also uses the same fixed sleep.

## 5. Target architecture

- **Startup path stays unchanged in ordering and ownership, but pays only for work
  needed before readiness.** Config, lock, catalog, recovery, projection, and socket
  bind remain in their current sequence. Expensive optional transport setup such as
  eggsearch moves behind a cheap preparation object.
- **Search is prepared eagerly and connected lazily through one shared connector.**
  Every runtime carries an immutable `SearchConfig` snapshot plus a handle to the
  daemon-owned lazy search bootstrap. The first trigger performs one cancellation-safe
  connect shared by all waiters; success installs the same shared transport behavior as
  today, failure is cached with its diagnostic report and surfaced on use. Triggers are
  a search/retrieval tool call, MCP server listing, explicit raw-MCP exposure before a
  provider request, and doctor's eager diagnostics path. Default startup and ordinary
  turns with no trigger spawn no sidecar and perform no version probe.
- **Turn-scoped MCP composition survives laziness.** Plugin/configured turn views and
  the lazy eggsearch transport compose without letting a turn snapshot hide a later
  connection or leaking plugin activation into the daemon-wide service. Raw-MCP exposure
  and `McpServersGet` remain truthful.
- **Attach is event-like in latency without adding an event channel.** The client keeps
  the verified handshake and deadline but polls quickly early (short initial interval
  with a low early cap) and backs off to the existing `poll_interval` ceiling; existing
  options, refusals, competing-child handling, and timeout errors remain.
- **Observability is opt-in and content-free.** Debug-level phase events and a manual
  probe make the startup budget attributable; no runtime behavior or gate depends on
  them.

## 6. Dependency graph

```text
CSF001 startup phase attribution + manual probe (infrastructure)
   |  interface/evidence (soft)
   +--> CSF002 lazy eggsearch bootstrap (capability)
   |
   `--> CSF003 adaptive daemon attach polling (capability)
```

- **Hard dependencies:** none between the three implementation plans.
- **Interface dependencies:** CSF002 and CSF003 use CSF001's manual probe and
  content-free phase events for closure evidence when available; each can be implemented
  independently and verified with focused tests before CSF001 lands.
- **Soft/operational:** CSF002 changes the interpretation of the eager-startup lines in
  `architecture/mcp.md` and `architecture/exec.md`; CSF003 changes the polling text in
  `architecture/core.md` and `architecture/client.md`. Both must update their matching
  skills in the same change.

## 7. Milestones

### Milestone 1 — Startup phase attribution and manual probe (CSF001)

Class: infrastructure

Objective: make the cold-start budget attributable and repeatable without adding a
production feature toggle or a gate.

Dependencies: none. Baseline evidence:
`plans/validation/harness-cold-start-and-footprint/local-baseline-2026-12-24.md`.

Deliverable boundary:
`plans/implementation/harness-cold-start-and-footprint/001-startup-phase-attribution-and-manual-probe.md`.

User or operator value: maintainers can see which startup phase costs time and can
reproduce exec/daemon version/enabled/disabled samples locally with isolation.

Exit conditions: opt-in content-free phase events exist in daemon/exec/connect paths;
a manual probe under `dev/startup_probe/` runs against a local fixture with isolated
roots and reports raw values; tests prove no default output change and no secret/path
fields; no gate or CI wiring is added.

Deferred work: acting on phase results; CLI runtime reordering; config/agent/memory
optimizations when phase timing shows material cost.

### Milestone 2 — Lazy eggsearch bootstrap (CSF002)

Class: capability

Objective: remove the eager eggsearch process, version probe, MCP handshake, and
provider-status call from default startup and ordinary non-search execution while
preserving every search, MCP, diagnostic, and security behavior.

Dependencies: none hard; CSF001 soft for before/after evidence. Existing focused
eggsearch tests and local fixture provider are sufficient for acceptance.

Deliverable boundary:
`plans/implementation/harness-cold-start-and-footprint/002-lazy-eggsearch-bootstrap.md`.

User or operator value: default daemon/exec startup does not spawn or retain an unused
sidecar (measured ~18–20 ms and ~20 MiB tree RSS delta), while first search works
transparently and doctor still reports installation health.

Exit conditions: default daemon/exec startup spawns no eggsearch process; first search
or MCP trigger connects exactly once; concurrent triggers share one attempt; failure is
cached and non-fatal; doctor, explicit `[mcp.eggsearch]`, disabled backend, raw MCP
exposure, `McpServersGet`, plugin MCP composition, host-scoped retrieval, and recovery
order are covered by tests; manual enabled-vs-disabled delta is reduced to noise; docs
and matching skills updated.

Deferred work: sidecar process pooling across daemon generations, eggsearch protocol
changes, search-provider additions, or moving non-search MCP servers to lazy connections.

### Milestone 3 — Adaptive daemon attach polling (CSF003)

Class: capability

Objective: let an autostarting frontend attach shortly after the daemon becomes ready
instead of waiting for a fixed 100/200 ms tick, with no correctness change.

Dependencies: none hard; CSF001 soft for before/after evidence.

Deliverable boundary:
`plans/implementation/harness-cold-start-and-footprint/003-adaptive-daemon-attach-polling.md`.

User or operator value: shaves the avoidable post-readiness wait from plain `codegg`,
ACP, and desktop autostart launches (up to about one fixed interval as measured).

Exit conditions: an early short retry schedule bounded by the existing
`poll_interval` cap is used in both the child-running and competing-launcher loops;
verified identity handshake, `startup_timeout`, child-exit, lock-held, autostart-off,
and error variants are unchanged; focused timing tests prove earlier attach and bounded
attempt rate; docs/skills updated.

Deferred work: adding a push readiness notification channel, changing the daemon
protocol, changing `ConnectOrStartOptions` fields, or changing daemon readiness output.

## 8. Cross-cutting requirements

### Storage and migration

No new table, column, pragma, or migration. The fresh-root migration path and its
one-time ~62 ms cost remain untouched. Event-log replay count/capacity semantics remain
untouched; deferred lazy ring allocation is not part of these milestones.

### Protocol and compatibility

No wire frame, DTO, capability, or config key changes. Existing config files, explicit
MCP entries, legacy search resolution, and plugin MCP declarations keep their meaning.
`McpServersGet` and doctor outputs retain their current fields and error classes where
observable.

### Security and authorization

Search tools keep the same host-scoped root, network authorization, output framing, and
permission path. The lazy connector retains the process-local host-scope token and its
redaction in `Debug`; failures do not leak environment values or paths. Attach polling
still verifies daemon identity and never skips lock/refusal logic. Timing events emit
no secrets or content.

### Concurrency, cancellation, and recovery

The lazy search connection is single-flight across concurrent tool calls, runtimes, and
turn views; a cancelled waiter must not abort another caller's in-flight connection or
leave a half-installed service. The daemon recovery sequence and
`bootstrap_phases_match_documented_order` remain exact. Startup timeout and shutdown
cleanup remain bounded; no orphan sidecar is left after failed connect or shutdown.

### Observability and audit

New visibility is debug-level tracing only, using existing sinks and `RUST_LOG`
selection. Fields are content-free; no new audit event or durable metric is added.
Doctor remains the authoritative search installation diagnostic.

### Performance and resource use

Expected direction: default daemon startup no longer pays search sidecar spawn/probe/
handshake (~18–20 ms and ~20 MiB tree RSS in the baseline), attach occurs near daemon
readiness rather than on the next fixed tick, and no default path regresses. Evidence
is manual and recorded under `plans/validation/harness-cold-start-and-footprint/`
using the probe; no gate is created.

### Documentation and operations

Contract docs updated with the affected milestones:
`architecture/mcp.md`, `architecture/exec.md`, `architecture/search_backend.md`,
`architecture/research.md`, `architecture/core.md`, `architecture/client.md`, and the
matching `.opencode/skills/mcp-plugin/SKILL.md` / `.opencode/skills/core/SKILL.md`
entries where they restate the changed lifecycle. Every edited doc gets a dated
`## Source verification` note based on a fresh check. The manual probe has its own
`dev/startup_probe/README.md`.

## 9. Verification strategy

- Focused unit tests for lazy state, report/error behavior, and polling schedule.
- Integration tests in `config_provider` with the existing fake eggsearch MCP fixture
  and mock services: default startup does not spawn; first trigger connects once;
  concurrent callers share; missing/broken sidecar fails non-fatally and is cached;
  raw exposure, explicit MCP, disabled backend, plugin MCP, host-scoped calls, doctor,
  and `McpServersGet` keep their behavior.
- Daemon lifecycle tests: startup ordering, ready output, shutdown cleanup, no orphan
  child, and recovery ordering unchanged (`core_daemon` test family).
- Client surface tests: delayed fake daemon proves attach shortly after readiness;
  startup timeout, child-exit race, competing launcher, and refusal paths still pass.
- Documentation and static guards: `scripts/verify.sh quick`, formatting, and the
  ordinary planning/test/comment guards when affected.
- Manual evidence: run `dev/startup_probe/` on a release build with isolated roots and
  record raw values plus derived deltas in validation notes; never in CI.

## 10. Risks and decision points

1. **Lazy search vs turn-scoped MCP composition.** The current turn runtime clones the
   global service and adds plugin servers. A lazy eggsearch connection could be missing
   from that clone or leak plugin servers globally. The plan requires a shared lazy
   connector that composes with the turn view, keeps raw exposure eager, and lets
   `McpServersGet` await the connection. If this cannot be done without changing MCP
   service ownership or protocol semantics, stop and register an ADR.
2. **First-use latency moved to the tool call.** A slow sidecar now delays the first
   search call instead of ready time. This is covered by the existing connection
   timeout and non-fatal error contract; tests must cover timeout, cancellation, and
   no-respawn after failure. If the timeout cannot bound the first call, stop and revise.
3. **Silent status truthfulness.** Hiding a not-yet-connected sidecar from `/mcps` or
   doctor would be a regression. Status and doctor triggers must connect eagerly, and
   tests must pin the observable output.
4. **Polling load on a stuck/foreign endpoint.** Faster early polling could increase
   connection attempts against a nonresponsive socket. Each `verified_connect` stays
   deadline-bounded and the early schedule has a low cap and finite attempt count; tests
   measure attempts. If verification cannot bound per-attempt time, keep the existing
   cadence until it can.
5. **Measurement drift.** Filesystem cache, host load, and sample count affect local
   numbers. The probe records binary SHA, environment, discarded warm-up, and raw samples;
   no decision is made from a single run or a threshold gate.
6. **Deferred candidates require evidence.** CLI Tokio-runtime startup order, duplicate
   config loading in `CoreDaemon::with_deps_and_identity`, eager memory-store loading,
   built-in agent construction, and event-log preallocation are not planned until
   CSF001 shows they are material relative to the ~42 ms warm daemon and ~20 ms version
   floor. Do not bundle them into CSF002 or CSF003 without that evidence.

## 11. Completion definition

The roadmap is complete when:

- CSF001's opt-in phase attribution and manual probe exist, are documented, and do not
  create a CI gate or production toggle;
- CSF002 and CSF003 are implemented and closed with their contract docs and skills
  updated and their focused tests passing;
- manual isolated evidence shows default startup no longer spawns/retains eggsearch
  until needed and autostart attach no longer waits on a full fixed poll interval;
- no feature, security boundary, recovery ordering, protocol, schema, or config
  behavior regressed;
- any deferred candidate has either a recorded disposition or a successor milestone
  planned from evidence rather than guesswork.

## 12. Milestone status

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| CSF001 startup phase attribution and manual probe | proposed | `plans/implementation/harness-cold-start-and-footprint/001-startup-phase-attribution-and-manual-probe.md` | — | none |
| CSF002 lazy eggsearch bootstrap | proposed | `plans/implementation/harness-cold-start-and-footprint/002-lazy-eggsearch-bootstrap.md` | — | none; soft evidence dependency on CSF001 |
| CSF003 adaptive daemon attach polling | proposed | `plans/implementation/harness-cold-start-and-footprint/003-adaptive-daemon-attach-polling.md` | — | none; soft evidence dependency on CSF001 |

## Source verification

**2026-12-24** — checked the repository at
`6ae3610f090959551d57cb1ffbda7a16b45b553a`: read
`src/search_backend/{bootstrap,context,state}.rs`,
`src/agent/{request_preparation,turn_runtime,worker}.rs`,
`src/core/{daemon_construct,daemon_bootstrap,daemon_ops,event_log}.rs`,
`crates/codegg-cli/src/{main.rs,commands/daemon.rs,commands/exec.rs,commands/launch.rs,commands/doctor.rs}`,
`crates/codegg-client/src/connect.rs`, `src/core/instance.rs`,
`src/exec.rs`, `src/headless.rs`, `architecture/{mcp,exec,core,search_backend,research,client}.md`,
and `dev/harness_lab/{provider_fixture,supervisor}.py`. Ran the isolated local fixture
measurements recorded in
`plans/validation/harness-cold-start-and-footprint/local-baseline-2026-12-24.md` and
consulted the verified Strands blog and Hacker News thread on the same date. No live
provider call or production code change was made for this planning pass.
