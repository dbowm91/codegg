# TUI Contextual Space Menu and Workspace Files Milestone 002 — Closure Status

Status: **closed** (2026-12-18)

Implementation plan:
`plans/implementation/tui-contextual-space-and-workspace-files/002-workspace-files-create-rename-undo.md`

Source roadmap:
`plans/subsystems/tui-contextual-space-and-workspace-files-roadmap.md` (M002)

Repository baseline: `a44582b7e` (branch `feat/auto-20261217-8ab62ae2`)
Implementation commit: `3962e0a7e140723fdb6b535f7ceca0d503281ca2`
Live receipt: `/Users/davidbowman/projects/screenshots/workorder4/receipts/m002-files-edit-undo/`

## 1. What landed

- **Protocol and authority** — `crates/codegg-protocol/src/workspace_files.rs`
  adds `WorkspaceFileMutation`/`WorkspaceFileUndo`/`WorkspaceFileRedo`
  requests and the bounded `WorkspaceFileMutationResultDto` result
  (`Completed`, `Refused`, `NotFound`, `AlreadyExists`, `Unsupported`;
  relative-path-only path fields, never absolute daemon paths) with path
  constants `MAX_WORKSPACE_FILE_RELATIVE_PATH_BYTES=4096`,
  `MAX_WORKSPACE_FILE_COMPONENT_BYTES=255`,
  `MAX_WORKSPACE_FILE_PATH_COMPONENTS=16` and
  `MAX_WORKSPACE_FILE_UNDO_DEPTH=32`. `CoreRequest`/`CoreResponse` carry the
  three requests and the result arm. Authorization descriptors in
  `crates/codegg-core/src/authorization/policy.rs` use `DirectProject` +
  `FileModify`; audit instrumentation covers the family.
- **Daemon-owned execution** — `src/core/daemon_workspace_files.rs` mirrors
  the `daemon_documents.rs` workspace resolution/lock/reservation sequence:
  resolve the canonical workspace from the durable binding, validate
  workspace-relative containment and shape, acquire the repository lock,
  recheck the checkout reservation and cross the sixteenth mediated writer
  sink `CheckoutWriterSink::WorkspaceFileMutation`. It implements file create,
  directory create and same-parent rename with collision/symlink/root/
  `.git` refusal, never overwrites an existing path, echoes no absolute path,
  and updates the bounded per-`(project_id, workspace_id)` in-memory rename
  journal (depth 32; any mutation clears redo; conflict refusals preserve the
  stacks; workspace archive and daemon restart clear the journal).
  `WorkspaceFileUndo`/`WorkspaceFileRedo` validate current path state and
  refuse conflicts rather than clobbering. M003 operations return
  `Unsupported`.
- **Shared TUI interaction** — `FileTreeState::inline_edit` +
  `InlineEditKind::{NewFile, NewDirectory, Rename}` is one shared inline name
  field for both the `/files` box and the tree pane; `FileTreeStructure`
  carries the field plus daemon-reported `undo_available`/`redo_available`.
  `d`/`n`/`r` open the field by the file/folder icon, `Enter` applies a
  non-blank name, `Esc` and blank `Enter` cancel and remove the field without
  a request (a blank rename never deletes), space and every other key are
  text while naming, and local validation only reports obvious name-shape
  errors while leaving the field open. Submissions send daemon requests
  behind `FileMutationFence` (serial, request id `workspace-file-{serial}`,
  workspace root); stale completions are dropped, completions refresh the
  listing and select the returned relative path, and refusals toast the
  daemon message. With no command channel/core client/project binding the
  surfaces warn instead of falling back to local filesystem calls.
  `u`/`Shift+U` send undo/redo and mirror the daemon's availability flags.
  `r` is rename; `Ctrl+r` is the refresh key and is updated in docs/help and
  keymap tests alongside the existing navigation/filter/paging/close keys.
- **Guards and docs** — new `scripts/check_tui_files_no_local_fs.py` scans the
  five files-panel modules through `rust_test_scan` production masking and
  forbids local filesystem mutation APIs and `OpenOptions` (self-test
  rejects injected mutations, missing modules and 14 forbidden API shapes,
  and accepts comments/literals/`cfg(test)`/read-only metadata probes). It is
  wired into `scripts/verify.sh` and `.github/workflows/ci.yml`.
  `scripts/check_tui_files_keymap_drift.py` now covers `n`/`d`/`u`/`Shift+U`/
  `Ctrl+r`, accepts multi-word hint verbs, and self-tests a phrase-drift
  fixture. `architecture/tui.md`, `docs/tui.md`,
  `.opencode/skills/tui/SKILL.md`, `architecture/overview.md`,
  `architecture/writer_permit.md` and `docs/writer-disposition.toml` describe
  the landed contract. The comment budget, skill budget and test portfolio
  ceiling were re-banked through their sanctioned commands; the toast and
  refusal manifests were written through `--write --decisions`;
  `docs/project-vocabulary.toml` gained two technical-literal entries
  (`workspace-file-{serial}`, `workspace_file_mutation`).
- **Tests** — protocol serde/round-trip and rejection tests; daemon path/
  containment/collision/rename/undo-journal/restart and audit tests in
  `src/core/daemon_workspace_files.rs` and
  `tests/core_daemon/workspace_files_m002.inc`; TUI state/command tests in
  `commands/file_tree.rs`, dialog/render tests in `components/dialogs/files.rs`
  and `components/file_tree.rs`, and render-family coverage in
  `tests/tui_render/{file_tree_trajectory,file_picker_surface_corrective}.inc`
  plus the render-invariant fixtures/vocabulary. Existing affected tests
  (`editor_tests::the_tree_claims_paging_only_with_control`,
  `file_picker_surface_corrective::the_docked_panel_repaints_after_ctrl_r_refreshes_the_authority`)
  were updated for the intentional `r` → rename / `Ctrl+r` → refresh change.

## 2. Acceptance criteria to evidence

| Criterion | Evidence |
|---|---|
| `d`, `n` and `r` edit inline by the file icon; `Enter` applies non-blank names; `Esc` and blank `Enter` cancel and remove the field; blank rename never deletes | `components/dialogs/files.rs` tests `inline_edit_owns_keys_and_preserves_insert_disposition`, `inline_row_renders_by_the_icon_and_removes_on_cancel`, `inline_rename_replaces_the_row_in_place_and_cancel_restores_it`; shared state/placement tests in `commands/file_tree.rs` and `components/file_tree.rs`; live receipt steps 2–7, 8, 10, 12–14 with disk-tree checks after every step. |
| New file, new directory and rename execute through daemon requests with containment, fencing, authorization and audit; TUI has no local filesystem mutation | Protocol tests (`codegg-protocol`), daemon tests (`daemon_workspace_files` and `tests/core_daemon/workspace_files_m002.inc`), core authorization/audit tests, `CheckoutWriterSink::WorkspaceFileMutation`, `scripts/check_tui_files_no_local_fs.py` (live tree + self-test). |
| `u` undoes and `Shift+U` redoes rename operations through the daemon's bounded journal with conflict refusals | Daemon journal tests for rename undo/redo, conflict refusal, bound eviction, redo clearing, archive/restart clearing; TUI request/fence/availability tests; live receipt steps 14–16 with disk content checks. |
| Both files-panel surfaces expose the same behavior; listing refreshes to show the result | Shared `FileTreeState::inline_edit`/`FileTreeStructure` projection into `FileTreeView` and `FilesDialog`; both-surface command and render tests (`commands/file_tree.rs`, `components/dialogs/files.rs`, `tests/tui_render/file_tree_trajectory.inc`, `file_picker_surface_corrective.inc`); live receipt listing refreshes at steps 9, 11, 14–16. |
| tui-test proves create file, create directory, rename, cancel and undo/redo live | Receipt package `/Users/davidbowman/projects/screenshots/workorder4/receipts/m002-files-edit-undo/`: `receipt.md`, `driver/run-m002-files-edit-undo.sh`, 17 text captures, 17 PNG screenshots, `final-tree.txt`, `provenance.txt`, `captures.log`. |

## 3. Verification commands and results

- `scripts/verify.sh quick` — exit 0; **150 guards passed, 0 failed**
  (82.7s), workspace type-check clean.
- `cargo test -p codegg-protocol` — exit 0.
- `cargo test -p codegg-core -- authorization` — exit 0.
- `cargo test --lib -- workspace_file` — **8 passed**.
- `cargo test --test core_daemon -- workspace_file` — **4 passed**.
- `cargo test -p codegg-tui --lib -- files` — **54 passed**.
- `cargo test -p codegg-tui --lib -- file_tree` — **150 passed**.
- `cargo test -p codegg-tui --lib` — **3984 passed, 4 failed, 1 ignored**.
  The four failures are the pre-existing HEAD failures recorded at detached
  HEAD `26ad9ae6f` in M001's closure: two `async_cmd_tests` remote/socket
  input-path tests and two `command_route_tests`
  (`a_frontend_effect_is_dispatched_from_the_declared_action`,
  `the_models_fold_gives_each_form_its_own_kind`). No new lib failure.
- `cargo test -p codegg-tui --test tui_render` — **1287 passed, 12 failed**.
  The twelve failures are the same pre-existing HEAD failures recorded in
  M001's closure: four `tui_composer_undo`, four `tui_panel_docking`,
  `tui_panel_placement::the_swap_says_what_the_vacated_edge_became`, two
  `user_prompt_queue_box`, and
  `workspace_m005_selected_project_chat::session_submit_refuses_ambiguous_selected_workspace_without_fallback`.
  No new render failure; the M002 render tests pass.
- `python3 scripts/check_tui_files_no_local_fs.py` and `--self-test` — pass
  (live tree; injected-mutation and 14 forbidden-API-shape rejections).
- `python3 scripts/check_tui_files_keymap_drift.py` and `--self-test` — pass
  (12 self-test cases, including the multi-word phrase-drift case and new
  keys; real tree passes).
- `python3 scripts/check_toast_disposition.py`,
  `check_no_session_named_refusals.py`, `check_project_vocabulary.py`,
  `check_tui_render_cost.py`, `check_test_target_references.py`,
  `check_test_portfolio.py`, `check_comment_budget.py` (+ `--self-test`),
  `check_first_party_skills.py` (+ `--self-test`),
  `audit_legibility.py --check` (+ `--self-test`), `check_doc_budget.py`,
  `check_dialog_frame_conformance.py`, `check_tui_dialog_input_reachability.py`,
  `check_tui_render_invariant_baseline.py`, `check_test_ownership.py` — all
  pass after the manifest/budget updates.
- `cargo fmt --all -- --check` — exit 0.
- Banked through sanctioned paths: comment budget
  (`check_comment_budget.py --bank`; 1671 files, 144252 comment lines),
  skill budget (`check_first_party_skills.py --bank`; 28 skills, 331217
  bytes), test portfolio (`--bank --reason 'M002 daemon workspace file
  mutations, undo/redo, and files-panel inline edit tests'`; ceiling 19703),
  toast decisions (3 warning sites recorded `alert`), refusal decision
  (1 `data-state` refusal for the missing canonical checkout binding), and
  two technical-literals in `docs/project-vocabulary.toml`.
- Legibility was restored without banking: the milestone suffix in the
  `workspace_files_m002.inc` module comment was shortened to `(ADR-0101)`,
  keeping the legibility baseline ceiling unchanged. A test-side direct
  `expanded.insert` was removed because `begin_inline_create` expands the
  selected directory itself, satisfying the render-cost guard without
  weakening it. No guard or test was weakened to hide the pre-existing
  failures; `scripts/verify.sh full` was not run per workorder 4 rules.

## 4. Documentation diff summary

- `architecture/tui.md`: files-panel keymap rows for `n`/`d`/`r`/`u`/`Shift+U`/`Ctrl+r`,
  Esc cancel, shared `FileTreeState::inline_edit` and `FileTreeStructure` flow,
  icon-row rendering, daemon request/fence/stale-drop/refusal behavior,
  bounded per-workspace undo journal, and dated source verification.
- `docs/tui.md`: user key table and inline-create/rename/undo-redo behavior,
  daemon-owned authority, undo lifetime/availability, refresh key, and dated
  source verification.
- `.opencode/skills/tui/SKILL.md`: module map for the shared state/command/
  dialog/component files, the no-local-filesystem invariant, new/changed
  guard rows, updated symbols, and dated source verification.
- `architecture/overview.md`: re-measured verified counts and dated
  reconciliation note for Workorder 4 M001–M002.
- `architecture/writer_permit.md` + `docs/writer-disposition.toml`: the
  sixteenth mediated writer sink `WorkspaceFileMutation` and the
  `module.daemon_workspace_files` disposition.
- `docs/comment-budget.toml`, `docs/skill-budget.toml`,
  `docs/test-portfolio.toml`, `docs/toast-disposition.toml`,
  `docs/refusal-disposition.toml`, `docs/project-vocabulary.toml`:
  sanctioned manifest/budget updates listed above.

## 5. Receipt and cleanup

Receipt package:
`/Users/davidbowman/projects/screenshots/workorder4/receipts/m002-files-edit-undo/`.
It records clean-tree HEAD `3962e0a7e`, binary SHA-256
`61b292ffd526ed718fdc7d97ad5458835f2330c2da67f8bd43c14e1fb1598bd1`,
`tui-test 0.1.1`, and `150x45` captures (2026-12-18T17:31:14Z–17:31:24Z) of:
the `/files` box open, `d` new-directory field with a typed space (no space
menu), Esc cancel with no disk write, blank `n` field and blank Enter cancel,
blank rename field and blank Enter cancel preserving `alpha.txt`, typed and
created `beta.txt`, typed and created `gamma` directory, prefilled/typed/
applied rename `alpha.txt` → `renamed.txt` (content preserved), undo
restoring `alpha.txt`, redo reapplying `renamed.txt`, and the closed box
back at the composer. `final-tree.txt` records the persisted fixture tree
(`beta.txt`, `gamma/`, `notes/todo.md`, `renamed.txt` with preserved
contents). The isolated runtime `/private/tmp/m002-files-edit-undo` and
receipt daemon session were closed and removed after capture.

## 6. Residue

- M003 (duplicate/copy/paste/trash/permanent delete and space `p`/`g`
  submenus) and M004 (daemon git change awareness) remain the next
  milestones in this line; M002 leaves their operations explicitly
  `Unsupported` and adds no git-projection or copy/delete behavior.
- The 4 `codegg-tui --lib` and 12 `tui_render` pre-existing HEAD failures
  remain red and are recorded here rather than hidden; any later milestone
  touching their owners must report them again if they persist.
- No remote push was performed (standing local-only constraint). Workorder 4
  Goal 5's "push to remote" conflicts with that constraint and is recorded
  at workorder closure rather than executed.

## Source verification

Checked 2026-12-18 against commit `3962e0a7e` for the new/updated modules
(`crates/codegg-protocol/src/workspace_files.rs`,
`src/core/daemon_workspace_files.rs`,
`crates/codegg-tui/src/app/state/file_tree.rs`,
`commands/file_tree.rs`, `components/dialogs/files.rs`,
`components/file_tree.rs`, `app/space_menu_dispatch.rs`,
`scripts/check_tui_files_no_local_fs.py`,
`scripts/check_tui_files_keymap_drift.py`, `architecture/tui.md`,
`docs/tui.md`, `.opencode/skills/tui/SKILL.md`,
`architecture/writer_permit.md`) and re-ran the focused tests, full TUI
suites, guards, and live receipt listed above.
