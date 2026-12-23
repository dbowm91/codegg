# TUI Surface Correctness and Usability M007 — Closure Status

Status: **conditionally closed — implementation and §13 acceptance criteria verified and documented; the 150x45 receipt remains outstanding (`receipts/integration-pass.md` §5)**
Date: 2026-12-03
Implementation plan: `plans/implementation/tui-surface-correctness-and-usability/007-editor-history-and-modal-line-fidelity.md`
Roadmap: `plans/subsystems/tui-surface-correctness-and-usability-roadmap.md` §7

## Result

The editor history now records pre- and post-edit cursor/selection snapshots. Undo restores the pre-edit state; redo restores the post-edit cursor and the post-edit (normally empty) selection state. The colon line and editor palette accept shifted printable characters as well as unmodified ones. The previous full-library failure was a stale multi-selection assertion expecting redo to resurrect selections; the test now asserts the behavior required by M007 §13.2.

No history topology, eviction policy, storage, wire, or public API change was made. The implementation is locally verified, but this is not a full close: the required live TUI receipt was not captured, and the documentation/planning files named in §12 are outside this assignment ownership.

## Requirement-to-evidence matrix (§13)

| Acceptance criterion | Evidence | Disposition |
|---|---|---|
| Redo leaves the caret at the end of the text the edit produced | `EditorUndoEntry::{cursor_before, cursor_after}` stores both positions; `traverse_history` selects the snapshot from the last edge landing node. `redo_restores_edit_end_without_resurrecting_selection` verifies byte 2 after redo instead of the pre-edit byte 1. The test failed before the fix with actual byte 1. | **Pass** |
| Redo does not resurrect a selection the edit cleared | The same regression verifies no selection after redo. `a_multi_selection_edit_is_undone_and_redone_as_one_step` now verifies redo has zero selections after undo restored both; the full library suite passes. | **Pass** |
| Undo restores the position and selections the reader had | `redo_restores_edit_end_without_resurrecting_selection` checks the pre-edit cursor/selection after undo; the multi-selection test checks both pre-edit selections after undo. | **Pass** |
| Uppercase input appears in the colon line and palette | `shifted_character_enters_colon_line` and `shifted_character_enters_palette_query` pass after modifier gates accept SHIFT. Before the fix, the colon line remained `"open "` instead of `"open A"`, and the palette query remained empty instead of `"A"`. | **Pass** |
| Editor key, prefix, leaf, completion, apply-path and doc-drift guards are unchanged and green | All six named guards pass; key-authority self-test also passes all 13 cases. | **Pass** |

## Changes and symbols

- `crates/codegg-tui/src/editor.rs` — `EditorUndoEntry` carries before/after cursor and selection snapshots; `push_undo` records them.
- `crates/codegg-tui/src/commands/editor.rs` — `traverse_history` restores the side corresponding to the last landed edge; `handle_command_line_key` and `handle_palette_key` accept shifted printable input. Added shifted-input and redo regressions; corrected `a_multi_selection_edit_is_undone_and_redone_as_one_step` to assert that redo leaves the selection set cleared by the accepted edit empty.

## Test-first and failure evidence

- Before the modal-line fix, `cargo test -p codegg-tui --lib --locked shifted_character -- --nocapture` exited 101: `(Char('A'), SHIFT)` left the colon line at `"open "` and the palette query at `""`.
- Before the history fix, `cargo test -p codegg-tui --lib --locked redo_restores_edit_end_without_resurrecting_selection -- --nocapture` exited 101: redo restored cursor byte 1 rather than byte 2.
- After the implementation, the old multi-selection expectation was the only full-library failure: it asserted two selections after redo, contrary to §13.2. The assertion was changed to expect zero; it was not weakened or removed.

## Invariant review (§4)

- Undo retains its pre-edit cursor and selection restoration; only redo target changes.
- The document still applies before the history cursor or presentation cursor is restored; a refused first edge still leaves them unmoved.
- No history node, creation-order rule, parent/child link, or eviction behavior was added or removed.
- An accepted edit still clears selections; redo restores the recorded post-edit empty set.
- The palette command-name-only completion and both modal handlers catch-all consumption are unchanged.
- No storage, protocol, or public API change was made.

## Verification

| Command/check | Result |
|---|---|
| `cargo test -p codegg-tui --lib --locked` | pass: 3,511 passed, 0 failed, 1 ignored |
| `cargo test -p codegg-tui --test tui_render --locked` | pass: 1,257 passed |
| `cargo clippy -p codegg-tui --all-targets --locked -- -D warnings` | pass |
| `cargo fmt --all --check` and targeted `rustfmt --edition 2021 --check ...` | pass |
| `python3 scripts/check_tui_editor_key_authority.py --self-test` | pass: 13 self-test cases |
| `python3 scripts/check_tui_editor_key_authority.py` | pass: 2 guard-block chords, 94 Normal-mode chords, 8 Insert-mode chords; no shadowed arm |
| `python3 scripts/check_tui_editor_prefix_state.py` | pass |
| `python3 scripts/check_tui_editor_leaf_authority.py` | pass: 6 tables, 52 glyphs; no duplicate or unreachable leaf |
| `python3 scripts/check_tui_editor_completion_authority.py` | pass: 2 triggers, each claimed once |
| `python3 scripts/check_tui_editor_apply_path.py` | pass: one builder/construction path |
| `python3 scripts/check_tui_editor_doc_drift.py` | pass: 52 gestures and 102 chords documented |
| `python3 scripts/audit_legibility.py --check` | **fail, unrelated to this scope:** `unwired_guards` measured 1 against ceiling 0; the named guard is `check_tui_dialog_input_reachability.py`. No out-of-scope guard/ratchet change was made. |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` and `scripts/verify.sh quick` | not run; package-level clippy and all M007-specific guards/tests were run. |

## Live receipt — pending integration

Not captured. Required at **150x45**:

1. Open a small file in the editor, type a character, undo with `u`, redo with `U`, and show the caret at the end of the produced text.
2. Open the colon line, type an uppercase letter in a path using shifted printable input, and show that the letter appears in the line.

The palette shifted-letter path is covered by its unit regression; the plan-required live modal-line gesture is the colon line.

## Documentation and planning dispositions

No shared documentation or planning files were changed under this assignment. Required integration deltas for the owning pass:

- `docs/tui.md`: document redo post-edit caret placement and shifted printable input in the colon line/palette; reconcile the editor selection wording that currently says undo and redo both drop selections.
- `architecture/tui.md` and `.opencode/skills/tui/SKILL.md`: describe paired pre/post history snapshots (undo restores pre-edit state; redo restores post-edit state without reviving a cleared set) and the shifted modal-input convention.
- `plans/subsystems/tui-surface-correctness-and-usability-roadmap.md` and `plans/registry.md`: M007 still reads `ready` in the roadmap and registry; update status only after integration evidence/record disposition. These shared files were explicitly outside this assignment ownership.

## Remaining risks

- The 150x45 live receipt is still required and pending integration.
- The repo-wide legibility audit remains red for the unrelated unwired guard noted above.
- Shared user/architecture/agent docs and roadmap/registry state still need the deltas listed above; no assumptions were made about their final status.

## Source verification

Verified 2026-12-03 against the M007 implementation plan, the editor history and command-handler source, the shifted-input and redo unit tests, the M007 roadmap/registry entries, and the validation commands listed above. No live TUI receipt was recorded.