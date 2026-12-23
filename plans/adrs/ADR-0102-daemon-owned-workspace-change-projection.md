# ADR-0102: Daemon-owned workspace change projection

Status: accepted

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

Workorder 4 Goal 4 requires the files panel to highlight files and their containing directories that have uncommitted changes, and requires an opened file to highlight its changed line numbers, using the same highlight colour. The business logic must stay daemon-owned and reuse the existing git/diff tracking; the TUI only displays the result.

Today the daemon exposes `CoreRequest::GitRead` (`crates/codegg-protocol/src/git.rs`, handled by `src/core/daemon_reads.rs::git_read_facts`). `GitReadOperationDto::Diff` returns `GitDiffSummaryDto`: counts, truncation and `GitChangedFileDto { path, kind }`. It is fed by `egggit::diff::diff_summary` (`git diff HEAD --numstat` plus `--shortstat`), which covers tracked files only, has no line information, and is project-scoped through the project's first bound workspace. `GitReadOperationDto::Status` reads `egggit::status::repo_status`, not the richer porcelain v2 status. `GitDiff` returns patch text for a reviewer surface, not a change index. `WorkspaceDirectoryList` returns tree entries with no change data.

`egggit` already owns the read-only facts this needs: `egggit::status_v2::rich_repo_status` parses `git status --porcelain=v2 -z --branch` and yields staged, unstaged, untracked and conflicted entries with their paths; `egggit::diff::diff_text` returns a unified diff against `HEAD`; `egggit::diff::diff_summary` yields the changed-file list. The TUI's `commands/git_sidebar.rs` currently calls `egggit` directly for a sidebar probe, which is not acceptable for this goal's workspace-scoped projection because the workorder requires the business logic to be daemon-owned and because a frontend cannot resolve a remote workspace's git state.

No daemon contract publishes changed line ranges or a workspace-scoped change index. A new decision is required because the projection adds a workspace-scoped read operation, a new wire result shape, and bounded changed-line data.

## Decision drivers

- The daemon owns workspace resolution, git reads and every file path fact; the TUI owns colours, row lookup and line-number painting only.
- The files panel shows one workspace, so the projection must be scoped to a project and workspace rather than the project's first workspace.
- A response must stay bounded for a repository with thousands of changed files and large diffs; changed-line data must be ranges, never patch text.
- Highlighting must clear when changes are committed or reverted, without adding a second timer or a durable cache.
- The new shape must be additive on existing `GitRead` DTOs so older clients and older daemons keep their current behaviour.
- Only the existing read-only `egggit` layer is reused; this decision adds no git mutation path and no frontend git invocation.

## Considered options

### Option A — A workspace-scoped `WorkspaceChanges` git read carrying bounded changed-line ranges

Extend `GitReadOperationDto` with `WorkspaceChanges` and add an optional `workspace_id` to `GitReadRequestDto`. The daemon resolves the named workspace root from its durable project/workspace binding and answers a `GitWorkspaceChangesDto` listing workspace-root-relative changed paths, their kind, and bounded inclusive new-file line ranges. Paths combine `egggit::status_v2::rich_repo_status` (to include untracked and conflicted entries) with `egggit::diff` unified-diff hunk parsing (to obtain changed line numbers).

*Benefits.* One read-only request family already carries git facts and its authorization; workspace scope is explicit; the TUI receives exactly the facts it needs to paint both surfaces; the response is bounded and carries no patch text or absolute daemon path; no storage or migration is needed.

*Costs.* A new operation variant and result DTO, a new bounded parser in `egggit::diff`, and refresh wiring in the TUI. Older daemons reject the unknown operation variant rather than answering it.

*Failure modes.* A hunk parser can mis-map a deletion-only hunk if it assumes an added line exists; a non-UTF-8 or huge untracked file can make line counting unbounded; a stale answer can resurrect highlights after a commit unless responses are replaced wholesale and fenced by request generation.

### Option B — The daemon returns unified patch text and the TUI derives changed lines

*Benefits.* Reuses `GitDiff` output with no new parser on the daemon side.

*Costs and failure modes.* Moves diff parsing into the frontend, makes large patches cross the wire, and violates the requirement that the TUI only display daemon-owned git facts. Rejected.

### Option C — A separate daemon request family and durable change-index table

*Benefits.* Could serve very large repositories by caching a changed-line index.

*Costs and failure modes.* Duplicates the existing read-only `GitRead` family and its authorization, adds a storage migration and cache invalidation problem for data that a single bounded read already answers, and becomes stale against commits unless invalidated. Rejected for the current scale.

## Decision

**Option A is selected.** The contract has these parts.

1. **Protocol extension.** `crates/codegg-protocol/src/git.rs` gains:
   - `GitReadOperationDto::WorkspaceChanges`.
   - `GitReadRequestDto.workspace_id: Option<String>` (`#[serde(default, skip_serializing_if = "Option::is_none")]`). Existing operations ignore it and keep their current project-scoped behaviour. `WorkspaceChanges` requires it; a missing or unknown workspace id answers a typed failure rather than falling back to another workspace.
   - `GitReadResultDto::WorkspaceChanges(GitWorkspaceChangesDto)` with `files: Vec<GitWorkspaceChangedFileDto>`, `total_files: usize`, `truncated: bool`, and `consistency: GitReadConsistencyDto`.
   - `GitWorkspaceChangedFileDto { path: String, kind: GitChangeKindDto, line_ranges: Vec<GitLineRangeDto>, line_ranges_total: usize, line_ranges_truncated: bool }` where `path` is workspace-root-relative and `GitLineRangeDto { start: u32, end: u32 }` is an inclusive 1-based range in the current on-disk file, sorted and non-overlapping.
   - Bounds: at most `MAX_GIT_READ_ROWS` (500) file rows, at most 256 ranges per file and 4096 ranges in one response; `truncated` and `line_ranges_truncated` report every cut honestly.

2. **Daemon computation.** `git_read_facts` handles `WorkspaceChanges` by resolving the named workspace's canonical root from the project binding, deriving the repository root from the daemon's read-only git layer, and answering only changes inside the workspace root, with paths converted to workspace-relative form. The changed-path set merges `rich_repo_status` staged, unstaged, untracked and conflicted entries (deduplicated; deleted beats renamed/copied beats modified beats added/untracked in `kind`). Changed line ranges come from one bounded `egggit::diff` read of the working tree against `HEAD` (new helper in `crates/egggit/src/diff.rs`, not a new git implementation): for each file section, added lines are recorded at their new-file line numbers from the hunk cursor, and a deletion-only hunk records the single line at its clamped `new_start` (at least 1) so a pure deletion is still visible; deleted files and binary files carry no ranges. Untracked text files are read through a bounded prefix scan (per-file byte and line cap) and marked `1..=line_count`; a binary or over-bound untracked file has no ranges and sets `line_ranges_truncated = true`, while its path still highlights in the files panel. The response carries the weakest consistency class of its contributing reads and never carries patch text or absolute paths.

3. **Refresh and invalidation.** The TUI holds one in-memory `WorkspaceChangesState` keyed by `(project_id, workspace_id)` and requests the projection when the files panel opens, on panel refresh, when an editor document opens or saves, after any workspace file mutation completes, when focus enters the files panel or editor, and on the existing bounded tick while a workspace is active. No new timer is introduced. Every answer replaces the cached projection wholesale, so an empty `files` list clears all file, directory and gutter highlights. A commit, revert or external edit becomes visible at the next refresh. Responses carry the request id already used by `GitRead`; a stale answer for a superseded request or workspace is dropped.

4. **TUI presentation only.** The files panel matches its visible rows against the projection's workspace-relative path set: a file row highlights when its exact path is present; a directory row highlights when any changed path has that directory as a strict ancestor. The editor highlights only the numeric gutter cell of line numbers covered by the open document's ranges, using the same theme token as the files-panel highlight; document text is not highlighted. When the editor buffer has unsaved edits, gutter highlights remain those of the last daemon answer and refresh after a save; the TUI never computes a diff locally and never invokes `git` for this projection.

5. **Authority and compatibility.** `GitRead` retains its `DirectProject` + `Capability::GitRead` authorization (`crates/codegg-core/src/authorization/policy.rs`) and read-only classification; the new operation adds no mutation and no storage. The change is additive on the wire: existing `GitRead` request/response JSON is unchanged when `workspace_id` is absent and the new result variant is only produced for the new operation. An older daemon that does not know the operation refuses it; the TUI then shows no change highlighting and keeps its normal file/editor surfaces rather than falling back to a local git call.

## Consequences

### Positive

- Files, ancestor directories and editor line numbers are driven by one bounded daemon read that reuses the existing read-only git layer.
- Highlights clear on commit without local diffing or extra state on disk.
- Future frontends can consume the same projection without implementing git parsing.

### Negative

- `egggit::diff` gains a new bounded parser and its own tests; the protocol gains a result variant and an optional request field.
- Per-file line ranges are capped, so a pathologically large changed file may show whole-file file highlighting but truncated line highlighting, which the TUI reports rather than hides.
- Untracked file line counting performs a bounded read per untracked file on the daemon host.

### Neutral or deferred

- Staging/commit actions and conflict resolution stay outside this projection; only uncommitted-change facts are published.
- Caching changed lines beyond the current request is deferred until measurement shows the bounded read is costly.

## Compatibility and migration

- Protocol: additive enum variant and optional field; no storage migration and no configuration change.
- An older daemon refusing `WorkspaceChanges` degrades to no git highlighting; an older client never sends it.
- `GitReadOperationDto::Diff`, `GitDiff` and the existing git sidebar path are unchanged.

## Security and reliability implications

- Workspace scope is resolved from the durable project/workspace binding; the request carries no filesystem path, and unknown workspace ids are refused.
- Responses contain workspace-relative paths and line ranges only, never patch text or absolute daemon paths.
- Every collection and untracked-file scan has an explicit bound; truncation is reported rather than silently dropped.
- The read is a display read; it grants no writer permit and performs no mutation. Stale responses are dropped by request generation so an old answer cannot repaint highlights after a commit or workspace switch.

## Verification

- Protocol tests for `WorkspaceChanges` request/result round trip, absent `workspace_id` serialization compatibility, and workspace-id refusal.
- `egggit` parser tests covering additions, modifications, deletion-only hunks, renames, binary files, untracked files and range merging/bounds.
- Daemon tests proving workspace-root resolution, workspace-relative path conversion, untracked inclusion, commit clearing the change set, and bounded truncation flags.
- TUI tests for directory-ancestor derivation, file-row highlighting, editor gutter line-number highlighting only, and wholesale replacement on refresh.
- tui-test receipt: edit a file, observe file/directory highlight and gutter line numbers, commit, refresh and observe highlights clear.

## Supersession

None.
