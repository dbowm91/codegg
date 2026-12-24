# Harness Token Efficiency and Latency Corrective EFF003 — Closure Status

Status: blocked

Source implementation plan:

- `plans/implementation/harness-token-efficiency-and-latency-corrective/003-provider-prompt-cache-capability-and-request-layout.md`

Source subsystem roadmap:

- `plans/subsystems/harness-token-efficiency-and-latency-corrective-addendum.md` (§7 EFF003, §12)

Repository baseline reviewed: `923d39792a225466b3bba12f9009cfff4363a374`

Implementation commits: none; offline work is a working-tree change on top of the baseline, with no commit made.

## 1. Executive finding

The offline capability, layout and usage seams are complete and tested: `PromptCacheMode` and `ProviderPromptCacheHints` are adapter-owned with conservative `None` defaults; `PromptCompiler` exposes a content-preserving stable-prefix/suffix layout; profile-compatible request assembly places the suffix without late system messages for avoiding profiles and falls back to legacy layout when placement is unavailable; explicit cache markers are bounded and emitted only for `ExplicitBreakpoints`; optional cache-write usage preserves missing versus reported zero.

EFF003 is **blocked**, not closed. No production adapter is opted in because no wire-capture evidence establishes request-marker and usage semantics for a route; every production route remains `PromptCacheMode::None` and emits today's request bytes. EFF002 has no closed pre-registration or authorized baseline, and no fresh explicit authorization or admitted budget exists for a candidate run, so §13.7's paired measurement was not run. No cache gain is claimed.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| §13.1 Conservative cache mode; unknown/unverified/gateway routes are `None` and emit today's request bytes; only wire-capture-verified adapters opt in | `PromptCacheMode` default `None`; `ProviderCapabilities::for_provider` sets `None` for every provider in `crates/codegg-providers/src/provider_core.rs`; tests `prompt_cache_capabilities_remain_none_without_route_evidence`, `explicit_prompt_cache_capability_keeps_its_declared_bound` | Pass; no adapter opted in | No wire-capture evidence exists for any route |
| §13.2 `PromptCompiler` layout separates stable prefix and suffix in exact relative order; content once; `CompiledPrompt.fingerprint` unchanged | `PromptCacheLayout`, `CompiledPrompt::prompt_cache_layout` in `src/agent/prompt.rs`; tests `prompt_cache_layout_preserves_content_order_hashes_and_fingerprint`, `prompt_cache_layout_refuses_noncontiguous_stable_blocks` | Pass offline | Refuses a noncontiguous stable block rather than dropping content |
| §13.3 Opted-in requests keep stable prefix byte-identical across turns; suffix placement obeys model profile without late system messages for avoiding profiles; content/authority/precedence preserved | `assemble_prompt_cache_request` in `src/agent/turn_runtime.rs` using `prefers_user_control_messages`, `should_avoid_late_system_messages`, `push_control_instruction`, with legacy fallback; tests `prompt_cache_layout_keeps_stable_prefix_and_places_late_system_suffix`, `prompt_cache_layout_uses_user_control_policy_or_falls_back_safely`, `prompt_cache_layout_without_stable_prefix_uses_legacy_assembly`, `prompt_cache_layout_preserves_stable_prefix_only_assembly` | Pass offline | Exercised with explicit synthetic capabilities/profiles; production mode is `None` |
| §13.4 Explicit cache hints respect tools → system → messages ordering and adapter bound; no annotation of volatile/never-cache content; no content dropped at bound | `wire::apply_prompt_cache_hints` in `crates/codegg-providers/src/wire.rs` (`MAX_CANONICAL_PROMPT_CACHE_BREAKPOINTS`); test `explicit_prompt_cache_markers_follow_bound_and_stable_system_hint` | Pass offline | Only `ExplicitBreakpoints` emits markers |
| §13.5 Optional cache-write usage distinguishes missing (`None`) from reported zero (`Some(0)`); totals/usage semantics unchanged; no persisted schema | `TokenUsage::cache_write_tokens`, `wire::token_usage`, `EventProcessor::cache_write_tokens`, `normalize_from_finish` in `src/context/usage_normalize.rs`; tests `cache_write_usage_preserves_missing_zero_and_ambiguous_counts`, `missing_cached_tokens_normalizes_to_none`, `normal_values_pass_through`, `zero_cache_counts_pass_through`, `total_tokens_excludes_cache_write_counts` | Pass offline | Ambiguous/conflicting cache-write counters remain unavailable |
| §13.6 Context packer remains disabled/observation-only; no compaction or budget change | `src/agent/context_runtime.rs` changes only usage field plumbing; no packer active-mode change; `architecture/cache-aware-context.md` updated | Pass | Compaction and budget unchanged |
| §13.7 Fresh-authorized EFF002 paired measurement shows correctness/protected controls hold and predeclared token/cache criterion improves | No EFF002 baseline, no fresh explicit authorization or admitted budget, no wire-capture-verified adapter opted in | **Blocked / not run** | Criterion explicitly unmet; milestone does not claim completion |
| §13.8 §11 commands pass or failures reported; docs/skills source verification current | Verification table below; architecture docs and skills dated 2026-12-24 | Pass offline with baseline failures and zero-test filter reported | No live provider command run |

## 3. Production implementation evidence

Changed paths:

- Provider capability and wire: `crates/codegg-providers/src/lib.rs`, `provider_core.rs`, `responses_api.rs`, `wire.rs`.
- Prompt layout and request assembly: `src/agent/prompt.rs`, `src/agent/turn_runtime.rs`.
- Usage plumbing: `src/agent/processor.rs`, `src/agent/context_runtime.rs`, `src/context/usage_normalize.rs`.
- Test initializers updated for the new optional field: `src/host/turn.rs`, `tests/agent_loop/agent_loop_harness.inc`, `tests/agent_loop/event_processor.inc`, `tests/config_provider/provider_mock.inc`.
- Docs/skills: `architecture/agent.md`, `architecture/cache-aware-context.md`, `architecture/provider.md`, `.opencode/skills/agent/SKILL.md`, `.opencode/skills/context/SKILL.md`, `.opencode/skills/provider-auth/SKILL.md`.
- Shared workstream maintenance: `architecture/overview.md`, `docs/test-portfolio.toml`, `docs/skill-budget.toml` re-banked/measured through sanctioned scripts.

Confirmations:

- No persisted schema, protocol or configuration change; `crates/codegg-config` has no diff.
- No context-packer activation; no compaction or token-budget change.
- No prompt text, prompt order or precedence change: `CompiledPrompt.text` is preserved and used unchanged for non-opted paths; the layout splits the same blocks without rewriting text.
- No adapter opted in: `ProviderCapabilities::for_provider` returns `PromptCacheMode::None` and no breakpoint bound for all providers.

## 4. Verification executed

| Command | Result |
|---|---|
| `cargo test -p codegg-providers --lib provider_core` | 67 passed, 0 failed |
| `cargo test -p codegg-providers --lib wire` | 51 passed, 0 failed |
| `cargo test -p codegg --lib agent::prompt` | 34 passed, 0 failed |
| `cargo test -p codegg --lib agent::turn_runtime` | 26 passed, 0 failed |
| `cargo test -p codegg --lib context::usage_normalize` | 6 passed, 0 failed |
| `cargo test -p codegg --lib model_profile` | 0 tests selected (0 passed, 0 failed, 0 ignored; 5,769 filtered), exit 0 — filter matches no test in this tree, so no coverage is claimed from this command |
| `python3 scripts/check_provider_wire_boundary.py` | exit 0 |
| `python3 scripts/check_provider_wire_cutover.py` | exit 0 |
| `python3 scripts/check_first_party_skills.py` | exit 0 |
| `cargo fmt --all -- --check` | exit 0 |
| `scripts/verify.sh scoped` | exit 100: 151 guards passed; nextest aborted at 427/19,799 with 425 passed, 2 failed (`agent::registry` built-in count, pre-existing), 12 skipped |
| `scripts/verify.sh quick` | exit 0 |
| `git diff --check` | exit 0 |

No live candidate qualification command was run.

## 5. Invariant review

- Conservative provider compatibility: every production route remains `PromptCacheMode::None`; request markers are emitted only for explicit `ExplicitBreakpoints` hints with a declared bound. No model-name inference.
- Content preservation: stable prefix and suffix derive from the same ordered `PromptBlock` list; `CompiledPrompt.text` and `fingerprint` are unchanged for identical input; refusals fall back to legacy assembly.
- Profile compatibility: suffix placement uses existing `prefers_user_control_messages` / `should_avoid_late_system_messages` and `push_control_instruction`; no model-profile policy was modified.
- Correctness before efficiency: no live cache claim; production behavior is unchanged until wire-capture evidence opts an adapter in and paired measurement passes.
- Context packer remains observation-only; no active mode, compaction or budget change.

## 6. Failure and recovery review

Non-opted mode, missing stable prefix, existing system message, ExplicitBreakpoints without a bound, and profile placement refusal all fall back to legacy prompt assembly with empty cache hints. `prompt_cache_layout` returns `None` for noncontiguous stable blocks. Optional cache-write counters remain `None` when missing or ambiguous; reported `Some(0)` is preserved. No persistence, cancellation or restart path changed.

## 7. Migration and compatibility review

No migration, protocol, persisted state or configuration change. The capability fields are additive with conservative defaults; existing request bytes and usage totals are unchanged for non-opted routes. `ProviderWirePolicy.prompt_cache` defaults to empty hints. Existing exact usage initializers were updated only for the new optional field.

## 8. Security review

No credential, authentication or provider-endpoint behavior changed. Cache hints carry no secrets and only annotate existing eligible content; no content is dropped when the breakpoint bound is reached. No new external call or data channel was added.

## 9. Documentation and operations

- `architecture/agent.md` documents `CompiledPrompt::prompt_cache_layout` and profile-compatible assembly.
- `architecture/cache-aware-context.md` clarifies provider prompt-cache layout versus the disabled observation-only packer.
- `architecture/provider.md` documents cache mode capability, conservative default, canonical marker fields and optional cache-write usage.
- `.opencode/skills/{agent,context,provider-auth}/SKILL.md` updated with path/symbol citations and 2026-12-24 `## Source verification`.
- `docs/providers.md` was not changed because no production route behavior changed while every adapter remains `None`.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| High (evidence blocker) | EFF002 has no closed pre-registration/baseline; no fresh explicit authorization or admitted budget exists for a candidate run; no adapter has wire-capture evidence or is opted in | §13.7 cannot be satisfied; EFF003 remains blocked and claims no token/cache gain | Close EFF002's authorized baseline, obtain fresh authorization/budget and wire-capture evidence, opt in only verified route(s), then run the frozen paired candidate command |
| Low | `cargo test -p codegg --lib model_profile` selects 0 tests | That required command supplies no coverage evidence | Model-profile policy was not modified; retain as a reported zero-test result |
| Low | `scripts/verify.sh scoped` nextest aborts on two pre-existing `agent::registry` built-in-count tests | Scoped nextest cannot finish green at the baseline | Baseline hygiene item outside EFF003 |

## 11. Roadmap disposition

**EFF003 is blocked.** Offline implementation and tests are complete and conservative, but no production adapter is opted in and live paired qualification is absent. EFF004 also remains blocked on the same EFF002 baseline and live authorization. The roadmap does not claim prompt-cache completion.

## 12. Registry updates

`plans/registry.md` (workstream row and EFF003 row), roadmap §12, and the EFF003 plan header are updated to blocked with this record cited.

## Source verification

**2026-12-24** — checked the working tree at repository baseline `923d39792a225466b3bba12f9009cfff4363a374` against `crates/codegg-providers/src/provider_core.rs` (`PromptCacheMode`, `ProviderPromptCacheHints`, `ProviderCapabilities::for_provider`, `TokenUsage`), `crates/codegg-providers/src/wire.rs` (`apply_prompt_cache_hints`, `token_usage`, `canonical_request`), `src/agent/prompt.rs` (`PromptCacheLayout`, `CompiledPrompt::prompt_cache_layout`), `src/agent/turn_runtime.rs` (`assemble_prompt_cache_request`), `src/context/usage_normalize.rs` (`normalize_from_finish`), and the named architecture docs/skills; ran the §11 commands, guards and `scripts/verify.sh scoped` with the results above. No live provider or candidate command was run.

## Post-closure review correction (2026-12-24)

A read-only post-implementation review found offline defects preserved by the existing
tests: the user-control branch emits `Instruction: {suffix}` instead of exact suffix
content; a stable-only layout on an avoiding profile places the prefix where later
`push_control_instruction` control injection merges into it; `apply_prompt_cache_hints`
is not bound to the stable-prefix content and does not decrement the budget after the
system marker; `ExplicitBreakpoints` with `Some(0)` still splits layout; capability is
resolved by provider id only rather than route-conservatively; several required original
§10 test classes are absent; and the planned `cargo test -p codegg --lib model_profile`
target selects 0 tests (correct target: `cargo test -p codegg-core model_profile`). The
original closure claims above are preserved as history; this addendum corrects the
"offline complete" wording for those gaps.

Proposed corrective plan:
`plans/implementation/harness-token-efficiency-and-latency-corrective/006-prompt-cache-layout-and-wire-hint-corrective.md`
(Status: proposed, registered as EFF006 in roadmap §12 and `plans/registry.md`). No
production adapter is opted in and every production route remains `PromptCacheMode::None`;
EFF003 remains blocked on wire-capture evidence, an EFF002 closed baseline and fresh live
authorization/budget. No live provider or candidate command was run by this review.

### Readiness review (2026-12-24)

EFF006 was reviewed read-only against the current working tree and corrected before
handoff: the plan now specifies one exact `layout.suffix` `Message::User` with no
`Instruction:` prefix and `"\n\n"` emitted-location concatenation; the
`stable_prefix_sha256` witness in `ProviderPromptCacheHints` with a shared hash helper;
`split_prompt_cache_active`/`push_control_after_cache_boundary` and extraction of the
`run_inner` `request.system.take()` block so split requests never mutate the stable prefix
(while non-split `push_control_instruction` behavior stays unchanged); removal of the
wire-layer System insertion with witness-bound markers, last-tool marker only, decrement
after every marker and zero-bound fallback for both explicit and automatic modes; the pure
exact `(provider_id, model)` `resolve_prompt_cache_route` declaration/resolver with empty
production `PROMPT_CACHE_ROUTES` and conservative `for_provider`; the missing §10 test
homes (real `PromptCompiler::compile` two-request layout, extracted initial-controls
helper/split-control test, `WireSurface::AnthropicMessages` round-trip, non-opted byte
snapshots, packer-disabled assertions), `agent::context_runtime` and
`codegg-core model_profile` commands with the known scoped `agent::registry` baseline
failures, and `plans/closure/harness-token-efficiency-and-latency-corrective/006-status.md`.
The plan header is now `Status: ready for handoff`; roadmap §12 and the registry EFF006 row
read `ready`. Every production route remains `PromptCacheMode::None` and EFF003 remains
blocked; no code, live provider or candidate command was run by this review.
