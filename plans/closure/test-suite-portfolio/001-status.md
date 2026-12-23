# Test Suite Portfolio Milestone 001 — Closure Status

Status: **closed**

Source implementation plan:

- `plans/implementation/test-suite-portfolio/001-measured-inventory-and-banked-ceiling.md`

Source subsystem roadmap:

- `plans/subsystems/test-suite-portfolio-roadmap.md#7-milestones` (M001)

Repository baseline reviewed: `1a1023fe3a9b13dddeb0f7249cff788c15356f43`

Implementation commits or pull requests: none. The milestone landed as an
uncommitted working-tree change in this session, reviewed against the plan above.

## 1. Executive finding

The size of the test portfolio is now a measured, recorded and deliberately changed
quantity, and the two documents that quoted a stale count no longer do.

One script measures the tree through the repository's own Rust-aware scanner, one
manifest records the allowed maximum with its date and baseline commit, and one guard
fails in both directions: when the tree exceeds the ceiling, and when the ceiling sits
above the tree. The second direction is what the plan's "re-bank the ceiling downward in
the same change that retires the tests" rule needs in order to be enforceable at all —
without it a reduction leaves headroom that a later test can spend silently.

No test function was added, removed or edited. The total is **19389** before and after,
and the scanner's own `--validate` residual is zero in all three trees.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result |
|---|---|---|
| The measurement reports 19389 with the plan's tree split | `scripts/measure_test_portfolio.py --format toml`: `total = 19389`, `crates = 9604`, `src = 5600`, `tests = 4185`, `unattributed = 0` | pass |
| Two consecutive runs differ only in `measured_at` | `diff <(grep -v '^measured_at' a) <(grep -v '^measured_at' b)` reported no difference (`DETERMINISTIC`); 97 `[[targets]]` rows | pass |
| A fixture tree with a known count produces that count | guard `--self-test`: the four-function fixture measures 4, and the injected fifth makes it 5 | pass |
| The ceiling manifest records the maximum with provenance | `docs/test-portfolio.toml`: `schema_version = 1`, `ceiling = 19389`, `banked_on = "2026-12-08"`, `banked_at = "1a1023fe3a9b13dddeb0f7249cff788c15356f43"`, a reason naming this milestone | pass |
| An unknown `schema_version` is refused, not guessed | `--self-test`: `schema_version 99 is not supported (this guard understands 1); refusing to guess` | pass |
| A missing reason is refused | `--self-test`: `reason must record a non-empty string` | pass |
| The guard rejects injected growth | `--self-test`: `rejected an injected +1: the test portfolio exceeds its banked ceiling: 5 functions, ceiling 4 (+1)` | pass |
| The guard rejects a ceiling above the tree | `--self-test`: `rejected a ceiling above the tree: the banked ceiling sits above the measured tree: 4 functions, ceiling 5 (-1)` | pass |
| Two banks leave one ceiling, and a concurrent pair cannot tear the file | `--self-test`: one `ceiling = 4` line after two banks; two threads banking concurrently leave a parseable manifest at 4 | pass |
| The guard does not follow a symlink out of the root | `--self-test`: a symlink to a three-test file outside the fixture root leaves `total` at 4 and reports `skipped_outside_root = 3` | pass |
| The guard runs in the `plain` tier and `quick` stays green | `scripts/verify.sh quick` exited 0 (`==> Quick verification passed.`); `run_guards` now names **143** `plain` commands, one more than the baseline's 142 | pass |
| The overview carries the measured total | `architecture/overview.md` *Verified counts*: new `Test functions` row, 19389, Source `scripts/measure_test_portfolio.py` | pass |
| No document presents 15919 as current | `architecture/testing.md` totals section: the dated tables are marked `(superseded)` and the section points at the overview row and the bank; `architecture/overview.md` carries a dated reconciliation note | pass |
| No test function added, removed or edited | `scripts/measure_test_portfolio.py` total 19389 before the documentation edits and 19389 after; `scripts/rust_test_scan.py --validate` residual 0 | pass |

## 3. Implementation evidence

- `scripts/measure_test_portfolio.py` — the measurement. It imports
  `scripts/rust_test_scan.py` and does not parse Rust itself. Target attribution is
  derived from each package's declared `[[test]]` tables plus Cargo's autodiscovery
  (`tests/<name>.rs`, `tests/<name>/main.rs`), not from a filename heuristic; a source
  file under a package with both `src/lib.rs` and `src/main.rs` is reported under both
  targets and counted once in the total.
- `docs/test-portfolio.toml` — the allowed maximum and its provenance. `--bank` is its
  only writer: it re-measures, requires a reason, and refuses an explicit value that
  disagrees with the measurement.
- `scripts/check_test_portfolio.py` — the guard, with `--self-test`.
- `scripts/verify.sh` — one `plain` entry and one `self-test` entry, beside the other
  corpus guards.
- `architecture/overview.md` — the `Test functions` row; `Guard scripts (all)` 134 → 135
  (the new guard script) and its `Source` text updated with it; a dated count
  reconciliation note; a dated *Source verification* paragraph.
- `architecture/testing.md` — the totals section stops quoting a current number, names
  the two owners, marks the dated tables as history, and carries a dated verification
  paragraph.

## 4. Verification executed

```bash
python3 scripts/rust_test_scan.py --validate
# ok: tests: 4185 attributes = 4185 parsed functions + 0 templates (residual 0)
# ok: src: 5600 attributes = 5600 parsed functions + 0 templates (residual 0)
# ok: crates: 9605 attributes = 9604 parsed functions + 1 template (residual 0)
# ok: mask lost no newline in any file; ok: mask gained no newline in any file
# rust_test_scan --validate: all checks pass

python3 scripts/check_test_portfolio.py --bank --reason "M001: the first bank ..."
# banked test portfolio ceiling at 19389

python3 scripts/check_test_portfolio.py
# test portfolio guard passed: 19389 functions, ceiling 19389, banked 2026-12-08 at 1a1023fe3a9b

python3 scripts/check_test_portfolio.py --self-test
# rejected an injected +1 ...; rejected a ceiling above the tree ...
# refused an unknown schema version ...; refused a missing reason ...
# excluded 3 functions behind a symlink
# test portfolio guard self-test passed

AWK_COUNT_OF_plain_lines_IN_run_guards=143   # 142 at the baseline
ls scripts/check[-_]* | wc -l               # 135 (134 at the baseline)

scripts/verify.sh quick
# ==> Quick verification passed. (exit 0)
```

The `quick` run above is the one recorded in this session after the guard was wired;
its guard tier ran concurrently, so the new 24 s measurement job did not extend the
tier's wall clock beyond its longest existing job. `scripts/verify.sh full` was **not**
run for this milestone, because the milestone changes no test and the two later
milestones in the same session each require a `full` run of their own; M002–M005's
closure records carry the `full` evidence.

## 5. Decisions and deviations

- **The ratchet is two-directional.** The plan requires an injected +1 to fail and a
  reduction to be banked downward in the same change. Both are enforced, and the
  self-test proves both. This is stricter than the plan's literal acceptance list and is
  the only form in which "the gain is locked" is checkable.
- **Manifest keys are `snake_case`.** The plan's prose writes `schema-version` and
  `banked-on`; the repository's manifests (`docs/comment-budget.toml`,
  `docs/test-ownership.toml`) use `snake_case`, and the guard reads it either way. The
  semantic content — version, ceiling, date, baseline, reason — is exactly the plan's.
- **No CI wiring.** The plan's deliverable boundary is one `run_guards` entry, and CI is
  a strict subset of `full`; adding a `ci.yml` step is a workflow change with its own
  guard-count consequences and was not in this milestone. `full` runs the guard, so the
  pre-push gate is covered. This is recorded as deferred work on the registry row.
- **`scripts/measure_overview_counts.py` is untouched.** It has no `--check` mode (the
  plan anticipated one), and it does not read `architecture/overview.md`; its rows are
  printed for comparison. The overview row was therefore verified against the measuring
  script directly, which is the same authority the row names.

## 6. Residual risk

- The ceiling counts **source** test functions, including those a platform or feature
  gate compiles out on this host (~327 by the plan's measurement). That is intentional:
  the ratchet governs authoring, not one host's execution. It is stated in the manifest
  header and in the measurement's own docstring.
- A file compiled into both a library and a binary target is counted under both target
  rows and once in the total. Per-target sums therefore exceed the total by design; the
  guard compares the total only.

## 7. Handoff

M002, M003, M004 and M005 cite this total as their before-value and re-bank the ceiling
downward as they retire or collapse functions. Any raise is a `--bank` with a reason;
no passing run raises it.

