# ADR-0101: Daemon-owned workspace file mutations and undo history

Status: proposed

Date: 2026-12-18

Decision owners: project maintainers

Related specification sections:

- `plans/000-long-term-specification.md#9-project-repository-workspace-and-worktree-model`
- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/000-long-term-specification.md#29-system-invariants` (2, 3, 7, 8, 24)
- `plans/001-terminology-and-domain-model.md#5-project-and-source-control-terms`

Affected subsystem roadmaps:

- `plans/subsystems/tui-contextual-space-and-workspace-files-roadmap.md`

## Context

Workorder 4 adds file and directory creation, rename, duplicate, copy/paste, recoverable delete to the system trash, permanent delete, and git-ignore/exclude edits to the files panel. The workorder requires that all file operations are daemon-executed: the TUI is the interface and the daemon owns the business logic.

The existing daemon already owns directory listing (`WorkspaceDirectoryList`, ADR-0022), file content attach/create/delete (`DocumentCreate`, `DocumentDelete` in `src/core/daemon_documents.rs`), and bounded path helpers (`src/lsp/mutation.rs::checked_workspace_file_create`/`checked_workspace_file_delete`). `DocumentCreate` creates and attaches a document and `DocumentDelete` only removes one file; neither can create a directory, rename, copy a subtree, move to trash, or record undo history. The existing handlers hold the repository lock, re-check checkout reservation/writer fencing (`recheck_checkout_reservation`), apply `OperationDescriptor` authorization (`direct_project` + `FileModify`), and audit through the daemon's request path.

The TUI currently has no local filesystem fallback for the panel listing and must not gain one. Adding TUI-side `std::fs` calls would break remote/daemon authority, containment, audit and writer-fence guarantees.

## Decision drivers

- One daemon authority for every workspace mutation, usable by any future frontend.
- Resource modification must stay inside the workspace root and honor symlink, hostile metadata, checkout reservation and writer-fence rules.
- Recoverable delete must be genuinely recoverable through the OS trash and undo must restore the original path; permanent delete must be explicit and irreversible.
- Blank or invalid names must never delete or rename anything.
- Undo/redo must not become a durable, unbounded second database and must be honest about restart lifetime.

## Considered options

### Option A — One daemon workspace-file mutation family with bounded in-memory undo and a platform trash adapter

Add a typed `WorkspaceFileMutation` request family covering create file/directory, rename, duplicate, copy, move-to-trash, permanent delete and ignore/exclude append; add `WorkspaceFileUndo` and `WorkspaceFileRedo`. All run in the daemon under the existing workspace lock/reservation/containment/authorization/audit pattern. A daemon-owned platform trash adapter moves entries to the system trash and records the restore identity; the daemon keeps a bounded per-workspace undo/redo stack for rename and trash-delete entries.

*Benefits.* Matches the workorder and existing `DocumentCreate`/`DocumentDelete` ownership; one request path for all mutating panel operations; undo works across frontends; tests can drive the daemon directly and through the TUI.

*Costs.* New protocol DTOs and handlers; platform trash code for macOS/Linux with explicit refusal elsewhere; in-memory undo is lost on daemon restart.

*Failure modes.* A failed copy can leave a partial tree unless staged and cleaned; a trash adapter failure must leave the source intact; stale undo entries could target a path recreated by someone else unless the undo entry validates source identity.

### Option B — TUI performs local filesystem operations and asks the daemon only to re-list

*Benefits.* Smallest daemon diff.

*Costs and failure modes.* Violates the workorder's daemon-executed rule and breaks remote/TUI attachment authority, containment, writer fencing and audit. It also creates two path-containment implementations. Rejected.

### Option C — Only extend `DocumentCreate`/`DocumentDelete` and keep undo in TUI memory

*Benefits.* Reuses existing requests without new daemon surface.

*Costs and failure modes.* Cannot create directories, rename, copy trees or trash; TUI-local undo loses the operation's inverse as soon as another frontend acts and cannot enforce daemon-side conflicts. Rejected.

## Decision

**Option A is selected.** The contract is:

1. **Request family and scope.** A new DTO module (in `crates/codegg-protocol`, e.g. `workspace_files.rs`) defines `WorkspaceFileMutationRequestDto { project_id, workspace_id, session_id: Option<String>, request_id, operation: WorkspaceFileOperationDto }` and `WorkspaceFileUndoRequestDto`/`RedoRequestDto`. `WorkspaceFileOperationDto` has:
   - `CreateFile { relative_path }` — creates an empty regular file; refuses if any component is missing except the final name, if the target exists, or if the path is invalid; never overwrites.
   - `CreateDirectory { relative_path }` — creates one directory under the selected existing parent; refuses if it exists; never recursive-create missing parents unless the panel supplies them.
   - `Rename { from, to }` — renames within the same parent directory (the panel sends a single new name; the daemon rejects a path separator or traversal); refuses a blank/invalid name, an existing target, the workspace root, or `.git` metadata; does not follow symlinks.
   - `Duplicate { from }` — creates a copy of a file or directory in the same parent using the free-suffix naming rule: files insert ` copy` before the final extension (`foo.txt` -> `foo copy.txt`, a leading-dot file without another dot -> `.foo copy`), directories append ` copy`; collisions advance ` copy 2`, ` copy 3`, ...; never overwrites.
   - `Copy { from, into_directory }` — copies a file or directory into a selected directory. If the destination directory is the source's parent, it behaves as `Duplicate` (with the ` copy` suffix); otherwise it uses the original name and, on a name collision, refuses rather than overwriting. (The panel resolves the selected row to its directory target: a selected directory is the target; a selected file uses its parent; no selection uses the workspace root.) Copies are staged under a temporary sibling name and renamed into place; a failed copy removes the staging path and leaves the source intact.
   - `MoveToTrash { relative_path }` — moves the file or directory to the system trash through the daemon platform adapter; returns an undo entry; refuses the workspace root and `.git` metadata and refuses when the platform adapter is unavailable (never falls back to permanent delete).
   - `DeletePermanent { relative_path }` — removes a file or directory tree irreversibly; allowed only after the TUI's explicit confirmation; never recorded in undo history; refuses workspace root and `.git` metadata; symlinks are removed as links and never traversed.
   - `AppendIgnore { relative_path, target: GitIgnore | GitInfoExclude }` — appends the entry for the selected path to the workspace-root `.gitignore` or to the daemon-resolved git directory's `info/exclude`; deduplicates an existing exact line; ensures a trailing newline; for directories writes a trailing `/`; resolves `info/exclude` from the daemon's repository binding (including linked-worktree gitdirs), never from a client-supplied absolute path.
2. **Daemon execution.** Each mutation resolves the workspace from the daemon's durable project/workspace binding, validates every relative path with the existing bounded containment helpers (no absolute path, backslash, `.`/`..`, empty component, overlong component, symlink escape), acquires the same repository lock and re-checks checkout reservation/writer fence as `DocumentCreate`/`DocumentDelete`, and performs the filesystem work on the daemon host. The existing `DocumentCreate`/`DocumentDelete` remain for document-attachment flows; the new family does not attach a document or grant a writer lease.
3. **Authorization and audit.** Each request is classified `ScopeKind::DirectProject` with `Capability::FileModify` in `crates/codegg-core/src/authorization/policy.rs`, is audited through the existing daemon request audit path, and returns a typed result with `outcome` (`completed`, `refused`, `not_found`, `already_exists`, `unsupported`) and a bounded message; no absolute daemon path is returned. `WorkspaceFileUndo`/`Redo` carry the same scope/capability and are audited.
4. **Undo/redo history.** The daemon keeps one bounded (fixed small depth, e.g. 32) in-memory undo/redo stack per `(project_id, workspace_id)`, owned by the workspace services/daemon state. Only successful `Rename` and `MoveToTrash` operations push an undo entry; `CreateFile`, `CreateDirectory`, `Duplicate`, `Copy`, `DeletePermanent`, and `AppendIgnore` do not. `WorkspaceFileUndo` pops the latest entry and applies its inverse: rename moves `to` back to `from` (refusing if `from` exists); trash delete restores the trashed item from its recorded trash identity to its original path (refusing if the path now exists). `WorkspaceFileRedo` re-applies the operation with the same conflict rules. Any new mutation clears the redo branch. Each undo/redo entry validates the workspace identity and current path state; a missing/conflicting target is refused and reported, never forced. History is cleared on daemon restart and on workspace removal; the UI states undo/redo availability from the daemon's answer, not local inference.
5. **Trash adapter.** A daemon module implements system-trash placement per platform. On macOS it moves the entry to the user's Trash (the volume trash when the workspace is on another volume, else `~/.Trash`) with a collision-free name and records the resulting location; on Linux it follows the freedesktop trash layout under `$XDG_DATA_HOME/Trash` with a `.trashinfo` record. On platforms without an adapter (including current Windows without the shell API feature) `MoveToTrash` returns `unsupported` and leaves the file untouched. Restoring uses the recorded location; if the trash entry was removed externally, undo refuses. Tests use an injectable trash root/fake adapter so the suite never moves real user files.
6. **Frontend boundary.** The TUI's files panel sends requests and renders results/errors; it performs no `read_dir`, `create_dir`, `rename`, `remove_file`, `copy`, or trash call. Copy-to-clipboard of a path or name is a TUI clipboard action on a daemon-provided relative path; clipboard content is not a filesystem operation.

## Consequences

### Positive

- Every files-panel mutation has one daemon authority with existing security, fencing and audit behavior.
- Undo/redo is consistent across frontends and testable at the daemon boundary.
- Trash deletion is genuinely recoverable; permanent delete is visibly different and never undoable.

### Negative

- New wire DTOs and daemon handlers; `check_audit_*`/authorization guards must be updated with the new descriptors.
- Undo history does not survive daemon restart; tests and UI copy must not imply it does.
- Windows trash refuses until a shell-API adapter is added; this is explicit rather than a silent permanent delete.

### Neutral or deferred

- Undo for create/duplicate/copy/ignore is deferred; only rename and trash delete enter the history per the workorder's name-change rule and recoverable-delete rule.
- Durable undo across restart is deferred; it would need a storage design and is not required by this workorder.

## Compatibility and migration

- Additive protocol only; no storage schema migration. Unknown request variants on older daemons return `Unsupported`/typed refusal and clients do not fall back locally.
- Existing `DocumentCreate`/`DocumentDelete` behavior and their authorization stay unchanged.
- No configuration key is added.

## Security and reliability implications

- Path containment, symlink refusal, `.git`/root protection, checkout reservation and writer fencing are mandatory on every mutation; a missing check is a stop condition.
- Recursive copy/delete work is bounded by the daemon's existing entry/byte limits and must not follow symlinks; a bound refusal is reported rather than a partial silent result.
- Audit records name operation, project/workspace and relative path, never file contents or absolute daemon paths.
- Trash restore never overwrites an existing path; conflicts refuse.

## Verification

- Protocol round-trip tests for each operation and undo/redo result, including unknown-variant/legacy decoding.
- Authorization descriptor coverage tests and audit-coverage guards for every new request variant.
- Daemon tests for containment refusals (`..`, absolute, symlink escape, `.git`, workspace root), blank-name refusal, no-overwrite on rename/create/copy, copy staging cleanup, trash round-trip through a fake adapter, undo/redo conflict refusal, and permanent delete not entering undo history.
- A guard/test proving the TUI files panel contains no local filesystem mutation call.
- tui-test receipts for create/rename/undo/redo, duplicate/copy/paste, trash undo, permanent delete confirmation, and path/git submenu operations.

## Supersession

None.