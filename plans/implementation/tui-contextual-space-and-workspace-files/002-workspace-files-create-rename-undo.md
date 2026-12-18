# TUI contextual space menu and workspace files Milestone 002 — Workspace files create, rename, undo and redo

Status: closed

Closure record:

- `plans/closure/tui-contextual-space-and-workspace-files/002-status.md`

Repository baseline: `a44582b7e` (branch `feat/auto-20261217-8ab62ae2`)

Source roadmap:

- `plans/subsystems/tui-contextual-space-and-workspace-files-roadmap.md` (M002)

Long-term requirements:

- `plans/000-long-term-specification.md#9-project-repository-workspace-and-worktree-model`
- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/000-long-term-specification.md#29-system-invariants` (2, 3, 7, 8, 24)
- `plans/001-terminology-and-domain-model.md#5-project-and-source-control-terms`

Applicable ADRs:

- `plans/adrs/ADR-0101-daemon-owned-workspace-file-mutations.md`
- `plans/adrs/ADR-0022-daemon-authorized-workspace-directory-listing.md`

Primary class: capability (with invariant: daemon owns every filesystem mutation)

## 1. Objective

The files panel gains `d` (new directory), `n` (new file) and `r` (rename) with an inline input field drawn by the file icon, applied on `Enter` and cancelled by `Esc` or a blank `Enter` (a blank name never deletes anything). The daemon owns all mutation logic through the new `WorkspaceFileMutation` family and a bounded in-memory undo/redo journal; `u` and `Shift+U` undo and redo rename operations through that journal. Both files-panel surfaces (the `/files` tree pane and the docked Files box) share the interaction.

## 2. Why this milestone is ready

ADR-0101 is the only architectural decision and no milestone precedes it. The daemon already has the pattern this family follows in `src/core/daemon_documents.rs` (`DocumentCreate`/`DocumentDelete`): workspace resolution from the durable project/workspace binding, repository lock, `recheck_checkout_reservation`, `CheckoutWriterSink` fencing, checked containment helpers in `src/lsp/mutation.rs`, authorization descriptors in `crates/codegg-core/src/authorization/policy.rs` and audit coverage. The files panel already consumes daemon-owned `WorkspaceDirectoryList` through one shared `FileTreeState` authority for both surfaces.

## 3. Current implementation evidence

- `crates/codegg-protocol/src/core.rs` (around line 2895): `CoreRequest` has `DocumentCreate` (line 2916), `DocumentDelete` (line 2930), `WorkspaceDirectoryList` (line 2996), `GitRead` (line 3006), `GitDiff` (line 3024). No request exists for directory creation, rename, duplicate, copy, trash, permanent delete or ignore append.
- `crates/codegg-protocol/src/document.rs`: `WorkspaceDirectoryListRequestDto` (line 205), `ResultDto` (line 253) and listing DTOs.
- `src/core/daemon_documents.rs`: `DocumentCreate` handler (around line 703) and `DocumentDelete` handler (around line 834) resolve the workspace, verify project/workspace, `acquire_repository`, `recheck_checkout_reservation`, use `CheckoutWriterSink::DocumentCreate/Delete`, and call `checked_workspace_file_create`/`checked_workspace_file_delete` (`src/lsp/mutation.rs`, lines 37/67 and 122/141).
- `crates/codegg-core/src/authorization/policy.rs`: `DocumentCreate` (line 213) and `DocumentDelete` (line 220) are `DirectProject` + `FileModify`.
- `src/core/checkout_mediation.rs`: `CheckoutWriterSink` variants (around lines 42/44); `src/core/daemon.rs` and `daemon_family.rs` dispatch and classify `CoreRequest` variants (lines around 857, 1144, 1158).
- `crates/codegg-tui/src/app/state/file_tree.rs`: `FileTreeState` (view authority), `FileTreeStructure`, `FileTreeStatus`, `TreePanelMode` (`Normal`/`Insert`), `PeekStep`, `PeekUp`, `RowCache`; `root_prefix`/`root_history` scope model; panel-local insert mode.
- `crates/codegg-tui/src/commands/file_tree.rs`: `handle_panel_key` (line 640) handles `Ctrl+d`/`Ctrl+u` paging, `Esc`, `Shift+Q` leave, `j`/`k`, `l`/`h`, `Enter`, `r` refresh, `i` filter; `handle_panel_insert_key` (around line 740) types the filter and treats `Esc`/`Enter` as leaving insert while keeping the filter.
- `crates/codegg-tui/src/components/dialogs/files.rs`: `FilesDialog` (line 97) keeps `view`/`view_revision`, box-local filter, `TreePanelMode`, scroll, `RowsCache`; `adopt_structure` (line 150); `handle_key` (line 501) has `d`/`u` paging, `r` refresh, `i` filter, `q`/`Q` closing.
- `crates/codegg-tui/src/components/file_tree.rs` and the panels host render tree rows; no synthetic inline-input row or mutation request path exists.

## 4. Invariants that must not regress

- Every filesystem mutation is a daemon request; the TUI performs no `std::fs` create/rename/remove/copy/trash call and does not read directory entries locally.
- A blank name on create or rename cancels and removes the input field; it never creates or deletes anything. `Esc` always cancels without a request.
- Rename and create never overwrite an existing path; the daemon refuses collisions.
- Path containment, symlink refusal, workspace-root and `.git` protection, repository lock, checkout reservation and writer-fence rules apply to every mutation, matching `DocumentCreate`/`DocumentDelete`.
- Authorization is `DirectProject` + `FileModify` and every mutation/undo/redo is audited; no absolute daemon path is returned or displayed.
- Undo/redo is bounded, in-memory, per `(project_id, workspace_id)`, validates current path state, refuses conflicts, and a new mutation clears the redo branch.
- Existing files-panel navigation (`j`/`k`, `h`/`l`, paging, filter, `Shift+Q`, `q`/`Q`), scope-slide behavior, filter preservation and `FileTreeState` request/generation discipline remain intact.
- `space` in the inline input field inserts a text space; it never opens the space menu there.

## 5. Scope

### In scope

- Protocol DTO module for the `WorkspaceFileMutation` family and `WorkspaceFileUndo`/`WorkspaceFileRedo` requests, including the full operation enum defined by ADR-0101 (handlers for M003 operations may land in M003).
- Daemon handlers for `CreateFile`, `CreateDirectory`, `Rename`, plus `WorkspaceFileUndo`/`Redo` for rename entries; the bounded undo/redo journal structure that M003 extends with trash entries.
- Policy descriptors, audit wiring, request dispatch/classification.
- Shared TUI inline-creation/rename interaction layer used by both files-panel surfaces, daemon response handling, listing refresh, error reporting.
- `u`/`Shift+U` undo/redo bindings in the files panel; rebinding the old `r` refresh to a non-conflicting key (`Ctrl+r`) and exposing refresh in the files space menu entry list.
- Tests, docs, and tui-test receipts under `/Users/davidbowman/projects/screenshots/workorder4`.

### Explicitly out of scope

- Duplicate, copy/paste, trash delete, permanent delete and ignore/exclude append (M003 implements their handlers and TUI keys).
- Git change highlighting (M004).
- Undo for creation, duplicate, copy or permanent delete (ADR-0101).
- Durable undo across daemon restart.

## 6. Required production changes

### Core/domain

None beyond authorization descriptors in `crates/codegg-core/src/authorization/policy.rs`.

### Storage and migrations

No durable schema migration. Undo/redo state is in-memory daemon state keyed by `(project_id, workspace_id)` with a fixed bound (32 entries).

### Protocol and DTOs

- New `crates/codegg-protocol/src/workspace_files.rs` (registered in the crate module list) with: `WorkspaceFileMutationRequestDto { project_id, workspace_id, session_id: Option<String>, request_id, operation: WorkspaceFileOperationDto }`, `WorkspaceFileUndoRequestDto`, `WorkspaceFileRedoRequestDto` (each with project/workspace/session/request id), `WorkspaceFileOperationDto` variants per ADR-0101 (`CreateFile`, `CreateDirectory`, `Rename { from, to }`, `Duplicate`, `Copy`, `MoveToTrash`, `DeletePermanent`, `AppendIgnore`), and `WorkspaceFileMutationResultDto { outcome, operation, path: Option<String> (workspace-relative), message: Option<String>, undo_available: bool, redo_available: bool }` with typed outcomes `completed`, `refused`, `not_found`, `already_exists`, `unsupported`.
- Add `CoreRequest::WorkspaceFileMutation { request }`, `WorkspaceFileUndo { request }`, `WorkspaceFileRedo { request }` in `crates/codegg-protocol/src/core.rs`, near `DocumentCreate`/`DocumentDelete`. Derive/implement whatever traits `CoreRequest` requires and keep older-daemon/older-client compatibility additive.

### Runtime and concurrency

- New daemon module (e.g. `src/core/daemon_workspace_files.rs`) owning resolution and execution: resolve workspace from durable project/workspace binding (refuse unknown workspace), validate relative paths with bounded containment helpers (reject absolute, backslash, empty/`.`/`..` components, overlong names, symlink escapes, workspace root and `.git` for rename), acquire the repository lock and re-check checkout reservation/writer fence as `daemon_documents.rs` does, perform the operation on the daemon host, return relative-path results and audit the request through the existing daemon request audit path.
- `CreateFile` creates an empty regular file only when the parent directory exists; `CreateDirectory` creates exactly one directory under the existing selected parent; `Rename` renames within the same parent (new name only; reject path separators/traversal), refuses blank, existing target, root and `.git`. Rename does not follow symlinks (renames the link itself).
- Undo/redo journal owned by daemon state: `Mutex<HashMap<(String, String), UndoJournal>>` or workspace-services equivalent with `UndoEntry { operation: Rename { from, to } | MoveToTrash { original, trash_identity }, ... }`, `undo: Vec<UndoEntry>`, `redo: Vec<UndoEntry>`, depth bound 32. A successful `Rename` pushes an undo entry and clears redo; `Undo` pops and applies the inverse after re-validating paths (refuse if source exists); `Redo` re-applies with the same conflict rules; failures are typed refusals and do not silently corrupt the stack. History clears on workspace removal and daemon restart. M003 adds `MoveToTrash` entries to this same journal.
- Dispatch: wire the three new `CoreRequest` variants in `src/core/daemon.rs` and any classification/family table (`daemon_family.rs`, audit classification) exhaustively.

### Frontend or operator surface

- Shared inline-edit state in `FileTreeState` (e.g. `inline_edit: Option<InlineEdit>` with `kind: NewFile | NewDirectory | Rename`, `parent: String`, `original: Option<String>`, `buffer: String`), plus a revision bump so both surfaces re-render. Both `commands/file_tree.rs::handle_panel_key` and `components/dialogs/files.rs::handle_key` check inline-edit state before normal keys: printable characters (including space) append to the buffer, `Backspace` pops, `Enter` submits a non-blank name and cancels on blank, `Esc` cancels and removes the field. The files-panel filter `Insert`/input field also keeps `space` as text.
- New keys in Normal mode on both surfaces: `d` starts new-directory input under the selected directory (selected directory itself, or selected file's parent, or workspace root/scope when nothing is selected); `n` starts new-file input the same way; `r` starts rename of the selected row (no-op with no selection). The input row renders immediately by the file/folder icon at the insertion point (for rename, in place of the name; for create, as the first child row / under the selected directory), showing a file or directory icon and the editable buffer with cursor.
- Rebinding: move the existing `r` refresh binding to `Ctrl+r` (or another free key) in both surfaces and keep refresh reachable from the files space menu provider so no capability is lost. Update panel key lists/help/hints accordingly.
- Local validation only for feedback (empty, contains `/` or `\`, `.`/`..`); the daemon remains the authority and its refusal is reported. On `Enter` submit a `WorkspaceFileMutation` request through the existing core-client/TuiCommand path with a fresh `request_id`, close the inline field, and on success refresh the listing (`WorkspaceDirectoryList` rebuild for the current scope) and select the new/renamed path when present. On refusal/error show a toast/status naming the path/reason without an absolute daemon path.
- `u` sends `WorkspaceFileUndo`, `Shift+U` sends `WorkspaceFileRedo`; on completion refresh the listing and report refusal (e.g. no history or conflict) through the existing status/toast path. Availability is not inferred locally: the panel shows what the daemon result reports (`undo_available`/`redo_available`).
- Ensure the docked `FilesDialog` and `/files` tree pane share one request/response path rather than duplicating mutation logic; the dialog is a view over `FileTreeState` and should forward keys to the shared handler where the modal host allows it.

### Security and authorization

- Add `OperationDescriptor::new` arms for `WorkspaceFileMutation`, `WorkspaceFileUndo`, `WorkspaceFileRedo` with `ScopeKind::DirectProject` and `Capability::FileModify`; update descriptor coverage tests and any audit guard/manifest that enumerates audited requests.
- Validate no absolute daemon path appears in results/messages; audit records carry operation, project/workspace and relative path only.

### Documentation and static guards

- Update `architecture/tui.md`, `docs/tui.md`, `.opencode/skills/tui/SKILL.md` with files-panel keys (`d`, `n`, `r`, `Ctrl+r`, `u`, `Shift+U`), inline input behavior, and the daemon mutation contract pointer.
- Add a static guard using `scripts/rust_test_scan.py` (never regex) and `scripts/check_tui_dependency_direction.py` conventions if practical, proving the TUI files-panel modules contain no local filesystem mutation calls (`std::fs::create_dir*`, `rename`, `remove_file`, `remove_dir*`, `copy`, `OpenOptions::create*`). Wire it into `scripts/verify.sh::run_guards()` and `.github/workflows/ci.yml` with `--self-test` if added; otherwise add a focused unit test with the same assertion and record why no guard was added. Do not weaken any existing guard.

## 7. Ordered work packages

### Work package A — Protocol DTOs and core request variants

Intent: define the wire contract for the whole mutation family and undo/redo so daemon and TUI can land against one shape.

Required changes: `workspace_files.rs` DTOs, `CoreRequest` variants, serde round-trip tests including older/unknown variant behavior and absence of absolute path fields.

Acceptance evidence: `cargo test -p codegg-protocol` focused tests pass.

### Work package B — Daemon create/rename handlers and undo/redo journal

Intent: implement daemon-executed `CreateFile`, `CreateDirectory`, `Rename`, `Undo`, `Redo` with containment, fencing, audit and bounded in-memory history.

Required changes: `src/core/daemon_workspace_files.rs` (or split modules), lock/reservation/writer-fence integration matching `daemon_documents.rs`, path validation, journal, dispatch wiring, policy descriptors and audit coverage.

Acceptance evidence: daemon tests for create file/dir, rename same-parent, refusal cases (`..`, absolute, symlink escape, `.git`, root, blank, collision), undo/redo round trip and conflict refusal, redo clearing on new mutation, journal bound, no absolute path in result; focused root-package tests and authorization tests pass.

### Work package C — TUI inline interaction layer and daemon wiring

Intent: make `d`/`n`/`r` work in both files-panel surfaces through daemon requests, with inline input by the icon and refresh after success.

Required changes: `FileTreeState` inline-edit state and rendering in `commands/file_tree.rs`/`components/file_tree.rs` and `components/dialogs/files.rs`; key handling and `Ctrl+r` refresh rebinding; request send + response completion + listing refresh + error toast; `u`/`Shift+U`; shared handler so the two surfaces do not diverge.

Acceptance evidence: TUI state/command tests for entering text, `Enter` submit, blank `Enter`/`Esc` cancel with no request, rename never deleting on blank, `space` inserting text in input, selection of created/renamed row, stale completion dropped; focused TUI tests pass.

### Work package D — Tests, guard, documentation and tui-test receipts

Intent: prove the behavior end to end and keep contracts documented.

Required changes: finish tests listed in §10; add/adjust the no-local-filesystem-mutation check; update docs/skill with dated source verification; drive the real TUI with tui-test for `d`, `n`, `r`, blank cancel, `u`/`Shift+U` and save frames/receipt under `/Users/davidbowman/projects/screenshots/workorder4`.

Acceptance evidence: focused tests, guard, `scripts/verify.sh quick`, docs and tui-test receipts.

## 8. Failure, cancellation, restart, and contention semantics

- Stale mutation/undo completions are dropped by request id/generation and never alter a different workspace's state; a listing refresh issued after the mutation is the only state adopted.
- A failed or refused mutation leaves the filesystem unchanged and the listing in place; the inline field closes on submit and the refusal is reported. Blank/`Esc` cancellation issues no request.
- Undo/redo entries are validated against current state; a path recreated or removed externally refuses rather than overwriting. Concurrent mutations serialize under the daemon repository lock.
- Daemon restart clears undo/redo history; the TUI does not claim availability locally and reports the daemon's refusal.

## 9. Compatibility and migration

- Additive protocol variants. Older daemons answer unknown/unsupported requests; the TUI reports the refusal and never falls back to local filesystem calls.
- Existing `DocumentCreate`/`DocumentDelete` semantics and authorization are unchanged; no config key is added; no storage migration.
- The `r` key changes from refresh to rename; `Ctrl+r` keeps refresh reachable and docs/help are updated in the same change.

## 10. Required tests

### Focused unit tests

- Protocol serde round trips for each operation and result outcome; unknown-variant rejection; no absolute path fields.
- Daemon path validation and operation tests: create file, create directory, non-recursive parent refusal, existing target refusal, rename same parent, rename refuses separator/traversal/blank/root/`.git`/symlink escape, collision refusal, success audit record.
- Undo/redo journal: rename undo/redo, conflict refusal, bound eviction, redo cleared by new mutation, history cleared on workspace removal/restart.
- TUI: inline state transitions, key routing precedence (inline input before filter/commands, `space` as text), request emission, response handling, listing refresh, toast on refusal.

### Integration tests

- Files-panel command tests on both surfaces (`FileTreeState` pane path and `FilesDialog`) for `d`/`n`/`r`/`u`/`Shift+U`; TUI render tests for the inline input row by the icon and its removal on cancel.
- Root-package daemon request tests driving `CoreRequest::WorkspaceFileMutation`/`Undo`/`Redo` through the daemon request handler.

### Restart and recovery tests

- Fresh daemon journal is empty and undo refuses; existing files created/renamed on disk remain.

### Contention and cancellation tests

- Two clients/requests conflicting on the same target: one completes, the other refuses without overwrite. Stale response with older request id does not update the panel. Cancel before `Enter` sends nothing.

### Security and negative tests

- Absolute path, `..`, backslash, symlink escape, `.git` target, workspace root target, overlong component: all refused with no filesystem change. Authorization descriptor coverage and audit tests include the three new requests. Static check proves no TUI local filesystem mutation call.

### Migration and compatibility tests

- Older-daemon/unknown-variant refusal path in TUI leaves state unchanged and reports the refusal; `DocumentCreate`/`DocumentDelete` tests unchanged.

## 11. Required verification commands

```bash
cargo test -p codegg-protocol
cargo test -p codegg-core -- authorization
cargo test -p codegg-tui --lib -- files
cargo test -p codegg-tui --test tui_render
cargo test --lib -- workspace_file
python3 scripts/check_first_party_skills.py
cargo fmt --all -- --check
scripts/verify.sh quick
```

Focused tests only; never run `scripts/verify.sh full` or push. If a guard is added or changed, run its `--self-test` and the full quick guard tier.

## 12. Documentation updates

- `architecture/tui.md`: files-panel inline editing keys, shared interaction layer, refresh rebinding.
- `docs/tui.md`: user-facing files-panel keys and undo/redo scope/limits.
- `.opencode/skills/tui/SKILL.md`: module map and pointers.
- `plans/adrs/ADR-0101-...md` acceptance status and roadmap/registry status when promoted.

## 13. Acceptance criteria

- `d`, `n` and `r` edit inline by the file icon; `Enter` applies non-blank names; `Esc` and blank `Enter` cancel and remove the field; blank rename never deletes.
- New file, new directory and rename execute through daemon requests with containment, fencing, authorization and audit; TUI has no local filesystem mutation.
- `u` undoes and `Shift+U` redoes rename operations through the daemon's bounded journal with conflict refusals.
- Both files-panel surfaces expose the same behavior; listing refreshes to show the result.
- tui-test proves create file, create directory, rename, cancel and undo/redo live.

## 14. Stop conditions

- An unresolved decision changes mutation ownership or undo lifetime.
- The daemon's workspace resolution or writer-fence integration cannot be reused without weakening containment/fencing.
- A required operation would need a durable schema or a TUI-local filesystem call.
- Scope expands into M003/M004 features.

## 15. Closure evidence required

- Commits for work packages A–D.
- Focused test output and counts, guard output, `scripts/verify.sh quick` result.
- tui-test receipts under `/Users/davidbowman/projects/screenshots/workorder4` showing `d`/`n`/`r`, cancel, undo/redo and the resulting file tree.
- Closure record `plans/closure/tui-contextual-space-and-workspace-files/002-status.md`.

## 16. Handoff notes

- Reuse the `daemon_documents.rs` lock/reservation sequence; do not invent a second fencing path.
- `handle_panel_key` currently runs `Ctrl+d`/`Ctrl+u` paging before character arms; inline-edit interception must come first so typed characters and `Enter`/`Esc` never reach navigation or filter handlers.
- `FilesDialog` holds a box-local filter and mode; the shared inline state should live in `FileTreeState` so both surfaces render and submit identically.
- Commit locally; do not push; do not run `scripts/verify.sh full`.

## Source verification

Checked 2026-12-18 against baseline `a44582b7e`: protocol requests in `crates/codegg-protocol/src/core.rs`/`document.rs`; daemon document create/delete and containment in `src/core/daemon_documents.rs` and `src/lsp/mutation.rs`; policy descriptors in `crates/codegg-core/src/authorization/policy.rs`; files-panel state and key handlers in `crates/codegg-tui/src/app/state/file_tree.rs`, `commands/file_tree.rs`, `components/dialogs/files.rs`.
