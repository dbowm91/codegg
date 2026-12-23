# Sessionless IDE surface corrective Milestone S008 — Closure Status

Status: closed 2026-12-18

Source implementation plan:

- `plans/implementation/sessionless-ide-surface-corrective/008-audit-corrective-toast-corpus-cross-session-and-project-vocabulary.md`

Source subsystem roadmap:

- `plans/subsystems/sessionless-ide-surface-corrective-addendum.md#7-milestones` (§12 milestone status table)

Authorizing decision:

- `plans/adrs/ADR-0087-cross-session-notifications-are-attention-scoped.md` (accepted 2026-12-10)

Repository baseline reviewed: `4155db565` on `feat/auto-20261217-8ab62ae2` (workorder 3 Goal 1 audit / S008 plan baseline, 2026-12-17)

Implementation commits:

- `850551cdc` — register S008 workorder-1 audit corrective and supersede S003
- `077d17764` — promote S008 to `ready for handoff` after review
- `cd5f4db24` — WP-A: dated factual correction to S002 closure §4.1 residual claim
- `31ea9cbbe` — WP-B: complete project-vocabulary copy and add production-literal guard
- `718753179` — WP-B: update copy pinning assertions
- `52fe2c4eb` — WP-C: audit toast corpus, enforce alert class, move prompt affordances
- `ef8270ad2` — WP-D: deliver cross-session attention notifications

Receipt package: `/Users/davidbowman/projects/screenshots/workorder3/receipts/s008-cross-session/`, captured 2026-12-18T04:31:44Z–04:32:05Z at clean HEAD `ef8270ad2688d70f2daa9620209b76f021242280` (binary SHA-256 `672248411bd0f896bd7a67c13f457d2433a4584a180c2cf264e89f93d0827b5a`); see `receipt.md`, `provenance.txt`, `driver.log`, `captures.log`.

## 1. Executive finding

S008 is complete and closed on 2026-12-18. All five work packages landed and the unclosed S003 toast-corpus/cross-session work plus the S002 WP-F residual project-vocabulary claim are discharged: every live production toast disposition is `alert` or a zero-count `removed` tombstone (guard/writer self-test 19 cases; current plain check `548 site(s) across 54 file(s), 651 entr(ies)`), rendered project-meaning "workspace" copy is rewritten and machine-checked against a recorded technical inventory (self-test 4 checks; current plain check `74 observed literal(s), 73 technical entry(ies), 99 removed tombstone(s)`), and an additive four-class attention notification now crosses sessions on the real daemon/client/tool path with a bounded content-free label, a render-time default-on `notifications.cross_session` gate, no replay or persistence, no origin double render, and no session switch.

The live two-session receipt at clean `ef8270ad2` shows the crossing warning toast `Agent question: alpha-project / WP-E origin session ready` in an observer attached to a different project/session without revealing the origin question text or switching sessions, and shows suppression of the crossing toast when `notifications.cross_session` is `false` while a second real `question_pending` row is persisted. The receipt was produced by the real product event path using a development-only loopback provider configured through normal provider settings; no mock or fixture code was added to the repository.

Every plan §11 verification command was run on the current tree and passed: `cargo fmt --all --check`, the affected-crate `cargo check`, the eight focused test commands in §11 plus four additional attention/cross-session/projection/render filters (including 58 toast, 11 root attention, 21 event-log and 4 TUI cross-session/attention tests), both disposition guards and their self-tests, skill/comment/test-portfolio/doc-budget/planning/legibility guards, `codegg validate --config codegg.example.jsonc` ("Configuration is valid: codegg.example.jsonc"), and `scripts/verify.sh quick` (149 plain guards passed, 0 failed in 85.1s; exit 0). `scripts/verify.sh full` was not run, on the standing instruction. The closure does not claim a full TUI library sweep green: the earlier WP-C sweep recorded 3922 run / 3918 passed / 4 failed / 1 skipped with four pre-existing baseline failures listed in §4 and §10; the post-WP-D focused suites and quick gate are green. One pre-existing session-event resubscription/replay behavior observed during WP-E driver development is recorded in §10 and in `receipt.md`; it is outside S008 and was not masked.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| AC1 (WP-C) — every live production toast disposition is `alert` or `removed` tombstone; guard rejects live non-alert production sites; `--self-test` passes; manifest updated only through sanctioned writer | `docs/toast-disposition.toml` 651 entries = 319 `alert` + 332 `removed`; `python3 scripts/check_toast_disposition.py` → `548 site(s) across 54 file(s), 651 entr(ies)`; `--self-test` → `19 cases`; WP-C audit table below records reviewed `transitions` decisions and writer-only updates | pass | Baseline 649 entries had 1 `echo`, 11 `repeated`, 10 `result`; after WP-C 650 entries / 318 alert / 332 removed; WP-D added the one crossing `alert` site (651 / 319 / 332) |
| AC2 (WP-C) — every live alert with guidance/key/usage/next-step tail reduced to its condition except two recorded value-enumeration sites; audit table in closure; three prompt-affordance sites no longer toast and still show state | WP-C audit table below: 22 baseline non-alert groups dispositioned (14 retired, 8 re-disposed), 15 retirements, 8 re-dispositions, 1 new alert, 1 expanded, 55 live alert entries with copy changes, 253 reviewed unchanged; value-enumeration sites `handle_shell_expand` / `dispatch_addressee_command` kept; render/lib tests for shell-ask composer affordance, armed stop hint and sessions cleanup confirmation | pass | `show_short_or_info` now always opens persistent `InfoDialog`; usage/echo/result toasts retired with persistent homes; `/doctor` pointer retained and recorded |
| AC3 (WP-D) — additive attention event with exactly four classes; daemon-owned forwarder publishes from live source events with bounded content-free origin label; no other class crosses | `crates/codegg-protocol/src/core.rs` `AttentionClass` + `CoreEvent::AttentionNotification`; `src/core/attention.rs::{attention_source,compose_attention_label,CoreDaemon::start_attention_forwarder}`; protocol 2 tests, root 11 tests incl. `source_events_map_to_the_four_attention_classes` and `attention_label_is_bounded_single_line_and_control_free`; `architecture/overview.md` CoreEvent variants 99→100 | pass | Label max 80 chars (project part max 44, session part max 32) with controls/whitespace normalized; ignores own attention and unclassified events |
| AC4 (WP-D) — `notifications.cross_session` defaults `true`, read at render time; off suppresses crossing toast with no replay later | `crates/codegg-config/src/schema.rs` `NotificationConfig.cross_session`; `notifications_cross_session_is_additive_and_defaults_absent`; `cross_session_gate_reads_config_defaulting_to_on`, `app_with_config_initializes_cross_session_gate`, `cross_session_gate_off_suppresses_attention_and_does_not_queue_it`; `codegg validate --config codegg.example.jsonc` valid; WP-E gate-off frame | pass | Gate refreshed by config watcher/modal reload via `App::apply_config_notifications`; off drops at receive time and queues nothing |
| AC5 (WP-D) — foreign-session render carries class+origin identity without switching; origin session no double render; burst collapses to one live toast | `attention_notification_renders_origin_label_and_never_switches_session`, `attention_notification_for_the_active_session_does_not_double_render`, `attention_burst_collapses_to_one_live_toast_and_keeps_history`, `attention_notification_does_not_rearm_the_working_watchdog`, `crossing_attention_toast_renders_class_phrase_and_origin_label`; WP-E `screens/crossing-toast.png` + `text/crossing-toast.txt` | pass | Action stays on the observer's own `beta-project` session; origin question text absent from observer frame |
| AC6 (WP-E) — live two-session `tui-test` receipt exists on real event path (including gate-off suppression), no mock left in production code, closure names the path | Receipt package `/Users/davidbowman/projects/screenshots/workorder3/receipts/s008-cross-session/`: `receipt.md` real-path statement, `screens/{crossing-toast,gate-off-suppressed,origin-question-one,origin-question-two}.png`, `text/*.txt`, `db/*.txt`, `driver/run-s008-wp-e.sh`, `provider/*`, `captures.log`, `provenance.txt`, `repo-mock-check.txt`; `db/counts.txt` question_pending=2, attention_notification=0; mock check no fixture markers in repo or production `src/`/`crates/` | pass | Same real daemon/client/provider/tool/attention path produced both gate-on and gate-off frames; development-only provider fixture lives outside repo |
| AC7 (WP-B) — rendered TUI copy no longer calls project "workspace"; retained technical literals recorded with reason; vocabulary guard passes with self-test; S002 closure §4.1 claim factually corrected | `docs/project-vocabulary.toml` current 172 entries = 73 `technical` + 99 `removed`; guard plain `74 observed literal(s), 73 technical entry(ies), 99 removed tombstone(s)`; `--self-test` → `4 checks`; WP-B old→new + technical tables below; `plans/closure/sessionless-ide-surface-corrective/002-status.md` dated factual correction (§4.1) and Source verification entry via `cd5f4db24` | pass | WP-C then retired the `commands/policy.rs` sandbox usage-tail technical entry to a tombstone and trimmed the retained `commands/run_rerun.rs` test-run-history literal; current guard counts reflect that |
| AC8 — registry/roadmap rows agree (S003 superseded, S004 receipt recorded, S008 status current) and no unrelated S001–S007 capability regressed | `cd5f4db24`/S008 registration/promotion commits reconciled rows; closure commit updates S008/S003/roadmap rows and changelog (§12); `003-toast-policy-and-cross-session-delivery.md` status line remains superseded; `cargo check` for affected crates and `scripts/verify.sh quick` pass; focused suites cover shared TUI/protocol/core/config paths | pass | No S008 change reopens S001–S007 production scope or durable identifiers; `verify.sh full` not run per standing instruction |

## 3. Production implementation evidence

### 3.1 WP-A planning-corpus reconciliation

- `850551cdc` registered S008 and superseded S003 in place: `plans/implementation/sessionless-ide-surface-corrective/003-toast-policy-and-cross-session-delivery.md` keeps its history unchanged and its status line names S008; `077d17764` promoted S008 to `ready for handoff` after review.
- `cd5f4db24` appended the dated 2026-12-17 factual correction to `plans/closure/sessionless-ide-surface-corrective/002-status.md` §4.1 (20 lines), preserving the historical residual paragraph and adding a Source verification entry. It records the measured 170 `workspace` production literals in 99 path+symbol groups at `4155db565` and points at the S008 WP-B inventory/guard instead of re-inventing it.
- The S008 registration/promotion commits reconciled registry and roadmap rows; the closure commit reconciles them to closed/S008-current (§12). `a7d25f7f3` (Goal 4 maintainability proposals) is the separate workorder 3 Goal 4 track, not S008 evidence.
- Guard: `python3 scripts/check_planning_corpus_authority.py` → `planning-corpus authority check passed` at the closure tree.

### 3.2 WP-B project-vocabulary completion and regression guard

Commit `31ea9cbbe` (43 files, 2,062 insertions, 204 deletions) rewrote rendered project-meaning copy across the TUI, added `scripts/check_project_vocabulary.py` (373 lines) with `--self-test` wiring in `scripts/verify.sh` and `.github/workflows/ci.yml`, recorded `docs/project-vocabulary.toml` (1,207 lines), and reconciled `docs/refusal-disposition.toml` through its sanctioned writer; `718753179` updated four copy-pinning test files. The guard scans production string/raw/byte literals under `crates/codegg-tui/src` (using `scripts/rust_test_scan.py`, excluding `#[cfg(test)]` and test-only modules), accepts recorded `technical` entries with reasons, rejects unrecorded or stale entries, and rejects reintroduction of a `removed` old copy. Documentation updated: `architecture/command.md`, `architecture/tui.md`, `docs/tui.md`.

At WP-B commit `31ea9cbbe` the guard reported `75 observed literal(s), 74 technical entry(ies), 98 removed tombstone(s)` (172 entries). WP-C then retired the `commands/policy.rs::dispatch_sandbox` usage-tail technical entry to a `removed` tombstone and trimmed the retained `commands/run_rerun.rs::apply_test_run_history_loaded` technical literal (see WP-C audit below), yielding current `74 observed literal(s), 73 technical entry(ies), 99 removed tombstone(s)`. Self-test output: `project-vocabulary self-test ok (4 checks)` — unrecorded production literal fails, stale technical entry fails, `cfg(test)` module/test-only file ignored, valid technical entry passes.

The WP-B audit snapshot follows (reproduced from `/Users/davidbowman/projects/screenshots/workorder3/audit/wp-b-copy-table.md`; heading levels demoted for inclusion here, snapshot counts preserved).

Checked 2026-12-17 against `plans/001-terminology-and-domain-model.md` (Workspace), the production TUI literal inventory, and `scripts/check_project_vocabulary.py`. The canonical exact-match inventory with per-literal reasons is `docs/project-vocabulary.toml`; the guard scans production (`#[cfg(test)]` and test-only modules excluded) string/raw/byte literals under `crates/codegg-tui/src` using `scripts/rust_test_scan.py`.

#### Manifest summary

- `docs/project-vocabulary.toml`: 172 entries = 74 `technical` live literals (75 observed occurrences) + 98 `removed` tombstones (94 unique old → new copy pairs).
- Guard: `python3 scripts/check_project_vocabulary.py` → `project-vocabulary ok: 75 observed literal(s), 74 technical entry(ies), 98 removed tombstone(s)`; `python3 scripts/check_project_vocabulary.py --self-test` passes 4 checks (unrecorded literal, stale entry, removed-copy reintroduction, technical justification).
- Every rendered project-meaning literal the baseline scan named as project copy was rewritten; retained `workspace` literals are technical domain terms, tokens or identifiers recorded with a reason below.

#### Old-to-new rendered copy

| Old copy | New copy | Sites |
|---|---|---|
| `Workspace registration must complete first` | `Checkout registration must complete first` | `app/mod.rs::commit_picker_registration_confirm` |
| `session workspace is being resolved; wait before starting new work` | `The session's project and checkout are still being resolved; wait before starting new work` | `app/project_session.rs::project_execution_context` |
| `The prompt target changed before submission; select the workspace again` | `The prompt target changed before submission; select the project again` | `app/prompt_turn.rs::send_prompt_with_target` |
| `The selected session does not match the selected project and workspace; prompt not sent` | `The selected session does not match the selected project; prompt not sent` | `app/prompt_turn.rs::send_prompt_with_target` |
| `active project has an empty workspace root` | `active project's checkout root is empty` | `app/state/execution_context.rs::from_tab` |
| `project '{}' has no resolved workspace root; select or restore the workspace before running this action` | `project '{}' has no resolved checkout root; select or restore its checkout before running this action` | `app/state/execution_context.rs::from_tab` |
| `workspace/worktree conflict` | `project/worktree conflict` | `app/state/work_orders.rs::attention_label` |
| `Browse workspace files` | `Browse project files` | `command.rs::built_in_commands` |
| `Open a workspace document in the editor view (/open <path>)` | `Open a project document in the editor view (/open <path>)` | `command.rs::built_in_commands` |
| `Agent actions need a resolved project and workspace ({error})` | `Agent actions need a resolved project and checkout ({error})` | `commands/agent_editor.rs::apply_agent_selection` |
| `the project's primary checkout is not known in this session — open the \ project's workspace view so the daemon reports it` | `the project's primary checkout is not known in this session — open the \ project view so the daemon reports it` | `commands/agent_editor.rs::unavailable` |
| `/reload requires a registered project and workspace` | `/reload requires a registered project and checkout` | `commands/agents.rs::refresh_assets_for_session` |
| `Cannot write document: the selected project has no bound workspace.` | `Cannot write document: the selected project has no bound checkout.` | `commands/editor.rs::create_file_in` |
| `Cannot delete document: the selected project has no bound workspace.` | `Cannot delete document: the selected project has no bound checkout.` | `commands/editor.rs::delete_file_in` |
| `Usage: /open <workspace-relative path> (e.g. /open src/lib.rs)` | `Usage: /open <project-relative path> (e.g. /open src/lib.rs)` | `commands/editor.rs::dispatch_open_document` |
| `Cannot move document: the selected project has no bound workspace.` | `Cannot move document: the selected project has no bound checkout.` | `commands/editor.rs::move_file_in` |
| `path escapes the workspace ('..' is not allowed); use a workspace-relative path` | `path escapes the project ('..' is not allowed); use a project-relative path` | `commands/editor.rs::normalize_relative_path` |
| `path must be workspace-relative, not absolute` | `path must be project-relative, not absolute` | `commands/editor.rs::normalize_relative_path` |
| `path must be workspace-relative, not drive-qualified` | `path must be project-relative, not drive-qualified` | `commands/editor.rs::normalize_relative_path` |
| `path resolves to the workspace root, not a file` | `path resolves to the project root, not a file` | `commands/editor.rs::normalize_relative_path` |
| `file picker: no usable workspace root ({error})` | `file picker: no usable project root ({error})` | `commands/editor.rs::open_editor_file_picker` |
| `file picker: the selected project has no canonical project/workspace binding` | `file picker: the selected project has no canonical checkout binding` | `commands/editor.rs::open_editor_file_picker` |
| `Cannot open document: the selected project has no bound workspace. \ Restore the workspace before opening a document.` | `Cannot open document: the selected project has no bound checkout. \ Restore the checkout before opening a document.` | `commands/editor.rs::open_editor_in` |
| `Cannot create document: the selected project has no bound workspace.` | `Cannot create document: the selected project has no bound checkout.` | `commands/editor.rs::open_editor_template_in` |
| `Cannot open document: the selected project has no bound workspace.` | `Cannot open document: the selected project has no bound checkout.` | `commands/editor.rs::open_editor_via_command` |
| `This result has no validated workspace-relative target` | `This result has no validated project-relative target` | `commands/editor.rs::open_selected_lsp_target` |
| ``:open` needs a workspace-relative path` | ``:open` needs a project-relative path` | `commands/editor.rs::run_editor_command` |
| `Cannot list files: the selected project has no canonical workspace binding.` | `Cannot list files: the selected project has no canonical checkout binding.` | `commands/file_tree.rs::rebuild` |
| `session has no workspace directory` | `session has no checkout directory` | `commands/git_sidebar.rs::start_refresh_git_sidebar` |
| `No interactive terminals in this workspace` | `No interactive terminals in this project` | `commands/interactive_terminal.rs::apply_terminal_list_finished` |
| `The active project has no canonical workspace binding; cannot create a terminal` | `The active project has no canonical checkout binding; cannot create a terminal` | `commands/interactive_terminal.rs::resolve_terminal_workspace` |
| `The current session has no canonical workspace binding; cannot create a terminal` | `The current session has no canonical checkout binding; cannot create a terminal` | `commands/interactive_terminal.rs::resolve_terminal_workspace` |
| `/init requires a registered project and workspace` | `/init requires a registered project and checkout` | `commands/project_init.rs::start_project_init_draft` |
| `Research access requires a resolved workspace root` | `Research access requires a resolved project root` | `commands/research.rs::resolve_research_root` |
| `Task workspace has multiple open tabs; history scope is ambiguous` | `Task project has multiple open tabs; history scope is ambiguous` | `commands/run_rerun.rs::capture_test_run_history_scope` |
| `The Task project workspace does not match its captured identity` | `The Task's project checkout does not match its captured identity` | `commands/run_rerun.rs::capture_test_run_history_scope` |
| `The Task project workspace is not available` | `The Task's project checkout is not available` | `commands/run_rerun.rs::capture_test_run_history_scope` |
| `The Task view has no captured workspace identity` | `The Task view has no captured checkout identity` | `commands/run_rerun.rs::capture_test_run_history_scope` |
| `The active project has no canonical workspace binding` | `The active project has no canonical checkout binding` | `commands/run_rerun.rs::capture_test_run_history_scope` |
| `Action session creation failed ({code}: {message}); an action session may remain for workspace {workspace_id}; rerun was not started` | `Action session creation failed ({code}: {message}); an action session may remain for project {workspace_id}; rerun was not started` | `commands/run_rerun.rs::create_locator_and_rerun` |
| `Action session creation request failed: {error}; an action session may remain for workspace {workspace_id}; rerun was not started` | `Action session creation request failed: {error}; an action session may remain for project {workspace_id}; rerun was not started` | `commands/run_rerun.rs::create_locator_and_rerun` |
| `An action session may remain for workspace {workspace_id}; rerun was not started` | `An action session may remain for project {workspace_id}; rerun was not started` | `commands/run_rerun.rs::create_locator_and_rerun` |
| `Rerun outcome is uncertain; retry is blocked to avoid a duplicate: {detail}. Retained action session {locator_id} remains for workspace {workspace_id}.` | `Rerun outcome is uncertain; retry is blocked to avoid a duplicate: {detail}. Retained action session {locator_id} remains for project {workspace_id}.` | `commands/run_rerun.rs::create_locator_and_rerun` |
| `Rerun refused: {detail}. Retained action session {locator_id} remains for workspace {workspace_id}.` | `Rerun refused: {detail}. Retained action session {locator_id} remains for project {workspace_id}.` | `commands/run_rerun.rs::create_locator_and_rerun` |
| `Unexpected response while creating the rerun action session; an action session may remain for workspace {workspace_id}; rerun was not started: {other:?}` | `Unexpected response while creating the rerun action session; an action session may remain for project {workspace_id}; rerun was not started: {other:?}` | `commands/run_rerun.rs::create_locator_and_rerun` |
| `The selected run's workspace could not be determined; open its project workspace before rerunning.` | `The selected run's checkout could not be determined; open its project checkout before rerunning.` | `commands/run_rerun.rs::resolve_rerun_workspace` |
| `The selected run's project workspace is not open; open its project before rerunning.` | `The selected run's checkout is not open; open its project before rerunning.` | `commands/run_rerun.rs::selected_workspace_context` |
| `The selected run's workspace has no project binding; reopen its project before rerunning.` | `The selected run's checkout has no project binding; reopen its project before rerunning.` | `commands/run_rerun.rs::selected_workspace_context` |
| `The selected run's workspace matches multiple project tabs; close one before rerunning.` | `The selected run's checkout matches multiple project tabs; close one before rerunning.` | `commands/run_rerun.rs::selected_workspace_context` |
| `Run history contains a run from a different workspace` | `Run history contains a run from a different checkout` | `commands/run_rerun.rs::validate_test_run_history_response` |
| `Run history response belongs to a different workspace` | `Run history response belongs to a different checkout` | `commands/run_rerun.rs::validate_test_run_history_response` |
| `The attached session is not bound to the selected project and workspace` | `The attached session is not bound to the selected project and checkout` | `commands/session_seam.rs::with_session` |
| `Could not switch sessions: daemon returned no canonical workspace root` | `Could not switch sessions: daemon returned no canonical checkout root` | `commands/sessions.rs::apply_session_activated` |
| `daemon returned a non-absolute session workspace root` | `daemon returned a non-absolute session checkout root` | `commands/sessions.rs::load_session_activation` |
| `session has no resolved workspace binding` | `session has no resolved checkout binding` | `commands/sessions.rs::load_session_activation` |
| `session workspace binding has no canonical directory` | `session checkout binding has no canonical directory` | `commands/sessions.rs::load_session_activation` |
| `session workspace binding is unavailable` | `session checkout binding is unavailable` | `commands/sessions.rs::load_session_activation` |
| `Shell output cannot be submitted from a different run or workspace` | `Shell output cannot be submitted from a different run or checkout` | `commands/shell.rs::handle_shell_ask` |
| `Shell output stayed private because the active run or workspace changed` | `Shell output stayed private because the active run or checkout changed` | `commands/shell.rs::handle_shell_event` |
| `Shell output cannot be promoted because its run or workspace binding changed` | `Shell output cannot be promoted because its run or checkout binding changed` | `commands/shell.rs::handle_shell_include_inner` |
| `daemon workspace` | `project checkout` | `commands/shell.rs::spawn_human_shell` |
| `human shell requires a selected daemon workspace and project` | `human shell requires a selected project and checkout` | `commands/shell.rs::spawn_human_shell` |
| `Spawning a subagent requires an active workspace.` | `Spawning a subagent requires an active checkout.` | `commands/tasks.rs::handle_spawn_subagent` |
| `Task listing requires a project workspace.` | `Task listing requires an active checkout.` | `commands/tasks.rs::start_list_tasks` |
| `Scheduling a task requires a project workspace.` | `Scheduling a task requires an active checkout.` | `commands/tasks.rs::start_task_schedule` |
| `Task workspace has multiple open tabs; refusing ambiguous materialization` | `Task project has multiple open tabs; refusing ambiguous materialization` | `commands/work_orders.rs::apply_task_project_materialized`<br>`commands/work_orders.rs::apply_task_schedule_project_materialized` |
| `Task workspace tab disappeared during materialization` | `Task project tab disappeared during materialization` | `commands/work_orders.rs::apply_task_project_materialized`<br>`commands/work_orders.rs::apply_task_schedule_project_materialized` |
| `Selected Task workspace has no registered workspace binding; choose a workspace again` | `Selected task has no registered checkout binding; choose a checkout again` | `commands/work_orders.rs::confirm_task_schedule_captured` |
| `Task workspace has multiple open tabs; close one to continue` | `Task project has multiple open tabs; close one to continue` | `commands/work_orders.rs::confirm_task_schedule_captured`<br>`commands/work_orders.rs::defer_task_view_action_if_needed`<br>`commands/work_orders.rs::open_task_by_id` |
| `Task workspace restoration is already in progress; task was not scheduled` | `Task project restoration is already in progress; task was not scheduled` | `commands/work_orders.rs::confirm_task_schedule_captured` |
| `Task view has no captured workspace identity; refusing to materialize a tab` | `Task view has no captured checkout identity; refusing to materialize a tab` | `commands/work_orders.rs::defer_task_view_action_if_needed` |
| `A Workspace project lookup is still awaiting completion.` | `Project lookup is still awaiting completion.` | `commands/workspace_dashboard.rs::fmt` |
| `No unambiguous registered workspace and root are available for this project.` | `No unambiguous registered checkout and root are available for this project.` | `commands/workspace_dashboard.rs::fmt` |
| `Workspace — j/k move, Enter reveal, n new session, i filter, Shift+X leaves` | `Project view — j/k move, Enter reveal, n new session, i filter, Shift+X leaves` | `commands/workspace_dashboard.rs::open_workspace_dashboard_inner` |
| `No project selected in Workspace; select a project first` | `No project selected; select a project first` | `commands/workspace_dashboard.rs::workspace_composer_context` |
| `Selected project '{selected}' has no resolved workspace root; select or restore the workspace before sending` | `Selected project '{selected}' has no resolved checkout root; select or restore its checkout before sending` | `commands/workspace_dashboard.rs::workspace_composer_context` |
| `Selected project/workspace has no resolved binding for '{selected}'; select the workspace again` | `Selected project '{selected}' has no resolved checkout binding; select a checkout before sending` | `commands/workspace_dashboard.rs::workspace_composer_context` |
| `Workspace view is not open; open /projects first` | `Project view is not open; open /projects first` | `commands/workspace_dashboard.rs::workspace_composer_context` |
| `this workspace` | `this checkout` | `components/dialogs/session.rs::label` |
| `Policy: {} · workspace: {}` | `Policy: {} · project: {}` | `components/dialogs/task_schedule.rs::render_sheet` |
| `No test runs found for this workspace.` | `No test runs found for this project.` | `components/dialogs/test_run_history.rs::render` |
| `Loading workspace…` | `Loading projects…` | `components/dialogs/workspace_dashboard.rs::render_dashboard` |
| `Several language servers are running for this workspace` | `Several language servers are running for this project` | `components/editor.rs::render_lsp_panel` |
| `outside workspace; display only` | `outside project; display only` | `components/editor.rs::render_lsp_panel` |
| `open the workspace diagnostic picker` | `open the project diagnostic picker` | `editor.rs::<module>` |
| `open the workspace symbol picker` | `open the project symbol picker` | `editor.rs::<module>` |
| `switch to file picker: this build has one workspace root, and `space f` opens it` | `switch to file picker: this build has one project root, and `space f` opens it` | `editor.rs::<module>` |
| `workspace diagnostics: no server capability backs a separate request; `space d` opens the panel` | `project diagnostics: no server capability backs a separate request; `space d` opens the panel` | `editor.rs::<module>` |
| `open a workspace-relative path` | `open a project-relative path` | `editor.rs::help` |
| `refusing to list workspace root {}: not a local directory; remote directory listing is unsupported` | `refusing to list project root {}: not a local directory; remote directory listing is unsupported` | `file_tree.rs::local_walk_root` |
| `refusing to list workspace root {}: not a readable local directory ({error}); remote directory listing is unsupported` | `refusing to list project root {}: not a readable local directory ({error}); remote directory listing is unsupported` | `file_tree.rs::local_walk_root` |
| `refusing to list workspace root {}: not an absolute local path; remote directory listing is unsupported` | `refusing to list project root {}: not an absolute local path; remote directory listing is unsupported` | `file_tree.rs::local_walk_root` |
| `refusing to list workspace root {}: the root itself is a symlink` | `refusing to list project root {}: the root itself is a symlink` | `file_tree.rs::local_walk_root` |
| `Checkpoint belongs to another workspace` | `Checkpoint belongs to another project` | `runtime/command_dispatch.rs::dispatch_tui_command` |

#### Technical terminology decisions

| Site | Literal | Reason |
|---|---|---|
| `app/mod.rs::build_remote_snapshot` | `workspace` | Serialized Route::Workspace discriminator in the remote snapshot; a route token, not copy. |
| `app/mod.rs::handle_remote_event` | `projection replay descriptor lacks session or workspace identity` | Diagnostic for a protocol replay descriptor missing its session_id or workspace_id field. |
| `app/render.rs::render_workspace_frame` | `Project: {} ({workspace_id})` | Labels the logical project and interpolates the concrete workspace_id identifier in parentheses. |
| `app/state/restore.rs::classify_entry` | `workspace {wid} not bound to project {pid}; dropping binding` | Restore diagnostic naming the concrete workspace id that failed to bind to the project; not user guidance. |
| `app/state/restore.rs::classify_entry` | `workspace_invalid` | Stable restoration classification token for an invalid workspace binding. |
| `command.rs::built_in_commands` | `Run supervised tests (/test, /test workspace, /test changed, /test package <name>, /test file <path>, /test previous, /test custom <command>); browse history with /test history` | Documents the /test workspace command selector, whose meaning is the concrete workspace scope. |
| `command.rs::built_in_commands` | `Select sandbox profile: read-only, workspace-write, or full-host (/sandbox [profile])` | Names the workspace-write sandbox profile token in the /sandbox description. |
| `command.rs::classify_domain` | `workspace` | Command-name classifier token mapping the /workspace spelling into the Project domain. |
| `command.rs::classify_domain` | `workspaces` | Command-name classifier token mapping the /workspaces spelling into the Project domain. |
| `commands/agent_editor.rs::split_scope_word` | `workspace` | Accepted agent-file scope word workspace (alias of worktree) selecting the concrete workspace scope; an input token. |
| `commands/agents.rs::cli_compat_context` | `workspace root is valid` | Invariant panic message for the CLI-compat AssetContext built with its workspace root. |
| `commands/agents.rs::format_agent_diff_for_root` | `workspace` | Rendered provenance token for AgentSourceKind::WorkspaceFile, the workspace-scoped agent file. |
| `commands/agents.rs::format_agent_show_for_root` | `workspace` | Rendered provenance token for AgentSourceKind::WorkspaceFile in the source stack. |
| `commands/agents.rs::format_agent_source` | `workspace` | Rendered provenance token for AgentSourceKind::WorkspaceFile, distinct from ProjectFile. |
| `commands/file_tree.rs::spawn_listing` | `daemon directory listing answered for a different workspace; discarded without rendering` | Protocol safety diagnostic naming the concrete workspace_id mismatch in the directory-listing response. |
| `commands/interactive_terminal.rs::apply_terminal_attach_finished` | `unknown-workspace` | Placeholder workspace id stored for a terminal handle the daemon knows but the TUI never registered. |
| `commands/lsp.rs::dispatch_lsp_cache_clear` | `Cache clear is scoped to the active session workspace; no root argument is accepted` | States the real cache scope: the concrete workspace bound to the active session, not a path argument. |
| `commands/plugin_management.rs::show_plugins` | `Activation defaults globally; workspace-scoped overrides are available through the management API.` | Names the real workspace-scoped plugin override feature, which is distinct from global activation. |
| `commands/plugins.rs::resolve_scoped_cwd` | `plugin command cwd escapes workspace root: {}` | Path-containment error naming the concrete workspace root the plugin command cwd escaped. |
| `commands/plugins.rs::resolve_scoped_cwd` | `workspace root is unavailable: {error}` | Path-resolution error naming the concrete workspace root passed to the plugin command resolver. |
| `commands/policy.rs::dispatch_sandbox` | `{} (usage: /sandbox [read-only\|workspace-write\|full-host])` | Documents the workspace-write sandbox profile token in the usage line. |
| `commands/primary_projection.rs::apply_subscribed` | `Projection descriptor lacks workspace identity` | Internal guard naming the missing workspace_id field on the projection descriptor. |
| `commands/project_picker.rs::apply_project_get_loaded` | `Project has no workspaces — using compat fallback` | Diagnostic stating ProjectGet.workspaces is empty; workspaces are the project's concrete checkout records. |
| `commands/project_picker.rs::apply_project_get_loaded` | `Workspace has empty id` | Picker validation error for a concrete workspace record whose workspace_id is empty. |
| `commands/project_picker.rs::ensure_bound_project_context` | `unexpected workspace response: {other:?}` | Reports an unexpected response to the WorkspaceRegister core request; names the protocol operation. |
| `commands/project_picker.rs::ensure_bound_project_context` | `workspace registration failed ({code}): {message}` | Reports failure of the WorkspaceRegister core request by code and message. |
| `commands/project_picker.rs::ensure_bound_project_context` | `workspace registration request failed: {error}` | Reports transport failure of the WorkspaceRegister core request. |
| `commands/project_picker.rs::ensure_bound_project_context` | `workspace-open-{}` | Correlation request id prefix for the WorkspaceRegister core request. |
| `commands/prompt.rs::apply_session_create_for_prompt` | `SessionCreate returned a session outside the captured workspace` | Response guard comparing the created session's concrete workspace id with the captured workspace. |
| `commands/run_rerun.rs::apply_test_run_history_loaded` | `Test-run history workspace identity is unavailable; reopen /test history.` | Names the missing route workspace_id identity used to scope test-run history. |
| `commands/run_rerun.rs::create_locator_and_rerun` | `Action session creation failed ({code}: {message}); an action session may remain for project {workspace_id}; rerun was not started` | Reports the retained action-session project label while interpolating the concrete {workspace_id} identifier. |
| `commands/run_rerun.rs::create_locator_and_rerun` | `Action session creation request failed: {error}; an action session may remain for project {workspace_id}; rerun was not started` | Reports the retained action-session project label while interpolating the concrete {workspace_id} identifier. |
| `commands/run_rerun.rs::create_locator_and_rerun` | `An action session may remain for project {workspace_id}; rerun was not started` | Reports the retained action-session project label while interpolating the concrete {workspace_id} identifier. |
| `commands/run_rerun.rs::create_locator_and_rerun` | `Rerun outcome is uncertain; retry is blocked to avoid a duplicate: {detail}. Retained action session {locator_id} remains for project {workspace_id}.` | Reports the retained action-session project label while interpolating the concrete {workspace_id} identifier. |
| `commands/run_rerun.rs::create_locator_and_rerun` | `Rerun refused: {detail}. Retained action session {locator_id} remains for project {workspace_id}.` | Reports the retained action-session project label while interpolating the concrete {workspace_id} identifier. |
| `commands/run_rerun.rs::create_locator_and_rerun` | `Unexpected response while creating the rerun action session; an action session may remain for project {workspace_id}; rerun was not started: {other:?}` | Reports the retained action-session project label while interpolating the concrete {workspace_id} identifier. |
| `commands/session_seam.rs::apply_pending_session_create` | `SessionCreate returned a session outside the captured workspace` | Response guard comparing the created session's concrete workspace id with the captured workspace. |
| `commands/tasks.rs::handle_spawn_subagent` | `subagent-workspace-{}` | Correlation request id prefix for the WorkspaceRegister request that resolves the subagent workspace. |
| `commands/tasks.rs::handle_spawn_subagent` | `unexpected workspace response: {other:?}` | Reports an unexpected WorkspaceRegister response for the subagent spawn. |
| `commands/tasks.rs::handle_spawn_subagent` | `workspace registration failed: {e}` | Reports the failed WorkspaceRegister request for the subagent spawn. |
| `commands/test.rs::build_test_request` | `workspace` | Matches the TestScope::Workspace request scope string; a protocol scope token. |
| `commands/test.rs::parse_test_slash_args` | `workspace` | Parses the /test workspace selector (and ws alias); a command token. |
| `commands/test.rs::start_test_run` | `test-workspace-{}` | Correlation request id prefix for the WorkspaceRegister request made by a test run. |
| `commands/test.rs::start_test_run` | `unexpected workspace response: {other:?}` | Reports an unexpected WorkspaceRegister response for the test run. |
| `commands/test.rs::start_test_run` | `workspace registration failed: {e}` | Reports the failed WorkspaceRegister request for the test run. |
| `commands/work_orders.rs::apply_task_project_materialized` | `ProjectGet contains ambiguous entries for the captured workspace` | Names the duplicate concrete ProjectGet.workspaces entries matching the captured workspace_id. |
| `commands/work_orders.rs::apply_task_project_materialized` | `ProjectGet does not contain the Task view's captured workspace` | Names the missing concrete ProjectGet.workspaces record for the Task view's captured workspace_id. |
| `commands/work_orders.rs::apply_task_project_materialized` | `ProjectGet workspace has no usable canonical root` | Names the ProjectGet.workspaces record whose canonical_root is empty. |
| `commands/work_orders.rs::apply_task_schedule_project_materialized` | `ProjectGet contains ambiguous entries for the captured workspace` | Names the duplicate concrete ProjectGet.workspaces entries matching the Task schedule's captured workspace_id. |
| `commands/work_orders.rs::apply_task_schedule_project_materialized` | `ProjectGet does not contain the Task schedule's captured workspace` | Names the missing concrete ProjectGet.workspaces record for the Task schedule's captured workspace_id. |
| `commands/work_orders.rs::apply_task_schedule_project_materialized` | `ProjectGet workspace has no usable canonical root` | Names the ProjectGet.workspaces record whose canonical_root is empty for the Task schedule. |
| `commands/workspace_dashboard.rs::start_dashboard_refresh` | `workspace-dashboard-{request_id}-{}` | Protocol request id for the dashboard's project/workspace refresh call. |
| `commands/workspace_dashboard.rs::start_dashboard_refresh` | `workspace_dashboard_refresh` | Internal task label for the dashboard refresh task. |
| `commands/workspace_dashboard.rs::toggle_dashboard_expand` | `workspace_dashboard_expand` | Internal task label for the dashboard expand task. |
| `commands/workspace_view.rs::apply_branches_loaded` | `dropping stale workspace branch completion` | Internal stale-response diagnostic naming the workspace branch request completion. |
| `commands/workspace_view.rs::apply_launch_finished` | `dropping stale workspace launch completion` | Internal stale-response diagnostic naming the workspace launch completion. |
| `commands/workspace_view.rs::apply_project_loaded` | `dropping stale workspace ProjectGet completion` | Internal stale-response diagnostic naming the workspace ProjectGet completion. |
| `commands/workspace_view.rs::begin_launch` | `select a workspace or worktree, then n` | Guidance for the project dashboard tree, whose rows are the project's concrete workspaces and worktrees. |
| `commands/workspace_view.rs::begin_member_form` | `Reveal a workspace or open its team section first` | Names the concrete workspace row that must be revealed before adding a team member. |
| `commands/workspace_view.rs::fetch_branches` | `workspace-branches-{request_id}` | Correlation request id for the workspace branch listing. |
| `commands/workspace_view.rs::fetch_branches` | `workspace_branches` | Internal task label for the workspace branch listing. |
| `commands/workspace_view.rs::fetch_worktrees` | `workspace-worktrees-{request_id}` | Correlation request id for the workspace worktree listing. |
| `commands/workspace_view.rs::fetch_worktrees` | `workspace_worktrees` | Internal task label for the workspace worktree listing. |
| `commands/workspace_view.rs::start_project_workspaces_load` | `workspace-project-{view_instance_id}-{request_id}` | Correlation request id for loading a project's concrete workspace list. |
| `commands/workspace_view.rs::start_project_workspaces_load` | `workspace_project_workspaces` | Internal task label for loading a project's concrete workspace list. |
| `commands/workspace_view.rs::submit_launch` | `workspace-launch-{request_id}` | Correlation request id for launching a session in a concrete workspace. |
| `commands/workspace_view.rs::submit_launch` | `workspace_session_launch` | Internal task label for launching a session in a concrete workspace. |
| `commands/workspace_view.rs::visible_rows` | `loading workspaces...` | Tree row placeholder while the project's concrete workspace records load. |
| `commands/workspace_view.rs::visible_rows` | `no registered workspaces` | Tree row state when the project has no registered concrete workspace records. |
| `commands/workspace_view.rs::visible_rows` | `workspaces not loaded - l to load` | Tree row guidance for loading the project's concrete workspace records. |
| `components/dialogs/policy_selector.rs::<module>` | `workspace_write` | Policy selector option label spelling for SandboxProfile::WorkspaceWrite (the workspace-write profile token). |
| `components/file_tree.rs::root_label` | `{scope} · {workspace}` | Rust format template whose {workspace} placeholder holds the root directory name; the word is never rendered. |
| `components/status_segments.rs::sample` | `yolo / workspace-write` | Sample status text for the policy segment using the workspace-write sandbox profile token. |
| `panels/mod.rs::config_key` | `workspace` | Persisted config spelling of the SidePanelId::Workspace panel key; changing it would orphan existing hotkey bindings. |

#### WP-B post-WP-C reconciliation

WP-C's two vocabulary-manifest changes are recorded in §3.3 and in the current guard output above: `python3 scripts/check_project_vocabulary.py` → `project-vocabulary ok: 74 observed literal(s), 73 technical entry(ies), 99 removed tombstone(s)`; `--self-test` → 4 checks pass. `scripts/check_project_vocabulary.py` and its self-test are wired into `scripts/verify.sh` and CI; no guard was weakened and no manifest entry was hand-edited outside review.

### 3.3 WP-C toast corpus audit, class enforcement, and prompt-affordance moves

Commit `52fe2c4eb` (49 files, 1,337 insertions, 991 deletions) closed the toast disposition class to `alert` / `test` / `removed`, made `scripts/check_toast_disposition.py` reject any live production site outside `alert` (self-test 19 cases), extended its sanctioned writer `--write --decisions FILE` to accept `new` alert sites and reviewed `transitions` (re-disposition an existing live site to `alert` or retire an absent site to a zero-count `removed` tombstone with non-empty `messages`; refuses tombstone mutation/resurrection, retirement of a live site, stale-alert re-disposition, duplicates and test sites), and rewrote the manifest only through that writer. Of the 22 baseline non-alert production groups in plan §18.1, 14 were retired to tombstones and 8 re-disposed to `alert`; the `commands/shell.rs::begin_shell_ask` toast was retired to a composer prompt affordance; one new alert site (`commands/work_orders.rs::confirm_task_schedule_captured warning`) was recorded and one existing entry expanded from 1 to 2 sites (`app/plugin_ui.rs::apply_plugin_ui_effect warning`); 55 live alert entries had copy trimmed/revised, 253 were reviewed and kept unchanged, and 31 had only writer-refreshed message expressions for copy already landed in WP-B/normalization. `app/modal.rs::show_short_or_info` now always opens the persistent `InfoDialog`; the three prompt affordances are pinned by render/unit tests. The refusal disposition manifest was reconciled at WP-C through its sanctioned writer (`0 paired, 2 retired, 0 added, 0 rewritten`; plain guard recorded `99 observed site(s), 122 recorded entry(ies)` in the WP-C audit). Documentation updated: `architecture/tui.md`, `docs/tui.md`, `.opencode/skills/toast/SKILL.md`.

The WP-C audit snapshot follows (reproduced from `/Users/davidbowman/projects/screenshots/workorder3/audit/wp-c-toast-table.md`; heading levels demoted; counts and guard outputs are the WP-C commit snapshot before WP-D's one crossing alert site). Its Appendix lists every live production alert entry after WP-C (318) and why it was kept or revised; the only post-WP-C addition is the recorded crossing alert entry quoted in §3.4.

Checked 2026-12-18 on branch `feat/auto-20261217-8ab62ae2`, baseline `718753179` (WP-B committed) plus the uncommitted WP-C changes recorded here. Sources of record: `plans/implementation/sessionless-ide-surface-corrective/008-audit-corrective-toast-corpus-cross-session-and-project-vocabulary.md` §6/§7 WP-C/§10/§11/§13/§15/§18; `docs/toast-disposition.toml`; `scripts/check_toast_disposition.py`; `scripts/check_no_session_named_refusals.py`; `architecture/tui.md`; `docs/tui.md`; `.opencode/skills/toast/SKILL.md`.

#### Manifest summary — before and after

Derived by reading `git show HEAD:docs/toast-disposition.toml` and the current `docs/toast-disposition.toml` with Python `tomllib` (no regex scan of Rust). The manifest was written only through `python3 scripts/check_toast_disposition.py --write --decisions <file>`; transition decisions were reviewed JSON (`new` for the one new alert site, `transitions` for the 8 re-dispositions and 15 retirements).

| Measure | Baseline `718753179` | After WP-C |
|---|---:|---:|
| Entries | 649 | 650 |
| `alert` entries (sites) | 310 (538) | 318 (547) |
| `echo` entries | 1 | 0 |
| `repeated` entries | 11 | 0 |
| `result` entries | 10 | 0 |
| `test` entries | 0 | 0 |
| `removed` tombstones | 317 (562 recorded message expressions) | 332 (584 recorded message expressions) |
| Live production groups | 332 | 318 |
| Live production sites | 565 | 547 |
| Live production dispositions outside `alert` | 22 groups / 35 sites | 0 |

WP-C changes behind those numbers: **15** baseline live entries retired to `removed` tombstones (the 14 §18.1 non-alert groups retired below plus the `begin_shell_ask` alert); **8** live non-alert groups re-disposed to `alert`; **1** new alert site (`commands/work_orders.rs::confirm_task_schedule_captured warning`); **1** existing alert entry expanded from 1 to 2 sites (`app/plugin_ui.rs::apply_plugin_ui_effect warning`, the explicit capability-gate warning); **55** live alert entries whose recorded copy changed in WP-C (listed below); **31** live entries whose manifest message expressions were refreshed by the writer for copy already landed at HEAD (WP-B) or whitespace/order normalization without a WP-C source change; **253** live alert entries reviewed and kept unchanged. No stale live entry was silently dropped: the only baseline alert key absent from current alerts is `commands/shell.rs::begin_shell_ask info`, and it is a zero-count tombstone.

#### Audit table — baseline non-alert production groups (class → site → disposition → persistent home)

All 22 §18.1 groups are accounted for (14 retired, 8 re-disposed); `begin_shell_ask` is the additional §18.2/§7 prompt-affordance retirement. Every destination is either a retained `alert` whose copy states the condition or a zero-count `removed` tombstone naming a persistent surface or log record. No removed site lost its only signal.

| Baseline class | Site (`path::symbol` constructor, count) | New disposition | Persistent home / evidence |
|---|---|---|---|
| echo | `app/mod.rs::cancel` info (1) — "Shell question cancelled" | `removed` tombstone | Cancelling clears the pending shell-ask composer affordance (badge, placeholder, hint) in place; no transient echo. |
| result | `app/modal.rs::show_short_or_info` info (1) — `&joined` | `removed` tombstone | The short-toast branch was deleted; every call now always opens the persistent `InfoDialog` via `open_info_dialog(info_type, lines)` (Tests and call-site list below). |
| repeated | `commands/chat.rs::show_chat` info (2) — project/refusal guidance | `removed` tombstone | Refusals are recorded as log records with `tracing::info!` (`chat command refused...`, structured `%refusal`); the chat surface/refusal path carries state. |
| repeated | `commands/control.rs::report_control_unavailable` warning (1) | `alert` (re-disposed) | Retained alert history; copy unchanged and condition-only (session control unavailable — not found or not authorized). |
| repeated | `commands/lsp.rs::show_lsp_unavailable` info (1) | `alert` (re-disposed) | Retained alert history; copy unchanged ("LSP not available"). |
| repeated | `commands/memory.rs::start_memory_forget` warning (1) | `removed` tombstone | Usage opens the persistent `InfoDialog` (`Dialog::Usage`) through `show_short_or_info(InfoType::Usage, ...)`: `Usage: /memory forget <id>`. |
| repeated | `commands/memory.rs::start_memory_remember` warning (1) | `removed` tombstone | Same persistent Usage dialog: `Usage: /memory remember <text>`. |
| repeated | `commands/memory.rs::start_memory_search` warning (1) | `removed` tombstone | Same persistent Usage dialog: `Usage: /memory search <query>`. |
| repeated | `commands/observe.rs::report_observation_denied` warning (1) | `alert` (re-disposed) | Retained alert history; authorization refusal copy unchanged. |
| repeated | `commands/panels.rs::report_hotkey_save_failure` error (1) | `alert` (re-disposed) | Retained alert history; write failure copy `Hotkey not saved: {error}` unchanged. |
| repeated | `commands/panels.rs::report_layout_save_failure` error (1) | `alert` (re-disposed) | Retained alert history; write failure copy `Layout not saved: {error}` unchanged. |
| repeated | `commands/queue.rs::report_queue_unavailable` error (1) | `alert` (re-disposed) | Retained alert history; failure copy unchanged (`Prompt queue unavailable: no core connection`). |
| repeated | `commands/research.rs::report_section_failure` warning (1) | `alert` (re-disposed) | Retained alert history; section failure copy unchanged. |
| result | `commands/sessions.rs::start_empty_cleanup` warning (1) | `removed` tombstone | Sessions dialog renders the armed cleanup confirmation in place: `delete {count} empty session(s)? C again confirms`; render test below. |
| result | `commands/shell.rs::handle_shell_list` warning (1) | `alert` (re-disposed) | Retained alert history; failure copy unchanged ("The daemon's shell command list is unavailable"). |
| result | `commands/turn_control.rs::toggle_stop_or_resume` info (1) | `removed` tombstone | Persistent key-hint row renders the armed stop confirmation between the two presses; render test below asserts no toast. |
| result | `app/mod.rs::run_composer_claim` info (2) — undo/redo echoes | `removed` tombstone | The composer buffer itself shows the edit/no-op; undo/redo stay silent and only the existing debug trace remains. |
| result | `commands/agent_editor.rs::apply_agent_selection` info (1) | `removed` tombstone | Removing an override closes the editor and the reloaded agent rows are the persistent result. |
| result | `commands/agent_editor.rs::disable_or_delete_agent` info (3) | `removed` tombstone | Reloaded agent rows show the disabled/deleted/removed-override state; the action is the persisted state. |
| result | `commands/agent_editor.rs::re_enable_agent` info (2) | `removed` tombstone | Removing a disable override reloads the rows; the file-open fallback opens the file instead of toasting. |
| result | `commands/agent_editor.rs::move_agent_file` info (1) | `removed` tombstone | A same-directory move is a no-op and returns silently; the agent rows show the location. |
| result | `commands/panels.rs::dock_open_box` info (1) | `removed` tombstone | The moved panel and vacated edge are visible in the layout; `describe_vacated` was deleted with the toast. |
| alert (prompt affordance) | `commands/shell.rs::begin_shell_ask` info (1) — §18.2 prompt move | `removed` tombstone | Composer prompt affordance (badge, placeholder, hint) carries the pending shell ask; focused render/unit tests below. |

Tombstone `messages` in `docs/toast-disposition.toml` are informational (guard header) and record the expressions supplied at retirement; where the baseline manifest's prior wording differed from the immediate pre-WP-C source copy for the memory usage toasts (`Usage: /memory-search <query>` vs source `Usage: /memory search <query>`; `Usage: /memory-forget <id>` vs source `Usage: /memory forget <id>`), the actual removed copy is the source copy shown in this table and the old-to-new tables below.

#### `show_short_or_info` call-site inspection and persistent InfoDialog outcomes

`app/modal.rs::show_short_or_info` now only calls `self.open_info_dialog(info_type, lines)`. `components/dialogs/info.rs::dialog_type_for_info_type` maps `Usage → Dialog::Usage`, `Context → Dialog::Context`, `DoctorReport → Dialog::DoctorReport`, `MemoryResults → Dialog::MemoryResults`, `TaskList → Dialog::TaskList`, `Stats → Dialog::Stats`; no short-output toast branch remains.

| Call-site surface | Outcome after WP-C | Evidence |
|---|---|---|
| `commands/memory.rs` usage and result output | Persistent `Usage`/`MemoryResults` InfoDialog; usage toasts retired as tombstones | `async_cmd_tests::apply_memory_result_opens_memory_dialog`; manifest tombstones `start_memory_forget/remember/search` |
| `/doctor` output | Persistent `DoctorReport` InfoDialog | `async_cmd_tests::apply_doctor_result_opens_report` |
| `/lsp` usage, stop, cache-clear, report and context output | Persistent `Usage`/`Context` InfoDialog; no toast | `app::lsp_command_dispatch_tests` missing-arg tests use `assert_lsp_usage`; `lsp_stop_no_args_opens_report`, `lsp_stop_all_opens_report`, `lsp_cache_clear_no_args_opens_report`, `lsp_cache_clear_with_root_opens_report` use `assert_lsp_report` |
| Plugin stdout fallback, diagnostics and `EmitChat` | Persistent `InfoDialog` via `show_short_or_info(Stats, …)`; short stdout no longer toasts | `commands/plugins.rs::tests::{stdout_fallback_short_opens_info_dialog, emit_chat_short_block_opens_info_dialog}`; diagnostics test reads InfoDialog |
| Capability-gate degradation (`app/plugin_ui.rs::apply_plugin_ui_effect`) | Explicit `alert` warning `.warning(&summary)` — the rejected instruction is missable; existing warning entry expanded 1→2 sites | Manifest entry now count 2, messages `&summary`, `&toast.message` |
| `/snippet` title ambiguity | Persistent usage dialog; no toast | `commands/snippet.rs` ambiguity test reads InfoDialog + asserts `toasts.is_empty()` |
| `/open` usage and `/review-change` usage | Persistent `Usage` dialog; no toast | `commands/dispatch_tests.rs` `/open` test; `app/command_argument_tests.rs` review-change test (`info_dialog_text`) |
| Test-run history usage error | Persistent InfoDialog | `commands/run_rerun.rs` history-usage test |
| Task creation/schedule report and `Run now` summary | Persistent `TaskList` InfoDialog | `commands/work_orders.rs` two creation tests read TaskList content (`Task wo-creat created`, `Run now`) |
| Task model fallback (`confirm_task_schedule_captured`) | Explicit alert `.warning(&notice)` — model substitution is missable; new alert site recorded through writer | Manifest entry `commands/work_orders.rs::confirm_task_schedule_captured warning` count 1, `&notice` |
| Project view open announcement (`open_workspace_dashboard_inner`) | Removed entirely; the view title carries its key hints and the helper was merged into `open_workspace_dashboard` | Pre-existing tombstone retained; 2 stale refusal-manifest entries retired via writer |

#### Prompt-affordance moves and render tests

| Site | Removed toast copy | Persistent affordance | Test pinning the affordance |
|---|---|---|---|
| `commands/shell.rs::begin_shell_ask` | `Ask a question about shell run {id} and press Enter; Esc cancels` | Composer destination badge `ASK #{id}` (warning style), placeholder `Ask about shell run {id}… (Enter sends · Esc cancels)`, hint row `Enter ask about shell run {id}` + `Esc cancel`; fresh draft starts clear of the ask (`app/render.rs::render_prompt`, `app/mod.rs::composer_hint_text_bounded`) | `tui_render::tui_main_buffer::a_pending_shell_ask_arms_the_composer_badge_placeholder_and_hint`; `commands::shell::shell_ask_arm_tests::arming_a_shell_ask_moves_to_the_composer_without_a_toast` |
| `commands/sessions.rs::start_empty_cleanup` | `Press C again to delete {count} empty session(s); the active session is kept` | Sessions dialog armed cleanup line `delete {count} empty session(s)? C again confirms` (existing surface `components/dialogs/session.rs`) | `components::dialogs::session::dialog_frame::the_armed_empty_cleanup_renders_its_count_and_confirming_key` |
| `commands/turn_control.rs::toggle_stop_or_resume` | `press {key_label} again to stop agent` | Persistent key-hint row between the two presses (existing `app/mod.rs::llm_buffer_key_hints`) | `tui_render::tui_main_buffer::the_stop_confirmation_is_visible_between_the_two_presses` (extended to assert `toasts.is_empty()`) |

#### Live alert review — changed copy and kept alerts

Every live production entry carries disposition `alert`. This section records every copy change made to a live alert or to the refusal/helper message carried by an alert, and the reasons for entries kept unchanged. The Appendix lists all 318 live entries with their status.

##### Live alert copy changes in WP-C (old → new)

| Site | Old copy | New copy |
|---|---|---|
| `app/input.rs::process_msg` warning | This daemon does not support loading older chat history — restart or upgrade the daemon | This daemon does not support loading older chat history |
| `app/mod.rs::apply_shell_promotion_staged` warning | This shell promotion was already consumed or expired; review the composer before retrying | This shell promotion was already consumed or expired |
| `app/mod.rs::apply_subagent_rows` warning | That subagent finished, so your next prompt starts a normal turn again. | That subagent finished; the addressee was cleared. |
| `app/mod.rs::enqueue_tui_command` error | Unable to queue TUI command; please retry | Unable to queue TUI command |
| `app/mod.rs::open_subagent_tab` info | Subagent tab limit reached — close a tab with Shift+X to open another | Subagent tab limit reached |
| `app/mod.rs::open_pending_permission_for_message` warning | Queued approval moved to the front — answer the open request first. | Queued approval moved to the front |
| `app/mod.rs::refuse_permission_response_while_observing` warning | Observer mode is read-only — permission answers are disabled while observing. Use /stop-observing to resume control. | Observer mode is read-only — permission answers are disabled while observing. |
| `app/mod.rs::submit_question_answers` warning | Observer mode is read-only — question answers are disabled while observing. Use /stop-observing to resume control. | Observer mode is read-only — question answers are disabled while observing. |
| `app/project_session.rs::invalidate_pending_session_submit` warning | Session creation was interrupted; review the prompt and press Enter to retry | Session creation was interrupted |
| `app/project_session.rs::invalidate_pending_session_submit` warning | Turn submission was interrupted; review the prompt and press Enter to retry | Turn submission was interrupted |
| `app/prompt_turn.rs::send_prompt_with_target` error (two copies) | The prompt target changed before submission; select the project again | The prompt target changed before submission |
| `commands/agent_editor.rs::apply_agent_selection` warning | `{name}` is a built-in and has no file to move — press `e` to write an override | `{name}` is a built-in and has no file to move |
| `commands/agent_editor.rs::re_enable_agent` warning | `{}` is disabled in configuration, not in a file — edit the config to re-enable it | `{}` is disabled in configuration, not in a file |
| `commands/agent_editor.rs::move_agent_file` warning | `{}` is a built-in and has no file to move — override it with `e` instead | `{}` is a built-in and has no file to move |
| `commands/change_review.rs::reload_editor_after_apply` warning | The applied file changed on disk and this buffer still has unsaved edits — save or reload before editing it further | The applied file changed on disk and this buffer still has unsaved edits |
| `commands/editor.rs::open_document_as_tab` warning | Cannot open document: the file tab limit is reached - close a tab with Shift+X | Cannot open document: the file tab limit is reached |
| `commands/editor.rs::open_editor_in` warning | Cannot open document: the selected project has no bound checkout. Restore the checkout before opening a document. | Cannot open document: the selected project has no bound checkout. |
| `commands/editor.rs::start_editor_lsp_read` warning | LSP is unavailable: open a project document first | LSP is unavailable: no project document is open |
| `commands/editor.rs::start_editor_completion` warning | Completion needs an open project document — open a file first | Completion needs an open project document |
| `commands/interactive_terminal.rs::apply_terminal_create_finished` warning | Terminal created but the TUI view is full; use /terminal list | Terminal created but the TUI view is full |
| `commands/interactive_terminal.rs::apply_terminal_attach_finished` warning | Terminal requires resync; use /terminal resume to follow live output | Terminal requires resync |
| `commands/interactive_terminal.rs::apply_terminal_resume_finished` warning | Terminal requires resync; use /terminal resume to follow live output | Terminal requires resync |
| `commands/interactive_terminal.rs::start_terminal_resume` warning | No terminal selected; use /terminal list then /terminal attach <handle> | No terminal selected |
| `commands/interactive_terminal.rs::start_terminal_resume` warning | Terminal {handle} has no attachment; use /terminal attach {handle} | Terminal {handle} has no attachment |
| `commands/interactive_terminal.rs::start_terminal_detach` warning | No terminal selected; choose a terminal from /terminal list first | No terminal selected |
| `commands/interactive_terminal.rs::start_terminal_terminate` warning | No terminal selected; choose a terminal from /terminal list first | No terminal selected |
| `commands/interactive_terminal.rs::start_terminal_terminate` warning | Terminal {handle} has no attachment; attach before terminating | Terminal {handle} has no attachment |
| `commands/interactive_terminal.rs::handle_terminal_show` warning | Unknown terminal {handle}; use /terminal list | Unknown terminal {handle} |
| `commands/interactive_terminal.rs::focus_terminal` warning | No terminal selected; use /terminal list then /terminal focus <handle> | No terminal selected |
| `commands/interactive_terminal.rs::focus_terminal` warning | Cannot focus {handle}: attach a live terminal first (/terminal attach {handle}) | Cannot focus {handle}: no live terminal is attached |
| `commands/interactive_terminal.rs::focus_terminal_panel` warning | That terminal is gone — press i for a new shell | That terminal is gone |
| `commands/interactive_terminal.rs::dispatch_terminal` warning | That terminal is gone — /terminal list to see the rest | That terminal is gone |
| `commands/observe.rs::dispatch_observe` error | No project is selected; choose a project first. | No project is selected. |
| `commands/policy.rs::apply_policy_updated` warning | Runtime policy updated: {}. Effective state differs from the request — see /policy. | Runtime policy updated: {}. Effective state differs from the request. |
| `commands/policy.rs::dispatch_approval` warning | {} (usage: /approval [interactive\|automatic\|yolo]) | {e} (raw parse error; usage tail removed) |
| `commands/policy.rs::dispatch_network` warning | Restoring network access requires `/network unrestricted confirm`. | Restoring network access requires confirmation. |
| `commands/policy.rs::dispatch_network` warning | Unknown network policy (usage: /network [offline\|unrestricted confirm]) | Unknown network policy |
| `commands/policy.rs::dispatch_sandbox` warning | {} (usage: /sandbox [read-only\|workspace-write\|full-host]) | {e} (raw parse error; usage tail removed) |
| `commands/presence.rs::resolve_collaborator_project` error | No project is selected; choose a project first. | No project is selected. |
| `commands/project_picker.rs::open_or_focus_project` error | Project tab limit reached ({}). Close another tab to open this project. | Project tab limit reached ({}). |
| `commands/run_rerun.rs::apply_test_run_history_loaded` error | Test-run history workspace identity is unavailable; reopen /test history. | Test-run history workspace identity is unavailable. |
| `commands/security.rs::dispatch_security_review` warning | Security review already running. Wait for it to finish or cancel it. | Security review already running |
| `commands/security.rs::dispatch_security_review_show` warning | No security review result available yet. Run /security-review first. | No security review result available yet |
| `commands/shell.rs::stage_remote_shell_projection` info | Redacted shell evidence is in the composer; submit it to send it to the remote session | Redacted shell evidence is in the composer |
| `commands/shell.rs::submit_shell_ask_standalone` error | Shell question was not submitted; retry when the remote connection is ready: {error} | Shell question was not submitted: {error} |
| `commands/subagent_steer.rs::arm_addressee_from_focused_tab` warning | Open a subagent tab first — there is no focused run. | There is no focused run. |
| `commands/team.rs::apply_team_token_created` info | Token {} minted while another project is active; credential withheld — reconcile with /team tokens {} (revoke + re-issue for a new credential) | Token {} minted while another project is active; credential withheld |
| `commands/team.rs::apply_team_token_created` warning | Token created but the one-time response was unusable; reconcile with /team tokens | Token created but the one-time response was unusable |
| `commands/team.rs::apply_team_token_created` warning | Token created but the one-time response was unusable ({error}); reconcile with /team tokens | Token created but the one-time response was unusable ({error}) |
| `commands/turn_control.rs::apply_retry_result` warning | The failed turn changed; run /retry again to retry the latest failure. | The failed turn changed. |
| `commands/turn_control.rs::stop` error | Cannot stop the agent: this turn has not reported an id yet. Try again in a moment. | Cannot stop the agent: this turn has not reported an id yet. |
| `commands/work_orders.rs::apply_lane_reordered` warning | Queue changed; retry | Queue changed |
| `commands/work_orders.rs::apply_trigger_created` warning | Task {short}: trigger setup incomplete ({error}); press t in the Task view to retry | Task {short}: trigger setup incomplete ({error}) |
| `commands/work_orders.rs::apply_trigger_created` warning | Trigger created but the one-time response was unusable ({error}); press T to rotate | Trigger created but the one-time response was unusable ({error}) |
| `commands/work_orders.rs::defer_task_view_action_if_needed` error | Task project has multiple open tabs; close one to continue | Task project has multiple open tabs |
| `commands/work_orders.rs::open_task_by_id` error | Task project has multiple open tabs; close one to continue | Task project has multiple open tabs |
| `commands/work_orders.rs::open_task_sheet_for_target` error | Task mode needs a project; choose a project first | Task mode needs a project |
| `commands/work_orders.rs::open_task_sheet_for_target` error | Selected project is unavailable; choose a project before scheduling a task | Selected project is unavailable |
| `commands/work_orders.rs::open_task_view_for_target` error | Task view needs a project; choose a project first | Task view needs a project |
| `commands/workspace_dashboard.rs::alert_no_workspace_project_selected` info | No project selected — select a project before chatting | No project selected |
| `commands/workspace_dashboard.rs::resume_pending_composer_target` error | No project is selected; choose a project first / No project is selected; choose a project first. | No project is selected. (both branches) |
| `runtime/app_events.rs::handle_routed_event` info | Permission request in inactive project; switch to that tab to respond. | Permission request in inactive project. |
| `runtime/app_events.rs::handle_routed_event` info | Question pending in inactive project; switch to that tab to answer. | Question pending in inactive project. |
| `runtime/app_events.rs::handle_routed_event` warning | Approval request for {target} could not be routed to an open tab; answering it requires reopening that session. | Approval request for {target} could not be routed to an open tab. |

`commands/work_orders.rs::confirm_task_schedule_captured` (new alert site) and `app/plugin_ui.rs::apply_plugin_ui_effect` (expanded to two sites) are described in the InfoDialog table above.

##### Refusal/helper copy carried into alerts (old → new)

| Site | Old copy | New copy |
|---|---|---|
| `app/state/execution_context.rs` (`ProjectExecutionContext`) | project '{}' has no resolved checkout root; select or restore its checkout before running this action | project '{}' has no resolved checkout root |
| `app/state/execution_context.rs::resolve_active` | No project is selected; choose a project first. | No project is selected. |
| `app/state/observe.rs::observer_blocked_message` | Observer mode is read-only — /{0} is disabled while observing. Use /stop-observing to resume control. | Observer mode is read-only — /{0} is disabled while observing. |
| `commands/editor.rs::normalize_relative_path` | path escapes the project ('..' is not allowed); use a project-relative path | path escapes the project ('..' is not allowed) |
| `commands/interactive_terminal.rs::terminal_error_hint` | {code}: attachment unknown or owned by another client; re-attach ({message}) | {code}: attachment unknown or owned by another client ({message}) |
| `commands/interactive_terminal.rs::terminal_error_hint` | {code}: terminal handle gone (removed or daemon restarted); use /terminal list ({message}) | {code}: terminal handle gone (removed or daemon restarted) ({message}) |
| `commands/memory.rs::start_memory_summary` dialog copy | No memories yet. Use /memory-remember <text> to save something. | No memories yet. Use /memory remember <text> to save something. |
| `commands/policy.rs::policy_update_error_hint` | Policy update rejected ({code}): {message}. Another frontend changed the policy; run /policy to reload and retry. | Policy update rejected ({code}): {message}. Another frontend changed the policy. |
| `commands/queue.rs::send_now_outcome_message` | The running turn took it, but this queue could not record that — so treat it as sent, and check before sending it again. | The running turn took it, but this queue could not record that. |
| `commands/queue.rs::refusal_message` | The queue owner changed while you were looking. Refresh and try again. | The queue owner changed while you were looking. |
| `commands/queue.rs::refusal_message` | This session's queue is full. Delete or deliver something before adding more. | This session's queue is full. |
| `commands/queue.rs::refusal_message` | That prompt is too long for one queue entry. Shorten it and save again. | That prompt is too long for one queue entry. |
| `commands/queue.rs::refusal_message` | That prompt was refused as invalid. Check it and try again. | That prompt was refused as invalid. |
| `commands/run_rerun.rs::apply_test_run_history_loaded` stale error | The active view changed while test-run history was loading; reopen /test history. | The active view changed while test-run history was loading. |
| `commands/run_rerun.rs::resolve_rerun_workspace` | The selected run's checkout could not be determined; open its project checkout before rerunning. | The selected run's checkout could not be determined. |
| `commands/run_rerun.rs::selected_workspace_context` | The selected run's checkout has no project binding; reopen its project before rerunning. | The selected run's checkout has no project binding. |
| `commands/run_rerun.rs::selected_workspace_context` | The selected run's checkout is not open; open its project before rerunning. | The selected run's checkout is not open. |
| `commands/run_rerun.rs::selected_workspace_context` | The selected run's checkout matches multiple project tabs; close one before rerunning. | The selected run's checkout matches multiple project tabs. |
| `commands/sessions.rs::transcript_load_error_message` | Unsupported transcript part: this client cannot read the saved part type. Update CodeGG and reopen this session. | Unsupported transcript part: this client cannot read the saved part type. |
| `commands/team.rs::mutation_result` |  — stale revision; run /team to reload and retry with the current rev |  — stale revision |
| `commands/team.rs::mutation_result` |  — pair already exists (including revoked rows); use /team role\|reactivate with the current rev |  — pair already exists (including revoked rows) |
| `commands/team.rs::mutation_result` | Team request failed: {e} — reconcile with /team before retrying (no silent retry) | Team request failed: {e} |
| `commands/team.rs::start_token_create` | Token create failed: {e} — reconcile with /team tokens before retrying (no silent retry) | Token create failed: {e} |
| `commands/workspace_dashboard.rs::workspace_composer_context` | Project view is not open; open /projects first | Project view is not open |
| `commands/workspace_dashboard.rs::workspace_composer_context` | No project selected; select a project first | No project selected |
| `commands/workspace_dashboard.rs::workspace_composer_context` | Selected project '{selected}' has no resolved checkout binding; select a checkout before sending | Selected project '{selected}' has no resolved checkout binding |
| `commands/workspace_dashboard.rs::workspace_composer_context` | Selected project '{selected}' has no resolved checkout root; select or restore its checkout before sending | Selected project '{selected}' has no resolved checkout root |
| `commands/workspace_dashboard.rs::ComposerRefusal` Display | No project selected; choose a project first. | No project selected. |
| `commands/workspace_dashboard.rs::ComposerRefusal` Display | Project tab limit reached ({}). Close another tab to open this project. | Project tab limit reached ({}). |

##### Live alerts kept unchanged — why

- **253 live alert entries kept unchanged** (all `kept` rows in the Appendix): each announces a missable event or actionable failure and its copy already states the condition, so no guidance/key/usage tail was present to trim. The Appendix records their manifest rules; the writer refreshed their message expressions only when source formatting/order changed.
- **Value-enumeration exception sites kept unchanged (per §18.2):** `commands/shell.rs::handle_shell_expand` warning keeps `Invalid stream '{}' for command {}. Use stdout, stderr, or combined.`; `commands/subagent_steer.rs::dispatch_addressee_command` warning keeps `{value} matches {} runs ({}). Use the task id so the address is exact.` These enumerate the accepted values needed to act.
- **Documented `/doctor` diagnostic pointer kept:** 9 untouched live alert entries carry `check daemon status with /doctor` / `check /doctor` (`app/mod.rs::{handle_memory_command, send_local_permission_response, send_local_question_response}` error; `commands/editor.rs::{create_file_in, delete_file_in, move_file_in, open_editor_template_in, open_editor_via_command}` warning; `commands/memory.rs::start_memory_consolidate` error), and the revised `commands/editor.rs::open_editor_in` retains its daemon-unavailable `/doctor` copy while dropping the bound-checkout guidance tail.
- **Condition-only retained copy:** the remaining live alerts with failure wording (e.g. `commands/turn_control.rs::{retry, apply_retry_result}`, `commands/queue.rs` dispatch failures, `commands/policy.rs` rejected-update copy after tail trim) state the condition or its immediate consequence without a next-step/key/usage tail.
- **Manifest message refresh only:** 31 live alert entries show a message-expression diff against baseline solely because the writer refreshed recorded expressions to copy already landed before WP-C (WP-B `project`/`checkout` copy) or normalized whitespace/order; their source copy was not changed by WP-C. WP-B copy pairs remain recorded in `/Users/davidbowman/projects/screenshots/workorder3/audit/wp-b-copy-table.md`.

#### Guard and writer changes

- `scripts/check_toast_disposition.py`: closed class is now `alert` / `test` / `removed`; any live production site outside `alert` fails; `test` is test-only; `removed` requires count 0 and non-empty `messages` and must name the surface carrying the information in `rule`. `--write --decisions` accepts JSON object `{"new": [...], "transitions": [...]}`: `new` only records new `alert` sites; `transitions` re-disposes an existing live site to `alert` or retires an absent site to `removed` with non-empty `messages`, while refusing tombstone mutation, tombstone resurrection, retirement of a live site, re-disposition of a stale site to `alert`, duplicates and test sites. The writer refreshes counts and message expressions from the tree, drops stale non-tombstone entries, and rewrites the manifest preamble. Manifest was updated exclusively through this writer.
- `scripts/check_toast_disposition.py --self-test`: `toast-disposition self-test ok (19 cases)` (existing cases plus class rejection, transition/tombstone creation, tombstone refusal, stale-alert refusal, duplicate handling and new-site class rejection).
- `python3 scripts/check_toast_disposition.py`: `toast-disposition ok: 547 site(s) across 54 file(s), 650 entr(ies)`.
- `docs/refusal-disposition.toml`: reconciled through `python3 scripts/check_no_session_named_refusals.py --write --decisions <file>` for the trimmed refusal copy and for retiring the two stale `workspace_dashboard.rs::open_workspace_dashboard_inner` project/session key-guide entries after the announcement was removed (`refusal-disposition written: 0 paired, 2 retired, 0 added, 0 rewritten`). Plain guard: `refusal-disposition ok: 99 observed site(s), 122 recorded entry(ies)`; `--self-test` passes.
- `docs/project-vocabulary.toml`: the WP-B technical entry for `commands/policy.rs::dispatch_sandbox` (`{} (usage: /sandbox [read-only|workspace-write|full-host])`) became a `removed` tombstone because WP-C trimmed that usage tail from the alert (the `/sandbox` command description remains its home); the `commands/run_rerun.rs::apply_test_run_history_loaded` technical literal was refreshed to the trimmed `Test-run history workspace identity is unavailable.` and its reason kept. Plain guard: `project-vocabulary ok: 74 observed literal(s), 73 technical entry(ies), 99 removed tombstone(s)`; `--self-test` passes its 4 checks.

#### Documentation updated

- `architecture/tui.md`: notification-surface policy enforcement (closed class, live-production `alert`/`removed`/`test`, guard/writer behavior), `show_short_or_info` always opening the persistent `InfoDialog`, the alert-copy condition rule with the two value-enumeration exceptions and `/doctor` pointer, and the prompt-affordance sentence for `ASK #{id}` composer badge/placeholder/hint, armed stop hint, and sessions cleanup confirmation; prepended dated 2026-12-18 Source verification entry naming the code symbols and new render tests.
- `docs/tui.md`: notifications section now states short command output opens the scrollable info dialog and prompt-state confirmations render in place (shell-run `ASK #<id>` composer + hint, armed stop hint, sessions cleanup count/key); prepended dated 2026-12-18 Source verification entry.
- `.opencode/skills/toast/SKILL.md`: updated procedure for InfoDialog output, the `new`/`transitions` writer schema, class eligibility and refusal rules, and the crossing-toast site requirement; `## Source verification` dated 2026-12-18 against `architecture/tui.md`, `docs/tui.md`, `docs/toast-disposition.toml`, `scripts/check_toast_disposition.py`, and `crates/codegg-tui/src/app/modal.rs`. Skill corpus was banked through `check_first_party_skills.py --bank` with the guard green.

#### Tests and verification actually run

- Targeted library tests (current tree, nextest profile `ci`): `components::dialogs::session::dialog_frame::the_armed_empty_cleanup_renders_its_count_and_confirming_key`, `async_cmd_tests::apply_memory_result_opens_memory_dialog`, `commands::shell::shell_ask_arm_tests::arming_a_shell_ask_moves_to_the_composer_without_a_toast`, `async_cmd_tests::apply_doctor_result_opens_report` — `4 tests run: 4 passed`.
- Targeted `tui_render` integration tests (nextest profile `ci`): `tui_main_buffer::a_pending_shell_ask_arms_the_composer_badge_placeholder_and_hint`, `tui_main_buffer::the_stop_confirmation_is_visible_between_the_two_presses` — `2 tests run: 2 passed`.
- Full TUI library nextest run on this WP-C tree (after the production/test adaptations, before only documentation, comment/helper-comment removal, and guard-budget updates): `3922 tests run: 3918 passed, 4 failed, 1 skipped`. The 4 failures are pre-existing baseline failures unrelated to WP-C: `async_cmd_tests::attach_mode_with_a_remote_channel_still_uses_the_remote_input_path`, `async_cmd_tests::socket_daemon_mode_never_takes_the_remote_input_path`, `command_route::command_route_tests::a_frontend_effect_is_dispatched_from_the_declared_action`, `command_route::command_route_tests::the_models_fold_gives_each_form_its_own_kind`. They are reported honestly, not fixed in WP-C.
- `cargo fmt --all --check` passes.
- `scripts/verify.sh quick`: **Quick verification passed** (149 plain guards, generated-asset checks, `cargo check --workspace --locked`; exit 0). `scripts/verify.sh full` was not run per instruction.
- Guard/budget outputs after WP-C: `check_comment_budget.py` passed after banking only through `python3 scripts/check_comment_budget.py --bank` (`banked 1639 files: 144020 comment lines, 1288120 words, ratio 0.1246`; global comment lines fell by 18 while per-file ratios were recomputed after site removals); `check_test_portfolio.py` – `test portfolio guard passed: 19589 functions, ceiling 19589` banked via `--bank --reason "S008 WP-C adds required toast-audit, prompt-affordance and InfoDialog tests; +3 functions net"`; `check_first_party_skills.py` passed after `--bank` (`banked 28 skills: 325352 bytes`); `check_doc_budget.py` OK (`AGENTS.md` 25186/32768 bytes, 28/28 skills indexed); `audit_legibility.py --check` OK; `check_planning_corpus_authority.py` passed; `check_project_vocabulary.py` and `--self-test` passed; `check_toast_disposition.py` and `--self-test` passed; `check_no_session_named_refusals.py` and `--self-test` passed.
- New/renamed tests recorded by this WP-C change include: `components::dialogs::session::dialog_frame::the_armed_empty_cleanup_renders_its_count_and_confirming_key`, `commands::shell::shell_ask_arm_tests::arming_a_shell_ask_moves_to_the_composer_without_a_toast`, `tui_render::tui_main_buffer::a_pending_shell_ask_arms_the_composer_badge_placeholder_and_hint`, extended `tui_render::tui_main_buffer::the_stop_confirmation_is_visible_between_the_two_presses`, renamed/updated InfoDialog tests (`async_cmd_tests::{apply_memory_result_opens_memory_dialog, apply_doctor_result_opens_report}`, `app::lsp_command_dispatch_tests::{lsp_stop_no_args_opens_report, lsp_stop_all_opens_report, lsp_cache_clear_no_args_opens_report, lsp_cache_clear_with_root_opens_report}` plus `assert_lsp_usage`/`assert_lsp_report`/`assert_lsp_dialog`, `commands::plugins::tests::{stdout_fallback_short_opens_info_dialog, emit_chat_short_block_opens_info_dialog}`), and the updated copy pins (`commands/prompt.rs`, `commands/sessions.rs`, `commands/turn_control.rs`, `commands/work_orders.rs`).

#### Appendix — every live production alert entry after WP-C (318)

Status column: kept = reviewed and unchanged; revised (WP-C) = copy trimmed or condition-only reworded in WP-C; re-disposed = live non-alert group moved to alert; expanded = existing entry gained a second alert call; new = new alert site recorded through the writer. Count is the number of toast call sites in the symbol. The Rule column is the manifest rule.

| Site (path::symbol constructor) | Count | Status | Rule |
|---|---:|---|---|
| `app/input.rs::process_msg` error | 8 | kept | A refused action that changes nothing on screen keeps its cause in retained /toast history, so the reason survives the surface that reported it. |
| `app/input.rs::process_msg` warning | 4 | revised (WP-C) | A refusal that changes nothing on screen: unsupported paging is actionable compatibility info, and a queue reorder/send-now the box cannot perform leaves the row exactly where it was. The sentence is the whole outcome, so it stays in retained /toast history. |
| `app/mod.rs::apply_core_event` info | 1 | kept | A background completion can arrive after navigation; retain its summary in /toast history. |
| `app/mod.rs::apply_model_select_persisted` add | 1 | kept | A daemon refusal reverts the choice; retain the asynchronous failure in /toast history. |
| `app/mod.rs::apply_shell_promotion_staged` error | 1 | kept | Staging failed and restores the projection only to the composer; retain the cause in /toast history. |
| `app/mod.rs::apply_shell_promotion_staged` info | 1 | kept | Staging is an asynchronous result distinct from the transcript projection; keep the status alert. |
| `app/mod.rs::apply_shell_promotion_staged` warning | 1 | revised (WP-C) | The staged projection is restored but cannot be submitted; retain the explicit retry warning. |
| `app/mod.rs::apply_shell_promotions_loaded` warning | 1 | kept | Recovery failure is otherwise only logged; retain the session-specific alert in history. |
| `app/mod.rs::apply_shell_promotions_submitted` error | 1 | kept | Turn rejection leaves shell evidence staged; retain this asynchronous disposition. |
| `app/mod.rs::apply_subagent_rows` warning | 1 | revised (WP-C) | The composer addressee clears asynchronously; alert that later input targets a normal turn. |
| `app/mod.rs::arm_chat_composer` warning | 1 | kept | No project is bound, so Chat cannot arm; retain the actionable refusal in history. |
| `app/mod.rs::commit_picker_catalog_selection` error | 1 | kept | The daemon lacks the catalog needed for selection; retain this actionable refusal. |
| `app/mod.rs::copy_composer_selection` error | 1 | kept | Clipboard failure needs feedback; retain the error without disclosing selected text. |
| `app/mod.rs::copy_selection_to_clipboard` error | 1 | kept | Clipboard failure needs operator feedback; retain its cause in /toast history. |
| `app/mod.rs::enqueue_tui_command` error | 2 | revised (WP-C) | Enqueue failure prevents the requested UI action; retain the actionable cause in history. |
| `app/mod.rs::execute_command` error | 1 | kept | Missing execution context refuses the plugin command; retain its cause in history. |
| `app/mod.rs::fail_contended_turn` warning | 1 | kept | The live turn remains active and the submitted prompt is restored; retain the refusal reason. |
| `app/mod.rs::handle_memory_command` error | 1 | kept | The requested memory action cannot run without a store; retain the failure in history. |
| `app/mod.rs::handle_remote_event` add | 4 | kept | Resume and resync events trigger recovery; retain transport state and pending-item counts. |
| `app/mod.rs::handle_remote_event` error | 4 | kept | Remote plugin/projection failures affect visible UI state; retain their diagnostics in history. |
| `app/mod.rs::handle_research_command` warning | 2 | kept | Invalid research arguments refuse execution; retain the correctable parse cause in history. |
| `app/mod.rs::load_initial_session_via_core` error | 4 | kept | Startup session creation/activation failures otherwise leave an empty TUI; retain each cause. |
| `app/mod.rs::open_external_editor` error | 1 | kept | Editor launch failure blocks the requested action; retain the cause in history. |
| `app/mod.rs::open_pending_permission_for_message` warning | 1 | revised (WP-C) | The selected approval is queued behind an open request; retain the next-step explanation. |
| `app/mod.rs::open_subagent_tab` info | 1 | revised (WP-C) | The requested tab is refused at capacity; retain the actionable close-tab instruction. |
| `app/mod.rs::persist_theme_selection` error | 1 | kept | Theme persistence failure needs action even though the selected theme remains active. |
| `app/mod.rs::refuse_permission_response_while_observing` warning | 1 | revised (WP-C) | A shared refusal handler preserves the warning while avoiding duplicate toast call sites. |
| `app/mod.rs::send_local_permission_response` error | 1 | kept | Without a core client the approval cannot reach its waiter; retain the blocking failure. |
| `app/mod.rs::send_local_question_response` error | 1 | kept | Without a core client the answer cannot be delivered; retain the failure in history. |
| `app/mod.rs::send_notification_speak_to_daemon` error | 1 | kept | The requested daemon TTS action cannot run without a core client; retain the refusal. |
| `app/mod.rs::send_notification_stop_to_daemon` error | 1 | kept | The requested TTS stop cannot reach the daemon; retain the refusal. |
| `app/mod.rs::submit_question_answers` warning | 1 | revised (WP-C) | Observer refusal closes the question dialog; retain the reason the answer was not submitted. |
| `app/mod.rs::with_config` error | 1 | kept | Editor keymap problems need startup feedback; retain them in /toast history. |
| `app/plugin_ui.rs::apply_plugin_ui_effect` error | 1 | kept | Plugin-authored failures may need action; retain them in /toast history. |
| `app/plugin_ui.rs::apply_plugin_ui_effect` info | 1 | kept | Plugin-authored notices may be missable; retain them in /toast history. |
| `app/plugin_ui.rs::apply_plugin_ui_effect` success | 1 | kept | Plugin toast origin is generic and may be a missable completion; retain its history. |
| `app/plugin_ui.rs::apply_plugin_ui_effect` warning | 2 | expanded | Plugin-authored warnings may need action; retain them in /toast history. |
| `app/project_session.rs::invalidate_pending_session_submit` warning | 2 | revised (WP-C) | Reconnect interruption restores the prompt but requires explicit retry; keep the alert in retained history. |
| `app/prompt_turn.rs::send_prompt_with_target` error | 10 | revised (WP-C) | Submission failures and refusals need actionable causes in retained /toast history. |
| `app/prompt_turn.rs::send_prompt_with_target` warning | 4 | kept | Chat and observer refusals clear or block input, and a second submit while a turn is running is dropped; retain the actionable reason in /toast history. |
| `commands/agent_editor.rs::apply_agent_scope_choice` warning | 3 | kept | The scope answer was refused - the roots are unknown, the chosen scope has no root, or the agent vanished - so no file was written; the refusal stays in retained /toast history. |
| `commands/agent_editor.rs::apply_agent_selection` warning | 4 | revised (WP-C) | A management verb was refused - no project tab, no such agent, or a built-in with no file to move - and nothing changed on screen; the refusal stays in retained /toast history. |
| `commands/agent_editor.rs::create_agent_draft` warning | 2 | kept | A new agent was not created - the scope roots are unknown, or the target scope has no root - so nothing was written; the refusal stays in retained /toast history. |
| `commands/agent_editor.rs::disable_or_delete_agent` warning | 2 | kept | The agent was neither disabled nor deleted - the global root is unavailable, or the agent has no file at all - so nothing changed; the refusal stays in retained /toast history. |
| `commands/agent_editor.rs::edit_agent` warning | 1 | kept | A built-in has no file to edit, so its override is written at global scope; when that root is unavailable the edit is refused and the refusal stays in retained /toast history. |
| `commands/agent_editor.rs::move_agent_file` warning | 3 | revised (WP-C) | The move was refused - the agent has no file, its file cannot be read, or the source cannot be copied - so nothing was changed and the refusal stays in retained /toast history. |
| `commands/agent_editor.rs::re_enable_agent` warning | 1 | revised (WP-C) | An agent disabled in configuration has no file to remove; the refusal names the config to edit and stays in retained /toast history. |
| `commands/agents.rs::apply_asset_refresh_finished` error | 2 | kept | Async failure remains in retained toast history after the alert expires. |
| `commands/agents.rs::apply_asset_refresh_finished` info | 1 | kept | Async completion remains available in retained toast history if the operator navigates away. |
| `commands/agents.rs::apply_asset_refresh_finished` success | 1 | kept | Async completion remains available in retained toast history if the operator navigates away. |
| `commands/agents.rs::dispatch_agents` error | 2 | kept | The management panel cannot open without a bound project/workspace; the failure stays in retained /toast history for recovery. |
| `commands/agents.rs::refresh_assets_for_session` error | 2 | kept | The direct refresh refusal remains in retained history for operator recovery. |
| `commands/appearance.rs::commit_session_panel_sections` error | 1 | kept | The panel-section selection did not survive the write, so the next launch restores a different selection; the status-line precedent in this file records the same class. |
| `commands/appearance.rs::commit_status_line` error | 1 | kept | The status line did not survive the write, so the footer the operator is looking at will not come back on the next launch; the theme precedent records the same class. |
| `commands/change_review.rs::apply_opened` warning | 5 | kept | Keep the actionable refusal/failure toast; its text remains in retained toast history. |
| `commands/change_review.rs::open_carried` warning | 1 | kept | Keep the actionable refusal/failure toast; its text remains in retained toast history. |
| `commands/change_review.rs::open_via_daemon` warning | 2 | kept | Keep the actionable refusal/failure toast; its text remains in retained toast history. Both transports are recorded: an absent daemon and an absent command channel are different causes of the same refusal. |
| `commands/change_review.rs::reload_editor_after_apply` warning | 1 | revised (WP-C) | Keep the actionable refusal/failure toast; its text remains in retained toast history. |
| `commands/chat.rs::apply_chat_edit_finished` warning | 2 | kept | Rule 1/2: this asynchronous alert may be missed; /toast keeps its persistent history. |
| `commands/chat.rs::apply_chat_history_older_loaded` warning | 1 | kept | Rule 1/2: this asynchronous alert may be missed; /toast keeps its persistent history. |
| `commands/chat.rs::apply_chat_read_marker_set` warning | 1 | kept | Rule 1/2: this asynchronous alert may be missed; /toast keeps its persistent history. |
| `commands/chat.rs::apply_chat_redact_finished` warning | 2 | kept | Rule 1/2: this asynchronous alert may be missed; /toast keeps its persistent history. |
| `commands/chat.rs::show_chat` error | 1 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/compaction.rs::apply_compact_session_finished` error | 1 | kept | The async refusal or failure remains in retained toast history after expiry. |
| `commands/compaction.rs::apply_compact_session_finished` info | 1 | kept | The async daemon acknowledgement remains in retained toast history if the operator navigates away. |
| `commands/compaction.rs::handle_compact_session` error | 1 | kept | Connection failure remains in retained toast history for later diagnosis. |
| `commands/control.rs::apply_control_loaded` warning | 2 | kept | Async failure stays in retained toast history after its transient alert expires. |
| `commands/control.rs::apply_control_mutation` info | 1 | kept | Async completion stays in retained toast history if the operator navigates away. |
| `commands/control.rs::apply_control_mutation` warning | 1 | kept | Async failure stays in retained toast history after its transient alert expires. |
| `commands/control.rs::report_control_unavailable` warning | 1 | re-disposed | Alert: reports that session control is unavailable for this session (not found or not authorized); condition only. |
| `commands/diagnostics.rs::apply_advisor_status` error | 1 | kept | An advisor response is asynchronous; its failure is retained in /toast history. |
| `commands/diagnostics.rs::dispatch_advisor_effect` error | 1 | kept | A missing core client refuses the advisor write; the failure is retained in /toast history. |
| `commands/diagnostics.rs::dispatch_doctor` info | 1 | kept | Keep the failure/refusal toast; its message remains available in the retained toast history. |
| `commands/diagnostics.rs::dispatch_doctor` warning | 1 | kept | A request the command channel could not carry is the refusal itself; without it /doctor leaves the screen unchanged, and the sentence stays in retained history. |
| `commands/diagnostics.rs::dispatch_tool_contracts` info | 1 | kept | Keep the failure/refusal toast; its message remains available in the retained toast history. |
| `commands/diagnostics.rs::handle_tool_contracts` warning | 1 | kept | Keep the failure/refusal toast; its message remains available in the retained toast history. |
| `commands/diagnostics.rs::request_lsp_control` warning | 1 | kept | Keep the failure/refusal toast; its message remains available in the retained toast history. |
| `commands/diagnostics.rs::request_lsp_workflow` warning | 1 | kept | Keep the failure/refusal toast; its message remains available in the retained toast history. |
| `commands/diagnostics.rs::request_node_telemetry` warning | 1 | kept | Keep the failure/refusal toast; its message remains available in the retained toast history. |
| `commands/diff.rs::apply_diff_finished` error | 2 | kept | Keep the toast for modal requests; the selected diff panel placeholder carries the same outcome. |
| `commands/diff.rs::apply_diff_finished` warning | 1 | kept | Keep the toast for modal requests; the selected diff panel placeholder carries the same outcome. |
| `commands/edit_history.rs::dispatch_edit_checkpoints` warning | 1 | kept | Missable command-channel failure; retain it in searchable toast history. |
| `commands/edit_history.rs::dispatch_edit_reapply` warning | 1 | kept | Missable command-channel failure; retain it in searchable toast history. |
| `commands/edit_history.rs::dispatch_edit_undo` warning | 1 | kept | Missable command-channel failure; retain it in searchable toast history. |
| `commands/editor.rs::apply_document_deleted` error | 1 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/editor.rs::apply_editor_lsp_read_fresh` info | 3 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/editor.rs::apply_editor_opened` warning | 1 | kept | A failed open leaves the editor view and closes the document, so the status line the message names is off screen; this is the only surface that says the open failed at all. |
| `commands/editor.rs::apply_structural_selection_at` info | 3 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/editor.rs::create_file_in` warning | 4 | kept | Writing a document can fail before it reaches the daemon; the actionable failure remains in retained /toast history. |
| `commands/editor.rs::delete_file_in` warning | 4 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/editor.rs::move_file_in` warning | 5 | kept | Moving a document can fail before it reaches the daemon; the actionable failure remains in retained /toast history. |
| `commands/editor.rs::open_document_as_tab` warning | 1 | revised (WP-C) | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/editor.rs::open_editor_in` warning | 5 | revised (WP-C) | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/editor.rs::open_editor_template_in` warning | 5 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/editor.rs::open_editor_via_command` warning | 4 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/editor.rs::open_selected_lsp_target` warning | 1 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/editor.rs::start_editor_completion` warning | 5 | revised (WP-C) | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/editor.rs::start_editor_lsp_read` warning | 1 | revised (WP-C) | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/file_tree.rs::rebuild` warning | 2 | kept | The tree cannot request a daemon walk without canonical binding; the refusal stays in retained toast history. |
| `commands/goals.rs::apply_goal_operation_finished` success | 6 | kept | A daemon completion the operator may have looked away from: the toast is the immediate notice and the same sentence stays in retained /toast history. |
| `commands/goals.rs::apply_goal_operation_finished` warning | 1 | kept | Rule 1/2: this asynchronous alert may be missed; /toast keeps its persistent history. |
| `commands/interactive_terminal.rs::apply_terminal_attach_finished` error | 4 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/interactive_terminal.rs::apply_terminal_attach_finished` warning | 2 | revised (WP-C) | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/interactive_terminal.rs::apply_terminal_create_finished` error | 2 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/interactive_terminal.rs::apply_terminal_create_finished` warning | 1 | revised (WP-C) | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/interactive_terminal.rs::apply_terminal_list_finished` error | 2 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/interactive_terminal.rs::apply_terminal_op_finished` error | 1 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/interactive_terminal.rs::apply_terminal_resume_finished` error | 3 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/interactive_terminal.rs::apply_terminal_resume_finished` warning | 2 | revised (WP-C) | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/interactive_terminal.rs::clear_terminal` warning | 2 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/interactive_terminal.rs::dispatch_terminal` warning | 1 | revised (WP-C) | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/interactive_terminal.rs::focus_terminal` warning | 2 | revised (WP-C) | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/interactive_terminal.rs::focus_terminal_panel` warning | 1 | revised (WP-C) | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/interactive_terminal.rs::handle_terminal_show` warning | 1 | revised (WP-C) | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/interactive_terminal.rs::send_terminal_input` warning | 1 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/interactive_terminal.rs::start_terminal_create` error | 1 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/interactive_terminal.rs::start_terminal_detach` warning | 1 | revised (WP-C) | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/interactive_terminal.rs::start_terminal_list` error | 1 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/interactive_terminal.rs::start_terminal_resize` warning | 1 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/interactive_terminal.rs::start_terminal_resume` warning | 2 | revised (WP-C) | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/interactive_terminal.rs::start_terminal_terminate` warning | 2 | revised (WP-C) | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/interactive_terminal.rs::terminal_core_client` error | 1 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/lsp.rs::show_lsp_unavailable` info | 1 | re-disposed | Alert: reports that LSP is unavailable for the current request; condition only. |
| `commands/memory.rs::apply_habit_result` error | 1 | kept | Missable failure; retain it as an alert in searchable toast history. |
| `commands/memory.rs::apply_memory_result` error | 1 | kept | Missable failure; retain it as an alert in searchable toast history. |
| `commands/memory.rs::start_habit_dismiss` warning | 1 | kept | Missable failure; retain it as an alert in searchable toast history. |
| `commands/memory.rs::start_memory_consolidate` error | 1 | kept | Alert: this actionable failure remains in retained toast history. |
| `commands/memory.rs::warn_habit_store_unavailable` warning | 1 | kept | Keep one shared alert for both /habits and /habit-dismiss dispatch paths. |
| `commands/observe.rs::apply_observe_resumed` warning | 1 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/observe.rs::apply_observe_subscribed` warning | 1 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/observe.rs::check_observer_block` warning | 1 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/observe.rs::dispatch_observe` error | 3 | revised (WP-C) | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/observe.rs::report_observation_denied` warning | 1 | re-disposed | Alert: reports an observation authorization refusal; condition only. |
| `commands/panels.rs::open_panel_box` error | 1 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/panels.rs::report_hotkey_save_failure` error | 1 | re-disposed | Alert: the operator's panel hotkey change failed to persist to config. |
| `commands/panels.rs::report_layout_save_failure` error | 1 | re-disposed | Alert: the operator's panel layout change failed to persist to config. |
| `commands/plugin_catalogue.rs::plugin_catalogue_unavailable` warning | 1 | kept | The daemon catalogue is the only source of plugin rows; its absence needs attention. |
| `commands/plugin_management.rs::apply_plugin_disable_finished` error | 1 | kept | Async failure stays in retained toast history so it remains available after expiry. |
| `commands/plugin_management.rs::apply_plugin_disable_finished` success | 1 | kept | Async completion stays in retained toast history for when the operator navigates away. |
| `commands/plugin_management.rs::apply_plugin_doctor_finished` error | 1 | kept | Async failure stays in retained toast history so it remains available after expiry. |
| `commands/plugin_management.rs::apply_plugin_enable_finished` error | 1 | kept | Async failure stays in retained toast history so it remains available after expiry. |
| `commands/plugin_management.rs::apply_plugin_enable_finished` success | 1 | kept | Async completion stays in retained toast history for when the operator navigates away. |
| `commands/plugin_management.rs::apply_plugin_info_finished` error | 1 | kept | Async failure stays in retained toast history so it remains available after expiry. |
| `commands/plugin_management.rs::apply_plugin_install_finished` error | 1 | kept | Async failure stays in retained toast history so it remains available after expiry. |
| `commands/plugin_management.rs::apply_plugin_list_finished` error | 1 | kept | Async failure stays in retained toast history so it remains available after expiry. |
| `commands/plugin_management.rs::apply_plugin_remove_finished` error | 1 | kept | Async failure stays in retained toast history so it remains available after expiry. |
| `commands/plugin_management.rs::apply_plugin_remove_finished` info | 1 | kept | Async completion stays in retained toast history for when the operator navigates away. |
| `commands/plugin_management.rs::apply_plugin_remove_finished` success | 1 | kept | Async completion stays in retained toast history for when the operator navigates away. |
| `commands/plugin_management.rs::apply_plugin_remove_finished` warning | 1 | kept | Async failure stays in retained toast history so it remains available after expiry. |
| `commands/plugin_management.rs::plugin_manager_unavailable` error | 1 | kept | A missing plugin manager refuses the verb; the failure is retained in /toast history. |
| `commands/plugins.rs::apply_plugin_command_finished` error | 1 | kept | A plugin command's asynchronous failure is missable; /toast history retains it. |
| `commands/plugins.rs::apply_plugin_command_finished` warning | 2 | kept | A plugin command that answers with an error response, or with no output at all, opens no dialog; without the toast the command appears to do nothing. |
| `commands/policy.rs::apply_policy_updated` error | 2 | kept | Missable policy failure; retain it as an alert in searchable toast history. |
| `commands/policy.rs::apply_policy_updated` warning | 1 | revised (WP-C) | Degraded effective state needs attention; retain the alert and its /policy pointer. |
| `commands/policy.rs::apply_snapshot_loaded` error | 2 | kept | Missable policy failure; retain it as an alert in searchable toast history. |
| `commands/policy.rs::dispatch_approval` warning | 1 | revised (WP-C) | Keep the direct refusal/usage warning; do not open an unsolicited dialog. |
| `commands/policy.rs::dispatch_network` warning | 2 | revised (WP-C) | Keep the explicit network-confirmation instruction; do not open an unsolicited dialog. |
| `commands/policy.rs::dispatch_policy` warning | 1 | kept | Missable policy failure; retain it as an alert in searchable toast history. |
| `commands/policy.rs::dispatch_sandbox` warning | 1 | revised (WP-C) | Keep the direct refusal/usage warning; do not open an unsolicited dialog. |
| `commands/policy.rs::request_network_intent_change` error | 1 | kept | Missable policy failure; retain it as an alert in searchable toast history. |
| `commands/policy.rs::resolve_policy_selection` warning | 1 | kept | Missable policy failure; retain it as an alert in searchable toast history. |
| `commands/policy.rs::start_policy_update` error | 1 | kept | Missable policy failure; retain it as an alert in searchable toast history. |
| `commands/policy.rs::start_snapshot_refresh` warning | 1 | kept | Missable policy failure; retain it as an alert in searchable toast history. |
| `commands/presence.rs::resolve_collaborator_project` error | 3 | revised (WP-C) | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/project_init.rs::start_project_init_draft` error | 2 | kept | Missing project context remains in retained toast history so the operator can bind the workspace. |
| `commands/project_picker.rs::open_or_focus_project` error | 1 | revised (WP-C) | Tab-capacity failure remains in retained history with the close-tab action needed to proceed. |
| `commands/project_picker.rs::start_register_workspace` error | 3 | kept | Missing-directory validation failure remains in retained toast history for correction. |
| `commands/promotion.rs::apply_skill_promotion_finished` error | 2 | kept | Rule 1/2: this asynchronous alert may be missed; /toast keeps its persistent history. |
| `commands/promotion.rs::apply_skill_promotion_finished` warning | 5 | kept | Rule 1/2: this asynchronous alert may be missed; /toast keeps its persistent history. |
| `commands/prompt.rs::apply_prompt_session_failure` error | 1 | kept | Session creation failure stays in retained history while the restored prompt remains in the composer. |
| `commands/queue.rs::apply_queue_add_finished` warning | 1 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/queue.rs::apply_queue_delete_finished` warning | 1 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/queue.rs::apply_queue_edit_finished` warning | 1 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/queue.rs::apply_queue_reorder_finished` warning | 1 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/queue.rs::apply_queue_send_now_finished` info | 1 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/queue.rs::apply_queue_send_now_finished` warning | 2 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/queue.rs::report_queue_unavailable` error | 1 | re-disposed | Alert: the prompt queue could not reach the daemon. |
| `commands/reasoning.rs::apply_preference_updated` error | 2 | kept | The daemon refusal remains in retained history after the optimistic mode is restored. |
| `commands/reasoning.rs::apply_preference_updated` warning | 1 | kept | A daemon-corrected selection remains in retained history because it differs from the chosen mode. |
| `commands/reasoning.rs::dispatch_reasoning` warning | 1 | kept | The provider wire-stripping warning remains in retained history because the selected effort is ignored. |
| `commands/reasoning.rs::report_preference_unavailable` error | 1 | kept | A preference the daemon could not apply is a missable failure; /toast history retains it. |
| `commands/research.rs::report_research_failure` error | 1 | kept | Research request failures are asynchronous and missable; /toast history retains them. |
| `commands/research.rs::report_section_failure` warning | 1 | re-disposed | Alert: a research section failed to load. |
| `commands/revert.rs::apply_revert_finished` error | 2 | kept | The daemon refusal remains in retained history with its code and reason. |
| `commands/revert.rs::apply_revert_finished` warning | 1 | kept | Unexpected daemon response remains in retained toast history for investigation. |
| `commands/run_rerun.rs::apply_run_rerun_finished` error | 1 | kept | Async rerun failure remains in retained history after the task completes. |
| `commands/run_rerun.rs::apply_run_rerun_finished` info | 1 | kept | Async rerun acceptance stays in retained history with the queued child job id. |
| `commands/run_rerun.rs::apply_test_run_history_loaded` error | 4 | revised (WP-C) | Async test-run history load failures and stale-view cancellations remain in retained toast history so the cause survives dialog closure. |
| `commands/run_rerun.rs::fail_history_request` error | 1 | kept | A test-run history request that cannot start keeps its cause in retained toast history. |
| `commands/run_rerun.rs::report_run_error` error | 1 | kept | Missing daemon connection, command channel, or workspace context keeps its cause in retained toast history so rerun can be retried. |
| `commands/security.rs::dispatch_security_review` error | 2 | kept | Missing completion channel remains in retained history because the review cannot run. |
| `commands/security.rs::dispatch_security_review` warning | 1 | revised (WP-C) | The active-review refusal remains in retained history with the wait-or-cancel action. |
| `commands/security.rs::dispatch_security_review_show` warning | 1 | revised (WP-C) | The unavailable-result refusal remains in retained history with the command to run. |
| `commands/security.rs::handle_security_review_finished` error | 2 | kept | Async review failure remains in retained toast history after completion. |
| `commands/security.rs::handle_security_review_run` warning | 1 | kept | Missing core client remains in retained history because the review cannot start. |
| `commands/session_seam.rs::fail_current_create` error | 1 | kept | A daemon-side session create failed and took every queued action with it; the daemon reason is the alert. |
| `commands/session_seam.rs::fail_pending_target_resolution` error | 1 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/session_seam.rs::refuse_pending_actions` error | 1 | kept | The queued actions cannot arm a create at all; state the cause instead of dropping them silently. |
| `commands/session_seam.rs::run_deferred_action` error | 2 | kept | The project context moved between queueing and draining, so the action did not run; keep both causes. |
| `commands/session_seam.rs::start_pending_session_create` error | 1 | kept | The create that would have started the deferred action could not be spawned; keep its cause. |
| `commands/session_seam.rs::with_session` error | 2 | kept | A deferred action that could not be queued did not happen; the user must know the command was dropped rather than assume it ran. |
| `commands/sessions.rs::apply_export_session_finished` error | 2 | kept | Missable failure; retain it as an alert in searchable toast history. |
| `commands/sessions.rs::apply_export_session_finished` info | 1 | kept | Missable asynchronous clipboard completion; retain the alert in toast history. |
| `commands/sessions.rs::apply_new_session_created` error | 1 | kept | Missable failure; retain it as an alert in searchable toast history. |
| `commands/sessions.rs::apply_session_activated` error | 3 | kept | Missable failure; retain it as an alert in searchable toast history. |
| `commands/sessions.rs::apply_session_messages_loaded` error | 1 | kept | Missable failure; retain it as an alert in searchable toast history. |
| `commands/sessions.rs::apply_session_mutation_finished` error | 1 | kept | Missable failure; retain it as an alert in searchable toast history. |
| `commands/sessions.rs::apply_sessions_reloaded` error | 1 | kept | Missable failure; retain it as an alert in searchable toast history. |
| `commands/sessions.rs::apply_share_session_finished` error | 1 | kept | Missable failure; retain it as an alert in searchable toast history. |
| `commands/sessions.rs::apply_template_session_created` error | 1 | kept | Missable failure; retain it as an alert in searchable toast history. |
| `commands/sessions.rs::apply_tree_dialog_loaded` error | 1 | kept | Missable failure; retain it as an alert in searchable toast history. |
| `commands/sessions.rs::apply_unshare_session_finished` error | 1 | kept | Missable failure; retain it as an alert in searchable toast history. |
| `commands/sessions.rs::assign_session_from_dto` error | 1 | kept | Missable failure; retain it as an alert in searchable toast history. |
| `commands/sessions.rs::dispatch_share` error | 1 | kept | Missable session-store failure; retain it as an alert in toast history. |
| `commands/sessions.rs::start_activate_session` error | 2 | kept | Missable failure; retain it as an alert in searchable toast history. |
| `commands/shell.rs::apply_shell_ask_submitted` error | 1 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/shell.rs::apply_shell_ask_submitted` info | 1 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/shell.rs::handle_run_human_shell` error | 2 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/shell.rs::handle_run_human_shell` warning | 1 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/shell.rs::handle_shell_ask` error | 4 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/shell.rs::handle_shell_ask` warning | 3 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/shell.rs::handle_shell_event` error | 1 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/shell.rs::handle_shell_event` warning | 2 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/shell.rs::handle_shell_expand` warning | 3 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/shell.rs::handle_shell_include_inner` error | 5 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/shell.rs::handle_shell_include_inner` warning | 4 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/shell.rs::handle_shell_kill` error | 2 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/shell.rs::handle_shell_list` warning | 1 | re-disposed | Alert: the daemon shell command list could not be loaded. |
| `commands/shell.rs::handle_shell_rerun` error | 2 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/shell.rs::handle_shell_show` warning | 1 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/shell.rs::stage_local_shell_projection` error | 1 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/shell.rs::stage_local_shell_projection` warning | 1 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/shell.rs::stage_remote_shell_projection` info | 1 | revised (WP-C) | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/shell.rs::stage_remote_shell_projection` warning | 1 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/shell.rs::submit_shell_ask` error | 2 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/shell.rs::submit_shell_ask_standalone` error | 3 | revised (WP-C) | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/shell.rs::submit_shell_ask_standalone` info | 1 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/shell.rs::submit_shell_ask_standalone` warning | 1 | kept | Alert: this actionable failure or async completion remains in retained toast history. |
| `commands/snippet.rs::apply_snippets_loaded` warning | 1 | kept | Missable failure; the snippet box cannot open on a failed list, so the reason is retained as an alert in searchable toast history and the panel section carries the same reason while it is hidden. |
| `commands/subagent_steer.rs::apply_subagent_steer_finished` info | 1 | kept | Async acceptance remains in retained history because the steer is not stored in the transcript. |
| `commands/subagent_steer.rs::apply_subagent_steer_finished` warning | 1 | kept | Async refusal remains in retained history while the reply is restored to the composer. |
| `commands/subagent_steer.rs::arm_addressee` warning | 2 | kept | A stale subagent refusal remains in retained history so the user can choose a live run. |
| `commands/subagent_steer.rs::arm_addressee_from_focused_tab` warning | 2 | revised (WP-C) | A detached-run refusal remains in retained history because its target is no longer live. |
| `commands/subagent_steer.rs::dispatch_addressee_command` warning | 2 | kept | Ambiguous names remain in retained history with the task-id disambiguation action. |
| `commands/subagent_steer.rs::start_subagent_reply` error | 1 | kept | Missing core connection remains in retained history while the composer text is preserved. |
| `commands/subagent_steer.rs::start_subagent_reply` warning | 1 | kept | The fallback warning remains in retained history to prevent an unaddressed reply being mistaken. |
| `commands/tasks.rs::apply_notification_sent` warning | 1 | kept | An asynchronous failure the operator may have looked away from; the message stays in retained /toast history. |
| `commands/tasks.rs::apply_subagent_spawn_finished` error | 1 | kept | Rule 1/2: this asynchronous alert may be missed; /toast keeps its persistent history. |
| `commands/tasks.rs::apply_task_operation_finished` warning | 1 | kept | Rule 1/2: this asynchronous alert may be missed; /toast keeps its persistent history. |
| `commands/tasks.rs::apply_tasks_listed` warning | 1 | kept | Rule 1/2: this asynchronous alert may be missed; /toast keeps its persistent history. |
| `commands/tasks.rs::handle_spawn_subagent` warning | 4 | kept | A refused spawn changes nothing on screen, so the precondition it names is the whole outcome: prompt, daemon, session, workspace and command channel, each with retained history. |
| `commands/tasks.rs::start_list_tasks` warning | 1 | kept | A command that cannot run says why. The earlier Rule 4 removal treated a refusal as an echo of the operator's own press; a refusal names a precondition the operator cannot otherwise see, and it leaves no mark on screen, so it is a rule-1 alert with retained history. |
| `commands/tasks.rs::start_task_schedule` warning | 1 | kept | The same refusal class as start_list_tasks: both verbs stop on the same two preconditions and neither changes anything on screen, so the sentence is the whole outcome. |
| `commands/team.rs::apply_team_membership_loaded` warning | 2 | kept | Rule 1/2: this asynchronous alert may be missed; /toast keeps its persistent history. |
| `commands/team.rs::apply_team_mutation_finished` warning | 2 | kept | Rule 1/2: this asynchronous alert may be missed; /toast keeps its persistent history. |
| `commands/team.rs::apply_team_principals_loaded` warning | 2 | kept | Rule 1/2: this asynchronous alert may be missed; /toast keeps its persistent history. |
| `commands/team.rs::apply_team_token_created` info | 1 | revised (WP-C) | Rule 1/2: this asynchronous alert may be missed; /toast keeps its persistent history. |
| `commands/team.rs::apply_team_token_created` warning | 4 | revised (WP-C) | Rule 1/2: this asynchronous alert may be missed; /toast keeps its persistent history. |
| `commands/team.rs::apply_team_tokens_loaded` warning | 3 | kept | Rule 1/2: this asynchronous alert may be missed; /toast keeps its persistent history. |
| `commands/test.rs::apply_test_run_finished` error | 1 | kept | Async test failure remains in retained toast history for diagnosis and correction. |
| `commands/test.rs::start_test_run` error | 2 | kept | A missing daemon scheduler remains in retained toast history because supervised tests cannot start. |
| `commands/transcript.rs::dispatch_redo` info | 1 | kept | Retain the no-op notice; it tells the operator undo/redo could not run. |
| `commands/transcript.rs::dispatch_undo` info | 1 | kept | Retain the no-op notice; it tells the operator undo/redo could not run. |
| `commands/turn_control.rs::apply_cancel_result` error | 1 | kept | Stop-request failure restores the running state and remains in retained history for recovery. |
| `commands/turn_control.rs::apply_cancel_result` info | 1 | kept | The async stop race explains that the turn finished before cancellation; retain this outcome in toast history. |
| `commands/turn_control.rs::apply_retry_result` error | 1 | kept | An unexpected retry failure leaves the failed turn in place; the error remains in retained toast history. |
| `commands/turn_control.rs::apply_retry_result` info | 1 | kept | The retry request found no failed turn; this missable outcome remains in retained toast history. |
| `commands/turn_control.rs::apply_retry_result` warning | 3 | revised (WP-C) | A retry refused because a turn is active, the failure changed, or no prompt was recorded leaves the failed turn in place; the reason remains in retained toast history. |
| `commands/turn_control.rs::apply_start_result` error | 1 | kept | A carry-on the daemon refuses leaves the stopped turn in place; the cause must stay readable in /toast history. |
| `commands/turn_control.rs::retry` error | 1 | kept | A retry without its daemon core cannot start; the reason remains in retained toast history. |
| `commands/turn_control.rs::retry` warning | 2 | kept | A retry the UI cannot start leaves the current turn state unchanged; the reason remains in retained toast history. |
| `commands/turn_control.rs::start` error | 1 | kept | A carry-on with no daemon core cannot be retried from the UI, so the reason stays in retained history. |
| `commands/turn_control.rs::stop` error | 2 | revised (WP-C) | Missing turn id remains in retained history so the operator can retry once the turn is addressable. |
| `commands/work_orders.rs::apply_lane_reordered` warning | 2 | revised (WP-C) | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::apply_occurrence_loaded` warning | 1 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::apply_sheet_prefetched` error | 2 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::apply_task_create_failure` error | 1 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::apply_task_model_pref_saved` warning | 1 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::apply_task_mutation_finished` warning | 1 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::apply_task_session_focus` warning | 2 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::apply_trigger_created` warning | 2 | revised (WP-C) | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::apply_trigger_revoked` warning | 1 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::apply_triggers_listed` warning | 1 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::confirm_task_schedule_captured` warning | 1 | new | Fallback from a vanished remembered Task model to the current model before creation; the substitution is missable. |
| `commands/work_orders.rs::continue_task_view_action` error | 3 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::defer_task_view_action_if_needed` error | 3 | revised (WP-C) | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::defer_task_view_action_if_needed` warning | 1 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::fail_task_project_resolution` error | 1 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::fetch_task_detail_for_id` error | 1 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::mutate_task_by_id` error | 2 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::open_task_by_id` error | 2 | revised (WP-C) | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::open_task_sheet_for_prompt` error | 2 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::open_task_sheet_for_target` error | 3 | revised (WP-C) | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::open_task_view` error | 2 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::open_task_view_for_target` error | 1 | revised (WP-C) | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::refresh_trigger_for_work_order` error | 1 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::report_task_tab_capacity` error | 1 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::revoke_trigger_for_work_order` error | 1 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::rotate_trigger_for_work_order` error | 2 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::setup_trigger_for_work_order` error | 1 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::start_lane_reorder_for` error | 2 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::start_tasks_command` error | 2 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/work_orders.rs::start_trigger_create` error | 3 | kept | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/workspace_dashboard.rs::alert_no_workspace_project_selected` info | 1 | revised (WP-C) | Both chat entry paths share this retained refusal because selecting a project is required before chatting. |
| `commands/workspace_dashboard.rs::resume_pending_composer_target` error | 4 | revised (WP-C) | Alert: failure may need operator action; retained toast history and /logs preserve its details. |
| `commands/worktree_picker.rs::notice` error | 1 | kept | A refusal that explains why the key did nothing. The box paints its own notice line, so this call is reached only when no box is open and nothing else would carry the refusal: /worktree <unknown> at the prompt, or a create refused because a launch is still in flight. |
| `runtime/app_events.rs::handle_event_inner` add | 2 | kept | Failure needs attention; toast history and the OS notification preserve it. The symbol's remaining 1 call(s) pass a bare expression that no report row quotes; the symbol's stated calls are all alert. |
| `runtime/app_events.rs::handle_event_inner` info | 4 | kept | Context compaction is asynchronous and its before/after token counts remain in toast history. |
| `runtime/app_events.rs::handle_event_inner` warning | 1 | kept | Budget exhaustion needs attention; retained toast history preserves the reason. |
| `runtime/app_events.rs::handle_routed_event` info | 2 | revised (WP-C) | Pending permission stays visible in the inactive-tab summary and can be answered there. |
| `runtime/app_events.rs::handle_routed_event` warning | 2 | revised (WP-C) | An unroutable approval needs reopening; retained toast history preserves the warning. |
| `runtime/command_dispatch.rs::dispatch_tui_command` error | 13 | kept | Permission-response failure remains an alert and is also recorded in the transcript. The symbol's remaining 6 call(s) pass a bare expression that no report row quotes; the symbol's stated calls are all alert. |
| `runtime/command_dispatch.rs::dispatch_tui_command` info | 7 | kept | Cancellation failures remain alerts; suppress the direct-action “Cancellation requested” echo. The symbol's remaining 1 call(s) pass a bare expression that no report row quotes; the symbol's stated calls are all alert. |
| `runtime/command_dispatch.rs::dispatch_tui_command` success | 5 | kept | Async completions the operator may have looked away from; every one of them is also written to the transcript by record_completion_message. |
| `runtime/command_dispatch.rs::dispatch_tui_command` warning | 5 | kept | A stale-path conflict needs attention; its alert is also recorded in the transcript. The symbol's remaining 3 call(s) pass a bare expression that no report row quotes; the symbol's stated calls are all alert. |
| `runtime/event_loop.rs::run_event_loop` add | 1 | kept | Configuration reload is asynchronous; retained toast history confirms it completed. |
| `runtime/event_loop.rs::run_event_loop` error | 1 | kept | Submit failure needs correction; retained toast history preserves the message. |
| `runtime/event_loop.rs::run_event_loop` warning | 2 | kept | Dropped events may hide work; retained toast history preserves the warning. |

#### Post-WP-D manifest state (current)

WP-D recorded the crossing toast site through the same writer (see §3.4). Current manifest: `docs/toast-disposition.toml` has **651 entries** = **319 `alert` + 332 `removed`**; `python3 scripts/check_toast_disposition.py` → `toast-disposition ok: 548 site(s) across 54 file(s), 651 entr(ies)`; `--self-test` → `toast-disposition self-test ok (19 cases)`. Live production dispositions outside `alert` remain zero; the Appendix's 318 entries plus the one new crossing alert site cover all 319 current alert entries.

### 3.4 WP-D attention notification event, gate, and receiving render

Commit `ef8270ad2` (23 files, 1,450 insertions, 24 deletions) implements the ADR-0087 attention path:

- **Protocol:** `crates/codegg-protocol/src/core.rs` adds `AttentionClass` (closed four variants serialized `snake_case`: `agent_question`, `agent_stopped`, `agent_failed`, `subagent_stopped`) and the additive `CoreEvent::AttentionNotification { session_id, project_id, class, label }`. `architecture/overview.md` verified count moves `CoreEvent` variants 99→100. `architecture/protocol.md` documents the event and raw live-only filter contract with a dated Source verification entry.
- **Daemon forwarder:** `src/core/attention.rs` owns `attention_source`, `compose_attention_label`, and `CoreDaemon::start_attention_forwarder`, started from `src/core/daemon_bootstrap.rs` beside the event bridge with its `EventLog` subscription created before spawn. Live mapping: `QuestionPending` → `agent_question`; `TurnFailed` → `agent_failed`; `TurnCompleted` with stop reason `"error"` → `agent_failed` and every other completion → `agent_stopped`; `SubagentCompleted`/`SubagentFailed` → `subagent_stopped`; all other events and its own attention events are ignored. Label is composed from project display name (bounded project-id fallback) and session title (existing `spoken_session_name` / bounded id fallback), normalized to a single line with controls mapped to spaces and whitespace collapsed, project part max 44 chars, session part max 32, complete label max 80 chars; it never carries question text, error text, tool arguments/output or transcript content. The loop skips broadcast `Lagged` envelopes rather than buffering and exits on channel close.
- **Raw live-only delivery and exclusions:** `src/core/event_log.rs` adds raw/live filter handling: `event_matches_raw_filter` admits the attention event to any non-empty connection subscription filter, while `event_matches_filter` and replay exclude it; the event is not persisted and `should_persist` refuses it. `crates/codegg-core/src/projection_replay/safe_publication.rs` classifies it `Internal` and requires a session origin; `publication.rs` has no projection mapping. `src/core/transport/daemon_socket.rs` adds transport coverage for foreign live subscriber delivery without replay and no event for an unsubscribed connection.
- **Config:** `crates/codegg-config/src/schema.rs` adds `NotificationConfig.cross_session` with serde default `true` (absent/old config yields true); `crates/codegg-config/src/paths.rs` tracks the key for config reload. `codegg.example.jsonc` documents the `notifications.cross_session` block with the default and suppression semantics and passes `codegg validate`.
- **TUI receive/render:** `crates/codegg-tui/src/app/mod.rs` adds `App::apply_config_notifications` and extends `apply_core_event`; `runtime/event_loop.rs` refreshes the gate on config reload and `app/modal.rs` on its reload path. The gate (`cross_session_notifications`) is read when the event arrives; off returns without queuing/replaying. Events whose session id equals the active session are skipped (the origin's own dialog/error/status path handles them once). A foreign event renders the warning toast `"{phrase}: {label}"` through the existing alert history/dedupe (burst collapses one live toast, every occurrence remains in history), never switches session, and does not rearm the working watchdog. A new `tui_render` test pins the crossing toast's class phrase and origin label. `architecture/tui.md` and `docs/tui.md` document the receiving contract and `notifications.cross_session` with dated Source verification entries.
- **Crossing-toast disposition entry (writer-appended):**

```toml
[[site]]
path = "crates/codegg-tui/src/app/mod.rs"
symbol = "apply_core_event"
constructor = "warning"
count = 1
disposition = "alert"
rule = "A cross-session agent question, stop, failure or subagent stop arrives while another session is active; the toast carries the class and bounded origin label from a live-only, content-free attention event and never switches the active session."
messages = ["&format!(\"{phrase}: {label}\")"]
```

### 3.5 WP-E live two-session proof

- **Receipt package:** `/Users/davidbowman/projects/screenshots/workorder3/receipts/s008-cross-session/`. Captured `2026-12-18T04:31:44Z`–`04:32:05Z` on a clean tree at `ef8270ad2688d70f2daa9620209b76f021242280`, binary `target/debug/codegg` SHA-256 `672248411bd0f896bd7a67c13f457d2433a4584a180c2cf264e89f93d0827b5a`; isolation `HOME=/private/tmp/s008-wp-e/rt/home`, `CODEGG_DAEMON_HOME=/private/tmp/s008-wp-e/rt/daemon`, `tui-test` home `/private/tmp/s008-wp-e/tui-home`, projects `alpha-project`, `beta-project`, `gamma-project`. Provenance/driver/capture hashes are in `provenance.txt`, `driver/run-s008-wp-e.sh`, `driver.log` and `captures.log`.
- **Real path and no production mock:** `receipt.md` states the same real daemon/client/provider/tool event path produced the receipt. A credential-free IPv4-loopback OpenAI-compatible endpoint (`provider/mock_provider.py`, development-only fixture kept outside the repository in the receipt package) is configured through normal provider settings (`provider.openai.base_url`, model `s008-synthetic`, `provider/config-on.jsonc` / `config-off.jsonc`). Prompt markers make the endpoint stream a real `question` tool call; the real daemon agent turn executes the tool, emits `AppEvent::QuestionPending` → `CoreEvent::QuestionPending` in the core event log, and the S008 attention forwarder publishes `CoreEvent::AttentionNotification { class: AgentQuestion, label }` raw-live across sessions to two real `codegg` TUI frontends. `repo-mock-check.txt` records no matches in the repository for `WP_E_|s008-synthetic|s008-wp-e` and no `mock_provider` in `src/` or `crates/`; remaining `mock_provider` mentions are pre-existing test/historical records. No production mock was introduced.
- **Gate-on evidence:** origin in `alpha-project` ran a real turn to completion and then `WP_E_ASK_ONE confirm`; the endpoint streamed the `question` tool call ("WP-E synthetic question one - confirm the fixture?"), the daemon persisted `question_pending` event seq 26, and origin frame `screens/origin-question-one.png` / `text/origin-question-one.txt` shows its question dialog in `alpha-project`. Observer frame `screens/crossing-toast.png` / `text/crossing-toast.txt` shows `Agent question: alpha-project / WP-E origin session ready` while remaining on its own `beta-project` session `WP-E observer session ready`; the origin question text `WP-E synthetic question one` is absent and the observer did not switch sessions. Origin answered `yes`; `provider-events.txt` records the tool-result follow-up returning `WP-E question answered by user.` and the crossing toast faded from the observer.
- **Gate-off evidence:** both gate-on frontends were closed; the active config was rewritten only `cross_session: true` → `false` (`config-on.jsonc` vs `config-off.jsonc`). The observer was restarted in `beta-project` with the gate-off config and reattached to its existing `beta-project` session; a fresh origin frontend launched in `gamma-project` and submitted `WP_E_ASK_TWO confirm`, the endpoint streamed the real second `question` tool call, and the daemon persisted a second `question_pending` row (event seq 46). Origin frame `screens/origin-question-two.png` / `text/origin-question-two.txt` shows its question dialog in `gamma-project`; observer `screens/gate-off-suppressed.png` / `text/gate-off-suppressed.txt` shows its own `beta-project` view with no `Agent question:` crossing toast and no origin question text. The INFO `Configuration reloaded` toast in that frame is the unrelated config-watcher acknowledgement.
- **Database evidence:** `db/sessions.txt` shows three sessions/projects: `alpha-project` (`WP-E origin session ready`), `beta-project` (`WP-E observer session ready`), `gamma-project` (`Untitled`). `db/counts.txt` and `db/question-pending-rows.txt` show **2** persisted `question_pending` rows (seq 26 in the alpha session, seq 46 in the gamma session); `db/attention-persistence-rows.txt` is empty (**0** persisted `attention_notification` rows). `provider-events.txt` records the real provider decisions `origin_ready`, `observer_ready`, `question_one`, `question_result`, restarted `observer_ready` and `question_two`.
- **Runtime note:** WP-E permits config reload or restart; the driver closed/restarted both frontends and used a fresh `gamma-project` origin so the gate-off phase would not collide with the pre-existing session-event resubscription replay observation documented in §10 and `receipt.md`. That observation is not masked or fixed in S008.

## 4. Verification executed

### Commands run

All commands ran locally on the current tree (`feat/auto-20261217-8ab62ae2` at `ef8270ad2` plus closure-documentation edits only); no command was run in CI and `scripts/verify.sh full` was not run per instruction.

```bash
cargo fmt --all --check
cargo check -p codegg-tui -p codegg-core -p codegg-protocol -p codegg-config -p codegg-client -p codegg-cli
cargo test -p codegg-tui --lib --locked -- toast
cargo test -p codegg-tui --lib --locked -- notification
cargo test -p codegg-tui --lib --locked -- attention
cargo test -p codegg-tui --lib --locked -- cross_session
cargo test -p codegg-tui --lib --locked -- project_vocabulary
cargo test -p codegg-config --lib --locked -- notification
cargo test -p codegg-core --lib --locked -- safe_publication
cargo test -p codegg-core --lib --locked -- attention_notification
cargo test -p codegg-protocol --lib --locked -- attention
cargo test -p codegg --lib --locked -- attention
cargo test -p codegg --lib --locked -- event_log
cargo test -p codegg-tui --test tui_render --locked -- crossing_attention_toast
python3 scripts/check_toast_disposition.py --self-test
python3 scripts/check_toast_disposition.py
python3 scripts/check_project_vocabulary.py --self-test
python3 scripts/check_project_vocabulary.py
python3 scripts/check_first_party_skills.py
python3 scripts/check_comment_budget.py
python3 scripts/check_test_portfolio.py
python3 scripts/check_doc_budget.py
python3 scripts/check_planning_corpus_authority.py
python3 scripts/audit_legibility.py --check
cargo run -p codegg-cli --bin codegg --locked -- validate --config codegg.example.jsonc
scripts/verify.sh quick
```

### Results

All listed commands exited 0. Counts are from their logs; no failure is concealed.

| Command / area | Result |
|---|---|
| `cargo fmt --all --check` | exit 0 |
| affected-crate `cargo check` (`codegg-tui`, `codegg-core`, `codegg-protocol`, `codegg-config`, `codegg-client`, `codegg-cli`) | exit 0 (only pre-existing unused-dependency manifest warnings across the workspace) |
| `cargo test -p codegg-tui --lib --locked -- toast` | **58 passed**, 0 failed (3874 filtered out) |
| `cargo test -p codegg-tui --lib --locked -- notification` | **4 passed**, 0 failed |
| `cargo test -p codegg-tui --lib --locked -- attention` | **8 passed**, 0 failed |
| `cargo test -p codegg-tui --lib --locked -- cross_session` | **4 passed**, 0 failed |
| `cargo test -p codegg-tui --lib --locked -- project_vocabulary` | **1 passed**, 0 failed |
| `cargo test -p codegg-config --lib --locked -- notification` | **1 passed**, 0 failed |
| `cargo test -p codegg-core --lib --locked -- safe_publication` | **4 passed**, 0 failed |
| `cargo test -p codegg-core --lib --locked -- attention_notification` | **2 passed**, 0 failed (includes the no-projection-mapping and internal-classification tests) |
| `cargo test -p codegg-protocol --lib --locked -- attention` | **2 passed**, 0 failed |
| `cargo test -p codegg --lib --locked -- attention` | **11 passed**, 0 failed |
| `cargo test -p codegg --lib --locked -- event_log` | **21 passed**, 0 failed |
| `cargo test -p codegg-tui --test tui_render --locked -- crossing_attention_toast` | **1 passed**, 0 failed |
| `python3 scripts/check_toast_disposition.py` / `--self-test` | `toast-disposition ok: 548 site(s) across 54 file(s), 651 entr(ies)` / `self-test ok (19 cases)` |
| `python3 scripts/check_project_vocabulary.py` / `--self-test` | `project-vocabulary ok: 74 observed literal(s), 73 technical entry(ies), 99 removed tombstone(s)` / `self-test ok (4 checks)` |
| `python3 scripts/check_first_party_skills.py` | passed (`first-party skill metadata, index, link, path, and budget checks passed`) |
| `python3 scripts/check_comment_budget.py` | `comment budget guard passed` |
| `python3 scripts/check_test_portfolio.py` | `test portfolio guard passed: 19613 functions, ceiling 19613, banked 2026-12-18 at 52fe2c4eb955` |
| `python3 scripts/check_doc_budget.py` | passed |
| `python3 scripts/check_planning_corpus_authority.py` | `planning-corpus authority check passed` |
| `python3 scripts/audit_legibility.py --check` | `OK: every gated metric is at or under its recorded ceiling` |
| `codegg validate --config codegg.example.jsonc` | `Configuration is valid: codegg.example.jsonc` |
| `scripts/verify.sh quick` | **Quick verification passed** — `guards: 149 passed, 0 failed in 85.1s`; generated-asset checks and `cargo check --workspace --locked` passed |
| `scripts/verify.sh full` | **not run** (standing instruction; see §10) |

Named tests verified in these focused runs:

- Protocol: `core::tests::attention_class_serializes_to_the_closed_four_names`, `core::tests::attention_notification_round_trips_with_only_identity_class_and_label` (2 passed).
- Core classification/projection: `projection_replay::safe_publication::tests::attention_notification_is_internal_and_requires_a_session_origin`, `projection_replay::publication::tests::attention_notification_has_no_projection_mapping` (2 passed in the `attention_notification` filter; the `safe_publication` filter passed 4 including the existing classification matrix).
- Core attention/forwarder/recovery/transport: `core::attention::tests::{attention_event_is_registered_for_type_and_metadata, source_events_map_to_the_four_attention_classes, attention_label_is_bounded_single_line_and_control_free, attention_label_falls_back_to_bounded_ids_and_unknown_project, attention_payload_serializes_without_source_content_and_bounds_label, forwarder_ignores_unclassified_events, forwarder_emits_one_attention_per_source_to_every_subscriber, recovery_emits_one_failed_attention_and_a_restart_emits_none}`, `core::event_log::tests::attention_notifications_are_raw_live_only_and_never_persisted`, `core::transport::daemon_socket::tests::{attention_notification_reaches_foreign_live_subscriber_without_replay, unsubscribed_connection_receives_no_attention_event}` (11 passed).
- Config: `codegg_config::schema::tests::notifications_cross_session_is_additive_and_defaults_absent` (1 passed).
- TUI gate/render/dedupe/watchdog: `async_cmd_tests::{attention_notification_renders_origin_label_and_never_switches_session, attention_notification_for_the_active_session_does_not_double_render, cross_session_gate_off_suppresses_attention_and_does_not_queue_it, cross_session_gate_reads_config_defaulting_to_on, app_with_config_initializes_cross_session_gate, attention_burst_collapses_to_one_live_toast_and_keeps_history, attention_notification_does_not_rearm_the_working_watchdog}` (all listed ok across the notification/cross_session/attention filters); `tui_render::crossing_attention_toast_renders_class_phrase_and_origin_label` (1 passed).
- Vocabulary pin: `commands::prompt::tests::project_vocabulary_prompt_target_must_match_the_live_active_tab` (1 passed).
- WP-C audit's own recorded verification (in §3.3): targeted lib tests 4/4 (`the_armed_empty_cleanup_renders_its_count_and_confirming_key`, `apply_memory_result_opens_memory_dialog`, `arming_a_shell_ask_moves_to_the_composer_without_a_toast`, `apply_doctor_result_opens_report`), targeted `tui_render` 2/2 (`a_pending_shell_ask_arms_the_composer_badge_placeholder_and_hint`, `the_stop_confirmation_is_visible_between_the_two_presses`), and a full TUI library nextest sweep at the WP-C tree of **3922 tests run: 3918 passed, 4 failed, 1 skipped**. The 4 failures were pre-existing baseline failures: `async_cmd_tests::attach_mode_with_a_remote_channel_still_uses_the_remote_input_path`, `async_cmd_tests::socket_daemon_mode_never_takes_the_remote_input_path`, `command_route::command_route_tests::a_frontend_effect_is_dispatched_from_the_declared_action`, and `command_route::command_route_tests::the_models_fold_gives_each_form_its_own_kind`. They were not fixed in S008 and the full sweep is not claimed green; it was not rerun after WP-D, whose focused suites above passed.
- WP-E receipt verification: `driver.log` records the successful gate-on and gate-off phase captures; `captures.log` records frame/text SHA-256 digests; `db/counts.txt` records 2 `question_pending` and 0 `attention_notification` rows; `repo-mock-check.txt` records the repository search result. Frames were inspected as part of receipt capture.

## 5. Invariant review

| Invariant (plan §4) | Evidence | Status |
|---|---|---|
| Every toast-emitting site remains recorded; `docs/toast-disposition.toml` written only through the sanctioned writer; a removed site is a zero-count tombstone whose messages record what went and its persistent home | Guard scans 548 sites across 54 files / 651 entries; WP-C writer transition path recorded; 332 zero-count `removed` tombstones with messages/rules; no hand edit in WP-C/WP-D commits | held |
| After WP-C, every live production toast disposition is `alert`; test sites carry `test`; no live `echo`, `result`, `duplicate`, `repeated` or `unclassified` | Manifest current 319 `alert` + 332 `removed`; live production outside `alert` = 0; WP-C ran 14 retirements/8 re-dispositions; guard self-test 19 cases rejects live non-alert production sites | held |
| Toast policy rules 1–9 and closed class remain authoritative in `architecture/tui.md`; every removed site has a persistent home | `architecture/tui.md` updated with policy enforcement, InfoDialog, condition-only copy and prompt affordances; `docs/tui.md` and `.opencode/skills/toast/SKILL.md` updated; WP-C audit records persistent home/evidence for each retired site | held |
| Crossing notification carries publishing session id, project id, class and a short bounded label only — no transcript/message/tool/provider/credential content | `AttentionNotification` fields are `session_id`, `project_id`, `class`, `label`; `attention_notification_round_trips_with_only_identity_class_and_label`; `attention_payload_serializes_without_source_content_and_bounds_label`; `compose_attention_label` takes identity/title inputs only and sanitizes/bounds them | held |
| Only the four ADR-0087 classes exist and informational/result/echo classes never cross | Closed `AttentionClass` variants `agent_question`, `agent_stopped`, `agent_failed`, `subagent_stopped`; serialization test; `source_events_map_to_the_four_attention_classes` and `forwarder_ignores_unclassified_events` | held |
| Gate read at render time; off means no crossing toast and no queued/replayed delivery; origin uses existing path and does not double-render; receiver never switches session | `cross_session_gate_off_suppresses_attention_and_does_not_queue_it`, `cross_session_gate_reads_config_defaulting_to_on`, `app_with_config_initializes_cross_session_gate`, `attention_notification_for_the_active_session_does_not_double_render`, `attention_notification_renders_origin_label_and_never_switches_session`; WP-E crossing and gate-off frames; `App::apply_config_notifications` reload wiring | held |
| Publisher does not block on absent/lagging receiver and retains nothing unbounded; event is not persisted to SQLite and is not replayed to unrelated sessions | Broadcast publish no-op with no subscribers; forwarder skips `Lagged` envelopes and exits on `Closed`; `AttentionNotification` classified `Internal`, no persistence (`should_persist` refusal; WP-E 0 persisted rows), `event_matches_filter`/replay exclude it while `event_matches_raw_filter` admits live delivery; no projection mapping; `attention_notification_reaches_foreign_live_subscriber_without_replay` and `unsubscribed_connection_receives_no_attention_event` | held |
| Project vocabulary: rendered copy names logical project "project" and concrete checkout "workspace" only where domain root meant; durable identifiers/protocol fields/persisted keys/routes/`workspace-write`/`/test workspace` unchanged; S002 one-way rename boundary unchanged | WP-B old→new table; 73 technical entries with reasons; 99 removed tombstones; guard plain 74 observed/73 technical/99 removed and self-test 4 checks; `002-status.md` dated correction; WP-C reconciliation note | held |
| No regression to S001–S007 capabilities; no storage migration; no push; `scripts/verify.sh full` not run | Affected-crate check and focused suites pass; quick 149/0 in 85.1s; no migration in S008 commit files; all commits local (no push); `verify.sh full` not run per standing instruction | held (scope stated in §10) |

## 6. Failure and recovery review

- **Duplicate delivery and idempotency.** The attention event is never persisted; `forwarder_emits_one_attention_per_source_to_every_subscriber` verifies one attention per classified source event per subscriber, and `forwarder_ignores_unclassified_events` plus `attention_source` ignoring `AttentionNotification` prevent recursion. The receiving TUI compares the event session id to the active session so the origin is not double-rendered, and dedupes message+callsite so a burst collapses to one live toast while every occurrence remains in history (`attention_burst_collapses_to_one_live_toast_and_keeps_history`). Removed toasts retain their persistent homes (WP-C audit), so duplicate/removal cannot silently drop the only signal.
- **Cancellation races.** No new turn-control state or cancellation path was added; the forwarder classifies existing terminal events: `TurnCompleted` stop reason `"error"` → `agent_failed` and every other completion (including interrupt/cancel) → `agent_stopped`; `TurnFailed` → `agent_failed`; `SubagentCompleted`/`SubagentFailed` → `subagent_stopped`. `source_events_map_to_the_four_attention_classes` covers the mapping table; existing cancellation/stop semantics are unchanged and the WP-C prompt-affordance tests pin the moved stop/cleanup/shell-ask surfaces.
- **Daemon or node restart.** `start_attention_forwarder` is started in `daemon_bootstrap.rs` beside the event bridge with its `EventLog` subscription created before spawn; `recovery_emits_one_failed_attention_and_a_restart_emits_none` proves an interrupted active turn's recovery `TurnFailed` emits one `agent_failed` attention event and a later restart emits none (the turn is terminal). Attention events are not persisted/replayed, so a newly attached/restarted frontend receives no old attention events; the WP-E gate-off phase restarts the observer and shows no replayed crossing toast.
- **Partial persistence failure.** There is no attention persistence path: `should_persist` refuses `AttentionNotification`, `attention_notifications_are_raw_live_only_and_never_persisted` passes, and the WP-E database has 0 persisted attention rows (`db/attention-persistence-rows.txt`, `db/counts.txt`). Toast retirement does not depend on transient storage: each removed site names a persistent surface or log record in the WP-C audit table.
- **Stale generation or lease.** S008 introduces no durable generation, lease, or writer authority. The forwarder composes the origin label at publish time from the origin session/project identity (with bounded id/unknown fallbacks) and the receiver renders from the event label without looking up the origin connection; `attention_label_falls_back_to_bounded_ids_and_unknown_project` covers fallback. The config gate is refreshed on reload and read at event arrival, so a stale gate value is not retained across config reload.
- **Contention and resource release.** Broadcast send with no subscribers is a no-op; the forwarder skips `RecvError::Lagged` missed envelopes instead of buffering and breaks on `Closed`; the event log is bounded and attention is not added to persistence or projection; the TUI gate-off path returns without queuing and burst dedupe caps live toast churn. `unsubscribed_connection_receives_no_attention_event` covers absent/unsubscribed receivers, and `attention_notification_does_not_rearm_the_working_watchdog` covers not perturbing the active session's working state.
- **Malformed or unauthorized input.** The class is a closed enum; the label is normalized (controls → spaces, whitespace collapsed), bounded (44/32 parts, 80 total), and covered by `attention_label_is_bounded_single_line_and_control_free` and `attention_payload_serializes_without_source_content_and_bounds_label`. No new authority operation or permission was added; the event originates only from the daemon forwarder observing core lifecycle events, and `event_matches_raw_filter` still requires a non-empty connection filter while replay/projection exclude it. The provider fixture is credential-free loopback-only and external to the repository; `repo-mock-check.txt` confirms no fixture marker/code in production or tracked tree.
- **Bounded event and artifact behavior.** The event payload is four fields with an 80-char label and no source content; the event log ring bounds memory and does not persist attention; the TUI toast history retains occurrences while live dedupe bounds rendering; WP-E capture artifacts/text are bounded files with recorded SHA-256 digests under the external receipt package.

## 7. Migration and compatibility review

- **Protocol:** one additive `CoreEvent` variant (`AttentionNotification`) and one closed four-variant `AttentionClass` enum; `architecture/overview.md` `CoreEvent` variant count is updated 99→100. No `CoreRequest`/`CoreResponse` shape changes. `attention_notification_round_trips_with_only_identity_class_and_label` passes; exhaustive matches were updated across protocol/core/TUI/transport during WP-D. Old frontends that do not know the variant skip/ignore the additive tagged frame per the plan §9 compatibility contract; the request/response surface they decode is unchanged.
- **Config:** one additive `notifications.cross_session` key with serde default `true`; absent or old config starts with the gate on (`notifications_cross_session_is_additive_and_defaults_absent`, `cross_session_gate_reads_config_defaulting_to_on`, `app_with_config_initializes_cross_session_gate`); `false` suppresses crossing render and queues nothing; `codegg validate --config codegg.example.jsonc` returns `Configuration is valid: codegg.example.jsonc`.
- **Storage:** no migration, schema change, or new table/column; attention is not persisted (WP-E shows 0 attention rows and 2 question-pending rows across three projects). `docs/toast-disposition.toml` and `docs/project-vocabulary.toml` move by sanctioned writer/reviewed entries only: 332 removed tombstones remain zero-count with recorded messages/home, and 99 removed vocabulary tombstones preserve old→new copy.
- **Rollback and legacy paths:** setting `notifications.cross_session: false` restores prior behavior immediately; removing the frontend render leaves daemon attention events harmless; no schema rollback is needed. Durable/protocol/config identifiers containing `workspace` (`workspace_id`, keys, routes, `workspace-write`, `/test workspace`) are unchanged, and the S002 one-way rename boundary is preserved (73 technical entries record the retained terms/reasons).
- **WP-C/WP-D manifest compatibility:** the WP-C audit records the writer handling transitions/tombstones and no stale live entry silently dropped; WP-D appended one new alert entry for the crossing warning toast. The only post-WP-C snapshot differences are that entry (`650→651` entries, `318→319` alert sites, `547→548` sites) and the two WP-C vocabulary-manifest updates recorded above.

## 8. Security review

- **Authorization and authority:** S008 adds no new command, operation, permission rule, approval semantics, or writer authority. Attention events are produced only by the daemon-owned forwarder observing live core lifecycle events; `crates/codegg-core/src/projection_replay/safe_publication.rs` classifies the variant `Internal` and requires a session origin; `event_matches_raw_filter` admits attention only to a non-empty connection subscription filter, while `event_matches_filter`/replay exclude it and `unsubscribed_connection_receives_no_attention_event` proves no unsubscribed delivery. The config gate is a render-time preference, not an authority boundary.
- **Content and secret handling:** `AttentionNotification` carries only `session_id`, `project_id`, closed `class`, and bounded `label`; it never carries question text, error text, tool arguments/output, transcript content, provider text, or credentials. `attention_notification_round_trips_with_only_identity_class_and_label` and `attention_payload_serializes_without_source_content_and_bounds_label` prove the shape and bounds; `attention_label_is_bounded_single_line_and_control_free` proves control/newline sanitization and 80-char cap. The loopback provider fixture is credential-free, kept outside the repository, and `repo-mock-check.txt` confirms no fixture marker or `mock_provider` code in production or the tracked tree. No secrets are logged by the attention path or receipt artifacts.
- **Path validation and privilege boundaries:** the payload contains no filesystem path; project label lookup parses `ProjectId::parse` and falls back to bounded id/unknown text; no sandbox, trust, or filesystem-authority behavior changes. The WP-E run is isolated in scratch `HOME`/`CODEGG_DAEMON_HOME` and `tui-test` home, and its fixture path sits in the designated workorder provenance directory.
- **Denial-of-service and contention bounds:** label bounds (44/32 parts, 80 total), event-log ring without persistence, forwarder `Lagged` skip, non-blocking broadcast publish, render-time gate off with no queue, and TUI burst dedupe all bound resource use. No unbounded queue or retained attention state was added.
- **Audit/redaction and guard integrity:** attention is not persisted or projected, so it creates no new durable audit row and no transcript leak; removed toasts retain persistent homes/log records. The toast/vocabulary/refusal guards were strengthened, never weakened; manifests were written only through sanctioned writer paths or reviewed entries; `scripts/check_toast_disposition.py --self-test` passes 19 cases, `scripts/check_project_vocabulary.py --self-test` passes 4 checks, and `scripts/check_no_session_named_refusals.py` + self-test remain green per the WP-C audit and quick gate.

## 9. Documentation and operations

- `architecture/tui.md` — notification-surface policy enforcement (closed `alert`/`test`/`removed` class, writer behavior, `show_short_or_info` always opening persistent `InfoDialog`, condition-only alert copy with recorded value-enumeration/doctor exceptions, prompt-affordance sentence) and the cross-session attention contract (four classes, bounded origin label, default-on render-time gate, raw live-only delivery, no origin double render), with dated 2026-12-18 Source verification entries from WP-C and WP-D.
- `architecture/protocol.md` — `AttentionNotification` event, closed `AttentionClass` names, raw/live vs replay filter contract, no persistence/projection, with dated 2026-12-18 Source verification.
- `architecture/overview.md` — verified `CoreEvent` variant count 99→100 (counts remain only in this table; other docs name the symbol).
- `docs/tui.md` — user-facing notification surface, persistent info dialog and prompt-state affordances, cross-session notification behavior and `notifications.cross_session` default/suppression, with dated Source verification.
- `codegg.example.jsonc` — documented `notifications.cross_session` key; validated by `codegg validate --config codegg.example.jsonc`.
- `.opencode/skills/toast/SKILL.md` — class-eligibility guard, transition/tombstone writer procedure (`new`/`transitions`), crossing site recording; skill corpus banked through `check_first_party_skills.py --bank` and guard passes.
- Planning records — `plans/closure/sessionless-ide-surface-corrective/002-status.md` dated factual correction (§4.1, 2026-12-17); `003-toast-policy-and-cross-session-delivery.md` status superseded; `008-audit-corrective-toast-corpus-cross-session-and-project-vocabulary.md` marked closed; `plans/registry.md` and `plans/subsystems/sessionless-ide-surface-corrective-addendum.md` reconciled (§12); this closure record.
- Static guards and operators: `scripts/check_toast_disposition.py` enforces closed disposition class and supports `--write --decisions FILE` transitions/tombstones with 19-case self-test; `scripts/check_project_vocabulary.py` enforces production-literal inventory/technical reasons with 4-check self-test and is wired into `scripts/verify.sh` and `.github/workflows/ci.yml`; `scripts/check_no_session_named_refusals.py` writer reconciled WP-C refusal copy; no guard was weakened.
- Operational behavior: `notifications.cross_session` defaults to `true`; set it to `false` and reload or restart to suppress crossing toasts, then set it back to `true` when desired (no old attention events replay). Toast history (`/toast`) and `/logs` remain the diagnostic surfaces; removed-toast tombstones/InfoDialog/prompt affordances carry the persistent information. Receipt/provenance operations live at `/Users/davidbowman/projects/screenshots/workorder3/receipts/s008-cross-session/` (`receipt.md`, `provenance.txt`, `captures.log`, `repo-mock-check.txt`); no new daemon command or recovery step is required.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| medium (pre-existing, outside S008) | During WP-E driver development, submitting a second prompt in the same session re-subscribed the session event stream from zero (TUI `ensure_session_event_stream` on prompt submit; daemon socket `CoreFrame::Subscribe` appends a filter and replays `from_event_seq.unwrap_or(0)`) and replayed the earlier persisted `QuestionPending` over the live question dialog. Recorded in `receipt.md` "Runtime note on pre-existing replay behavior". | A stale question dialog can appear when a second prompt is submitted in the same session after answering a prior question; it does not affect the S008 attention crossing path or this receipt (gate-off used a fresh `gamma-project` origin because the plan permits restart). | Not masked or fixed in S008; planning owner to decide a separate corrective plan if prioritized. Leave production behavior unchanged here. |
| low (pre-existing test baseline) | Full TUI library nextest sweep at the WP-C tree ran 3922 tests: 3918 passed, 4 failed, 1 skipped; the four failures are `async_cmd_tests::attach_mode_with_a_remote_channel_still_uses_the_remote_input_path`, `async_cmd_tests::socket_daemon_mode_never_takes_the_remote_input_path`, `command_route::command_route_tests::a_frontend_effect_is_dispatched_from_the_declared_action`, `command_route::command_route_tests::the_models_fold_gives_each_form_its_own_kind` (pre-existing baseline failures unrelated to S008). The full sweep was not rerun after WP-D. | Full TUI suite is not claimed green; focused S008 suites and `scripts/verify.sh quick` pass. | Track/fix the baseline failures separately; no S008 regression is attributed to them. |
| low (verification scope) | `scripts/verify.sh full` was not run per standing instruction and no hosted CI run was performed for S008; the full TUI sweep was not rerun after WP-D. | Broad pre-push clippy/full-nextest/feature gates are not exercised in this closure; plan §11 excludes `verify.sh full`. | Maintainers may run `scripts/verify.sh full` before push/merge if required; no push was performed and all commits are local. |
| info | The development-only loopback provider fixture `provider/mock_provider.py` remains in the external receipt package at the designated workorder provenance path, intentionally not in the repository; `repo-mock-check.txt` records no fixture markers in the tracked tree or production source. | Receipt provenance depends on the external package path; production contains no mock code. | Keep the fixture with the external receipt/provenance package; do not copy it into the source tree. |

## 11. Roadmap disposition

**Milestone closed and next dependency may proceed.** S008 is closed 2026-12-18 with this record. Its work discharges the unclosed S003 WP-C/WP-D/WP-E corrective (S003 remains superseded by S008) and the S002 WP-F residual claim (factually corrected in `002-status.md` §4.1 and machine-checked by the vocabulary guard). S001–S008 are now complete/closed/superseded on the Sessionless IDE surface corrective line: S001 and S002 closure evidence stands, S003 is superseded by the closed S008, and S004–S007 closures stand. No open milestone remains for this line, so the roadmap addendum status is closed (§12). The dependency audit found no registered plan in `plans/registry.md` (including `## Blocked work`) or any affected roadmap graph whose unmet blocker is S003/S008; no plan was promoted or silently unblocked by this closure. ADR-0087 remains the accepted authority; no new ADR was needed. No other subsystem or milestone status changes.

## 12. Registry updates

- `plans/implementation/sessionless-ide-surface-corrective/008-audit-corrective-toast-corpus-cross-session-and-project-vocabulary.md` — status line set to `closed 2026-12-18` with this closure record pointer; original baseline/history left intact.
- `plans/registry.md` — Sessionless closed row in `## Active now` updated to record S003 superseded by S008 and S008 closed 2026-12-18 with `plans/closure/sessionless-ide-surface-corrective/008-status.md`; `## Active subsystem roadmaps` Sessionless row marked **closed 2026-12-18** (S001–S008 complete/superseded; closure record and WP-E receipt named); S003 implementation row notes S008 closed 2026-12-18; S008 implementation row marked **closed 2026-12-18** with WP-A–E commits, WP-E receipt `s008-cross-session`, guard/quick results and closure record; dated 2026-12-18 changelog entry appended under `## Source verification`. No blocked-work row depended on S003/S008; nothing unblocked or silently promoted.
- `plans/subsystems/sessionless-ide-surface-corrective-addendum.md` — top `Status: closed 2026-12-18` with the closure-record pointer; `## 12. Milestone status table` S003 row notes S008 closed, S008 row marked **closed 2026-12-18** with closure record and receipt; dated 2026-12-18 entry appended to the roadmap history.
- `plans/closure/sessionless-ide-surface-corrective/008-status.md` — this 12-section closure record (new). `002-status.md` retains the dated WP-A factual correction from `cd5f4db24`; `003-toast-policy-and-cross-session-delivery.md` remains superseded and no separate S003 closure was created.
- External provenance: `/Users/davidbowman/projects/screenshots/workorder3/receipts/s008-cross-session/` holds frames, text, driver, provider fixture/config, DB/log extracts, `receipt.md` and `repo-mock-check.txt`; the workorder 3 audit files remain in `/Users/davidbowman/projects/screenshots/workorder3/audit/`.

## Source verification

2026-12-18 — verified at HEAD `ef8270ad2688d70f2daa9620209b76f021242280` plus closure-documentation edits only, branch `feat/auto-20261217-8ab62ae2`: `crates/codegg-protocol/src/core.rs` (`AttentionClass`, `CoreEvent::AttentionNotification`), `src/core/attention.rs::{attention_source,compose_attention_label,CoreDaemon::start_attention_forwarder}`, `src/core/event_log.rs::{event_matches_filter,event_matches_raw_filter,should_persist}`, `src/core/transport/daemon_socket.rs` attention transport tests, `src/core/daemon_bootstrap.rs` forwarder start, `crates/codegg-core/src/projection_replay/{safe_publication,publication}.rs`, `crates/codegg-config/src/{schema,paths}.rs`, `crates/codegg-tui/src/app/{mod,modal}.rs` and `runtime/event_loop.rs`, `crates/codegg-tui/src/lib.rs` and `tests/tui_render/tui_render.inc`, `docs/toast-disposition.toml` and `docs/project-vocabulary.toml` (read with Python `tomllib`: 651 toast entries = 319 alert + 332 removed; 172 vocabulary entries = 73 technical + 99 removed), `docs/refusal-disposition.toml`, `scripts/{check_toast_disposition,check_project_vocabulary,check_no_session_named_refusals}.py`, the WP-E receipt package and its `receipt.md`/`provenance.txt`/`captures.log`/`db/*.txt`/`repo-mock-check.txt`, and the external WP-B/WP-C audit tables reproduced above. Re-ran on the closure tree: all plan §11 commands plus additional attention/cross-session/projection/render filters, guards and self-tests, `codegg validate` and `scripts/verify.sh quick` (149/0 in 85.1s) — all passed; `scripts/verify.sh full` was not run per instruction and no hosted CI run is claimed. Counts and hashes are point-in-time; re-derive with the named guard commands before relying on them.
