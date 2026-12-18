# TUI Contextual Space Menu and Workspace Files Milestone 004 — Closure Status

Status: **closed** (2026-12-18)

Implementation plan:
`plans/implementation/tui-contextual-space-and-workspace-files/004-workspace-git-change-awareness.md`

Source roadmap:
`plans/subsystems/tui-contextual-space-and-workspace-files-roadmap.md` (M004)

Repository baseline: `a44582b7e` (branch `feat/auto-20261217-8ab62ae2`)

Implementation commits:
`eb588b88d1cec279599b38ed1446625a62e2f145` (WP-A),
`7fe5782a9e3d9c0664383998487024d8ddf243be` (WP-B/C),
`05d2f331826a4dd5864f0d29c1460edc7c0a5aa8` (WP-D), and
`0d2ed37f476bce0dedf6fe20b6667327504680f8` (invariant snapshot repair)

Live receipt:
`/Users/davidbowman/projects/screenshots/workorder4/receipts/m004-workspace-git-change-awareness/`

## 1. What landed

- **Protocol extension (ADR-0102)** — `crates/codegg-protocol/src/git.rs` adds
  `GitReadOperationDto::WorkspaceChanges`; optional
  `#[serde(default, skip_serializing_if = "Option::is_none")] workspace_id` on
  `GitReadRequestDto` (so existing `Status`/`Diff`/`Branches` requests render
  unchanged when absent); `GitReadResultDto::WorkspaceChanges(GitWorkspaceChangesDto)`;
  `GitWorkspaceChangedFileDto { path, kind, line_ranges, line_ranges_total, line_ranges_truncated }`;
  `GitLineRangeDto { start, end }`; and bounds
  `MAX_GIT_CHANGED_LINE_RANGES_PER_FILE = 256` and
  `MAX_GIT_CHANGED_LINE_RANGES = 4096`. Paths are workspace-root-relative and
  ranges are inclusive 1-based numbers in the current on-disk file; the
  projection carries no patch text and no absolute daemon paths.
- **Bounded changed-line derivation** — `crates/egggit/src/diff.rs` adds
  `changed_line_ranges`, `ChangedLinesSummary`, `ChangedFileLines` and `LineRange`
  (exported from `crates/egggit/src/lib.rs`). It parses unified diff hunks
  against `HEAD`/staged base, records new-file lines for additions and
  replacements, maps deletion-only hunks to the clamped boundary line, skips
  binary/deleted sections, merges adjacent or overlapping ranges, stops at the
  per-file/response bounds with truncation flags, and reports the consistency
  class.
- **Daemon-owned workspace change read** — `src/core/daemon_reads.rs` adds
  `CoreDaemon::workspace_change_facts` and `resolve_workspace_git_root`.
  `WorkspaceChanges` requires `workspace_id`; the daemon resolves the checkout
  root from the durable project/workspace binding (absent, unknown and
  wrong-project workspaces are refused; no process-cwd or `rev-parse`
  fallback), derives the repository root through `egggit::worktree::find_git_root`
  plus canonicalization, merges `egggit::status_v2::rich_repo_status` with
  `changed_line_ranges` under kind precedence
  Deleted > Renamed/Copied > Modified > Added/Other, converts paths to
  workspace-relative and excludes paths outside the workspace, bounded-scans
  untracked non-binary text files (64 KiB / 4096 lines) to `1..=line_count`
  (binary or over-bound files report no ranges and
  `line_ranges_truncated`), caps rows/ranges with `truncated` and
  `line_ranges_total`, and uses the weakest consistency class. A bare
  `WorkspaceChanges` call without the workspace-scoped path is refused.
  Authorization remains `DirectProject` + `Capability::GitRead`; exhaustive
  matches were updated in `apps/desktop/src-tauri/src/route.rs`,
  `crates/codegg-core/src/authorization/policy.rs` and
  `crates/codegg-tui/src/commands/workspace_view.rs`; no storage or schema
  change.
- **TUI change state, request path and refresh triggers** — new
  `crates/codegg-tui/src/app/state/workspace_changes.rs` (`WorkspaceChangesState`,
  `WorkspaceChangedFile`, `WORKSPACE_CHANGES_REFRESH_INTERVAL = 1000ms`) is
  keyed by `(project_id, workspace_id)`, fences by generation, coalesces
  same-key in-flight requests, replaces files and derived strict ancestor
  directories wholesale on success (an empty projection clears both),
  normalizes paths/ranges, keeps the previous projection on failure with a
  quiet `last_error`, and invalidates/resets on key change or reset. New
  `crates/codegg-tui/src/commands/workspace_changes.rs`
  (`projection_surface_open`, `active_workspace_key`, `tick_interval`,
  `refresh`/`refresh_at`, `service_refresh`, `apply_loaded`) issues
  `GitRead { operation: WorkspaceChanges, workspace_id }` with request id
  `workspace-changes-{generation}` under task kind `FileTree`/`workspace_changes`
  and routes `CoreResponse::GitRead/WorkspaceChanges` or an error/unexpected
  shape to `TuiCommand::WorkspaceChangesLoaded`. Triggers cover files-panel
  open, editor document open, save completion, focus entry, file-mutation
  completion, and the existing tick only while a workspace is bound and a
  projection-bearing surface is open (visible tree pane, editor document,
  `Dialog::Files`, or a visible docked `SidePanelId::Files` in any placement);
  there is no second timer. Explicit refresh (`Ctrl+r`) bypasses the throttle
  but still coalesces an in-flight request; switching project/workspace clears
  the projection and drops stale answers. Wiring lands in `app/mod.rs`,
  `app/commands.rs`, `app/input.rs`, `app/modal.rs`, `app/project_session.rs`,
  `app/render.rs`, `app/state/mod.rs`, `runtime/command_dispatch.rs`,
  `runtime/event_loop.rs`, `commands/editor.rs`, `commands/file_tree.rs`,
  `commands/panels.rs`, `commands/project_picker.rs` and `commands/mod.rs`.
- **Files-panel and editor-gutter highlighting** — `Theme.changed` is the one
  highlight token (semantic themes map `s.diff.modified`; legacy
  `ThemeData::to_theme` maps warning amber). `FileTreeView::with_changes` and
  `components/dialogs/files.rs` carry changed file paths and ancestor
  directories; changed rows use the changed foreground while selected-row
  background/bold compose on top. `app/render.rs` feeds both files-panel
  surfaces and the editor's changed-line ranges. `components/editor.rs`
  colours only the numeric gutter cell span (line number plus its trailing
  padding) with `theme.changed`; the marker glyph stays muted, the active
  line keeps its own foreground/background, and document text and clean rows
  are byte-identical to before. The TUI performs no git or local filesystem
  read for this projection.
- **Tests and guards** — protocol tests in `crates/codegg-protocol/src/git.rs`
  (round trips, compat serialization, bounds); `egggit` diff tests (single/multiple
  hunks, additions, deletion-only boundaries, renames, binary, ranges merge,
  256/4096 truncation, consistency); daemon `git_read` tests including
  `workspace_changes_reports_uncommitted_files_and_clears_after_commit`,
  `workspace_changes_refuses_absent_unknown_and_wrong_project_workspaces`,
  `workspace_changes_converts_paths_for_a_nested_workspace_and_excludes_outside_paths`
  and `workspace_changes_caps_rows_and_reports_truncation`; 16 TUI
  `workspace_changes` tests covering state replacement/clearing, ancestor
  derivation, stale generation/key drop, coalescing, reset/failure, throttling,
  tick surface gating, triggers, refusal handling and non-overlap; and render
  tests
  `changed_files_and_ancestor_directories_are_highlighted_and_clean_rows_are_not`,
  `changed_rows_and_ancestor_directories_highlight_in_both_surfaces_and_clear_on_empty_projection`
  and `changed_line_numbers_use_the_changed_token_without_touching_text_or_clean_rows`.
  No new guard was required (plan §6); existing TUI files guards and the
  render-invariant baseline pass. Manifests were updated through sanctioned
  paths: `docs/comment-budget.toml` (`check_comment_budget.py --bank`; 1674
  files), `docs/project-vocabulary.toml` (7 technical internal-string entries),
  `docs/test-portfolio.toml` (`--bank`; ceiling 19769) and
  `docs/skill-budget.toml` (337700 bytes / 28 skills).
- **M003 snapshot repair** — M003's Files-panel hint and `Delete`/`⇧Delete`
  declarations left two `tui_render` invariant snapshots stale. Commit
  `0d2ed37f4` refreshed `RECORDED`'s Files hint in
  `crates/codegg-tui/tests/tui_render/invariants/vocabulary.rs` and added
  `Delete`/`⇧Delete` to `UNREADABLE_SPELLINGS` in
  `crates/codegg-tui/tests/tui_render/invariants/baseline.rs`; no assertion or
  guard was weakened. `tui_render` returned to the 12 documented pre-existing
  failures from 14.

## 2. Acceptance criteria to evidence

| Criterion | Evidence |
|---|---|
| Files and ancestor directories with uncommitted changes show the changed colour in both files-panel surfaces; committed/reverted files return to normal on refresh | State/command tests `apply_replaces_wholesale_and_empty_clears_every_highlight`, `derives_strict_ancestor_directories_for_nested_paths`, `files_panel_open_refresh_tree_and_focus_triggers_request_the_projection`; render tests `changed_files_and_ancestor_directories_are_highlighted_and_clean_rows_are_not` and `changed_rows_and_ancestor_directories_highlight_in_both_surfaces_and_clear_on_empty_projection`; live receipt steps 1–3, 5–7 and cells dumps 01–03, 05–07. |
| Opening a changed file highlights only its changed line numbers in the editor gutter with the same colour | Render test `changed_line_numbers_use_the_changed_token_without_touching_text_or_clean_rows`; live receipt step 4 (`cells/04-gutter-changed-line.json`, `04-gutter-clean-line.json`, `04-document-line.json` show `#ffb43c` only on line 3's number span, muted `#834959` elsewhere, document text `#c0c5ce`); steps 5–7 show the gutter clearing/returning with refresh. |
| All facts come from the daemon-owned `WorkspaceChanges` read backed by `egggit`; the TUI only displays | `egggit` diff tests (20), protocol git tests (8), daemon `git_read` tests (21), TUI state/command tests (16); no local git/filesystem probe in the TUI path and existing `check_tui_files_no_local_fs.py`/`check_tui_project_authority.py` pass. |
| Bounded/refusal/negative behavior and compatibility | `workspace_changes_refuses_absent_unknown_and_wrong_project_workspaces`, `workspace_changes_converts_paths_for_a_nested_workspace_and_excludes_outside_paths`, `workspace_changes_caps_rows_and_reports_truncation`, `drops_stale_generation_and_other_workspace_answers`, `switching_key_clears_projection_and_starts_fresh_request`, `reset_invalidates_in_flight_and_failure_keeps_previous_projection`, `normalizes_paths_and_line_ranges_and_reports_truncation`, protocol compat round trips; no absolute path or patch text in the result. |
| tui-test proves highlighting appears, gutter lines are highlighted, and highlighting clears after commit/refresh | Receipt package `/Users/davidbowman/projects/screenshots/workorder4/receipts/m004-workspace-git-change-awareness/`: `receipt.md`, driver (exit 0), 7 text captures, 7 PNG screenshots, 13 JSON cell dumps, `captures.log`, `provenance.txt`, `fixture-before.txt`, `final-tree.txt`, `logs/daemon.log`; steps 1–7 summarized below. |

## 3. Verification commands and results

- `scripts/verify.sh quick` — exit 0; **150 guards passed, 0 failed** in
  86.4s (plain tier); full verify was not run per workorder 4 rules.
- `cargo test -p egggit -- diff` — **20 passed, 0 failed**.
- `cargo test -p codegg-protocol -- git` — **8 passed, 0 failed**.
- `cargo test -p codegg-tui --lib -- workspace_changes` — **16 passed, 0 failed**.
- `cargo test --lib -- git_read` — **21 passed, 0 failed**.
- `cargo test -p codegg-tui --test tui_render` — **1287 passed, 12 failed**;
  the 12 are the documented pre-existing HEAD failures (four
  `tui_composer_undo`, four `tui_panel_docking`,
  `tui_panel_placement::the_swap_says_what_the_vacated_edge_became`, two
  `user_prompt_queue_box`, and
  `workspace_m005_selected_project_chat::session_submit_refuses_ambiguous_selected_workspace_without_fallback`).
  The two M003 stale snapshot failures were repaired in `0d2ed37f4`; all M004
  render tests pass.
- `cargo test -p codegg-tui --lib` — **4022 passed, 4 failed, 1 ignored**; the
  four are the pre-existing failures documented at detached HEAD `26ad9ae6f`
  in the M001/M002 closure records: two `async_cmd_tests` remote/socket input
  path tests, `command_route_tests::a_frontend_effect_is_dispatched_from_the_declared_action`
  (its 70-form pin predates `3c5078a58` adding the `test history` frontend
  form), and
  `command_route_tests::the_models_fold_gives_each_form_its_own_kind` (opening
  the model dialog has issued the daemon model refresh since `2bc0964384`). No
  new lib failure and no test weakened to hide one.
- `cargo fmt --all -- --check` and `git diff --check` — exit 0.
- Guards covering this change — `check_tui_render_invariant_baseline.py`,
  `check_first_party_skills.py`, `check_comment_budget.py`,
  `check_project_vocabulary.py`, `check_test_portfolio.py`,
  `check_test_assertion_quality.py`, `check_test_duplication.py`,
  `check_doc_budget.py`, `check_tui_files_keymap_drift.py`,
  `check_tui_files_no_local_fs.py`, `check_tui_project_authority.py`,
  `check_writer_disposition.py`, `check_test_ownership.py` — all pass.
- Banked through sanctioned commands: comment budget
  (`python3 scripts/check_comment_budget.py --bank`; 1674 files), project
  vocabulary (`python3 scripts/check_project_vocabulary.py` clean with 7
  technical entries), test portfolio
  (`python3 scripts/check_test_portfolio.py --bank --reason 'M004 workspace change projection tests: state fencing, TUI command path, dual-surface file/dir highlight and gutter styling'`;
  ceiling 19769), and skill budget via `docs/skill-budget.toml` (337700 bytes,
  28 skills).
- No guard or test was weakened. `scripts/verify.sh full` was not run per
  workorder 4 rules.

## 4. Documentation diff summary

- `architecture/tui.md`: `WorkspaceChangesState` keying/fencing/wholesale
  replacement, refresh triggers and tick surface gating, `Theme.changed` token,
  files-panel row highlight composition, editor gutter changed-line-only
  coloring contract, and dated source verification.
- `docs/tui.md`: user-facing highlight meaning, refresh clearing on
  commit/revert/`Ctrl+r`, and the unsaved-buffer note.
- `.opencode/skills/tui/SKILL.md`: module map and commands for the workspace
  change state/read path, highlight behavior and verification commands.
- `.opencode/skills/git/SKILL.md`: workspace-scoped `WorkspaceChanges` git read
  boundary and bounded line range contract.
- `architecture/overview.md`: re-measured counts (TUI state modules 37 → 38 /
  39 `.rs` files; test functions 19703 → 19769).
- `docs/skill-budget.toml`: skill corpus ceiling 332858 → 337700 bytes (28
  skills; git 6479 → 7660, tui 50657 → 54318).
- `docs/comment-budget.toml`, `docs/project-vocabulary.toml`,
  `docs/test-portfolio.toml`: sanctioned bank/manifest updates listed above.

## 5. Receipt and cleanup

Receipt package:
`/Users/davidbowman/projects/screenshots/workorder4/receipts/m004-workspace-git-change-awareness/`.
It records clean-tree HEAD `05d2f331826a4dd5864f0d29c1460edc7c0a5aa8`, binary
SHA-256 `294924641e7d06bfb6c89b5cfa9c1f17569e6c8d8f3ac6f3f3d791025b9b2364`
(`target/debug/codegg`, mtime `2026-12-18T20:30:31Z`), `tui-test 0.1.1`, and
`150x45` captures (2026-12-18T20:44:47Z–20:44:55Z; driver started 20:44:44Z and
exited 0). Isolated runtime `/private/tmp/m004-workspace-git-change-awareness`
was removed after capture; the worktree was clean at receipt time
(`git-status-at-run.txt` and `git-diff-stat-at-run.txt` empty).

Fixture: baseline commit `49f847a458850539b4538588b0dba28dbfa2c88a` with
modified `alpha.txt` (line 2) and `src/notes.txt` (line 3), untracked
`untracked.txt`, and clean `doc.md`/`notes/todo.md`; checkpoint commit
`e8542709baf9a80f482e318a650bfa59c0ebc990`; default theme `cyber-red` with
changed fg `#ffb43c`, clean file fg `#ffadad`, clean directory fg `#c1deff`,
muted gutter fg `#834959`, current gutter fg `#c1deff` bold, document text fg
`#c0c5ce`, selection bg `#730000`, selected clean row fg `#e41a51`.

Captured states: (1) `/files` box highlights `src`, `alpha.txt` and
`untracked.txt` at `#ffb43c` while `doc.md` and `notes` stay normal; (2)
`src` expands to show `src/notes.txt`, selected+changed `src` keeps `#730000`
selection and bold with `#ffb43c`, changed descendants highlighted; (3)
`Shift+L` docks `Files ●` with the same rows highlighted; (4) opening
`src/notes.txt` from the docked panel shows gutter line 3 `#ffb43c`, lines 2/4
muted, current line 1 `#c1deff` bold, marker and document text unchanged, and
the docked panel still highlighted; (5) committing the fixture checkpoint
clears all highlights on the next refresh (no `#ffb43c` cell in the panel or
gutter dumps); (6) editing `doc.md` and pressing `Ctrl+r` re-highlights only
`doc.md` while the open `src/notes.txt` gutter stays clean; (7) reverting
`doc.md` and pressing `Ctrl+r` clears it again, with `final-tree.txt` recording
a clean fixture and `logs/daemon.log` the daemon log.

## 6. Residue

- Workorder 4 Goal 5's "push to remote" instruction conflicts with workorder 4's
  own rules ("do not push. work locally only"): no push was performed, the
  conflict is recorded here, and the living workorder list is updated locally
  after this closure commit.
- The four `codegg-tui --lib` and twelve `tui_render` pre-existing baseline
  failures remain red and are recorded here rather than hidden; M004
  introduced none and repaired the two M003 stale invariant snapshots.
- No unresolved M004 scope remains: the workspace change projection is bounded
  and additive, unsaved buffer edits are not diffed locally by contract, git
  mutations are out of scope, and no new guard or storage migration was
  required.
- Workorders 5 and 6 remain outside this roadmap line; the next workorder is
  picked up after the living-list status update.

## Source verification

Checked 2026-12-18 against commits `eb588b88d1cec279599b38ed1446625a62e2f145`,
`7fe5782a9e3d9c0664383998487024d8ddf243be`,
`05d2f331826a4dd5864f0d29c1460edc7c0a5aa8` and
`0d2ed37f476bce0dedf6fe20b6667327504680f8` (implementation `HEAD` at closure):
`crates/codegg-protocol/src/git.rs`, `crates/egggit/src/diff.rs`,
`src/core/daemon_reads.rs`, `crates/codegg-tui/src/app/state/workspace_changes.rs`,
`crates/codegg-tui/src/commands/workspace_changes.rs`,
`crates/codegg-tui/src/components/file_tree.rs`,
`crates/codegg-tui/src/components/dialogs/files.rs`,
`crates/codegg-tui/src/components/editor.rs`,
`crates/codegg-tui/src/theme.rs`, `architecture/tui.md`, `docs/tui.md`,
`.opencode/skills/tui/SKILL.md`, `.opencode/skills/git/SKILL.md`,
`architecture/overview.md`, the manifests named above, the focused tests,
`scripts/verify.sh quick`, and the live receipt package were checked.
