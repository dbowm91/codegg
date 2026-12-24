# Harness Token Efficiency and Latency Corrective Milestone 004 — Provider-independent progressive tool disclosure

Status: blocked

Closure record: `plans/closure/harness-token-efficiency-and-latency-corrective/004-status.md`

Repository baseline: `923d39792a225466b3bba12f9009cfff4363a374`

Source roadmap:

- `plans/subsystems/harness-token-efficiency-and-latency-corrective-addendum.md#7-milestones` (EFF004)
- `plans/subsystems/coding-agent-tool-surface-corrective-roadmap.md` (closed predecessor; not reopened)

Long-term requirements:

- `plans/000-long-term-specification.md#46-progressive-disclosure`
- `plans/000-long-term-specification.md#47-correctness-before-transparent-magic`
- `plans/000-long-term-specification.md#29-system-invariants`
- `plans/003-planning-process.md`

Applicable ADRs:

- `plans/adrs/ADR-0009-local-tool-advisor-boundaries.md` remains controlling for the
  learned tool-selection advisor; this milestone uses deterministic lookup only and does not
  change advisor ranking or proactive promotion.
- None initially. No new config key, protocol variant, durable state or authority change is
  needed. If implementation requires durable activation, a protocol/config-authority change,
  or a new ranking policy, stop and register an ADR/design decision in the owning line.

Primary class: capability

## 1. Objective

Make progressive tool disclosure provider-independent: merge policy-allowed MCP tools into
the existing two-stage `tool_search` discovery view, activate a tool locally only from an
exact `name` + `detail=schema` lookup in per-session memory, and on providers without
native `defer_loading` serialize only immediate plus activated tools without sending
unactivated deferred definitions.

## 2. Why this milestone is ready

Hard dependency: **EFF002 must be closed** with its versioned pre-registration,
fresh-authorized baseline and frozen live comparison command. Ops/measurement authorization
for the candidate arm is fresh and separate; no old Harness Lab authorization is reused.

Interface dependency: **EFF003** establishes the request-assembly and cache-stable ordering
contract for tools/system/context. At this planning baseline EFF003 is also proposed, so this
plan is **not yet ready for handoff**. Start only after EFF002 is closed and EFF003's
request-layout interface is closed or explicitly frozen; do not edit the shared
request-assembly ordering concurrently.

All other interfaces already exist at baseline:

- `ToolCatalog` and `ToolSearchTool` in `src/tool/catalog.rs` and
  `src/tool/tool_search.rs`;
- `ResolvedToolSurface` in `src/agent/tool_surface.rs` (authority, capabilities,
  omissions and canonical/wire aliases);
- MCP exposure filtering via `McpExposurePolicy` and `list_filtered_tools` in
  `src/agent/request_preparation.rs` / `src/mcp/mod.rs`;
- `tool_deferral` configuration in `crates/codegg-config/src/schema.rs` and request
  preparation's deferral partition/cache identity;
- `ToolBroker` and permission enforcement, which remain unmodified authorities.

## 3. Current implementation evidence

At baseline `923d39792a225466b3bba12f9009cfff4363a374`:

- `ToolCatalog` stores `ToolMetadata` for registered native tools (`name`,
  `description`, `parameters`, `defer_load`, conservative category and disclosure).
  MCP tools are not registered there.
- `ToolSearchTool` holds `Arc<ToolCatalog>` and an `available_tools` allow-list;
  `policy_allows` checks hidden-tool filtering and the allow-list. Broad queries return
  compact descriptors and exact `name` + `detail=schema` returns metadata schema, but
  execution has no activation side effect.
- In `src/agent/request_preparation.rs`, MCP tools come from
  `mcp.list_filtered_tools(&policy)`. A deferral flag is set only when
  `catalog.is_deferred(&t.name)` matches a native catalog name; MCP names are namespaced
  (`mcp__<server>__<tool>`) and are absent from that catalog, so MCP tools are never
  deferred by the native catalog. They are appended after
  `apply_tool_exposure_filter` has already projected the native palette, so they bypass
  palette projection.
- `ResolvedToolSurface::resolve_with_categories` resolves the combined native and MCP
  definitions into the authoritative surface, capability set, omissions, fingerprint and
  canonical/wire alias maps. Alias collisions return `AliasCollision`/`AmbiguousReverseAlias`
  and fail closed.
- The partition in request preparation uses native deferral only when
  `deferral_enabled && caps.supports_defer_loading`. Otherwise
  `strip_unsupported_defer_flags` sends every authorized definition immediately and clears
  `defer_loading`. The final result extends immediate definitions with the cached deferred
  list, and `tool_def_cache` identity includes model, plan mode, LSP flag, MCP surface
  revision, permission version, contextual revision, raw-MCP exposure, deferral config and
  the cached definitions/deferred sets. There is no session-local activation set.
- `architecture/agent-tool-surface.md` states that MCP tools are added by `AgentLoop`
  after the native surface is resolved and before provider dispatch; `tool_search` is a
  two-stage contract over the live catalog and policy allow-list.

**Why existing verification missed it.** Tests cover native catalog discovery/deferral, MCP
exposure filtering and non-native `defer_loading` stripping separately. None drives the
complete path: an allowed MCP tool is discoverable, an exact schema lookup activates it for
the next request on a provider without native deferral, a broad query does not activate it,
and revocation removes it. Because the MCP append occurs after native palette projection,
the bypass is invisible to native-only palette tests; because discovery tests use
`ToolCatalog`, MCP absence is never exercised. No test checks activation-driven cache
invalidation or deterministic ordering under concurrent lookups.

## 4. Invariants that must not regress

- **`ResolvedToolSurface` is sole authority.** Discovery is a query-time view and activation
  only changes which already-authorized definitions are advertised on a provider request.
  Registration, advertisement, discovery and invocation remain distinct; `ToolBroker`,
  permissions and execution authority are untouched.
- **No authority through discovery.** Hidden, denied, disabled, plan-mode-excluded,
  parent-ceiling-excluded, backend-unavailable and MCP-server-hidden/blocked tools never enter
  the discovery view or activation set and remain indistinguishable from unknown tools.
- **Exact lookup is the only activation trigger.** Only a successful exact
  `name` + `detail=schema` lookup of a currently allowed deferred tool activates it.
  Broad queries, summary results, browse queries, `deferred_by_task` enumeration, advisor
  paths and prompt wording never activate a tool.
- **Session-local, in-memory activation.** Activation is scoped to one session, starts with
  the next provider request, persists across later requests only while the tool remains
  allowed, and is re-resolved against current authority on every request. A revoked/removed
  tool is dropped and must be freshly looked up if allowed again. There is no durable,
  cross-session or daemon-global activation state.
- **Native behavior preserved.** Providers declaring `supports_defer_loading` keep their
  existing native deferral contract and wire behavior; MCP tools gain normal palette
  projection/deferral policy but are not forced into a different native mechanism. Providers
  without native deferral receive only immediate plus locally activated definitions and
  never receive a `defer_loading` field.
- **Config semantics preserved.** `tool_deferral.defer_loading` (default true),
  `always_loaded` and `max_initial_tools` keep their meanings. Required tools (at least
  `read` and `tool_search`) and role-immediate tools remain immediate as today; the
  existing advisor promotion interface and budgets are respected; provider
  `max_tools_per_request` and existing surface reduction limits are not exceeded.
- **Rollback contract.** Setting `tool_deferral.defer_loading = false` restores the
  existing all-authorized-tools-immediate request behavior for providers without native
  deferral, with unsupported deferral markers stripped.
- **Deterministic, cache-stable ordering.** Existing active/immediate order is preserved;
  new activations in the same request batch are appended in sorted canonical-name order, so
  tool completion timing cannot reorder the provider list. No duplicate canonical or wire
  name may appear. Wire names come from `ResolvedToolSurface.canonical_to_wire`; ambiguity
  or collision fails closed.
- **Metadata is untrusted and bounded.** MCP names, descriptions, categories, disclosure
  states and schemas are data, not instructions. Only bounded descriptive metadata and the
  exact callable input schema are exposed; server commands, args, environment, transport
  config, credentials and hidden-server existence never leak.
- **No durable/protocol/config expansion.** No new config keys, storage tables, protocol
  variants or persisted activation; no reopening of the learned-advisor line.

## 5. Scope

### In scope

- A query-time discovery view that merges native `ToolCatalog` metadata with policy-allowed
  MCP metadata, filtered against the current allowed surface on every query.
- Exact `name` + `detail=schema` schema lookup and session-local in-memory activation
  state (including deterministic batch handling and revocation pruning).
- Request preparation that applies exposure/palette policy consistently to native and MCP
  definitions and, for providers without native deferral, serializes only immediate plus
  activated definitions with `defer_loading` cleared.
- Cache-identity coverage for activation changes, deterministic ordering, wire-alias
  preservation and diagnostics/tests.
- Documentation/skill updates and fresh-authorized paired measurement using EFF002.

### Explicitly out of scope

- Learned advisor ranking, proactive promotion, model-scored candidate lists or automatic
  activation from descriptions/prompt text (owned by the tool-selection-advisor line and
  ADR-0009).
- Durable/cross-session activation, shared catalogs of activated tools, new config keys,
  protocol changes or persistence.
- Changing MCP transport/service auth, MCP exposure policy semantics, server hiding rules or
  raw MCP wrapper tools.
- Changing ToolBroker/permission execution, parent ceiling, plan mode or agent policies.
- Reducing native tool declarations or editing generated `architecture/tool-catalog.md`.
- Changing prompt caching layout (EFF003) or avoiding measured token/correctness evidence.

## 6. Required production changes

### Core/domain

- **Discovery view.** Extend the discovery source used by `ToolSearchTool` (or introduce a
  narrow view type in `src/tool/tool_search.rs`/adjacent module) so each discovery query
  sees native catalog metadata plus bounded metadata for policy-allowed MCP tools from the
  current request-prepared MCP surface. The view is a read-only projection with no
  registration, broker or permission authority; it must not register MCP tools into the
  native callable `ToolCatalog`.
- **Query-time filtering.** Filter both native and MCP entries on every query against the
  current policy-allowed canonical set and hidden/MCP exposure rules; never rely solely on a
  cached list that can outlive a permission, plan-mode, ceiling or server-revision change.
  The native policy allow-list behavior and query/ranking/pagination bounds remain; MCP
  entries use the same bounded descriptors (bounded description text, canonical name,
  conservative category/risk, disclosure/deferred state, schema availability). Browse/empty
  queries and any task-group enumeration apply the same filter and never reveal denied/hidden
  tools. Unknown and denied/blocked names produce the same not-found/no-result behavior.
- **Exact schema lookup and activation.** In `ToolSearchTool::execute`, only the exact
  `name` + `detail=schema` path records an activation candidate; a broad query,
  `detail=summary`, browse, page or advisor path never does. Resolve the name against the
  current allowed canonical surface first; if absent/denied, return the same result as an
  unknown tool and record nothing. The schema returned is the current definition's input
  schema (bounded/validated per existing output rules), not a fabricated or stale schema.
  Activation recording is owned by session request-preparation state, not a static global;
  if the current allowed set changes before the next request, activation is re-validated
  then.
- **Session activation state.** Add per-session in-memory state (owned alongside the
  session's agent loop/request preparation, not a process-global singleton) holding active
  deferred canonical names and their insertion order, plus a pending batch for activations
  discovered since the previous request. During request preparation, prune names no longer in
  the current resolved/allowed surface (a later re-allow requires a fresh exact lookup),
  append pending activations in sorted canonical-name order after existing active order, and
  clear the pending batch once applied. Two sessions never share state; restart/new session
  starts empty.
- **MCP palette projection.** In `src/agent/request_preparation.rs`, merge MCP definitions
  with native definitions before the exposure/palette projection (or apply the equivalent
  projection consistently to both) so MCP tools no longer bypass
  `apply_tool_exposure_filter`/`project_initial_tool_palette` and disabled-model filters.
  Keep all authority filtering in `ResolvedToolSurface` intact: denied, plan-mode,
  non-callable, backend-unavailable and parent-ceiling filters still run after/with the
  combined definitions. MCP metadata must reflect conservative external category/disclosure
  and actual deferral status, not default to a benign native core state.
- **Provider-independent serialization.** Keep the partition logic explicit:
  - `deferral_enabled = false`: preserve the legacy all-authorized-immediate result,
    stripping unsupported `defer_loading` flags; activation state does not hide tools.
  - `deferral_enabled = true` and provider declares native `defer_loading`: preserve the
    existing native partition and wire flags, now including MCP tools under the same
    exposure/palette policy; native deferred definitions remain serialized per existing
    behavior. Do not add local filtering that would change native wire semantics.
  - `deferral_enabled = true` and provider lacks native `defer_loading`: serialize only
    the immediate set plus currently allowed activated deferred tools, with every
    `defer_loading` removed/never emitted. Unactivated deferred tools remain in the
    resolved surface and discovery view but are absent from the provider's `tools` array.
    `always_loaded`, role-immediate, required and advisor-promoted tools remain immediate;
    `max_initial_tools` applies to the initial palette as today; activations are appended
    without evicting required/immediate tools. Never exceed a declared provider
    `max_tools_per_request`; if an activation cannot fit, do not send an over-limit request
    and reflect the admission limitation in the lookup/activation result rather than dropping
    authority silently.
  - Keep `tool_search` itself immediate/discoverable-independent so the model can always
    look up deferred tools; update its allowed-name/metadata source to the complete current
    allowed surface (immediate + deferred, native + MCP), not only wire-sent definitions.
- **Ordering, aliases, cache identity.** Preserve existing order of immediate/definitions;
  append existing active activations in their recorded order, then the current batch sorted
  by canonical name. Resolve provider wire names through
  `ResolvedToolSurface.canonical_to_wire` at serialization; reject or fail closed on
  duplicate/ambiguous canonical/wire names without sending a partial duplicate list. Include
  the activation revision/active set in `tool_def_cache` identity (or bypass/rebuild the
  cache when it changes) alongside MCP surface revision, permission version, plan mode,
  contextual revision and deferral config so a newly activated or revoked tool appears on
  the very next request and cached definitions cannot bypass current authority.
- **Keep advisor boundary.** Do not alter `tool_advisor` ranking or proactive promotion;
  continue to treat its promoted names as immediate where already implemented, without
  duplicating definitions. Discovery exact lookup remains deterministic keyword/schema
  behavior, not learned ranking.

### Storage and migrations

None. Activation is session-local memory only; a restart/new session begins with no active
deferred tools. No tables, files, protocol state or durable catalog changes.

### Protocol and DTOs

No production protocol DTO or frontend message changes. Tool definitions sent to providers
retain the existing shape; `defer_loading` is omitted/cleared for non-native providers as
today. No new config fields.

### Runtime and concurrency

- Session activation state must be synchronized within the session so concurrent tool calls
  and request preparation cannot race; collection of multiple exact lookups before the next
  request is deterministic (a set plus sorted append), independent of task completion order.
- Request preparation reads the current allowed surface and active set atomically for that
  session; if the surface changed (revocation, plan mode, permission version, MCP revision),
  prune before serialization.
- Cancellation or a failed lookup records no activation; cancellation after a successful
  exact lookup may leave the activation in session memory for the next request (it was an
  allowed exact lookup) but must leave no corrupt partial batch. Restart loses activation as
  intended.

### Frontend or operator surface

No TUI/frontend layout change. Existing debug/diagnostic views may report counts/omissions
without exposing hidden tool existence or metadata. The model-facing change is limited to
`tool_search` results and the provider `tools` array.

### Security and authorization

- No change to ToolBroker, permissions, sandbox, parent ceiling, plan mode or backend
  availability. Activation never bypasses these and is always rechecked against the current
  surface.
- Preserve `McpExposurePolicy` hidden-server/raw-wrapper behavior; only filtered,
  policy-allowed MCP definitions enter the discovery view. Do not expose server transport,
  command, args, environment, auth or raw config.
- Treat MCP descriptions/schemas as untrusted data: bound/truncate descriptions as native
  discovery does, preserve JSON schema integrity for callability, and never execute text from
  metadata. Hidden/denied results must be indistinguishable from unknown to avoid an
  existence oracle.
- Do not log secrets or full MCP tool schemas in diagnostics/receipts; existing secret-free
  logging rules apply.

### Documentation and static guards

- Update `architecture/agent-tool-surface.md` (MCP tools, discovery view, exact-lookup
  activation, provider-independent serialization, ordering/cache identity and invariants)
  and `architecture/tool.md` (two-stage `tool_search` now covers policy-allowed MCP
  tools and local activation; authority remains separate).
- Update `.opencode/skills/agent/SKILL.md` and
  `.opencode/skills/mcp-plugin/SKILL.md` with concise path/symbol guidance and fresh
  `## Source verification`; update `docs/tools.md` user guidance if discovery/activation
  behavior is described there.
- Do not hand-edit `architecture/tool-catalog.md`. This milestone adds no native tool and
  changes no native schema; if that unexpectedly changes, regenerate only via
  `CODEGG_UPDATE_TOOL_CATALOG=1 cargo test --test tool_catalog` and document why.
- Run `python3 scripts/check_first_party_skills.py` when skills change and preserve the
  minimal comment style/comment-budget ratchet (re-bank only via sanctioned script).

## 7. Ordered work packages

### Work package A — Merged query-time discovery view

Intent:

Let `tool_search` search policy-allowed native and MCP metadata through one bounded,
non-authoritative view.

Required changes:

- Feed bounded MCP metadata from the current policy-filtered definitions into the discovery
  source without registering MCP tools in the native callable registry.
- Apply current allow-list/hidden/exposure/plan/ceiling filtering at query time for native
  and MCP entries; keep search thresholds, pagination, descriptor format and output bounds;
  ensure broad/summary/browse/task-group paths also obey policy.
- Ensure denied/hidden names behave exactly like unknown names.

Acceptance evidence:

Unit tests cover mixed discovery, MCP policy filtering, hidden-server exclusion,
interchangeable unknown/denied results, query bounds/pagination and unchanged native search
behavior.

### Work package B — Exact schema activation and session lifecycle

Intent:

Activate deferred tools only from exact schema lookups and keep that activation truthful
across authority changes.

Required changes:

- Add session-local active/pending state and exact `name` + `detail=schema` activation in
  the `ToolSearchTool` request flow; reject unknown/denied names without side effects.
- Apply pending activations deterministically on the next request, preserve existing active
  order, sort new batch by canonical name, prune revoked/removed tools, and require fresh
  lookup after re-allow.
- Test session isolation, concurrent lookup ordering and restart-empty semantics.

Acceptance evidence:

Tests prove broad/summary/browse/advisor lookups never activate; exact allowed lookup does;
activation affects the next request, persists while allowed, drops on revocation, does not
resurrect on re-allow and is isolated per session.

### Work package C — Provider-independent serialization, ordering and cache identity

Intent:

Send only immediate + activated tools on providers without native deferral while preserving
native behavior, config semantics, aliases and cache correctness.

Required changes:

- Apply palette/exposure projection to native+MCP definitions consistently; keep
  `ResolvedToolSurface` authority filters intact.
- Implement the three branch behaviors (deferral disabled, native deferral provider,
  non-native local disclosure), preserve `always_loaded`/role-immediate/required/advisor-
  promoted tools and enforce limits; never send `defer_loading` to non-native providers.
- Add activation/surface revision to tool cache identity (or invalidate safely), preserve
  deterministic ordering and canonical-to-wire aliasing, and fail closed on collisions.
- Keep advisor ranking/promotion unchanged; keep discovery source updated with the full
  allowed surface.

Acceptance evidence:

Request-preparation tests cover every branch, config rollback, `max_initial_tools`,
provider limit, advisor promotion, plan/deny/ceiling/disabled filtering, deterministic
ordering, alias mapping/collisions and cache invalidation on activation/revocation.

### Work package D — Paired qualification, docs and closure

Intent:

Prove no quality degradation and a measured token reduction for the progressive disclosure
change, then document and close.

Required changes:

- Use EFF002's pre-registration/validator and frozen baseline (or add a matching authorized
  pre-registration/baseline if suite/route/settings differ). The suite must exercise a
  representative policy-allowed MCP surface or other deferred tools whose definitions are
  omitted on non-native providers; otherwise token impact is unmeasured.
- Obtain fresh explicit authorization and admitted budget for the candidate arm, run the
  exact frozen command verbatim, record measured token/correctness/control/advisory-duration
  values and verdict. If no token criterion improves, correctness regresses or metrics are
  unavailable, do not close.
- Update docs/skills with current source verification and write closure evidence.

Acceptance evidence:

Closure links the EFF002 pre-registration/baseline/candidate ledger identities and shows the
predeclared token criterion improved with correctness/protected controls intact and fresh
authorization recorded.

## 8. Failure, cancellation, restart, and contention semantics

- **No durable state:** daemon/session restart starts with an empty activation set; allowed
  deferred tools remain discoverable through `tool_search` and must be looked up again.
  Existing transcript/history remains; no stale activation is replayed.
- **Revocation/removal:** when permission version, plan mode, agent ceiling, backend
  availability or MCP surface revision changes, request preparation prunes activations and
  omits the tool; a later re-allow does not restore the old activation. If a server
  disconnects, its tools disappear from discovery and requests; reconnection permits a fresh
  lookup.
- **Lookup/request failure:** unknown/denied queries and malformed schemas record nothing.
  A failed request or cancellation cannot corrupt the pending batch; a tool already
  activated by a successful exact lookup may remain active for the next request while still
  allowed. Request serialization goes through `ResolvedToolSurface`; alias collision fails
  closed rather than emitting duplicates.
- **Concurrency:** same-session concurrent exact lookups deduplicate by canonical name and
  apply sorted; concurrent sessions have independent state. Request preparation synchronizes
  reads of the active set; no process-global lock or shared cross-session list is introduced.
- **Limits:** if immediate+activated definitions would exceed a declared provider limit or
  cannot fit admission constraints, preserve required/immediate tools and report/decline the
  activation rather than sending an over-limit or authority-changed request.

## 9. Compatibility and migration

- No protocol, storage, config schema or generated tool-catalog migration. Existing
  `tool_deferral` keys/semantics remain; no new config key is introduced.
- Existing native providers keep native `defer_loading` wire behavior; only MCP tools gain
  the existing palette projection under that same policy.
- Non-native providers change from all-authorized-immediate to immediate+activated only
  when deferral is enabled. `tool_deferral.defer_loading = false` is the documented
  rollback restoring all-authorized-immediate behavior with unsupported flags stripped.
- MCP tool names and alias maps remain unchanged; prior native `tool_search` results and
  bounds remain compatible, with policy-allowed MCP entries added.
- Session activation is intentionally ephemeral: old sessions/restarts require a fresh
  lookup, which is compatible with discovery as a capability rather than a grant.

## 10. Required tests

### Focused unit tests

- **Discovery:** merged view includes policy-allowed native+MCP tools; hides/omits denied,
  hidden, disabled, plan-excluded, parent-ceiling-excluded, backend-unavailable and
  hidden-server MCP tools; unknown and denied results are indistinguishable; descriptions
  bounded; schemas returned only on exact schema detail; browse/task-group results respect
  policy and bounds; native ranking/results unchanged.
- **Activation trigger:** exact `name` + `detail=schema` activates an allowed deferred tool;
  summary, name-only, broad query, empty/browse, paginated and advisor paths do not; unknown
  or denied exact lookups do not mutate state.
- **Lifecycle:** activation applies on next request; persists across later requests while
  allowed; revoked/removed tool is omitted next request and later re-allow requires a fresh
  lookup; two sessions isolated; restart/new session starts empty; concurrent same-session
  exact lookups dedupe deterministically.
- **Request preparation:** non-native provider sends immediate + activated only with no
  `defer_loading`; unactivated native and MCP deferred tools omitted; `tool_search` remains
  immediate and can discover them; `deferral_enabled=false` sends all authorized immediate;
  native provider keeps existing deferred flags/behavior; MCP tools obey palette/projection
  and disabled filters; `always_loaded`, role-immediate, required, advisor-promoted tools
  stay immediate; `max_initial_tools` and provider max limits respected; plan/deny/ceiling/
  unavailable filters remove before discovery and serialization.
- **Ordering/aliases/cache:** existing immediate/active order preserved; same-batch new
  activations sorted by canonical name; no duplicates; wire names via
  `canonical_to_wire`; collisions fail closed; cache identity invalidates on activation,
  revocation, permission/MCP revision, plan mode or deferral config; stale cache cannot
  resurrect a tool.
- **Metadata/privacy:** MCP metadata exposes only bounded descriptive fields/input schema;
  no server config/env/credentials; hidden server does not leak via results or diagnostics.

### Integration tests

- Use an existing loopback/in-process MCP test fixture to list a policy-allowed MCP tool, find
  it via `tool_search`, exact-lookup its schema, build the next request on a provider
  without native `defer_loading`, assert the definition is now present without the flag and
  executes through the existing broker/permission path; assert a broad query left it absent.
- Verify a deferred native tool and an MCP tool share the same activation/ordering path on a
  non-native provider; verify switching back to `defer_loading=false` restores the full
  authorized list.
- Verify a hidden/denied MCP tool is absent from search, browse, task groups and requests;
  revoke permission between lookup and next request and observe omission.

### Restart and recovery tests

- After session/daemon restart, no deferred tools are active; discovery works and a fresh
  exact lookup re-activates. A disconnected MCP server removes its tools; reconnect makes
  them discoverable again without stale activation.
- Cache reconstruction after restart never includes an activation not derivable from the
  current allowed surface.

### Contention and cancellation tests

- Concurrent exact lookups in one session produce one deduplicated activation in stable
  sorted order; concurrent requests on two sessions do not share active tools.
- Denied/failed/cancelled lookup records nothing; a successful lookup followed by
  cancellation leaves a consistent state for the next request; no partial tool list or cache
  corruption occurs.

### Security and negative tests

- Hidden/denied/plan/ceiling MCP tools cannot be enumerated or distinguished from unknown
  through search, schema lookup, pagination, browse or error text.
- MCP metadata containing credential-like strings, command/env details or hostile
  descriptions does not leak server configuration or alter tool execution; schemas remain
  data bounded by existing output/projection rules.
- Alias collisions fail closed; non-native providers never receive `defer_loading`; provider
  limit overflow never emits an over-limit tool array.

### Migration and compatibility tests

- Native provider request snapshots for existing tools remain compatible (no deferral
  regression); `tool_deferral.defer_loading=false` fixture matches pre-change
  all-immediate output; existing config schema/fixtures unchanged; generated tool catalog
  matches without regeneration.

## 11. Required verification commands

Run from the repository root after implementation. Record every command and actual result;
never claim an unrun command or substitute a fixture for live qualification.

```bash
cargo test -p codegg --lib tool::tool_search
cargo test -p codegg --lib tool::catalog
cargo test -p codegg --lib agent::request_preparation
cargo test -p codegg --lib agent::tool_surface
cargo test -p codegg --lib mcp::
cargo test -p codegg --test tool_catalog
cargo test -p codegg --test tool_surface_minimization -- --test-threads=1
cargo fmt --all -- --check
python3 scripts/check_tool_broker_boundary.py
python3 scripts/check_first_party_skills.py
scripts/verify.sh scoped
```

Live qualification is required for closure: use the exact command frozen in the EFF002
pre-registration for this experiment (copied verbatim into the execution record), under
fresh explicit authorization and an admitted budget. Record measured token/correctness/
protected-control/advisory-duration values and verdict. Do not run live commands from
offline tests.

## 12. Documentation updates

- `architecture/agent-tool-surface.md`: update MCP Tools and discovery sections for the
  merged query-time view, exact-lookup activation, session lifecycle, provider-independent
  serialization, ordering/cache identity, limits and unchanged authority.
- `architecture/tool.md`: update the progressive discovery/two-stage `tool_search`
  explanation for MCP coverage and local activation; keep the registration/advertisement/
  discovery/invocation distinction and broker authority explicit.
- `.opencode/skills/agent/SKILL.md` and `.opencode/skills/mcp-plugin/SKILL.md`: update
  concise module guidance with path/symbol citations and a fresh dated
  `## Source verification`.
- `docs/tools.md`: document that `tool_search` covers policy-allowed MCP tools and that
  exact schema lookup may make a deferred tool available on the next request; add a current
  `## Source verification`; link docs/MCP.md where appropriate without duplicating its
  transport/config contract.
- Do not hand-edit generated `architecture/tool-catalog.md` or add generated assets.

## 13. Acceptance criteria

Externally observable or contract-level statements:

1. `tool_search` returns policy-allowed native and MCP tools through one bounded,
   query-time-filtered view; hidden/denied/blocked tools are indistinguishable from unknown
   and never enter activation or requests.
2. Only successful exact `name` + `detail=schema` lookup activates a deferred tool; broad/
   summary/browse/task-group/advisor paths never do.
3. Activation is session-local in memory, applies to the next request, persists while
   allowed, re-resolves against current authority every request, is dropped on revocation
   and requires a fresh lookup after re-allow; restart starts empty.
4. Providers with native deferral keep their existing behavior (with MCP tools obeying the
   same palette/exposure policy); providers without it receive only immediate plus activated
   tools, never a `defer_loading` field, with required/immediate tools, `always_loaded`,
   role-immediate, advisor promotion, `max_initial_tools` and provider limits respected.
5. `tool_deferral.defer_loading = false` restores all-authorized-immediate behavior.
6. Ordering is deterministic (existing immediate/active order, new batch sorted canonical),
   wire aliases come from `ResolvedToolSurface`, collisions fail closed, and activation/
   revocation invalidates tool-definition cache identity.
7. MCP metadata is bounded and secret-free; no server command/env/credentials or hidden-server
   existence leaks.
8. Fresh-authorized EFF002 paired measurement shows the predeclared token criterion improved
   with correctness and protected controls holding, measured numbers recorded, duration
   advisory; otherwise the milestone does not close.
9. §11 commands pass or failures are accurately reported; docs/skills have current source
   verification.

## 14. Stop conditions

The agent must stop and report rather than improvise when:

- EFF002 is not closed with frozen pre-registration/baseline, or the candidate measurement
  lacks fresh explicit authorization/budget;
- EFF003's request-assembly/cache-stable ordering interface is not fixed and concurrent edits
  would conflict;
- satisfying discovery/activation requires durable state, a protocol/config-schema change,
  new config authority or a shared cross-session catalog;
- authority preservation requires weakening `ResolvedToolSurface`, ToolBroker, permission,
  plan-mode, ceiling or MCP exposure filtering;
- a provider would receive `defer_loading` without declaring support, or limits would be
  exceeded;
- metadata handling would expose server configuration/credentials or cannot be bounded;
- scope expands into learned advisor ranking/promotion, MCP transport/auth, native tool
  declarations or prompt-cache layout;
- paired measurement shows a correctness/protected-control regression, no measured token
  improvement or unavailable required metrics—do not close.

## 15. Closure evidence required

The closure record must live at
`plans/closure/harness-token-efficiency-and-latency-corrective/004-status.md` and contain:

- a requirement-to-evidence matrix covering §13, including native and non-native branches;
- exact changed files and confirmation that ToolBroker/permissions/MCP exposure/native wire
  semantics and config schema are unchanged;
- evidence for MCP discovery, exact-lookup activation, session isolation, revocation/pruning,
  deterministic ordering/aliases and cache invalidation;
- tests showing broad/denied lookups never activate and hidden/denied MCP tools never leak;
- actual §11 command outputs and guard results, with any failures/unrun steps stated;
- EFF002 pre-registration/baseline/candidate validation record and ledger identities, fresh
  authorization/budget references, exact frozen command and measured token/correctness/
  protected-control/advisory-duration results; if measurement failed or no gain exists, the
  honest non-closure/blocked disposition;
- documentation/skill updates with dated source verification;
- unresolved findings and roadmap/registry disposition;
- dated `## Source verification`.

## 16. Handoff notes

- Do not start until EFF002 closes and EFF003's request-layout ordering interface is closed
  or frozen. Re-check current source and EFF002's baseline identities before editing.
- Keep `ResolvedToolSurface` as the single provider-facing authority; discovery is a view.
  Do not register MCP tools into `ToolCatalog` just to make search work and do not build a
  second permission or broker path.
- Preserve native deferral behavior and the exact `tool_deferral` config semantics; test
  both native and non-native branches and the `defer_loading=false` rollback.
- Keep activation memory-only and session-owned; do not add persistence, global maps or
  cross-session sharing. Watch in-flight cached `tool_def_cache` entries so activation
  changes appear on the very next request.
- Treat all MCP names/descriptions/schemas as untrusted data; never log or expose server
  config/credentials. Use existing loopback test fixtures rather than external MCP servers.
- Coordinate ordering with EFF003 and keep comments minimal; preserve user changes and
  historical closure/validation records.

## Source verification

**2026-12-23** — planned read-only against baseline
`923d39792a225466b3bba12f9009cfff4363a374`: checked
`src/tool/tool_search.rs` (`ToolSearchTool`, `policy_allows`, `deferred_by_task`,
schema lookup), `src/tool/catalog.rs` (`ToolMetadata`, `ToolCatalog`),
`src/agent/request_preparation.rs` (`apply_tool_exposure_filter`,
`list_filtered_tools`, deferral partition, `strip_unsupported_defer_flags`,
`tool_def_cache`), `src/agent/tool_surface.rs` (`ResolvedToolSurface`,
`resolve_with_categories`, alias maps/collisions), `src/mcp/mod.rs`
(`McpExposurePolicy`, `list_filtered_tools`), `crates/codegg-config/src/schema.rs`
(`ToolDeferralConfig`), `architecture/agent-tool-surface.md`, `architecture/tool.md`,
`docs/tools.md`, and the named skills. No Cargo, build, test, verify, formatting or live
provider command was run for this planning pass.

**2026-12-24** — closure disposition recorded in
`plans/closure/harness-token-efficiency-and-latency-corrective/004-status.md`; offline
discovery, activation and serialization verified in the working tree, with live paired
qualification recorded as blocked. No live provider or candidate command was run.
