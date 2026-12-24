# Harness Token Efficiency and Latency Corrective Milestone 003 — Provider prompt-cache capability and request layout

Status: blocked

Closure record: `plans/closure/harness-token-efficiency-and-latency-corrective/003-status.md`

Repository baseline: `923d39792a225466b3bba12f9009cfff4363a374`

Source roadmap:

- `plans/subsystems/harness-token-efficiency-and-latency-corrective-addendum.md#7-milestones` (EFF003)

Long-term requirements:

- `plans/000-long-term-specification.md#46-progressive-disclosure`
- `plans/000-long-term-specification.md#47-correctness-before-transparent-magic`
- `plans/000-long-term-specification.md#24-protocol-and-storage-requirements`
- `plans/000-long-term-specification.md#26-reliability-and-recovery`
- `plans/000-long-term-specification.md#29-system-invariants`

Applicable ADRs:

- None initially. The milestone uses existing canonical `cache_control` and
  `prompt_cache_breakpoint` wire fields and existing model-profile placement flags. If
  implementation requires a shared `eggpool-wire` type/ownership change, a new persisted
  schema, or a config-authority change, stop and register an ADR first.
- `plans/adrs/ADR-0009-local-tool-advisor-boundaries.md` is unrelated and unchanged.

Primary class: capability

## 1. Objective

Add an adapter-declared prompt-cache capability and a provider-neutral request layout so an
opted-in provider route can cache a stable tools/system prefix while slow/volatile runtime
context sits after the cache boundary, with exact content and precedence preserved, optional
cache-write usage reported truthfully, and no context-packer activation.

## 2. Why this milestone is ready

Hard dependency: **EFF002 must be closed** with its versioned pre-registration mechanism, a
fresh-authorized paired baseline and the frozen live comparison command. At this planning
baseline EFF002 is proposed, so this plan is **not yet ready for handoff**; do not start
EFF003 implementation or any candidate measurement until EFF002 closes.

Once EFF002 closes, the internal interfaces are stable:

- `PromptCompiler::compile` in `src/agent/prompt.rs` already exposes typed
  `PromptBlock` values, `CacheClass`, content hashes and a versioned fingerprint;
- `src/agent/turn_runtime.rs` is the primary prompt-to-request assembly path;
- `ProviderCapabilities` and `TokenUsage` in `crates/codegg-providers/src/provider_core.rs`
  and `canonical_request` in `wire.rs` own adapter capability and wire conversion;
- `crates/codegg-core/src/model_profile/policy.rs` owns the late-system/user-control
  placement decisions;
- `src/context/usage_normalize.rs` owns missing-versus-zero usage normalization.

EFF004 has an interface dependency on the ordering/layout contract established here; do not
edit the same request-assembly surface concurrently without an explicit interface freeze.
The EFF002 pre-registration and baseline for this experiment must cover a suite and route
whose token/cache reporting can actually measure prompt-cache behavior; if the baseline
suite/route does not, add a matching pre-registration and baseline under EFF002's validator
rather than comparing mismatched identities.

## 3. Current implementation evidence

At baseline `923d39792a225466b3bba12f9009cfff4363a374`:

- `ProviderCapabilities` in `crates/codegg-providers/src/provider_core.rs` has no
  prompt-cache mode field. `ProviderCapabilities::for_provider` only enables native tool
  deferral for `anthropic`; unknown, gateways and compatible providers default to
  conservative capabilities. Nothing distinguishes automatic-prefix caching from explicit
  breakpoint caching.
- `crates/codegg-providers/src/wire.rs::canonical_request` sets
  `CanonicalTool.cache_control = None` and the content conversion sets
  `cache_control: None` and `prompt_cache_breakpoint: None`. Canonical usage has
  cache-creation/cache-write counters and raw-wire tests mention them, but `token_usage`
  maps only `cached_input_tokens` into `TokenUsage.cached_tokens`; cache-write counts
  are discarded.
- `src/agent/prompt.rs` defines `PromptBlockKind` and `PromptBlock` with
  `cache_class: CacheClass`. `StablePrefix` includes harness/role/model/capability
  contracts, control policy, project and agent instructions; `SlowChanging` includes
  memory summary, goal context and continuation state; `Volatile` includes security,
  research, LSP, Git and extension blocks; `NeverCache` includes plan mode and control
  instructions. `flatten_prompt_blocks` joins every non-empty block into one string.
- `src/agent/turn_runtime.rs` builds runtime blocks (session scratch capability contract,
  memory summary, security/research evidence, active goal, convergence guidance, LSP
  context, Git context), passes them to `PromptCompiler::compile`, and sets
  `ChatRequest.system = compiled_prompt.text.clone()`. The typed cache classes are
  therefore discarded at request assembly and volatile content changes the system string
  across requests.
- `crates/codegg-core/src/model_profile/policy.rs` exposes
  `should_avoid_late_system_messages` (`!supports_late_system_messages ||
  prefers_user_control_messages`) and `push_control_instruction`. Any request layout
  must respect those flags; it must not invent a late-system role for a profile that avoids
  it.
- `src/context/usage_normalize.rs` exposes `input_tokens`, optional
  `cached_input_tokens` and `output_tokens`; missing cached input is `None`, reported
  zero is `Some(0)`, cached values above input are clamped, and total tokens remain
  `input_tokens + output_tokens`. No cache-write count exists.
- `architecture/cache-aware-context.md` records that the context packer is observation-only
  and active mode is disabled; promoting it is outside this milestone.

**Why existing verification missed it.** Prompt tests assert block ordering, fingerprints
and flattened text, not how cache classes map onto a provider request boundary across turns.
Provider tests cover deferral capability defaults and wire semantics, and assert cache fields
are cleared semantically, but no test checks that an opted-in adapter preserves or emits
cache markers at valid boundaries. Usage tests distinguish missing and zero cached tokens but
do not test cache-write counters. No test builds consecutive requests with changing
Git/LSP/memory evidence and asserts a byte-identical stable prefix with volatile content
outside the cache boundary.

## 4. Invariants that must not regress

- **One prompt compiler.** `PromptCompiler` remains the sole production entry point for
  system-prompt content. Provider adapters and request assembly consume its compiled blocks;
  they do not concatenate prompt text independently.
- **Content exactly once and precedence preserved.** Every non-empty prompt block appears
  exactly once in the provider request, with the same content, relative order and precedence
  as before; no block is dropped or duplicated by moving it across the cache boundary.
  `CompiledPrompt.fingerprint` and block content hashes remain stable for unchanged input.
- **Authority unchanged.** Tool surface, capability set, permissions, broker invocation,
  plan mode and parent ceilings are unaffected. Cache hints never alter which tools or
  content are authorized.
- **Conservative provider behavior.** Unknown, gateway or unverified adapters declare no
  cache mode and keep today's flattened system and wire output, with no cache markers. No
  capability is inferred from a model-name substring.
- **Explicit hints only where eligible.** Cache markers appear only on cache-eligible prefix
  content, in tools → system → messages order and within the adapter's declared breakpoint
  bound; no hint appears on volatile or never-cache content.
- **Profile role policy is binding.** A profile that avoids late system messages receives no
  late system message; layout uses an allowed placement or retains the legacy layout without
  caching for that request. Existing `push_control_instruction` semantics for runtime
  control nudges are not silently rewritten.
- **Presence is not zero.** Missing cache-read or cache-write usage remains unavailable
  (`None`/named unavailable); a provider-reported zero stays `Some(0)`. Running totals
  keep their existing definitions and do not conflate cache writes with output tokens.
- **Packer stays disabled.** `context_packer` active mode, compaction and token budgets
  are untouched; no durable cache state or persisted schema is added.
- **No config change.** Existing configuration semantics and defaults remain; the capability
  is internal/adaptor-owned rather than a new user switch.

## 5. Scope

### In scope

- An adapter-owned prompt-cache mode on `ProviderCapabilities` (or equivalent internal
  capability type): `None`, `AutomaticPrefix`, `ExplicitBreakpoints`, plus a declared
  explicit-breakpoint bound if needed.
- Wire-capture-backed opt-in only for adapters/routes whose request and usage behavior is
  verified. Existing adapter routes not verified remain `None`.
- A provider-neutral prompt layout produced by or alongside `PromptCompiler` that separates
  stable-prefix blocks from the slow/volatile/never-cache suffix without changing block
  content, hashes or ordering.
- Request assembly that emits the suffix after the cache boundary using existing model-
  profile role policy, preserves content exactly once and keeps profile semantics.
- Mapping of explicit cache hints through the existing canonical `cache_control` and
  `prompt_cache_breakpoint` fields for opted-in adapters, with breakpoint ordering and bound
  enforcement.
- Optional cache-write usage propagation in `TokenUsage` and
  `NormalizedProviderUsage`, preserving absence versus reported zero.
- Tests, documentation/skill updates and fresh-authorized paired measurement using EFF002's
  pre-registration.

### Explicitly out of scope

- Activating or changing the context packer, compaction, token budgets or projection caps.
- New provider integrations, auth/endpoint behavior, relay routing or configuration keys.
- Changing `PromptCompiler`'s prompt text, block kinds, cache-class assignment or
  precedence rules to manufacture a cache boundary.
- Persisting cache state, cache keys, provider prompt-cache objects or usage in a new storage
  schema/protocol.
- Byte-for-byte prompt compression, tool definition reduction (EFF004) or model ranking.
- Any duration-based acceptance claim.

## 6. Required production changes

### Core/domain

- **Provider capability.** In `crates/codegg-providers/src/provider_core.rs` add an
  adapter-owned cache mode (for example `PromptCacheMode { None, AutomaticPrefix,
  ExplicitBreakpoints }`) and, for explicit mode, a maximum breakpoint count (or
  equivalent adapter declaration). Default `None` for `ProviderCapabilities::default` and
  `for_provider`; update all capability constructors and tests. Set an opt-in mode only for
  adapters/routes with recorded wire-capture evidence showing both request encoding and
  usage semantics. If cache behavior varies by model route within a gateway/compatible
  provider, resolve it conservatively per route from that adapter's verified declarations;
  unknown routes stay `None`. Do not change native tool deferral flags while adding this.
- **Usage.** Extend `TokenUsage` with an optional cache-write/creation count and propagate
  it from the canonical usage fields in `crates/codegg-providers/src/wire.rs` only when
  the provider reported it. Extend `NormalizedProviderUsage` (and its display/tests) with
  the optional count: missing remains `None`, reported zero remains `Some(0)`, and no
  existing field's meaning or total changes. If both canonical cache-creation and cache-write
  counters exist without defined semantics, map only the adapter's verified field and leave
  ambiguity unavailable rather than summing guesses. No persisted schema or serialized
  protocol field is added by this milestone; if recording it in a persisted ledger/receipt
  would require a schema change, stop and record that as a separate decision rather than
  silently extending storage.
- **Prompt layout.** In `src/agent/prompt.rs` expose a provider-neutral layout from the
  compiled blocks: the `StablePrefix` blocks in their established order form the
  cache-eligible prefix; `SlowChanging`, `Volatile` and `NeverCache` blocks form the
  suffix, preserving their relative order and exact content. `CompiledPrompt` retains its
  existing `blocks`, `text`, `fingerprint` and section digests for compatibility and
  current non-cached paths. The layout builder must not reorder blocks, rewrite text, drop
  empty blocks differently from `flatten_prompt_blocks`, or create a second prompt
  implementation. Where blocks are split into separate request locations, tests must prove
  concatenating the locations in their emitted order reproduces the same content exactly
  once with unchanged ordering semantics.
- **Request assembly and profile placement.** In `src/agent/turn_runtime.rs` (and the
  request builder it feeds), when the adapter exposes a non-`None` cache mode, use the
  layout to keep the cache-eligible prefix in the tools/system prefix and emit the slow/
  volatile suffix after the cache boundary. Obey the resolved model profile:
  - when `should_avoid_late_system_messages(profile)` is false, emit the suffix as a late
    system context segment after the stable system/prefix and before the current user turn;
  - when the profile prefers user control messages and user-role context is permitted,
    emit the suffix in the profile-approved user control location without changing prompt
    role semantics or duplicating existing control instructions;
  - when no profile-compatible placement exists, retain the legacy flattened system for that
    request and emit no cache hints (never guess a role or silently alter model-profile
    policy).
  Keep semantic precedence and one-copy content; do not duplicate blocks already emitted by
  `push_control_instruction` or the loop.
- **Explicit wire mapping.** In `crates/codegg-providers/src/wire.rs` and request
  assembly, preserve the existing canonical fields and populate `cache_control` /
  `prompt_cache_breakpoint` only for an opted-in adapter's eligible boundaries. Place
  explicit hints in tools → system → messages order, at or before the stable prefix end;
  never annotate volatile/never-cache blocks or messages. Enforce the adapter's breakpoint
  bound. For `AutomaticPrefix` adapters, keep the cache-stable layout and send no explicit
  breakpoint markers unless that adapter's verified wire contract requires one. For
  `None`, retain current wire output with all cache fields cleared as today. If a bound
  would be exceeded, omit the lowest-priority optional hint rather than dropping content or
  sending an over-bound request.

### Storage and migrations

None. No database, migration, persisted cache, durable activation or session state is added.
Request layout and cache hints are derived per request.

### Protocol and DTOs

No frontend or external protocol changes. Internal provider types gain the capability mode
and optional usage count; existing `ChatRequest` fields remain compatible, and any internal
layout/hint carrier must be bounded and non-serialized outside provider request conversion.
If a change to canonical `eggpool-wire` types/ownership is required, stop for an ADR.

### Runtime and concurrency

Layout is computed from each turn's immutable compiled blocks and model profile; there is no
shared mutable cache state or cross-session cache key. Concurrent turns compile independently.
Provider retries or follow-ups in a turn reuse the same deterministic layout for the request
content; cancellation leaves no state. If the provider rejects an opted-in cache request, use
existing provider error handling; do not silently guess a different cache mode or retry with
altered content.

### Frontend or operator surface

No frontend changes. TUI/telemetry consumers may see the optional cache-write count only
through existing usage surfaces when reported; unavailable stays unavailable and must not
render as zero.

### Security and authorization

- No new authority path. All prompt/tool content is already authorized before layout; cache
  hints never include denied/hidden tool metadata or suppressed content.
- Never write credentials, headers, raw prompts or cache keys into cache markers or logs.
- No persisted cache or shared cross-session state; a provider-side cache remains the
  provider's external behavior, not local session storage.
- Preserve secret-free qualification and capture evidence: recorded wire captures/tests must
  not include credentials or user content.

### Documentation and static guards

- Update `architecture/cache-aware-context.md` to distinguish the still-disabled
  observation packer from the provider prompt-cache layout contract; do not claim the packer
  is active.
- Update `architecture/provider.md` for the cache-mode capability, conservative default,
  opt-in wire evidence and optional cache-write usage.
- Update `architecture/agent.md` for `PromptCompiler` layout/request placement and
  profile-policy compliance.
- Update matching skills: `.opencode/skills/context/SKILL.md`,
  `.opencode/skills/provider-auth/SKILL.md`, and `.opencode/skills/agent/SKILL.md` (and
  `docs/providers.md` if user-visible provider behavior/usage text changes). Each edited
  skill/doc keeps a current dated `## Source verification` and uses paths/symbols rather
  than line numbers.
- Run `python3 scripts/check_first_party_skills.py` when any skill changes. Do not edit
  generated assets or `architecture/tool-catalog.md`.

## 7. Ordered work packages

### Work package A — Capability and usage seam (no layout behavior yet)

Intent:

Make cache support an explicit, conservative adapter declaration and make optional
cache-write usage truthful before changing request layout.

Required changes:

- Add the cache mode/bound to `ProviderCapabilities` with `None` default for
  unverified/gateway routes and tests for unknown/provider defaults.
- Record wire-capture evidence for each adapter opted in; only verified routes may set a
  non-`None` mode.
- Add optional cache-write mapping through `TokenUsage` and
  `NormalizedProviderUsage`, preserving missing/zero distinction and unchanged total.

Acceptance evidence:

Capability tests prove conservative defaults and explicit verified opt-ins; wire/usage tests
prove mapping and absence semantics; existing wire outputs for non-opted adapters are
unchanged.

### Work package B — Prompt layout and profile-compatible request assembly

Intent:

Expose cache-classed blocks as a stable prefix plus suffix and emit them without changing
content, order or model-profile semantics.

Required changes:

- Expose the provider-neutral layout from `PromptCompiler` without changing block text,
  kinds, hashes or fingerprint.
- Update primary request assembly to use the separated layout only for opted-in cache modes
  and profile-compatible placement; fall back to the legacy flattened system with no hints
  otherwise.
- Preserve every block exactly once and in relative order; avoid duplicating control
  instructions.

Acceptance evidence:

Tests assert exact content concatenation, block order/hash/fingerprint stability, stable
prefix across changing runtime evidence, and fallback compatibility for eligible/avoid-late-
system profiles.

### Work package C — Explicit cache markers and wire preservation

Intent:

Carry cache hints only on eligible prefix boundaries for `ExplicitBreakpoints` adapters and
preserve canonical semantics.

Required changes:

- Populate existing canonical `cache_control`/`prompt_cache_breakpoint` fields for opted-in
  requests at tools → system boundaries, enforce ordering/bound and never mark volatile/
  never-cache content.
- Keep `AutomaticPrefix` marker behavior per the adapter's verified contract and keep
  `None` output unchanged.
- Document wire-capture evidence and optional usage mapping.

Acceptance evidence:

Wire fixtures/tests prove marker placement, order, bound failures degrade safely without
content loss, unknown adapters unchanged, and no marker on volatile/never-cache content.

### Work package D — Paired qualification, docs and closure

Intent:

Prove no quality degradation and a measured token/cache improvement for every adapter route
that opts in, then document and close.

Required changes:

- Add an EFF002 pre-registration (or reuse a matching frozen baseline) with a suite/route
  that reports the needed token fields and exercises changing runtime context; obtain fresh
  explicit authorization and admitted budget for the candidate run; quote the frozen command
  verbatim in the execution record.
- Run the paired comparison and record measured values, availability, duration (advisory)
  and verdict. If correctness regresses, token/cache improvement is absent, or required
  metrics are unavailable, do not close; report the outcome.
- Update the architecture docs and skills with dated source verification; write closure
  evidence.

Acceptance evidence:

Closure links the EFF002 pre-registration/baseline/candidate ledger identities and shows
correctness/protected controls unchanged and the predeclared token criterion improved with
measured numbers and fresh authorization. If no adapter is verified/opted in, record that
outcome rather than claiming caching; the milestone may only close as no-op if the plan's
objective is explicitly revised (not silently).

## 8. Failure, cancellation, restart, and contention semantics

- No mutable state is shared across turns; layout derivation is deterministic from the
  compiled blocks, model profile and adapter mode.
- If a profile cannot accept a separated suffix, the request falls back to the legacy
  flattened system with no cache markers; content and authority remain intact.
- If an explicit hint would exceed the adapter bound, omit optional excess hints while
  preserving all content; never send an over-bound request or mutate prompt text.
- Provider cancellation, timeout or transport failure leaves no local cache/prompt state;
  the next request derives a fresh layout. Existing retry policies remain; no silent
  downgrade or retry with guessed cache modes.
- Concurrent sessions with different stable prefixes cannot share cache plan data; each
  request owns its layout. Restart has no recovery obligation beyond normal session history
  because no cache state is persisted.
- An adapter whose wire capture contradicts runtime behavior is disabled (set to `None`) and
  reported as a finding; do not guess a workaround.

## 9. Compatibility and migration

- Non-opted adapters keep byte-identical request shape for the same input: flattened system
  and cleared cache fields. No config migration or default behavior change.
- Opted-in requests preserve prompt content/order/fingerprint and authority but may move
  slow/volatile blocks into a profile-compatible late system or user-control location; this
  is gated by EFF002 paired evidence showing correctness/protected controls do not regress.
- `TokenUsage`/`NormalizedProviderUsage` extensions are optional internal fields; absent
  providers remain unavailable. No persisted schema is migrated.
- Rollback is per-adapter capability declaration back to `None` (which restores legacy
  behavior) without changing user configuration; EFF004 consumes the ordering contract only
  when this plan is stable/closed.

## 10. Required tests

### Focused unit tests

- `ProviderCapabilities`: unverified/unknown/gateway providers default to `None`; verified
  adapter constants/registrations declare the intended mode; model-name substrings do not
  infer caching; existing deferral flags unchanged.
- `PromptCompiler` layout: stable prefix contains only `StablePrefix` blocks in original
  order; suffix contains slow/volatile/never-cache blocks in original order; concatenated
  emitted content matches previous flattened text exactly once; content hashes and
  `CompiledPrompt.fingerprint` are unchanged for identical input.
- Request assembly: opted-in mode uses separated layout; `None` keeps flattened system;
  late-system-avoiding profiles emit no late system and fall back or use allowed user
  control; content appears exactly once; no duplicate with `push_control_instruction`;
  semantic precedence preserved.
- Wire: `None` emits no markers and clears as today; `AutomaticPrefix` obeys its verified
  marker contract; `ExplicitBreakpoints` places hints only at eligible boundaries in
  tools → system → messages order within the bound; bound overflow drops optional hints
  without content loss; volatile/never-cache blocks never get a hint.
- Usage: missing cache-write -> `None`, reported zero -> `Some(0)`, nonzero maps accurately;
  missing cached input stays `None`; total tokens unchanged; ambiguous dual cache-write
  fields remain unavailable rather than double-counted.
- Context packer remains disabled/observation-only; no packer path changes.

### Integration tests

- Build two consecutive requests for the same session where Git/LSP/memory/goal context
  changes between turns; assert the cache-eligible tool/system prefix is byte-identical and
  only the suffix changes (for an opted-in adapter/profile), while the same fixture for
  `None` retains legacy output.
- Provider wire fixture round-trip: canonical request with explicit hints encodes through the
  adapter's verified surface with expected ordering/bounds; responses with missing, zero and
  nonzero cache-write counts produce distinct normalized usage.
- Request snapshots for non-opted adapters remain byte-identical to baseline fixtures.

### Restart and recovery tests

- No persisted cache state: after a simulated process/session reconstruction, a fresh
  request recomputes the same stable prefix/hints from current blocks; a provider failure
  does not alter subsequent request content.
- Reconnect/resume preserves prompt content and profile placement; no stale cache state from
  a previous provider route leaks into a changed route.

### Contention and cancellation tests

- Compile/assemble requests concurrently for two sessions with different scratch paths and
  runtime context; neither prefix/markers nor suffix content bleed across sessions.
- Cancel a provider request after construction and verify no shared state, lock or partial
  cache plan remains; next request succeeds deterministically.

### Security and negative tests

- Cache markers never appear on hidden/denied tool definitions or suppressed content;
  authority/surface tests remain unchanged.
- A profile forbidding late system messages never receives one; an unsupported placement
  falls back to legacy without markers rather than guessing a role.
- Malformed/over-bound hint requests fail closed to no optional hint or legacy layout without
  panic; captures and receipts contain no credentials or prompt content.

### Migration and compatibility tests

- Existing provider capability constructors and provider tests compile with the new default;
  every non-opted adapter fixture keeps its baseline wire bytes.
- Usage normalization tests preserve existing clamped cached-read behavior and reported-zero
  semantics; no persisted schema or config fixture changes.

## 11. Required verification commands

Run from the repository root after implementation. Record every actual result; never claim an
unrun command.

```bash
cargo test -p codegg-providers --lib provider_core
cargo test -p codegg-providers --lib wire
cargo test -p codegg --lib agent::prompt
cargo test -p codegg --lib agent::turn_runtime
cargo test -p codegg --lib context::usage_normalize
cargo test -p codegg --lib model_profile
python3 scripts/check_provider_wire_boundary.py
python3 scripts/check_provider_wire_cutover.py
python3 scripts/check_first_party_skills.py
cargo fmt --all -- --check
scripts/verify.sh scoped
```

Live candidate qualification is required for closure whenever an adapter opts in: use the
exact command frozen in the EFF002 pre-registration for this experiment, copied verbatim
into the execution record, under fresh explicit authorization and an admitted budget. Do not
substitute a deterministic fixture or a different command; do not run it from offline unit
verification. Record measured token/cache values, correctness/protected controls, advisory
duration and verdict.

## 12. Documentation updates

- `architecture/cache-aware-context.md`: clarify provider prompt-cache layout versus the
  disabled observation packer; document cache-class separation and absence of active packing.
- `architecture/provider.md`: document cache mode capability, conservative default,
  verified opt-in evidence, canonical marker fields and optional cache-write usage.
- `architecture/agent.md`: document `PromptCompiler` layout output and profile-compatible
  request placement.
- `.opencode/skills/context/SKILL.md`, `.opencode/skills/provider-auth/SKILL.md`,
  `.opencode/skills/agent/SKILL.md`: update the relevant contracts with path/symbol
  citations and a fresh dated `## Source verification`; do not restate the architecture
  contract wholesale.
- `docs/providers.md`: update only if user-visible provider behavior/usage text changes;
  keep guide claims aligned with architecture and source verification dated.
- No generated asset edits.

## 13. Acceptance criteria

Externally observable or contract-level statements:

1. `ProviderCapabilities` declares a conservative cache mode; unknown/unverified/gateway
   routes are `None` and emit today's request bytes; only wire-capture-verified adapters
   opt in.
2. `PromptCompiler` exposes a layout whose stable prefix contains only stable blocks while
   slow/volatile/never-cache blocks remain in exact relative order; concatenated content is
   exactly once and `CompiledPrompt.fingerprint` is unchanged for identical input.
3. Opted-in requests keep the stable tools/system prefix byte-identical across turns when
   only runtime evidence changes; suffix placement obeys the model profile without late
   system messages for avoiding profiles; content/authority/precedence are preserved.
4. Explicit cache hints respect tools → system → messages ordering and the adapter bound,
   never annotate volatile/never-cache content and never drop content when the bound is
   reached.
5. Optional cache-write usage distinguishes missing (`None`) from reported zero
   (`Some(0)`), and existing totals/usage semantics are unchanged; no persisted schema is
   added.
6. The context packer remains disabled/observation-only; no compaction or budget change.
7. Fresh-authorized EFF002 paired measurement shows correctness and protected controls
   holding and the predeclared token/cache criterion improving with measured numbers; duration
   remains advisory and is reported. If no adapter is opted in or no gain/evidence exists, the
   milestone does not falsely claim completion.
8. §11 commands pass or failures are reported accurately; docs/skills have current source
   verification.

## 14. Stop conditions

The agent must stop and report rather than improvise when:

- EFF002 is not closed with a frozen pre-registration and authorized baseline, or no fresh
  explicit authorization/budget exists for the candidate measurement;
- this experiment's required suite/route/settings do not match the EFF002 baseline and no
  fresh authorized baseline can be obtained;
- implementation requires changing shared `eggpool-wire` types/ownership or adding a
  persisted protocol/storage schema; stop for an ADR;
- preserving profile role semantics would require changing `push_control_instruction` or
  model-profile policy, or no profile-compatible placement exists for a route (disable that
  opt-in instead of guessing);
- an adapter's wire capture does not establish request-marker and usage semantics, or runtime
  behavior contradicts the capture;
- the context packer would need to be activated or compaction/token budgets changed;
- paired measurement shows a correctness/protected-control regression, no measured
  token/cache improvement, or required metrics unavailable; do not close;
- scope would expand into EFF004 tool disclosure, new provider adapters, learned ranking or
  latency acceptance.

## 15. Closure evidence required

The closure record must live at
`plans/closure/harness-token-efficiency-and-latency-corrective/003-status.md` and contain:

- a requirement-to-evidence matrix covering §13 and every adapter opted in;
- exact files changed and confirmation of no persisted schema/protocol/config change, no
  packer activation and no prompt text/precedence change;
- wire-capture/evidence references for each opted-in adapter route, including request marker
  encoding and usage mapping tests;
- test/snapshot evidence that stable prefixes are byte-identical across changing runtime
  context while suffix content appears exactly once and obeys profile placement;
- actual §11 command outputs and guard results;
- EFF002 pre-registration/baseline/candidate validation record and ledger identities,
  fresh authorization/budget references, exact frozen command and measured token/cache,
  correctness/protected-control and advisory-duration results; if no adapter was opted in or
  measurement failed, the honest outcome and non-closure/blocked disposition;
- optional cache-write availability findings (missing vs reported zero) with no invented
  values;
- documentation/skill updates and their source verification;
- unresolved findings and roadmap/registry disposition;
- dated `## Source verification`.

## 16. Handoff notes

- Do not start until EFF002 closes; re-check current source and EFF002's frozen command/
  baseline identities before editing or measuring.
- Keep `PromptCompiler` as the sole prompt entry; extend its output, do not build a second
  renderer in provider code. Preserve `CompiledPrompt.text` for non-opted/legacy paths.
- Do not alter `push_control_instruction` or model-profile flags to make caching work; use
  the existing decisions and fall back to legacy layout when placement is not permitted.
- Use only existing canonical cache fields; do not modify `eggpool-wire` or add config keys
  without an ADR. Wire captures/fixtures must be secret-free.
- Coordinate with EFF004 on request assembly/order. If both are in flight, freeze the layout/
  ordering interface first or implement sequentially so neither overwrites the other's
  changes.
- When adding comments, follow the minimal comment style and re-bank only through the
  sanctioned script if needed. Preserve user changes and historical records.

## Source verification

**2026-12-23** — planned read-only against baseline
`923d39792a225466b3bba12f9009cfff4363a374`: checked
`crates/codegg-providers/src/provider_core.rs` (`ProviderCapabilities`,
`TokenUsage`, `for_provider`), `crates/codegg-providers/src/wire.rs`
(`canonical_request`, cache field handling, `token_usage`),
`src/agent/prompt.rs` (`PromptBlock`, `CacheClass`, `flatten_prompt_blocks`,
`PromptCompiler::compile`), `src/agent/turn_runtime.rs` (runtime blocks and system
assignment), `crates/codegg-core/src/model_profile` (`policy.rs`, `types.rs`,
`resolve.rs`), `src/context/usage_normalize.rs`, `architecture/cache-aware-context.md`,
`architecture/provider.md`, `architecture/agent.md`, and the named skills. No Cargo,
build, test, verify, formatting or live provider command was run for this planning pass.

**2026-12-24** — closure disposition recorded in
`plans/closure/harness-token-efficiency-and-latency-corrective/003-status.md`; offline
capability, layout and usage seams verified in the working tree. No production adapter was
opted in and no live provider or candidate command was run.
