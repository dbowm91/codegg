# Test Suite Portfolio Milestone 005 — Collapse Same-Shape Corpora

Status: ready for handoff

Repository baseline: `1a1023fe3a9b13dddeb0f7249cff788c15356f43`

Source roadmap:

- `plans/subsystems/test-suite-portfolio-roadmap.md#7-milestones` (M005)

Long-term requirements:

- `plans/000-long-term-specification.md#29-system-invariants` — adversarial coverage is evidence; the
  corpus may change shape, not disappear.
- `plans/000-long-term-specification.md#30-completion-criteria` — a failure must still name what
  failed.

Applicable ADRs:

- None.

Primary class: polish

## 1. Objective

Turn the same-shape test corpora — one helper, one assertion, N literals — into **one labelled test
per behaviour with a case table**, keeping a named boundary representative for every class. Target:
at least 400 functions collapsed, with failure attribution preserved by a case label.

## 2. Why this milestone is ready

- The ceiling is measured: **410** blanked-mask groups cover **1,404** functions and **994**
  redundant copies. These are not duplication-guard violations — the guard hashes literals, so a
  literal-only sibling is deliberately distinct — which is exactly why this is a policy change
  rather than a cleanup.
- The shape is concrete: 48 `classify_command → RawShell` no-crash siblings; 31
  `compile_program → is_err` siblings; 25 `accept_*_and_emit`; 19 smuggling siblings; 19
  `git_branch_lower_d_is_mutating`; 18 `git_clean_fdx_is_high`; 16 `reject_import`.
- M004 lands first (hard dependency): table a corpus while it still contains an exact duplicate and
  the duplicate is immortalised in the table.

## 3. Current implementation evidence

Largest same-shape groups by member count (blanked mask; literals ignored):

| Group | Members | Shape |
|---|---|---|
| `classify_command → RawShell` no-crash | 48 | `tests/command_git/command_routing_adversarial.inc`, `context_projection_adversarial.inc` |
| `compile_program → is_err` | 31 | `tests/tool_programs/tool_program_language.inc` |
| `accept_*_and_emit` | 25 | language/parser corpus |
| smuggling | 19 | `semicolon_smuggling_*`, `*_does_not_crash` |
| `git_branch_lower_d_is_mutating` | 19 | `src/command_intent/mod.rs` |
| `git_clean_fdx_is_high` | 18 | `crates/eggsentry/src/command.rs` |
| `reject_import` | 16 | `crates/codegg-core/src/tool_program/parser.rs` |

File concentration (same-shape + helper-token): `src/command_intent/mod.rs` 107,
`command_routing_adversarial.inc` 70, `context_projection_adversarial.inc` 68,
`tool_program_language.inc` 62, `tests/ide_protocols/lsp.inc` 60,
`crates/eggsentry/src/command.rs` 58, `codegg-tui/src/app/mod.rs` 48,
`src/command_intent/plan.rs` 43, `crates/codegg-git/src/parser.rs` 42.

## 4. Invariants that must not regress

- **Every removed function's distinct input survives as a case.** The mechanism is a manifest plus a
  guard: each collapsed member's distinguishing literal must appear in the survivor's case table.
- **A boundary representative is named per class.** For adversarial corpora the class boundary is
  part of the coverage; the plan requires the representative test to exist and be named.
- **A failure still names its case.** Every assertion carries the case label (its input and expected
  outcome) so a red run prints which literal failed, not just "cases[7]".
- **The corpora remain adversarial.** A table is not a fuzz replacement: every case in the table is
  an explicit input that the old test wrote down.
- **Rust is never scanned by regex.** Any measurement uses `scripts/rust_test_scan.py`.
- **M004 has landed.** No group may contain an exact duplicate or an `#[ignore]`d member.

## 5. Scope

### In scope

- Tier A: non-adversarial classifier corpora (`command_intent`, `eggsentry`, `codegg-git`).
- Tier B: adversarial corpora (routing, projection, program language, smuggling), with boundary
  representatives retained.
- Tier C: render/LSP corpora where the fixture is cheap enough that a table does not serialise.
- The consolidation manifest and its guard.

### Explicitly out of scope

- Shape-only assertion upgrades (`matches!`, bare `is_ok()`), owned by the postmortem-0001
  follow-up.
- Removing a corpus class or reducing its case set below the old coverage.
- Fuzz/property-based replacement.

## 6. Required production changes

None. Test sources and one new manifest/guard only.

### Documentation and static guards

- `docs/test-consolidation.toml` — `schema-version = 1`; per group: `survivor = file:name`, `shape`,
  `cases` (the literals folded into the table), `boundary` (the retained representative test),
  `removed` (the functions deleted).
- `scripts/check_test_consolidation.py --self-test`: fails when a recorded case literal is absent
  from the survivor's table, when a `boundary` test does not exist, or when a recorded removed
  function still exists.
- `scripts/verify.sh`: one `plain` guard entry.
- `architecture/testing.md`: a short paragraph on table-driven corpora and the label rule.

## 7. Ordered work packages

### Work package A — Tier A, non-adversarial classifiers

Intent: the lowest-risk 200–300 functions.

Required changes: convert `src/command_intent/mod.rs` (107), `crates/eggsentry/src/command.rs`
  (58), `crates/codegg-git/src/parser.rs` (42 plus the shared `parse_git_argv` corpus) to labelled
  case tables with one test per behaviour.

Acceptance evidence: the function count falls; each table's assertion prints the case label; the
guard confirms every removed literal appears.

### Work package B — Tier B, adversarial corpora

Intent: collapse without losing a class.

Required changes: `command_routing_adversarial.inc` (70), `context_projection_adversarial.inc`
  (68), `tool_program_language.inc` (62), the 19-member smuggling corpus. Each class keeps its named
  representative; the table holds the rest.

Acceptance evidence: the guard's `boundary` entries resolve to real tests; a deliberately injected
  missing literal fails the self-test; `full` green.

### Work package C — Tier C, render and LSP

Intent: only where the fixture is cheap.

Required changes: `tui_render.inc`'s `assert_render_ok` corpus (100) and `lsp.inc` (60) where a case
  table does not force a serial subprocess per case; otherwise record the group as exempt with the
  reason.

Acceptance evidence: the exemption list is written and justified; no serial family grows.

### Work package D — Manifest and guard

Intent: the consolidation is a record, not a deletion.

Required changes: the manifest and guard above, wired into `plain`.

Acceptance evidence: the guard fails on an injected missing case and on a stale `removed` entry;
  the real tree passes.

## 8. Failure, cancellation, restart, and contention semantics

- A table that spawns a subprocess per case is not a consolidation if the old tests shared one
  fixture; it is a serialization. Tier C exists to prevent that.
- A table that runs cases in a loop loses per-case test isolation; the assertion must therefore be
  a hard `assert!` with the label, never a collected-and-reported list, so the first failing case
  stops the test and prints its label.

## 9. Compatibility and migration

`docs/test-duplication.toml` and `docs/test-assertion-quality.toml` entries for a collapsed member
must be removed in the same change (their guards key on `file:name`).

## 10. Required tests

### Focused unit tests

Each survivor's own table; the consolidation guard's self-test.

### Integration tests

`scripts/verify.sh full` green.

### Restart and recovery tests

None.

### Contention and cancellation tests

None.

### Security and negative tests

The adversarial corpora's cases are the negative tests; the guard proves none was dropped.

### Migration and compatibility tests

None.

## 11. Required verification commands

```bash
python3 scripts/rust_test_scan.py --validate
python3 scripts/measure_test_portfolio.py --format toml
python3 scripts/check_test_consolidation.py --self-test
python3 scripts/check_test_consolidation.py
python3 scripts/check_test_duplication.py
python3 scripts/check_test_assertion_quality.py
scripts/verify.sh guards plain
scripts/verify.sh full
```

## 12. Documentation updates

- `architecture/testing.md`: the label rule and the manifest.
- `docs/test-consolidation.toml`: the record.
- The closure record: per-group survivor, case count, boundary representative.

## 13. Acceptance criteria

1. At least **400** functions collapsed, never below the old case coverage.
2. Every group names its survivor, its cases and its boundary representative.
3. A failing case prints its label (one test asserts the label appears in a forced failure, or the
   guard verifies the format string).
4. `check_test_consolidation.py --self-test` rejects a missing literal, a missing boundary test and
   a stale removal.
5. `scripts/verify.sh full` is green; the portfolio total falls by at least 400.
6. No adversarial class lost its boundary representative.

## 14. Stop conditions

- A group's members differ by more than a literal (structure, helper or expected outcome).
- A corpus's literal **is** the property and cannot be data (e.g. a compile-fail or macro case).
- A consolidation would serialise a subprocess per case.
- The manifest cannot be made to fail on a dropped literal.
- An adversarial corpus has no defensible boundary class.

## 15. Closure evidence required

- The manifest, with per-group survivor, cases and boundary.
- The guard's self-test and real output.
- `full` log and the portfolio total before/after.
- The Tier C exemption list with reasons.

## 16. Handoff notes

- This is the only milestone that materially reduces the **function** count. It trades per-case
  test names for a case label. Do not take that trade where a test name is the only attribution a
  red run gets.
- `src/command_intent/mod.rs` alone holds 107 same-shape tests; it is the best first target and the
  one with the clearest single assertion.
- The blanked-mask grouping is a **ceiling**, not a work list: `Default::default()` fixtures and
  `matches!` refusals appear in many groups without being removable.

## Source verification

**2026-12-08** — the group sizes, the 410/1,404/994 ceiling and the file concentration figures come
from `scripts/rust_test_scan.py` at `1a1023fe3a9b13dddeb0f7249cff788c15356f43`, using the blanked-mask
grouping described in the audit (mask literals, collapse whitespace, drop the function's own name).
No test was executed and `scripts/verify.sh` was not run for this plan.