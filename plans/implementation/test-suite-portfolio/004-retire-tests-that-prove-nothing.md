# Test Suite Portfolio Milestone 004 — Retire Tests That Prove Nothing

Status: ready for handoff

Repository baseline: `1a1023fe3a9b13dddeb0f7249cff788c15356f43`

Source roadmap:

- `plans/subsystems/test-suite-portfolio-roadmap.md#7-milestones` (M004)

Long-term requirements:

- `plans/000-long-term-specification.md#29-system-invariants` — a test that cannot fail is not
  evidence for an invariant.
- `plans/000-long-term-specification.md#30-completion-criteria` — closure claims must be backed by
  tests that can fail.

Applicable ADRs:

- None.

Primary class: polish

## 1. Objective

Remove the test functions this audit can show prove no property of their own: exact duplicates,
measures that never run, commented-out tests, and bodies whose only property is a derived trait.

## 2. Why this milestone is ready

- The current residual has 13 live duplicate groups; all 13 cross crate boundaries, so neither
  member is a safe duplicate loser. `docs/test-duplication.toml` records both members as kept.
- The current dead-surface audit finds **13 `#[ignore]`** probes and **39** skip-before-assert
  bodies (27 opt-in-gated, 12 environment-absent); a source scan found no commented test attributes.
- The derived/trivial band is measured with a strict proxy: **58** bodies named for a trivial
  property with no `assert_eq!`, plus 13 clone-named and 14 getter/setter-named.
- M001 is a soft dependency only: its ceiling makes the retirement visible; the retirement itself
  does not need the guard to be correct.

## 3. Current implementation evidence

### Exact duplicates (13 live groups; no safe retirement established)

The current live residual is `group-002`, `group-003`, `group-029`, `group-030`, `group-031`,
`group-032`, `group-033`, `group-034`, `group-035`, `group-039`, `group-041`, `group-060`, and
`group-063` in `docs/test-duplication.toml`. Every group is cross-crate and keeps both members;
removing either side loses a crate-boundary check. The earlier estimate of 13 removable losers is
not supported by the current boundary evidence.

### `#[ignore]` (13; retained with manual dispositions)

| Test | Manual command and expected observation |
|---|---|
| `tests/agent_loop/agent_loop_harness.inc::pinned_eggsearch_agent_loop_uses_each_accepted_workspace_root` | `CODEGG_EGGSEARCH_BIN=/path/to/pinned-eggsearch scripts/test-eggsearch-pair.sh`; pinned pair setup verifies the two accepted workspace roots remain isolated. |
| `tests/command_git/git_fixture_isolation.inc::child_prints_its_own_process_unique_fixture_path` | `cargo test -p codegg two_processes_derive_different_process_unique_fixture_paths -- --nocapture`; the parent launches the ignored child twice and asserts distinct paths, PIDs, and markers. The child writes only under its process-unique scratch path with the repository-writer opt-in. |
| `tests/config_provider/eggsearch_pair_compat.inc::pinned_eggsearch_process_pair_is_compatible_offline` | `CODEGG_EGGSEARCH_BIN=/path/to/pinned-eggsearch scripts/test-eggsearch-pair.sh`; the script pins Eggsearch identity and expects offline provider, wrapper, and lifecycle stages to pass. |
| `tests/config_provider/eggsearch_real_compat.inc::current_eggsearch_process_is_compatible_with_all_wrappers` | `CODEGG_EGGSEARCH_BIN=/path/to/eggsearch cargo test -p codegg --test config_provider current_eggsearch_process_is_compatible_with_all_wrappers -- --ignored --nocapture`; expects connected bootstrap and complete tool coverage, and rejects protocol-shape errors while reporting network/provider failures. |
| `src/scheduler/submission.rs::repository_quota_controls_production_cargo_build_admission` | `cargo test --locked -p codegg --lib repository_quota_controls_production_cargo_build_admission -- --ignored --nocapture --test-threads=1`; Linux-only real Cargo measurement across quota-disabled, same-repository quota, and unrelated-repository cases. A003's hosted result is recorded in `plans/closure/agent-worktree-placement-and-build-affinity/003-status.md`. |
| `src/scheduler/submission.rs::a004_cargo_economics_through_production_scheduler` | The opt-in command and required pinned tools are recorded in `plans/implementation/agent-worktree-placement-and-build-affinity/004-rust-cross-worktree-cache-economics-pilot.md`; it measures real Cargo/sccache economics across sibling worktrees and is resource- and metadata-writing. |
| `src/tool_advisor/causal_frontier.rs::m002_regenerate_checked_in_receipt` | `CODEGG_REGENERATE_ASSETS=1 cargo test -p codegg --lib m002_regenerate_checked_in_receipt -- --ignored --nocapture`; regenerates the checked-in M002 receipt after qualification. |
| `src/tool_advisor/causal_frontier.rs::m003_regenerate_checked_in_receipt` | `CODEGG_REGENERATE_ASSETS=1 cargo test -p codegg --lib m003_regenerate_checked_in_receipt -- --ignored --nocapture`; regenerates the checked-in M003 receipt after qualification. |
| `src/tool_advisor/retrieval_relevance.rs::generate_derived_asset` | `CODEGG_REGENERATE_ASSETS=1 cargo test -p codegg --lib generate_derived_asset -- --ignored --nocapture`; writes the derived asset; `committed_asset_matches_classifier` checks the committed result. |
| `src/tool_advisor/retrieval_relevance.rs::print_bm25_frontier` | `cargo test --locked -p codegg --lib tool_advisor::retrieval_relevance::tests::print_bm25_frontier -- --ignored --nocapture`; prints the review frontier. The exact command is also in the source doc comment and the retrieval-evaluation closure. |
| `crates/codegg-tui/src/components/dialogs/help.rs::the_minimum_hosted_size_keeps_a_readable_content_row` | `cargo test -p codegg-tui --lib the_minimum_hosted_size_keeps_a_readable_content_row -- --ignored --nocapture`; deliberately measures the unresolved 20×6 content-row defect and currently fails because no content row paints. |
| `crates/egggit/src/process.rs::private_object_view_warm_performance_samples` | `CODEGG_OBJECT_VIEW_BENCH_REPOSITORY=/path/to/git-worktree cargo test -p egggit --lib private_object_view_warm_performance_samples -- --ignored --nocapture`; records preparation and protected/baseline `git status` timing samples. |
| `crates/egglsp/src/download.rs::m005_measure_binary_resolution_cost` | `cargo test -p egglsp --lib m005_measure_binary_resolution_cost -- --ignored --nocapture`; requires installed `rust-analyzer`, `pyright`, and `clangd`, then reports cold and steady resolution cost while checking stable selection. |

These are retained measurement, generation, child-process, or real-provider probes, not ordinary
unit tests. Their manual-only status prevents routine test runs from rewriting tracked assets or
worktree metadata, requiring optional external binaries/network, or imposing resource-heavy host
measurements. No ignored function was retired in this pass.

### Skip-before-assert (39)

The current scanner and `docs/test-assertion-quality.toml` match in both directions: 27
opt-in-gated and 12 environment-absent. The three Landlock tests removed from the stale exception
manifest assert before their later skip and remain unchanged; M007's 33 is historical accounting.

### Commented attribute spans (0 found)

The paths cited by the earlier audit contain prose, not commented-out `#[test]` or
`#[tokio::test]` attributes. The current source scan found no commented test attributes, so there
are no test bodies to restore or delete in this category.

### Derived/trivial band (60–200)

868 bodies mention `Default::default()` but most are fixtures for a substantive bound; the strict
proxy is 58 named-trivial bodies with no `assert_eq!`, plus 13 clone-named and 14 getter-named.
Examples: `tests/agent_loop/subagent.inc::test_subagent_request_clone`,
`tests/security_permission/preflight_integration.inc::test_decision_clone`,
`src/core/session_tool_contracts.rs::the_store_is_send_sync_and_clone`,
`src/context/handle.rs::test_error_display`.

## 4. Invariants that must not regress

- **Every retirement carries an equivalence argument**: what the test proved, and the named test
  that still proves it. A body may not be removed merely because it is short.
- **Security-relevant display and redaction tests are excluded.** `token_debug_output_redacts_*`,
  `execution_error_display_does_not_leak_credentials`,
  `redacted_url_display_keeps_path_visible`, SSRF/injection/secret-scan bodies and every sandbox
  refusal test stay, however trivial their shape looks.
- **Environment-gated qualification skips stay.** A skip that a workflow satisfies by setting
  `CODEGG_SANDBOX_QUALIFICATION=required` or a `CODEGG_RUN_*` opt-in is the documented fail-closed
  mechanism, not dead weight.
- **Disposition manifests may only shrink** (except for an entry added with the code change that
  needs it).
- **No test is moved into another target** to hide a removal; M003 owns moves.
- **The two corpus guards and their self-tests stay green.**

## 5. Scope

### In scope

- Retire only duplicate losers whose replacement preserves the same boundary; the current 13
  live residual groups are cross-crate and have no safe loser, so they remain recorded.
- The 13 `#[ignore]` tests: each becomes an explicit manual probe (a script or a documented
  command) or is deleted with its reason.
- No commented test attributes were found in the cited current paths; no action is justified.
- The 39 skip-before-assert triage: each either listed with a class and a satisfying workflow or
  converted to a test that asserts.
- The strict derived/trivial band after body-level triage.

### Explicitly out of scope

- Shape-only `matches!` / `is_ok()` bodies (889 / 220). Postmortem 0001 requires these to be
  **strengthened**, not deleted; they belong to the assertion-quality follow-up.
- Table-driven consolidation (M005).
- Any body that is short but asserts a real boundary value.

## 6. Required production changes

None. This milestone changes test sources and manifests only.

### Documentation and static guards

- `docs/test-duplication.toml` — remove each retired member; the file shrinks.
- `docs/test-assertion-quality.toml` — remove the retired entries; add a class/reason for any
  skip-before-assert body whose skip is legitimate and new since M007.
- `architecture/testing.md` — the *Pass and skip accounting* table's `opt-in-gated` and
  `environment-absent` counts are re-measured, not hand-edited.
- A retirement list in the closure record: function, file, property, where it remains proved.

## 7. Ordered work packages

### Work package A — Exact duplicates

Intent: remove only exact duplicate losers whose surviving member retains the same crate-boundary
check.

Required changes: current live residuals are all cross-crate; keep both members and leave the manifest
unchanged unless a concrete boundary-preserving loser is demonstrated.

Acceptance evidence: `python3 scripts/check_test_duplication.py` passes; each live residual remains
recorded as cross-crate with both members kept.

### Work package B — Ignored measures

Intent: a measure that never runs is not a test.

Required changes: record the manual command and expected observation for each retained probe in §3;
delete only when an equivalent automatic check exists. A routine test invocation must not write
tracked assets or worktree metadata.

Acceptance evidence: no ignored probe lacks a named reason and manual disposition. The ignore count
need not fall when the probe protects a distinct measurement, generation, or child-process role.

### Work package C — Commented attributes and skip triage

Intent: no test exists only as prose or only as a skip.

Required changes: no commented test attributes exist in the current source; retain the 39 qualified
skip dispositions after reconciling the 33-entry historical M007 accounting.

Acceptance evidence: `python3 scripts/check_test_assertion_quality.py` passes; its 39 skip entries match
the tree exactly, including 27 opt-in-gated and 12 environment-absent bodies.

### Work package D — Derived/trivial triage

Intent: remove bodies whose whole property is the derivation.

Required changes: body-level triage of the strict 58 plus clone/getter-named bodies; each removal
names the surviving proof. A `Send + Sync + Clone` bound test may stay once per type rather than per
generic instantiation.

Acceptance evidence: at least 58 retired, or a written reason for each kept body.

## 8. Failure, cancellation, restart, and contention semantics

Not applicable: no production path changes.

## 9. Compatibility and migration

Manifests are keyed by `file` and `name`, not line, so a removal does not shift other entries. A
renamed test must be updated in both manifests in the same change.

## 10. Required tests

### Focused unit tests

The two corpus guards are the tests: `check_test_duplication.py` and
`check_test_assertion_quality.py`, each with its `--self-test`.

### Integration tests

`scripts/verify.sh full` green after the removals.

### Restart and recovery tests

None.

### Contention and cancellation tests

None.

### Security and negative tests

The exclusion list in §4 is the control: the closure record names every security test considered and
kept.

### Migration and compatibility tests

None.

## 11. Required verification commands

```bash
python3 scripts/check_test_duplication.py --self-test
python3 scripts/check_test_duplication.py
python3 scripts/check_test_assertion_quality.py --self-test
python3 scripts/check_test_assertion_quality.py
python3 scripts/measure_test_portfolio.py --format toml
scripts/verify.sh guards plain
scripts/verify.sh full
```

## 12. Documentation updates

- `architecture/testing.md` pass/skip accounting counts.
- `docs/test-duplication.toml`, `docs/test-assertion-quality.toml` (shrink).
- The closure record's retirement list.

## 13. Acceptance criteria

1. At least **80** test functions retired, with an equivalence argument per function.
2. No security-relevant display/redaction/refusal test removed; the kept list is written down.
3. Both corpus guards pass with manifests smaller than at baseline.
4. No `#[ignore]` remains without a named reason; the count falls by 13 or each survivor states why
   it cannot run.
5. `scripts/verify.sh full` is green.
6. The portfolio total falls by at least the number retired and no other test changed.

## 14. Stop conditions

- The 39-vs-33 skip difference cannot be reconciled against the manifest.
- A retirement's equivalence argument depends on a test that is itself `#[ignore]`d or skipped.
- A security test appears in the trivial band (the exclusion rule is then wrong, and the owner
  reviews the rule rather than the test).
- A duplicate group's survivor is weaker than the member proposed for removal.

## 15. Closure evidence required

- The retirement list: `file::name`, property, surviving proof.
- The two manifests' before/after entry counts.
- Guard and self-test outputs.
- The `full` log and the portfolio total before/after.
- The security exclusion list.

## 16. Handoff notes

- The 13 duplicate groups are the *recorded* residual. Do not re-run M007's removal; extend the
  manifest only if the guard reports a new group.
- `Default::default()` in a body is usually a fixture. The strict proxy (named-trivial **and** no
  `assert_eq!`) is what the 58 counts; do not bulk-delete the 868.
- The shared-checkout and migration-layout assertions are written in more than one file on purpose
  in some cases (different crate boundaries). Confirm the group's boundary kind before removing.

## Source verification

**2026-12-08** — the counts and every named example were produced by
`scripts/rust_test_scan.py::collect_test_functions` at
`1a1023fe3a9b13dddeb0f7249cff788c15356f43`, and the duplicate groups by the scanner's
`duplicate_groups()`. No test was executed and `scripts/verify.sh` was not run for this plan.

**2026-12-09** — rechecked the current worktree with `collect_test_functions()` and
`duplicate_groups()`: 19,389 test functions and 13 live duplicate groups, all cross-crate.
The skip set matches the manifest exactly (39 entries: 27 opt-in-gated, 12 environment-absent);
the cited source paths have no commented test attributes. Read all 13 ignored sites and recorded
their manual dispositions in §3; `print_bm25_frontier` now has an explicit ignore reason. No test
function was retired, and the portfolio total is unchanged.

Both corpus guards and their self-tests pass. `scripts/verify.sh guards plain` reports 142 passed
and 2 failed: `audit_legibility.py` reports the pre-existing unwired `check_test_consolidation.py`,
and `check_first_party_skills.py` reports the stale
`crates/codegg-core/tests/user_prompt_queue.rs` citation after the M003 family move. These are
outside M004 scope. The full verification gate was not run under the handoff constraint.