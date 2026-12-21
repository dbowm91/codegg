# Git Panel and Diff Viewer Milestone GP004 — `/git`, `/panels`, Live Receipt, and Closure

Status: **closed** (2026-12-21)

Source implementation plan:

- `plans/implementation/git-panel-and-diff-viewer/004-git-command-panels-wiring-and-receipt.md`

Source subsystem roadmap:

- `plans/subsystems/git-panel-and-diff-viewer-roadmap.md#milestone-gp004--git-panels-docs-live-receipt-closure`

Applicable ADR:

- `plans/adrs/ADR-0107-daemon-owned-human-git-panel-and-editable-split-diff.md`

Repository baseline reviewed: `fb31517da` on `feat/auto-20261217-8ab62ae2`

Implementation commits:

- `7e25c2820` — wire `/git` and `/panels` Git panel with GP004 tests and docs
- `7ef325341` — inset the hosted Diff browser inside the host edge
- `fb31517da` — keep completion off the virtual commit-message document

## 1. Executive finding

GP004 is complete. `/git` is a canonical catalog command with bare and subcommand forms (`changes`, `history`, `diff`, `stage`, `unstage`, `commit`, `push`): bare `/git` opens the hosted `Git — Changes` dialog, `/panels` lists `SidePanelId::Git`, and selecting it materializes and docks the hosted Git panel. The shared `FrontendAction::OpenGitPanel` action, `commands/git_panel.rs::dispatch_git`, and `GitPanelOverlay` carry the forms into the existing GP002 panel and commit/push overlays; `/git diff` reuses the GP003 diff route. User-facing `docs/tui.md`, architecture, matching skills, command catalog and frontend-action guards are updated. The isolated live `tui-test` receipt at `/Users/davidbowman/projects/screenshots/workorder7/receipts/gp004-live/` exited 0 over 25 numbered captures (with step 10b as an extra sub-step), proving `/git` forms, staging and unstaging, history and hosted diff, the editable split and save, the commit editor, daemon commit and push to a local bare remote, and `/panels` Git docking. The receipt is bound to HEAD `fb31517da`, a clean worktree, binary SHA-256 `3da89b1b095729ed78fed965169d2ebfe2672a46f2d59d729c51c49ea4d9a1d9`, driver SHA-256 `f4b68f8b75a40f8dc925ed70c947182c06c82a82b9fe4c76be3d2b02d14a0fef`, and `provider_fixture=none; no model turn is sent`. Two receipt-driven follow-ups closed the hosted Diff browser border overwrite (`7ef325341`) and the virtual commit-message Insert completion popup/debounce (`fb31517da`). The test portfolio is banked at 20,144, the skill budget at 375,339 bytes, the focused tests and guards pass, and `scripts/verify.sh quick` is green. No `scripts/verify.sh full` was run and no push was performed.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| `/git` catalog identity, bare panel open, and subcommands | `crates/codegg-core/src/command_catalog.rs` (`/git` forms); `crates/codegg-core/src/frontend_action.rs::FrontendAction::OpenGitPanel`; `crates/codegg-tui/src/command.rs::BuiltinSlashAction::Git`; `commands/git_panel.rs::{dispatch_git,GitPanelOverlay}`; `components/dialogs/git.rs::GitDialog::{adopt,handle_key}`; `command_route_tests::the_git_forms_route_to_the_git_panel_action`; focused command-route tests 36 passed; live steps 01–03, 10–13, 17–23 | pass | Bare and `changes`/`history` open and pick views; `diff` reuses the GP003 viewer; `stage`/`unstage` require a path; `commit`/`push` open overlays and send typed daemon requests. |
| `/panels` includes Git and docks the hosted panel | `crates/codegg-tui/src/commands/panels.rs::{open_panel_box,select_panel}`; `crates/codegg-tui/src/dialog_map.rs`; side-panel registry tests; `panels` focused tests 90 passed; live steps 24–25 | pass | Git is presented as a full-interface panel and selecting it materializes `Dialog::Git` with `PanelFill::Filled`; other hosted panels retain their original hint line. |
| Hosted Diff browser remains inside its host edge | `crates/codegg-tui/src/components/dialogs/diff.rs::{DiffBrowserDialog::render_in_panel,hosted_browser_rows}`; regression `a_hosted_browser_keeps_the_host_title_and_paints_inside_its_edge`; live steps 06–09 and 15 | pass | The follow-up commit `7ef325341` replaces the border overpaint with a `SectionFrame::Hosted` inset while preserving the host title. |
| Completion stays off the virtual commit-message document | `crates/codegg-tui/src/commands/editor.rs::current_completion_scope` rejects scopes other than `DocumentScope::Workspace`; `editor_tests::commit_message_edits_never_arm_insert_completion`; live steps 14–16 | pass | Commit-message Insert edits arm no completion debounce and issue no LSP request; one Escape returns to Normal without dismissing a bogus popup. |
| Docs, skills, guards, counts and closure | `docs/tui.md`; `architecture/command.md`, `architecture/git.md`, `architecture/tui.md`; `.opencode/skills/git/SKILL.md`, `.opencode/skills/tui/SKILL.md`; `architecture/overview.md` Verified counts and reconciliation; `check_frontend_action_set.py`, `check_command_catalog_ownership.py`, `check_command_argument_contract.py`; live receipt package | pass | Catalog count 88 → 89; test functions 20,136 → 20,142 in GP004 and → 20,144 after two follow-ups (`crates/` 10,233 → 10,235); skill budget re-banked to 375,339 bytes; all measured rows matched. |

## 3. Production implementation evidence

- **Command catalog and action:** `crates/codegg-core/src/command_catalog.rs` adds the `/git` descriptor with its bare and subcommand grammar and usage; `crates/codegg-core/src/frontend_action.rs` adds `FrontendAction::OpenGitPanel` without making the action mutating. `crates/codegg-tui/src/command.rs` registers `BuiltinSlashAction::Git` and its doc-count assertion, and the frontend-action bijection and command-catalog ownership guards cover the new member.
- **Shared dispatch:** `crates/codegg-tui/src/commands/git_panel.rs::dispatch_git` is the single `/git` entry point: it opens and selects the Git panel, prompts for a path on `stage`/`unstage`, routes `diff` to `diff_viewer::open_diff`, and stores `GitPanelOverlay` requests that `GitDialog::adopt` consumes. The composer command route and the live form tests exercise the same path.
- **Panel manager:** `crates/codegg-tui/src/commands/panels.rs::{open_panel_box,select_panel}` and the panel registry expose `SidePanelId::Git` as a full hosted panel; selecting `Git` docks `Dialog::Git` under `/panels` without a one-off panel path.
- **Hosted Diff inset:** `crates/codegg-tui/src/components/dialogs/diff.rs::DiffBrowserDialog::render_in_panel` paints the browser inside `SectionFrame::Hosted`; `hosted_browser_rows` keeps header and content rows inside the border. The regression pins the host title and interior edge.
- **Workspace-only completion scope:** `crates/codegg-tui/src/commands/editor.rs::current_completion_scope` rejects every scope except `DocumentScope::Workspace` with `CompletionScopeError::Unavailable`; `handle_editor_key` and `service_editor_completion_debounce` therefore never arm or issue completion for the virtual `COMMIT_EDITMSG` document. The regression types in the commit tab, checks no debounce is armed, checks the popup stays closed, and verifies one Escape returns to Normal.
- **No daemon, protocol, storage or Cargo change:** GP004 wires existing daemon Git requests and panel state; no schema, wire DTO, storage version, dependency, workspace member or feature flag changed.

## 4. Verification executed

### Commands run

```bash
cargo test -p codegg-core command_catalog
cargo test -p codegg-tui --lib -- command_route_tests    # 36 passed
cargo test -p codegg-tui --lib -- panels                 # 90 passed
cargo test -p codegg-tui --lib commands::editor::tests::commit_message_edits_never_arm_insert_completion
cargo test -p codegg-tui --lib commands::editor::tests::the_completion  # 3 passed
python3 scripts/check_frontend_action_set.py
python3 scripts/check_command_catalog_ownership.py
python3 scripts/check_command_argument_contract.py
python3 scripts/check_test_portfolio.py --bank --reason "GP004 regression: commit-message Insert edits must not arm LSP completion"
python3 scripts/check_first_party_skills.py --bank
scripts/verify.sh quick
```

The first GP004 implementation commit added six tests and banked the test portfolio from 20,136 to 20,142; the hosted Diff inset follow-up added one test and moved the ceiling to 20,143; the completion-scope follow-up added one test and moved it to 20,144. `docs/test-portfolio.toml` records the 20,144 ceiling. The skill budget was re-banked with `check_first_party_skills.py --bank` to 28 skills / 375,339 bytes after the workspace-only completion clarification. `scripts/verify.sh quick` passed with zero failures. The live driver exited 0 and wrote 25 numbered text captures, 15 PNG screenshots, `captures.log`, `provenance.txt`, fixture snapshots and git-state snapshots under the receipt directory. Screens 08 (working split), 15 (typed commit message) and 25 (hosted Git panel) were inspected alongside `logs/driver.log`; the driver stops its isolated daemon and the temporary runtime roots were trashed after the receipt and provenance were retained.

### Results

All focused tests, wiring guards, documentation-budget checks and the quick gate passed. The live receipt covers `/git` bare and forms, path usage notice, history and graph, commit and aggregate diff, editable split save, Normal-Esc return and `:q` tab close, unstage/stage, blank and typed commit editor, no-op `:w`, commit preview cancel/reopen and daemon commit, push overlay and local bare-remote push, and `/panels` listing and Git docking. No `scripts/verify.sh full` was attempted and no push to a project remote was performed.

## 5. Invariant review

- `/git` is one catalog identity with one frontend action; bare and navigation forms do not mutate, and mutating subcommands require a path where applicable and dispatch typed daemon requests.
- `/panels` remains the panel manager's single listing and docking surface; Git uses the hosted `Dialog::Git` path and did not add a bespoke panel.
- TUI performs no local Git execution or repository reads; all Git facts and mutations flow through the daemon's GP001 contracts and human-attested policy.
- Hosted Diff browsers and the Git panel remain within the host edge and title; the inset regression protects the border-overwrite defect.
- Completion scope is built only for `DocumentScope::Workspace`; the virtual commit-message document never arms the 200 ms debounce or issues an LSP completion request.
- Existing `/review-change patch` readers, GP002 commit-editor retention semantics and GP003 split/read-only diff routes remain unchanged and their focused tests pass.

## 6. Failure and recovery review

- `/git stage` or `unstage` without a path keeps the Git box open with the usage notice (`03-git-stage-usage.txt`); `diff` with no selected checkout remains on the typed diff error path from GP003.
- Commit preview cancellation (`q`) leaves the message and staging untouched; reopening preview and pressing `c` then `Enter` commits the checked paths through the daemon; push cancellation similarly leaves the commit in place, and accepting pushes to the isolated local bare remote.
- The receipt driver starts an isolated HOME, data directory, daemon home and database, stops the daemon on exit, and never contacts the user's daemon. The local bare remote is the only push target; no credentials or remote service are used.
- Stale panel refreshes, candidate generations and diff completions remain fenced by the GP002/GP003 generation and request-id paths. Preference/model revisions and text authority are unchanged.
- A workspace-only completion refusal drops the schedule without a request and leaves the commit-message buffer editable; Normal Esc still returns to Normal.

## 7. Compatibility and migration review

- The `/git` command, `FrontendAction::OpenGitPanel`, `BuiltinSlashAction::Git` and the overlay request state are additive exhaustive-match arms; the command argument contract and catalog ownership guards confirm the dispatch regions and doc counts.
- No persisted schema, database table, storage layout, wire DTO or Cargo dependency/member/feature changed. No migration is required.
- Existing Git panel and dialog shortcuts, commit-message document behavior, `/review-change patch`, and diff viewers keep their prior routes. `GitDialog::adopt` continues to consume pending preview/push/model targets created by the shared dispatch.

## 8. Security review

- No TUI Git execution, local path read or shell interpolation was added for `/git`; stage/unstage path arguments go to the daemon's existing validated `RepoPath` mutation path.
- Human-attested Git mutation policy remains explicit and opt-in from GP001; model-facing Git defaults are unchanged. The receipt's push uses only an isolated local bare repository and no real remote or credentials.
- The shared frontend action is non-mutating; the panel selection and overlay dispatch do not grant new cross-project or filesystem authority.
- The commit-message document never receives LSP completion requests or diagnostic streams, and the virtual path is not written to disk.
- No secret was introduced in source, docs, fixtures or receipt metadata; `provider_fixture=none` records that no model turn was sent.

## 9. Documentation and operations

Updated `docs/tui.md` with the `/git` and Git panel user guidance; updated `architecture/command.md`, `architecture/git.md` and `architecture/tui.md` with the command/action, panel and completion-scope contracts plus dated source verification; updated `.opencode/skills/git/SKILL.md` and `.opencode/skills/tui/SKILL.md`. Updated `architecture/overview.md` Verified counts (built-in slash commands 89; test functions 20,144 with `crates/` 10,235) and the GP004 reconciliation, and re-banked the skill budget to 375,339 bytes and the test portfolio to 20,144. The live receipt stays under `/Users/davidbowman/projects/screenshots/workorder7/receipts/gp004-live/`; the workorder 7 document and living list record completion and the standing no-push conflict.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | Pre-existing TUI baseline failures remain (`cargo test -p codegg-tui --lib async_cmd_tests::` two tests; `frontend_parity` compile failure on `SidebarWidget.agent_runs`/`run_groups`; `tui_render/tui_editor_cost.inc` missing `EditorWidget.profile`; `tui_render/invariants/capture.rs` missing `PanelCtx.keymap`; `command_route::command_route_tests::the_models_fold_gives_each_form_its_own_kind`) | Unrelated focused suites remain red at baseline | Excluded from GP004 evidence; untouched. |
| low | Workorder 7 Goal 4 asks for a push to remote, while the standing workorder rule forbids pushing | All GP001–GP004 commits are local-only and the workorder cannot complete that push step | Recorded in the workorder doc and living list; no project remote push performed. |
| low | The push-options PR choice remains a typed option/notice rather than automated PR creation | The live receipt proves the local push path, not provider-side PR creation | Keep as a future push-integration follow-up if PR automation is requested; no GP004 acceptance criterion requires it. |

## 11. Roadmap disposition

Milestone GP004 closed; the Git panel and diff viewer roadmap closes with GP001–GP004 all closed as of 2026-12-21. Workorder 7 is complete locally under the standing no-push rule.

## 12. Registry updates

Updated the roadmap header and status table, dated source-verification log, registry active-now and implementation rows plus history entry, `architecture/overview.md` counts/reconciliation, the workorder 7 progress log, and the living-list status. No push was performed.
