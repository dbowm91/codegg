# Workorder Review Corrective Milestone R002 — Diff Anchors and File-Tree Paste Source Truthfulness

Status: ready for handoff

Repository baseline: `bbd7fb55b`

Source roadmap:

- `plans/subsystems/workorder-review-corrective-addendum.md#milestone-r002--diff-anchors-and-file-tree-paste-source-truthfulness`

Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/000-long-term-specification.md#26-reliability-and-recovery`
- `plans/001-terminology-and-domain-model.md#5-project-and-source-control-terms`
- `plans/002-long-term-roadmap.md#cross-phase-execution-rules`

Applicable ADRs:

- None. The DTO shape and file-level changed marker stay unchanged; only the derived range for a deletion-only hunk and the validity of the transient paste source are corrected.

Primary class: capability correctness

## 1. Objective

Stop reporting a phantom changed line for a deletion-only diff hunk while retaining the file-level change marker, and clear or remap the file-tree paste source when a workspace mutation deletes or renames it.

## 2. Why this milestone is ready

The Workorder 9 Goal 1 audit confirmed both defects in Workorder 4. No dependency is open: `ChangedLinesSummary::files` can carry a file with an empty `ranges` vector, and the file-tree mutation completion already has the echoed operation and result path needed to validate the transient paste source.

## 3. Current implementation evidence

- `crates/egggit/src/diff.rs` `parse_changed_lines` -> `Section::finish_hunk`: when `in_hunk && hunk_removed && !hunk_added`, it pushes a `LineRange` at `hunk_new_start.max(1)`. `finalize` still pushes a `ChangedFileLines` for every non-deleted file, including one with a deletion-only hunk.
- Existing tests in `crates/egggit/src/diff.rs` pin the old anchor: `changed_line_ranges_reads_real_working_tree_changes` expects `del.txt` to report a range for deleting line 2. These tests must be updated to expect the file present with no `LineRange`, not removed from `files`.
- `crates/codegg-tui/src/app/state/workspace_changes.rs` keys changed files by path in `WorkspaceChangesState::files`; `is_changed_file` and `ranges_for` read that map, so a file with empty `line_ranges` still highlights at the file level.
- `crates/codegg-tui/src/app/state/file_tree.rs` `mark_paste_source` stores `paste_source: Option<String>`; it is cleared only by workspace change and project reset. `crates/codegg-tui/src/commands/file_tree.rs` `paste_into_selected` reads it and sends `WorkspaceFileOperationDto::Copy { from, into_directory }` without checking the source still exists or still belongs to the current tree.
- `crates/codegg-tui/src/commands/file_tree.rs` `apply_workspace_file_mutation` completes a mutation by consuming the pending fence, updating undo/redo availability, selecting the result path, and calling `rebuild`; it never reconciles `paste_source`. `WorkspaceFileMutationResultDto` echoes the operation and the resulting workspace-relative `path`; `WorkspaceFileOperationDto` has `Rename { from, to }`, `MoveToTrash { relative_path }`, and `DeletePermanent { relative_path }` variants.

## 4. Invariants that must not regress

- A deleted file carries no changed-line ranges and is not in `ChangedLinesSummary::files` (the existing `deleted` handling stays).
- A non-deleted file with any change stays in `ChangedLinesSummary::files`, including one whose only change is a deletion; the file and ancestor-directory highlight remains.
- A deletion-only hunk contributes no `LineRange`; added and mixed hunks still report their new-file line numbers.
- Changed-range merging and caps remain intact.
- The paste source remains presentation state, never authority: the daemon still validates every path and refuses a missing or escaping source. Clearing or remapping it must not change any other file-tree state or undo/redo availability.
- Repeated pastes of a still-valid source continue to work, as the existing behavior and tests require.

## 5. Scope

### In scope

- `crates/egggit/src/diff.rs` deletion-only hunk handling and its tests.
- `crates/codegg-tui/src/app/state/file_tree.rs` paste-source reconciliation helpers.
- `crates/codegg-tui/src/commands/file_tree.rs` completion-time and pre-request reconciliation.
- Focused egggit and TUI tests.

### Explicitly out of scope

- History-view, commit-diff, or aggregate diff rendering beyond the shared changed-line helper.
- A new file-tree daemon request, protocol field, or existence-check command.
- Persisting the paste source or changing its copy semantics.
- Undo-journal redesign or history browsing.

## 6. Required production changes

### Core/domain

- In `parse_changed_lines`, a pure-deletion hunk must not push a `LineRange`. Keep `Section::deleted` handling for a deleted file's `/dev/null` new side.
- Keep `finalize` adding a non-deleted changed file to `ChangedLinesSummary::files` even when `ranges` is empty; a file with only deletions is still a changed file with `total_ranges == 0` and `truncated == false`.

### Storage and migrations

- None. No persisted state changes.

### Protocol and DTOs

- No DTO shape changes. `ChangedFileLines` already allows an empty `ranges` vector.

### Runtime and concurrency

- In the TUI, reconcile the paste source only after a matching mutation completion with `WorkspaceFileMutationOutcomeDto::Completed`. Use the echoed `operation` (or the requested operation when the result omits it) and the resulting `path`:
  - `MoveToTrash` / `DeletePermanent`: clear the paste source when its path equals the removed path or is a descendant of a removed directory.
  - `Rename { from, to }`: remap the source to the destination path (the parent of `from` joined with `to`, or the result `path` when it is the full destination) when the source equals `from` or is a descendant; clear it if the destination cannot be computed safely.
  - Undo/redo completions carry the journaled operation; apply the same reconciliation so a redone delete clears it and a redone rename remaps it. When no operation is echoed, leave it unchanged or clear only a source proven equal to the result path; never guess a new path.
- Rebuild keeps its existing same-root and workspace-change behavior. Do not clear the paste source on an unrelated create/duplicate/copy or a refused completion.
- `paste_into_selected` may retain the unchecked request path: the daemon still validates the source. Do not add a local filesystem existence check; this milestone fixes the stale reusable marker at mutation completion and, if desired, clears a source that no longer appears in the refreshed listing after a completion.

### Frontend or operator surface

- No new toast, dialog, or user-visible error. A stale paste source is cleared silently; `Shift+P` with no source remains the existing no-op.

### Security and authorization

- Keep the daemon as the authority for every path; do not add a local filesystem read or weaken path validation. Remapping is textual over workspace-relative paths already returned by the daemon, and it must reject any traversal or absolute form by clearing the source.

### Documentation and static guards

- Update the `parse_changed_lines` and `mark_paste_source` doc comments to describe the corrected behavior. Update only the dependent architecture or skill text if it states the old anchor or paste-source lifetime. No new guard is required; the existing changed-line and file-tree tests carry the contract.

## 7. Ordered work packages

### Work package A — Deletion-only diff anchors

Intent:

Stop attributing a deleted line to an adjacent new-file line; keep the file-level change marker.

Required changes:

- Remove the `finish_hunk` branch that pushes `LineRange { start: hunk_new_start.max(1), end: ... }` for a pure-deletion hunk.
- Confirm `finalize` still records the file with an empty range list and the existing `total_ranges`/truncated values.
- Update `changed_line_ranges_reads_real_working_tree_changes` and the pinned unit test to assert `del.txt` is present with no ranges; add an assertion that the file-level changed set still contains it.

Acceptance evidence:

- A pure-deletion hunk yields `ranges == []`; an added hunk still yields the new line number; the file list still includes the deleted-only file; caps and merging tests stay green.

### Work package B — Paste-source reconciliation

Intent:

The paste source never points at a path removed or moved by a completed mutation.

Required changes:

- Add a state helper that reconciles `paste_source` against a completed `WorkspaceFileOperationDto` and result path, including descendant matching for directory moves and deletes.
- Call it from `apply_workspace_file_mutation` after `finish_pending_mutation` matches and `result.outcome == Completed`, before or with the refresh. Cover undo/redo via the echoed operation; leave refused or mismatched completions alone.
- Add TUI tests: delete/trash clears a matching source (and descendant); rename remaps the source and a descendant; unrelated completion preserves it; refused completion preserves it; undo/redo follows the journaled operation.

Acceptance evidence:

- Tests above pass; the existing paste/duplicate/repeated-paste tests still pass; no local filesystem check is introduced.

## 8. Failure, cancellation, restart, and contention semantics

- A stale mutation completion is dropped by the existing fence before any paste-source reconciliation; it never clears or remaps the current source.
- A refused operation leaves the source unchanged; the user may still be able to paste it and the daemon will answer.
- A workspace change or project reset still clears the source first, as it does today.
- A rename destination that cannot be computed safely clears the source rather than leaving a stale path.

## 9. Compatibility and migration

No stored data or wire change. An older daemon that does not echo `operation` keeps the source unless the completion's `path` proves it stale; this is no worse than the current behavior. The changed-line projection drops a range that never represented an on-disk line; consumers that only need the file-level marker are unaffected.

## 10. Required tests

### Focused unit tests

- `crates/egggit/src/diff.rs`: deletion-only hunk has no range; file remains listed; added and mixed hunks retain their ranges; merge/cap tests stay green.
- `crates/codegg-tui/src/app/state/file_tree.rs`: reconciliation helper for delete, descendant delete, rename, descendant rename, unsafe destination, and unrelated operation.

### Integration tests

- `crates/codegg-tui/src/commands/file_tree.rs`: completed move-to-trash clears the paste source; completed rename remaps it; paste after rename uses the new path; refused mutation preserves it.

### Restart and recovery tests

- A new workspace root or project reset clears the source before any completion arrives; a replayed stale completion cannot restore a cleared source.

### Contention and cancellation tests

- A newer mutation fence supersedes an older completion involved with the paste source; the stale answer does not reconcile or restore it.

### Security and negative tests

- A source containing `..`, an absolute path, or a path outside the workspace is never remapped into a valid paste source; it is cleared.
- The daemon still refuses a missing source in `paste_into_selected`; no local filesystem check is added.

### Migration and compatibility tests

- Existing changed-line summary serialization tests and the file-tree workspace-change tests pass unchanged.

## 11. Required verification commands

```bash
cargo test -p egggit --lib -- diff
cargo test -p egggit --test changed_lines
cargo test -p codegg-tui --lib -- file_tree
cargo test -p codegg-tui --lib -- workspace_changes
scripts/verify.sh quick
```

Use the actual test family names present at implementation time; do not claim a command that was not run.

## 12. Documentation updates

- Update the `parse_changed_lines` and `mark_paste_source` doc comments. If `architecture/` or the matching skill documents either behavior, update it in the same commit; otherwise no doc change.

## 13. Acceptance criteria

- A deletion-only diff hunk yields no `LineRange`, while the changed file remains in the summary and the file-level highlight remains.
- A completed delete/trash clears a matching paste source; a completed rename remaps it (including descendants) or clears it when unsafe; unrelated or refused mutations leave it unchanged.
- Existing changed-line and file-tree behavior outside these cases is unchanged; focused tests and `scripts/verify.sh quick` pass.

## 14. Stop conditions

- The changed-line consumer cannot keep the file-level changed marker without a range; stop and report the contract conflict.
- The mutation completion does not carry enough path information to reconcile a rename and the DTO would need to grow; stop and report the protocol change instead of guessing.
- A test shows that history or aggregate diff consumers rely on the phantom deletion anchor for correctness; record the consumer and stop before changing the shared helper.

## 15. Closure evidence required

Record the changed paths/symbols, the exact changed-line tests updated and added, the paste-source tests, exact focused test results, `scripts/verify.sh quick`, any docs updated, and any residual ambiguity (for example an undo/redo completion with no echoed operation).

## 16. Handoff notes

- `merge_ranges` clamps `start.min(1)`; removing the deletion branch leaves it harmless for the ranges that remain.
- `ChangedFileLines` with empty `ranges` is valid; verify `WorkspaceChangesState` marks the file and its ancestor directories changed before updating tests.
- The paste source is presentation state; do not turn it into a daemon request or add a local stat call. Use the operation's workspace-relative paths only.
- Rename `to` is a single component; combine it with the parent of `from` for a descendant remap. Do not treat an absolute or traversal result as valid.

## Source verification

2026-12-22 — re-read `parse_changed_lines`, `Section::finish_hunk`, `finalize`, `mark_paste_source`, `paste_into_selected`, `apply_workspace_file_mutation`, `WorkspaceFileOperationDto`, and `WorkspaceFileMutationResultDto` at `bbd7fb55b`. No Cargo, build, test, or formatting command was run during planning.
