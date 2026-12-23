# Maintainability and Quality Milestone 001 — Dead-Code Stubs and Comment Hygiene

Status: implemented 2026-12-18 — closure `plans/closure/maintainability-quality-corrective/001-status.md`

Repository baseline: b8cb8e4d6eb6e1e054923e6cc5ea74107f5d6fde (review baseline 2026-12-18; original Goal 4 audit baseline cd5f4db244147d8c9ba23fd0bbc9ce95c5dee467); worktree clean at review.

Source roadmap:

- plans/subsystems/maintainability-quality-corrective-addendum.md#milestone-1--dead-code-stubs-and-comment-hygiene

Long-term requirements:

- plans/000-long-term-specification.md#4-architectural-principles
- plans/002-long-term-roadmap.md#cross-phase-execution-rules

Applicable ADRs:

- None proposed; no runtime contract change is intended.

Primary class: polish

## 1. Objective

Remove verified dead scaffolding and planning-history comments from the core/provider/root slice without changing runtime behavior or public compatibility. Each deletion is gated by a current full-workspace caller and compatibility review; an allow attribute or no in-tree callsite is not sufficient proof.

## 2. Why this milestone is ready

The Goal 4 core audit and audit notes name concrete candidates, and current source still contains the job _ensure_*_used stubs, the unused _transient parameter in ci_watch::advance_schedule, and the relevant MCP and provider surfaces. The implementation work is mechanically bounded, and the public permission wrappers and `src/mcp/ide_server` public module are gated by WP-A's compatibility inventory rather than by an open design decision: the plan is ready for handoff, and WP-A's stop condition retains any API whose external compatibility cannot be established.

## 3. Current implementation evidence

At the audited HEAD, crates/codegg-core/src/jobs/schedule.rs, jobs/mod.rs, and jobs/store.rs contain _ensure_*_used functions with allow(dead_code). src/scheduler/executor.rs has a PayloadVariant::BashDispatch match arm and comments distinguishing it from ExecutorKind; current source proves the arm exists, not that its variant is dead. crates/egglsp/src/client.rs retains REQUEST_TIMEOUT and SERVER_REQUEST_TIMEOUT with test-oriented documentation and allows; SERVER_REQUEST_TIMEOUT has a test caller and is not a blind deletion. src/agent/provider_turn.rs retains a legacy ProviderTurnAdapter::receive entry point behind allow(dead_code). src/permission/mod.rs exposes the caller-free legacy wrappers `check_legacy`, `check_bash_legacy`, `always_allow_legacy`, and `always_deny_legacy`, and src/mcp/mod.rs publicly exports ide_server. The audit also identifies allow(dead_code) candidates in egglsp/service.rs. Comment-artifact examples remain in core files such as follow_up.rs, daemon_control.rs, daemon_turns.rs, and tool/writer_fence.rs.

## 4. Invariants that must not regress

- ExecutorKind::BashDispatch, TestScope::BashDispatch, and PayloadVariant::BashDispatch are separate concepts; never remove a live executor or scope while examining the payload enum.
- Existing MCP public module and permission APIs remain compatible until the project establishes an accepted removal policy.
- Keep request-timeout behavior and test coverage; do not remove SERVER_REQUEST_TIMEOUT while a test or active request path relies on it.
- Keep live rationale comments for invariants; only remove milestone/workorder provenance or duplicate history.
- No change to authorization, notification, protocol, or scheduler behavior.

## 5. Scope

### In scope

- Inventory and disposition the listed dead-code candidates and allow attributes across workspace code, tests, docs, skills, and manifests.
- Remove truly unused _ensure_*_used stubs and their imports only when compilation confirms those imports are then unnecessary.
- Verify the PayloadVariant::BashDispatch producer set before any removal; retain the variant if any production or test path uses it.
- Evaluate legacy permission wrappers, ProviderTurnAdapter::receive, egglsp allow sites, and the IDE MCP surface under compatibility policy.
- Remove the unused ci_watch transient parameter after updating all three callsites without changing schedule behavior.
- Trim core planning-history comments and use the sanctioned comment-budget writer after edits.

### Explicitly out of scope

- Broad permission API redesign, deletion of the public IDE MCP server without a compatibility decision, removal of timeout constants with test callers, and blanket allow(dead_code) cleanup.
- TUI/CLI findings, shared algorithm extraction, and durable notification consolidation.

## 6. Required production changes

### Core/domain

Remove only confirmed unused job compatibility stubs and imports. Keep domain types that have production consumers even when one build configuration marks them dead.

### Storage and migrations

None. No persisted representation changes.

### Protocol and DTOs

None. No MCP or provider protocol changes.

### Runtime and concurrency

Remove the unused ci_watch transient argument only; preserve due-time calculations, deterministic jitter, attempt accounting, and lease release behavior.

### Frontend or operator surface

None.

### Security and authorization

Do not change permission decision semantics. Public wrappers may be removed only after internal and external compatibility disposition is recorded.

### Documentation and static guards

Reword provenance-only comments while preserving the invariant sentence. Extend R5 comment-artifact detection only if current rules miss a verified artifact; add a self-test before wiring any guard change. Re-bank docs/comment-budget.toml only with scripts/check_comment_budget.py --bank.

## 7. Ordered work packages

### Work package A — Candidate and compatibility inventory

Intent: separate safe local deadness from public compatibility risk.

Required changes: search definitions and callsites across crates, tests, examples, docs, skills, generated files, and feature-gated code; record owner and compatibility status for each candidate. Check whether the IDE MCP module is exposed outside this repository before proposing API deletion.

Acceptance evidence: every candidate has a keep/remove/defer disposition; unresolved external compatibility is a stop, not an inferred pass.

### Work package B — Safe stub and parameter cleanup

Intent: remove only candidates positively shown unused.

Required changes: remove eligible _ensure_*_used stubs and _transient argument; update imports/callsites; decide the BashDispatch and LSP candidates only after the inventory.

Acceptance evidence: focused type-check and tests pass; the live BashDispatch executor/scope types remain and candidate deletions are shown not to alter persisted or wire behavior.

### Work package C — Comment artifact cleanup

Intent: delete history narration without erasing design invariants.

Required changes: trim comments that cite milestone/plan history; leave concise current behavior/rationale. Use the comment-budget bank command once after the final sweep.

Acceptance evidence: comment guard passes, its self-test still rejects injected artifacts if changed, and the budget manifest is generated by the sanctioned tool.

## 8. Failure, cancellation, restart, and contention semantics

There should be no behavior change. Preserve scheduler lease release and retry progression exactly. If a removed wrapper reveals a caller that relied on different default arguments or a compatibility path, stop and retain the wrapper until semantics are resolved. No cancellation or restart path may be removed merely because it lacks a direct call in the default build.

## 9. Compatibility and migration

No migration is planned. Do not remove public APIs based solely on workspace grep. If a removal changes an externally reachable Rust API, require the repository owner to establish the compatibility/removal policy or keep the API. Existing timeout tests stay authoritative until explicitly migrated.

## 10. Required tests

### Focused unit tests

Keep ci_watch schedule tests and any test exercising SERVER_REQUEST_TIMEOUT; update tests only when removing a proven dead internal path.

### Integration tests

Run relevant scheduler, provider-turn, permission, and MCP test families for any deleted API or candidate.

### Restart and recovery tests

No new tests unless the caller inventory reveals a restart-sensitive candidate; all existing restart coverage remains.

### Contention and cancellation tests

Preserve retry and scheduler cancellation/lease tests; do not claim coverage from compile success.

### Security and negative tests

Permission wrapper changes require existing allow/deny and malformed-input coverage unchanged.

### Migration and compatibility tests

None if no public or persisted shape changes. If public API removal proceeds, add an explicit downstream compatibility test or stop.

## 11. Required verification commands

```bash
cargo check --workspace --all-targets --locked
cargo test -p codegg-core --lib
cargo test -p egglsp --test scenario_engine
cargo test -p codegg --lib
python3 scripts/check_comment_budget.py --bank
scripts/verify.sh scoped
```

Run only the targets affected by actual deletions first; commands above are future plan requirements, not run in this planning session. Keep the comment-budget bank step after the text sweep.

## 12. Documentation updates

Update only source comments and any API docs that are directly affected. No architecture contract change is planned. If public compatibility policy requires a deprecation path, stop and update the architecture/skill surfaces together before implementation.

## 13. Acceptance criteria

- Every removed symbol has a full-workspace callsite and compatibility disposition.
- All retained timeout, permission, MCP, and executor semantics remain covered.
- The unused boolean argument is removed without changing schedule output or budget consumption.
- History comments are removed while live invariants remain.
- Comment guard and sanctioned budget check pass; focused build/tests pass.

## 14. Stop conditions

- A candidate has an external consumer or compatibility status cannot be established.
- Any production/test path produces PayloadVariant::BashDispatch or a timeout constant is still required.
- Removing an allow exposes a type/configuration dependency that cannot be cleanly removed.
- A comment is needed to explain an invariant rather than historical intent.
- The current baseline differs materially from this inventory.

## 15. Closure evidence required

Record the exact baseline; candidate-by-candidate caller disposition; source paths/symbols removed or retained; focused commands and full results; scheduler/provider/permission/MCP regression evidence; comment guard and re-bank output; any public compatibility decision; and remaining exclusions.

## 16. Handoff notes

No source change has been made by this plan-writing task. Do not collapse similarly named BashDispatch types. The worktree is clean at the review baseline `b8cb8e4d6` (the WP-A–E CI/TUI/vocabulary changes that were uncommitted at audit time are committed); revalidate the inventory at implementation-time HEAD and preserve unrelated concurrent changes if any.

## Source verification

2026-12-17 — rechecked the jobs stubs, executor discriminator, egglsp timeout constants, provider adapter, MCP exports, permission legacy surface, ci_watch parameter, and audit comment candidates against current source; the read-only audits were captured at b2a08b80a. No Cargo, build, test, verify, or formatting command was run.

2026-12-18 — reviewed and promoted to `ready for handoff` at clean HEAD `b8cb8e4d6eb6e1e054923e6cc5ea74107f5d6fde`: rechecked the `_ensure_*_used` stubs, `advance_schedule`'s unused `_transient` parameter, the single `PayloadVariant::BashDispatch` match arm with no producer, `SERVER_REQUEST_TIMEOUT` test caller, `ProviderTurnAdapter::receive`, the four legacy permission wrappers, `pub mod ide_server`, and `app/state/session.rs` `allow(dead_code)`; no runtime contract change and no ADR required. External compatibility of public API removal remains a WP-A inventory gate and stop condition.
