# Harness Cold-Start and Footprint Milestone 002 — Lazy eggsearch bootstrap

Status: proposed

Repository baseline: `6ae3610f090959551d57cb1ffbda7a16b45b553a`

Source roadmap:

- `plans/subsystems/harness-cold-start-and-footprint-roadmap.md#7-milestones` (CSF002)

Long-term requirements:

- `plans/000-long-term-specification.md#24-protocol-and-storage-requirements`
- `plans/000-long-term-specification.md#26-reliability-and-recovery`
- `plans/000-long-term-specification.md#29-system-invariants`

Applicable ADRs:

- None. This milestone changes no schema, protocol, config key, authorization rule, or
  persisted state. It changes when an existing optional sidecar is connected. If the
  implementation cannot preserve MCP service ownership or the observable doctor/status
  contract without an ADR, stop and report per §14.

Primary class: capability

Baseline evidence:

- `plans/validation/harness-cold-start-and-footprint/local-baseline-2026-12-24.md`
  (eager search bootstrap measured at ~18–20 ms and ~20 MiB sampled tree RSS on daemon
  startup; `exec` first-request ~29.4 ms disabled vs ~43.5 ms enabled).

## 1. Objective

Remove the eager eggsearch process, `--version` probe, MCP handshake/tool discovery,
and provider-status diagnostic from default startup and from execution that never uses
search or exposes its raw MCP tools, while preserving every search, MCP, diagnostic,
security, and concurrency behavior and connecting the shared sidecar at most once per
process when first needed.

## 2. Why this milestone is ready

No hard dependency. `SearchRuntimeContext` already carries an explicit per-runtime
`SearchConfig` snapshot plus an optional shared `Arc<RwLock<McpService>>`, and all
search/retrieval tools dispatch through that context rather than process-global slots.
The default exposure policy already hides raw eggsearch tools, so ordinary provider
requests do not need the MCP catalog. Existing fake eggsearch fixtures and mock MCP
tests exist in `config_provider`; existing daemon lifecycle tests pin startup order and
`McpServersGet`. CSF001 is a soft evidence dependency only.

## 3. Current implementation evidence

At baseline `6ae3610f090959551d57cb1ffbda7a16b45b553a`:

- `src/search_backend/bootstrap.rs::bootstrap_eggsearch` resolves the effective
  `SearchConfig`, creates an `McpService`, connects an explicit `[mcp.eggsearch]`
  block when present, runs `probe_managed_sidecar` (spawns
  `codegg-eggsearch --version`), resolves the command, calls
  `connect_stdio_host_scoped` (spawns the server and performs discovery), installs the
  service into `state::install_mcp_service`, then calls `eggsearch::call_provider_status`
  with up to a 15 s default timeout and computes required/recommended coverage.
  Connection failure is non-fatal and still installs an empty service.
- `src/search_backend/bootstrap.rs::bootstrap_search_runtime` calls the eager backend
  and returns `SearchRuntimeContext::from_config(...).with_mcp_opt(...)`.
- Eager call sites: `crates/codegg-cli/src/commands/exec.rs`,
  `crates/codegg-cli/src/commands/daemon.rs` (three paths),
  `crates/codegg-cli/src/commands/launch.rs` (two paths),
  `src/exec.rs::ExecMode::run`, `src/headless.rs`, `src/agent/worker.rs`,
  `src/agent/turn_runtime.rs`. `crates/codegg-cli/src/commands/doctor.rs::cmd_doctor`
  calls `bootstrap_search_backend` for its report.
- `src/search_backend/context.rs::SearchRuntimeContext` holds immutable
  `config: SearchConfig` and `mcp: Option<Arc<RwLock<McpService>>>`; `mcp()` clones
  the handle. Search tools hold the context; `src/search_backend/mod.rs` dispatch
  methods return `eggsearch_unavailable` when `mcp()` is absent and otherwise call
  `eggsearch::ensure_tool_available_with_service` and eggsearch adapters.
- `src/tool/mod.rs` registers all native search wrappers statically regardless of
  connection, plus `codesearch`/`research_search` wrappers using the same context.
- `src/agent/request_preparation.rs::build_tool_definitions` hides raw eggsearch tools
  unless `[search].expose_raw_mcp_tools = true` and fingerprints the MCP catalog in
  `tool_definition_surface_token`. `src/agent/turn_runtime.rs` clones configured
  servers from the shared service into a turn-scoped `McpService`, then reconciles
  plugin MCP servers into that turn view. `src/agent/worker.rs` and
  `src/exec.rs` / `src/headless.rs` pass `search_runtime.mcp()` into `AgentLoop`.
- `src/core/daemon_ops.rs` answers `CoreRequest::McpServersGet` from
  `deps.search_runtime.mcp()` and returns `mcp_unavailable` when absent.
- `src/search_backend/state.rs` documents the process-global slot as retained only for
  connection reuse and legacy compatibility. `src/search_backend/context.rs::Debug`
  already redacts `[search.eggsearch.env]` values.
- `architecture/mcp.md` Connection Lifecycle item 1 says startup creates and connects
  the service; `architecture/exec.md` has an invariant that the MCP service is
  bootstrapped before the agent loop. Both must describe preparation versus connection
  after this milestone.

**Why existing verification missed it.** Existing tests cover dispatch after a service
is connected, raw-tool filtering, and daemon behavior, but none asserts that default
startup or a non-search turn spawns no eggsearch child. The baseline is the first
measurement of the eager delta.

## 4. Invariants that must not regress

- **No eager sidecar on the default path.** Daemon startup, plain TUI launch (socket and
  non-socket), `exec`, headless runs, subagent construction, and turn construction with
  default config must not spawn `codegg-eggsearch`, run its `--version` probe, perform
  MCP discovery, or call `provider_status`.
- **One connection per process.** All runtimes and turn views share one lazy connector
  state. Concurrent first triggers coalesce into a single connect attempt; success
  yields one shared transport (matching today's shared-client behavior across cloned
  services). A failed connect is cached and reported, not retried on every call, and
  remains non-fatal.
- **Every trigger still works.** A search/retrieval tool call, `mcp_resource_*` use,
  `McpServersGet` / MCP status listing, doctor search diagnostics, and raw-MCP exposure
  (`[search].expose_raw_mcp_tools = true` or a configured raw eggsearch tool required
  before a provider request) must produce the same connected behavior as today.
- **Doctor is unchanged and eager.** `codegg doctor search` / `doctor` still connects,
  probes the managed sidecar, calls `provider_status`, reports coverage/version/
  installation hints, and never fails startup.
- **Disabled and explicit config semantics are unchanged.**
  `search.backend = "disabled"` connects nothing and returns the same disabled error;
  an explicit `[mcp.eggsearch]` block stays authoritative; `[search.eggsearch]
  enabled = false` and a disabled `[mcp.eggsearch]` retain their notes/status;
  `search.eggsearch.command` override and managed-sibling resolution precedence are
  unchanged.
- **No protocol/schema/config change.** `McpServersGet` keeps its response shape and
  `mcp_unavailable` error code; no new config key or wire field is introduced.
- **Turn/plugin MCP composition is preserved.** Plugin MCP servers reconcile into the
  turn view as today; lazy eggsearch connection never overwrites or duplicates a plugin
  server, and plugin activation never leaks into the daemon-global configured service.
  A name collision follows the configured-wins rule with the same collision diagnostic.
- **Security and host scope are preserved.** The host-scope token is generated once,
  attached to the managed child environment, used for host-scoped retrieval calls, and
  never logged; existing permission and network-authorization checks are untouched.
- **Recovery/startup order is preserved.** `bootstrap_phases_match_documented_order`
  and all startup phase ordering remain exact; lazy preparation occurs where eager
  startup used to resolve config, but no connection happens there.

## 5. Scope

### In scope

- A lazy, single-flight search bootstrap type owned by `src/search_backend` and carried
  through `SearchRuntimeContext`; cheap config preparation at existing bootstrap call
  sites; async ensure on the triggers above.
- `src/search_backend/{bootstrap,context,mod,eggsearch,state}.rs` and the minimal call
  sites in `src/agent/{turn_runtime,worker,request_preparation}.rs`,
  `src/core/daemon_ops.rs`, `src/exec.rs`, `src/headless.rs`,
  `crates/codegg-cli/src/commands/{exec,daemon,launch,doctor}.rs`.
- Tests using the existing fake eggsearch MCP fixture and mock services, plus a
  process-spawn observation test (no eggsearch child before trigger; one after).
- Documentation and matching skills updated with the changed connection lifecycle.

### Explicitly out of scope

- Changing eggsearch behavior, MCP protocol, HTTP/stdio client behavior, search output
  framing, provider inventory logic, or the doctor report's content.
- Making arbitrary user/plugin MCP servers lazy or changing plugin MCP reconciliation
  ownership; only the managed eggsearch bootstrap and its explicit `[mcp.eggsearch]`
  path change.
- Any new config key, environment flag, status field, protocol DTO, or persisted state.
- Reordering daemon startup phases, changing SQLite migration, event log, scheduler, or
  recovery.
- Optimizing first-search latency, pooling sidecars across process generations, or
  prewarming in the background.
- A benchmark or CI assertion; measurement is manual evidence via CSF001's probe.

## 6. Required production changes

### Core/domain

- Introduce a lazy search bootstrap handle (name chosen by the implementer) that owns:
  the effective `SearchConfig`, a single-flight connection state, a cached
  `BootstrapReport`/connection result, and the shared configured `McpService` handle.
  It must be cloneable/cheap to share and safe to call from multiple runtimes.
- Split existing behavior into:
  - **prepare**: compute effective `SearchConfig`, record config-derived report fields,
    install the config snapshot, and decide whether a connection is potentially needed
    (backend `eggsearch` and not `enabled = false`) without spawning/probing/connecting;
  - **ensure** (async, single-flight): perform today's `bootstrap_eggsearch` work once
    (explicit MCP connect, managed probe, resolution, host-scoped stdio connect,
    compat-slot install on success, provider status/coverage), cache the result
    (success or failure), and return the shared configured service or a typed
    unavailable outcome. Concurrent callers wait for the single in-flight attempt;
    dropping one waiter does not cancel the attempt for others.
  - **eager diagnostics**: keep `bootstrap_search_backend` / doctor's path connecting
    immediately and returning the full report as today.
- `SearchRuntimeContext` carries the lazy handle in addition to its config snapshot and
  optional attached service. Its async ensure method resolves the handle once and
  returns the service usable by search adapters. Keep `mcp()` as the already-attached
  accessor for synchronous callers; do not make a sync getter block or spawn.
- Every `src/search_backend/mod.rs` dispatch/structured method and
  `src/tool/mcp_resource.rs` call the context's ensure path before checking
  availability, so first use connects and failures surface with the existing typed
  unavailable/installation error messages.

### Storage and migrations

None.

### Protocol and DTOs

No change. `CoreResponse::McpServers`, its DTO fields, and the `mcp_unavailable`
error remain identical. `McpServersGet` becomes an ensure trigger before building the
response, so a not-yet-connected eggsearch is reported as the same connected server it
would be after eager startup (and a failed connect as its error/status according to the
existing service representation) rather than spuriously returning `mcp_unavailable`.

### Runtime and concurrency

- Turn construction: create the turn-scoped MCP view without connecting eggsearch.
  Preserve existing plugin reconciliation. When the lazy connection completes on a
  trigger, merge the configured eggsearch server (shared client handle) into the
  relevant view without overwriting plugin servers; enforce the existing configured-wins
  collision rule and emit the same collision diagnostic if a plugin claimed the name.
- Provider request preparation: the default hidden-raw path must not connect. If
  `[search].expose_raw_mcp_tools = true` (or another config makes the eggsearch server's
  raw tools visible), ensure the connection before building tool definitions and
  include the resulting catalog/token so the request advertises the same raw tools as
  eager behavior. A connection failure keeps the existing non-fatal behavior (no raw
  tools, wrappers report unavailable on use).
- When no turn-scoped view is in use (exec/headless/worker/daemon-level calls),
  `search_runtime.mcp()` after ensure returns the shared configured service.
- Keep `state::install_mcp_service` compatibility semantics: on successful lazy connect,
  install the shared handle for legacy callers exactly once. Never install an empty
  placeholder before connect.
- Instrumentation: emit a debug event for prepare/ensure outcome using CSF001's
  content-free timing helper if present (phase name, connected/failed, duration); do
  not log paths/env/secrets.

### Frontend or operator surface

No TUI change beyond truthful `/mcps`/status answers through `McpServersGet`. No new
command or flag. Existing installation hints and error text stay actionable.

### Security and authorization

Retain all existing host-scoped token generation, redaction, permission checks, output
framing, and explicit-MCP authority. A lazy failure must not bypass permissions or
silently downgrade to a different executable; resolution precedence is unchanged.
Ensure the probe never logs the environment map or secret values.

### Documentation and static guards

- Update `architecture/mcp.md` Connection Lifecycle to say startup **prepares** the
  search runtime and connects on first need, with doctor/status/raw exposure as eager
  triggers; update `architecture/search_backend.md` module description and
  `architecture/exec.md`'s bootstrapped invariant; update `architecture/research.md`
  where it says `launch_tui` bootstraps search runtime for `/research`.
- Update `.opencode/skills/mcp-plugin/SKILL.md` (and any `core` skill text that
  restates the startup connection) together with the contracts. Add one dated
  `## Source verification` note per edited doc/skill based on the implemented source.
- Do not add skills or generated assets. Follow comment-budget rules; use sanctioned
  banking only if required.

## 7. Ordered work packages

### Work package A — Lazy bootstrap core and context

Intent: make preparation cheap and ensure single-flight before changing call sites.

Required changes:

- Implement the lazy handle and split prepare/ensure/eager diagnostics in
  `src/search_backend/bootstrap.rs`.
- Thread the handle through `SearchRuntimeContext` and add the async ensure method;
  update all dispatch methods in `src/search_backend/mod.rs` and
  `src/tool/mcp_resource.rs`.
- Keep `bootstrap_search_backend` eager for doctor and legacy diagnostics.

Acceptance evidence:

- Unit tests prove prepare spawns nothing and reports config fields; ensure connects
  once; concurrent ensure calls share one attempt; failure is cached and non-fatal;
  disabled backend and `enabled = false` connect nothing; `Debug` still redacts env
  values.

### Work package B — Call sites and turn/plugin composition

Intent: remove eager connect from startup and turn construction while making triggers
explicit and truthful.

Required changes:

- Change exec/daemon/launch/worker/turn_runtime/headless call sites to prepare instead
  of connect.
- Adjust turn runtime MCP view construction and merge/collision behavior; keep plugin
  reconciliation intact.
- Update `McpServersGet` and request-preparation raw exposure to ensure before building
  output/definitions.
- Ensure no code path still calls the eager backend except doctor/diagnostics.

Acceptance evidence:

- A default daemon/exec start observes no eggsearch process; a first search tool call
  observes exactly one child and a successful dispatch; `McpServersGet` and raw
  exposure with `expose_raw_mcp_tools = true` observe the connected catalog; default
  turns with raw exposure off do not connect.

### Work package C — Tests, docs and manual evidence

Intent: pin the behavior and record the measured effect.

Required changes:

- Add the tests in §10 using the existing fake eggsearch fixtures; extend the daemon
  lifecycle test to assert no child before trigger and clean shutdown after.
- Update contract docs and matching skills as listed in §6.
- Run the CSF001 manual probe (or an equivalent manual run) enabled vs disabled on a
  release build and record the new delta in a dated validation note under
  `plans/validation/harness-cold-start-and-footprint/`; do not add a gate.

Acceptance evidence:

- Focused test suites pass; manual note records raw values and binary SHA with the
  measured eager delta removed or materially reduced.

## 8. Failure, cancellation, restart, and contention semantics

- **Missing sidecar or failed handshake:** ensure returns the cached failure report;
  search calls return the same typed unavailable/installation hint behavior as today;
  startup and non-search turns continue. No automatic repeated spawn per call.
- **Concurrent first use:** one attempt runs; other callers await its result. If the
  initiating caller is cancelled, the attempt continues for remaining waiters or is
  cleaned up and retried once under a documented single-flight rule; never leave an
  orphan child or half-installed service.
- **Process shutdown:** a connected sidecar is shut down by the existing service
  shutdown path; a not-yet-connected lazy handle owns no process. No orphan child after
  daemon shutdown.
- **Restart:** each process starts unconnected and connects on first trigger; no
  persisted "connected" state is assumed. Recovery order is unchanged.
- **Explicit MCP/plugin collision:** configured server remains authoritative; plugin
  collision diagnostic is not lost when the plugin is reconciled before lazy connect.

## 9. Compatibility and migration

No data migration or config change. Existing configs produce the same results on first
use and in doctor. Behavior changes only in timing of sidecar spawn and in status calls,
which now trigger the same connection that eager startup used to make. Legacy
`state` slots still receive the shared service on successful connect for global
compat callers; production execution continues to use the explicit context. Removal of
the legacy slot path is out of scope and requires its own plan.

## 10. Required tests

### Focused unit tests

- Lazy handle: prepare makes zero connection/process attempts; ensure runs the connector
  exactly once; a second call reuses the cached service; a failed ensure caches the
  error and does not retry; disabled backend/enabled=false skip the connector.
- Concurrent ensure with `tokio::sync::Barrier` (multi-thread or current-thread with
  join): N callers cause exactly one connect, all receive the same service; cancellation
  of one waiter does not cancel the shared attempt.
- Context: `with_lazy` preserves config snapshot, `mcp()` is `None` before ensure and
  `Some` after; `Debug` redacts env values; disabled context still errors as disabled.
- Dispatch: every native search wrapper (websearch, webfetch, repo_*, codesearch,
  security_search, research_search, batch_fetch, evidence_bundle) and
  `mcp_resource_search/read` trigger ensure and produce the same result/error as with an
  eagerly attached service.

### Integration tests

- `config_provider` fake eggsearch: default prepared runtime has no child/spawn before
  second call; first web_search triggers one connect and dispatch; raw exposure true
  makes request preparation ensure and expose raw tools; raw exposure false does not
  connect; explicit `[mcp.eggsearch]` connect path is honored and authoritative; missing
  sidecar yields installation hint on first use and doctor reports it; disabled backend
  does not connect.
- Turn/plugin composition: a plugin MCP server is reconciled into the turn view, remains
  visible after lazy eggsearch connect, and a plugin name collision with eggsearch keeps
  configured-wins semantics with diagnostic.
- `McpServersGet` against a daemon with prepared search returns the connected server
  list after triggering ensure; a disabled backend keeps its existing response; failure
  does not crash the request.
- Doctor: `codegg doctor search` still connects/probes and reports version/coverage/
  provider status and installation hints; missing sidecar doctor output remains
  actionable.

### Restart and recovery tests

- Daemon lifecycle test starts with search enabled, verifies no `codegg-eggsearch`
  process exists before use, no child/sidecar after restart without use, and shutdown
  leaves no child after a triggered connection.
- Existing `bootstrap_phases_match_documented_order` and startup/recovery tests pass
  unchanged.

### Contention and cancellation tests

- Concurrent first search calls on separate runtimes/turn views share one connection
  attempt and each dispatch succeeds.
- Cancel a first-call future while the connector is waiting/slow; a later call either
  gets the in-flight result or triggers one clean retry, with at most one live child.

### Security and negative tests

- Ensure failure/error strings and debug events contain no synthetic env secret or
  [search.eggsearch.env] value; `Debug` output lists keys only.
- `expose_raw_mcp_tools = true` still hides nothing beyond existing policy and preserves
  raw-tool filtering for other exposed combinations; permission/host-scope checks are
  unchanged.
- Explicit disabled `[mcp.eggsearch]` and `search.eggsearch enabled=false` do not spawn.

### Migration and compatibility tests

- No schema change. Verify legacy config resolution precedence (explicit mcp >
  explicit command > managed sibling > legacy PATH) still selects the same command
  strings (no need to spawn legacy PATH) through the report/selection assertions.

## 11. Required verification commands

```bash
# focused tests first
cargo test --test config_provider -- fake_eggsearch_mcp
cargo test --test config_provider -- search_backend_eggsearch
cargo test --test core_daemon -- bootstrap_phases_match_documented_order
cargo test -p codegg --lib search_backend
cargo test -p codegg-cli --test cli_protocols

# static guards and formatting
cargo fmt --all -- --check
scripts/verify.sh quick
```

After a release build, run the manual CSF001 probe for enabled vs disabled daemon and
exec cases and record the result; do not add or claim a benchmark gate. Record every
actual invocation and result in the closure record.

## 12. Documentation updates

- `architecture/mcp.md` — prepared-at-startup / connected-on-first-need lifecycle and
  trigger list; doctor/status eager diagnostics.
- `architecture/search_backend.md` — bootstrap module owner and lazy handle.
- `architecture/exec.md` — replace the "MCP service is bootstrapped" wording with
  prepared runtime and first-use connect invariant.
- `architecture/research.md` — non-socket launch prepares the runtime; research use
  triggers connect.
- `.opencode/skills/mcp-plugin/SKILL.md` (and any matching `core` skill sentence) —
  updated together with the contracts and dated source verification.
- Dated validation note under `plans/validation/harness-cold-start-and-footprint/`.

## 13. Acceptance criteria

1. Default daemon startup, plain TUI launch, `exec`, headless, subagent, and turn
   construction spawn no `codegg-eggsearch` child, run no `--version` probe, and perform
   no MCP handshake/provider-status call when search is enabled by default.
2. On the first search/retrieval tool call, `mcp_resource_*` use, `McpServersGet`, or
   raw-MCP exposure request, the shared sidecar connects exactly once and behaves the
   same as the previously eager connection; concurrent first triggers coalesce and
   errors are cached and non-fatal.
3. `search.backend = "disabled"`, `enabled = false`, and disabled explicit
   `[mcp.eggsearch]` still connect nothing and keep existing errors/notes; explicit
   `[mcp.eggsearch]`, explicit `[search.eggsearch].command`, managed sibling, and
   legacy PATH precedence are unchanged.
4. `codegg doctor search` and `McpServersGet` remain truthful, actionable, and shaped
   exactly as before; raw exposure true still advertises raw eggsearch tools and false
   does not.
5. Plugin MCP reconciliation, turn-scoped isolation, configured-wins collisions,
   host-scoped retrieval, permissions, output framing, and daemon startup/recovery
   ordering are preserved.
6. Manual isolated evidence shows the default startup/exec path pays no sidecar time or
   memory until a trigger; docs and skills carry dated source verification.

## 14. Stop conditions

Stop and report rather than improvise when:

- preserving turn-scoped plugin composition or configured/plugin isolation requires
  changing `McpService` ownership, a protocol DTO, or a persisted schema (register an ADR
  first);
- a trigger cannot be made truthful (for example `McpServersGet` or raw exposure would
  have to lie or silently omit the server);
- first-use connection cannot be bounded by the existing timeout or would leave an
  orphan child on cancellation;
- doctor's diagnostics, explicit MCP authority, or installation hints cannot be kept;
- implementation would need a new config key, public API break, or another subsystem's
  contract change.

## 15. Closure evidence required

The closure record at
`plans/closure/harness-cold-start-and-footprint/002-status.md` must contain:

- a requirement-to-evidence matrix for §13;
- exact files changed and confirmation of no schema/protocol/config/authority change;
- §11 commands and actual results (distinguishing not-run/failed);
- evidence for no-spawn before trigger, single connection under concurrency, cached
  failure, disabled/explicit/missing-sidecar behavior, doctor output, `McpServersGet`,
  raw exposure, plugin/turn composition, and no orphan child;
- the updated docs/skills with dated source verification;
- manual enabled-vs-disabled probe values and derived delta;
- roadmap/registry disposition and dated `## Source verification` note.

## 16. Handoff notes

- Re-read the current `search_backend`, `agent/turn_runtime`, `agent/request_preparation`,
  and daemon operation code before editing; unrelated changes may exist.
- Do not keep an eager connect "just in case" in socket-mode TUI launch; socket mode
  already only uses the context config for research authorization and the daemon owns
  the transport.
- The process-global `state` slot is compatibility only; do not add new production
  readers, and install it only on successful connect.
- Preserve the existing failure text/installation hint semantics; changes to a hint
  should be justified and tested.
- Keep the connection state single-flight per process, not per turn or per runtime.
- Use the existing fake eggsearch MCP fixture and `dev/harness_lab` fixture style; no
  live provider or credential use.

## Source verification

**2026-12-24** — checked the repository at
`6ae3610f090959551d57cb1ffbda7a16b45b553a`: read
`src/search_backend/{bootstrap,context,state,mod,eggsearch}.rs`,
`src/agent/{request_preparation,turn_runtime,worker}.rs`, `src/core/daemon_ops.rs`,
`src/tool/mcp_resource.rs`, `src/exec.rs`, `src/headless.rs`,
`crates/codegg-cli/src/commands/{daemon.rs,exec.rs,launch.rs,doctor.rs}`,
`architecture/{mcp,exec,search_backend,research}.md`, and the local baseline evidence
`plans/validation/harness-cold-start-and-footprint/local-baseline-2026-12-24.md`. A
release build was run to obtain the baseline measurement binary; no test, formatting,
production-code, live-provider, or credential command was run for this proposed plan.
