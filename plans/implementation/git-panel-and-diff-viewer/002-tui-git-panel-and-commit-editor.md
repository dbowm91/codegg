# Git Panel and Diff Viewer Milestone GP002 — TUI Git Panel and Commit-Message Editor

Status: closed (implemented) — closure `plans/closure/git-panel-and-diff-viewer/002-status.md`; implementation commit `a207cf499`

Repository baseline: `efdf10bdf` on `feat/auto-20261217-8ab62ae2` (2026-12-20)

Source roadmap:

- `plans/subsystems/git-panel-and-diff-viewer-roadmap.md#milestone-gp002--tui-git-panel-and-commit-message-editor`

Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/001-terminology-and-domain-model.md#6-session-and-interaction-terms`

Applicable ADRs:

- `plans/adrs/ADR-0107-daemon-owned-human-git-panel-and-editable-split-diff.md`

Primary class: capability

## 1. Objective

Deliver the hosted TUI Git panel and commit-message editor: Changes and History views, collapsible tracked/untracked groups, navigation, checkboxes, LLM commit-message generation with debounce, Tab commit preview, `e`/`n` commit-message tab behavior, commit confirmation, NOR/INS commit box, model picker target, history tree toggle, and push options box.

## 2. Why this milestone is ready

- GP001 provides the daemon read/mutation/generation/document contracts.
- Files dialog and file-tree state establish the collapsible list/filter/navigation patterns; `DiffDialog`/`DiffBrowserDialog` establish diff presentation; `ModelTarget` and `/models` establish picker extension.

## 3. Current implementation evidence

- `crates/codegg-tui/src/panels/mod.rs` `SidePanelId::{Files,Repos,Diff,Review}`; `dialog_map.rs` one table; `commands/panels.rs` handles open/materialize/open_panel_box.
- `crates/codegg-tui/src/components/dialogs/files.rs` and `app/state/file_tree.rs` provide collapsible navigation mechanics.
- `crates/codegg-tui/src/components/dialogs/model.rs` `ModelTarget::{Session,Advisor}`; `app/input.rs` handles `SelectModel`; `app/modal.rs` opens the model dialog.
- `commands/workspace_changes.rs` provides generation-fenced daemon request pattern.
- `commands/editor.rs`, `app/state/editor.rs`, `app/state/center_tabs.rs`, `crates/codegg-client/src/document.rs` own editor tabs and undo/redo; `commands/diff.rs` and `components/diff.rs` own read-only diff display.

## 4. Invariants that must not regress

- TUI never spawns git or reads local files; panel state contains only view/projection data.
- Editor text lives in `DocumentSnapshot`/controller; `check_tui_editor_text_authority.py` stays green.
- Existing panel/dialog/modal key ownership, `/models` session selection, and focus routing.
- One commit-message tab maximum; `:w` is a no-op; undo/redo works across LLM/blank reloads.
- Generation-fenced stale responses never overwrite newer panel/message state.

## 5. Scope

### In scope

- New `SidePanelId::Git`, `DialogType::Git`, `Dialog::Git`, `TuiMsg`/`TuiCommand` variants, dialog_map row, open/materialize/dock wiring.
- `GitPanel` component/state: Changes/History views, tracked/untracked collapsible groups, row/checkbox state, `j/k`/arrows, `Enter`, `d`, `c`, `h`, `t`, `Tab`, `n`, `e`, `p`, `m`, commit confirm box, push box, NOR/INS commit box.
- Commit-message generation debounce (couple seconds), request generation fencing, model/reasoning footer indicator.
- Commit-message editor tab via `DocumentScope::CommitMessage`, standard editor keys/undo/redo, no-op `:w`, reuse same tab for `e`/`n`, retained last message.
- `ModelTarget::CommitMessage` in `/models`.

### Explicitly out of scope

- Editable split diff route (GP003); `/git` and `/panels` final wiring (GP004; the panel is registered minimally to function in GP002 and finalized in GP004).
- Push PR automation beyond the options box selection.

## 6. Required production changes

### Frontend or operator surface

- `components/dialogs/git.rs` (hosted component, rendering per view/overlay, key handling), `app/state/git_panel.rs` (bounded view state; no text authority), `commands/git_panel.rs` (daemon request dispatch and completion handling).
- Extend `app/types.rs`, `app/state/mod.rs`, `commands/panels.rs`, `dialog_map.rs`, `app/modal.rs`, `app/render.rs` (refresh surfaces), `runtime/command_dispatch.rs`.
- Extend `Dialog`/`DialogType`/`SidePanelId` exhaustive matches; update `architecture/command.md` variant counts if `Dialog`/builtin counts change.
- Commit-message editor integration in `commands/editor.rs`/`app/state/center_tabs.rs`/`app/state/editor.rs`: open/reuse commit scope tab, load new message as undoable transaction, save shortcut no-op.
- Extend `ModelTarget` and `SelectModel` handling for commit message target; store selection in Git panel state and pass to generation; footer shows actual model/reasoning.

### Runtime and concurrency

- Debounced generation task with monotonic generation id; stale completions dropped.
- Panel refresh on open/dock/commit/push/toggle events; show loading/empty/failed states using placeholder conventions.

### Security and authorization

- No new local authority; all mutations dispatched to daemon and errors rendered typed.

### Documentation and static guards

- Update TUI architecture/skill for Git panel keys and state; keep text-authority and panel/dock tests green.

## 7. Ordered work packages

### Work package A — Panel identity and shell

Intent: mount a hosted Git panel/dialog with Changes/History tabs and daemon refresh.

Acceptance evidence: panel opens from command/box, refresh state test, no text-authority violation.

### Work package B — Changes list and checkboxes

Intent: tracked/untracked collapsible groups, selection, Enter toggles stage/unstage through daemon, section header toggles all.

Acceptance evidence: unit tests for navigation, collapse, checkbox toggles, section toggle, generation-fenced refresh.

### Work package C — Commit message generation and boxes

Intent: debounce generation from staged changes, Tab preview (Enter/q/e), `n` blank, commit confirm box, NOR/INS box, model target, footer indicator.

Acceptance evidence: tests for debounce/generation fencing, preview keys, commit request dispatch, NOR/INS, model target.

### Work package D — Commit-message editor tab

Intent: standard editor tab over commit scope, reuse/no-dup, undo across LLM/blank loads, no-op save, retained last message.

Acceptance evidence: editor/TUI tests for open/edit/undo/save-no-op/reopen and commit-uses-buffer.

### Work package E — History view, tree toggle, push box

Intent: history list, graph toggle, push options box with normal/set-upstream/force-with-lease/PR option, dispatch and result display.

Acceptance evidence: tests for history rows, `t` toggle, `p` box selection, push request dispatch.

## 8. Failure, cancellation, restart, and contention semantics

- Stale generation/refresh completions ignored by id; errors shown in panel status/footer.
- Commit with empty message or no checked files refused by daemon and shown typed; panel remains usable.
- Commit editor tab remains usable after daemon disconnect using existing editor states.

## 9. Compatibility and migration

New enum variants are exhaustive-match updates only; no persisted state changes.

## 10. Required tests

Focused TUI unit tests for each work package, dialog_map tests, panels tests, model target tests, editor tab/undo tests, command dispatch tests.

## 11. Required verification commands

```bash
cargo test -p codegg-tui --lib git_panel
cargo test -p codegg-tui --lib dialog_map
cargo test -p codegg-tui --lib panels
cargo test -p codegg-tui --lib editor
python3 scripts/check_tui_editor_text_authority.py
python3 scripts/check_command_argument_contract.py
cargo fmt --all -- --check
```

## 12. Documentation updates

- `architecture/tui.md`, `.opencode/skills/tui/SKILL.md`

## 13. Acceptance criteria

- Panel lists changes with collapsible groups, keyboard navigation, checkboxes and section toggles.
- Checking files triggers debounced LLM commit message; Tab previews; `e` edits in one reusable commit tab; `n` blanks; undo/redo works; `:w` no-ops; `c` confirms; commit works.
- `h` history, `t` tree, `p` push box, `m` model picker target with model/reasoning shown.

## 14. Stop conditions

Report if editor tab reuse/undo requires changing document protocol beyond GP001 or if the text-authority guard cannot accept the chosen integration without weakening.

## 15. Closure evidence required

Focused test results and editor text-authority guard output.

## 16. Handoff notes

Avoid pre-existing baseline failures; keep tests under 3 minutes focused.
