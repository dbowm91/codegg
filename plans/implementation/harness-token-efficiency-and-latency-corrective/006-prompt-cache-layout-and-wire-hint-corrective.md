# Harness Token Efficiency and Latency Corrective Milestone 006 — Prompt-cache layout and wire-hint correctness corrective

Status: ready for handoff

Corrective of:

- `plans/implementation/harness-token-efficiency-and-latency-corrective/003-provider-prompt-cache-capability-and-request-layout.md`
- `plans/closure/harness-token-efficiency-and-latency-corrective/003-status.md`

Repository baseline: `923d39792a225466b3bba12f9009cfff4363a374`

Source roadmap:

- `plans/subsystems/harness-token-efficiency-and-latency-corrective-addendum.md#7-milestones` (EFF003)
- `plans/subsystems/harness-token-efficiency-and-latency-corrective-addendum.md#12-milestone-status` (EFF006)

Long-term requirements:

- `plans/000-long-term-specification.md#46-progressive-disclosure`
- `plans/000-long-term-specification.md#47-correctness-before-transparent-magic`
- `plans/000-long-term-specification.md#29-system-invariants`
- `plans/003-planning-process.md`

Applicable ADRs:

- None initially. The milestone uses existing canonical `cache_control` and
  `prompt_cache_breakpoint` wire fields and existing model-profile placement flags. If a
  fix requires changing shared `eggpool-wire` types/ownership, a persisted schema or
  config authority, stop and register an ADR first.
- `plans/adrs/ADR-0009-local-tool-advisor-boundaries.md` remains unrelated and unchanged.

Primary class: capability

## 1. Objective

Correct the offline EFF003 request-assembly and wire-hint defects found by the 2026-12-24
review so an opted-in prompt-cache layout never rewrites prompt content, never lets a
control instruction mutate the cache-stable prefix, binds wire markers to the actual
stable-prefix boundary, respects the declared breakpoint bound, and resolves capability
conservatively per route. All production adapters remain `PromptCacheMode::None`; the live
qualification remains blocked and this corrective creates no live claim or evidence.

## 2. Why this corrective is ready

The EFF003 working-tree implementation is present on baseline
`923d39792a225466b3bba12f9009cfff4363a374`: `PromptCacheMode`,
`ProviderPromptCacheHints`, `ProviderCapabilities::for_provider`, `PromptCacheLayout`,
`assemble_prompt_cache_request`, `apply_prompt_cache_hints` and cache-write usage mapping
exist with focused tests. The defects are reproducible with local unit/integration tests,
require no provider credential or fresh authorization, and require no ADR. There is no
hard dependency on EFF002's closed live baseline for this offline corrective; EFF003's
live qualification still depends on EFF002. No production route has opted in, so the fix
can proceed without live evidence; adding any production opt-in remains gated on
wire-capture evidence and EFF002/EFF003 live closure.

## 3. Current implementation evidence and review findings

The 2026-12-24 read-only review checked `assemble_prompt_cache_request`,
`push_control_instruction`, `apply_prompt_cache_hints`, `ProviderCapabilities::for_provider`
and the added prompt-cache tests, and found:

| Finding | Evidence | Impact |
|---|---|---|
| User-control suffix content is rewritten | `src/agent/turn_runtime.rs::assemble_prompt_cache_request` passes the suffix to `crates/codegg-core/src/model_profile/policy.rs::push_control_instruction` on an empty `Vec`. That helper wraps the payload as `"Instruction: {content}"` when pushing a user control message; the existing `prompt_cache_layout_uses_user_control_policy_or_falls_back_safely` test asserts the wrapped text. | The suffix content is not exact and differs from the legacy flattened prompt, violating the plan's content-exactly-once and precedence invariants. |
| Stable prefix can be mutated by later control injection | With a stable-only layout (`layout.suffix` empty) and a profile with `prefers_user_control_messages`, `assemble_prompt_cache_request` inserts `System(stable_prefix)` at `messages[0]`; later `push_control_instruction` finds the first `System` and appends `\n\n{content}` to it on avoiding profiles. The `src/agent/loop.rs::run_inner` `request.system.take()` block also appends security hints and pending steer to `request.system` (the stable prefix in the user-control path); `context_runtime::prepend_continuation_projection` merges into the first `System`; `context_runtime::{normalize_single_frame_tail,inject_todo_reminder_tail}`, `turn_completion::summarize_budget_stop` and the named `loop.rs` sites call `push_control_instruction`; `follow_up.rs::inject_pending_notifications` pushes late `System` messages directly. | The cache-stable prefix changes within a turn, defeating the layout and diverging from the planned immutable stable prefix. |
| Wire markers are not bound to stable-prefix content | `crates/codegg-providers/src/wire.rs::apply_prompt_cache_hints` inserts `request.system` when no System exists or annotates the first System message when `system_breakpoint` is true, without checking that content is the stable prefix; `ProviderPromptCacheHints` has no stable-prefix witness. | A direct/mismatched hint can annotate a volatile or unrelated System message, and the marker is not evidence of the stable-prefix boundary. |
| Bound accounting and zero bound are wrong | The same function decrements `remaining` for the tool marker but not after the system marker. `assemble_prompt_cache_request` tests only `max_breakpoints.is_none()` for `ExplicitBreakpoints`, so `Some(0)` still splits the request into a non-legacy layout while emitting no marker; `AutomaticPrefix` with `Some(0)` is also not rejected as malformed. | Over-bound/under-counted hint accounting and a content-layout change with zero cache budget; malformed or zero-bound hints do not fail closed to legacy. |
| Capability is resolved by provider id only | `src/agent/turn_runtime.rs` reads `ProviderCapabilities::for_provider(provider.id())`; `crates/codegg-providers/src/provider_core.rs::for_provider` keys only on the provider id and `ProviderCapabilities::default` has `None`; there is no route declaration or resolver. | The original plan required resolving cache behavior conservatively per route within gateways/compatible providers; an id-only declaration could opt in every route on that adapter without route-specific wire evidence. |
| Required §10 test matrix remains incomplete | Missing integrated real `PromptCompiler::compile` two-request stable-prefix test, provider wire encode round-trip for markers/usage, byte-identical non-opted baseline snapshots, restart/reconnect, contention/cancellation, security/negative malformed/over-bound hints, route-mismatch coverage and a packer-disabled focused test. Existing layout tests construct synthetic `CompiledPrompt` values directly and `prompt_cache_layout_preserves_content_order_hashes_and_fingerprint` uses a literal `fingerprint: "unchanged-fingerprint"` rather than exercising `PromptCompiler::compile`; the fingerprint assertion is tautological. | The defects above survived because tests exercised helpers with fabricated inputs and expectations that matched the implementation rather than the contract. |
| Verification command names the wrong crate | The original plan §11 runs `cargo test -p codegg --lib model_profile`, which selects 0 tests because the model-profile policy tests live in `codegg-core`; the closure records the 0-test result as low rather than correcting the target. | The required command supplies no evidence for the profile placement policy. |

## 4. Invariants that must not regress

- **No live claim and no production opt-in.** Every production adapter keeps
  `PromptCacheMode::None` and `max_prompt_cache_breakpoints: None`. No wire-capture evidence,
  authorization, budget or live provider request is created by this milestone. EFF003 stays
  blocked until fresh-authorized paired qualification exists.
- **One compiler, exact content.** `PromptCompiler` remains the sole prompt entry point.
  Every non-empty block appears exactly once, verbatim and in relative order; concatenating
  the emitted locations in order with `"\n\n"` (the same join as `flatten_prompt_blocks`)
  reproduces the prior flattened content. `CompiledPrompt.text`, block hashes and
  `CompiledPrompt.fingerprint` remain unchanged for identical input.
- **Profile role policy is binding.** A profile that avoids late system messages receives
  no late system message from the layout or split control-injection path, and layout falls
  back to legacy flattened system with no hints when no compatible placement exists. When
  a split cache boundary is active, later control injection must not merge into, replace or
  edit the stable-prefix System message: avoiding profiles receive a separate `User`
  control message (existing `"Instruction: {content}"` wrapper for runtime controls), and
  allowing profiles receive a separate late `System` message. Non-split requests keep
  `push_control_instruction` runtime-nudge semantics unchanged.
- **Conservative capability.** Capability resolves only from an exact route declaration
  (`provider_id` plus exact `model`) through a pure resolver; unknown, gateway, compatible
  and unverified routes stay `None`; no model-name substring inference; a route-level opt-in
  never leaks to another route on the same adapter. The production declaration list is
  empty, `ProviderCapabilities::default()`/`for_provider` stay conservative (`None`), and
  native deferral flags remain unchanged.
- **Markers only on eligible prefix content.** Explicit markers appear only at eligible
  tools → system → messages boundaries, bound by an exact content-hash witness to the
  stable-prefix System message actually emitted, within the adapter's declared bound
  (`min(max_breakpoints, 4)`), never on volatile/never-cache or arbitrary System content,
  and never drop content. The wire layer never inserts a System message to manufacture a
  marker; the tool marker is placed only on the last tool declaration.
- **Usage semantics unchanged.** Missing cache-write remains `None`, reported zero stays
  `Some(0)`, ambiguous dual counters stay unavailable, totals unchanged; no persisted schema
  or protocol change.
- **Packer disabled and authority unchanged.** The context packer stays
  observation-only/disabled; permissions, tool surface, broker, plan mode and ceilings are
  untouched; no durable cache state or new config key is added. The existing
  `agent::context_runtime` packer tests (`context_packer_enabled_observe_only_false_does_not_mutate_request`,
  `context_packer_observe_helper_does_not_mutate_request`) must keep passing and a focused
  assertion for this change must be cited or added.

## 5. Scope

### In scope

- `src/agent/turn_runtime.rs::assemble_prompt_cache_request` request assembly for opted-in
  modes, including exact suffix placement, the stable-prefix hash witness, zero-bound
  fallback and route-resolver use.
- `src/agent/context_runtime.rs` for the split-aware control-placement helper and
  `src/agent/loop.rs`, `src/agent/follow_up.rs`, `src/agent/turn_completion.rs` where
  existing control injection or System-frame handling must not mutate a split stable
  prefix (including extraction of the `request.system.take()` block into a testable
  helper).
- `src/agent/prompt.rs` only if layout metadata needed for exact-boundary marking changes;
  block text, kinds, cache classes, hashes and fingerprint stay unchanged.
- `crates/codegg-providers/src/provider_core.rs` for `ProviderPromptCacheHints` witness
  field, shared stable-prefix hash helper and route declaration/resolver, and
  `crates/codegg-providers/src/wire.rs` for witness-bound markers, removal of the
  System-insertion branch, breakpoint accounting and zero-bound handling.
- Focused/integration tests in those crates and the corrected verification commands.
- `architecture/{cache-aware-context.md,provider.md,agent.md}`, matching skills and a dated
  closure/validation note; no production adapter opt-in.

### Explicitly out of scope

- Opting in any production provider adapter or route; live provider calls, wire captures
  requiring credentials, fresh authorization or budget.
- Activating the context packer, compaction, token budgets or projection caps.
- Changing model-profile policy, `push_control_instruction` behavior for existing non-split
  runtime control nudges, prompt text, block kinds or cache-class assignment; adding any
  production route declaration.
- Persisted cache state, config keys, protocol/DTO changes, storage schema or
  `eggpool-wire` ownership/type changes.
- EFF004 progressive tool disclosure, tool ranking, prompt compression or duration
  acceptance.

## 6. Required production changes

### Core/domain

- **Exact user-control suffix emission.** Emit `layout.suffix` directly as one
  `Message::User` with one `ContentPart::Text` whose text is exactly `layout.suffix` (no
  `"Instruction: "` prefix), inserted at the same position the current branch computes
  (`messages.iter().rposition(User)` or end). Do not call `push_control_instruction` or its
  substring-based dedupe/merge for prompt blocks. Emitted prompt locations in order —
  `request.system` or `System` message stable prefix first, then the suffix message — when
  joined with `"\n\n"` must equal `compiled_prompt.text` (same join as
  `flatten_prompt_blocks`). Leave `push_control_instruction` behavior unchanged for existing
  loop/runtime control nudges and their tests.
- **Immutable stable prefix.** Add `stable_prefix_sha256: Option<String>` to
  `ProviderPromptCacheHints` (default `None`) carrying the SHA-256 hex of the exact stable
  prefix text; add one shared hash helper in `codegg-providers` (for example
  `prompt_cache_prefix_sha256`) used by both root assembly and the wire layer so the two
  computations cannot diverge. Define a helper such as
  `split_prompt_cache_active(&ChatRequest) -> bool` (in the agent request path) that is true
  only when the hints' mode is not `None`, `stable_prefix_sha256` is present, and the hash
  matches `request.system` when `Some` or the first `System` message text when
  `request.system` is `None`. For a split request, `src/agent/loop.rs::run_inner` must not
  append security hints or pending steer to `request.system`: insert the stable prefix
  unchanged as `System` at `messages[0]` when `request.system` is `Some`, keep the existing
  stable-prefix `System` unchanged when it is `None`, and emit the security hints and steer
  as separate control messages through a new split-aware wrapper
  `push_control_after_cache_boundary` in `src/agent/context_runtime.rs`.
- **Split-aware control placement.** `push_control_after_cache_boundary(messages, profile,
  content, split_cache_boundary)` keeps the existing `content_already_present` dedupe, then:
  for non-split requests delegates exactly to `push_control_instruction`; for split requests
  it never reads or writes existing System messages — it pushes a separate `Message::User`
  with one `ContentPart::Text { text: "Instruction: {content}" }` when
  `should_avoid_late_system_messages(profile)` is true, otherwise a separate
  `Message::System { content }`. Route every turn-path control/System injection site
  through this wrapper (passing the split state): `push_control_instruction` callers in
  `src/agent/loop.rs` (`run_inner` plan spine, max-steps termination and the other loop
  sites), `src/agent/context_runtime.rs` (`normalize_single_frame_tail`,
  `inject_todo_reminder_tail`, `inject_installed_continuation_for_turn` /
  `prepend_continuation_projection`), `src/agent/turn_completion.rs::summarize_budget_stop`
  and direct late-System pushes in `src/agent/follow_up.rs::inject_pending_notifications`.
  If a path cannot preserve the prefix (for example a System-frame rewrite such as
  `normalize_single_frame_tail`), it must skip/replace only non-prefix frames or place its
  content after the prefix; it must never merge into, replace or remove the stable prefix.
- **Extract the initial system-controls block for testing.** Factor the `request.system.take()`
  block in `src/agent/loop.rs::run_inner` into a helper (for example
  `apply_initial_system_prompt_controls`) taking the request, model profile, security hints
  text and pending steer; non-split behavior must be byte-identical to today, split behavior
  follows the rule above, and a unit test must exercise the extracted helper plus an
  integrated path with real `PromptCompiler::compile` output.
- **Fail-closed fallback and bounds.** `ExplicitBreakpoints` requires
  `max_breakpoints.is_some_and(|n| n > 0)`: both `None` and `Some(0)` fail closed to legacy.
  `AutomaticPrefix` with `Some(0)` is also a malformed bound and fails closed to legacy (it
  normally uses `None`). Unsupported/malformed placements, existing foreign System
  messages, or any layout that cannot keep exact content and profile semantics must use
  legacy flattened system and emit `ProviderPromptCacheHints::default()`. `None` stays
  byte-identical legacy. A split layout must never be emitted without a usable cache
  mode/marker plan.
- **Route-conservative capability resolution (concrete mechanism).** In
  `crates/codegg-providers/src/provider_core.rs`, add a `PromptCacheRouteDeclaration` (or
  `PromptCacheRoute`) struct containing `provider_id`, exact `model`, `mode` and
  `max_breakpoints: Option<usize>`, plus a pure resolver
  `resolve_prompt_cache_route(provider_id: &str, model: &str, declarations: &[PromptCacheRouteDeclaration])
  -> (PromptCacheMode, Option<usize>)` that returns the first declaration matching both
  `provider_id` and exact `model`, otherwise `(PromptCacheMode::None, None)`. No substring
  or prefix inference, no fallback to `ProviderCapabilities` prompt fields. Export a
  production `const PROMPT_CACHE_ROUTES: &[PromptCacheRouteDeclaration] = &[]` (empty);
  `ProviderCapabilities::default()`/`for_provider` keep `PromptCacheMode::None` and `None`
  breakpoints. `src/agent/turn_runtime.rs` resolves the turn's capability with
  `resolve_prompt_cache_route(provider.id(), &model_name, PROMPT_CACHE_ROUTES)` instead of
  reading `ProviderCapabilities::for_provider(provider.id())` prompt fields; tests call the
  resolver with local declaration slices to prove exact-match/no-leak behavior and assert
  `PROMPT_CACHE_ROUTES` is empty and every production adapter stays `None`. Document that
  endpoint-specific route identity does not exist at this layer; a future route requiring
  it must add that identity first. No production route opts in without wire-capture
  evidence.
- **Exact boundary marker binding.** `apply_prompt_cache_hints` takes only the canonical
  request and hints (no `request.system` parameter). Remove the wire-layer branch that
  inserts `request.system` into `request.messages`; the wire layer never creates a System
  message. A system marker is placed only when `hints.mode == ExplicitBreakpoints`,
  `hints.system_breakpoint` is true, `hints.stable_prefix_sha256` is `Some`, a first
  canonical `System` message exists, and the hash of that message's text content (all text
  blocks in order joined with `"\n\n"`, computed with the shared helper) equals the
  witness. On mismatch, missing witness or missing System message, place no system marker;
  the tool marker is independent and still placed when tools exist and budget remains. The
  tool marker is placed only on the last tool declaration. Never annotate volatile/
  never-cache blocks, arbitrary System messages or messages (no message markers are added
  in this milestone).
- **Breakpoint accounting and bound.** `apply_prompt_cache_hints` computes
  `remaining = hints.max_breakpoints.min(MAX_CANONICAL_PROMPT_CACHE_BREAKPOINTS)` and
  returns immediately for non-`ExplicitBreakpoints` modes or a zero bound. Priority is
  tools → system → messages (tools highest): place the tool marker on the last tool when
  tools exist and `remaining > 0`, then decrement `remaining` after the placed marker;
  place the system marker only when the witness check above passes and `remaining > 0`, then
  decrement `remaining` after the placed marker. Any future message marker follows the
  same rule. When the bound is reached, omit the lowest-priority optional marker without
  dropping content. `system_breakpoint` must reflect a real stable-prefix boundary and
  matching witness, not merely a non-empty prefix boolean.
- **No usage changes.** Cache-write normalization remains as implemented; keep the
  existing missing-vs-zero and ambiguous-field behavior and add regression tests rather
  than altering totals.

### Storage and migrations

None. No database, migration, persisted cache, durable hints or new serialized state.

### Protocol and DTOs

No production protocol or frontend DTO changes. Internal provider hint/layout carriers
remain bounded and non-serialized outside request conversion. If a fix requires changing
canonical `eggpool-wire` types or ownership, stop for an ADR.

### Runtime and concurrency

Layout and hints are computed per request from immutable compiled blocks and the resolved
profile; no shared mutable cache state is introduced. Concurrent sessions compile and
assemble independently. Cancellation or provider failure leaves no partial state and no
stale hint marker for a later request. A provider route change recomputes capability and
layout from the new route; nothing from a previous route carries over.

### Frontend or operator surface

No frontend change. Existing usage surfaces keep unavailable distinct from reported zero;
no new user-visible toggle or config key is added.

### Security and authorization

- No authority change: cache hints never include denied/hidden tool definitions or
  suppressed content; tool surface and broker tests remain unchanged.
- Never write credentials, headers, raw prompts or cache keys into markers, logs or
  receipts; test fixtures remain secret-free and content-free where they are receipts.
- Malformed/over-bound/zero-bound hints fail closed without panic or content loss; no
  cross-session state.

### Documentation and static guards

- Update `architecture/cache-aware-context.md`, `architecture/provider.md` and
  `architecture/agent.md` to state exact suffix content, stable-prefix immutability,
  exact-boundary marker binding, bound/zero fallback, route-conservative capability and
  that all production routes remain `None`.
- Update `.opencode/skills/context/SKILL.md`, `.opencode/skills/provider-auth/SKILL.md`
  and `.opencode/skills/agent/SKILL.md` with path/symbol citations and a fresh dated
  `## Source verification`; keep `docs/providers.md` aligned only if user-visible behavior
  changes (none expected).
- Append a dated post-closure review correction to
  `plans/closure/harness-token-efficiency-and-latency-corrective/003-status.md` and record
  this corrective in roadmap/registry; do not rewrite prior history. Run
  `python3 scripts/check_first_party_skills.py` and planning guards. Do not edit generated
  assets or `architecture/tool-catalog.md`.

## 7. Ordered work packages

### Work package A — Exact content and profile-safe request assembly

Intent: make opted-in request assembly preserve exact prompt content and keep the stable
prefix immutable while respecting profile role policy.

Required changes:

- Emit the suffix as one `Message::User` with a single Text part whose text is exactly
  `layout.suffix` at the current user-control position; do not call
  `push_control_instruction` and do not add `Instruction: `.
- Add `ProviderPromptCacheHints.stable_prefix_sha256` and the shared
  `prompt_cache_prefix_sha256` helper; add `split_prompt_cache_active` and
  `push_control_after_cache_boundary`; extract the `run_inner` `request.system.take()`
  block into a testable helper; route every split-relevant control/System injection site
  through the wrapper so the stable prefix is never merged into or rewritten.
- Make `ExplicitBreakpoints` with `None`/`Some(0)` and `AutomaticPrefix` with `Some(0)`
  fall back to legacy; keep `None` byte-identical legacy; unsupported placements fall back
  to legacy with default hints.

Acceptance evidence:

Tests in `src/agent/turn_runtime.rs` and `src/agent/context_runtime.rs` use real
`PromptCompiler::compile` output and the extracted initial-controls helper/
`push_control_after_cache_boundary` to prove verbatim content once with `"\n\n"`
concatenation, stable prefix bytes unchanged across turns and control injections, a
separate User control message (not a late System message or prefix merge) for avoiding
profiles, and legacy output when placement is unavailable or the bound is zero.

### Work package B — Boundary-bound markers, accounting and conservative routes

Intent: ensure explicit hints mark only the exact stable prefix within bounds and cannot
opt in an unverified route.

Required changes:

- Bind the system marker to the exact stable prefix via `stable_prefix_sha256`, fail
  closed (no system marker, no insertion) on mismatch/missing witness/missing System, and
  never annotate an unrelated first System or volatile content; mark only the last tool.
- Correct budget decrement after every placed marker, zero-bound fallback and priority
  order tools → system → messages; keep canonical cap 4; zero bound emits nothing.
- Add `PromptCacheRouteDeclaration` plus `resolve_prompt_cache_route` in
  `crates/codegg-providers/src/provider_core.rs`, production
  `PROMPT_CACHE_ROUTES = &[]`, exact `(provider_id, model)` matching with no substring
  inference, and tests across matching/mismatched/gateway/compatible/unknown routes and
  route changes; assert every production adapter and `for_provider` stays `None`.

Acceptance evidence:

Direct wire tests in `crates/codegg-providers/src/wire.rs` with matching/mismatched/missing
witness and foreign System messages prove only the exact stable prefix is marked and no
System is inserted; max 0/1/2/4 cases respect order and bound and decrement after the
system marker; route-mismatch/matching tests in `provider_core.rs` return
`(None, None)`/the declared value with no leak; non-opted wire snapshots are
byte-identical.

### Work package C — Complete the original §10 test matrix

Intent: replace synthetic/fixture coverage with tests that would have caught the
defects above and satisfy the original plan's required test classes.

Required changes:

- Add an integrated two-request stable-prefix test in `src/agent/turn_runtime.rs` using
  real `PromptCompiler::compile` and changing Git/LSP/memory/goal runtime blocks; assert
  literal stable-prefix/suffix contents, `stable_prefix + "\n\n" + suffix == compiled.text`,
  identical fingerprint for identical input and change for a changed block.
- Add a loop/control-injection integration test exercising the extracted initial-controls
  helper or `push_control_after_cache_boundary` with split hints for avoiding and allowing
  profiles; add a packer-disabled focused test (or cite and keep green the existing
  `context_packer_enabled_observe_only_false_does_not_mutate_request` and
  `context_packer_observe_helper_does_not_mutate_request` tests in
  `src/agent/context_runtime.rs`).
- Add a provider wire encode round-trip naming `WireSurface::AnthropicMessages` that
  constructs a request with a System message and witness, asserts encoded marker fields
  in the Anthropic JSON body, and asserts missing/zero/nonzero cache-write usage
  normalization; add non-opted request byte snapshots and route-change/restart tests.
- Add concurrency/isolation, cancellation, malformed/over-bound/zero-bound hints, and
  negative authority/profile tests; replace the synthetic literal-fingerprint layout test
  with real-compiler layout content and fingerprint-stability assertions.

Acceptance evidence:

The new tests reproduce the old defects failing before the fix and pass after; every §10
class is represented and all existing focused suites pass.

### Work package D — Documentation, verification target and closure reconciliation

Intent: align docs/closure/roadmap/registry and the verification command with the corrected
behavior without claiming any production opt-in or live result.

Required changes:

- Update architecture docs/skills and confirm the EFF003 closure addendum (the
  `003-status.md` post-closure review correction already exists; keep it and link EFF006
  without duplicating it); record the corrected `cargo test -p codegg-core model_profile`
  target alongside the original wrong target.
- EFF006 is already registered in roadmap §12 and `plans/registry.md`; this readiness
  review moves it from proposed to ready in the plan header, roadmap §12 and registry;
  keep EFF003 blocked and the corrective closure record at
  `plans/closure/harness-token-efficiency-and-latency-corrective/006-status.md`.

Acceptance evidence:

Guards pass; docs state production routes remain `None`; all recorded commands are actual
runs with baseline failures reported honestly.

## 8. Failure, cancellation, restart and contention semantics

- A malformed, zero-bound, over-bound, foreign-system, mismatched-witness or
  unsupported-profile request falls back to legacy with no hints or omits the
  lowest-priority optional marker (or the system marker on witness mismatch); it never
  panics, inserts a System message, drops content or rewrites text.
- Each request derives layout/hints from its own immutable compiled prompt, route
  resolution and resolved profile; there is no shared cache state. Split-aware control
  injection never touches existing System messages. A cancelled or failed provider request
  leaves no marker/layout state for the next request.
- A process/session reconstruction recomputes the same layout/hints from current blocks; a
  route change does not reuse a previous route's capability or hint state.
- Concurrent sessions with different runtime context and scratch paths cannot bleed
  prefix, suffix or markers across requests.

## 9. Compatibility and migration

- All non-opted adapters keep existing flat system text and wire bytes; production
  capability remains `None` everywhere, `PROMPT_CACHE_ROUTES` is empty and
  `ProviderCapabilities::for_provider` keeps `None` prompt fields.
- `PromptCompiler` text, block kinds, cache classes, content hashes and fingerprint remain
  unchanged; `CompiledPrompt.text` remains the legacy path.
- `ProviderPromptCacheHints` gains the additive internal `stable_prefix_sha256` field with
  default `None`; no serialized/protocol state carries it.
- `push_control_instruction` behavior for existing non-split callers/tests remains
  unchanged; split requests use `push_control_after_cache_boundary`; model-profile flags
  and policy are untouched.
- Usage normalization and cache-write availability remain as implemented; no persisted
  schema, config or protocol fixture changes.
- The original EFF003 plan and closure history are preserved; corrections are appended with
  dates and linked to this plan.

## 10. Required tests

### Focused unit tests

- `src/agent/turn_runtime.rs`: user-control suffix assembly emits one `Message::User` whose
  single Text part is exactly `layout.suffix` (no `Instruction:` prefix) at the expected
  position; emitted locations joined with `"\n\n"` equal `compiled_prompt.text`;
  `stable_prefix_sha256` is set and matches the stable prefix; `push_control_instruction`
  behavior for non-split runtime nudges still passes its existing tests.
- `src/agent/context_runtime.rs`: `split_prompt_cache_active` true only for mode != None +
  matching witness + matching `request.system`/first System; `push_control_after_cache_boundary`
  for a split request never mutates the stable prefix and pushes a separate User control
  message (avoiding profile) or separate System message (allowing profile); non-split
  delegates to `push_control_instruction` unchanged; the extracted initial-controls helper
  with security hints + pending steer keeps the prefix byte-identical and emits controls
  separately; stable-only avoiding-profile assembly plus later control injection leaves
  the stable system content byte-identical.
- Explicit zero/absent breakpoint bounds (`ExplicitBreakpoints` `None`/`Some(0)`,
  `AutomaticPrefix` `Some(0)`) and unsupported placements return legacy system and default
  hints; `None` returns byte-identical legacy; invalid/foreign System input yields no
  marker and no content loss.
- `apply_prompt_cache_hints` (in `crates/codegg-providers/src/wire.rs`): system marker only
  on an existing first System whose text hash equals `stable_prefix_sha256`; no marker on
  mismatched/volatile/foreign System; no System insertion (a request with only
  `request.system` gets no system marker from the hint layer); tool marker only on the last
  tool when tools exist; max-breakpoint cases for tool+system including bound 1, 2 and
  canonical cap 4 with decrement after the system marker; zero bound emits nothing;
  ordering tools → system → messages; `system_breakpoint` alone does not mark.
- Capability (`provider_core.rs`): `resolve_prompt_cache_route` exact `(provider_id, model)`
  match returns the declared mode/bound only for the exact route; mismatch/gateway/
  compatible/unknown routes return `(None, None)`; no model-name substring inference;
  `PROMPT_CACHE_ROUTES` is empty; `ProviderCapabilities::default`/`for_provider` remain
  `None` for all production adapters.
- `PromptCompiler` layout: stable prefix contains only `StablePrefix` blocks in order;
  suffix contains slow/volatile/never-cache blocks in order; `stable_prefix + "\n\n" +
  suffix == compiled.text`; hashes/fingerprint unchanged for identical input and fingerprint
  differs for a changed block using real `PromptCompiler::compile`, not a literal
  fingerprint self-comparison.
- Usage (`context::usage_normalize`): missing cache-write `None`, reported zero `Some(0)`,
  nonzero accurate, ambiguous dual fields unavailable, total tokens unchanged; cached-read
  clamping unchanged.

### Integration tests

- `src/agent/turn_runtime.rs`: real `PromptCompiler::compile` builds two consecutive
  requests for the same session with changing Git/LSP/memory/goal blocks; for a
  test-declared capability and compatible profile the stable tool/system prefix is
  byte-identical and only suffix changes; for `None` the same fixture keeps legacy output
  byte-identical; layout literal assertions replace the synthetic fingerprint check.
- Loop/control-injection integration test (extracted initial-controls helper or
  `push_control_after_cache_boundary` plus the real assembly path) proves the stable
  prefix is unchanged after security hints/steer/plan-spine/continuation injection for
  both avoiding and allowing profiles; avoiding profiles receive no late System message.
- `crates/codegg-providers/src/wire.rs`: encode round-trip naming
  `WireSurface::AnthropicMessages` for an explicit-hints request with matching witness
  produces the expected marker fields in the encoded JSON body at tool and system
  locations and preserves bound/order; responses with missing, zero and nonzero
  cache-write counts normalize distinctly; no marker on volatile/mismatched content.
- Request snapshots for non-opted adapters match baseline fixtures byte-for-byte; the loop
  request path with real assembly keeps exact prompt content once; packer-disabled
  focused assertion passes (`context_packer_enabled_observe_only_false_does_not_mutate_request`,
  `context_packer_observe_helper_does_not_mutate_request` in `src/agent/context_runtime.rs`
  or a new explicit test).

### Restart and recovery tests

- After simulated session/process reconstruction, a fresh request recomputes the same
  stable prefix/witness/hints from current blocks; no persisted cache state exists.
- A provider failure does not alter subsequent request content; changing provider/model
  route between requests recomputes capability through `resolve_prompt_cache_route` to
  `None`/conservative and leaks no previous hints or witness.

### Contention and cancellation tests

- Concurrent assembly for two sessions with different scratch paths/runtime context yields
  independent prefixes, markers and suffixes with no bleed.
- Cancelling a provider request after construction leaves no shared state, lock or partial
  cache plan; the next request is deterministic.

### Security and negative tests

- Cache markers never appear on hidden/denied tool definitions or suppressed content;
  authority/surface tests remain unchanged.
- A forbidden-late-system profile never receives one; unsupported placement falls back to
  legacy without markers; malformed/missing-witness/mismatched-witness/over-bound/
  zero-bound hints fail closed without panic or System insertion.
- The wire layer never inserts a System message; split control placement never merges into
  or replaces the stable prefix; captures/receipts contain no credentials, headers or raw
  prompt content.

### Migration and compatibility tests

- Existing capability constructors and provider tests compile with `Default` hints
  (`stable_prefix_sha256: None`) and `ProviderCapabilities::default`; every non-opted
  adapter fixture keeps baseline wire bytes; `PROMPT_CACHE_ROUTES` remains empty.
- Usage normalization preserves existing clamped cached-read and reported-zero semantics;
  no persisted schema/config fixture changes.

## 11. Required verification commands

```bash
cargo test -p codegg-providers --lib provider_core
cargo test -p codegg-providers --lib wire
cargo test -p codegg --lib agent::prompt
cargo test -p codegg --lib agent::turn_runtime
cargo test -p codegg --lib agent::context_runtime
cargo test -p codegg --lib context::usage_normalize
cargo test -p codegg-core model_profile
python3 scripts/check_provider_wire_boundary.py
python3 scripts/check_provider_wire_cutover.py
python3 scripts/check_first_party_skills.py
cargo fmt --all -- --check
git diff --check
scripts/verify.sh quick
scripts/verify.sh scoped
```

`scripts/verify.sh scoped` is expected to abort on two pre-existing `agent::registry`
built-in-count tests unrelated to EFF006; record those two failures honestly as baseline
outcomes rather than claiming a green scoped run or a regression. The original plan's
`cargo test -p codegg --lib model_profile` is superseded for this feature by
`cargo test -p codegg-core model_profile` because the latter selects the actual policy
tests; record both the original 0-test result and the corrected result. No live provider
or candidate qualification command is part of this corrective.

## 12. Documentation updates

- `architecture/cache-aware-context.md`: clarify exact suffix content in user-control
  placement (no `Instruction:` prefix; `"\n\n"` emitted-location concatenation), immutable
  stable prefix via split-aware control placement, witness-bound exact marker binding and
  zero-bound legacy fallback; keep packer disabled.
- `architecture/provider.md`: document the `PromptCacheRouteDeclaration`/
  `resolve_prompt_cache_route` exact `(provider_id, model)` resolver, empty
  `PROMPT_CACHE_ROUTES`, bound accounting/order (tools → system → messages, decrement after
  each marker, cap 4), witness binding without System insertion, and that all production
  routes remain `None`.
- `architecture/agent.md`: document profile placement, `stable_prefix_sha256` split
  detection, `push_control_after_cache_boundary`, the extracted initial-controls helper
  and loop control-injection immutability/fallback behavior; keep `push_control_instruction`
  semantics for non-split paths.
- `.opencode/skills/{context,provider-auth,agent}/SKILL.md`: concise updated guidance with
  path/symbol citations and fresh dated `## Source verification`.
- `plans/closure/harness-token-efficiency-and-latency-corrective/003-status.md`: the dated
  post-closure review correction already exists; keep it linking EFF006 and do not
  duplicate it; status remains blocked. The corrective closure record is
  `plans/closure/harness-token-efficiency-and-latency-corrective/006-status.md`.
- `plans/subsystems/harness-token-efficiency-and-latency-corrective-addendum.md` and
  `plans/registry.md`: EFF006 is already registered; after this readiness review its
  status is `ready` (plan header `ready for handoff`), not proposed.
- No generated assets, `architecture/tool-catalog.md`, or production config docs changes
  unless user-visible behavior changes (none expected).

## 13. Acceptance criteria

1. Opted-in request assembly emits prompt blocks verbatim exactly once in order; the
   user-control suffix is one exact `layout.suffix` message with no synthetic prefix;
   emitted locations joined with `"\n\n"` equal `compiled_prompt.text`;
   `CompiledPrompt.text`/fingerprint remain stable for identical input and change for a
   changed block.
2. A profile that avoids late system messages never receives one from layout or split
   control injection; the stable-prefix System content is never merged into, replaced or
   rewritten by later loop control injection (split controls are separate User/System
   messages); unsupported placements fall back to legacy with no hints.
3. Explicit markers bind only to the exact stable-prefix System message via
   `stable_prefix_sha256` and to the last tool declaration, never to volatile/foreign
   content; the wire layer inserts no System message; markers respect tools → system →
   messages order, decrement after every placement and stay within
   `min(max_breakpoints, 4)`; zero/absent/malformed bounds and witness mismatch fail closed
   without content loss.
4. Capability resolution is route-conservative through
   `resolve_prompt_cache_route(provider_id, model, PROMPT_CACHE_ROUTES)`: exact match only,
   unknown/gateway/compatible routes are `(None, None)`, route opt-ins do not leak, no
   model-name inference, `PROMPT_CACHE_ROUTES` is empty, and every production adapter and
   `ProviderCapabilities::for_provider` remains `None` with no wire changes.
5. Every missing original §10 test class exists and passes, including real compiler
   integration, extracted initial-controls/split-control tests, Anthropic Messages wire
   round-trip, non-opted byte snapshots, restart, contention, cancellation,
   security/negative, packer-disabled and migration/compatibility tests; the synthetic
   literal-fingerprint test is replaced.
6. Usage missing-vs-zero semantics, totals, context-packer-disabled state, model-profile
   policy, non-split `push_control_instruction` behavior, permissions/tool surface and
   persisted schema/config remain unchanged.
7. Docs, skills, closure addendum, roadmap and registry agree; guards pass; the corrected
   `cargo test -p codegg-core model_profile` command is recorded and all results are
   reported honestly without live claims.

## 14. Stop conditions

Stop and report rather than improvise when:

- a fix requires changing `push_control_instruction` semantics or model-profile policy for
  existing non-split runtime nudges;
- a fix requires changing shared `eggpool-wire` types/ownership, persisted schema,
  protocol or config authority; register an ADR instead;
- an adapter opt-in would need wire-capture evidence, fresh authorization/budget or a live
  provider run that does not exist; keep it `None` and report blocked;
- preserving exact content or profile placement cannot be achieved without rewriting
  prompt text, dropping content or changing block cache classes;
- scope would expand into EFF004 disclosure, packer activation, compaction or learned
  ranking.

## 15. Closure evidence required

- Corrective closure record at
  `plans/closure/harness-token-efficiency-and-latency-corrective/006-status.md`.
- Requirement-to-evidence matrix for §13 and every finding above, including which old
  tests encoded the defects and the new failing-before/passing-after evidence.
- Exact commands and results, separating offline verification from the still-blocked
  EFF003 live qualification; record both the original 0-test command and corrected
  `cargo test -p codegg-core model_profile` result, plus the new
  `agent::context_runtime` target and expected scoped baseline failures.
- Evidence that all production adapters remain `None`, `PROMPT_CACHE_ROUTES` is empty,
  non-opted wire bytes are unchanged, the extracted initial-controls helper and split
  control placement preserve the stable prefix, the Anthropic Messages wire round-trip
  carries witness-bound markers, the packer-disabled tests pass, and exact
  content/profile invariants hold.
- Updated docs/skills/closure/roadmap/registry with dated source verification and no live
  claim.

## 16. Handoff notes

- Start from the current working tree on baseline `923d39792a225466b3bba12f9009cfff4363a374`;
  do not commit unless the owner asks.
- Preserve prior user changes and historical closure/validation records; append dated
  corrections only.
- Keep production routes `None`. A test-only/synthetic capability fixture may exercise the
  opted-in path; never add an unverified production opt-in.
- Do not "fix" the user-control test by keeping `Instruction:`; the exact-content
  invariant wins and the test must change.
- Do not change `push_control_instruction` for existing loop nudges; solve prefix
  immutability at the split assembly/placement boundary or fall back to legacy.
- `ProviderPromptCacheHints.stable_prefix_sha256` is the only boundary witness; compute it
  with the shared `codegg-providers` helper in both root assembly and wire, and never
  compare raw prefix content or infer capability from model names.
- `apply_prompt_cache_hints` takes no `request.system` and never inserts a System message;
  the loop path materializes `System` at `messages[0]` (including the split user-control
  path) before the wire layer runs.
- `PROMPT_CACHE_ROUTES` stays empty and `ProviderCapabilities::for_provider` stays `None`;
  a future route opt-in needs wire-capture evidence and a route identity that actually
  exists at this layer.
- Keep the split-aware wrapper opt-in by split state only; non-split requests must remain
  byte-identical to today’s control-injection behavior.

## Source verification

**2026-12-24** — read-only review of the working tree at baseline
`923d39792a225466b3bba12f9009cfff4363a374`: checked
`src/agent/turn_runtime.rs` (`assemble_prompt_cache_request`, capability resolution and
prompt-cache tests), `crates/codegg-core/src/model_profile/policy.rs`
(`should_avoid_late_system_messages`, `push_control_instruction`),
`crates/codegg-providers/src/provider_core.rs` (`PromptCacheMode`,
`ProviderPromptCacheHints`, `ProviderCapabilities::for_provider`) and
`crates/codegg-providers/src/wire.rs` (`apply_prompt_cache_hints`), the EFF003 plan/closure
and the named architecture docs/skills; ran focused read-only test counts and guards. No
code changes, production opt-in, live provider call or authorization/budget command was
run.

**2026-12-24 (readiness review)** — re-checked this plan against the working tree before
handoff: `src/agent/turn_runtime.rs::assemble_prompt_cache_request` (user-control suffix via
`push_control_instruction`, hints without a stable-prefix witness, capability resolution
via `ProviderCapabilities::for_provider(provider.id())`), `src/agent/loop.rs::run_inner`
(`request.system.take()` appending security hints and pending steer then inserting
`System` at 0), `crates/codegg-core/src/model_profile/policy.rs::push_control_instruction`
(merging into `messages.first_mut()` on avoiding profiles),
`crates/codegg-providers/src/wire.rs::apply_prompt_cache_hints` (System-insertion branch,
missing system-marker decrement), `crates/codegg-providers/src/provider_core.rs`
(`ProviderPromptCacheHints`, `ProviderCapabilities::for_provider`),
`src/agent/context_runtime.rs` (`prepend_continuation_projection`,
`normalize_single_frame_tail`, `inject_todo_reminder_tail`), `src/agent/follow_up.rs`
(`inject_pending_notifications`), `src/agent/turn_completion.rs::summarize_budget_stop`,
`src/agent/prompt.rs` (`prompt_cache_layout_preserves_content_order_hashes_and_fingerprint`)
and the existing prompt-cache tests in `turn_runtime.rs`/`wire.rs`. Corrected the plan with
the witness/split-control mechanism, exact marker binding, fail-closed bounds, exact route
resolver, concrete test homes/commands and closure/status paths; moved it to
`ready for handoff`. No code changes, production opt-in, live provider call or
provider/authorization/budget command was run.
