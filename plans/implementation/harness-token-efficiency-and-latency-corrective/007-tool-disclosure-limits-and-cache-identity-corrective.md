# Harness Token Efficiency and Latency Corrective Milestone 007 — Progressive-disclosure limits, cache identity and coverage corrective

Status: ready for handoff

Corrective of:

- `plans/implementation/harness-token-efficiency-and-latency-corrective/004-provider-independent-progressive-tool-disclosure.md`
- `plans/closure/harness-token-efficiency-and-latency-corrective/004-status.md`

Repository baseline: `923d39792a225466b3bba12f9009cfff4363a374`

Source roadmap:

- `plans/subsystems/harness-token-efficiency-and-latency-corrective-addendum.md#7-milestones` (EFF004)
- `plans/subsystems/harness-token-efficiency-and-latency-corrective-addendum.md#12-milestone-status` (EFF007)
- `plans/subsystems/coding-agent-tool-surface-corrective-roadmap.md` (closed predecessor; not reopened)

Long-term requirements:

- `plans/000-long-term-specification.md#46-progressive-disclosure`
- `plans/000-long-term-specification.md#47-correctness-before-transparent-magic`
- `plans/000-long-term-specification.md#29-system-invariants`
- `plans/003-planning-process.md`

Applicable ADRs:

- `plans/adrs/ADR-0009-local-tool-advisor-boundaries.md` remains controlling for the
  learned tool-selection advisor; this milestone uses deterministic lookup only and does
  not change advisor ranking or proactive promotion.
- None for the corrective itself. No new config key, protocol variant, durable state or
  authority change is needed. If a fix requires durable activation, a
transport/protocol/config-authority change, or a new ranking policy, stop and register an
ADR/design decision in the owning line.

Primary class: capability

## 1. Objective

Correct the offline EFF004 defects found by the 2026-12-24 review so progressive tool
disclosure fails closed when the authorized immediate surface or provider limit cannot be
satisfied, enforces provider limits after plugin-hook transformation, refreshes definitions
whenever a mutable input such as contextual revision changes, handles activation capacity
deterministically, and carries the original plan's required test matrix. `ResolvedToolSurface`
remains sole authority; `ToolBroker`, permissions, MCP exposure, plan mode, ceilings and
native wire behavior remain unchanged. Live paired qualification stays blocked.

## 2. Why this corrective is ready

The EFF004 working-tree implementation exists on baseline
`923d39792a225466b3bba12f9009cfff4363a374`: `ToolSearchSession`/`ToolSearchTool` activation,
`ResolvedToolSurface`-based provider serialization, discovery metadata projection,
request-preparation refresh and focused tests pass. The defects are reproducible offline
with local tests and a loopback MCP fixture; no provider credential, wire capture, fresh
authorization or budget is required, and no ADR is needed. Offline implementation does not
hard-depend on EFF002's closed live baseline or on EFF006 landing; both correctives touch
`src/agent/loop.rs` (EFF006 control injection, EFF007 tool-definition error propagation),
so if both are implemented together the merge must keep both behaviors. The live paired
qualification remains gated on EFF002 closure and fresh authorization/budget.

## 3. Current implementation evidence and review findings

The 2026-12-24 read-only review checked `build_tool_definitions`,
`tool_definition_surface_token`, `refresh_tool_definitions_for_request`,
`ToolSearchSession::set_activation_capacity`/`activate_exact` and the EFF004 tests, and
found:

| Finding | Evidence | Impact |
|---|---|---|
| Provider-limit or invalid-surface overflow silently sends an empty tool array | `src/agent/request_preparation.rs::build_tool_definitions` logs `tracing::error!` and returns `Vec::new()` when the required immediate set plus advisor slot exceeds `ProviderCapabilities::max_tools_per_request`, when `ResolvedToolSurface::resolve_with_categories` fails, or when the final result exceeds the limit. Its callers (`rebuild_tool_definitions`, `refresh_tool_definitions_for_request`, `loop.rs::run_inner`) set `request.tools = Some(filtered)` and continue. | A request can be dispatched with `tools: []` (OpenAI's cap 128 plus a large MCP Full surface is reachable), dropping all tool authority/advertisement silently and contradicting both the original plan's "reflect the admission limitation ... rather than dropping authority silently" and the architecture doc's "over-limit final array is refused rather than sent." |
| Plugin-hook output bypasses the provider limit and authority | The `dispatch_tool_definition` hook return path replaces definitions and returns before any limit re-check, both on the fresh path and the cache-hit hook path; `append_advisor_definition` can also add a definition after that path. The cache-hit hook path passes only cached immediate definitions (`cached_defs`) to the hook and returns without re-adding cached deferred definitions, unlike the fresh path; both paths silently `filter_map` invalid entries and accept arbitrary hook-supplied names. | A plugin hook can produce an over-limit, authority-expanding or incomplete provider tool array even when the pre-hook surface fit. |
| Refresh token omits mutable inputs; cache key and token drift | `tool_definition_surface_token` covers model, agent, plan mode, LSP flag, MCP `catalog_fingerprint`, permission version, `ToolSearchSession::cache_identity()`, deferral config and raw-MCP exposure, but not `contextual_revision` (which the `tool_def_cache` tuple includes from `contextual_immediate_tools`), tool-advisor mode/availability/tuning, causal frontier mode, provider capability inputs, execution-policy/profile filter inputs (`initial_tool_mode`, `disabled_tools`), agent deny-list permissions, search-backend flags, `ToolRegistry` revision or `has_functional_spawner`. `tool_def_cache` also uses a separate `mcp_tool_revision`-based surface identity tuple. | Mid-turn goal/work-plan/contextual-policy changes, advisor-mode changes, filter changes or native registry changes do not trigger `refresh_tool_definitions_for_request`, so the cached definition list can stay stale and violate "next request reflects current authority/context." |
| Capacity shrink truncates silently; late native registration can stay undiscoverable | `src/tool/tool_search.rs::set_activation_capacity` truncates `active` and takes an arbitrary prefix of `pending` without reporting dropped counts/status, and updates revision only when the final sets differ. `src/tool/mod.rs::ToolRegistry` has no revision (`tools: HashMap`; no bump in `register_boxed`, `filter_out`, `retain_only`, `register_deferred_names`), so a native registry change with unchanged active/pending does not change `ToolSearchSession::cache_identity()`, and the cache-hit path returns before refreshing `replace_surface`/discovery metadata. A late-registered native tool has no test showing discoverability on the next request. | Dropped activations are invisible and can mislead lookup results; stale metadata can hide newly registered native tools or retain removed ones until an unrelated rebuild. |
| Required §10 test matrix remains incomplete | Missing MCP disconnect/reconnect pruning, cancelled/denied lookup with no residue, hostile metadata/credential leakage, native request snapshots, `defer_loading=false` baseline fixture, provider-limit overflow/refusal, plugin-hook overflow/validation (fresh and cache-hit), shared cache-identity invalidation for contextual revision/advisor mode/other inputs, registry-revision freshness and several session/lifecycle cases. | Closure's "offline discovery/activation implementation and tests are complete" overstates evidence; the silent empty-array and stale-token defects survived. |
| Verification target and documentation claims are wrong | Original plan §11 names `cargo test -p codegg --test tool_surface_minimization`, which has no Cargo test target; the module is `tests/agent_loop/tool_surface_minimization` (equivalent `--test agent_loop -- tool_surface_minimization` ran 13 passing tests). `architecture/agent-tool-surface.md` contains the duplicated phrase "the provider's provider's tools array" around the deferred-omission paragraph and claims an over-limit final array is refused when the code returns an empty array after logging. | The planned command fails before running tests; documentation claims behavior the code does not provide. |
| Pre-existing baseline failures | `cargo test -p codegg --test tool_catalog` fails a stale generated-catalog comparison (`glob` vs rendered `git_query`), and `scripts/verify.sh scoped` aborts on two pre-existing `agent::registry` built-in-count tests. | Not introduced by EFF004; they must be recorded honestly and not "fixed" by hand-editing generated assets. |

## 4. Invariants that must not regress

- **`ResolvedToolSurface` is sole authority.** Discovery is a query-time view and activation
  only changes which already-authorized definitions are advertised; registration,
  advertisement, discovery and invocation remain distinct.
- **No authority through discovery or hooks.** Hidden, denied, disabled, plan-mode-excluded,
  parent-ceiling-excluded, backend-unavailable and MCP-server-hidden/blocked tools never
  enter discovery, activation or requests and remain indistinguishable from unknown. Plugin
  hook output is untrusted: if a hook returns `tools`, it must be a JSON array of objects
  each with a non-empty string `name`, string `description` and JSON-object `parameters`,
  with no duplicate names; an empty array is refused as `HookOutputEmpty`; every name must
  belong to the pre-hook authorized definition set (including the advisor slot when
  available) or be refused as `HookUnauthorizedName`; invalid shapes are refused as
  `HookOutputInvalid`; no silent `filter_map` drops; and the post-hook/advisor count is
  re-checked against `max_tools_per_request`. Hooks cannot cause an over-limit, empty or
  unauthorized advertisement path.
- **Exact lookup is the only activation trigger.** Only a successful exact
  `name` + `detail=schema` lookup of a currently allowed deferred tool activates it; broad,
  summary, browse, task-group, paginated, empty and advisor paths never do.
- **Session-local in-memory activation.** Activation starts with the next request, persists
  while allowed, is re-resolved against current authority every request, drops on
  revocation and requires a fresh lookup after re-allow; restart starts empty; no durable,
  cross-session or daemon-global state.
- **Provider limits are hard, not advisory.** Never exceed a declared
  `ProviderCapabilities::max_tools_per_request`; if the authorized required surface or
  activation cannot fit, do not send an over-limit request and do not silently send an
  empty/degraded tool array. Surface a typed content-free `ToolSurfaceRefusal` and skip
  provider dispatch for that request (zero provider calls). "Preserve required immediate
  tools" means abort/refuse, not send a reduced subset or `[]`. Providers with no declared
  limit are unchanged.
- **Native behavior and rollback preserved.** Providers declaring
  `supports_defer_loading` keep existing native deferral flags/behavior; non-native
  providers never receive `defer_loading`; `tool_deferral.defer_loading = false` restores
  all-authorized-immediate behavior; `always_loaded`, required and role-immediate tools,
  advisor promotion and `max_initial_tools` retain their semantics.
- **Native registry freshness.** A native registry mutation bumps a monotonic
  `ToolRegistry::revision()`; that revision is part of the shared identity, so the next
  request refreshes discovery metadata and available names. A cache hit must never serve
  stale metadata after a revision change; a removed tool is pruned and a late-registered
  tool becomes discoverable without an unrelated rebuild.
- **Deterministic ordering and aliases.** Existing immediate/active order is preserved;
  new activations are appended in sorted canonical-name order; no duplicates; wire names
  come from `ResolvedToolSurface.canonical_to_wire`; collisions fail closed.
- **Untrusted bounded metadata.** MCP descriptions/schemas are data; no server
  command/args/environment/transport/credentials or hidden-server existence leaks through
  search, diagnostics or errors.
- **No durable/protocol/config expansion.** No new config keys, storage tables, protocol
  variants, persisted activation or learned-advisor changes; `ToolBroker`, permissions,
  MCP exposure and plan mode are untouched. The internal `ToolSurfaceRefusal` maps to the
  existing `AppError::Agent(AgentError::Invalid(code))`; no new protocol error variant or
  frontend DTO is added.
- **No live claim.** EFF004 remains blocked until EFF002's baseline and fresh authorization
  plus live paired measurement exist; deterministic fixtures are never live evidence.

## 5. Scope

### In scope

- `src/agent/request_preparation.rs::build_tool_definitions`,
  `rebuild_tool_definitions`, `refresh_tool_definitions_for_request`,
  `tool_definition_surface_token`/new shared `tool_surface_identity`, hook/advisor
  finalizer, `ToolSurfaceRefusal` and `ToolDefinitionCacheEntry` for typed limit refusal,
  hook validation/limit enforcement, shared cache/refresh identity and error propagation.
- `src/agent/loop.rs::run_inner` (and only the request-building call path) to propagate
  `Result<..., ToolSurfaceRefusal>` and map it to the existing
  `AppError::Agent(AgentError::Invalid(code))` so no provider request is dispatched with
  an empty/over-limit tool list; no protocol change.
- `src/tool/tool_search.rs` for deterministic capacity handling and dropped-entry
  diagnostics, and `src/tool/mod.rs` (plus `src/tool/catalog.rs` only if needed) for the
  monotonic `ToolRegistry::revision()` and mutations that bump it.
- All existing `build_tool_definitions`/`rebuild_tool_definitions`/
  `refresh_tool_definitions_for_request`/`test_build_tool_definitions` callers and tests
  updated for the `Result` signatures (`src/agent/request_preparation.rs`,
  `src/agent/tool_batch.rs`, `tests/agent_loop/causal_active_m005.inc`,
  `tests/causal_observe_replay/causal_observe_replay.inc`,
  `tests/config_provider/search_backend_eggsearch.inc`).
- Focused/integration tests, a loopback/in-process MCP fixture as already used by the
  repository, and docs/skills/closure/roadmap/registry updates.

### Explicitly out of scope

- Changing `ResolvedToolSurface` authority, ToolBroker, permission enforcement, MCP
  exposure policy semantics, plan mode, parent ceilings, sandbox or backend availability.
- New config keys, protocol/DTO changes, storage/migration or durable/cross-session
  activation; learned advisor ranking/promotion.
- Changing native tool declarations, hand-editing generated
  `architecture/tool-catalog.md`, or fixing the pre-existing stale `tests/tool_catalog`
  comparison (record it honestly; it belongs to its own plan).
- MCP transport/auth or server-configuration changes; external MCP servers in tests.
- EFF003 prompt-cache layout changes, prompt compression, latency acceptance or live
  provider qualification.

## 6. Required production changes

### Core/domain

- **Typed refusal type and signature.** In `src/agent/request_preparation.rs` define an
  internal content-free `ToolSurfaceRefusal` enum (codes and counts only, never tool names,
  schemas or raw errors): for example `InvalidSurface`, `RequiredSurfaceOverLimit {
  required, limit }`, `FinalSurfaceOverLimit { count, limit }`, `HookSurfaceOverLimit {
  count, limit }`, `HookOutputInvalid`, `HookOutputEmpty` and `HookUnauthorizedName`, with
  `fn code(&self) -> &'static str` returning stable codes such as `tool_surface_invalid`,
  `tool_surface_required_over_limit`, `tool_surface_final_over_limit`,
  `tool_surface_hook_over_limit`, `hook_tool_output_invalid`, `hook_tool_output_empty` and
  `hook_tool_unauthorized_name`. Change `build_tool_definitions(&mut self) ->
  Result<Vec<ToolDefinition>, ToolSurfaceRefusal>`, `rebuild_tool_definitions(...) ->
  Result<(), ToolSurfaceRefusal>` and `refresh_tool_definitions_for_request(...) ->
  Result<(), ToolSurfaceRefusal>`. Replace all `return Vec::new()` failure paths with
  typed refusals: surface-resolution failure logs a content-free error and returns
  `InvalidSurface`; required immediate plus advisor slot over `max_tools_per_request`
  returns `RequiredSurfaceOverLimit`; final selected result over the limit returns
  `FinalSurfaceOverLimit`; hook/advisor over-limit returns `HookSurfaceOverLimit`.
- **Commit-on-success and loop propagation.** Only commit `request.tools`,
  `base_request_tools`, `tool_def_cache`, `tool_definition_refresh_token`,
  `deferred_tool_definitions` and refreshed discovery metadata/available names on `Ok`;
  on `Err`, leave request/base/cache unchanged and clear the refresh token so the next
  request retries. In `src/agent/loop.rs::run_inner`, propagate both `rebuild_tool_definitions`
  and `refresh_tool_definitions_for_request` refusals (for example with `?` and a mapping to
  `AppError::Agent(AgentError::Invalid(refusal.code().to_string()))`) so `run()`'s existing
  `publish_agent_finished_error` reports a content-free refusal and the turn aborts before
  palette reduction or provider dispatch; zero provider calls. No new protocol variant; if
  a provider has no declared limit, behavior is unchanged.
- **Hook validation and limit enforcement (shared finalizer).** Extract one shared hook/
  advisor finalizer used by both fresh and cache-hit paths. Build the full pre-hook list
  identically on both paths: cached immediate plus cached deferred plus the advisor
  definition when available on cache-hit (fixing the current cache-hit omission of cached
  deferred and pre-hook advisor), and immediate plus deferred plus advisor on the fresh
  path. If the hook returns no `tools` key, keep the pre-hook list. If `tools` is present:
  it must be a JSON array (`HookOutputInvalid` otherwise); an empty array is
  `HookOutputEmpty`; each entry must be a JSON object (`HookOutputInvalid`) with a non-empty
  string `name`, string `description` and JSON-object `parameters` (`HookOutputInvalid`);
  duplicate names are `HookOutputInvalid`; every name must be present in the pre-hook
  authorized definition set (including the advisor slot when it was added) else
  `HookUnauthorizedName`; no `filter_map` silent drops; `defer_loading` is forced `None` as
  today. After the hook, append the advisor definition if available and not already
  present, then re-check `max_tools_per_request` (`HookSurfaceOverLimit` if exceeded). Apply
  the same pre-selection and final limit checks on both paths; keep the existing hook
  input/output shape for valid hook output and non-limit plugin behavior intact.
- **Shared cache entry and refresh identity.** Replace the tuple `tool_def_cache` with a
  typed `ToolDefinitionCacheEntry { identity: ToolSurfaceIdentity, definitions: Vec<...>,
  deferred: Vec<...> }`. Add one async
  `tool_surface_identity(&mut self, model_profile: &ResolvedModelProfile) ->
  ToolSurfaceIdentity` builder (mutability allowed because `advisor_tool_available().await`
  caches `advisor_resolution`; async needed for `contextual_immediate_tools().await`) used
  by both cache equality and `refresh_tool_definitions_for_request`; token is a
  deterministic serialized/fingerprint form of that identity. Closed input list: agent
  model (the model `filter_tools_for_model` receives), current agent id, current agent
  deny-list permission digest (agent `permissions` entries with deny level, sorted),
  `plan_mode`, `lsp_enabled`, `provider_id` and the definition-affecting provider caps
  (`max_tools_per_request`, `supports_defer_loading`), MCP `catalog_fingerprint()` plus a
  deterministic digest of `McpExposurePolicy` (`show_raw` and sorted `hidden_servers`
  including `[tool_backends.*]` server names/exposure), `permission_version()`,
  `ToolSearchSession::cache_identity()`, `config.tool_deferral`, `contextual_revision` from
  `contextual_immediate_tools()`, tool-advisor mode, `advisor_tool_available()` and tuning
  (`threshold`, `max_promotions`, `schema_budget`, `max_candidates`), causal frontier mode,
  `ExecutionPolicy`/profile filter inputs (`initial_tool_mode`, sorted `disabled_tools`
  from both profile and execution policy), search backend identity and
  `compute_model_flags` outcome, `ToolRegistry::revision()`, and `has_functional_spawner`.
  Remove the duplicate `mcp_tool_revision`-based `surface_cache_identity` from the cache
  key/token so MCP identity has one source. Inputs deliberately not included must be
  run-invariant (request messages, prompt-cache hints, cache storage itself); document the
  closed list. Any included input change must refresh on the next request; an unchanged
  identity may reuse cached definitions; stale cache must never resurrect a revoked tool
  or hide a newly allowed/registered one.
- **Dynamic advisor/causal modes.** `AdvisorMode::Promote` and
  `CausalFrontierMode::Active` are never served from `tool_def_cache`: build always skips
  the cache-read branch for them, and `refresh_tool_definitions_for_request` always calls
  rebuild when either mode is active (bypassing the token-unchanged skip) so promotion is
  recomputed for every provider request. `Observe`/`Off` modes may cache; modes remain part
  of the identity so switching invalidates. Existing `!= Promote` guard is replaced by
  this explicit rule.
- **Capacity handling and diagnostics.** In
  `src/tool/tool_search.rs::ToolSearchSession::set_activation_capacity`, define and
  implement: when capacity is `Some(n)`, `active` retains its earliest entries in existing
  order truncated to `n`; `pending` retains the lexicographically smallest canonical names
  via `BTreeSet` take of `remaining = n.saturating_sub(active.len())`; `Some(0)` clears
  both; `None` (unbounded) preserves both; growth preserves active/pending. Revision bumps
  on any capacity or state change (as today). Add `last_dropped_active: usize` and
  `last_dropped_pending: usize` to `ToolActivationSnapshot` (default 0), set by
  `set_activation_capacity` to the counts actually dropped on that call (0 when nothing is
  dropped or capacity grows), and emit a bounded content-free `tracing::warn!` with those
  counts and the revision when either is non-zero (never names, schemas or credentials).
  `activate_exact` still checks capacity before insert and returns `ProviderLimit` while
  queuing nothing; lookups must never report queued when capacity prevented retention.
  Keep `replace_surface` pruning/promotion semantics unchanged.
- **Native registry freshness.** In `src/tool/mod.rs`, add a monotonic `revision: u64` to
  `ToolRegistry` (initialized 0) with `pub fn revision(&self) -> u64`, and bump it when
  `register_boxed` inserts a tool, when `filter_out` removes any tool, when `retain_only`
  changes the length, and when `register_deferred_names` changes the deferred set.
  `set_search_mode` only affects search ranking/browse, not definitions, so it does not
  bump; `catalog_mut` has no production callers (document it as unused/test-only) and
  `set_search_tool_available_tools` is an output, not definition identity. Include
  `revision()` in the shared identity so a registry change triggers refresh/rebuild, which
  recomputes `replace_surface(discovery_metadata_for_surface(...))` and
  `set_search_tool_available_tools`; a cache hit with unchanged identity is safe because
  the metadata was installed by the build that produced the entry. Add a late-register and
  a removal test through the loop test access to `services.tool_registry` followed by
  `refresh_tool_definitions_for_request`/next build: the new native tool is discoverable
  and the removed tool is pruned; no stale native discovery metadata remains.
- **Preserve authority and ordering.** Keep pruning against the current resolved/deferred
  set, sorted-batch append, canonical-to-wire resolution, alias-collision fail-closed and
  native/non-native partitions unchanged except for the refusal path above.

### Storage and migrations

None. Activation stays session-local in memory; no tables, durable files or migration.

### Protocol and DTOs

No production protocol DTO or frontend message changes. `ToolSurfaceRefusal` is internal to
the agent/request-building path, content-free, and mapped to the existing
`AppError::Agent(AgentError::Invalid(code))`; no new protocol error variant or status DTO
is added. Tool definitions keep the current shape and `defer_loading` is omitted/cleared
for non-native providers; no config fields.

### Runtime and concurrency

- Activation state and request preparation read/write atomically per session; concurrent
  exact lookups dedupe deterministically; concurrent sessions share no active tools.
- Cancelled/denied/failed lookups record nothing; a successful lookup followed by
  cancellation leaves a consistent state for the next request and no partial tool list or
  cache corruption.
- Capacity shrink/grow, registry revision and permission/MCP/contextual changes are
  observed atomically by the next request; no race can emit an over-limit, empty-degraded
  or stale-authority list, and a refusal leaves zero provider calls.

### Frontend or operator surface

No TUI/frontend layout change. Refusal/limitation diagnostics are content-free and must not
reveal hidden tool existence or metadata; existing debug/diagnostic views may report
counts/omissions. The model-facing change remains limited to `tool_search` results and the
provider `tools` array.

### Security and authorization

- No change to ToolBroker, permissions, sandbox, parent ceiling, plan mode, backend
  availability or `McpExposurePolicy` hidden-server/raw-wrapper behavior.
- Hidden/denied/plan/ceiling MCP tools cannot be enumerated or distinguished from unknown
  through search, schema lookup, pagination, browse, errors or diagnostics.
- Treat MCP metadata as untrusted: bound descriptions/schemas, preserve JSON schema
  integrity, never execute metadata text, and never expose server command/args/env/
  transport/credentials or hidden-server existence. Plugin-hook output is untrusted: it is
  validated as a JSON array of well-formed entries with non-empty distinct names, empty
  arrays are refused (`HookOutputEmpty`), every name must be in the pre-hook authorized
  definition set including the advisor slot (`HookUnauthorizedName`), invalid entries are
  refused (`HookOutputInvalid`) with no silent `filter_map` drops, and the post-hook/advisor
  list is re-checked against `max_tools_per_request` (`HookSurfaceOverLimit`).
- Do not log secrets, tool names/schemas or full MCP schemas in diagnostics/receipts;
  refusal messages are content-free codes/counts only.

### Documentation and static guards

- Update `architecture/agent-tool-surface.md`: fix the duplicated phrase "the provider's
  provider's tools array" (it is present around the deferred-omission paragraph), make the
  over-limit refusal wording match the typed `ToolSurfaceRefusal`/existing
  `AppError::Agent(AgentError::Invalid(code))` behavior (never an empty array), and document
  hook validation/limit enforcement, the shared cache/refresh identity closed input list,
  dynamic-mode rebuild, deterministic capacity retention/drop diagnostics and
  `ToolRegistry::revision()` discovery freshness.
- Update `architecture/tool.md`, `docs/tools.md`, `.opencode/skills/agent/SKILL.md` and
  `.opencode/skills/mcp-plugin/SKILL.md` for the corrected behavior, with path/symbol
  citations and fresh dated `## Source verification`; no generated
  `architecture/tool-catalog.md` edit.
- `plans/closure/harness-token-efficiency-and-latency-corrective/004-status.md` already
  carries the dated post-closure review correction; keep/update it to link EFF007 without
  duplicating history, status remains blocked. EFF007 is already registered in roadmap §12
  and `plans/registry.md`; this readiness review moves it from proposed to ready. Run
  `python3 scripts/check_first_party_skills.py`, `python3 scripts/check_tool_broker_boundary.py`
  and planning guards.

## 7. Ordered work packages

### Work package A — Typed provider-limit refusal and hook enforcement

Intent: never send an over-limit or silently empty tool array; make refusal observable and
content-free.

Required changes:

- Define `ToolSurfaceRefusal` and change `build_tool_definitions`,
  `rebuild_tool_definitions` and `refresh_tool_definitions_for_request` to return
  `Result<..., ToolSurfaceRefusal>`; commit request/base/cache/token/deferred state only on
  `Ok`, clear the refresh token on `Err`, and propagate through `loop.rs::run_inner` as
  `AppError::Agent(AgentError::Invalid(refusal.code().to_string()))` before palette/provider
  dispatch; remove every `Vec::new()` degraded path; update all callers/test helpers.
- Extract the shared hook/advisor finalizer used on fresh and cache-hit paths; build the
  same full pre-hook list on both (fixing the cache-hit omission of cached deferred and
  pre-hook advisor); validate hook output shape/names/duplicates/empty array; force
  `defer_loading: None`; append advisor then re-check `max_tools_per_request`; preserve
  non-limit plugin behavior.

Acceptance evidence:

Tests in `src/agent/request_preparation.rs` trigger required-selection and final overflow,
invalid surface resolution, plugin-hook over-limit and invalid/empty/unauthorized/duplicate
hook outputs on both fresh and cache-hit paths, and advisor append after hook; assert a
typed content-free refusal (correct `code()`), zero provider calls and no over-limit/empty
request. Activation overflow returns `ProviderLimit` and queues nothing.

### Work package B — Shared cache/refresh identity, capacity and native freshness

Intent: make mid-turn changes visible on the next request and make capacity/metadata state
truthful.

Required changes:

- Replace the cache tuple with `ToolDefinitionCacheEntry` keyed by the shared async
  `tool_surface_identity(model_profile)` used by the refresh token; include the closed
  input list above (model, agent id/deny digest, plan mode, LSP flag, provider caps, MCP
  catalog fingerprint + exposure-policy digest, permission version, search-session
  identity, deferral config, contextual revision, advisor mode/availability/tuning, causal
  frontier mode, profile/execution-policy filters, search-backend flags, registry revision,
  `has_functional_spawner`); remove duplicate `mcp_tool_revision` identity.
- Never serve `AdvisorMode::Promote` or `CausalFrontierMode::Active` from cache and always
  rebuild on every provider request in those modes.
- In `ToolSearchSession::set_activation_capacity`, implement the deterministic retention
  policy (active earliest-in-order truncated; pending lexicographically smallest;
  `Some(0)` clears; growth preserves), bump revision on change, add
  `last_dropped_active`/`last_dropped_pending` to the snapshot and bounded content-free
  `tracing::warn!` when non-zero.
- Add `ToolRegistry::revision()` in `src/tool/mod.rs`, bump on `register_boxed`, removal in
  `filter_out`/`retain_only` and `register_deferred_names` changes, include it in identity,
  and refresh discovery metadata/available names on rebuild; test late registered/removed
  native tools through loop test access.

Acceptance evidence:

Tests in `src/agent/request_preparation.rs`, `src/tool/tool_search.rs` and
`src/tool/mod.rs` mutate each included input mid-turn (including contextual revision,
advisor mode/availability/tuning, causal mode, permission version/agent deny digest, MCP
catalog/exposure, profile/execution filters, search backend, registry revision) and prove
the next request refreshes; unchanged identity skips rebuild; dynamic modes always rebuild;
capacity shrink/grow/zero behavior is deterministic with drop counts/revision; late native
registration is discoverable and removals are pruned.

### Work package C — Complete the original §10 test matrix

Intent: supply the evidence the EFF004 closure claimed and cover the defects above.

Required changes:

- Add missing MCP disconnect/reconnect pruning, cancelled/denied lookup residue, hostile
  metadata/credential leakage, native request snapshots, `defer_loading=false` baseline,
  provider-limit/hook overflow and hook-validation tests, shared cache-identity
  invalidation for every included input, registry revision freshness, capacity
  retention/drop diagnostics, session restart, concurrency/isolation, alias collisions and
  exact-lookup-only activation tests.
- Use the existing in-process MCP fixtures (`mock_mcp_with_docs_search` in
  `src/agent/request_preparation.rs` for list/disconnect/reconnect surface pruning) and
  `tests/config_provider/mcp_reconnect.inc` for the service-level disconnect/reconnect
  discovery check; no external MCP server and no secrets.
- Place unit tests in `src/agent/request_preparation.rs` (`agent::request_preparation`),
  `src/tool/tool_search.rs` (`tool::tool_search`), `src/tool/mod.rs` (`tool::`),
  `src/agent/loop.rs`/`tests/agent_loop/tool_surface_minimization.inc` (`agent_loop`),
  and MCP lifecycle tests in `tests/config_provider/mcp_reconnect.inc` (`config_provider`).

Acceptance evidence:

Every original §10 class is represented and passes; new tests fail against the old
empty-array/stale-token/capacity/registry-freshness defects and pass after the fixes.

### Work package D — Documentation, corrected verification target and closure

Intent: align docs/closure/roadmap/registry and commands with actual behavior without a
live claim.

Required changes:

- Fix `architecture/agent-tool-surface.md` typo/claim; update other docs/skills/closure.
- Record the corrected commands (`agent_loop` filter, `config_provider` MCP reconnect filter,
  §11 targets) and the pre-existing `tests/tool_catalog`/`agent::registry` baseline failures;
  note the original `--test tool_surface_minimization` names no Cargo target.
- EFF007 is already registered; this readiness review moves it from proposed to ready in the
  plan header, roadmap §12 and registry; keep EFF004 blocked and the corrective closure at
  `plans/closure/harness-token-efficiency-and-latency-corrective/007-status.md`.

Acceptance evidence:

Guards pass; all commands are actual runs; no generated catalog edit; no live claim.

## 8. Failure, cancellation, restart and contention semantics

- Provider-limit overflow, invalid surface resolution or hook overflow/invalid/unauthorized
  output yields a typed content-free refusal (`ToolSurfaceRefusal` → existing
  `AppError::Agent(AgentError::Invalid(code))`) and no provider request; never an empty
  degraded list, reduced subset or panic.
- Denied/failed/cancelled lookups record nothing; a successful exact lookup followed by
  cancellation leaves a consistent next-request state with no partial batch/cache
  corruption.
- Session/daemon restart starts with no active deferred tools; discovery works and a fresh
  exact lookup re-activates. A disconnected MCP server removes its tools; reconnect makes
  them discoverable again with no stale activation. Cache reconstruction never includes an
  activation not derivable from the current allowed surface.
- Concurrent exact lookups in one session dedupe into deterministic sorted order;
  concurrent sessions do not share active tools; capacity shrink/grow and authority
  changes cannot emit an over-limit/stale list.

## 9. Compatibility and migration

- Native provider request snapshots and wire flags remain compatible; MCP tools obey the
  same policy; switching to `tool_deferral.defer_loading = false` restores the
  pre-change all-authorized-immediate fixture for non-native providers.
- Existing config schema/defaults/fixtures are unchanged; no storage schema or protocol
  migration; no durable activation.
- Existing plugin-hook shape is preserved for valid output; invalid/empty/unauthorized/
  duplicate/over-limit output is now refused with `ToolSurfaceRefusal` instead of sent or
  silently filtered.
- Generated `architecture/tool-catalog.md` matches without regeneration; the pre-existing
  `tests/tool_catalog` comparison failure is recorded as a baseline item, not altered by
  this milestone.
- Prior closure/validation history is preserved; corrections are appended with dates.

## 10. Required tests

### Focused unit tests

- Discovery: merged view includes policy-allowed native+MCP tools; hides/omits denied,
  hidden, disabled, plan-excluded, parent-ceiling, backend-unavailable and hidden-server
  tools; unknown and denied results are indistinguishable; descriptions bounded; schemas
  only on exact schema detail; browse/task-group/pagination respect policy/bounds; native
  ranking/results unchanged.
- Activation trigger: exact `name` + `detail=schema` activates an allowed deferred tool;
  summary, name-only, broad, empty/browse, paginated and advisor paths never do; unknown or
  denied lookups mutate nothing.
- Lifecycle: activation applies next request, persists while allowed, drops on
  revocation, requires fresh lookup after re-allow; two sessions isolated; restart starts
  empty; concurrent same-session exact lookups dedupe deterministically.
- Provider-limit/hook: immediate+advisor overflow, final selected overflow, surface
  resolution failure, plugin-hook over-limit on fresh and cache-hit paths, invalid/empty/
  duplicate/unauthorized hook entries, advisor append after hook, activation capacity
  overflow queues nothing, no `Vec::new()` escape, and no provider dispatch with
  empty/over-limit tools (zero provider calls with a test/mock provider).
- Cache/refresh identity: changing any included input (activation/revocation,
  permission_version/config-permission mutation, agent deny-list digest, MCP
  catalog/disconnect and exposure-policy digest, plan mode, LSP flag, deferral config,
  raw-MCP exposure, contextual revision via `contextual_immediate_tools`, advisor
  mode/availability/tuning, causal frontier mode, model/agent, execution-policy/profile
  filters, search backend flags, `ToolRegistry::revision()`, `has_functional_spawner`)
  triggers next-request refresh; unchanged identity skips; `Promote`/`Active` always
  rebuild; stale cache cannot resurrect revoked tools or hide newly allowed/registered
  native tools. Note `permission_version()` hashes `config.permission` only; agent-deny
  changes are covered by the agent deny-list digest and registry removals by
  `ToolRegistry::revision()` — tests mutate config permission between lookup and the next
  request for the revocation case and separately mutate the agent deny list/registry.
- Capacity/native freshness: deterministic active retention (earliest existing order) and
  pending discard (lexicographically smallest) on shrink, zero clears both, revision bump,
  growth preserves capacity, `last_dropped_active`/`last_dropped_pending` reported and
  bounded warning logged; late native registration discoverable and removal pruned on the
  next request after `refresh_tool_definitions_for_request`.
- Ordering/aliases/privacy: immediate/active order preserved; new batch sorted canonical;
  no duplicates; wire aliases via `ResolvedToolSurface.canonical_to_wire`; collisions fail
  closed; MCP metadata exposes only bounded descriptive fields/schema and no server
  config/env/credentials or hidden-server existence.

### Integration tests

- Existing in-process MCP fixture (`mock_mcp_with_docs_search`): list a policy-allowed MCP
  tool, discover it via `tool_search`, exact-lookup schema, build next request on a
  provider without native `defer_loading`, assert definition present without the flag and
  executable through the existing broker/permission path; a broad query leaves it absent.
- Deferred native tool and MCP tool share activation/ordering on a non-native provider;
  switching to `tool_deferral.defer_loading = false` restores all-authorized immediate;
  native provider preserves existing deferral flags/behavior.
- Hidden/denied MCP tool absent from search, browse, task groups and requests; revoke a
  config permission (`config.permission` mutation noticed by `permission_version()`) and
  separately mutate agent-deny/registry state between lookup and next request and observe
  omission; provider-limit overflow aborts the request with a typed refusal and zero
  provider calls (assert with a mock/test provider).
- MCP disconnect/reconnect: `tests/config_provider/mcp_reconnect.inc` (plus the in-process
  fixture) proves a disconnected server's tools are pruned from discovery/requests and a
  reconnect makes them discoverable again with no stale activation.

### Restart and recovery tests

- After session/daemon restart no deferred tools are active; discovery works and a fresh
  exact lookup re-activates; cache reconstruction never includes an activation not derived
  from the current allowed surface.
- Disconnected MCP server removes tools; reconnect makes them discoverable again without
  stale activation.

### Contention and cancellation tests

- Concurrent exact lookups in one session produce one deduplicated activation in stable
  sorted order; concurrent requests on two sessions share no active tools.
- Denied/failed/cancelled lookup records nothing; successful lookup followed by
  cancellation leaves a consistent next-request state and no partial/corrupt cache.

### Security and negative tests

- Hidden/denied/plan/ceiling MCP tools cannot be enumerated or distinguished from unknown
  through search, schema lookup, pagination, browse or error text.
- MCP metadata with credential-like strings, command/env details or hostile descriptions
  does not leak server configuration or alter execution; schemas remain data bounded by
  existing output/projection rules.
- Alias collisions fail closed; non-native providers never receive `defer_loading`;
  provider limit overflow never emits an over-limit or empty-degraded request; plugin hook
  cannot exceed the limit or add unauthorized names/duplicates/empty output; refusal/error
  text and codes are content-free (no tool names/schemas/credentials).

### Migration and compatibility tests

- Native provider request snapshots for existing tools remain compatible; existing
  behavior has no deferral regression.
- `tool_deferral.defer_loading = false` fixture matches pre-change all-immediate output;
  existing config schema/fixtures unchanged; generated tool catalog matches without
  regeneration (the pre-existing stale `tests/tool_catalog` failure is recorded as a
  baseline item, not fixed by hand-editing).

## 11. Required verification commands

```bash
cargo test -p codegg --lib tool::tool_search
cargo test -p codegg --lib tool::catalog
cargo test -p codegg --lib tool::registry_revision
cargo test -p codegg --lib agent::request_preparation
cargo test -p codegg --lib agent::tool_surface
cargo test -p codegg --lib mcp::
cargo test -p codegg --test agent_loop -- tool_surface_minimization --test-threads=1
cargo test -p codegg --test config_provider -- mcp_reconnect --test-threads=1
cargo test -p codegg --test tool_catalog
cargo fmt --all -- --check
python3 scripts/check_tool_broker_boundary.py
python3 scripts/check_first_party_skills.py
git diff --check
scripts/verify.sh quick
scripts/verify.sh scoped
```

The original plan's `cargo test -p codegg --test tool_surface_minimization --
--test-threads=1` names no Cargo target and fails; the corrected `agent_loop` filter above
is the actual test. `cargo test -p codegg --test tool_catalog` is expected to fail on the
pre-existing stale generated-catalog comparison (`glob` vs rendered `git_query`); do not
hand-edit `architecture/tool-catalog.md` or the test. `scripts/verify.sh scoped` is
expected to abort on the two pre-existing `agent::registry` built-in-count tests (10 vs
11). Record all baseline failures honestly as baseline items rather than regressions. No
live provider or candidate qualification command is part of this corrective.

## 12. Documentation updates

- `architecture/agent-tool-surface.md`: fix the duplicated phrase "the provider's
  provider's tools array" (confirmed present around the deferred-omission paragraph);
  state the typed `ToolSurfaceRefusal` mapped to existing
  `AppError::Agent(AgentError::Invalid(code))` for over-limit/invalid surfaces (never an
  empty degraded array), hook validation/limit enforcement, the closed shared cache/refresh
  identity input list (including contextual revision, advisor mode/availability/tuning,
  causal mode, registry revision), dynamic-mode rebuild, deterministic capacity
  retention/drop diagnostics and `ToolRegistry::revision()` native discovery freshness.
- `architecture/tool.md`, `docs/tools.md`: align progressive discovery/activation and
  provider-limit behavior; keep broker authority explicit and link `docs/MCP.md` without
  duplicating its transport/config contract.
- `.opencode/skills/agent/SKILL.md`, `.opencode/skills/mcp-plugin/SKILL.md`: concise
  updated guidance with path/symbol citations and fresh dated `## Source verification`.
- `plans/closure/harness-token-efficiency-and-latency-corrective/004-status.md`: the dated
  post-closure review correction already exists; keep/update it to link EFF007 without
  duplicating history; status remains blocked. The corrective closure record is
  `plans/closure/harness-token-efficiency-and-latency-corrective/007-status.md`.
- `plans/subsystems/harness-token-efficiency-and-latency-corrective-addendum.md` and
  `plans/registry.md`: EFF007 is already registered; after this readiness review its
  status is `ready` (plan header `ready for handoff`), not proposed.
- Do not hand-edit generated `architecture/tool-catalog.md` or add generated assets.

## 13. Acceptance criteria

1. Provider-limit overflow (pre-selection or final), invalid surface resolution,
   plugin-hook invalid/empty/unauthorized/duplicate output and hook/advisor over-limit
   produce a typed content-free `ToolSurfaceRefusal` mapped to existing
   `AppError::Agent(AgentError::Invalid(code))`; no provider request is dispatched with an
   empty degraded, reduced or over-limit tool array (zero provider calls); activation over
   capacity returns `ProviderLimit` and queues nothing; providers without a limit are
   unchanged.
2. `tool_def_cache` uses `ToolDefinitionCacheEntry` keyed by one shared async
   `tool_surface_identity(model_profile)` also used for the refresh token, covering the
   closed input list (model, agent id/deny digest, plan mode, LSP flag, provider caps, MCP
   catalog + exposure-policy digest, permission version, search-session identity,
   deferral config, contextual revision, advisor mode/availability/tuning, causal frontier
   mode, profile/execution-policy filters, search-backend flags, `ToolRegistry::revision()`,
   `has_functional_spawner`); mid-turn changes refresh the next request; unchanged
   identity reuses; `AdvisorMode::Promote`/`CausalFrontierMode::Active` always rebuild;
   stale cache cannot resurrect revoked tools or hide newly allowed/registered ones.
3. Capacity shrink/grow/zero is deterministic and observable: active retains earliest
   entries in order, pending retains lexicographically smallest names, `Some(0)` clears
   both, growth preserves, revision bumps, `last_dropped_active`/`last_dropped_pending`
   and a bounded content-free warning report drops; `ToolRegistry::revision()` bumps on
   registry mutations so late native registration is discoverable and removals pruned on
   the next request.
4. Every original §10 test class exists and passes, including MCP
   disconnect/reconnect pruning, cancelled/denied lookups, hostile metadata/credential
   leakage, native snapshots, `defer_loading=false` baseline, provider-limit/hook
   validation and overflow on fresh and cache-hit paths, shared cache invalidation for
   every included input, registry freshness, capacity diagnostics and restart/isolation.
5. `ResolvedToolSurface` remains sole authority; ToolBroker, permissions, MCP exposure,
   plan mode, ceilings, config schema, protocol and storage remain unchanged; the refusal
   is internal (no new protocol variant); no durable activation; no live claim; EFF004
   remains blocked.
6. Docs/skills/closure/roadmap/registry agree, including the corrected `agent_loop` and
   `config_provider` commands, the doc typo fix and the baseline-failure notes; guards
   pass; pre-existing baseline failures are reported honestly; generated catalog is not
   hand-edited.

## 14. Stop conditions

Stop and report rather than improvise when:

- preserving authority or limits would require weakening `ResolvedToolSurface`, ToolBroker,
  permissions, plan mode, parent ceilings or MCP exposure semantics;
- satisfying refusal requires durable state, a protocol/config-schema change, new config
  authority or a shared cross-session catalog;
- a provider would receive `defer_loading` without declaring support or an over-limit/
  empty-degraded array would have to be sent to make progress;
- a fix would expand into learned advisor ranking, MCP transport/auth, generated catalog
  edits, EFF003 prompt-cache layout or live provider qualification without fresh
  authorization/budget;
- metadata handling would expose server configuration/credentials or cannot be bounded.

## 15. Closure evidence required

- Corrective closure record at
  `plans/closure/harness-token-efficiency-and-latency-corrective/007-status.md`.
- Requirement-to-evidence matrix for §13 and every finding above, including the old
  failing behavior and new passing regression evidence.
- Exact files changed and confirmation that ToolBroker, permissions, MCP exposure, plan
  mode, ceilings, config schema, protocol/storage and native wire semantics are unchanged;
  no generated catalog or baseline test was hand-edited.
- Evidence for provider-limit/hook refusal (typed `ToolSurfaceRefusal` code, zero provider
  calls, fresh and cache-hit paths), shared cache/refresh identity on every closed-list
  input, dynamic-mode rebuild, capacity determinism/drop diagnostics, native registry
  freshness, discovery/activation lifecycle, MCP lifecycle/security and rollback.
- Actual §11 command outputs and guard results, recording the corrected `agent_loop` and
  `config_provider` commands and the known `tool_catalog`/`agent::registry` baseline
  failures honestly; no live claim.
- Evidence that the original EFF004 §10 requirements map explicitly to EFF007 §10 tests
  (requirement-to-test matrix), including the MCP reconnect and `defer_loading=false`
  classes.
- Updated docs/skills/closure/roadmap/registry with dated source verification.

## 16. Handoff notes

- Start from the current working tree on baseline `923d39792a225466b3bba12f9009cfff4363a374`;
  do not commit unless the owner asks.
- Preserve prior user changes and historical closure/validation records; append dated
  corrections only.
- Keep `ResolvedToolSurface` as the single provider-facing authority and activation in
  session memory; do not register MCP tools into `ToolCatalog` and do not build a second
  permission/broker path.
- Do not "solve" the provider-limit case by dropping required tools or sending `[]`; a
  refusal that skips provider dispatch is the required behavior.
- Treat the plugin-hook path as untrusted for limits: re-check after every hook return and
  advisor append.
- Prefer one identity builder shared by `tool_def_cache` and the refresh token so they
  cannot drift again; add a regression for contextual revision and advisor mode.
- Implement `ToolSurfaceRefusal` as internal codes/counts only and propagate through
  `loop.rs::run_inner` mapped to existing `AppError::Agent(AgentError::Invalid(code))`;
  do not add a protocol variant and do not send a subset or `[]` on refusal.
- Validate plugin-hook output as untrusted on both fresh and cache-hit paths, using one
  shared pre-hook/finalizer path (cache-hit must include cached deferred and the advisor
  slot before the hook), force `defer_loading: None`, and re-check the limit after the
  advisor append.
- `ToolRegistry::revision()` lives in `src/tool/mod.rs`; `set_search_mode` does not bump
  it (ranking only), `catalog_mut` has no production callers, and `permission_version()`
  hashes only `config.permission` (agent-deny changes are covered by the agent deny-list
  digest in identity).
- `ToolSearchSession` snapshot exposes `last_dropped_active`/`last_dropped_pending`; never
  log names/schemas/credentials in capacity diagnostics.
- No live command, credential or external MCP server; loopback/in-process fixtures only.

## Source verification

**2026-12-24** — read-only review of the working tree at baseline
`923d39792a225466b3bba12f9009cfff4363a374`: checked
`src/agent/request_preparation.rs` (`build_tool_definitions`,
`rebuild_tool_definitions`, `refresh_tool_definitions_for_request`,
`tool_definition_surface_token`, `append_active_definitions`),
`src/tool/tool_search.rs` (`ToolSearchSession::replace_surface`,
`set_activation_capacity`, `activate_exact`), `architecture/agent-tool-surface.md`,
`docs/tools.md`, EFF004 plan/closure and the named skills; ran focused read-only test
counts and the equivalent `agent_loop` filter. No code changes, live provider call,
external MCP server or authorization/budget command was run.

**2026-12-24 (readiness review)** — re-checked this plan against the working tree before
handoff: `src/agent/request_preparation.rs` (`build_tool_definitions` returning
`Vec::new()` at surface-resolution/required-over-limit/final-over-limit paths, the
cache-hit hook branch dropping cached deferred, `filter_map` hook parsing,
`tool_definition_surface_token` missing inputs, tuple `tool_def_cache`,
`contextual_immediate_tools`, `apply_tool_exposure_filter`, `advisor_tool_available`,
`test_build_tool_definitions`, `mock_mcp_with_docs_search`), `src/agent/loop.rs::run`/
`run_inner` (`publish_agent_finished_error`, `permission_version` hashing only
`config.permission`, rebuild/refresh callers), `crates/codegg-core/src/error.rs`
(`AppError::Agent(AgentError::Invalid(String))`), `src/agent/tool_inspect.rs`
(`compute_model_flags`, `filter_tools_for_model`), `src/tool/tool_search.rs`
(`set_activation_capacity`, `activate_exact`, `ToolActivationSnapshot`),
`src/tool/mod.rs` (`ToolRegistry` with no revision; `register_boxed`, `filter_out`,
`retain_only`, `register_deferred_names`, `catalog_mut`, `set_search_mode`),
`src/tool/catalog.rs` (`register_deferred_names`), `src/mcp/mod.rs`
(`catalog_fingerprint`), `architecture/agent-tool-surface.md` (duplicated phrase and
over-limit claim confirmed), test targets in `Cargo.toml` and the named caller tests
(`tool_batch.rs`, `causal_observe_replay.inc`, `causal_active_m005.inc`,
`search_backend_eggsearch.inc`, `tests/config_provider/mcp_reconnect.inc`). Corrected the
plan with the concrete typed refusal/loop propagation, shared finalizer/hook validation,
shared identity closed input list and dynamic-mode rule, capacity retention/diagnostics,
`ToolRegistry::revision()` freshness, test homes/commands and closure/status paths; moved
it to `ready for handoff`. No code changes, live provider call, external MCP server or
authorization/budget command was run.
