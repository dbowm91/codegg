# Git Panel and Diff Viewer Milestone GP002 — Closure Status

Status: **closed** (2026-12-21)

Source implementation plan:

- `plans/implementation/git-panel-and-diff-viewer/002-tui-git-panel-and-commit-editor.md`

Source subsystem roadmap:

- `plans/subsystems/git-panel-and-diff-viewer-roadmap.md#milestone-gp002--tui-git-panel-and-commit-message-editor`

Applicable ADR:

- `plans/adrs/ADR-0107-daemon-owned-human-git-panel-and-editable-split-diff.md`

Repository baseline reviewed: `60e29b8c8` on `feat/auto-20261217-8ab62ae2`

Implementation commit:

- `a207cf499` — implement GP002 hosted TUI Git panel, commit-message editor, docs, guards and banked budgets

## 1. Executive finding

GP002 is complete. The TUI now hosts a `Git` side panel and dialog with Changes and History views, collapsible tracked/untracked groups, `j`/`k` selection, per-file and per-section checkboxes backed by daemon `GitStage` requests, generation-fenced Changes/History refreshes, debounced `GitCommitMessageGenerate` requests with a bounded pending candidate, Tab preview and commit overlays, NOR/INS commit box, commit-model picker target, push options box, graph toggle, and retained empty-state and failure notices. The standard editor opens the daemon `CommitMessage` document as one reusable tab with whole-document undoable activations, no-op `:w`, retained last message across close, and commit requests that send the current document buffer. Focused TUI, editor, dialog and command-route tests pass; the text-authority, command-argument-contract, model-select-convergence, project-vocabulary and legibility guards pass; `scripts/verify.sh quick` is 151 passed / 0 failed in 95.0s; formatting is clean. The actual diff route remains a GP003 placeholder notice, and final `/git`/`/panels` wiring, user-facing docs and the live tui-test receipt remain for GP004.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Hosted Git panel identity, open/dock and refresh surfaces | `crates/codegg-tui/src/panels/mod.rs` (`SidePanelId::Git` hosted Full panel, label/title/config key/hint); `components/component.rs` (`DialogType::Git`); `dialog_map.rs` diagram row; `app/types.rs` (`Dialog::Git`, `TuiMsg::GitPanel*`); `app/modal.rs::open_git_dialog`; `commands/panels.rs`; `app/render.rs::refresh_git_surfaces`; `panels` 88 passed, `dialog_map` 6 passed | pass | One hosted identity across dialog, side panel and dock materialization; no bespoke duplicate path. |
| Changes/History lists, collapsible groups, navigation, checkboxes and section toggles | `crates/codegg-tui/src/app/state/git_panel.rs` (`GitPanelState`, `GitPanelView`, `ChangeRow`, `GitPanel` fold/select helpers, 8 unit tests); `components/dialogs/git.rs::changes_list_lines` (`1`/`2` group headers, file rows, `[x]`/`[ ]`, fold `Left`/`Right`, `Enter` toggle, `j`/`k`/arrows, `Tab`, `d`, `c`, `h`, `m`, `r`, `Esc`); dialog Git tests 7 passed | pass | Section toggle stages/unstages all rows in the group; pending rows are skipped by navigation and toggles; failed or loading states use muted placeholder lines. |
| Debounced LLM commit message, Tab preview, commit confirmation and push box | `commands/git_panel.rs::{begin_generate/apply_generated/spawn_generation,compute_display,confirm_commit,execute_push,open_diff_placeholder}`; `app/state/git_panel.rs::{GIT_COMMIT_DEBOUNCE=2000ms,bounded pending candidate,preview_rows,GitPushChoice}`; `app/input.rs` Git `TuiMsg` arms; `commands/git_panel` 18 passed, `command_route_tests` 35 passed | pass | Debounce arms only after an authoritative staged-set change; stale generations drop; Preview `Enter` commits, `e` closes to the editor, `q` backs out; push choices map to typed `GitPush` flags/PR notice without local Git execution. |
| Commit-message editor tab lifecycle over `DocumentScope::CommitMessage` | `commands/editor.rs` (commit scope open/save/close/quit handling); `commands/editor_tests.rs` 7 new tests: no-op save, close retention, tab reuse, single-transaction activation, single-transaction blank, stale open completion, buffer-based commit request; `editor` suite 880 passed; `app/state/center_tabs.rs::ensure_tab`; `commands/git_panel.rs::{ensure_commit_document,start_commit_open_task,retain_commit_*}` | pass | Exactly one commit-message tab; `:w`/`:wq` write no-op notices; closing retains text in panel state; reopening reuses the retained attachment; LLM/blank updates are one undoable transaction. |
| Model picker target for commit message with footer model/reasoning | `components/dialogs/model.rs` (`ModelTarget::CommitMessage`, title); `app/input.rs` `SelectModel` CommitMessage branch first; `components/dialogs/git.rs::handle_key` `m`; `app/state/git_panel.rs::{commit_model,commit_reasoning,display_labels}`; `commands/git_panel.rs::set_commit_model`; `command_route_tests` `the_git_panel_picker_opens_the_model_box_in_commit_message_mode`, `the_commit_message_pick_sets_the_panel_model_and_not_the_sessions`; `check_model_select_convergence.py` pass/22 self-test cases | pass | Selection stays in Git panel state and never mutates session or durable model selection; footer shows panel model/reasoning or inherits session defaults. |
| History view, graph toggle, diff open placeholder and push options | `components/dialogs/git.rs` History key map (`h` refresh, `c` Changes, `t` graph toggle, `Enter`/`d` commit diff placeholder, `p` push overlay, `Esc`/`q` close); `app/state/git_panel.rs::{GIT_PANEL_HISTORY_ROWS,GIT_PANEL_MAX_ROWS}`; `commands/git_panel.rs::open_diff_placeholder`; dialog Git tests 7 passed | pass | History `h` is refresh per workorder contract; graph glyphs are local-prefix rendered; commit/file diff selection reports the GP003 placeholder notice honestly until the diff route lands. |
| Generation fencing, bounded state and failure surfaced in panel | `app/state/git_panel.rs` generation counters and stale-drop tests; `commands/git_panel.rs::apply_*_finished`/error formatting; `GitPanelDisplay` row/notice bounds and `MAX_PENDING_COMMIT_MESSAGE_BYTES=8 KiB`; `GIT_PANEL_REFRESH_INTERVAL=1000ms`; `git_panel` 18 passed | pass | Stale Changes/History/stage/commit/push/generation completions are ignored by id; daemon refusals render as typed panel notices; no task panics or hangs. |
| Documentation and guards | `architecture/tui.md` GP002 section + hosted panels row/count; `.opencode/skills/tui/SKILL.md` section + dated source verification; `architecture/overview.md` verified counts/history; `check_tui_editor_text_authority.py`, `check_command_argument_contract.py`, `check_project_vocabulary.py`, `audit_legibility.py`; quick 151/151 | pass | Comment, skill and test-portfolio ceilings banked with sanctioned scripts; `check_model_select_convergence.py` strengthened for the commit target and self-test updated. |

## 3. Production implementation evidence

- **Panel state:** `crates/codegg-tui/src/app/state/git_panel.rs` adds bounded projection state only (`GitPanelView`, `GitPushChoice`, `PendingCommitMessage`, `PendingCommitAction`, display/fold/cursor/selection/pending-candidate fields, generation counters and retained commit-editor attachment). No file text or Git facts are stored as authority.
- **Command layer:** `crates/codegg-tui/src/commands/git_panel.rs` dispatches Changes/History reads, stage/unstage, commit, push and commit-message generation through `CoreRequest`/`CoreResponse`; projects `GitPanelDisplay`; owns debounce/tick triggers, pending action deferral, commit document lifecycle, model picker, notice formatting and GP003 diff placeholder.
- **Hosted dialog:** `crates/codegg-tui/src/components/dialogs/git.rs` renders Changes/History tabs, group/file rows with checkboxes, preview/confirm/push overlays, NOR/INS commit box, footer model/reasoning, hint line and total notice bounds; key handling is pure `TuiMsg` emission.
- **Wiring:** `app/types.rs`, `app/commands.rs`, `app/input.rs`, `app/modal.rs`, `app/render.rs`, `app/mod.rs`, `app/state/mod.rs`, `app/state/center_tabs.rs`, `components/component.rs`, `components/dialogs/mod.rs`, `components/dialogs/model.rs`, `dialog_map.rs`, `panels/mod.rs`, `commands/panels.rs`, `commands/mod.rs`, `commands/editor.rs`, `runtime/command_dispatch.rs` and `runtime/event_loop.rs` add the hosted identity, TUI message/command completion arms, refresh tick and commit-scope editor behavior.
- **No daemon, protocol, storage or Cargo changes.** GP002 consumes the GP001 contracts as shipped.

## 4. Verification executed

### Commands run

```bash
cargo test -p codegg-tui --lib git_panel                      # 18 passed
cargo test -p codegg-tui --lib components::dialogs::git        # 7 passed
cargo test -p codegg-tui --lib command_route_tests              # 35 passed
cargo test -p codegg-tui --lib dialog_map                       # 6 passed
cargo test -p codegg-tui --lib panels                           # 88 passed
cargo test -p codegg-tui --lib editor                           # 880 passed
python3 scripts/check_tui_editor_text_authority.py
python3 scripts/check_command_argument_contract.py
python3 scripts/check_model_select_convergence.py --self-test   # 22 cases passed
python3 scripts/check_project_vocabulary.py                     # 83 observed, 82 technical, 101 removed
python3 scripts/audit_legibility.py                            # all ceilings met (dead_code_allows 153)
scripts/verify.sh quick                                        # 151 passed, 0 failed in 95.0s, exit 0
cargo fmt --all -- --check
```

Portfolio banked to ceiling 20,106 via `python3 scripts/check_test_portfolio.py --bank --reason ...`; comment budget banked to 146,092 comment lines across 1,697 files via `python3 scripts/check_comment_budget.py --bank`; skill budget banked to 28 skills / 371,737 bytes via `python3 scripts/check_first_party_skills.py --bank`. `scripts/check_model_select_convergence.py` was strengthened (TUI `SelectModel` arm window 40 to 80 lines, commit-target isolation assertions, new `tui_commit_pick_persists` self-test case) rather than weakened.

### Results

All focused tests, guards, formatting and the quick gate passed. After the final literal/dead-code cleanup, `scripts/verify.sh quick` passed 151 guards with 0 failures in 95.0s. No full verification run was attempted and no push was performed.

## 5. Invariant review

- TUI performs no Git process execution and no local filesystem reads for Git facts; panel state is a bounded projection of daemon responses.
- `check_tui_editor_text_authority.py` passes: commit-message text lives in the daemon document session/editor controller, while undo/redo runs through the standard editor transaction path.
- Exactly one commit-message tab exists; reopening reuses the retained attachment and never opens a second tab. `:w`/`:wq` and close are no-op/retention paths, not daemon document mutations.
- Every async completion is generation-fenced; stale changes/history/stage/commit/push/generation results cannot overwrite newer state.
- Commit model/reasoning selection is stored only in `GitPanelState`; session and durable model selection are untouched, and footer labels distinguish panel override from inherited session defaults.
- Existing dialog/panel key ownership and focus routing are preserved; the hosted dialog responds to Esc/focus rules and the panel host owns materialization.

## 6. Failure and recovery review

- Stale completions and stale generations are dropped; errors become bounded panel notices instead of blocking the panel.
- A commit request with an empty message or no checked paths is refused by the daemon and surfaced typed; the panel returns to an idle state and remains usable.
- Commit document open completion that arrives after a newer generation updates the retained editor attachment without stealing focus.
- A generation or stage/commit/push failure clears in-flight state, keeps the last displayed rows/candidate usable, and allows retry.
- The diff viewer `d`/Enter action reports a clear GP003 placeholder notice rather than pretending a diff loaded.

## 7. Migration and compatibility review

- New `Dialog`, `DialogType`, `SidePanelId`, `TuiMsg` and `TuiCommand` variants are additive exhaustive-match updates only.
- No protocol, storage or persisted-state changes; GP002 consumes GP001 DTOs unchanged and adds no Cargo dependency.
- Existing panels, dialogs, model-target session behavior and `/models` flows are unchanged; the new `ModelTarget::CommitMessage` branch is isolated prior to session selection.

## 8. Security review

- No new local authority: all reads, staging, commit, push and message generation are daemon requests through typed core messages.
- No shell interpolation or local Git execution; all paths remain daemon-validated `RepoPath` values from the read model.
- Display and candidate bounds are enforced (500 change rows, 200 history rows, 8 KiB pending candidate, 240-character notices, 6 preview rows / 120 characters per row).
- Push options only select typed `GitPush` semantics; the PR option dispatches the upstream push and reports that PR automation is unavailable. No live push was performed in this milestone.

## 9. Documentation and operations

Updated `architecture/tui.md` with the GP002 Git panel and commit-message editor section, hosted-panel identity row and revised hosted count, plus dated source verification; updated `.opencode/skills/tui/SKILL.md` with the module guide section and its single-line dated source verification; updated `architecture/overview.md` Verified counts and reconciliation history. The vocabulary manifest recorded no new production workspace literal after copy was rewritten to checkout terminology, and legibility/dead-code baselines remained within their banked ceilings. Comment, skill and test-portfolio budgets were banked with their sanctioned writers.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | `d`/Enter in Changes and History shows the honest GP003 diff placeholder notice | Diff viewing is not yet available from the panel | Wired in GP003. |
| low | `docs/tui.md` user-facing Git panel notes were not added in GP002 | Users have architecture/skill coverage but no user guide section yet | Covered by GP004 documentation updates. |
| low | Live tui-test receipt not produced in GP002 | Panel behavior is covered by focused unit/route tests and quick gate, not a live terminal transcript | GP004 live tui-test receipt. |
| low | PR push option reports that PR automation is unavailable after dispatching the upstream push | PR creation is not automated | Documented in the push box copy; no PR endpoint is claimed. |
| low | Pre-existing TUI baseline failures remain (`async_cmd_tests`, `frontend_parity`, `tui_render` shims) | Unrelated focused suites remain red at baseline | Excluded from GP002 evidence; untouched. |

## 11. Roadmap disposition

Milestone GP002 closed; GP003 (editable split-pane diff viewer) may proceed and is active; GP004 remains ready pending GP003.

## 12. Registry updates

Updated the roadmap status table, registry active/implementation rows and history entry to record GP002 closed at implementation `a207cf499`, cite this closure record, and promote GP003 active.
