# TUI Contextual Space Menu and Workspace Files Milestone 003 — Closure Status

Status: **closed** (2026-12-18)

Implementation plan:
`plans/implementation/tui-contextual-space-and-workspace-files/003-workspace-files-copy-delete-space-submenus.md`

Source roadmap:
`plans/subsystems/tui-contextual-space-and-workspace-files-roadmap.md` (M003)

Repository baseline: `58219caec` (branch `feat/auto-20261217-8ab62ae2`)
Implementation commit: `fa7ddabc525bdfe9c34963431076d14501842df2`
Live receipt: `/Users/davidbowman/projects/screenshots/workorder4/receipts/m003-files-duplicate-copy-delete-submenus/`

## 1. What landed

- **Daemon duplicate, copy, trash, permanent delete and ignore append** —
  `src/core/daemon_workspace_files.rs` implements the remaining M002 protocol
  operations through the existing workspace resolution, repository lock,
  checkout-reservation and `CheckoutWriterSink::WorkspaceFileMutation`
  boundary. Duplicate and same-parent copy use the ADR-0101 free suffix rule
  (` copy`, ` copy 2`, ...), cross-directory copy keeps the original name and
  refuses an occupied target, recursive copies stage and clean up temporary
  paths, and containment, symlink, workspace-root and `.git` refusals remain
  in force. `DeletePermanent` removes files or directory trees without
  entering the journal. `AppendIgnore` writes one deduplicated line with the
  trailing newline and directory slash rules to workspace `.gitignore` or the
  daemon-resolved gitdir `info/exclude` (including linked worktrees), never a
  client-supplied include path. The bounded per-workspace journal gains
  `MoveToTrash` entries so undo restores through the recorded trash identity
  and redo re-trashes; conflicts refuse, new mutations clear redo, and restart
  or workspace removal drops the in-memory history.
- **Platform trash adapter** — new `src/core/daemon_workspace_trash.rs` owns
  `WorkspaceTrashAdapter` with macOS flat `$HOME/.Trash` and Linux
  freedesktop trash layouts, collision-free trashed names, restore identity
  checks, `EXDEV` and occupied-target refusals that leave the source intact,
  and an explicit `Unsupported` result on unsupported platforms without a
  permanent-delete fallback. The adapter is wired through `src/core/daemon.rs`,
  `daemon_construct.rs`, `daemon_projects.rs` and `mod.rs`, and records
  writer disposition under the shared daemon file-mutation gate.
- **Shared files-panel interaction** — `FileTreeState` gains transient
  `paste_source` state, `FileMutationFence` carries the requested operation
  so completions report the caller's verb rather than inferring it from the
  echoed journal entry, and `DialogState` carries the typed
  `PendingWorkspaceFileDelete` payload. `commands/file_tree.rs` routes
  `Shift+D` duplicate, `Shift+C` copy name plus mark-for-paste,
  `Shift+P` paste (quiet no-op without a source), `Delete` recoverable trash
  and `Shift+Delete` permanent delete from both the `/files` pane and the
  docked `Files` panel. Clipboard writes are presentation-only and report
  success or the unavailable fallback while still marking the paste source.
  Both delete dialogs pass through `components/dialogs/files.rs`: trash names
  the recoverable undo behavior, permanent delete names the unrecoverable
  consequence, cancel sends nothing, and confirmation revalidates the live
  project binding, workspace root and selected path before dispatching a
  daemon request. The panel clears the pending payload when the dialog closes
  or the selection/authority changes, and never mutates the filesystem locally.
- **Files space-menu submenus** — `app/space_menu_dispatch.rs` extends the
  files provider with nested `p` (path: `f` full path, `r` relative path)
  and `g` (git: `i` add to `.gitignore`, `e` add to
  `.git/info/exclude`) submenus through M001's shared menu model. Entries are
  disabled without a selected non-root row; full-path copy also disables when
  the surface has no bound workspace root, and relative copy remains
  available. Submenu leaves execute and close the menu, disabled choices close
  and consume the key, there is no menu action outside the files-panel
  sources, and `Esc` closes the whole menu rather than stepping back a
  submenu. Copy and ignore leaves use the clipboard/daemon paths; typed fields
  keep `space` as text.
- **Guards and docs** — `scripts/check_tui_files_keymap_drift.py` covers the
  new keys and submenu entries; `scripts/check_tui_files_no_local_fs.py`
  additionally rejects local `OpenOptions`, `File::options` and
  `DirBuilder` shapes, with self-tests exercising each rejected form. Updated
  `architecture/tui.md`, `docs/tui.md` and `.opencode/skills/tui/SKILL.md`
  describe the landed keys, confirmations, submenu behavior and guard rows.
  Banked through sanctioned paths: comment budget, skill budget (332858 bytes),
  test portfolio ceiling (19738), nine toast entries and one data-state refusal
  decision; `docs/writer-disposition.toml` records
  `module.daemon_workspace_trash` behind the shared mediated sink without
  claiming a second root. No project-vocabulary entry was added; the deletion
  cancellation copy was worded as `selection or active checkout changed` and
  the user doc was aligned.
- **Tests** — daemon unit tests in `src/core/daemon_workspace_files.rs` and
  `src/core/daemon_workspace_trash.rs` cover suffix progressions, same- and
  cross-directory copy, staging cleanup and symlink/depth refusal, trash
  round-trips under flat and freedesktop layouts, restore conflicts,
  unsupported platforms, permanent deletion without journal entries, journal
  undo/redo and clearing, and ignore/exclude rules including linked-worktree
  gitdirs. Four M003 integration tests in
  `tests/core_daemon/workspace_files_m002.inc` drive the daemon request
  boundary. TUI unit tests in `app/state/file_tree.rs`,
  `app/space_menu_dispatch.rs`, `commands/file_tree.rs` and
  `components/dialogs/files.rs` cover paste-source lifetime, both-surface
  command routing, confirmation validation and wording, submenu rendering and
  leaf dispatch, disabled states, full/relative path composition, and
  stale-confirmation rejection.

## 2. Acceptance criteria to evidence

| Criterion | Evidence |
|---|---|
| `Shift+D`, `Shift+C`, `Shift+P`, `Delete` and `Shift+Delete` work from both files-panel surfaces with the specified semantics and confirmations | Shared command routing test `files_panel_messages_route_into_the_shared_copy_and_delete_commands`; `shift_d_c_p_delete_and_shift_delete_emit_the_copy_and_delete_intents`; `duplicate_selected_emits_duplicate_and_selects_the_returned_copy`; `copy_name_marks_paste_source_and_paste_resolves_the_target_directory`; `delete_confirmation_dialogs_paint_the_recoverable_and_unrecoverable_wording`; live receipt steps 1–4 and 14–19. |
| Copy/paste naming and same-directory duplicate behavior match ADR-0101; paste without prior copy is a no-op | `workspace_file_duplicate_uses_free_suffix_naming_rules`, `workspace_file_copy_same_parent_duplicates_and_cross_dir_refuses_collision`, `workspace_file_m003_duplicate_copy_collisions_and_concurrent_copy`; `paste_without_a_marked_source_is_a_quiet_no_op`, `paste_source_is_transient_and_cleared_by_workspace_change_or_project_reset`; live receipt steps 2–4. |
| Trash delete is recoverable and undoable; permanent delete confirms unrecoverability and is never undoable | `workspace_file_trash_undo_redo_conflicts_and_permanent_delete_history`, `workspace_file_delete_permanent_removes_tree_without_history`, `workspace_file_m003_permanent_delete_and_unsupported_trash`, `workspace_file_m003_trash_undo_redo_conflict_and_restart`, and the four `daemon_workspace_trash` adapter tests; `delete_confirmations_require_confirmation_and_validate_selection_and_workspace`; live receipt steps 14–19 with `HOME/.Trash` and project-tree checks. |
| Space `p`/`g` submenus copy full/relative paths and append to `.gitignore` / `.git/info/exclude`; all operations daemon-executed | `files_path_submenu_renders_its_title_and_entries`, `git_submenu_dispatches_typed_ignore_requests_to_the_daemon`, `path_submenu_copies_full_and_relative_paths_and_esc_closes`, `unbound_surface_disables_full_path_copy_but_keeps_relative_path`, `docked_files_panel_space_menu_retargets_when_open_and_dispatches_submenus`, `workspace_file_append_ignore_rules_for_gitignore_and_exclude`, `workspace_file_append_ignore_resolves_linked_worktree_common_dir`, `workspace_file_m003_append_ignore_and_worktree_exclude_through_daemon`; live receipt steps 6–13; keymap/no-local-fs guards and their self-tests. |
| tui-test proves the features live with stored receipts | Receipt package `/Users/davidbowman/projects/screenshots/workorder4/receipts/m003-files-duplicate-copy-delete-submenus/`: `receipt.md`, `driver/run-m003-files-duplicate-copy-delete-submenus.sh`, 19 text captures, 19 PNG screenshots, `final-tree.txt`, `logs/daemon.log`, `provenance.txt`, `captures.log`. |

## 3. Verification commands and results

- `scripts/verify.sh quick` — exit 0; **150 guards passed, 0 failed**
  (84.3s), workspace type-check clean.
- `cargo test -p codegg-tui --lib -- file_tree` — **162 passed, 0 failed**.
- `cargo test -p codegg-tui --lib -- space_menu` — **28 passed, 0 failed**.
- `cargo test -p codegg-tui --lib -- dialogs::files` — **35 passed, 0 failed**.
- `cargo test -p codegg --lib -- workspace_file` — **15 passed, 0 failed**.
- `cargo test -p codegg --lib -- daemon_workspace_trash` — **4 passed, 0 failed**.
- `cargo test -p codegg --test core_daemon -- workspace_file_m003` —
  **4 passed, 0 failed**.
- Individual guards covering this change — `check_tui_files_keymap_drift.py`
  (real tree + 12 self-test cases), `check_tui_files_no_local_fs.py` (real
  tree + 16 forbidden-shape self-test cases), `check_first_party_skills.py`,
  `check_comment_budget.py`, `check_toast_disposition.py`,
  `check_no_session_named_refusals.py`, `check_test_portfolio.py`,
  `check_writer_disposition.py` (+ self-test), `check_project_vocabulary.py`,
  `check_doc_budget.py`, `check_test_ownership.py`,
  `check_test_assertion_quality.py`, `check_test_duplication.py`,
  `check_existing_worktree_read_only.py` and
  `check_tool_program_parse_only.py` — all pass.
- `cargo fmt --all -- --check` and `git diff --check` — exit 0.
- Banked through sanctioned commands: comment budget
  (`check_comment_budget.py --bank`), skill budget
  (`check_first_party_skills.py --bank`; 28 skills, 332858 bytes), test
  portfolio (`check_test_portfolio.py --bank --reason 'M003 daemon
  trash/copy/delete tests, TUI duplicate/copy/paste/delete confirmations,
  space submenus and guards'`; ceiling 19738), toast decisions
  (`check_toast_disposition.py --write --decisions ...`; nine added sites),
  refusal decision (`check_no_session_named_refusals.py --write --decisions
  ...`; one added data-state refusal), and `module.daemon_workspace_trash` in
  `docs/writer-disposition.toml`.
- No guard or test was weakened to make a failure disappear.
  `scripts/verify.sh full` was not run per workorder 4 rules. The four
  `codegg-tui --lib` failures and twelve `tui_render` failures already
  documented at HEAD in the M001/M002 closure records remain the recorded
  pre-existing baseline; this milestone did not hide or mask them.

## 4. Documentation diff summary

- `architecture/tui.md`: files-panel keymap rows for duplicate, copy name,
  paste, recoverable trash, permanent delete and `p`/`g` submenus; paste
  marker lifetime, confirmation payloads and validation, disabled states,
  and dated source verification.
- `docs/tui.md`: user-facing key and deletion/submenu behavior, recoverable
  versus unrecoverable wording and active-checkout cancellation copy.
- `.opencode/skills/tui/SKILL.md`: module map and guard rows for the new
  files-panel behavior and forbidden local-filesystem shapes, with dated
  source verification.
- `scripts/check_tui_files_keymap_drift.py`,
  `scripts/check_tui_files_no_local_fs.py`: new key/submenu coverage and
  expanded forbidden local filesystem API shapes with self-tests.
- `docs/comment-budget.toml`, `docs/skill-budget.toml`,
  `docs/test-portfolio.toml`, `docs/toast-disposition.toml`,
  `docs/refusal-disposition.toml`, `docs/writer-disposition.toml`:
  sanctioned budget/manifest updates listed above.

## 5. Receipt and cleanup

Receipt package:
`/Users/davidbowman/projects/screenshots/workorder4/receipts/m003-files-duplicate-copy-delete-submenus/`.
It records clean-tree HEAD `fa7ddabc525bdfe9c34963431076d14501842df2`,
binary SHA-256
`19ba333e171bb01cbcde892a99c085b9eb97fa2586915473173c7fedd16790e1`,
`tui-test 0.1.1`, and `150x45` captures
(2026-12-18T19:03:48Z–19:04:27Z) of: the files box open; duplicate producing
`alpha copy.txt`; `Shift+C` marking `doc.md`; paste creating
`notes/doc.md`; the docked `Files ●` panel; the files space root menu; the
`p` path submenu and `Esc` closing the whole menu; full-path and
relative-path copy; the `g` git submenu; appends to `.gitignore` and
`.git/info/exclude`; the trash confirmation and trashed file in the isolated
`HOME/.Trash`; undo restoring the file; the permanent-delete confirmation;
permanent deletion without a trash entry; and `u` answering `nothing to
undo` after permanent delete. `final-tree.txt` confirms the persisted
fixture tree, ignore files, restored copy content and empty trash. The
isolated runtime `/private/tmp/m003-files-duplicate-copy-delete` was removed
after capture.

## 6. Residue

- M004 (files-panel and editor git change awareness, ADR-0102) is the
  remaining implementation milestone in this line.
- Workorder 4 remains `[WORKING]` in the living workorder list, and no
  remote push was performed (standing local-only constraint; Workorder 4
  Goal 5's "push to remote" instruction conflicts and will be recorded, not
  executed).
- The pre-existing HEAD `codegg-tui --lib` and `tui_render` failures remain
  recorded in the earlier closure records and are not introduced by M003.

## Source verification

Checked 2026-12-18 against commit `fa7ddabc525bdfe9c34963431076d14501842df2`:
`src/core/daemon_workspace_files.rs`, `src/core/daemon_workspace_trash.rs`,
`crates/codegg-tui/src/app/state/file_tree.rs`,
`crates/codegg-tui/src/app/state/dialog.rs`,
`crates/codegg-tui/src/app/space_menu_dispatch.rs`,
`crates/codegg-tui/src/commands/file_tree.rs`,
`crates/codegg-tui/src/components/dialogs/files.rs`,
`scripts/check_tui_files_no_local_fs.py`,
`scripts/check_tui_files_keymap_drift.py`, `architecture/tui.md`,
`docs/tui.md`, `.opencode/skills/tui/SKILL.md`, the manifests named
above, the focused tests, `scripts/verify.sh quick`, and the live receipt
were checked.
