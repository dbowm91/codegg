# Daemon Debugger Milestone 003 — Live Receipt, Visual Review, Documentation and Skill

Status: implemented

Repository baseline: `65cc901b9`

Source roadmap:

- `plans/subsystems/daemon-debugger-roadmap.md` §5, DBG003

Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/000-long-term-specification.md#4.4-frontends-render-projections`

Applicable ADRs:

- `plans/adrs/ADR-0108-daemon-owned-debug-sessions-and-dap-adapter-boundary.md`

Primary class: polish

## 1. Objective

Prove the Debug panel works live through tui-test, review the captured frames
visually against the reference layout and fix any rendering issues, then land the
user and architecture documentation plus the on-demand skill.

## 2. Why this milestone is ready

DBG001 supplies the daemon boundary and DBG002 the panel. The GP004 receipt
package at `/Users/davidbowman/projects/screenshots/workorder7/receipts/gp004-live/`
shows the required package shape: driver, text captures, PNG screens, driver log,
provenance, fixtures, and clean git-state snapshots.

## 3. Current implementation evidence

`docs/debug.md` does not exist; `architecture/debug.md` does not exist; the
skill index in `AGENTS.md` has no debug row. The reference image at
`/Users/davidbowman/projects/screenshots/workorder8/debugpanel.png` shows Zed's
layout: a Breakpoints pane and a session launcher (`New Session`,
`Edit debug.json`, `Debugger Docs`, `Debugger Extensions`) driven by project
debug tasks.

## 4. Invariants that must not regress

- Every claim in the new docs carries a dated `## Source verification` line and
  names a path plus a symbol, never a line number.
- Counts are re-measured with `python3 scripts/measure_overview_counts.py`
  and appear only in `architecture/overview.md`.
- The skill budget is re-banked with
  `python3 scripts/check_first_party_skills.py --bank`, never a raised ceiling.
- No test or guard is weakened.

## 5. Scope

### In scope

- A tui-test driver and receipt package at
  `/Users/davidbowman/projects/screenshots/workorder8/receipts/dbg-live/`
  driving the debug panel without a real adapter where possible: open `/panels`
  and select Debug, open `/debug`, inspect the launcher, show a stored
  breakpoint, F9 toggle in the editor, and a session state rendered from daemon
  responses (a stub or fake adapter is acceptable and must be named in
  provenance).
- Visual review of the captured frames and fixes to spacing, clipping, and
  placeholder text.
- `docs/debug.md` (user guide), `architecture/debug.md` (contract),
  `.opencode/skills/debug/SKILL.md`, the `AGENTS.md` skills row, and
  `architecture/overview.md` symbol pointers and re-measured counts.
- `plans/closure/daemon-debugger/001-status.md`,
  `002-status.md` and `003-status.md` closure records.

### Explicitly out of scope

- Deferred scope named in the roadmap §3.

## 6. Required production changes

### Documentation and static guards

- `docs/debug.md`: installing adapters, `.codegg/debug.json` schema and
  example, panel keys, `/debug` subcommands, limits, and deferred features.
- `architecture/debug.md`: protocol variants, capability mapping, adapter
  registry, session ownership, process ownership, breakpoint lifetime, and
  invariants I1–I6 naming the symbols that enforce them.
- `.opencode/skills/debug/SKILL.md`: when to load, the adapter and launch
  configuration contract, how to add a compiled adapter, the debug request/result
  map, and the failure modes; end with one dated `## Source verification`.
- Update `AGENTS.md` skills table and `plans/registry.md`.
- Run the sanctioned budget writers if a guard reports a banked value change.

## 7. Ordered work packages

### Work package A — Live receipt

- Write `driver/run-dbg-live.sh` using the tui-test CLI (see the GP004 driver
  for the invocation shape); capture text frames and PNG screens; record
  provenance (HEAD, tree status/diff hashes, binary and driver SHA-256, fixture
  note, and adapter availability).
- Steps: (1) launch TUI in a fixture workspace with `.codegg/debug.json`;
  (2) `/debug` opens the Debug panel; (3) panel shows Breakpoints section and
  the launcher; (4) `/debug configs` lists the fixture configuration;
  (5) F9 toggles a breakpoint in a source file and the gutter mark appears;
  (6) `/debug adapters` reports availability; (7) a launch path reaches a
  typed daemon response (refusal or fake adapter session) and the panel renders
  it truthfully; (8) `/panels` selects Debug.
- Acceptance evidence: driver exits 0; all captures and PNGs exist; the driver
  log names no hidden failure.

### Work package B — Visual review

- Read every captured PNG; check the panel at the default width and one narrow
  width (e.g. 80 columns) for clipped labels, overflow, empty-state text, and
  panel chrome. Fix any issue in `DebugDialog` or its helpers and re-capture.
- Acceptance evidence: a short `review.md` in the receipt naming the frames
  read and the fixes made (or that none were needed, with what was checked).

### Work package C — Documentation, skill, and closure

- Write the docs and skill above; re-measure counts
  (`python3 scripts/measure_overview_counts.py`); run
  `python3 scripts/check_first_party_skills.py` and `--bank` if the budget
  changed.
- Append progress to `/Users/davidbowman/projects/screenshots/workorder8/work_order_8.md`.
- Write the DBG001–DBG003 closure records and update the living list and
  registry.

## 8. Failure, cancellation, restart, and contention semantics

- A missing real adapter is an expected environment condition: the receipt must
  record it and use the fake adapter or the typed refusal path, never claim a
  real debugging session it did not observe.

## 9. Compatibility and migration

None.

## 10. Required tests

### Focused unit tests

The DBG001 and DBG002 suites stay green.

### Integration tests

- The tui-test driver in the receipt package.

### Static guards

- `python3 scripts/check_first_party_skills.py`
- `python3 scripts/check_doc_budget.py`
- `scripts/verify.sh quick`

## 11. Required verification commands

```bash
python3 scripts/measure_overview_counts.py
python3 scripts/check_first_party_skills.py
scripts/verify.sh quick
```

## 12. Acceptance

- The receipt package is complete and the driver exited 0.
- The visual review is recorded and every named issue is fixed.
- The docs and skill pass their guards, and `scripts/verify.sh quick` is green.

## Source verification

**2026-12-21** — inspected `plans/closure/git-panel-and-diff-viewer/004-status.md`,
`/Users/davidbowman/projects/screenshots/workorder7/receipts/gp004-live/`,
`AGENTS.md`, and `architecture/overview.md` at baseline `65cc901b9`.
