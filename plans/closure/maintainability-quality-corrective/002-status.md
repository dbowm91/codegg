# Maintainability and Quality Milestone 002 — Closure Status

Status: closed
Source implementation plan: plans/implementation/maintainability-quality-corrective/002-shared-primitives-consolidation.md
Source subsystem roadmap: plans/subsystems/maintainability-quality-corrective-addendum.md#milestone-2--shared-primitives-consolidation
Repository baseline reviewed: b8cb8e4d6eb6e1e054923e6cc5ea74107f5d6fde
Implementation commit: 3c04883ca — refactor(core): consolidate shared backoff and canonical JSON primitives

## 1. Executive finding

M002 closed: the deterministic bounded exponential cap was extracted into `codegg_core::backoff::capped_exponential` and the four eligible root-package callers (`provider_turn`, `ci_watch`, `eggwork`, `broker`) now route through it while retaining their own jitter, floors, deadlines, attempt clamps, and retry budgets. The JSON object walker was shared in `src/util/canonical_json.rs` with explicit `Bare` and `Quoted` key encodings, preserving both recorded canonical forms byte-for-byte and the permission doom-loop key's injectivity. The identical private Serialize-only `JsonRpcNotification` used by the active local and remote MCP clients now lives crate-private in `src/mcp/protocol.rs`; the IDE server DTO remains separate. `egglsp::restart::backoff_delay` stays separate because `codegg-core` already depends on `egglsp`. No storage, protocol negotiation, wire payload, public API, authority, or configuration contract changed. Focused unit tests, integration subsets, the quick gate, and boundary/format/budget guards pass; full verify, hosted CI, and scoped sweep were not run per the local-iteration rule.

## 2. Requirement-to-evidence matrix

| Acceptance criterion | Evidence | Result |
|---|---|---|
| Every eligible caller uses the shared cap primitive only where equivalent; `egglsp` retained with dependency reasoning | Caller table in §3; four root callers routed; `crates/codegg-core/Cargo.toml` depends on `egglsp` while `crates/egglsp/src/restart.rs::backoff_delay` is untouched | pass |
| Existing jitter, floor, deadline, retry budget, side-effect, and cancellation behavior unchanged | Caller policy table in §3; focused unit and integration subsets in §4 | pass |
| Canonical JSON outputs and hashes remain byte-identical for pinned fixtures | `src/util/canonical_json.rs` fixture table; existing `src/context/mod.rs` tests; 398 `context::` tests pass | pass |
| Permission key remains injective on adversarial separator, quote, and backslash keys | `quoted_encoding_is_injective_on_separator_keys`; `permission::tests::doom_loop_keys_distinguish_separator_ambiguity` | pass |
| Local and remote MCP notification serialization remains identical; IDE server DTO not unified | Shared crate-private `protocol::JsonRpcNotification`; wire-shape test; `mcp::protocol` 8 tests; `config_provider mcp` 62 tests; `ide_server` untouched | pass |
| Shared layer adds no policy or protocol ownership and preserves dependency boundaries | `scripts/check-core-boundary.sh` passed; `cargo check -p codegg-core -p codegg --lib` exit 0; no `Cargo.toml` changes | pass |
| Protocol and storage schema did not change | Diff touches no `crates/codegg-protocol`, migration, schema, or configuration key; §7 | pass |
| Verification and guards pass | Commands and exact results in §4; full/scoped/exhaustive commands recorded as skipped with reasons | pass with recorded scope |

## 3. Production implementation evidence

### Shared bounded exponential helper

Added `crates/codegg-core/src/backoff.rs::capped_exponential(initial: u64, attempt: u32, max: u64) -> u64`, exported by `pub mod backoff;` in `crates/codegg-core/src/lib.rs`. The helper computes `initial * 2^attempt` in `u128` (shift saturating to `u128::MAX`), saturates multiplication, caps at `max`, and casts to `u64`. It sleeps, admits, jitters nothing, and owns no policy or attempt state; its doc comment states the policy-neutral contract. The unit table `capped_exponential_matches_expected_table` pins `1000/30000` attempts 0–6 to 1s, 2s, 4s, 16s, 30s, 30s; `30/600` attempts 0 and 10 to 30 and 600; zero initial, zero max, and `u64::MAX`/`u32::MAX` overflow boundaries.

Caller-by-caller change and retained policy:

| Caller | Before | After | Policy retained by caller | Focused evidence |
|---|---|---|---|---|
| `src/agent/provider_turn.rs::backoff_cap` | `BASE_RETRY_DELAY.saturating_mul(1 << failed_attempt_index.min(5)).min(MAX_RETRY_DELAY)` (1s base, 30s cap) | `capped_exponential(1000, shift, 30000)` ms, `shift = failed_attempt_index.min(5)` | Full jitter `[0, cap]` in `apply_full_jitter`; `Retry-After` floor capped by `MAX_RETRY_AFTER_HINT` in `retry_delay`; `RetryContext`/attempt budget in `codegg-providers` untouched | `provider_turn` 44 pass; `agent_loop retry_budget_reconciliation` 15 pass |
| `src/scheduler/ci_watch.rs::advance_schedule` | `(backoff_base_secs.saturating_mul(1 << attempt_count.min(10))).min(backoff_max_secs)` | `capped_exponential(base.max(0), shift, max.max(0))` | `attempt_count.min(10)` clamp; deterministic jitter `Sha256(watch_id, attempt_count)[0] % 6 * 1000` ms; `attempt_count.saturating_add(1)`; `Retry-After` path `clamp(1, backoff_max_secs.max(1))` unchanged | `scheduler::ci_watch` 2 pass; `scheduler_jobs ci_watch` 18 pass |
| `src/scheduler/eggwork.rs::preflight_with_wait` | Mutable `backoff = initial`; `wait = backoff.min(max).min(remaining)`; then `backoff = backoff.saturating_mul(2).min(max)` | Per iteration `capped_exponential(initial_backoff_ms, waits, max_backoff_ms)`; `wait = backoff.min(max_backoff_ms).min(remaining)` | `max_waits`, `deadline_ms` / remaining clamp, `wait == 0` stop, `ctx.cancellation` check, no node re-targeting, no local fallback | `scheduler::eggwork` 54 pass; `scheduler_jobs eggwork` 74 pass |
| `src/tool/broker.rs::execute_with_retry` | `base.saturating_mul(1 << attempt_index.min(5)).min(max_delay_ms.max(1))` | `capped_exponential(base, shift, cap)` with `shift = attempt_index.min(5)` and `cap = max_delay_ms.max(1)` | Cancellation `select!` during sleep; attempt-loop budget, stable invocation identity, authority non-re-resolution, and idempotency semantics untouched | `tool::broker` 24 pass; `tool_programs tool_broker_integration` 25 pass |

Delay equivalence examples (before and after produce equal delays at every boundary): provider `attempt 0,1,2,4,5,6,usize::MAX` both yield `1s,2s,4s,16s,30s,30s,30s`; CI default `30/600` yields `30,60,120,240,480,600,...,600` and test config `0/5` stays `0`; eggwork yields `min(initial * 2^waits, max_backoff_ms)` with the same remaining-deadline cap; ToolBroker yields `min(base * 2^shift, cap)` with cap floored at 1. The helper's `u128` intermediate matches `u64` saturation for all non-negative caller inputs and cannot overflow.

Explicitly retained separate: `crates/egglsp/src/restart.rs::backoff_delay` keeps its 1-indexed attempt rule (attempt 0 returns zero; `shift = attempt.saturating_sub(1).min(20)`; checked multiply falling back to max; final min max). `crates/codegg-core/Cargo.toml` already depends on `egglsp`, so routing `egglsp` through `codegg-core` would introduce a dependency cycle; no dependency-neutral home was independently justified.

### Shared canonical JSON walker

Added `src/util/canonical_json.rs` with crate-private `KeyEncoding::{Bare, Quoted}` and `canonicalize_json(&Value, KeyEncoding) -> String`, exported as `pub(crate) mod canonical_json;` in `src/util/mod.rs`. The walker sorts object keys by borrowed `&str` comparison (removing per-key clones), preserves array order, renders leaves through `serde_json::Value`'s `Display`, and appends directly into one string.

- `src/context/mod.rs::canonicalize_json` is now a thin wrapper over `KeyEncoding::Bare`.
- `src/permission/mod.rs::DoomLoopDetector::make_key` calls `KeyEncoding::Quoted`; its duplicate method was removed, and `DefaultHasher` still hashes the tool name then the canonical string.

Pinned byte outputs in `src/util/canonical_json.rs::tests::canonical_forms_match_recorded_outputs` include `{a:1,b:2}` and `{a:null,z:{a:{y:true},b:[1,2]}}` for bare mode; `{"a":1,"b":2}` and `{"a":{},"z":[{"a":2,"b":1},[]]}` for quoted mode; empty object/array, empty key, Unicode (`é` / `café`), separator keys (`x:1,y`), and quote/backslash keys (`k"qz`) in both modes. `quoted_encoding_is_injective_on_separator_keys` pins the bare collision between `{"x":1,"y":2}` and `{"x:1,y":2}` and their quoted distinction. `permission::tests::doom_loop_keys_distinguish_separator_ambiguity` records both inputs under the same tool and asserts the detector is not in a doom loop; `context::`'s existing recorded-form, insertion-order, and ambiguity tests remain unchanged and pass.

### Shared MCP notification DTO

`src/mcp/protocol.rs` now defines `pub(crate) struct JsonRpcNotification` with `#[derive(Debug, Serialize)]` and field order `jsonrpc`, `method`, `params`. `src/mcp/local.rs` and `src/mcp/remote.rs` import it and their duplicate private structs were removed. `src/mcp/ide_server.rs` retains its separate Serialize+Deserialize DTO untouched.

`src/mcp/protocol.rs::tests::json_rpc_notification_serializes_with_exact_wire_fields` pins `{"jsonrpc":"2.0","method":"notifications/initialized","params":{"cursor":"next"}}`. The active construction sites in `local.rs` and `remote.rs` emit the same field set and order; no deserialization, omission default, or protocol negotiation changed.

### Dependency boundary and non-changes

`scripts/check-core-boundary.sh` passed; `codegg-core/src/backoff.rs` uses only Rust integer arithmetic; no `Cargo.toml` changed; the MCP DTO and canonical walker are crate-private; no protocol DTO, storage schema, migration, configuration key, permission decision path, or public API was added, removed, or renamed (new public module `codegg_core::backoff` is additive and documented as policy-neutral).

## 4. Verification executed

Local only; `scripts/verify.sh full` was not run per workorder 3 rule, and no hosted CI was claimed.

| Command | Result |
|---|---|
| `cargo check -p codegg-core -p codegg --lib` | exit 0 (pre-existing deprecated `AsyncFd::new` warning only) |
| `cargo test -p codegg-core --lib backoff::` | 1 passed, 0 failed |
| `cargo test -p codegg --lib util::canonical_json` | 2 passed, 0 failed |
| `cargo test -p codegg --lib permission::tests::doom_loop` | 1 passed, 0 failed |
| `cargo test -p codegg --lib mcp::protocol` | 8 passed, 0 failed |
| `cargo test -p codegg --lib context::` | 398 passed, 0 failed |
| `cargo test -p codegg --lib agent::provider_turn` | 44 passed, 0 failed |
| `cargo test -p codegg --lib scheduler::eggwork` | 54 passed, 0 failed |
| `cargo test -p codegg --lib scheduler::ci_watch` | 2 passed, 0 failed |
| `cargo test -p codegg --lib tool::broker` | 24 passed, 0 failed |
| `cargo test -p codegg-providers --lib` | 393 passed, 0 failed |
| `cargo test --test scheduler_jobs -- ci_watch` | 18 passed, 0 failed |
| `cargo test --test scheduler_jobs -- eggwork` | 74 passed, 0 failed |
| `cargo test --test security_permission -- doom_loop` | 7 passed, 0 failed |
| `cargo test --test config_provider -- mcp` | 62 passed, 0 failed |
| `cargo test --test tool_programs -- tool_broker_integration` | 25 passed, 0 failed |
| `cargo test --test agent_loop -- retry_budget_reconciliation` | 15 passed, 0 failed |
| `scripts/verify.sh quick` | passed (read-only guards + workspace type-check; final check finished in 58.64s) |
| `cargo fmt --all --check` | exit 0 |
| `python3 scripts/check_comment_budget.py --bank` / `check_comment_budget.py` | banked 1642 files, 144023 comment lines, 1288118 words, ratio 0.1244; guard passed |
| `python3 scripts/check_test_portfolio.py --bank --reason "maintainability M002 adds focused shared backoff, canonical JSON, permission key and MCP notification tests"` | ceiling banked 19613 → 19618 (+5 tests); guard passed |
| `python3 scripts/audit_legibility.py --check` | OK; every gated metric at or under ceiling |
| `python3 scripts/check_planning_corpus_authority.py` | passed |
| `python3 scripts/check_doc_budget.py` | OK (AGENTS.md 25186 bytes; 28/28 skills indexed) |
| `python3 scripts/check_first_party_skills.py` | passed |
| `scripts/check-core-boundary.sh` | passed |

Skipped scope, recorded honestly: `scripts/verify.sh scoped` (a core-crate change widens to every transitive dependent surface; workorder requires quick local iteration and forbids the full gate), the full `cargo test -p codegg --lib` sweep (focused filters plus integration subsets used instead), and `cargo test -p egglsp --test scenario_engine` (`egglsp` was not modified; its restart helper is explicitly retained separate). The focused verification covers every modified caller plus the permission, MCP, and retry integration families; the skipped commands remain for pre-merge CI.

## 5. Invariant review

- Retry budgets and nested `RetryContext` ownership remain in each caller and in `codegg-providers`: only the delay ceiling expression changed; no budget, admission, or retry-count code was edited.
- Provider full jitter, capped `Retry-After` handling, CI deterministic jitter and attempt consumption, Eggwork deadlines/cancellation/max-waits, and ToolBroker stable invocation/idempotency/authority semantics remain unchanged as detailed in §3 and proven by the caller tests listed in §4.
- Canonical strings remain byte-for-byte identical for every pinned JSON value, including keys with separators, quotes, backslashes, empty keys, Unicode, nested objects, arrays, and empty values; the bare form keeps its documented ambiguity and the quoted permission form remains injective. Context hashes therefore keep their previous inputs and outputs; permission doom-loop keys keep their previous input text and collision resistance.
- Local and remote MCP notifications keep the exact JSON-RPC wire field set and order; the IDE server DTO was not unified because its deserialization shape is distinct.
- Shared code adds no dependency callers lack, resolves no authority, and stays within the existing crate boundary; `codegg-core` remains free of UI/server/plugin/auth dependencies per `check-core-boundary.sh`.
- No storage, protocol negotiation, configuration, or public permission contract changed.

## 6. Failure and recovery review

Pure helpers own no failure, retry, or restart policy; they cannot change cancellation observation because they perform no I/O. Provider `retry_delay` still applies full jitter after the cap and honors bounded `Retry-After`; the provider retry path still checks cancellation and attempt budget outside the delay. CI scheduling still performs deterministic jitter from `(watch_id, attempt_count)`, increments the attempt count, and advances state exactly as before; separate `Retry-After` clamping is untouched. Eggwork still stops on non-retryable outcome, `max_waits`, exhausted deadline, zero wait, or cancellation before sleeping; remaining budget still clamps the wait and the job never re-targets nodes or falls back locally. ToolBroker still races the backoff sleep against cancellation and returns a cancelled result; it reuses the same validated context and stable invocation identity across attempts, does not re-resolve authority, and preserves ambiguous non-idempotent handling. No restart, lease, contention, or partial-persistence behavior changed; no new failure or recovery model was introduced.

## 7. Migration and compatibility review

No schema migration, database table, storage layout, projection, protocol negotiation, wire payload, or configuration key changed. The persisted canonical keys used by context and permission hashing are byte-identical, so existing stored keys and doom-loop state remain compatible. `codegg_core::backoff` is a new additive policy-neutral module; `src/util/canonical_json.rs` and `src/mcp/protocol.rs::JsonRpcNotification` are crate-private; `context::canonicalize_json` and `DoomLoopDetector::make_key` keep their signatures and semantics. `egglsp::restart::backoff_delay` is unchanged. Rollback is a source revert with no data migration required.

## 8. Security review

Permission canonicalization preserves the injective quoted-key form and the doom-loop authority key: adversarial keys containing separators, quotes, and backslashes are pinned by tests, and the bare/quoted collision case proves the permission path selects the injective encoding. No permission decision, approval scope, or authorization check changed. ToolBroker still validates and resolves authority through its existing path and never re-resolves it per retry; the delay helper cannot bypass or recompute permissions. No secret handling or logging was added. The MCP DTO stays crate-private and does not expand protocol surface or expose new deserialization. Integer arithmetic saturates and caps, avoiding overflow-driven unbounded delays.

## 9. Documentation and operations

- `architecture/util.md`: updated Purpose, Where It Lives (now 8 modules including `canonical_json.rs`), added the Canonical JSON subsection and `canonicalize_json`/`KeyEncoding` API rows, and appended a dated 2026-12-18 source verification entry; earlier dated entries were left unchanged.
- `architecture/overview.md`: re-measured with `python3 scripts/measure_overview_counts.py`; *`codegg-core` modules* moved 63 → 64 for `backoff`, and the pre-existing S008 guard drift was corrected by measurement (*Guard scripts (all)* 140 → 141; *CI guard scripts* 120 → 121). Appended a dated 2026-12-18 source verification entry; no other row changed for M002.
- `docs/comment-budget.toml` re-banked only through `python3 scripts/check_comment_budget.py --bank`; `docs/test-portfolio.toml` re-banked only through `python3 scripts/check_test_portfolio.py --bank --reason`.
- No architecture/provider retry-budget ownership or MCP protocol contract changed; no ADR or skill contract change was required by this policy-neutral extraction. No user-facing guide changed.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | `egglsp::restart::backoff_delay` remains a separate implementation because `codegg-core` already depends on `egglsp`; no dependency-neutral home was justified | one small duplicate capped-growth curve remains in the LSP crate | revisit only if an independent dependency-neutral home is justified; do not add an `egglsp -> codegg-core` cycle |
| low | `scripts/verify.sh scoped`, the full `cargo test -p codegg --lib` sweep, and `cargo test -p egglsp --test scenario_engine` were not run in this local iteration | residual cross-suite regression risk is bounded by unchanged protocols/storage and the focused plus integration subset evidence in §4 | run the pre-merge CI/scoped gate before merge; workorder 3 forbids local `verify.sh full` and push |
| low | `architecture/overview.md` guard-script rows had pre-existing S008 drift (140/120 vs measured 141/121) | corrected here by measurement; no M002 code effect | keep using `measure_overview_counts.py` on future count edits |

## 11. Roadmap disposition

M002 is closed. M001 is already closed. M003–M006 remain ready for handoff; the roadmap records no hard code dependency on M002, and no plan was promoted or unblocked by this closure. All six milestones must still be implemented and closed before the maintainability roadmap completion definition is met.

## 12. Registry updates

- `plans/registry.md` — maintainability roadmap row updated to show M001 and M002 closed 2026-12-18 (M002 implementation `3c04883ca`) and M003–M006 ready; M002 implementation row marked closed 2026-12-18 with closure link; dated changelog entry appended under Source verification.
- `plans/subsystems/maintainability-quality-corrective-addendum.md` — M002 status row changed to closed 2026-12-18 with closure record link and implementation commit; dated source verification entry appended; M003–M006 remain ready.
- Plan 002 status updated to `implemented 2026-12-18` with closure link.

## Source verification

2026-12-18 — verified at implementation commit `3c04883ca` against review baseline `b8cb8e4d6` and current source: `crates/codegg-core/src/backoff.rs`, `crates/codegg-core/src/lib.rs`, `crates/codegg-core/Cargo.toml`, `src/agent/provider_turn.rs`, `src/scheduler/ci_watch.rs`, `src/scheduler/eggwork.rs`, `src/tool/broker.rs`, `crates/egglsp/src/restart.rs`, `src/util/canonical_json.rs`, `src/util/mod.rs`, `src/context/mod.rs`, `src/permission/mod.rs`, `src/mcp/protocol.rs`, `src/mcp/local.rs`, `src/mcp/remote.rs`, `src/mcp/ide_server.rs`, `architecture/util.md`, `architecture/overview.md`, `docs/comment-budget.toml`, `docs/test-portfolio.toml`, and the focused commands in §4.
