# TUI Keymap and VIM Parity Milestone 003 — Tandem Helix and VIM Parity Audit

Status: closed (implemented) — closure `plans/closure/tui-keymap-and-vim-parity/003-status.md`; implementation commits `2ed8669e4`, `4afa5d68f`, `2b034dcd3`; live receipt `/Users/davidbowman/projects/screenshots/workorder6/receipts/k003-parity/`

Repository baseline: `11758c2d9` on `feat/auto-20261217-8ab62ae2`

Source roadmap:

- `plans/subsystems/tui-keymap-and-vim-parity-roadmap.md#milestone-3--tandem-helix-and-vim-parity-audit`

Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`

Applicable ADRs:

- `plans/adrs/ADR-0106-unified-focus-scoped-keymap-and-vim-profile.md`

Primary class: capability correctness

## 1. Objective

Review both motion layers in tandem against stock helix and vim, using local binaries and
tui-test to compare behavior; add missing motions/keybinds and fix discovered defects until
the audit records none remaining.

## 2. Why this milestone is ready

- K001 and K002 close the resolver and VIM layer.
- `vim` and `helix` are available locally; `tui-test` is available for driving codegg and stock
  binaries.

## 3. Current implementation evidence

- Helix implementation is a mature guarded dispatch (`commands/editor.rs`, `editor.rs`).
- VIM layer from K002 covers the planned grammar.
- Prior closed editor roadmaps record deliberate divergences (e.g. goto selection) that the
  audit must respect or explicitly list.

## 4. Invariants that must not regress

- Fixes preserve text authority, guard invariants and Insert-mode text integrity.
- No behavior regression in Helix default profile while improving VIM or vice versa unless
  correcting a clearly documented defect.

## 5. Scope

### In scope

- Motion/command checklist matrix for Helix and VIM: movement, counts, find/till, search,
  selection/visual, operators, text objects, paste/registers, undo/redo, goto, insert entry,
  line operations, multi-selection equivalents where supported.
- Run local `vim`/`helix` and codegg under tui-test for disputed/uncertain cases.
- Fix missing motions and defects found; add tui-test/unit regression coverage.

### Explicitly out of scope

- Unsupported architecture-heavy features (Vimscript, plugins, crates-based Helix plugins).
- Replacing closed roadmap divergences without evidence.

## 6. Required production changes

### Frontend or operator surface

- Fixes in `editor_vim.rs`, `commands/editor.rs`, `editor.rs` and config resolver as audit
  findings require; test additions in `commands/editor_tests.rs` / `editor_vim` tests.

### Documentation and static guards

- Audit record document under workorder6 provenance summarizing checklist, stock comparisons
  and fixes; docs/skills updated; guards green.

## 7. Ordered work packages

### Work package A — Helix audit matrix

Intent: enumerate stock Helix Normal/Insert motions and compare with codegg implementation and
live tui-test/helix where uncertain.

Acceptance evidence: audited checklist with pass/fix/deliberate-divergence entries.

### Work package B — VIM audit matrix

Intent: same for stock VIM Normal/Visual/Insert/operators/text objects.

Acceptance evidence: audited checklist with evidence.

### Work package C — Fixes and regression tests

Intent: correct defects and add missing motions discovered; re-verify with tui-test.

Acceptance evidence: commits with focused tests + tui-test transcript captures.

## 8. Failure, cancellation, restart, and contention semantics

Audit is read-only comparison; fixes follow normal editor invariants and undo behavior.

## 9. Compatibility and migration

Any deliberate divergence from stock Helix/VIM is recorded with rationale and not silently
hidden.

## 10. Required tests

Unit/regression tests for every fix; tui-test comparison captures for disputed parity cases.

## 11. Required verification commands

```bash
cargo test -p codegg-config --lib editor
cargo test -p codegg-tui --lib editor_keymap
cargo test -p codegg-tui --lib keymap
cargo test -p codegg-tui --lib input
cargo test -p codegg-tui --lib editor_vim
python3 scripts/check_planning_corpus_authority.py
# relevant static guards, then:
scripts/verify.sh quick
```

## 12. Documentation updates

- `docs/tui.md`, `architecture/tui.md`, `.opencode/skills/tui/SKILL.md` (dated source verification).
- `plans/registry.md`, subsystem roadmap status and closure records.

## 13. Acceptance criteria

- audit matrices for Helix and VIM with local stock comparisons;
- all discovered missing motions/defects fixed and verified with tui-test;
- remaining divergence explicitly documented; quick passes.

## 14. Stop conditions

- an unresolved architecture decision materially changes ownership;
- a guard contract change would weaken an invariant rather than deliberately extend it;
- repository evidence contradicts a canonical invariant;
- required live TUI verification cannot be run.

## 15. Closure evidence required

- focused test outputs and tui-test receipt (text + screenshots) under the workorder6 directory;
- guard outputs and `scripts/verify.sh quick` result;
- closure record with unresolved risks;
- workorder6 append and living-list status update.

## 16. Handoff notes

- Never run `scripts/verify.sh full`; never push.
- Use isolated runtime dirs for tui-test (`HOME`, `CODEGG_DATA_HOME`, `CODEGG_DAEMON_HOME`).
- The worktree initially has no `target/` cache; focused crate builds are slow at first.

## Source verification

**2026-12-20** — baseline repository state `11758c2d9` and files cited in §3.
