# TUI contextual space menu and workspace files Milestone 003 — Workspace files duplicate, copy, paste, delete and space submenus

Status: closed

Closure record:

- `plans/closure/tui-contextual-space-and-workspace-files/003-status.md`

Repository baseline: `a44582b7e` (branch `feat/auto-20261217-8ab62ae2`)

Source roadmap:

- `plans/subsystems/tui-contextual-space-and-workspace-files-roadmap.md` (M003)

Long-term requirements:

- `plans/000-long-term-specification.md#9-project-repository-workspace-and-worktree-model`
- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/000-long-term-specification.md#29-system-invariants` (2, 3, 7, 8, 24)
- `plans/001-terminology-and-domain-model.md#5-project-and-source-control-terms`

Applicable ADRs:

- `plans/adrs/ADR-0101-daemon-owned-workspace-file-mutations.md`
- `plans/adrs/ADR-0100-contextual-space-menu-replaces-composer-hint-row.md`

Primary class: capability

## 1. Objective

The files panel gains duplicate (`Shift+D`), copy name plus mark-for-paste (`Shift+C`), paste into the selected directory (`Shift+P`), recoverable move-to-trash (`Delete`, confirmed, undoable) and permanent delete (`Shift+Delete`, confirmed with unrecoverable wording, never undoable), all executed by the daemon. The files panel's space menu opens nested `p` (path copy: `f` full, `r` relative) and `g` (git: `i` add to `.gitignore`, `e` add to `.git/info/exclude`) submenus through M001's shared menu provider.

## 2. Why this milestone is ready

M002 has landed the protocol family, daemon mutation module, journal and shared files-panel interaction layer, and M001 has landed the shared menu provider with nested-path support. ADR-0101 already defines the operation semantics, naming rules, trash adapter and journal entries this milestone implements.

## 3. Current implementation evidence

At baseline `a44582b7e`, no daemon request exists for duplicate, copy, trash, permanent delete or ignore/exclude append. `crates/codegg-protocol/src/core.rs` has only `DocumentCreate`/`DocumentDelete`; `src/core/daemon_documents.rs` handles them; `crates/codegg-tui/src/commands/file_tree.rs` and `components/dialogs/files.rs` have navigation/filter/refresh keys only. The TUI copies to the system clipboard through `arboard` under `#[cfg(feature = "arboard")]` (for example `crate::app::input::TuiMsg::RunCopyId` handling around line 1380 of `app/input.rs`), which this milestone reuses for path/name copy; the `arboard` feature is default. Confirmation dialogs use `components/dialogs/confirm.rs::ConfirmDialog` (`TuiMsg::ConfirmResult`).

M002 supplies: `crates/codegg-protocol/src/workspace_files.rs` operation DTOs and request variants; the daemon mutation module, undo/redo journal with rename entries, policy descriptors and audit wiring; inline-edit state and shared files-panel key handling; `Ctrl+r` refresh and files space-menu provider entries.

## 4. Invariants that must not regress

- Every mutation is daemon-executed; TUI performs no local filesystem mutation and no local path resolution against the filesystem.
- `Shift+P` with no prior `Shift+C` in the current panel/session is a no-op with no request.
- Same-directory copy+paste behaves exactly as duplicate (free ` copy` suffix rule); cross-directory paste uses the original name and refuses an existing target rather than overwriting.
- `Delete` confirmation: only a confirmed action sends `MoveToTrash`; `Shift+Delete` confirmation mentions the action is not recoverable and only a confirmed action sends `DeletePermanent`; permanent delete never enters undo/redo history.
- A failed trash operation leaves the source intact; unsupported-platform trash refuses instead of permanently deleting.
- Undo of a trash delete restores from the recorded trash identity only when the original path is free; conflicts refuse. A new mutation clears redo.
- `.git/info/exclude` is resolved by the daemon from its repository binding (including linked-worktree gitdirs); the client never sends a path. `.gitignore` gets one deduplicated line with trailing newline; directories get a trailing `/`.
- Space submenu keys are contextual to the files panel and follow M001's shared menu rendering/toggle/panel-switch rules; typed input fields keep `space` as text.

## 5. Scope

### In scope

- Daemon operations `Duplicate`, `Copy`, `MoveToTrash`, `DeletePermanent`, `AppendIgnore` with bounded, symlink-safe execution and the platform trash adapter (macOS/Linux supported; explicit refusal elsewhere).
- Undo/redo journal extension: `MoveToTrash` entries with restore identity; undo restores; redo re-trashes; conflict refusals; redo clearing.
- TUI keys `Shift+D`, `Shift+C`, `Shift+P`, `Delete`, `Shift+Delete` on both files-panel surfaces, clipboard copy of the selected name, in-panel paste marker state, confirmation dialogs, listing refresh and error toasts.
- Files-panel space menu nested submenus `p` → `f`/`r` and `g` → `i`/`e`.
- Tests, documentation and tui-test receipts under `/Users/davidbowman/projects/screenshots/workorder4`.

### Explicitly out of scope

- Duplicate/copy/undo of ignore edits, duplicate or copy (ADR-0101 defers undo for these).
- Durable undo across daemon restart.
- Git change highlighting (M004), git staging/commit.
- New panel chrome or a frontend-side file walker.

## 6. Required production changes

### Core/domain

None beyond the M002 authorization descriptors (already cover all operation variants of the family).

### Storage and migrations

None durable. Trash restore identities live only in the in-memory undo journal.

### Protocol and DTOs

The M002 DTO module already carries the operation variants. Confirm/extend result fields needed by this milestone (e.g. destination relative path for duplicate/copy, undo availability after trash) without absolute daemon paths, with serde-compatible additive defaults.

### Runtime and concurrency

- Extend the daemon workspace-file module with:
  - `Duplicate { from }`: copy in same parent using the free-suffix rule from ADR-0101 (files insert ` copy` before the final extension; leading-dot-only file becomes `.foo copy`; directories append ` copy`; collisions advance ` copy 2`, ` copy 3`, ...). Refuse workspace root/`.git`; do not follow symlinks inside the copied tree beyond copying links as links (never traverse).
  - `Copy { from, into_directory }`: if destination directory equals source parent, delegate to duplicate semantics; otherwise copy under the original name and refuse on collision. Stage under a temporary sibling name and rename into place; remove staging on any failure and leave the source intact. Bound tree size/entry count with the daemon's existing limits and report bounded refusal rather than partial silent result.
  - `MoveToTrash { relative_path }`: call a daemon platform trash adapter; record trash identity in the undo entry. Refuse workspace root, `.git` metadata, symlink escape, and unsupported platforms (never fall back to permanent delete). On macOS move to the volume trash or `~/.Trash` with collision-free name; on Linux use freedesktop `$XDG_DATA_HOME/Trash` with `.trashinfo`. Make the trash root/backend injectable for tests so tests never touch the real user trash.
  - `Restore from trash` for undo: move the recorded trash entry back to the original path only if it is free; refuse if the trash entry is gone. Redo re-applies trash move with the same collision rules.
  - `DeletePermanent { relative_path }`: remove file or directory tree irreversibly; refuse workspace root and `.git`; remove symlinks as links and never traverse them; never records undo/redo.
  - `AppendIgnore { relative_path, target: GitIgnore | GitInfoExclude }`: append the selected path to root `.gitignore` or the daemon-resolved gitdir `info/exclude`; normalize separators, add trailing `/` for directories (selected row kind is passed or resolved daemon-side from filesystem metadata), deduplicate an exact existing line, ensure a trailing newline, create the file if absent (and `.git/info` dir if needed), and stay inside the repository metadata boundary. Resolve the gitdir via the daemon's repository binding/`egggit` so linked worktrees write the shared/common gitdir's `info/exclude` as git does.
- All operations reuse the M002 workspace resolution, repository lock, checkout reservation/writer fence, containment validation and audit. Trash/copy operations that inspect filesystem metadata do so daemon-side.
- Journal: extend `UndoEntry` with `MoveToTrash { original, trash_identity }`; `Undo` restores, `Redo` re-trashes; any new successful mutation clears redo; depth bound unchanged; restart/workspace removal clears.

### Frontend or operator surface

- New files-panel key handling on the shared interaction layer:
  - `Shift+D`: requires a selected non-root row; send `Duplicate { from }`; on success refresh listing and select the new ` copy` path.
  - `Shift+C`: requires a selected non-root row; write the selected file/directory **name** (basename, not path) to the system clipboard using the existing `arboard` helper path, and record the selected workspace-relative path as the panel's paste source. Show a brief status/confirmation that the name was copied and the item marked for paste. Copy failure (no clipboard feature/unavailable) shows an informational toast with the name rather than pretending it copied, while still recording the paste source? Decide and document: record paste source only when the key action runs; clipboard failure is reported and the paste marker still records the item because copy-for-paste is independent of clipboard availability (state this in tests).
  - `Shift+P`: if no paste source recorded, no-op (no request, no toast needed or a quiet status); otherwise resolve target directory from the selected row (selected directory = itself; selected file = its parent; no selection = workspace root/current scope root) and send `Copy { from: paste_source, into_directory: target }`; same-parent resolution produces the ` copy` suffix through the daemon's duplicate semantics. On success refresh listing and select the produced path; keep or clear the paste source as documented (keep source so repeated pastes work, matching clipboard semantics). Clear paste source when workspace/project changes.
  - `Delete`: open `ConfirmDialog` naming the selected path and that it moves to the system trash (recoverable with undo). On confirm send `MoveToTrash`; on cancel send nothing. On success refresh listing and report that undo is available; on unsupported adapter/refusal show the typed refusal.
  - `Shift+Delete`: open `ConfirmDialog` whose message explicitly says this action is **not recoverable** and cannot be undone. On confirm send `DeletePermanent`; on cancel send nothing. Never pushes undo; after success refresh listing.
- Key handling shared by the `/files` tree pane and docked `FilesDialog`; confirmation dialogs use the existing `Dialog::Confirm` route (`components/dialogs/confirm.rs`) with a pending-operation payload so a stale confirmation cannot target a changed selection (validate selection/workspace at confirm time).
- Space menu provider for the files panel gains nested entries: top-level `p` opens a path submenu with `f` (copy full path) and `r` (copy relative path); top-level `g` opens a git submenu with `i` (add to `.gitignore`) and `e` (add to `.git/info/exclude`). Submenus render/navigate through M001's shared menu model like the editor's `q` submenu; `Esc` backs out/closes per M001; panel switch while open recomputes entries. Actions require a selected non-root row (disabled entry otherwise).
- Full path copy: compose from the frontend's bound workspace root display path plus the selected workspace-relative path; if the frontend has no bound workspace root (e.g. remote/unbound surface), the full-path entry is disabled and relative path copy remains available rather than guessing a daemon path. Relative path copies the workspace-relative path with `/` separators. Clipboard writes are presentation only, not filesystem operations.
- `AppendIgnore` actions: on success refresh the change/listing state as needed and show a status naming the target file; refusal reported. No local read/write of `.gitignore` or `info/exclude` in the TUI.

### Security and authorization

- All five operations are covered by the M002 `DirectProject` + `FileModify` descriptor and audited; confirm they are exercised by descriptor/audit tests.
- Trash and permanent delete refuse workspace root, `.git` metadata and symlink escapes; recursive copy verifies containment for every created path and never follows symlinks out of the workspace.
- Ignore/exclude writes are confined to the workspace-root `.gitignore` and the daemon-resolved gitdir `info/exclude`; no client path input is trusted for the exclude location.

### Documentation and static guards

- Update `architecture/tui.md`, `docs/tui.md`, `.opencode/skills/tui/SKILL.md` with new keys, confirmation semantics, space submenus, paste marker behavior and trash/undo lifetime.
- Extend the M002 TUI-no-local-filesystem check to cover the new operations (`copy`, `remove_dir_all`, ignore-file writes) and keep it wired/self-tested.

## 7. Ordered work packages

### Work package A — Daemon duplicate, copy, trash, permanent delete and ignore append

Intent: implement and test all remaining mutation operations plus the platform trash adapter and journal trash/restore entries.

Required changes: daemon module handlers, injectable trash adapter (macOS/Linux; explicit unsupported elsewhere), copy staging and cleanup, free-suffix naming, ignore/exclude resolution, journal extension, dispatch already wired in M002.

Acceptance evidence: daemon tests for suffix rules/collisions, copy into same vs other directory, staging cleanup on injected failure, trash round trip via fake adapter, trash restore conflict refusal, permanent delete never undoable, ignore append dedupe/newline/trailing slash, worktree gitdir resolution, containment/root/`.git`/symlink refusals; focused root-package tests pass.

### Work package B — TUI keys, clipboard, paste marker and confirmations

Intent: expose duplicate/copy/paste/trash/permanent delete on both files-panel surfaces with confirmations and undo integration.

Required changes: key handling and state (paste source, pending confirmation payload), clipboard helper, `ConfirmDialog` flows, request send/completion/refresh/error display, selection of produced path; shared between tree pane and docked box.

Acceptance evidence: TUI state/command tests for each key (`Shift+D`, `Shift+C` copies name and marks source, `Shift+P` no-op without source, same-dir paste produces ` copy`, cross-dir original name, collision refusal, Delete confirm/cancel, Shift+Delete wording and no-undo, stale confirm ignored), render tests for dialogs; focused TUI tests pass.

### Work package C — Files space menu nested submenus

Intent: add `p`/`g` nested menus and their copy/ignore actions through M001's provider.

Required changes: provider entries and nested path handling, file-tree leaf dispatch for `f`/`r`/`i`/`e`, full-path resolution and disabled state, clipboard/daemon effects, tests for submenu navigation (`p` then `f`, `Esc` back, panel switch while open).

Acceptance evidence: dispatch/render tests for submenu open/close and each leaf action, plus action tests for clipboard target strings and daemon ignore request emission.

### Work package D — Tests, tui-test receipts, documentation

Intent: prove live operation and keep docs/contracts current.

Required changes: finish §10 tests; docs/skill updates with dated source verification; tui-test script and stored frames/receipts under `/Users/davidbowman/projects/screenshots/workorder4` covering duplicate, copy/paste, trash delete + undo, permanent delete confirmation, `p`/`g` submenu copies and ignore/exclude additions.

Acceptance evidence: focused tests, guard, `scripts/verify.sh quick`, receipts and docs.

## 8. Failure, cancellation, restart, and contention semantics

- A failed copy/trash leaves source intact and cleans staging; refusals report typed outcomes. Confirmation cancel sends no request.
- Stale confirmations/undo completions are validated against current selection/workspace/request id; a changed selection or workspace drops the pending action.
- Paste source is transient UI state cleared on workspace/project change and app restart; no persistence. Trash restore identity lives only in the daemon's in-memory journal, so daemon restart clears undo and the item stays in the OS trash.
- Concurrent mutations serialize under the repository lock; collisions refuse except where the free-suffix rule applies.

## 9. Compatibility and migration

- Additive protocol only (largely defined in M002); no storage/config migration.
- Unsupported-platform trash returns `unsupported` and UI explains that recoverable delete is unavailable on this host; it never degrades to permanent delete.
- Existing `r` refresh already moved to `Ctrl+r` in M002; new keys are additions to the files-panel normal key set and documented in help/hints.

## 10. Required tests

### Focused unit tests

- Duplicate naming: `foo.txt` → `foo copy.txt`, `foo copy.txt` → `foo copy 2.txt`? Verify the exact free-suffix progression from ADR-0101 (` copy`, ` copy 2`, ...), `.env` → `.env copy`, directories `dir` → `dir copy`; collision progression; refuse root/`.git`.
- Copy same-parent delegates to duplicate; cross-dir original name; collision refuses; staging sibling cleaned on failure; symlink handling.
- Trash adapter fake: move/restore round trip, collision-free trash name, missing trash entry restore refusal, original path occupied restore refusal, unsupported platform refusal leaves file.
- Permanent delete: file, directory tree, symlink not followed, root/`.git` refusal, journal untouched.
- AppendIgnore: `.gitignore` create/append/dedupe/newline/dir slash; `info/exclude` resolved for normal repo and linked worktree; refusal on invalid target path.
- Journal: trash undo/redo, redo cleared by new mutation, bound eviction; permanent delete absent.
- TUI paste-source/confirmation state and key dispatch; space submenu path state and leaf actions.

### Integration tests

- Both files-panel surfaces through the shared handler; daemon request round trips for the five operations and undo/redo; render tests for confirm dialogs and space submenu box.

### Restart and recovery tests

- Fresh daemon has empty journal; trash item remains in fake trash; undo refuses.

### Contention and cancellation tests

- Stale confirmation for a replaced selection does not act on the new selection; two concurrent copies to same target: one succeeds, one refuses; cancel paths send no request.

### Security and negative tests

- Symlink escape during recursive copy/delete, `.git` target, workspace root, absolute/`..` paths, client-supplied exclude paths, over-bound tree refusal; audit/descriptor coverage.

### Migration and compatibility tests

- Older daemon unknown-operation refusal reported without local fallback; no serde break in existing GitRead/Document DTOs.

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

Never run `scripts/verify.sh full` and never push; focused tests first, then `scripts/verify.sh quick`.

## 12. Documentation updates

- `architecture/tui.md`: new files-panel keys, submenu provider entries, confirmation routes, paste marker lifetime.
- `docs/tui.md`: user-facing keys and undo/trash/permanent-delete semantics.
- `.opencode/skills/tui/SKILL.md`: module map and pointers.
- `plans/adrs/ADR-0101-...md` acceptance and roadmap/registry status on promotion.

## 13. Acceptance criteria

- `Shift+D`, `Shift+C`, `Shift+P`, `Delete` and `Shift+Delete` work from both files-panel surfaces with the specified semantics and confirmations.
- Copy/paste naming and same-directory duplicate behavior match ADR-0101; paste without prior copy is a no-op.
- Trash delete is recoverable and undoable; permanent delete confirms unrecoverability and is never undoable.
- Space menu `p`/`g` submenus copy full/relative paths and append to `.gitignore`/`.git/info/exclude`; all operations daemon-executed.
- tui-test proves the features live with stored receipts.

## 14. Stop conditions

- Trash cannot be implemented on the host platform without a permanent-delete fallback; return explicit unsupported and record it rather than improvising.
- Any operation requires TUI-local filesystem access or a second path-containment implementation.
- A journal/undo requirement would need durable storage not authorized by ADR-0101.
- Scope expands into M004 git highlighting or git staging/commit.

## 15. Closure evidence required

- Commits for work packages A–D.
- Focused test outputs, guard output, `scripts/verify.sh quick` result.
- tui-test receipts and frames under `/Users/davidbowman/projects/screenshots/workorder4`.
- Closure record `plans/closure/tui-contextual-space-and-workspace-files/003-status.md`.

## 16. Handoff notes

- Clipboard writes use `arboard` behind the default feature; keep the non-`arboard` fallback path compiling and tested like existing `RunCopyId` handling.
- Reuse `ConfirmDialog`/`Dialog::Confirm`; add a typed pending operation payload rather than parsing a message string when the result returns.
- Do not touch the editor's `space p`/`space g` meanings; files-panel submenus act only when the files panel is the menu source.
- Never run `scripts/verify.sh full`; commit locally and do not push.

## Source verification

Checked 2026-12-18 against baseline `a44582b7e`: protocol/daemon absence of these operations in `crates/codegg-protocol/src/core.rs` and `src/core/daemon_documents.rs`; files-panel key handlers in `commands/file_tree.rs` and `components/dialogs/files.rs`; clipboard path in `app/input.rs`; confirmation dialog in `components/dialogs/confirm.rs`.
