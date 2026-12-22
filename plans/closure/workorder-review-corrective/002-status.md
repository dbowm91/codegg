# Workorder Review Corrective Milestone 002 — Closure Status

Status: **closed** (2026-12-22)

Source implementation plan:

- `plans/implementation/workorder-review-corrective/002-diff-anchors-and-paste-source.md`

Source subsystem roadmap:

- `plans/subsystems/workorder-review-corrective-addendum.md#12-milestone-status`

Repository baseline reviewed: `f0e063c8a` (HEAD; worktree carries the Workorder 9 Goal 2 changes).

Implementation commits or pull requests:

- Local Workorder 9 Goal 2 commit on `feat/auto-20261217-8ab62ae2` (no push); this record lands with it.

## 1. Executive finding

R002 is complete. A deletion-only diff hunk contributes no line range, while its non-deleted file remains in the changed-file summary and keeps its file-level highlight. The file-tree paste source is reconciled after completed mutations: delete clears a matching source, rename remaps it (including descendants) or clears it when unsafe, unrelated or refused mutations leave it unchanged, and stale completions cannot reconcile the current source. History direction is carried through the fence and fallback so undo and redo reconcile in the right direction. Focused tests (egggit diff 21, TUI file_tree 167, workspace_changes 16) and `scripts/verify.sh quick` (151 guards, 0 failed) pass.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| A deletion-only hunk yields no `LineRange`, while the changed file remains in the summary and keeps the file-level highlight | `parse_changed_lines` and `Section::finish_hunk` in `crates/egggit/src/diff.rs`; `changed_line_parser_keeps_deletion_only_files_without_ranges` and `deleting_the_last_line_does_not_mark_the_preceding_line`; `WorkspaceChangesState` empty-range test in `crates/codegg-tui/src/app/state/workspace_changes.rs` | pass | Deleted and binary files carry no ranges; non-deleted files keep an entry |
| A completed delete/trash clears a matching paste source; a completed rename remaps it (including descendants) or clears it when unsafe; unrelated or refused mutations leave it unchanged | `FileTreeState::reconcile_paste_source` in `crates/codegg-tui/src/app/state/file_tree.rs`; `apply_workspace_file_mutation` in `crates/codegg-tui/src/commands/file_tree.rs`; `completed_mutations_reconcile_exact_and_descendant_paste_sources`, `unsafe_paste_sources_or_rename_destinations_are_cleared`, `undo_and_redo_reconcile_journaled_rename_and_trash_in_the_right_direction`, `superseded_delete_completion_cannot_reconcile_the_current_paste_source` | pass | Only completed, fenced mutations reconcile; daemon-echoed operation is preferred |
| Existing changed-line and file-tree behavior outside these cases is unchanged; focused tests and quick pass | commands in §4 | pass | 21 / 167 / 16 focused; quick 151 passed, 0 failed |

## 3. Production implementation evidence

- `crates/egggit/src/diff.rs`: `parse_changed_lines` drops the phantom deletion anchor; a non-deleted file stays in the summary with empty ranges; `merge_ranges` and bounds are unchanged.
- `crates/codegg-tui/src/app/state/file_tree.rs`: adds `FileMutationHistoryDirection`, the fence's `history_direction`, `begin_pending_history`, `finish_pending_mutation_with_history`, and `reconcile_paste_source` with safe-path and descendant helpers.
- `crates/codegg-tui/src/commands/file_tree.rs`: completes only fenced mutations, prefers the daemon-echoed operation, falls back to the request, and preserves an unrelated source on an inconsistent undo path.
- `crates/codegg-tui/src/app/state/workspace_changes.rs`: regression proves a changed file with empty ranges is still highlighted.

## 4. Verification executed

### Commands run

```bash
cargo test -p egggit --lib -- diff
cargo test -p codegg-tui --lib -- file_tree
cargo test -p codegg-tui --lib -- workspace_changes
scripts/verify.sh quick
```

### Results

- `cargo test -p egggit --lib -- diff`: 21 passed.
- `cargo test -p codegg-tui --lib -- file_tree`: 167 passed.
- `cargo test -p codegg-tui --lib -- workspace_changes`: 16 passed.
- `scripts/verify.sh quick`: 151 guards passed, 0 failed.
- `cargo test -p egggit --test changed_lines` was not run: no such test target exists in `egggit`; the deletion-only parser regression is covered by the library tests above.

## 5. Invariant review

- A changed file stays marked even with no ranges; empty ranges are valid for `WorkspaceChangesState`.
- The paste source is presentation state only and grants no authority; it never becomes a daemon request or a local stat call.
- Mutation completion is fenced by serial, request id and workspace root; a stale completion returns `None` and cannot reconcile the current source.
- Rename remapping uses the daemon's workspace-relative paths only; an absolute or traversal result clears the source.

## 6. Failure and recovery review

- A refused or failed mutation leaves the paste source unchanged.
- A superseded or stale completion cannot reconcile the current source.
- Undo/redo uses the fence's direction when the completion does not echo a distinct operation; inconsistent undo paths preserve an unrelated source.
- Delete/trash clears matching exact and descendant sources; an unsafe rename destination clears rather than stores.

## 7. Migration and compatibility review

No storage layout, migration, DTO or protocol variant changed. `ChangedFileLines` with empty `ranges` remains valid for existing consumers; `merge_ranges` keeps its clamp for the ranges that remain. Existing changed-line and file-tree behavior outside these cases is unchanged.

## 8. Security review

No local filesystem read, stat or authority grant was added. Reconciliation uses only daemon-reported relative paths; a traversal or absolute path result clears the source. The daemon remains the authority for source existence and containment.

## 9. Documentation and operations

Updated `architecture/tui.md` and `.opencode/skills/tui/SKILL.md` with the deletion-only anchor behavior and matching paste-source reconciliation, with dated source verification. No user documentation change was required.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | The plan named `cargo test -p egggit --test changed_lines`; no such integration test target exists in this tree. | The parser regression runs as an `egggit` library test rather than a separate integration file. | None required; the executed library tests are the evidence. |

## 11. Roadmap disposition

Milestone R002 closed. R001 and R003–R007 are independent and closed in the same local Workorder 9 Goal 2 pass.

## 12. Registry updates

Updated the roadmap status table and `plans/registry.md` row to closed with this record; Workorder 9 progress recorded locally. No push was performed.

## Source verification

**2026-12-22** — re-read `parse_changed_lines`, `Section::finish_hunk`, `FileTreeState::reconcile_paste_source`, `FileTreeState::finish_pending_mutation_with_history`, and `apply_workspace_file_mutation`; ran the focused commands above and `scripts/verify.sh quick` on the worktree at baseline `f0e063c8a` with the Goal 2 changes uncommitted.
