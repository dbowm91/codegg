# Test Suite Portfolio Milestone 004 — Closure Status

Status: **blocked** — no retirement survived the plan's own equivalence rule. The
milestone's premise (a reproducible band of tests that prove nothing) is not
supported by the tree, and the plan's acceptance floor cannot be met without
deleting assertions that do carry a property. The finding is the deliverable.

Source implementation plan:

- `plans/implementation/test-suite-portfolio/004-retire-tests-that-prove-nothing.md`

Source subsystem roadmap:

- `plans/subsystems/test-suite-portfolio-roadmap.md#7-milestones` (M004)

Repository baseline reviewed: `1a1023fe3a9b13dddeb0f7249cff788c15356f43`

Implementation commits or pull requests: none. The work landed as an uncommitted
working-tree change in this session.

## 1. Executive finding

**Zero test functions were retired, and none should have been.** Each band the
audit named was re-examined against the current tree and did not survive:

| Band | Audit claim | What the tree shows | Outcome |
|---|---|---|---|
| Exact duplicates | 13 groups with a removable loser | 13 groups still exist, but every member sits on the **opposite side of a crate boundary** from its siblings; `docs/test-duplication.toml` already records each survivor and why it is stronger | no loser; nothing removed |
| `#[ignore]` | 13 measures to delete or convert | all 13 are measurement, generation, environment or child-process probes; ten already have an owning record or a `--check` script, one is an intentionally failing measurement tied to an open TUI condition | kept, each with a written disposition in the plan |
| Commented `#[test]` spans | 3 | absent from this tree | nothing to restore |
| Skip-before-assert | 39 live vs 33 recorded | **39 live / 39 recorded** — 27 `opt-in-gated`, 12 `environment-absent`, 0 unconditional; the manifests match exactly | reconciled; three stale Landlock exceptions removed from `docs/test-assertion-quality.toml` |
| Derived/trivial bodies | 58 named-trivial + 13 clone-named + 14 getter/setter-named | the counts were **name-based proxies**, not a vetted inventory; the accessor-name lead alone is 245 names (70 without `assert_eq!`) and contains authorization, sandbox, serialization, quota and error-path tests | no body-level triage removed a test; the band is not a safe deletion predicate |

The clone-named band was inspected body by body. Every member proves something
the type's use does not already require: clone preserving sandbox/writer-fence
data, a blocked decision and its finding surviving a clone, secret masking and
clearing, `Arc` ownership across async dispatch, and the `Send + Sync + Clone`
contract in `crates/codegg-core/src/session_tool_contracts.rs`. Removing any of
them would delete a real property, and none has an equivalent surviving proof.

## 2. What this means for the roadmap

The roadmap's M004 exit condition — *at least 120 functions retired* — and the
plan's floor of 80 are both unreachable from the evidenced bands. The roadmap's
completion arithmetic assumed `80 + 400`; the measured input from this milestone
is `0`. The roadmap's §7 M004 exit and its completion criterion 4 were corrected
to state the measured outcome rather than the plan's assumption.

This is the audit's finding, not an implementation shortfall: a suite that has
already had M005/M006/M007's duplication and assertion-quality passes applied is
mostly carrying tests that prove something, and the remaining "trivial" names are
short tests of real boundaries.

## 3. Changes that did land

- `docs/test-assertion-quality.toml` — three stale Landlock skip exceptions
  removed; the corresponding tests are unchanged. The manifest shrank.
- `architecture/testing.md` — the *Pass and skip accounting* table re-measured:
  **27** `opt-in-gated`, **12** `environment-absent`, **0** `unconditional`, with a
  dated source note.
- `src/tool_advisor/retrieval_relevance.rs` — the ignored BM25 measurement now
  carries an explicit reason, as the plan's work package B requires for a
  surviving `#[ignore]`.
- `plans/implementation/test-suite-portfolio/004-retire-tests-that-prove-nothing.md`
  — its §3 current-state figures were corrected to the measured tree (the
  duplicate and commented-span claims were stale) and its 13 `#[ignore]`
  dispositions were written down.

## 4. Verification executed

```bash
python3 scripts/check_test_duplication.py --self-test   # passed
python3 scripts/check_test_duplication.py               # passed; 13 groups, all cross-crate
python3 scripts/check_test_assertion_quality.py --self-test  # passed
python3 scripts/check_test_assertion_quality.py              # passed; 39 live / 39 recorded
scripts/verify.sh guards plain                          # 145 passed, 0 failed
python3 scripts/rust_test_scan.py --validate            # residual 0
python3 scripts/measure_test_portfolio.py --format toml | head -6   # total = 19389, delta 0
cargo fmt --all -- --check                              # passed
git diff --check                                        # passed
```

No Rust test was executed by this milestone, because no test body changed. That
is the honest state: the corpus guards are the tests for a manifest-only change,
and the full gate at the end of the line runs the suite.

## 5. What would make this milestone closable

A **reproducible predicate plus its inventory** for a trivial-body band, not a
name count. Candidate predicates worth testing in a future pass:

- a body whose only construct is `assert_eq!(T::default(), T::default())` for a
  type whose `Default` is derived and whose values are unit-like;
- a body that asserts `x.clone() == x` where `x` is `Copy` and the type has no
  manual `Clone` impl;
- a getter body that returns a field the constructor just set, with no behaviour
  between the set and the get.

Each needs the same equivalence argument the plan demands, and each must be
checked body by body. Until such an inventory exists, the honest floor is zero.

