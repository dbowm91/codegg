# Test Suite Portfolio Milestone 001 — Measured Inventory and a Banked Ceiling

Status: ready for handoff

Repository baseline: `1a1023fe3a9b13dddeb0f7249cff788c15356f43`

Source roadmap:

- `plans/subsystems/test-suite-portfolio-roadmap.md#7-milestones` (M001)

Long-term requirements:

- `plans/000-long-term-specification.md#30-completion-criteria` — closure is executed evidence; the
  suite's size is the thing the evidence is made of.
- `plans/000-long-term-specification.md#29-system-invariants` — measurement must not weaken a gate.

Applicable ADRs:

- None. No architecture contract changes.

Primary class: infrastructure

## 1. Objective

Make the size of the test portfolio a **measured, recorded and deliberately changed** quantity:
one script measures it, one manifest holds the allowed maximum, one guard fails on growth, and the
two documents that currently quote a stale count stop doing so.

## 2. Why this milestone is ready

- The measurement exists: `scripts/rust_test_scan.py` is the shared Rust-aware scanner, its
  `--validate` mode asserts parsed functions equal test attributes in every file, and it is already
  the foundation of `check_test_duplication.py` and `check_test_assertion_quality.py`.
- The ratchet pattern exists and is proven: `docs/comment-budget.toml` with
  `scripts/check_comment_budget.py`, whose only writer is `--bank`, and whose ceiling is raised by a
  reviewed act rather than by a passing test run.
- The count is already stale in one place and absent from the other: `architecture/testing.md`
  records **15,919** functions as of 2026-10-21, while the tree measures **19,389** at this baseline
  (a 21.8% increase in seven weeks), and `architecture/overview.md`'s *Verified counts* table has an
  integration-test-*files* row but no function row.
- No hard dependency. Nothing else in the roadmap has to land first.

## 3. Current implementation evidence

Measured at the baseline with the scanner (no test executed):

| Quantity | Value |
|---|---|
| Test functions | 19,389 |
| `tests/` | 4,185 |
| `src/` | 5,600 |
| `crates/` | 9,604 |
| Distinct names executed by the sweep | 18,869 |
| Names executed only by the feature pass | 193 |
| Functions compiled out on this host/config | ~327 (platform and feature gates) |

Relevant repository facts:

- `scripts/rust_test_scan.py::collect_test_functions` returns every test function with `tree`,
  `rel`, `line`, governing `attributes`, `body_text`, `body_code` and a content digest. It is the
  only parser this plan may use.
- `scripts/measure_overview_counts.py` re-measures *some* `architecture/overview.md` rows, including
  an integration-test-files row (`tests/*.rs` plus `tests/*/*.inc`); it does not count test
  functions, and this plan does not extend it — the portfolio measurement is its own script because
  it has a different output and a different consumer.
- `docs/comment-budget.toml` records a corpus ceiling and is written only by
  `python3 scripts/check_comment_budget.py --bank`. Its structure is the model to follow.
- `architecture/testing.md`'s *Test-suite totals* section quotes the 2026-10-21 table and the M007
  84-removal reconciliation. The reconciliation is history and stays; the total is stale and moves.

## 4. Invariants that must not regress

- **No test function is added, removed or edited by this milestone.** The count it records is the
  tree's count, not a target.
- **One fact, one place.** The measured total belongs in `architecture/overview.md`'s *Verified
  counts* table. The ceiling belongs in `docs/test-portfolio.toml`. No third document repeats either.
- **The guard can fail.** Its `--self-test` must inject growth and require rejection; a guard that
  cannot fail is not evidence.
- **Raising the ceiling is an explicit write**, never a side effect of running the guard: `--bank`
  requires a date, a baseline and a reason, and it is the only writer.
- **A reduction re-banks the ceiling downward** in the same change that removes the tests, so the
  gain is locked; the ceiling is a maximum, never a target to grow into.
- **`quick` remains under three minutes and still runs no test function.**
- **The scanner is never replaced by a regex.** A regex over this tree undercounts `tests/` by 76%.

## 5. Scope

### In scope

- A measurement script over `rust_test_scan.py`.
- A ceiling manifest with provenance.
- A guard with a self-test, wired into the `plain` tier.
- The two documentation corrections named in §12.

### Explicitly out of scope

- Removing any test (M004, M005).
- Changing `scripts/verify.sh`'s modes other than adding one `plain` guard line.
- Per-package ceilings, per-binary ceilings, or a render/execution-time budget.
- Extending `scripts/measure_overview_counts.py`.

## 6. Required production changes

### Core/domain

None.

### Storage and migrations

None.

### Protocol and DTOs

None.

### Runtime and concurrency

None.

### Frontend or operator surface

None.

### Security and authorization

None. The script reads source files; it grants nothing and executes nothing.

### Documentation and static guards

- `scripts/measure_test_portfolio.py` — a thin, deterministic consumer of `rust_test_scan.py`. It
  emits JSON and TOML with: `schema-version`, `measured-at`, `baseline-sha`, `total`, `[trees]`,
  `[[targets]]` (package, target, functions). It must not implement its own Rust parsing.
- `docs/test-portfolio.toml` — `schema-version = 1`, `ceiling`, `banked-on`, `banked-at`, `reason`.
  It records the **allowed maximum**, not the measurement.
- `scripts/check_test_portfolio.py` — measures, compares, prints the delta; `--bank <n>` with
  `--reason` and the current baseline is the only writer; `--self-test` injects +1 into a fixture
  copy and requires a non-zero exit.
- `scripts/verify.sh` — one `plain` entry for the guard, beside the other corpus guards.
- `architecture/overview.md` — one new *Verified counts* row (`Test functions`) whose Source column
  names `scripts/measure_test_portfolio.py`.
- `architecture/testing.md` — the totals section stops quoting a current total and points at the
  overview row and the ceiling manifest; the 2026-10-21 table and the M007 reconciliation stay as
  dated history with an explicit "superseded as a current count" note.

## 7. Ordered work packages

### Work package A — Measurement script

Intent: a stable machine-readable inventory.

Required changes: `scripts/measure_test_portfolio.py` with `--format json|toml`, `--baseline` (a
git rev, defaulting to `HEAD`), and `--output`. Per-target attribution derives from the scanner's
`rel` and the Cargo target map, not from a filename heuristic; where a file belongs to more than
one target, the script reports both and the total counts the function once.

Acceptance evidence: running it at this baseline prints `total = 19389` and the tree split in §3;
two consecutive runs are byte-identical apart from `measured-at`; a fixture tree under `/tmp` with a
known count produces that count.

### Work package B — Ceiling manifest

Intent: the allowed maximum, with provenance.

Required changes: `docs/test-portfolio.toml` at `ceiling = 19389`, `banked-on = 2026-12-08`,
`banked-at = 1a1023fe3a9b13dddeb0f7249cff788c15356f43`, and a reason that names this milestone. A
comment block states the `--bank` rule in the style of `docs/comment-budget.toml`.

Acceptance evidence: the guard reads it without a schema error; an unknown `schema-version` is
refused rather than guessed.

### Work package C — Guard and self-test

Intent: growth is a failure, not a surprise.

Required changes: `scripts/check_test_portfolio.py`; a `--self-test` that copies the manifest and a
fixture count one above the ceiling and requires rejection; an over-ceiling failure message that
names the current total, the ceiling, the delta and the two legal remedies (retire an equivalent
test, or `--bank` with a reason).

Acceptance evidence: `--self-test` exits non-zero on the injected growth and zero on an unchanged
fixture; the real guard passes at this baseline.

### Work package D — Gate wiring

Intent: the guard runs where every other read-only guard runs.

Required changes: one `plain` line in `scripts/verify.sh::run_guards`.

Acceptance evidence: `scripts/verify.sh guards plain` reports one more plain guard than the
baseline's 142 and passes.

### Work package E — Documentation correction

Intent: no document quotes a stale current count.

Required changes: the overview row and the testing.md pointer described in §6.

Acceptance evidence: `python3 scripts/measure_overview_counts.py --check` passes (or the script's
documented equivalent); a search for `15,919` in `architecture/` finds only the dated historical
table with its superseded note.

## 8. Failure, cancellation, restart, and contention semantics

- If the scanner's `--validate` residual is non-zero, the guard **fails** and reports the file; it
  never falls back to a regex and never reports a partial total as the total.
- If a test function cannot be attributed to a target, the total is still reported and the
  unattributed remainder is printed; the guard fails only on the total exceeding the ceiling.
- `--bank` is a single write with an exclusive open; two concurrent banks must not interleave.

## 9. Compatibility and migration

No compatibility surface. The manifest is internal; the previous absence of a ceiling is not a
contract. The overview row is additive.

## 10. Required tests

### Focused unit tests

- The measurement script's own tests are *not* Rust tests: a shell/Python fixture under `/tmp` with
  a known count is the evidence, because the script's input is source text.
- `check_test_portfolio.py --self-test` (injected growth rejected; unknown schema refused;
  `--bank` writes once).

### Integration tests

None. No production path consumes this.

### Restart and recovery tests

None.

### Contention and cancellation tests

A concurrent `--bank` pair must leave one ceiling and one provenance row, not a torn file.

### Security and negative tests

The guard must not follow a symlink out of the repository when it measures; it takes the same root
the scanner takes.

### Migration and compatibility tests

An unknown `schema-version` is refused.

## 11. Required verification commands

```bash
python3 scripts/rust_test_scan.py --validate
python3 scripts/measure_test_portfolio.py --format toml
python3 scripts/check_test_portfolio.py --self-test
python3 scripts/check_test_portfolio.py
python3 scripts/measure_overview_counts.py --check   # or the script's documented check mode
scripts/verify.sh quick
```

Do not claim a command in the closure record that was not actually run.

## 12. Documentation updates

- `architecture/overview.md` — new *Verified counts* row.
- `architecture/testing.md` — totals section becomes a pointer; the historical table keeps its date
  and gains a one-line supersession note.
- No `docs/` user-facing change: this is an internal measurement.

## 13. Acceptance criteria

1. `scripts/measure_test_portfolio.py` reports **19,389** functions at the baseline, with the tree
   split in §3.
2. `docs/test-portfolio.toml` exists with `ceiling = 19389` and provenance.
3. `scripts/check_test_portfolio.py --self-test` rejects injected growth and refuses an unknown
   schema version.
4. The guard is in the `plain` tier and `scripts/verify.sh quick` is green and still under three
   minutes.
5. `architecture/overview.md` carries the measured total; `architecture/testing.md` no longer
   presents 15,919 as current.
6. No test function was added, removed or edited.

## 14. Stop conditions

- The scanner's `--validate` residual is non-zero, or its `collect_test_functions` cannot attribute a
  file the plan needs.
- The count cannot be made deterministic across two runs.
- The guard cannot be made to fail on an injected defect.
- Wiring the guard pushes `quick` past three minutes on a warm tree.
- A required documentation change would delete historical evidence rather than mark it superseded.

## 15. Closure evidence required

- The measurement output and the `--validate` output, quoted.
- The guard's self-test output and the real guard's output.
- The `quick` log with its timing and the new plain-guard count.
- The overview row and the testing.md diff.
- A statement that no test function changed, with the before/after total identical.

## 16. Handoff notes

- **Do not compare the 2026-10-21 per-tree split to today's.** The table's `src`/`crates`
  attribution differs from the scanner's `tree` field; only the **totals** are comparable
  (15,919 → 19,389). The plan's §3 split is today's scanner's own.
- `architecture/testing.md` says the suite's size is measured and reproducible; that sentence
  becomes true again through this milestone, not through a hand-edited number.
- Banking a raise is a reviewed act and needs the owner's reason; a passing guard run never raises
  the ceiling.

## Source verification

**2026-12-08** — the counts in §3 were produced by `scripts/rust_test_scan.py::collect_test_functions`
at `1a1023fe3a9b13dddeb0f7249cff788c15356f43`; the 142 plain-guard figure and the three-minute bound
come from `architecture/testing.md`'s 2026-12-08 source note. `scripts/verify.sh` was not run for
this plan and no test was executed.