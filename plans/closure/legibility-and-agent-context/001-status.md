# Legibility and Agent-Context Milestone Q001 — Closure Status

Status: closed
Source implementation plan: `plans/implementation/legibility-and-agent-context/001-legibility-baseline.md`
Source subsystem roadmap: `plans/subsystems/legibility-and-agent-context-roadmap.md` §7
Repository baseline reviewed: `d32161e87`
Implementation commits: the single workstream commit carrying Q001–Q007 on `feat/auto-20261128-eff72923`

## 1. Executive finding

The repository has one command that recomputes every number this line promises,
and it fails when a number rises. Nine metrics are gated by a ceiling, one of
them is a **floor** (so a scan that read fewer files cannot pass as a reduction),
three are recorded without gating, and a coverage block prints what was actually
read. The manifest is generated and the only writer is `--bank`.

The two deviations from the plan both **tighten** the baseline: one metric the
plan treated as recorded-only is gated, and `dead_widget_bodies` is gated at 1
because the single remaining body is the subject of a live equivalence test.

## 2. Requirement-to-evidence matrix

| Requirement (§13) | Evidence |
|---|---|
| Seven numbers are recomputed by one command | `python3 scripts/audit_legibility.py --report` prints 9 gated + 3 recorded + coverage |
| No number rises unnoticed | `--check` exits 1 on a rise or a broken floor; wired into `scripts/verify.sh` and CI |
| A scan cannot shrink silently | `rust_files_scanned` is `direction = "min"`, a floor at 1,581 |
| A gate must not depend on a human remembering | `--self-test`, `--check` and the default run are all in `run_guards()` and in CI |

## 3. Production implementation evidence

**The script.** `scripts/audit_legibility.py` reads Rust only through
`scripts/rust_test_scan.py`, never a regular expression. Modes: `--report`
(never fails), `--check` (the ratchet), `--bank` (the only writer of
`docs/legibility-baseline.toml`), `--json`, `--self-test`.

**Fail closed.** Every metric that depends on a scan also reports the number of
files the scan read. `rust_files_scanned` makes a partial scan a failure rather
than a win, which is the defect the milestone was created to stop: three guards
elsewhere in the tree were found reading zero files (Q005, §3).

**The nine gated metrics, banked after the workstream:**

| Metric | Banked | Direction |
|---|---|---|
| `comment_artifact_lines` | 197 | max |
| `history_narration_lines` | 1,020 | max |
| `dead_code_allows` | 214 | max |
| `dead_widget_bodies` | 1 | max |
| `unwired_guards` | 0 | max |
| `wired_without_self_test` | 0 | max |
| `agents_md_bytes` | 25,188 | max |
| `rust_files_scanned` | 1,581 | **min** |
| `registry_longest_row` | 1,987 | max |

Recorded, not gated: `comment_lines` 143,074, `skill_bytes` 312,526,
`tui_skill_lines` 634. Coverage block: 1,581 files scanned, 128 guards on
disk, 128 in `quick`, 112 in CI, `agents_md` budget 32,768.

**The document budget.** `scripts/check_doc_budget.py` (written in Q006) gates
`AGENTS.md` at 32,768 bytes and requires the Skills index to start before the
runtime's cut and to hold a row for every skill; a six-case `--self-test`
proves each rejection.

## 4. Verification executed

| Command | Result |
|---|---|
| `python3 scripts/audit_legibility.py --report` | exit 0, table above |
| `python3 scripts/audit_legibility.py --check` | `OK: every gated metric is at or under its recorded ceiling` |
| `python3 scripts/audit_legibility.py --self-test` | exit 0: measurement, include scanning, ceiling rejection, banking, pattern non-vacuity |
| `python3 scripts/check_doc_budget.py --self-test` | 25,188 / 32,768; index 2,828; 27/27 skills |
| `scripts/verify.sh quick` / `full` | recorded in `plans/closure/legibility-and-agent-context/receipts.md` |

The local runs are local. CI is not claimed here.

## 5. Invariant review

No production behaviour changed: the milestone adds a measurement and two gates.
The script reads the tree and writes only its own manifest.

## 6. Failure and recovery review

**A defect this milestone shipped and then fixed at closure.** `--check` failed
for a gated metric that had no recorded ceiling — `registry_longest_row`, the
metric promoted from recorded to gated — until a bank recorded one. Until then
`quick` would have failed on its own new gate. The failure was found by running
`--check` against the final tree rather than by reading the code, which is the
only way this class surfaces; it is recorded because the promotion was the
deviation that created it.

**Self-test coverage of the gate itself.** `--self-test` injects a synthetic
tree and proves five things: the measurement is what it claims, include-file
scanning works, a hand-edited ceiling below the measurement is rejected, banking
lowering a ceiling is what a reduction produces, and the artifact patterns are
non-vacuous (the audit passes when the pattern list is emptied, so a metric that
never matches cannot look like a reduction).

## 7. Migration and compatibility review

No storage, schema or wire change. The manifest is a new generated file; the two
gate files gained invocations, and neither lost one.

## 8. Security review

Nothing here authorizes anything. The measurement reads source and documentation
and writes one file it owns.

## 9. Documentation and operations

`architecture/testing.md` gained `## Guard catalogue`, which states how to
re-derive the guard set rather than trusting a count, that Rust is never scanned
with a regex, the two generated budgets and their `--bank`-only rule, and the
add-or-retire rule for a guard. `AGENTS.md` prints the derivation command and
states no count.

## 10. Unresolved findings

- **low** — `registry_longest_row` measures the longest **table row**, not the
  longest line. The plan named "no row over 2,000 characters" and the first
  implementation measured a line, which reported an 8,549-character prose
  bullet; a row is what a reader scans, so the measurement was corrected to the
  table and the 15 long prose bullets were left alone.
- **low** — three quarters of the gated metrics are repository-wide counts whose
  movement has no single owner. A future line that raises one is expected to
  bank deliberately, and the bank is visible in review.

## 11. Roadmap disposition

Q001 is closed, and it gates Q003–Q007: each later milestone is judged on a
number this one measures. Q002's `dead_widget_bodies` and Q005's two guard
metrics are supplied here.

## 12. Registry updates

The roadmap's milestone table moves Q001 to closed. `docs/legibility-baseline.toml`
is listed among the generated manifests that only their `--bank` may write.
