# Sessionless IDE surface corrective Milestone S002 — Closure Status

Status: closed 2026-12-15 (production landed in `c9276b68c`..`27abac7da`; external live
receipts `trust-*`, `trust2-20261211T034627`, `probe-*`; S001 F2 discharged by S006 and S007
closed 2026-12-15, discharging the last acceptance condition; independent re-acceptance PASS on
candidate HEAD `a7c1204cf`)

This is the closure record for the S002 plan. It records the outcome, the §13 acceptance
mapping, and the §15 closure evidence: the rendered-copy inventory with old and new values, the
resolver test matrix, the enforcement matrix, the ordering test and the live receipt path.

Source implementation plan:

- `plans/implementation/sessionless-ide-surface-corrective/002-project-identity-and-agent-trust.md`

Source subsystem roadmap:

- `plans/subsystems/sessionless-ide-surface-corrective-addendum.md` §2, §7, §12

Authorizing decisions:

- `plans/adrs/ADR-0085-actions-bind-a-session-on-demand.md` (accepted 2026-12-10)
- `plans/adrs/ADR-0086-project-agent-trust-is-a-directory-grant.md` (accepted 2026-12-10)

Baseline: `f930830ae` on `feat/auto-20261128-eff72923`, where the launch-directory project
registration existed but the trust grant, the trust box, the single admission gate and the
project copy did not. The closure is recorded on the isolated candidate branch
`work/s007-reviewable-candidate-20261214` at `/Users/davidbowman/projects/codegg/.worktrees/s007cand`
(HEAD `a7c1204cf`; source identical to `3c5078a58`, where S006 landed, and to `c0ddcfa9b`,
where the S007 candidate isolated this work). The mixed worktree was not touched.

Acceptance dependency: S007 owned the project-tab gate and was the last acceptance condition for
S002. S007 closed on 2026-12-15 (`plans/closure/sessionless-ide-surface-corrective/007-status.md`)
against candidate HEAD `a7c1204cf` and the `s007-live-r4` receipts, and the same independent
re-acceptance review returned S002 PASS ready to close once S007 closed.

## 1. Executive finding

A launch directory resolves to a project before the first frame; a visible Terminal panel starts
its shell on frame one instead of painting an absence; one durable per-directory grant
(`unanswered`/`allowed`/`denied`) is stored keyed by canonical directory with allow-only
inheritance through the shared Git common directory; the startup trust box asks once and on a
blocked directory says it was previously blocked; the only thing an unanswered or refused grant
withholds is the agent turn, refused at one daemon admission gate before every other check; and
every rendered surface says "project" where it means the project while durable identifiers keep
`workspace`.

Six work packages landed (WP-A through WP-F) and no S002 code was changed by S006 or S007; the
S007 acceptance record separately asserts that its paths leave the trust state untouched.

## 2. Work-package evidence

| WP | Change | Source | Tests | Result |
|---|---|---|---|---|
| A — terminal on frame one | `App::prepare_startup_panels` runs after bootstrap and `ensure_tui_cmd_channel` and before the first render, calling `commands::panels::load_visible_panel`; a visible Terminal panel paints the starting copy when the client is not yet attached; the panel is re-prepared on client attach | `crates/codegg-tui/src/commands/startup_panels.rs`, `crates/codegg-tui/src/commands/panels.rs`, `crates/codegg-tui/src/panels/terminal.rs` | `startup_load_starts_a_visible_terminal_without_taking_focus_or_a_session`, `a_terminal_starting_or_idle_uses_project_state_copy`, `interactive_process_attach_resume::tui_terminal_workspace_routing` | met |
| B — correct the record | "lookup only" comments corrected; `architecture/workspace.md` states registration-on-first-use | `crates/codegg-cli/src/main.rs`, `App::bootstrap_launch_project_context`, `architecture/workspace.md` (lines 84–86: `ProjectCatalog::register_local_project` creates on a miss) | Documentation; no test | met |
| C — grant and resolver | Additive `project_agent_trust` table; `AgentTrustState::{Unanswered,Allowed,Denied}` with `parse` rejecting unknown values; `ProjectAgentTrustStore::{new, record, state_for, resolve}`; canonical-directory key; allow-only inheritance from the stored `git_common_dir`; reads fail closed to `unanswered` | `crates/codegg-core/src/project_agent_trust.rs` | 9 resolver tests (matrix in §4.2) | met |
| D — the trust box | Startup box mounted from the daemon-mediated read; read waits for the core client and retries on attach; "No" records the denial and leaves every panel selectable; blocked directory wording names the directory as previously blocked; situational row states `agents blocked in this project (allow in Agent access)` | `crates/codegg-tui/src/components/dialogs/project_agent_trust.rs`, `crates/codegg-tui/src/commands/agent_trust.rs`, `crates/codegg-tui/src/app/mod.rs` (`situational_facts`) | `a_never_asked_directory_is_asked_directly`, `a_previously_blocked_directory_says_so_and_offers_to_allow`, `the_trust_read_waits_for_the_core_client_and_retries_on_attach`, `answering_no_records_the_denial_and_leaves_every_panel_selectable`, `a_long_failure_cannot_erase_the_blocked_project` | met |
| E — one enforcement boundary | `CoreDaemon::handle_turns_request`'s `TurnSubmit` arm opens with the trust gate, before receipt lookup, reasoning vocabulary/capability checks, model registry and provider resolution, and long before runtime asset refresh, turn id, controller lease or `TurnStarted`; typed refusal names the directory | `src/core/daemon_turns.rs` | 7 root-package lib tests (matrix in §4.3) | met |
| F — project vocabulary | Rendered copy rewritten to "project"; pinning tests updated deliberately; identifiers (`SidePanelId::Workspace`, config keys, `workspace_id` fields, `PickerPhase::WorkspaceSelection`, `TuiTaskKind::Workspace`) keep their spelling | `crates/codegg-tui/src/app/render.rs`, `components/file_tree.rs`, `commands/{change_review,workspace_dashboard}.rs`, `components/dialogs/{workspace_dashboard,run_detail}.rs`, `panels/{mod,hosted}.rs`, `input.rs`, `file_diff.rs`, `interactive_terminal.rs`, `task_lifecycle.rs`, `commands/project_picker.rs` | Render/pinning tests updated in the same commits; inventory in §4.1 | met |

## 3. Acceptance criteria (§13)

| # | Criterion | Evidence | Result |
|---|---|---|---|
| 1 | Launching in a never-seen directory shows a live shell in the Terminal panel on the first frame | `App::prepare_startup_panels` precedes first render; `startup_load_starts_a_visible_terminal_without_taking_focus_or_a_session`; `a_terminal_starting_or_idle_uses_project_state_copy`; `interactive_process_attach_resume::tui_terminal_workspace_routing`; live: `trust2-20261211T034627/03-shell.txt` (shell cwd is the launch directory), `trust-20261211T014253/03-shell-pwd.*` | met |
| 2 | The trust box appears once; "no" leaves the editor, files, terminal and panels fully working | `a_never_asked_directory_is_asked_directly`; `answering_no_records_the_denial_and_leaves_every_panel_selectable`; `a_blocked_directory_leaves_the_project_surfaces_working`; live: `trust2-20261211T034627/verdict.txt` 16/16 (box shown, No closes, shell cwd, panel manager opens blocked) | met |
| 3 | Relaunching a blocked directory shows the box stating it was previously blocked | `a_previously_blocked_directory_says_so_and_offers_to_allow`; dialog copy `Agents were previously blocked in this directory. Allow them now?`; live: `trust2-20261211T034627` checks "a blocked directory re-asks on relaunch" and "the row states the block on relaunch before any answer" | met |
| 4 | A new worktree of an allowed directory does not ask | `new_worktree_inherits_allowed_state_only_through_common_dir`; `a_linked_worktree_inherits_the_allowed_launch_directory`; negative: `denied_state_is_never_inherited`, `explicitly_denied_worktree_wins_over_allowed_checkout`, `exact_unanswered_row_wins_over_allowed_family` | met (unit-proven; no live worktree receipt) |
| 5 | No rendered surface says "workspace" where it means the project | §4.1 inventory with old/new values and the commits that made each change; refusal and toast guards green at HEAD | met |
| 6 | A live `tui-test` receipt proves 1–3 in an isolated home | External receipts `trust-20261211T014253`, `trust-20261211T015632`, `trust-20261211T020405`, `trust2-20261211T032105`, `trust2-20261211T034627` (16/16), `trust2-20261211T035830`, `probe-*`; see §4.5 | met (historical binary; limits in §4.5) |

## 4. Closure evidence (§15)

### 4.1 Rendered-copy inventory (old → new)

All copy changes are strings only; no durable identifier was renamed. Source commits:
`f93114ac2` (WP-F), `f7b2d398f` (panels), `064fab742` (picker), `32e28b46d` (terminal and
header), with the pinning tests updated in the same commits.

| Surface / file | Old value | New value |
|---|---|---|
| Command palette action (`input.rs`, `app/mod.rs`) | `Open Workspace view (selected-project chat)` | `Open Project view (selected-project chat)` |
| Status strip segment (`app/render.rs`) | ` workspace ` | ` project ` |
| Editor panel title (`app/render.rs`) | ` Editor (/open <workspace-relative path> · Esc leaves) ` | ` Editor (/open <project-relative path> · Esc leaves) ` |
| Workspace view closed (`app/render.rs`, workspace view) | `Workspace closed — /projects to open` | `Project view closed — /projects to open` |
| Dashboard summary count (`app/render.rs`) | ` workspaces` | ` projects` |
| Launch/header line (`app/render.rs`) | ` Workspace: {name} ({workspace_id})` | ` Project: {name} ({workspace_id})` |
| Header fallback label (`app/render.rs`) | `"workspace"` | `"project"` |
| Side-panel title (`panels/mod.rs`) | `WORKSPACE` | `PROJECTS` |
| Side-panel label (`panels/mod.rs`) | `Workspace` | `Projects` |
| Launch line (`app/render.rs`) | `{project_id} · workspace {workspace_id}` | `{project_id} · project {workspace_id}` |
| Workspace view title (`app/render.rs`) | ` Workspace (Esc leaves · Enter descends when prompt empty · Space expands) ` | ` Project view (Esc leaves · Enter descends when prompt empty · Space expands) ` |
| Dashboard loading (`app/render.rs`) | `Loading workspace…` | `Loading projects…` |
| Change-review refusal (`commands/change_review.rs`) | `applying this change requires an active workspace` | `applying this change requires an active project` |
| File-tree root label (`components/file_tree.rs`) | `Workspace: ` | `Project root: ` |
| File-tree root fallback (`components/file_tree.rs`) | `"workspace"` | `"project"` |
| File-tree loading (`components/file_tree.rs`) | `Scanning workspace…` | `Scanning project…` |
| File-tree empty (`components/file_tree.rs`) | `Empty workspace` | `Empty project` |
| Dashboard canonicalization error (`commands/workspace_dashboard.rs`) | `workspace canonicalization failed: {error}` | `project root canonicalization failed: {error}` |
| Change-review path reasons (`commands/workspace_dashboard.rs`) | `outside workspace` | `outside project` |
| Dashboard section (`components/dialogs/workspace_dashboard.rs`) | `Workspace` | `Projects` |
| Hosted file placeholder (`panels/hosted.rs`) | `the current workspace has no files` | `the current project has no files` |
| Hosted file empty text (`panels/hosted.rs`) | `No files in the current workspace.` | `No files in the current project.` |
| Project picker selection phase (`commands/project_picker.rs`) | `Choose Workspace` | `Choose Project` |
| Terminal header diagnostics (`interactive_terminal.rs`) | `workspace:   {id}` | `project:     {id}` |
| Task kind label (`task_lifecycle.rs`) | `Workspace` | `Project` |
| Terminal panel, no attachment (`panels/terminal.rs`) | ` no terminal attached to this workspace` | ` Starting terminal for this project` (starting) and ` No terminal process is running for this project` (idle / no create in flight) |

New S002 copy introduced (not an old→new rewrite): trust box `Allow agents to run in this project
directory?`, `Agents were previously blocked in this directory. Allow them now?`, `Agents are
allowed in this project directory.`; situational row `agents blocked in this project (allow in
Agent access)`.

Residual check at `a7c1204cf`: literal "workspace" remaining in `crates/codegg-tui/src` is
identifiers, persisted config keys, internal route/stream labels (`Route::Workspace`),
module docs, or S007's prompt-target refusals added in `cac168cd7` (`select the workspace
again`; `does not match the selected project and workspace`), which name project and workspace
as distinct identities. No rendering surface calls the project "workspace".

**Factual correction (2026-12-17, workorder 3 Goal 1 audit at `4155db565`).** The residual claim
above was measured against a non-exhaustive inventory. Production TUI string literals still
called the logical project "workspace" at sites the inventory did not cover — for example
`app/prompt_turn.rs` (`select the workspace again`), `app/project_session.rs`,
`app/state/execution_context.rs`, `commands/agents.rs`, `commands/agent_editor.rs`,
`commands/file_tree.rs`, `commands/project_init.rs`, `commands/editor.rs`, `command.rs`
(`Browse workspace files`), `runtime/command_dispatch.rs`, `components/editor.rs`,
`components/dialogs/session.rs`, `components/dialogs/task_schedule.rs` and
`state/work_orders.rs`. A `rust_test_scan.production_view` scan at `4155db565` measures 170
`workspace` literals in 99 path+symbol groups across `crates/codegg-tui/src` (test-only module
files excluded). Corrective plan S008 WP-B rewrites the project-meaning literals, records the
retained technical literals in `docs/project-vocabulary.toml`, and adds
`scripts/check_project_vocabulary.py` so the claim is machine-checked rather than
re-inventoried by hand. The historical claim above is preserved unchanged.

### 4.2 Resolver test matrix (`crates/codegg-core/src/project_agent_trust.rs`)

| Test | Property pinned |
|---|---|
| `migrate_creates_project_agent_trust_table` | The additive `project_agent_trust` table exists after migration (no backfill; absent means unanswered) |
| `recording_round_trips_each_state_and_decision_timestamp` | Recording and reading back preserves state and decision timestamp |
| `upsert_overwrites_state_and_moves_decided_at` | An answered box overwrites the previous answer and moves its timestamp |
| `explicitly_denied_worktree_wins_over_allowed_checkout` | A denied row for the directory beats an allowed family row |
| `new_worktree_inherits_allowed_state_only_through_common_dir` | A linked worktree inherits `allowed` only through the shared Git common directory |
| `denied_state_is_never_inherited` | `denied` never inherits to another directory |
| `exact_unanswered_row_wins_over_allowed_family` | An exact directory row that is `unanswered` beats an allowed family |
| `unknown_directory_resolves_to_unanswered` | A never-seen directory resolves to `unanswered` (fail closed) |
| `parse_rejects_unknown_state` | Unknown stored state text is rejected rather than guessed |

### 4.3 Enforcement and ordering matrix (`src/core/daemon_turns.rs`)

One gate, opening the `TurnSubmit` arm of `CoreDaemon::handle_turns_request`, covers every
entry path: wire `CoreRequest::TurnSubmit`, `CoreRequest::SessionPromptSubmit`
(`submit_prompt_with_human_shell_promotions`), queued delivery (`deliver_next_queued_prompt`),
resumed continuation (`submit_idle_continuation_turn`) and ACP prompt recursion. A delegated
subagent run executes inside an already-admitted parent turn and a scheduled agent turn
materializes a session for `TurnSubmit`, so neither has an independent admission to gate.

| Test (root package lib, `core::daemon::tests`) | Property pinned |
|---|---|
| `a_blocked_directory_refuses_the_ordinary_turn_before_the_agent_run` | A denied directory stops the wire `TurnSubmit` before the agent run |
| `an_unanswered_directory_refuses_the_ordinary_turn` | An unanswered directory refuses the ordinary turn |
| `the_stored_grant_alone_decides_whether_the_turn_runs` | The stored grant alone decides admission (allowed runs, denied/unanswered refuse) |
| `a_blocked_directory_refuses_a_session_prompt_submit` | `SessionPromptSubmit` is refused through the same gate |
| `a_blocked_directory_refuses_before_every_other_admission_check` | **Ordering test:** a blocked directory answers before every later admission precondition (a malformed reasoning label that would otherwise be admitted) |
| `a_linked_worktree_inherits_the_allowed_launch_directory` | A linked worktree of an allowed launch directory runs without its own answer |
| `a_blocked_directory_leaves_the_project_surfaces_working` | The terminal, editor, files and chat surfaces keep working while agents are blocked |

The pre-existing direct-submit, prompt-submit and queued-delivery tests are the `allowed`
control for three of the paths.

### 4.4 Startup ordering

`App::prepare_startup_panels` (`crates/codegg-tui/src/commands/startup_panels.rs`) is called in
the CLI startup path after the active project/workspace binding settles and
`ensure_tui_cmd_channel` succeeds, and before the event loop's first `render_app`. It calls
`commands::panels::load_visible_panel`, so a visible Terminal panel issues its create through
the normal panel path without taking focus or creating a session. When the core client is not yet
attached, the panel paints `Starting terminal for this project` and the preparation re-runs on
attachment; the idle copy is `No terminal process is running for this project`.

### 4.5 Live receipt path

External, read-only (outside this repository):
`/Users/davidbowman/projects/screenshots/noactivesession/receipts/`

- `trust-20261211T014253`, `trust-20261211T015632`, `trust-20261211T020405`: four frames each
  (`01-trust-box`, `02-denied`, `03-shell-pwd`, `04-panel-manager`) from two launches in one
  never-seen directory.
- `trust2-20261211T034627` (16/16 checks in `verdict.txt`; also `trust2-20261211T032105` and
  `trust2-20261211T035830`): `01-box`, `02-denied`, `03-shell`, `04-panels`, `05-submitted`,
  `06-reblocked`, `07-allowed` with `verdict.txt` recording: IDE opens in a never-seen
  directory; the box asks; "No" closes it; the row states the block after "No"; the Terminal
  shell cwd is the launch directory; the panel manager opens with agents blocked; the row still
  states the block after a refused submit; the refused turn never reached provider resolution;
  a blocked directory re-asks on relaunch; the row states the block on relaunch before any
  answer; "Yes" clears the stated block; and no frame says "not attached to this workspace",
  "no active session", "requires an active session", "No terminal process is running" or
  "Core client or command channel not available".
- `probe-20261211T020943`, `probe-20261211T021602`, `probe-20261211T021741`,
  `probe-allow-20261211T021137`: per-second row sampling traces that located the dropped-refusal
  composition bug fixed in `27abac7da`.

Limits: these receipts were captured on 2026-12-11 with the pre-candidate mixed-tree binary, not
at candidate HEAD. They prove the landed S002 behavior on the real path; the candidate-bound
evidence is the re-run test set in §5 plus the fresh never-seen-launch trust box in
`receipts/s007-live-r4/fresh/` (isolated HOME, candidate binary `ad5c91bf…`). No live
worktree-inheritance frame exists; §13.4 is unit-proven.

## 5. Verification executed at HEAD

Commands below ran on 2026-12-15 at candidate HEAD `a7c1204cf` (source identical to `3c5078a58`
and `330d767d4`), with logs under
`plans/closure/sessionless-ide-surface-corrective/evidence/s002-final-verification/`.

| Check | Result | Log |
|---|---|---|
| `cargo test -p codegg-core --lib -- project_agent_trust` | **9 passed; 0 failed** (2.76s) | `core-agent-trust.log` |
| `cargo test -p codegg-tui --lib -- agent_trust` | **4 passed; 0 failed** (2 command + 2 dialog tests) | `tui-agent-trust.log` |
| `cargo test -p codegg-tui --lib -- startup_load` | **1 passed; 0 failed** | `tui-startup-load.log` |
| `cargo test -p codegg-tui --lib -- launch_project` | **0 selected** — the plan's §11 filter matches no test member; the startup path is covered by `startup_load` and the terminal-absence family | `tui-launch-project.log` |
| `cargo test -p codegg --lib -- <each of the 7 daemon trust tests>` | **7/7 passed** (each 1 passed; 0 failed) | `daemon-trust-enforcement.log` |
| `cargo test -p codegg-tui --lib -- blocked_project` | **1 passed; 0 failed** | `tui-blocked-project.log` |
| `cargo test -p codegg-tui --test tui_render -- tui_terminal_absence` | **1 passed; 0 failed** | `tui-render-terminal-absence.log` |
| `cargo test -p codegg-tui --test interactive_process_attach_resume -- tui_terminal_workspace_routing` | **1 passed; 0 failed** (10.03s) | `interactive-attach-terminal-routing.log` |
| `python3 scripts/check_toast_disposition.py` | `toast-disposition ok: 556 site(s) across 55 file(s), 644 entr(ies)` | `receipts/s007-live-r4/verification/toast-guard.log` |
| `python3 scripts/check_toast_disposition.py --self-test` | passed (14 cases) | `receipts/s007-live-r4/verification/toast-guard-self-test.log` |
| `scripts/verify.sh quick` | **148 guards passed, 0 failed in 76.7s** at `330d767d4`; rerun after the closure edits: **148/0 in 77.5s** | `receipts/s007-live-r4/verification/verify-quick.log`; `evidence/closure-final/verify-quick.log` |
| Independent re-acceptance | **PASS**, S002 ready to close conditional on S007 (2026-12-15, HEAD `a7c1204cf`) | recorded in `007-status.md` |

`scripts/verify.sh full` was not run, per the plan's instruction. `cargo fmt` and the §11
`cargo check` trio were run during implementation and in earlier candidate verification; they
are not re-claimed here beyond the quick gate's workspace type-check and the formatting guard.

## 6. What is not claimed

- No candidate-HEAD live re-capture of the deny/relaunch flow: that proof is the 2026-12-11
  external receipts plus the tests re-run at HEAD; the candidate-bound live frames cover the
  never-seen-launch trust box (`s007-live-r4/fresh/`).
- No live worktree-inheritance frame; allow-only inheritance and non-inheritance of `denied` are
  unit-proven.
- `launch_project` selects no test; the plan's §11 command is recorded honestly rather than
  replaced with a claim it ran something.
- S001's F2 (Goal panel placeholder) is discharged by S006, not S002; S006's own §4.2 scoped
  exception is recorded in `006-status.md` and is not inherited as a claim here.

## 7. Roadmap disposition

S002 is closed 2026-12-15. S007, its last acceptance condition, closed the same day with
independent re-acceptance PASS. S001's corrective findings are both discharged (F1 by S005, F2 by
S006); S001's closure record `001-status.md` remains the historical finding record. S003 remains
a separate milestone (see the roadmap addendum §12). The roadmap row, registry rows and addendum
§12 are updated to point at this record and the `s007-live-r4` package.

## Source verification

2026-12-15 — verified on candidate HEAD `a7c1204cf90c4c92d1e047ee6099916ba9ec7292`:
`crates/codegg-core/src/project_agent_trust.rs` (`AgentTrustState`, `AgentTrustResolution`,
`ProjectAgentTrustStore::{new,record,state_for,resolve}` and its 9 tests),
`crates/codegg-tui/src/components/dialogs/project_agent_trust.rs`,
`crates/codegg-tui/src/commands/agent_trust.rs`,
`crates/codegg-tui/src/commands/startup_panels.rs::prepare_startup_panels`,
`crates/codegg-tui/src/commands/panels.rs::load_visible_panel`,
`crates/codegg-tui/src/panels/terminal.rs`,
`crates/codegg-tui/src/app/mod.rs::situational_facts`,
`crates/codegg-tui/src/app/turn_submit.rs` blocked-row tests,
`src/core/daemon_turns.rs` trust gate and its 7 tests,
`architecture/workspace.md` registration-on-first-use, the copy-inventory commits
`f93114ac2`, `f7b2d398f`, `064fab742`, `32e28b46d`, the external receipts under
`/Users/davidbowman/projects/screenshots/noactivesession/receipts/trust2-20261211T034627/`,
and the `s002-final-verification` logs. Re-derive symbols and counts before relying on them.

2026-12-17 — workorder 3 Goal 1 audit at `4155db565` re-measured the §4.1 residual paragraph
(170 `workspace` production literals in 99 path+symbol groups before S008 WP-B); the dated factual
correction above records the result. Re-derive with `python3 scripts/check_project_vocabulary.py --report`
after S008 WP-B lands.
