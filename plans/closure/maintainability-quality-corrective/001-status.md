# Maintainability and Quality Milestone 001 — Closure Status

Status: closed
Source implementation plan: plans/implementation/maintainability-quality-corrective/001-dead-code-stubs-and-comment-hygiene.md
Source subsystem roadmap: plans/subsystems/maintainability-quality-corrective-addendum.md#milestone-1--dead-code-stubs-and-comment-hygiene
Repository baseline reviewed: b8cb8e4d6eb6e1e054923e6cc5ea74107f5d6fde
Implementation commit: d84e958ff — refactor(core): remove dead stubs and planning-history comments

## 1. Executive finding

M001 closed: the caller-free job `_ensure_*_used` stubs, the unused `ci_watch::advance_schedule` parameter, the unreachable `PayloadVariant::BashDispatch` variant and match arm, the unused `REQUEST_TIMEOUT` constant, and the caller-free `ProviderTurnAdapter::receive` wrapper were removed. Public permission wrappers, the public MCP `ide_server` module, the test-referenced `SERVER_REQUEST_TIMEOUT` constant, and the egglsp service allow sites were retained with recorded compatibility rationale. Named planning-history comments were rewritten to state current behavior and the comment budget was re-banked with its sanctioned writer. Focused type checks and tests pass; no runtime, wire, or persisted behavior changed.

## 2. Requirement-to-evidence matrix

| Acceptance criterion | Evidence | Result |
|---|---|---|
| Every removed symbol has a workspace caller and compatibility disposition | Disposition table below; full-workspace searches found zero callers for the removed private/internal items; public APIs retained | pass |
| Retained timeout, permission, MCP, and executor semantics remain covered | `REQUEST_TIMEOUT` had no caller anywhere; `SERVER_REQUEST_TIMEOUT` retained and read by `server_request.rs` test; permission wrappers and `ide_server` retained; `ExecutorKind::BashDispatch` retained | pass |
| Unused boolean argument removed without changing schedule output | `advance_schedule` signature and three callsites updated; `ci_watch_idle` tests pass; no schedule formula or attempt accounting changed | pass |
| History comments removed while live invariants remain | Ten named comment sites in `follow_up.rs`, `daemon_control.rs`, `daemon_turns.rs`, `daemon_family.rs`, `writer_fence.rs`, `process_admission.rs`, and `scratch_sweep.rs` rewritten; guard and re-bank pass | pass |
| Comment guard and sanctioned budget check pass | `python3 scripts/check_comment_budget.py --bank` then `check` pass | pass |
| Focused build and tests pass | Commands and results in §4 | pass |
| Public compatibility decisions recorded | Retained API table below | pass |

## 3. Production implementation evidence

Removed:

| Symbol / item | Location | Caller evidence | Disposition |
|---|---|---|---|
| `_ensure_pathbuf_used`, `_ensure_arc_used` | crates/codegg-core/src/jobs/schedule.rs | Sole occurrences were definitions; imports then unused | removed |
| `_ensure_sync_mutex_used`, `_ensure_arc_used` | crates/codegg-core/src/jobs/store.rs | Sole non-test occurrences were definitions; `Arc` import moved into test module | removed |
| `_ensure_async_mutex_used`, `_ensure_pathbuf_used` | crates/codegg-core/src/jobs/mod.rs | Sole occurrences were definitions; imports unused (`Arc` retained for `JobStore` use) | removed |
| `advance_schedule(`'s `_transient: bool` parameter | src/scheduler/ci_watch.rs | Parameter never read; three callsites updated | removed |
| `PayloadVariant::BashDispatch` and its match arm | src/scheduler/executor.rs | No producer in src, crates, or tests; `executor_variant` never returns it | removed with enum-level `allow(dead_code)` |
| `REQUEST_TIMEOUT` constant | crates/egglsp/src/client.rs | No reference outside its definition and allow attribute | removed |
| `ProviderTurnAdapter::receive` and `stream_with_retry` | src/agent/provider_turn.rs | `pub(super)` wrapper had no caller; `stream_with_retry` was called only by it; live path `receive_with_retry_context` reports credential outcome itself | removed; architecture/retry.md updated |

Retained and evaluated:

| Candidate | Compatibility / retention rationale |
|---|---|
| `check_legacy`, `check_bash_legacy`, `always_allow_legacy`, `always_deny_legacy` | Public root-crate permission API; workspace grep is not external compatibility proof and no removal policy was established |
| `src/mcp/mod.rs` `pub mod ide_server` and its allow'd items | Public module export; external compatibility not established, so public surface retained |
| `SERVER_REQUEST_TIMEOUT` | Still read by `server_request.rs` test; retaining avoids breaking timeout coverage while removing only the unreferenced `REQUEST_TIMEOUT` |
| `crates/egglsp/src/service.rs` allow sites | Public-crate/test-fixture surfaces; no behavior-preserving removal proven in this bounded pass; disposition deferred with no allow removal |
| `ExecutorKind::BashDispatch`, `TestScope::BashDispatch` | Distinct live concepts; untouched |

Comment cleanup: rewrote planning-history and stale wording in the named core candidates to current-behavior statements. The R5 guard pattern set was left unchanged: it already rejects canonical milestone ids; the legacy prose/`M002a/b` forms were removed from the named files, but extending the pattern would trigger a repository-wide sweep outside M001 (recorded in §10).

## 4. Verification executed

Local only; `scripts/verify.sh full` and hosted CI were not run per workorder rules.

| Command | Result |
|---|---|
| `cargo check -p codegg-core -p egglsp -p codegg --lib` | exit 0 (one transient unused-import warning fixed by moving `Arc` into the store test module; focused test compiles pass after fix) |
| `cargo test -p codegg-core --lib jobs::` | 52 passed, 0 failed |
| `cargo test -p codegg --lib agent::provider_turn` | 44 passed, 0 failed |
| `cargo test -p codegg --lib scheduler::executor` | 11 passed, 0 failed |
| `cargo test -p codegg --lib scheduler::ci_watch` (matches `ci_watch_idle` tests) | 2 passed, 0 failed; `ci_watch.rs` has no separate test module |
| `cargo test -p egglsp --lib` | 1033 passed, 0 failed, 1 ignored |
| `cargo fmt --all --check` | exit 0 |
| `python3 scripts/check_comment_budget.py --bank` / `check_comment_budget.py` | banked 1640 files, 144010 comment lines, ratio 0.1244; guard passed |

## 5. Invariant review

No runtime behavior changed. The live executor and scope types (`ExecutorKind::BashDispatch`, `TestScope::BashDispatch`) remain. Permission decision semantics, MCP protocol shape, timeout handling, scheduler backoff, attempt accounting, and credential reporting are unchanged.

## 6. Failure and recovery review

Removed stubs and wrappers contained no failure or recovery logic. `advance_schedule` still computes the same saturating exponential backoff, deterministic jitter, and attempt increment; only an unread parameter was deleted. No restart or cancellation path was altered.

## 7. Migration and compatibility review

No schema or persisted representation changed. One internal `pub(super)` wrapper and one private constant were removed; public permission wrappers and the public MCP IDE module were retained. `architecture/retry.md` now states the sole `receive_with_retry_context` entry point and carries a 2026-12-18 source verification entry.

## 8. Security review

No authorization, redaction, or execution authority changed. Removed code did not participate in decision-making; `advance_schedule` remains inside the existing scheduler path. No secret handling was introduced.

## 9. Documentation and operations

Updated `architecture/retry.md` (two stale symbol references and a dated source verification entry) and `docs/comment-budget.toml` via `check_comment_budget.py --bank`. No user-facing guide needed changes.

## 10. Unresolved findings

- Low — R5 comment-artifact detection does not match legacy `M002a/b` or prose forms such as "this milestone"; the named core files are cleaned, while a broader pattern extension and repository-wide sweep are deferred outside M001. Remaining TUI/CLI history comments are scoped to M005.
- Low — public API removal policy for the legacy permission wrappers and `ide_server` remains open; those items are retained rather than deleted on internal grep evidence.

## 11. Roadmap disposition

M001 is closed. M002–M006 remain ready for handoff and do not depend on M001. Dependency audit: no registered plan depended on M001; nothing was unblocked or promoted by this closure.

## 12. Registry updates

- `plans/registry.md` — M001 implementation row marked closed 2026-12-18 with implementation commit `d84e958ff` and this closure; roadmap row current milestone updated to show M001 closed and M002–M006 ready; dated changelog entry appended under Source verification.
- `plans/subsystems/maintainability-quality-corrective-addendum.md` — M001 status row closed, closure link added; M002–M006 remain ready.
- Plan 001 status updated to implemented 2026-12-18 with closure link.

## Source verification

2026-12-18 — verified against HEAD `d84e958ff` and review baseline `b8cb8e4d6`: removed-symbol searches across `src`, `crates`, tests, docs and skills; `crates/codegg-core/src/jobs/{schedule,store,mod}.rs`, `src/scheduler/ci_watch.rs`, `src/scheduler/executor.rs`, `crates/egglsp/src/client.rs`, `src/agent/provider_turn.rs`, `architecture/retry.md`, `docs/comment-budget.toml` and the focused commands in §4.
