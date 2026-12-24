# Harness Token Efficiency and Latency Corrective Roadmap

Status: blocked (EFF001 closed; EFF002–EFF004 offline implementation complete and blocked on fresh explicit live authorization, admitted budget, and live evidence)

Repository baseline reviewed: `923d39792a225466b3bba12f9009cfff4363a374`

Long-term references:

- `plans/000-long-term-specification.md#46-progressive-disclosure`
- `plans/000-long-term-specification.md#47-correctness-before-transparent-magic`
- `plans/000-long-term-specification.md#24-protocol-and-storage-requirements`
- `plans/000-long-term-specification.md#26-reliability-and-recovery`
- `plans/000-long-term-specification.md#29-system-invariants`
- `plans/001-terminology-and-domain-model.md#6-session-and-interaction-terms`
- `plans/002-long-term-roadmap.md`
- `plans/003-planning-process.md`

Related ADRs:

- `plans/adrs/ADR-0009-local-tool-advisor-boundaries.md` — controlling for learned tool
  selection; not reopened or amended here.
- `plans/adrs/ADR-0003-long-horizon-work-state-and-context-epochs.md` — bound for durable
  work state and context epochs; not reopened or amended here.
- No new ADR is required for EFF001 or EFF002. EFF003 and EFF004 are bounded to internal
  request/provider capabilities with no persisted schema, protocol, or config-authority
  change. If implementation requires shared `eggpool-wire` ownership changes, a persisted
  schema, or durable/protocol activation authority, the milestone stops and registers an
  ADR first.

Predecessor work (closed; **not reopened** by this line):

- `plans/subsystems/coding-agent-tool-surface-corrective-roadmap.md` — M001–M007 closed;
  closure records `plans/closure/coding-agent-tool-surface-corrective/001-status.md`
  through `007-status.md`.
- `plans/subsystems/context-continuity-compaction-roadmap.md` — M001–M004 closed;
  closure records `plans/closure/context-continuity-compaction/001-status.md` through
  `004-status.md`; post-closure corrective C001 closed at
  `plans/closure/context-continuity-compaction-post-closure-corrective/001-status.md`.
- `plans/subsystems/harness-practice-adoption-roadmap.md` — M001–M007 closed; closure
  records `plans/closure/harness-practice-adoption/001-status.md` through
  `007-status.md`.
- `plans/subsystems/tool-programs-roadmap.md` — closure records
  `plans/closure/tool-programs/001-status.md` through `020-status.md`.

Neighbouring work that this line does **not** reopen or absorb:

- `plans/subsystems/tool-selection-advisor-post-closure-corrective-addendum.md` — owns
  learned advisor ranking, contextual model work and proactive promotion. EFF004 uses
  deterministic code lookup only and preserves the existing advisor promotion interface.
- `plans/subsystems/harness-lab-self-improvement-resumption-roadmap.md` — owns the
  existing Harness Lab self-improvement line, its ledgers and its consumed authorizations.
  EFF002 extends `dev/harness_lab` with an efficiency pre-registration/comparison contract
  and must obtain fresh authorization of its own; it must not revive, reuse or reinterpret
  any self-improvement authorization.
- `plans/subsystems/harness-practice-adoption-roadmap.md` — closed; its refusal of a
  wall-clock benchmark gate remains intact, and this line keeps duration advisory.

## 1. Purpose and ownership boundary

This corrective line owns four bounded improvements identified by a harness research pass
over read paging, efficiency measurement, provider prompt-cache use, and tool definition
disclosure:

1. **EFF001 — truthful read continuation.** The `read` tool advertises only line paging,
   but its truncation text can point at a nonexistent byte parameter or at an offset that
   skips omitted content or lies past end-of-file.
2. **EFF002 — efficiency measurement infrastructure.** `dev/harness_lab` has paired
   ledgers, optional usage fields and a correctness-first score contract, but it has no
   versioned pre-registration for a token-efficiency comparison and no accepting token
   efficiency criterion over recorded ledger rows.
3. **EFF003 — provider prompt-cache capability and request layout.** Provider capabilities
   carry no prompt-cache mode, the canonical wire conversion clears cache markers, and the
   compiler flattens volatile runtime context into the system text, so a stable prefix
   cannot be deliberately cached and cache-write usage is dropped.
4. **EFF004 — provider-independent progressive tool disclosure.** MCP tools bypass palette
   projection and are absent from `tool_search`'s catalog, while providers without native
   `defer_loading` receive every authorized tool definition in every request.

**Ownership boundary.** This line owns those four corrections and the
implementation plans under `plans/implementation/harness-token-efficiency-and-latency-corrective/`.
It consumes the existing tool authority chain (`ToolRegistry`, `ToolCatalog`,
`ResolvedToolSurface`, `ToolBroker`, permission policy), `PromptCompiler`, provider
adapter capabilities and the shared wire bridge, and the development-only Harness Lab
scoring/ledger/authorization machinery.

It does **not** own:

- the learned tool-selection advisor, proactive promotion or any model-ranked disclosure
  (owned by the tool-selection-advisor line and ADR-0009);
- context compaction or continuation semantics (owned by the context-continuity line);
- the context packer's active mode, which remains disabled and observation-only;
- Tool Program prompt guidance or execution semantics (owned by the tool-programs line);
- LSP, Git or security evidence collection and formatting;
- provider endpoints, credentials, authentication or a new provider adapter;
- frontend/TUI presentation, durable cache storage, or a production measurement protocol;
- a latency acceptance gate: duration remains advisory throughout this line.

## 2. Work classification

### Invariants

- **Correctness before efficiency.** No change may reduce output quality, weaken authority,
  alter permission outcomes, bypass `ToolBroker`, or change existing config semantics.
- **Measured, paired acceptance.** Every efficiency claim requires a paired,
  verifier-scored measurement under a frozen pre-registration with correctness and protected
  controls holding. Duration stays advisory. Missing or unreported metrics are unavailable,
  never zero; an incomplete pair is refused, and a deterministic fixture cannot substitute
  for live verifier-scored evidence.
- **One tool authority.** `ResolvedToolSurface` remains the provider-facing authority;
  discovery and activation advertise only what that authority already permits and never
  grant callability.
- **Truthful read contract.** Line paging remains the only `read` continuation contract:
  new line/byte parameters are not added, and no emitted hint names a parameter outside the
  declared schema.
- **Conservative provider compatibility.** An adapter must not be assumed to support prompt
  caching from its name or model string; unknown or unverified adapters keep today's wire
  behavior. Relay and compatible-provider routes default to no prompt-cache mode.
- **Content preservation.** Prompt content appears exactly once and in the same semantic
  order; caching rearranges where volatile blocks sit in the request, never what they say or
  which authority applies.
- **No durable activation.** Tool activation is per-session in memory only and is
  re-resolved against current authority on every request; no storage or protocol schema
  changes in this line.

### Capabilities

- The agent receives only actionable read continuation hints and never loops on a hint
  naming an undeclared byte parameter.
- An operator or maintainer can pre-register a paired efficiency experiment, obtain an
  authorized baseline, and get a correctness-gated token-efficiency verdict with measured
  values and explicit unavailable metrics.
- A verified provider route can cache a stable tools/system prefix while volatile runtime
  context changes after the cache boundary; cache-write usage is either reported as a real
  count or marked unavailable.
- Policy-allowed MCP tools participate in `tool_search` exactly like native deferred
  tools, and providers without native `defer_loading` receive only immediate plus
  explicitly looked-up tools.

### Infrastructure

- Versioned pre-registration manifest/validator and a paired token-efficiency comparison
  built on the existing Harness Lab ledger, scoring and budget/authorization gates.
- An adapter-owned prompt-cache mode enum with wire-capture evidence requirements, plus a
  provider-neutral prompt layout seam exposing cache-eligible blocks separately from the
  volatile suffix.
- A query-time merged discovery view over native and MCP metadata, a session-local
  activation set keyed by canonical name, deterministic ordering/alias preservation, and
  cache-identity coverage for activation changes.

### Polish

- Operator-facing diagnostics and receipts that state what was measured, what was
  unavailable and which identities/digests were compared.
- Clear user documentation of read truncation limits and MCP discovery/activation behavior.

## 3. Non-goals

- Adding byte offsets, byte limits or any new parameter to `read`; changing the byte
  budget, line default, sanitization or success projection budget to make hints fit.
- Activating `context_packer` active mode, changing compaction, or offloading compaction
  checkpoints to a different model.
- New provider integrations or authentication behavior; inferring cache support from model
  names; turning prompt caching on for unknown gateways or compatible endpoints.
- Changing the default Harness Lab score contract v2, weakening protected controls, making
  duration accepting, or accepting a candidate on a deterministic fixture.
- Reopening or rewriting closed roadmaps, plans, closure records or consumed live
  authorizations.
- Durable tool activation, cross-session activation sharing, MCP protocol changes, new MCP
  exposure config keys, or MCP server/credential management changes.
- Learned or model-ranked tool selection, proactive advisor promotion, or automatic
  activation from descriptions or prompt wording.
- A latency benchmark gate; latency may be measured and reported but never decides
  acceptance in this line.

## 4. Current state

Baseline `923d39792a225466b3bba12f9009cfff4363a374`. All facts below were read from the
working tree at that baseline; no production command or test was run for this planning pass.

### 4.1 Read continuation

- `ReadTool::parameters` in `src/tool/read.rs` declares only `path`, `offset` (a
  1-indexed line) and `limit`. There is no byte-selection parameter.
- `ReadTool::execute` defaults `limit` to 300 lines, sanitizes lines and appends a line
  continuation naming `offset={end + 1}` when `total_lines > end`. It then applies
  `INLINE_BYTE_BUDGET` (7500 bytes) as a head-and-tail cut.
- After that byte cut, the truncation text still emits `use offset={end + 1}`. When the
  selected window ended at end-of-file this points past EOF; when the cut omitted the middle
  of the selected window it can skip the omitted lines. A single-line over-budget branch also
  emits `byte_offset` and `offset_bytes`, neither of which exists in the tool schema.
- The existing unit test `single_line_over_budget_carries_byte_anchored_hint` asserts that
  the output contains `byte_offset` rather than checking schema agreement or a valid
  follow-up read.

**Why existing verification missed it.** Read tests assert output substrings and selected
line content; none validates that every emitted `offset` target lies in `1..=total_lines`
and advances through omitted content, and the single-line test encodes the false byte
contract instead of rejecting it. The schema is tested separately from the truncation text,
so the two can disagree without failing a test.

### 4.2 Efficiency measurement

- `dev/harness_lab/scoring.py` implements versioned contract v2. Its default contract
  accepts only a `correctness.pass_rate` improvement; `reliability.success_rate` and
  `efficiency.duration_ms` are advisory, and `control.no_regression` is a protected
  guard. Missing measurements produce `insufficient_evidence`, never zero.
- `dev/harness_lab/ledger.py` records immutable per-trial rows with optional input,
  output, cached and reasoning token counts and a named `usage_unavailable` reason when a
  count is absent. Its `compare` pair checks frozen suite digest, group/case identity and
  subject identity, and refuses incomplete pairs, but it does not score token criteria for
  acceptance and does not bind a pre-registration manifest.
- `dev/harness_lab/improve.py` maps recorded trials to the four default observations.
  `dev/harness_lab/autonomy_run.py` scores recorded autonomy runs against the default
  contract. Neither provides a pre-registration validator or a token-efficiency acceptance
  profile over paired ledger rows.
- Existing live authorization gates are owned by `budget.py` and
  `campaign_authorization.py`; the Harness Lab self-improvement line records that its live
  authorizations are exhausted and must not be reused.

**Why existing verification missed it.** Harness Lab tests verify the default
correctness-fix contract and ledger mechanics, and some acceptance flows can declare a
different contract in memory, but there is no versioned pre-registration artifact binding a
frozen suite/verifier, route, settings, repeats, budget/authorization and token acceptance
criteria, and no paired comparator that refuses mismatched identities while accepting only a
token criterion with correctness/protected controls intact. Correctness-first testing had no
reason to exercise token acceptance; efficiency-only acceptance is intentionally rejected by
the default v2 contract.

### 4.3 Provider prompt caching

- `ProviderCapabilities` in `crates/codegg-providers/src/provider_core.rs` has no
  cache-mode field. `ProviderCapabilities::for_provider` enables native tool deferral for
  `anthropic` and returns conservative defaults for unknown or compatible providers.
- `canonical_request` in `crates/codegg-providers/src/wire.rs` sets
  `CanonicalTool.cache_control = None` and the content conversion clears
  `cache_control` and `prompt_cache_breakpoint`. The shared canonical usage type can carry
  cache-creation/cache-write counters, and raw-wire tests mention them, but `token_usage`
  maps only `cached_tokens`; cache-write usage is discarded.
- `PromptCompiler::compile` in `src/agent/prompt.rs` produces typed `PromptBlock` values
  with a `CacheClass` (`StablePrefix`, `SlowChanging`, `Volatile`, `NeverCache`) and
  content hashes, but `flatten_prompt_blocks` joins every block into one string.
  `src/agent/turn_runtime.rs` assigns that flattened text to `ChatRequest.system`.
- Runtime blocks include session scratch/capability contracts, memory summary, active-goal
  and continuation state, security/research evidence, LSP context, Git context, plan-mode
  and control instructions. Because all are flattened into the system string, slow-changing
  and volatile evidence changes the system prefix; a stable tools/system prefix cannot be
  preserved across requests.
- `crates/codegg-core/src/model_profile/policy.rs` already provides
  `supports_late_system_messages`, `prefers_user_control_messages`,
  `should_avoid_late_system_messages` and `push_control_instruction`; request layout must
  obey those profile decisions rather than guessing a role.
- `src/context/usage_normalize.rs` exposes input, optional cached-input and output counts;
  a missing cached count is `None` and a reported zero is `Some(0)`. There is no optional
  cache-write count.
- `architecture/cache-aware-context.md` records that the packer is observation-only and
  active mode is disabled; this line does not activate it.

**Why existing verification missed it.** Prompt tests assert block ordering, fingerprints
and flattened text, not how those blocks map onto a provider request boundary across two
turns. Provider tests cover deferral flags and wire semantics but not preservation or
emission of cache markers for an opted-in adapter. Usage tests cover missing versus reported
cached tokens but not cache-write counters. No test builds consecutive requests with changing
Git/LSP evidence and asserts that the stable prefix is byte-identical while the volatile
content sits after the cache boundary.

### 4.4 Progressive tool disclosure and MCP

- `ToolCatalog` in `src/tool/catalog.rs` stores metadata for registered native tools;
  MCP tools are not registered there. `ToolSearchTool` in `src/tool/tool_search.rs` holds
  an `Arc<ToolCatalog>` and an `available_tools` allow-list; its `policy_allows` applies
  hidden-tool and allow-list checks. Exact `name` plus `detail=schema` returns a schema
  from the catalog but has no activation side effect.
- In `src/agent/request_preparation.rs`, MCP definitions come from
  `mcp.list_filtered_tools(&policy)`, receive `defer_loading = Some(true)` only when
  `catalog.is_deferred(&t.name)` matches a native catalog name, and are appended after
  `apply_tool_exposure_filter` runs on native definitions. They therefore bypass palette
  projection, and MCP names are not present in the native discovery catalog.
- `ResolvedToolSurface::resolve_with_categories` in `src/agent/tool_surface.rs` resolves
  the combined native and MCP definitions into the authoritative tools, capability set,
  omissions and canonical/wire alias maps; alias collisions fail closed.
- When deferral is disabled or the provider lacks native `defer_loading`,
  `strip_unsupported_defer_flags` sends every authorized definition immediately with the
  flag cleared. `tool_def_cache` identity includes MCP surface revision, permission
  version, contextual revision and deferral config, but there is no per-session activation
  set to invalidate it.

**Why existing verification missed it.** Tests exercise native catalog discovery and
deferral, MCP exposure filtering, and unsupported-endpoint flag stripping separately. None
drives the cross-product: an allowed MCP tool appears in discovery, an exact schema lookup
activates it for the next request on a provider without native deferral, a broad query does
not activate it, and revocation removes it. The MCP pipeline append point and the native
exposure filter were also tested independently, so bypassing palette projection was not
observed.

## 5. Target architecture

- **Read paging (EFF001).** `ReadTool` keeps its existing schema, default limit, byte
  budget, sanitization and projection path. After building the selected output and any
  head-and-tail cut, one continuation decision produces at most one truthful line hint:
  valid `offset` values only, no unproven progress, no past-EOF target, and no hint when
  line paging cannot reach omitted bytes.
- **Measurement infrastructure (EFF002).** `dev/harness_lab` gains a versioned
  pre-registration manifest and validator plus a paired efficiency comparator that reuses
  immutable ledger rows, expected-terminal resolution, protected-control classification and
  `scoring.score_candidate`. The default v2 contract is unchanged. A pre-registered
  efficiency contract may accept only on a token metric when correctness and protected
  controls do not regress; duration remains advisory and unmeasured metrics yield
  `insufficient_evidence`. Live baseline/candidate runs use fresh authorization and the
  existing budget gates; records and ledgers remain content-free.
- **Provider prompt caching (EFF003).** `ProviderCapabilities` carries an adapter-owned
  prompt-cache mode (`None`, `AutomaticPrefix`, `ExplicitBreakpoints`; or equivalent)
  with conservative default `None`. Only adapters verified by wire capture opt in. The
  prompt compiler's cache-classed blocks become a provider-neutral request layout: stable
  prefix blocks stay together while slow/volatile/never-cache blocks are emitted after the
  cache boundary using the existing model-profile role policy. Existing canonical
  `cache_control` and `prompt_cache_breakpoint` fields carry explicit hints for opted-in
  adapters, in tools → system → messages order and within the adapter bound. Optional
  cache-write usage propagates as absent or a real count. The context packer stays
  observation-only.
- **Progressive disclosure (EFF004).** `tool_search` receives a query-time discovery view
  over native and policy-allowed MCP metadata; it never becomes an authority. Exact
  `name` plus `detail=schema` is the only trigger for a session-local in-memory
  activation set. On the next and later requests the activation set is re-resolved against
  the current surface: still-allowed tools are advertised, removed/denied tools are dropped
  and later re-allowed tools require a fresh lookup. Providers with native deferral keep
  their existing wire behavior; providers without it serialize only immediate plus
  activated tools with no `defer_loading` field. Ordering is deterministic and
  cache-friendly, wire aliases come from `ResolvedToolSurface`, and
  `tool_deferral.defer_loading = false` restores the existing all-immediate behavior.

## 6. Dependency graph

```text
EFF001 (read continuation, invariant)
    no dependency

EFF002 (pre-registration + paired baseline, infrastructure)
    no dependency; live baseline requires fresh explicit authorization and budget

    +--> EFF003 (prompt cache capability + request layout, capability)
    |        hard: EFF002
    |        live candidate measurement requires fresh explicit authorization and budget
    |
    +--> EFF004 (provider-independent progressive disclosure, capability)
             hard: EFF002
             interface: EFF003 request-assembly/cache-stable ordering contract
             live candidate measurement requires fresh explicit authorization and budget
```

- **Hard:** EFF003 and EFF004 cannot close without EFF002's frozen pre-registration and
  authorized baseline; neither may code its own parallel measurement path.
- **Interface:** EFF003 and EFF004 both touch request assembly. EFF004 consumes the stable
  ordering/layout interface established by EFF003; the two should be implemented
  sequentially or with an explicit interface freeze to avoid conflicting edits.
- **Operational:** every live measurement requires fresh explicit authorization and an
  admitted budget. Operational authorization absence blocks live evidence acquisition, not
  offline implementation work.

## 7. Milestones

### EFF001 — Truthful read pager continuation

Class: invariant

Objective:

Make `read` emit only truthful, actionable line-paging continuation under its existing
schema and byte budget.

Dependencies:

None. EFF001 is a correctness invariant independently testable without live evidence.

Deliverable boundary:

`plans/implementation/harness-token-efficiency-and-latency-corrective/001-read-pager-truthful-continuation.md`:
`src/tool/read.rs` continuation construction and tests, plus `docs/tools.md` user guidance.
No schema, budget, projection or protocol change.

User or operator value:

The agent can follow continuation hints without loops, skipped ranges or fake byte
parameters; fewer wasted reads and retries.

Exit conditions:

- `ReadTool::parameters` still declares only `path`, `offset` and `limit`.
- Every emitted `offset` hint is within the file and makes progress; no hint appears at EOF
  or when no line continuation is needed; single-line overflow states the line-paging limit
  without naming an undeclared field.
- Existing default limit, `INLINE_BYTE_BUDGET`, sanitization, non-UTF-8 error, image/PDF
  behavior and success projection budget are unchanged.
- Focused and integration tests pass; `docs/tools.md` documents the behavior.

Deferred work:

Byte-oriented read pagination or new parameters; changing the inline/projection budgets;
special handling for a huge single line within a multi-line file beyond a truthful
limitation message.

### EFF002 — Efficiency measurement pre-registration and paired baseline

Class: infrastructure

Objective:

Extend `dev/harness_lab` with a versioned pre-registration manifest/validator and paired
token-efficiency comparison, then record a fresh-authorized baseline receipt so EFF003 and
EFF004 can be judged against one frozen measurement contract.

Dependencies:

No hard implementation dependency. Fresh explicit live authorization and an admitted budget
are required for the baseline receipt; deterministic fixtures validate mechanics only and
cannot close this milestone.

Deliverable boundary:

`plans/implementation/harness-token-efficiency-and-latency-corrective/002-efficiency-measurement-preregistration-and-paired-baseline.md`:
development-only `dev/harness_lab` extensions, tests, README, content-free
pre-registration/baseline record under
`plans/validation/harness-token-efficiency-and-latency-corrective/`, and closure. No
production code change.

User or operator value:

A maintainer can pre-register an experiment and get a verifiable verdict that reports real
token movements, preserves correctness and protected controls, refuses incomplete or
unmeasured pairs, and keeps duration advisory.

Exit conditions:

- A versioned manifest freezes suite/verifier digests, route/model, request-affecting
  settings, repeats, budget/authorization reference and predeclared correctness/token
  criteria; the validator refuses invalid or mismatched manifest content.
- Paired comparison matches group/suite/case/repeat, refuses incomplete or mismatched
  pairs, reports measured values, keeps default contract v2 unchanged, accepts a token
  criterion only when correctness and protected controls hold, and returns
  `insufficient_evidence` for missing metrics.
- Deterministic fixture tests prove mechanics only and are marked non-campaign-eligible.
- An authorized baseline receipt and its ledger identity are recorded; if authorization is
  unavailable, the plan stops blocked rather than substituting a fixture or borrowing a
  Harness Lab self-improvement authorization.

Deferred work:

Latency-acceptance campaigns; autonomous optimization using the new efficiency profile;
new live runners or a replacement Harness Lab controller.

### EFF003 — Provider prompt-cache capability and request layout

Class: capability (carries internal provider/prompt infrastructure)

Objective:

Make prompt caching an explicit adapter capability and separate stable prompt content from
volatile runtime context so an opted-in provider can cache the tools/system prefix without
changing content, precedence or authority.

Dependencies:

Hard: EFF002 closed with a frozen pre-registration and authorized baseline. Interface:
EFF004 consumes the request-assembly/cache-stable ordering contract established here.

Deliverable boundary:

`plans/implementation/harness-token-efficiency-and-latency-corrective/003-provider-prompt-cache-capability-and-request-layout.md`:
provider capability/cache-mode declaration, optional cache-write usage normalization,
`PromptCompiler` block layout, request assembly/profile placement, wire hint mapping for
verified adapters, tests, documentation/skill updates, paired authorized measurement against
the EFF002 baseline, and closure. No context-packer activation, persisted schema or new
config key.

User or operator value:

Stable prompt/tools prefixes can hit provider prompt caches, reducing repeated input
processing and cost while volatile Git/LSP/memory/goal context remains current and appears
exactly once.

Exit conditions:

- Unknown/unverified adapters default to no cache mode and keep byte-compatible wire
  behavior; only adapters with recorded wire-capture evidence opt in.
- Stable-prefix blocks are identical across requests when only slow/volatile runtime context
  changes; slow/volatile/never-cache blocks are outside the cached prefix and obey existing
  model-profile role constraints.
- Explicit cache hints appear only on eligible content, in tools → system → messages order,
  within the adapter breakpoint bound; no hint appears on volatile or never-cache content.
- Optional cache-write usage preserves missing versus reported zero; no persisted schema
  change.
- Fresh-authorized paired measurement shows the predeclared token/cache criterion improves
  with correctness and protected controls holding; duration is reported advisory. If no
  gain or a regression appears, the milestone does not close.
- Documentation and matching skills are updated; tests and guards pass.

Deferred work:

Context packer active mode; compaction model offload; new provider adapters; durable cache
state or provider-specific cache administration.

### EFF004 — Provider-independent progressive tool disclosure

Class: capability (carries discovery/activation infrastructure)

Objective:

Bring policy-allowed MCP tools into the existing two-stage discovery contract, trigger
local activation only from exact `name` + `detail=schema` lookups, and serialize only
immediate plus activated tools on providers without native `defer_loading`.

Dependencies:

Hard: EFF002 closed. Interface: EFF003 request-assembly ordering/layout contract.
Operational: fresh authorization and budget for the paired live candidate measurement.

Deliverable boundary:

`plans/implementation/harness-token-efficiency-and-latency-corrective/004-provider-independent-progressive-tool-disclosure.md`:
merged query-time native/MCP discovery view, session-local activation state, request
preparation partition/serialization, cache-identity/ordering/alias preservation, tests,
documentation/skill updates, paired authorized measurement and closure.

User or operator value:

Large or numerous MCP tool schemas no longer consume every request on providers without
native deferral, while the model can deterministically discover and activate them on demand
with unchanged permissions and MCP exposure policy.

Exit conditions:

- Policy-allowed MCP tools appear in `tool_search` results and exact schema lookups;
  hidden/denied/blocked tools remain indistinguishable from unknown.
- Only exact `name` + `detail=schema` activates a deferred tool; broad queries, browsing
  and advisor paths never activate.
- Activation is per-session, in memory, effective on the next request and re-resolved on
  every request; revocation drops it and re-allow requires a fresh lookup.
- Native-deferral providers retain existing wire behavior; providers without it receive
  only immediate plus activated tools without `defer_loading`; required tools,
  `always_loaded`, `max_initial_tools`, advisor promotion and provider limits remain
  respected.
- Ordering and wire aliases are deterministic; collisions fail closed; activation changes
  invalidate the tool-definition cache.
- `tool_deferral.defer_loading = false` restores all-authorized-tools-immediate behavior.
- Fresh-authorized paired measurement shows the predeclared token criterion improves with
  correctness and protected controls holding; duration remains advisory. Otherwise the
  milestone does not close.
- Tests, guards, documentation and matching skills are updated.

Deferred work:

Learned advisor proactive promotion/ranking (owned by the tool-selection-advisor line);
durable or cross-session activation; new MCP exposure configuration keys; MCP protocol or
broker changes.

## 8. Cross-cutting requirements

### Storage and migration

No production storage, migration or persisted schema change is allowed in EFF001–EFF004.
EFF002 writes development-only content-free pre-registration/baseline records and ledger
rows. EFF004 activation is in-memory per session. EFF003 cache-write usage is optional
in-memory/request usage data; if persisting it requires a schema change, stop for an ADR.

### Protocol and compatibility

- No external protocol or config-key change. EFF001 keeps the `read` schema exact.
- EFF003 keeps unknown adapters' wire output unchanged and preserves existing model-profile
  placement flags; no cache mode is inferred from model ids.
- EFF004 keeps existing `tool_deferral` keys and native `defer_loading` behavior; only
  provider serialization for providers without native deferral changes, with rollback via
  `tool_deferral.defer_loading = false`.
- Alias maps from `ResolvedToolSurface` are preserved; ambiguity or collision fails closed.

### Security and authorization

- `ResolvedToolSurface`, `ToolBroker` and permission policy remain the only execution
  authority. Discovery, activation and caching never make a denied/plan-excluded/
  parent-ceiling-excluded tool callable.
- Hidden or denied MCP tools are indistinguishable from unknown; MCP exposure policy,
  wrappers and server hiding are applied before metadata enters a discovery view.
- MCP metadata and schemas are untrusted bounded data; no credentials, server command,
  environment, transport configuration or secret may enter a result or ledger record.
- Cache hints annotate only content already authorized for the request; no cache marker
  changes precedence, removes content or exposes hidden tool metadata.
- Live measurement requires fresh explicit authorization and admitted budget; records and
  ledgers are content-free and must not contain secrets or raw user/workspace content.

### Concurrency, cancellation, and recovery

- EFF001 is pure formatting; no shared state.
- EFF002 comparison is deterministic over immutable ledger rows; duplicate or incomplete
  pairs are refused. In-flight live cancellation follows existing Harness Lab unmeasured-
  trial rules: an unmeasured trial is retried under the bound and never scored as zero.
- EFF003 request layout is per-request immutable, so concurrent sessions cannot share or
  corrupt a prefix plan.
- EFF004 activation is session-owned and synchronized; concurrent exact lookups in one
  request batch are deduplicated and applied deterministically, while concurrent sessions
  remain isolated. Restart or new session starts with an empty activation set. Cancelled or
  failed provider requests do not persist activation or cache state.

### Observability and audit

- EFF001 emits no new audit or metrics path; its output text is the observable contract.
- EFF002 receipts report paired identities, measured values, unavailable reasons and the
  verdict; no raw prompt/tool content. Missing metrics are named, not zeroed.
- EFF003 exposes cache-write/cached-read usage only when the provider reported it; missing
  remains unavailable. No new persisted telemetry.
- EFF004 may report discovery/activation counts and omissions through existing debug/diagnostic
  surfaces without exposing hidden tool existence or metadata to an unauthorized caller.

### Performance and resource use

- Efficiency changes must not introduce extra provider round trips beyond the intended
  exact lookup/activation path or retain unbounded metadata. Bounded descriptions,
  pagination limits, schema availability and existing output projection bounds remain.
- EFF002 keeps duration advisory; no wall-clock threshold can accept or reject a candidate
  in this line.
- EFF003/EFF004 claims are accepted only from fresh-authorized paired measurement with
  measured numbers, not from deterministic fixtures or estimates.

### Documentation and operations

- Each implementation plan updates its named architecture/user docs and matching
  `.opencode/skills/*/SKILL.md` guides with a fresh dated `## Source verification`.
- Generated `architecture/tool-catalog.md` is never hand-edited; regenerate only through
  `CODEGG_UPDATE_TOOL_CATALOG=1 cargo test --test tool_catalog` if a native tool declaration
  changes (none is expected).
- Pre-registration, baseline and closure records live at the paths named in the plans and
  contain only digests, identities, settings, authorization/budget references and measured
  aggregates.

## 9. Verification strategy

- **EFF001:** deterministic unit and integration tests for schema/hint agreement, valid
  next offsets, progress/no-loop, EOF behavior, single-line limitation, byte budget,
  sanitization and unchanged projection budget.
- **EFF002:** pure-Python unit tests for manifest validation, pairing refusal, metric
  availability, decision precedence, default v2 preservation, content-free receipts and CLI
  integration; existing Harness Lab scoring/ledger/budget/authorization tests; then an
  authorized live baseline recorded in the immutable ledger.
- **EFF003:** wire-capability tests for conservative defaults and verified opt-ins, prompt
  block layout/content-preservation tests, consecutive-request stable-prefix tests,
  profile-role placement tests, wire marker/order/bound tests, usage absence-vs-zero tests,
  and fresh-authorized paired measurement using the EFF002 pre-registration/command.
- **EFF004:** unit tests for merged discovery, exact-lookup activation, policy revocation,
  session isolation, deterministic ordering and aliases, native/non-native request
  assembly, config rollback and cache invalidation; integration tests with an existing
  loopback MCP fixture; then fresh-authorized paired measurement.
- **Evidence precedence:** correctness/protected controls and deterministic contract tests
  come first. A deterministic fixture validates mechanics only and is never live quality
  evidence. A missing metric produces `insufficient_evidence`, never a zero or a guessed
  number. No live test is run without fresh explicit authorization and an admitted budget.

## 10. Risks and decision points

- **Provider cache semantics vary by adapter and route.** The capability is conservative and
  opt-in only after wire capture; if a relay cannot declare a reliable mode, it stays
  `None`. Changing shared `eggpool-wire` ownership/types or persisting cache state requires
  an ADR and stops the milestone.
- **Moving volatile/context blocks changes request role placement.** The layout must obey
  existing model-profile flags; if preserving semantics requires changing the profile role
  policy or risks unsupported provider roles, stop and record a decision instead of guessing.
- **Caching can hide a quality regression.** A stable prefix is accepted only with paired
  verifier-scored evidence showing no correctness/protected-control regression; duration and
  token savings cannot override quality.
- **Measurement authorization and availability.** Live authorizations may be absent, and
  provider usage may omit token/cache counters. The line blocks or returns
  `insufficient_evidence`; it never borrows consumed self-improvement grants or treats a
  fixture as live evidence.
- **MCP metadata is untrusted and potentially large.** Discovery must bound metadata,
  preserve MCP exposure policy, and not leak server configuration. Durable activation,
  protocol changes or new config authority require an ADR.
- **Shared request-assembly surface.** EFF003 and EFF004 should not edit it concurrently
  without a frozen interface; sequence them or record an interface freeze.
- **Scope pressure.** Any expansion into learned ranking, compaction, Tool Programs,
  provider adapters or a latency acceptance gate leaves this line and requires its owning
  roadmap/decision process.

## 11. Completion definition

The workstream is complete when EFF001–EFF004 are each closed with their required evidence,
or an unachievable milestone is explicitly left blocked/rejected with its reason recorded:

- EFF001 closes with truthful line-continuation behavior, unchanged schema/budgets, tests
  and user documentation.
- EFF002 closes with the versioned pre-registration/validator, paired efficiency comparator,
  unchanged default v2 contract, deterministic mechanics tests and an authorized baseline
  record.
- EFF003 closes only with conservative cache capability wiring, content-preserving
  cache-stable layout for opted-in adapters, accurate optional cache-write usage, tests/docs,
  and a fresh-authorized paired verdict showing no correctness regression plus a predeclared
  token/cache improvement.
- EFF004 closes only with merged policy-filtered native/MCP discovery, exact-lookup session
  activation, provider-independent serialization, rollback-preserving config and authority
  semantics, tests/docs, and a fresh-authorized paired verdict showing no correctness
  regression plus a predeclared token improvement.

Deferred follow-ons — compaction semantic-checkpoint model offload, primary build-agent
`tool_program` prompt guidance, and parallel LSP/Git prefetch — are explicitly **not**
milestones. Each requires its own bounded plan and EFF002-paired evidence before any quality
tradeoff is considered.

## 12. Milestone status

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| EFF001 | closed | `plans/implementation/harness-token-efficiency-and-latency-corrective/001-read-pager-truthful-continuation.md` | `plans/closure/harness-token-efficiency-and-latency-corrective/001-status.md` | None; baseline-only unrelated failures recorded in closure |
| EFF002 | blocked | `plans/implementation/harness-token-efficiency-and-latency-corrective/002-efficiency-measurement-preregistration-and-paired-baseline.md` | `plans/closure/harness-token-efficiency-and-latency-corrective/002-status.md` | Offline implementation has review findings covered by EFF005; live baseline requires fresh explicit authorization, admitted budget, frozen manifest and live identity attestations |
| EFF003 | blocked | `plans/implementation/harness-token-efficiency-and-latency-corrective/003-provider-prompt-cache-capability-and-request-layout.md` | `plans/closure/harness-token-efficiency-and-latency-corrective/003-status.md` | Offline implementation has review findings covered by EFF006; no adapter opted in without wire-capture evidence; needs EFF002 closed baseline and fresh live authorization/budget |
| EFF004 | blocked | `plans/implementation/harness-token-efficiency-and-latency-corrective/004-provider-independent-progressive-tool-disclosure.md` | `plans/closure/harness-token-efficiency-and-latency-corrective/004-status.md` | Offline implementation has review findings covered by EFF007; needs EFF002 closed baseline and fresh live authorization/budget |
| EFF005 | ready | `plans/implementation/harness-token-efficiency-and-latency-corrective/005-efficiency-measurement-offline-validation-corrective.md` | Pending `plans/closure/harness-token-efficiency-and-latency-corrective/005-status.md` on closure | Ready after 2026-12-24 readiness review (plan corrected and moved to `ready for handoff`); corrective of EFF002 offline findings; no live baseline, authorization or budget; EFF002 remains blocked |
| EFF006 | ready | `plans/implementation/harness-token-efficiency-and-latency-corrective/006-prompt-cache-layout-and-wire-hint-corrective.md` | Pending `plans/closure/harness-token-efficiency-and-latency-corrective/006-status.md` on closure | Ready after 2026-12-24 readiness review (plan corrected and moved to `ready for handoff`); corrective of EFF003 offline findings; all production routes remain `None`; EFF003 remains blocked |
| EFF007 | ready | `plans/implementation/harness-token-efficiency-and-latency-corrective/007-tool-disclosure-limits-and-cache-identity-corrective.md` | Pending `plans/closure/harness-token-efficiency-and-latency-corrective/007-status.md` on closure | Ready after 2026-12-24 readiness review (plan corrected and moved to `ready for handoff`); corrective of EFF004 offline findings; `ResolvedToolSurface` unchanged; EFF004 remains blocked |

## Source verification

**2026-12-23** — planned and checked read-only against baseline
`923d39792a225466b3bba12f9009cfff4363a374`: `src/tool/read.rs` (`ReadTool::parameters`,
`ReadTool::execute`, `INLINE_BYTE_BUDGET`, single-line tests), `src/context/projection.rs`
(`max_success_tokens.max(4_000)`), `src/tool/tool_search.rs`, `src/tool/catalog.rs`,
`src/agent/request_preparation.rs`, `src/agent/tool_surface.rs`, `src/agent/prompt.rs`,
`src/agent/turn_runtime.rs`, `crates/codegg-providers/src/provider_core.rs` and
`wire.rs`, `src/context/usage_normalize.rs`, `crates/codegg-core/src/model_profile`,
`dev/harness_lab/{README.md,scoring.py,ledger.py,improve.py,autonomy_run.py,budget.py,campaign_authorization.py,__main__.py}`,
the named architecture documents, and the predecessor closure records. Registered this
proposed roadmap and four proposed implementation plans. No Cargo, build, test, verify, or
formatting command was run for this planning pass.

**2026-12-24** — EFF001 closed and EFF002–EFF004 recorded blocked after working-tree
implementation and verification; closure records
`plans/closure/harness-token-efficiency-and-latency-corrective/001-status.md` through
`004-status.md` hold the requirement matrices, commands and baseline failures. No live
measurement or provider command was run.

**2026-12-24** — post-implementation read-only review of EFF001–EFF004: EFF001 verified
closed with no corrective required; EFF002–EFF004 offline findings recorded and registered
as proposed corrective plans EFF005 (`005-efficiency-measurement-offline-validation-corrective.md`),
EFF006 (`006-prompt-cache-layout-and-wire-hint-corrective.md`) and EFF007
(`007-tool-disclosure-limits-and-cache-identity-corrective.md`). No code was changed; EFF002–EFF004 remain blocked.

**2026-12-24 (readiness review)** — EFF005–EFF007 were reviewed against the working tree
in three read-only readiness audits; each plan received concrete corrections (EFF005:
exact error mapping/identity binding/frozen keys/foreign-candidate policy/admission
marker; EFF006: stable-prefix witness and split-aware control placement, exact marker
binding/bounds and the exact route resolver with empty production routes; EFF007: typed
`ToolSurfaceRefusal` propagation, shared hook validation/finalizer, shared async identity
and dynamic rebuild, `ToolRegistry::revision()` freshness and capacity diagnostics).
All three plan headers now read `Status: ready for handoff` and roadmap §12 rows EFF005–EFF007
now read `ready`; EFF002–EFF004 remain blocked with the same missing live evidence. No
code, live baseline, provider, authorization or budget command was run for this review.
