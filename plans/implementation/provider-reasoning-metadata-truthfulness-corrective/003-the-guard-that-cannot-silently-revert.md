# Provider Reasoning Metadata Truthfulness Milestone R003 — The guard that cannot silently revert

Status: implemented — closed; closure record `plans/closure/provider-reasoning-metadata-truthfulness-corrective/003-status.md`.

Repository baseline: `1c40b84cb` (branch `feat-auto-20261128-eff72923`).

Source roadmap:

- `plans/subsystems/provider-reasoning-metadata-truthfulness-corrective-addendum.md#7-milestones` (R003)

Long-term requirements:

- `plans/000-long-term-specification.md`

Applicable ADRs:

- ADR-0050 — its supersession note carries the pointer to this milestone's decision record; the ADR body is not edited.

Primary class: invariant

## 1. Objective

Make the offer rule mechanical and record the oscillation, so a future corrective cannot flip it back without saying so.

## 2. Why this milestone needs R001

The guard encodes whichever rule the code implements. Writing it before R001 lands would pin the current fallback ladder — the defect.

## 3. Current implementation evidence

- The tree's guards are Python scripts with a `--self-test` that injects the defect and proves rejection, wired into `run_guards()` in `scripts/verify.sh`. `scripts/check_reasoning_intent_fidelity.py` already exists for the provider crate's intent fidelity.
- No guard covers the offer path. The only pin is the Rust test beside `reasoning_options` that asserts the fallback offers every known label — the opposite of the rule D1 sets.
- Rust must be read through `scripts/rust_test_scan.py`; a regex over Rust misreads lifetimes and undercounts tests.

## 4. Invariants that must not regress

- The guard has its own `--self-test` and runs in `quick`.
- It does not weaken or duplicate the disposition guard or the intent-fidelity guard.
- It reads Rust only through the shared scanner.
- No guard weakened, no test `#[ignore]`d, no `#[allow]`/`#[expect]` added.

## 5. Scope

### In scope

- A guard over the asset records' provenance: every declared label carries a source date.
- A guard link to the Rust test that enforces the offer rule, so deleting the test fails.
- `--self-test`.
- The decision record.

### Explicitly out of scope

- Re-implementing the offer rule in Python.
- Other providers' catalogs.
- The disposition manifest (the closed notification line's guard).

## 6. Required production changes

### Static guard

The guard — `scripts/check_reasoning_offer_provenance.py` — asserts two things:

1. Every adapter record that declares `accepted_effort_labels` carries a source date and a source reference; a record without one fails.
2. The Rust test that asserts "an unestablished axis offers no label" exists and is not `#[ignore]`d, found through `scripts/rust_test_scan.py`.

A `--self-test` injects a record with labels and no date, and a removed test, and proves both are rejected.

### Decision record

A short record names D1, the dispositions R001 read, and the reason for each, so a future change is a documented choice rather than a fourth oscillation. It lives in this milestone's closure record; `architecture/provider.md` states the rule, and ADR-0050's Supersession section links to the closure record without editing the decision body.

### Documentation and static guards

- The guard is added to `run_guards()` and therefore to CI (CI is a strict subset of `quick`).

## 7. Ordered work packages

### Work package A — The asset provenance rule

Intent: an unattributed ladder fails.

Required changes: the guard and its self-test.

Acceptance evidence: the guard passes on the tree; the self-test rejects an undated record.

### Work package B — The test link

Intent: deleting the rule's test fails the guard.

Required changes: locate the test through the scanner by name; fail if absent or ignored.

Acceptance evidence: the self-test rejects a removed test.

### Work package C — Wiring

Intent: it runs.

Required changes: `run_guards()`; the CI subset check.

Acceptance evidence: `scripts/verify.sh quick` runs it; the guard fails when its rule is violated.

### Work package D — The decision record

Intent: the oscillation is documented.

Required changes: the record in the closure; the `architecture/provider.md` rule; the ADR-0050 link.

Acceptance evidence: the three edits.

## 8. Failure, cancellation, restart, and contention semantics

- The guard fails on a stale record even when the code compiles.
- The guard's self-test failure is a guard failure, not a skip.
- A new adapter without a source date fails until dated.
- The guard does not depend on a network read.

## 9. Compatibility and migration

None. A guard and documentation.

## 10. Required tests

- The guard's `--self-test` injects an undated record and a removed test.
- The guard passes on the delivered tree.
- `quick` includes it.

## 11. Required verification commands

```bash
python3 scripts/check_reasoning_offer_provenance.py --self-test
python3 scripts/check_reasoning_offer_provenance.py
scripts/verify.sh quick
```

The implementer may run the first two; the orchestrator runs `quick`.

## 12. Documentation updates

- `architecture/provider.md` — the rule and the guard.
- ADR-0050's Supersession section — one pointer line.

## 13. Acceptance criteria

1. An undated declared label fails.
2. A removed or ignored offer test fails.
3. The guard has a self-test that proves both.
4. It runs in `quick`.
5. The decision record exists and is linked.

## 14. Stop conditions

Stop and report rather than improvise when:

- the guard would need a regex over Rust (use the scanner or fail);
- ADR-0050 cannot be linked without editing its decision body;
- the guard duplicates an existing one;
- the self-test cannot inject the defect without touching the real assets.

## 15. Closure evidence required

- The guard and its self-test output.
- The decision record.
- The ADR-0050 pointer.
- `quick` result, labelled as run or not run.

## 16. Handoff notes

- A guard that only lists today's labels protects nothing; it must fail when the rule is violated.
- Write the decision record before the guard, so the guard encodes a decision rather than the current code.
- This milestone does not re-argue D1. It records it.
