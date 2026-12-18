# TUI contextual space menu and workspace files Milestone 004 — Files panel and editor git awareness

Status: closed

Closure record:

- `plans/closure/tui-contextual-space-and-workspace-files/004-status.md`

Repository baseline: `a44582b7e` (branch `feat/auto-20261217-8ab62ae2`)

Source roadmap:

- `plans/subsystems/tui-contextual-space-and-workspace-files-roadmap.md` (M004)

Long-term requirements:

- `plans/000-long-term-specification.md#9-project-repository-workspace-and-worktree-model`
- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/000-long-term-specification.md#29-system-invariants` (2, 3, 7, 8, 24)
- `plans/001-terminology-and-domain-model.md#5-project-and-source-control-terms`

Applicable ADRs:

- `plans/adrs/ADR-0102-daemon-owned-workspace-change-projection.md`

Primary class: capability

## 1. Objective

Files and directories with uncommitted changes are highlighted in both files-panel surfaces, and an opened file's changed line numbers are highlighted in the editor gutter with the same colour, all from a bounded daemon-owned workspace change projection that refreshes and clears after commit.

## 2. Why this milestone is ready

M002 and M003 established the files-panel listing refresh/mutation completion path and shared interaction layer that this milestone hooks into. ADR-0102 defines the protocol extension and the read-only `egggit` computation; no storage or authority decision remains open.

## 3. Current implementation evidence

- `crates/codegg-protocol/src/git.rs`: `GitReadOperationDto` (`Status`, `Diff`, `Branches`), `GitReadRequestDto { project_id, operation, max_rows }`, `GitReadResultDto`, `GitDiffSummaryDto` (counts, files, truncation, consistency), `GitChangedFileDto { path, kind }`, `GitChangeKindDto`; `MAX_GIT_READ_ROWS = 500`.
- `src/core/daemon_reads.rs::git_read_facts` (around line 207): `Diff` calls `egggit::diff::diff_summary` (tracked files only), maps files to path/kind, returns consistency; `Status` uses `egggit::status::repo_status`; project root resolution uses the project's first workspace.
- `crates/egggit/src/status_v2.rs`: `RichRepoStatus` (line 13) with `staged`/`unstaged`/`untracked`/`conflicted` `StatusEntry` lists (line 67), `rich_repo_status` (line 453).
- `crates/egggit/src/diff.rs`: `DiffSummary` (line 40), `diff_summary` (line 128), `diff_text` (line 195, unified diff against `HEAD` or staged/base via `DiffMode`), `capture_diff` helper. No hunk line-range parser exists.
- `crates/codegg-tui/src/components/editor.rs`: gutter rendering around lines 1025–1095 builds line-number spans with `gutter_style`/`current_gutter`; `renders_line_numbers_and_the_line_content` test around line 4226.
- `crates/codegg-tui/src/components/file_tree.rs`: row rendering around line 220; `components/dialogs/files.rs` renders the box rows; both draw from `FileTreeState`/`FileTreeStructure` rows (`TreeRow { path, name, kind, ... }`).
- `crates/codegg-tui/src/commands/git_sidebar.rs` currently probes git locally via `egggit` for the sidebar; it is not reused for this projection.
- Theme: `crates/codegg-tui/src/theme.rs` supplies foreground styles; a dedicated highlight style/token must be chosen consistently for files rows and gutter numbers.

## 4. Invariants that must not regress

- All git facts come from the daemon; the TUI never invokes `git` or `egggit`, never reads `.git`, and never computes a diff for this highlighting (or its line numbers).
- The projection is workspace-scoped from the durable project/workspace binding; requests carry no filesystem path; unknown workspace ids refuse.
- Responses are bounded (file/range bounds) and carry only workspace-relative paths and inclusive line ranges — never patch text or absolute daemon paths.
- Every answer replaces the cached projection wholesale; an empty change set clears all highlighting, so committed/reverted files lose highlight on the next refresh.
- Stale responses (superseded request id or different workspace) never repaint highlights.
- Only the line-number cell is coloured in the editor; document text and the active-line background are unchanged.
- Existing directory listing, selection, inline edit, mutation keys, space menu and editor editing behavior remain intact.

## 5. Scope

### In scope

- Protocol extension: `GitReadOperationDto::WorkspaceChanges`, optional `workspace_id`, `GitWorkspaceChangesDto` and range DTOs from ADR-0102.
- Read-only `egggit` helper for bounded changed-line ranges from unified diff hunks plus untracked line counting.
- Daemon `git_read_facts` implementation, workspace resolution, path conversion, kind merge and bounds.
- TUI `WorkspaceChangesState`, refresh triggers (open/refresh/focus/save/mutation/tick), stale fencing, file-row and ancestor-directory highlighting in both files-panel surfaces, editor gutter line-number highlighting.
- Tests, docs and tui-test receipts under `/Users/davidbowman/projects/screenshots/workorder4`.

### Explicitly out of scope

- Git mutations, staging/commit actions, conflict resolution.
- A durable change-index cache or new timer.
- Per-hunk diff rendering (existing `GitDiff` reviewer surface unchanged).
- Highlighting unsaved buffer edits by a local diff (gutter reflects the last daemon working-tree answer and refreshes on save).

## 6. Required production changes

### Core/domain

None beyond any new theme token in TUI; `GitRead` authorization remains `DirectProject` + `Capability::GitRead`.

### Storage and migrations

None. Change projection is transient in TUI memory; daemon computes per request.

### Protocol and DTOs

- `crates/codegg-protocol/src/git.rs`: add `WorkspaceChanges` to `GitReadOperationDto`; add `#[serde(default, skip_serializing_if = "Option::is_none")] pub workspace_id: Option<String>` to `GitReadRequestDto`; add `GitReadResultDto::WorkspaceChanges(GitWorkspaceChangesDto)`; add `GitWorkspaceChangesDto { files, total_files, truncated, consistency }`, `GitWorkspaceChangedFileDto { path, kind, line_ranges, line_ranges_total, line_ranges_truncated }`, `GitLineRangeDto { start, end }` with bounds constants (`MAX_GIT_READ_ROWS` file rows, up to 256 ranges per file and 4096 per response).
- Protocol tests: round trip with and without `workspace_id`, existing request JSON unchanged when absent, result variant tagging, unknown-workspace typed error/refusal path.

### Runtime and concurrency

- `crates/egggit/src/diff.rs`: add a bounded read helper (e.g. `workspace_change_lines(root, max_files, max_ranges)`) that runs one `diff_text`/`capture_diff` unified diff against `HEAD`, parses `diff --git`/`---`/`+++`/`@@ -a,b +c,d @@` sections, tracks the new-file line cursor, records every added (`+`, not `+++`) line's new-file number, and for a deletion-only hunk records the clamped `new_start` (min 1) as a single-line range; skips deleted/binary sections; merges adjacent/overlapping ranges; stops at bounds setting truncation; returns `GitReadFact` with consistency class. Add unit tests with real temp repos for addition, modification, deletion-only hunk at file start/end, rename, binary, and bound truncation.
- `src/core/daemon_reads.rs`: for `GitReadOperationDto::WorkspaceChanges`, require `workspace_id`, resolve that workspace's canonical root from the project binding (refuse missing/unknown/wrong-project workspace), derive repository root via the existing read-only binding/`egggit`, run `egggit::status_v2::rich_repo_status` and the new diff helper (weakest consistency class across reads), merge staged/unstaged/untracked/conflicted paths deduplicated with kind precedence (deleted > renamed/copied > modified > added/untracked), convert repository-relative paths to workspace-root-relative excluding anything outside the workspace root, and for untracked non-binary text files bounded-scan a prefix to derive `1..=line_count` (or `line_ranges_truncated` when binary/over bound). Cap files/ranges and set `truncated`/`line_ranges_total`/`line_ranges_truncated` honestly. Never include patch text or absolute paths.
- `src/core/daemon.rs`/any dispatch match that exhaustively matches `GitReadOperationDto`/`GitReadResultDto` must be updated; grep for other matches (e.g. TUI projection/command handlers) and fold them.

### Frontend or operator surface

- New TUI state (e.g. `app/state/workspace_changes.rs`): `WorkspaceChangesState { key: Option<(String, String)>, request_id/generation, files: HashMap<String, ChangedLines>, directories: HashSet<String> (derived strict ancestors), truncated, line_truncated, status }`. Request the projection on: files panel open/panel refresh (`Ctrl+r`/space refresh), editor document open, editor save completion, files-panel focus entry, editor focus entry, after any workspace file mutation success (M002/M003 completion path), and on the existing bounded tick while a workspace is active (reuse the current tick cadence; do not add a timer). Each answer applies only if its request id/workspace key is current and replaces `files`/`directories` wholesale; an empty list clears both.
- Refresh triggers share one request path; avoid duplicate in-flight requests per generation (coalesce by key + tick window as existing async patterns do).
- Files panel rendering: in `components/file_tree.rs` row rendering and `components/dialogs/files.rs` row rendering (or the shared row line builder), files whose path is in the change map and directories in the derived ancestor set render their name with the highlight style (e.g. a `Theme` changed-file foreground token also used by the editor gutter). Selected-row styling still composes (background/selection stays visible); highlight changes foreground only.
- Editor gutter: `components/editor.rs` takes the active document's workspace-relative path and the changed line range lookup; line-number spans whose 1-based line is within any range use the highlight style, while the active-line gutter marker and other styles remain intact. Document text spans are unchanged. When the document is not in the map or the projection is empty, rendering is byte-identical to today.
- Project/workspace switch clears the state and its in-flight request; older responses are dropped.

### Security and authorization

- Reuses `GitRead` authorization (`DirectProject` + `GitRead`); no new request family, no mutation, no writer permit, no storage.
- Workspace resolution is daemon-side from durable binding; path filters absent from wire; no absolute daemon path in response. Bounds enforced daemon-side and reported via truncation flags.

### Documentation and static guards

- Update `architecture/tui.md` (change projection state/refresh, highlighting contract, gutter rule), `docs/tui.md` (highlight meaning, commit clearing, unsaved-buffer note), `.opencode/skills/tui/SKILL.md` and `.opencode/skills/git/SKILL.md` (if it names the git read boundary) with dated source verification.
- Check any TUI guard that forbids local git probes for the highlighted path; `commands/git_sidebar.rs` remains as-is unless a guard/contract requires a note. No new guard is required unless a silent-failure class appears; if added, wire into `scripts/verify.sh` and `.github/workflows/ci.yml` with `--self-test`.

## 7. Ordered work packages

### Work package A — `egggit` changed-line parser and daemon `WorkspaceChanges` read

Intent: produce bounded changed paths plus inclusive line ranges from existing read-only git facts, scoped to a workspace.

Required changes: protocol DTOs/constants, `egggit` helper and tests, `git_read_facts` branch and workspace resolution, truncation and consistency handling, daemon/protocol tests.

Acceptance evidence: `cargo test -p egggit -- diff`, focused protocol tests, daemon tests for untracked inclusion, commit clearing, workspace-relative conversion, unknown workspace refusal and bounds.

### Work package B — TUI change state, request path and refresh triggers

Intent: fetch and cache the projection with stale fencing and refresh on every required event.

Required changes: `WorkspaceChangesState`, request/response plumbing through existing TUI command/event path, refresh hooks in files panel open/refresh/focus, editor open/save/focus, mutation completion and existing tick; wholesale replacement; clear on workspace switch.

Acceptance evidence: TUI state tests for replacement/clearing, stale request/workspace drop, coalescing, tick refresh, and wakeups on each trigger.

### Work package C — Files-panel and editor gutter highlighting

Intent: render the highlights purely from the cached daemon projection.

Required changes: theme token; file/directory row foreground highlight in both files-panel surfaces; editor gutter line-number highlight; selected-row/active-line composition; docs for the colour meaning.

Acceptance evidence: render tests for highlighted file rows, ancestor directory rows, unhighlighted rows after clean projection, editor gutter only-number styling, non-gutter text unchanged, byte-identical output when no changes; manual/tui-test frame check.

### Work package D — End-to-end tests, tui-test receipts, documentation

Intent: prove the goal live and keep docs accurate.

Required changes: tests in §10; tui-test script/receipts under `/Users/davidbowman/projects/screenshots/workorder4` editing a tracked file (and creating an untracked file), observing file/dir highlight and gutter line numbers, then committing and refreshing to observe clearing.

Acceptance evidence: focused tests, `scripts/verify.sh quick`, stored frames/receipt, docs updated.

## 8. Failure, cancellation, restart, and contention semantics

- A git read failure leaves the previous projection or shows no highlight with a quiet status; it never crashes the panel and never triggers a local git fallback.
- Stale responses are dropped by request id/workspace key. A commit/revert clears highlighting at the next successful refresh (tick or explicit).
- Daemon restart loses no durable state (none exists); the next request rebuilds the projection.
- Truncated responses still highlight all included entries; the TUI does not claim completeness when `truncated` is set (status/footnote where appropriate).

## 9. Compatibility and migration

- Additive protocol: existing `GitRead` operations and JSON unchanged when `workspace_id` is absent; unknown operation refusal on older daemons degrades to no highlighting with no local fallback.
- No storage migration, no configuration key, no change to `GitDiff` or the reviewer surface.

## 10. Required tests

### Focused unit tests

- `egggit` hunk parser: single/multiple hunks, pure addition, pure deletion at start/middle/end, replacement, rename, binary, new file, range merge, 256/4096 bounds and truncation flags, consistency class.
- Protocol DTO serde round trips and compat serialization.
- TUI state: apply/replace/clear, ancestor derivation, stale request/workspace drop, coalescing, refresh trigger emission.

### Integration tests

- Daemon `WorkspaceChanges`: tracked modified, staged, untracked text, nested workspace-relative conversion, commit clears files, untracked binary flag, unknown workspace refusal, bounds/truncation.
- TUI render: file row and ancestor dir highlight in both surfaces; clean projection produces normal style; editor gutter highlights only changed line numbers and leaves text unchanged.

### Restart and recovery tests

- TUI restart starts with empty projection and requests on first panel/editor open; daemon restart answers fresh projection.

### Contention and cancellation tests

- Out-of-order responses: older request id arriving after newer is ignored; workspace switch while a request is in flight is ignored on arrival; tick does not issue overlapping duplicate requests.

### Security and negative tests

- Request without/with unknown workspace id refused; no absolute path in result; huge change set/range list bounded; binary/over-bound untracked file does not read unbounded data.

### Migration and compatibility tests

- Existing `GitRead` Status/Diff/Branches request JSON unchanged and tests pass; unknown operation handled gracefully in TUI.

## 11. Required verification commands

```bash
cargo test -p egggit -- diff
cargo test -p codegg-protocol -- git
cargo test -p codegg-tui --lib -- workspace_changes
cargo test -p codegg-tui --test tui_render
cargo test --lib -- git_read
python3 scripts/check_first_party_skills.py
cargo fmt --all -- --check
scripts/verify.sh quick
```

Never run `scripts/verify.sh full`; focused tests first, then `scripts/verify.sh quick`.

## 12. Documentation updates

- `architecture/tui.md`: `WorkspaceChangesState`, refresh triggers, row/gutter highlighting contract.
- `docs/tui.md`: what the highlight means, when it clears, unsaved-buffer behavior.
- `.opencode/skills/tui/SKILL.md` (and git skill if it names the read boundary) with dated source verification.
- ADR-0102 acceptance/status and roadmap/registry entries on promotion.

## 13. Acceptance criteria

- Files and ancestor directories with uncommitted changes show the highlight colour in both files-panel surfaces; committed/reverted files revert to normal on refresh.
- Opening a changed file highlights only its changed line numbers in the editor gutter with the same colour.
- All facts come from the daemon-owned `WorkspaceChanges` read backed by `egggit`; the TUI only displays.
- tui-test proves highlighting appears, gutter lines are highlighted, and highlighting clears after commit/refresh.

## 14. Stop conditions

- An unresolved decision changes ownership of the git read or requires a durable cache schema.
- The existing `egggit` read layer cannot produce bounded line ranges without a new git invocation policy or weakening read-only constraints.
- Workspace resolution for a named workspace is unavailable from the daemon binding.
- Scope expands into M001–M003 features or git mutations.

## 15. Closure evidence required

- Commits for work packages A–D.
- Focused test output/counts and `scripts/verify.sh quick` result.
- tui-test receipts and stored frames under `/Users/davidbowman/projects/screenshots/workorder4` showing file/dir highlight, gutter line numbers, and clearing after commit.
- Closure record `plans/closure/tui-contextual-space-and-workspace-files/004-status.md`.

## 16. Handoff notes

- Check every exhaustive match over `GitReadOperationDto` and `GitReadResultDto` when adding variants.
- The editor's gutter width must not jitter; only the style of existing line-number spans changes.
- Unsaved editor edits are not diffed locally; refresh after save is the contract.
- Commit locally; do not push; never run `scripts/verify.sh full`.

## Source verification

Checked 2026-12-18 against baseline `a44582b7e`: git DTOs in `crates/codegg-protocol/src/git.rs`; daemon git read in `src/core/daemon_reads.rs`; `egggit` diff/status APIs in `crates/egggit/src/diff.rs` and `status_v2.rs`; editor gutter and file tree row rendering in `crates/codegg-tui/src/components/editor.rs` and `file_tree.rs`.
