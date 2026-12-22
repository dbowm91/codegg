# LSP IDE Surface Corrective Milestone 003 — Live Editor Receipt, Visual Review and Documentation

Status: implemented

Repository baseline: `65cc901b9`

Source roadmap:

- `plans/subsystems/lsp-ide-surface-corrective-addendum.md` §3, LSPC003

Applicable ADRs:

- `plans/adrs/ADR-0056-daemon-lsp-command-and-runtime-control-surface.md`
- `plans/adrs/ADR-0012-native-lsp-read-surface-delivery-and-authorization.md`
- `plans/adrs/ADR-0090-helix-compatible-language-configuration-contract.md`
- `plans/adrs/ADR-0021-native-editor-completion-read-and-local-edit.md` (deferred completion edits)
- `plans/adrs/ADR-0008-lsp-preview-apply-authorization-and-runtime-ownership.md` (code-action apply)

Primary class: polish

## 1. Objective

Prove the editor's LSP surfaces work live through tui-test with a real language
server, review the captured frames, fix any rendering or state issue, finalize
the user/architecture docs and skill, and close LSPC001–LSPC003.

## 2. Why this milestone is ready

LSPC001 supplies type-definition navigation (`gy`), workspace diagnostics
(`space D`) and the code-action review/apply route. LSPC002 supplies the
config-declared `languages.toml` catalog and doctor report. The GP004 receipt
package at `/Users/davidbowman/projects/screenshots/workorder7/receipts/gp004-live/`
is the required package shape. rust-analyzer is available on this host.

## 3. Current implementation evidence

`docs/LSP.md`, `architecture/lsp.md` and `.opencode/skills/lsp-ide/SKILL.md`
describe the catalog, `gy`, `space D` and the deferred decisions after
LSPC001/LSPC002. No live receipt directory exists under
`/Users/davidbowman/projects/screenshots/workorder8/receipts/lsp-live/`.
Deferred by recorded decision: completion `additionalTextEdits` application
(ADR-0021 Decision 4), TUI signature help (D4 model-only), and the reference
highlight overlay (no overlay model).

## 4. Invariants that must not regress

- Every LSP read stays warm-only; the driver never starts a server the
  configured service cannot start.
- Every new gesture's keymap leaf and hint stays green; no guard or test is
  weakened.
- The receipt records its exact HEAD, binary SHA-256, driver SHA-256, fixture
  and source state, and names whether a real server or deterministic fixture
  answered.
- No deferred feature is claimed as delivered.

## 5. Scope

### In scope

- A tui-test driver and receipt package at
  `/Users/davidbowman/projects/screenshots/workorder8/receipts/lsp-live/`.
- A fixture workspace with a Rust file and a configured `languages.toml` and
  rust-analyzer; drive hover (`space k`), definition (`gd`), type definition
  (`gy`), active-file diagnostics (`space d`), workspace diagnostics
  (`space D`), code-action preview (`space a`), the LSP panel and `/panels`
  LSP entry; capture text and PNG frames.
- Visual review of every captured frame at default and one narrow width; fix
  spacing, clipping, placeholder or state issues in the TUI and re-capture.
- Final reconciliation of `docs/LSP.md`, `architecture/lsp.md`,
  `.opencode/skills/lsp-ide/SKILL.md`, `docs/configuration.md` and
  `docs/languages.toml.example`, each with a dated `## Source verification`.
- Closure records `plans/closure/lsp-ide-surface-corrective/001-status.md`,
  `002-status.md` and `003-status.md`; parent updates `plans/registry.md` and
  `architecture/overview.md` counts.

### Explicitly out of scope

- Completion `additionalTextEdits`, TUI signature help, reference highlight
  overlay (each deferred by its recorded decision).
- New LSP server implementation, adapter download, hot reload, tree-sitter,
  formatter execution, workspace-trust UI.

## 6. Required production changes

### Documentation and static guards

- `docs/LSP.md`: the catalog, gestures, deferred decisions and limits.
- `architecture/lsp.md`: read operations, warm-only invariant, capability
  mapping, construction seam, and the deferred D4/ADR-0021 boundaries.
- `.opencode/skills/lsp-ide/SKILL.md`: when to load, how to configure a
  language and server, how to verify, and the failure modes; end with one dated
  `## Source verification`.

## 7. Ordered work packages

### Work package A — Live receipt

Write `driver/run-lsp-live.sh` using the tui-test CLI (see the GP004 driver
shape); capture text frames, PNG screens, driver log, provenance and clean
git-state snapshots. Steps: launch the TUI in the fixture workspace; open the
Rust file; hover; go to definition; go to type definition; show active-file and
workspace diagnostics; show code-action preview; open the LSP panel via
`/panels`. Acceptance: driver exits 0, every capture exists and the log names
no hidden failure.

### Work package B — Visual review

Read every captured PNG and check default plus narrow width for clipped labels,
overflow, empty-state text and panel chrome. Fix any issue and re-capture.
Acceptance: `review.md` names the frames read and fixes made (or that none
were needed).

### Work package C — Documentation, skill and closure

Reconcile the docs and skill against source with dated source verification; run
the guards; write LSPC001–LSPC003 closure records where the receipt satisfies
their conditions, leaving any unmet condition explicit. Append progress to
`/Users/davidbowman/projects/screenshots/workorder8/work_order_8.md`.

## 8. Failure, cancellation, restart and contention semantics

A missing real server is an expected environment condition: record it and use a
deterministic language-server fixture, naming it in provenance. Never claim a
real session that was not observed. A stale or not-ready LSP read is a typed
status, never a fabricated result.

## 9. Compatibility and migration

None.

## 10. Required tests

- The DBG/LSPC focused suites stay green.
- The tui-test driver in the receipt package.
- `python3 scripts/check_first_party_skills.py`
- `python3 scripts/check_doc_budget.py`
- `scripts/verify.sh quick` (parent may run it; worker reports rather than
  claiming it).

## 11. Required verification commands

```bash
python3 scripts/measure_overview_counts.py
python3 scripts/check_first_party_skills.py
scripts/verify.sh quick
```

## 12. Acceptance

- The receipt package is complete and the driver exits 0.
- The visual review is recorded and every named issue is fixed.
- The docs and skill pass their guards and carry dated source verification.
- `scripts/verify.sh quick` is green.

## Source verification

**2026-12-21** — inspected `plans/subsystems/lsp-ide-surface-corrective-addendum.md`,
`plans/closure/lsp-ide-surface-corrective/001-status.md`,
`plans/closure/git-panel-and-diff-viewer/004-status.md`,
`docs/LSP.md`, `architecture/lsp.md`, and
`/Users/davidbowman/projects/screenshots/workorder7/receipts/gp004-live/driver/run-gp004-live.sh`
at baseline `65cc901b9`.
