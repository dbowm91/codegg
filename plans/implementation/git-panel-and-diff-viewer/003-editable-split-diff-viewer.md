# Git Panel and Diff Viewer Milestone GP003 — Editable Split-Pane Diff Viewer

Status: closed (implemented) — closure `plans/closure/git-panel-and-diff-viewer/003-status.md`; implementation commit `9b36623a3`

Repository baseline: `efdf10bdf` on `feat/auto-20261217-8ab62ae2` (2026-12-20)

Source roadmap:

- `plans/subsystems/git-panel-and-diff-viewer-roadmap.md#milestone-gp003--editable-split-pane-diff-viewer`

Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`

Applicable ADRs:

- `plans/adrs/ADR-0107-daemon-owned-human-git-panel-and-editable-split-diff.md`

Primary class: capability

## 1. Objective

Deliver a split-pane diff viewer that extends the text editor: working-tree diffs show the baseline read-only on the left and the live editable file on the right, saving through the standard document pipeline; aggregate and historical diffs are read-only browsers; all are opened from the Git panel and History view.

## 2. Why this milestone is ready

- GP001 provides diff sources and per-file old/new content; GP002 provides the Git panel entry points.
- `EditorWidget`/`EditorState` and `TuiDocumentSession` already implement editable document rendering, keymaps, undo, and save.

## 3. Current implementation evidence

- `crates/codegg-tui/src/commands/diff.rs` sends `review patch` and stores `DiffDialog`/`DiffBrowserDialog`.
- `components/diff.rs` `DiffViewer` renders read-only inline/side-by-side `similar::TextDiff` hunk diffs; `components/dialogs/diff.rs` wraps dialogs.
- Editor route rendering uses `EditorWidget` with `DocumentSnapshot` and presentation state.

## 4. Invariants that must not regress

- Diff right pane text comes from the document controller snapshot; no duplicate text state in TUI.
- Save goes through existing document save path and preserves dirty/conflict semantics.
- Diff reads bounded; truncation shown; history diffs never writable.
- Existing `/review-change patch` behavior remains.

## 5. Scope

### In scope

- Split diff view for working-tree file (editable right, baseline left; synchronized/paired rendering and changed-line markers).
- Read-only split/unified view for history commit file and aggregate commit diff.
- All-outstanding-diffs browser and commit detail browser wired from Git panel `d` and History view.
- Route/state integration with standard editor input, save, close/back behavior.

### Explicitly out of scope

- Three-way merge conflict resolution; inline hunk staging; word-level intra-line diff highlighting beyond basic markers.

## 6. Required production changes

- New split diff component/route or extended diff dialog state that embeds `EditorWidget` for editable working-tree paths and read-only left pane for baseline text.
- Git panel `d` dispatch: file diff (selected row), all-diffs (aggregate), History commit/file diffs.
- Daemon `GitDiff` requests for staged/commit sources; browser grouping per file; loading/error states.
- Editor input delegation: when split diff is active, editing keys go to editor handler; navigation/close keys defined explicitly.

## 7. Ordered work packages

### Work package A — Editable split view

Intent: render baseline/editable split for a working-tree file and save edits.

Acceptance evidence: unit/render tests showing dirty edit and save dispatch, baseline content, truncation/empty states.

### Work package B — Aggregate and commit diff browsers

Intent: browse all outstanding diffs and history commit diffs read-only.

Acceptance evidence: tests for file list, per-file patch view, commit header, root commit, binary/truncated.

### Work package C — Panel wiring and key flow

Intent: `d` from Changes opens selected/all diff; History Enter opens commit diff; Esc/back returns focus to panel.

Acceptance evidence: command/state tests for panel to diff to back, history to commit to file.

## 8. Failure, cancellation, restart, and contention semantics

- Unresolved checkout/path returns typed error in diff view; external change/conflict surfaces through existing document conflict state.
- Stale diff responses dropped by request id/generation.

## 9. Compatibility and migration

Preserves existing read-only diff dialogs for other commands; additive route/state.

## 10. Required tests

Render and state tests for editable split, read-only split, aggregate browser, commit browser, and key routing; daemon diff source tests covered in GP001.

## 11. Required verification commands

```bash
cargo test -p codegg-tui --lib diff
cargo test -p codegg-tui --lib git_panel
python3 scripts/check_tui_editor_text_authority.py
cargo fmt --all -- --check
```

## 12. Documentation updates

- `architecture/tui.md` and `.opencode/skills/tui/SKILL.md` diff viewer contract.

## 13. Acceptance criteria

- Editing in the diff right pane dirties and saves the file through the standard document pipeline.
- `d` in Changes opens selected file or all outstanding diffs; History opens commit diffs with per-file browsing.
- Read-only diffs never accept edits; truncation/binary/empty states render.

## 14. Stop conditions

Report if the editor route cannot be extended without moving text ownership into the diff component.

## 15. Closure evidence required

Focused tests for editable and read-only diff flows and render evidence.

## 16. Handoff notes

Preserve `DiffDialog`/`DiffBrowserDialog` contract for `/review-change patch` used elsewhere.
