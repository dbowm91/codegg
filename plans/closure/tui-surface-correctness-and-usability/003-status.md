# TUI Surface Correctness and Usability M003 — Closure Status

Status: **conditionally closed — 11 of 12 §13 criteria are met and the ambient-root escape is closed; research still reads in the frontend because the daemon exposes no research effect, which is §14's stop reported rather than a wire change made**
Date: 2026-12-03
Implementation plan: `plans/implementation/tui-surface-correctness-and-usability/003-silent-failure-async-discipline-and-containment.md`
Roadmap: `plans/subsystems/tui-surface-correctness-and-usability-roadmap.md` §7
Implementation commits reviewed:
- `e58a45c6d` — goal/task refusal feedback, request-scoped completions, containment, picker transport identity, async Logs tail.
- `75222be61` — Logs test exercises the opened surface while the registered tail read is still pending.
- `a9594b33e` — doctor refusal, stale run-detail/plugin tests, effect-registration guard, and toast-manifest reconciliation.

## Result

The implementation commits cover the refusal messages, goal completions, schedule/delete request split, daemon-acknowledged delegation echo, registered/stale-checked run-detail and plugin work, review-open request identity, diff containment, picker transport checks, notification warning, asynchronous Logs tail, and effect-registration guard. The normal guard and its self-test pass in this review.

The research item did not move to the daemon. `crates/codegg-protocol/src` has no case-insensitive `research` match; `crates/codegg-tui/src/commands/research.rs` still constructs `ResearchService` in-process and reads the project workspace. There are **six** `ResearchService::new` call sites in that module: three production starters and three test-only duplicates. The TUI source also has a separate production construction in `App::research_service` (`crates/codegg-tui/src/app/mod.rs`) and its test construction. This is the plan's §14 stop condition, not a completed criterion: the frontend-to-daemon boundary remains crossed for research. No M003 live receipt was captured. The milestone is therefore blocked, not closed.

## Requirement-to-evidence matrix (§13)

| Acceptance criterion | Evidence | Disposition |
|---|---|---|
| Every command path that lacks a daemon, session, or workspace names the missing precondition | `commands::tasks::{start_list_tasks,start_task_schedule,handle_spawn_subagent}` report refusals; `task_refusals_name_missing_session_workspace_and_daemon_without_echoing` covers the task paths. Goal handlers also report absent-client failures. | **Pass (source/unit; live refusal receipt pending)** |
| Goal mutation success or failure reaches the user | `commands::goals::{handle_goal_set,handle_goal_from_file,handle_goal_simple}` post `GoalOperationFinished`; `apply_goal_operation_finished` surfaces failures rather than logging only. | **Pass (source; library result recorded below)** |
| A refused delegation leaves no transcript row claiming success | `handle_spawn_subagent` waits for the daemon completion before adding the echo; `refused_subagent_completion_does_not_echo_a_delegation` asserts the transcript stays empty on refusal. | **Pass (unit; live receipt pending)** |
| Schedule and delete do not invalidate each other | `TaskViewState::schedule_request` is independent of `task_delete_request`; `delete_completion_does_not_finish_a_schedule_request` checks the split. | **Pass (unit)** |
| Run-detail and plugin tasks are registered and drop stale completions | Run-detail uses `run_detail_request` and `TuiTaskKind::RunDetail`; plugin completion captures tab, session, and active-view epoch. Tests: `superseded_run_detail_completion_does_not_mount_dialog` and `plugin_completion_with_moved_view_scope_is_rejected`. | **Pass (unit)** |
| A slow review open cannot replace a newer review | `TuiCommand::ChangeReviewOpened { request_id, .. }` is applied only through the current request state; `stale_review_open_completion_is_dropped` covers stale completion. | **Pass (unit)** |
| Research surfaces read through the daemon, not frontend filesystem access | No research variant is declared under `crates/codegg-protocol/src`; the three production starters in `commands/research.rs` still construct `ResearchService::new(project_dir)`. §14 stops there rather than invent a protocol variant. The other half of that stop — "it does not keep the ambient-root read" — is now satisfied: `resolve_research_root` refuses a missing or empty root before any request begins, so no research read can become cwd-relative. | **Stopped on the daemon gap; containment closed** |
| Diff reader refuses paths outside the workspace | `file_diff::compute_diff_stats` resolves through `resolve_contained_path`; guard self-test rejects an injected containment bypass. | **Pass (source/guard; library result recorded below)** |
| Project picker works in the socket frontend | Both `App::open_project_picker` (`app/modal.rs`) and the `commands/project_picker.rs` copy derive locality from `!app.is_ws_attach_transport()`, not the mode enum. | **Pass (source; no live socket receipt)** |
| Failed notification is visible | `commands::tasks::apply_notification_sent` emits a warning; the refusal site is present in `docs/toast-disposition.toml`. | **Pass (source/manifest)** |
| Logs surface does not block the UI thread on open | `open_logs_window` paints `LogTail::Pending`, then uses a registered task and `spawn_blocking`; `apply_logs_tail_loaded` is request-scoped. The 75222 test exercises the opened placeholder while the read is in flight. | **Pass (unit/source)** |
| Guard is wired, self-testing, and rejects injected violations | `scripts/check_tui_effect_registration.py` is called in `scripts/verify.sh` and CI; normal and `--self-test` runs passed here. | **Pass (guard/self-test)** |

## Owner decisions

Asked on 2026-12-04 whether to amend the plan so research could move behind the daemon — the one criterion this record leaves unmet, and a change §13 rules out — the owner answered **"Leave M003 as is"**. The milestone therefore stays conditionally closed on the §14 stop, the research read stays frontend-local, and no protocol variant is added. That is a decision not to amend the plan, not a waiver of criterion 7: the criterion stays recorded as unmet rather than reclassified.

No other product-owner decision or waiver is recorded in the plan or the reviewed commit messages. No new user-facing command, key, or toast type was introduced.

## Changes and symbols

- `crates/codegg-tui/src/commands/goals.rs` — `GoalOperationFinished`, the three goal mutation handlers, and `apply_goal_operation_finished`.
- `crates/codegg-tui/src/commands/tasks.rs` and `app/state/work_orders.rs` — explicit refusals, `schedule_request`, daemon-confirmed subagent echo, and visible notification failure.
- `crates/codegg-tui/src/app/input.rs` and `runtime/command_dispatch.rs` — registered run-detail request and stale completion handling.
- `crates/codegg-tui/src/commands/plugins.rs` — plugin task scope captures tab/session/active-view epoch; `commands/change_review.rs` — request-scoped review open and stale drop.
- `crates/codegg-tui/src/file_diff.rs` — `resolve_contained_path`; `app/modal.rs` and `commands/project_picker.rs` — transport-based picker locality.
- `crates/codegg-tui/src/app/modal.rs` — `LogTail::{Pending,Loaded}`, `logs_tail_request`, `spawn_blocking`, and `apply_logs_tail_loaded`.
- `scripts/check_tui_effect_registration.py`, `scripts/verify.sh`, `.github/workflows/ci.yml`, and `docs/toast-disposition.toml` — guard, wiring, and refusal disposition reconciliation.
- `crates/codegg-tui/src/commands/research.rs` — `resolve_research_root`, called by all three starters before a request begins. No research protocol effect was added.

## Test-first and failure evidence

- The `75222be61` commit message explains that its earlier placeholder test covered only the body builder; the replacement assertion opens Logs with a command channel and verifies the placeholder while the registered read is in flight. No before/after failing command is recorded in that message.
- The `a9594b33e` commit message records `cargo test -p codegg-tui --lib --locked`: **3,549 passed, 0 failed, 1 ignored**, plus the two stale-completion regressions. This is commit-recorded evidence, not a command run in this closure pass.
- The sibling M005 closure record reports `cargo test -p codegg-tui --test tui_render --locked -- narrow_terminal_surfaces`: **5 passed, 1 failed**; the only failure is M005's `transient_toast_does_not_splice_the_home_placeholder`, not M003. This review did not rerun cargo tests because the shared TUI worktree has uncommitted source edits owned by other workers.
- No M003 pre-fix red test run was recorded in the three inspected commit messages; none is claimed here.
- Ran `python3 scripts/check_toast_disposition.py`: pass, 569 sites across 55 files and 652 entries.
- Ran `python3 scripts/check_tui_effect_registration.py`: pass; 13 direct Tokio spawns are within named budgets and `file_diff.rs` uses the containment helper.
- Ran `python3 scripts/check_tui_effect_registration.py --self-test`: pass; all injected spawn/containment violations were rejected.
- `scripts/verify.sh quick`, cargo tests, and live `tui-test` receipt capture were not run in this pass.

## Live receipt evidence

There is no M003 live receipt. No `*m003*` receipt path was found under `plans/closure/tui-surface-correctness-and-usability/receipts/`; no screen behavior is inferred from unit-test buffers. The plan's session-less refusal receipt at 80x24 and 150x45 remains outstanding.

## Invariant review

- Changed async effects use the registered-task path and the existing `runtime/command_dispatch.rs` completion entry; request/generation checks drop stale run-detail, plugin, review, and Logs completions.
- Schedule and delete have independent request state. The delegation transcript does not claim daemon acceptance before the response.
- `resolve_contained_path` and the self-testing guard preserve workspace containment for the diff reader, including the injected-bypass case.
- Both picker copies ask the app's transport identity. No protocol or public wire change was introduced by the reviewed implementation commits.
- The daemon-owns-research invariant is not satisfied: the frontend-local service construction remains. This is an explicit unresolved finding, not an invariant pass. The weaker invariant §14 also names — no frontend-local read escapes the workspace — does hold, because the starters refuse rather than default the root.

## Roadmap and registry dispositions

Reconciled on 2026-12-03: the roadmap's `Status:` line and its §12 table, and the registry's two rows, all record M003 as `conditionally closed` on the §14 daemon-side stop and name this record. M006's blocker is discharged in the same change. No downstream plan is declared newly eligible, because the research criterion is unmet.

## Remaining blockers and risks

- **High — the research read is still frontend-local.** The protocol has no research effect, so the daemon move needs a protocol variant §13 rules out. Resolve through the daemon-side protocol/handler owner. The ambient-root escape itself is closed (`ab89c98fc`), so what remains is a capability gap rather than a containment defect.
- **Medium — no M003 live receipt.** The integrated pass produced none for these refusal flows; `receipts/integration-pass.md` §5 records that.
- **Resolved — plan §12 documentation.** `docs/tui.md` now describes the refusals (`dbcba9f94`). The research surfaces are deliberately not described as daemon-backed, because they are not.
- **Resolved — planning status mismatch.** The registry, the roadmap and this record now say the same thing.

## Source verification

Verified 2026-12-03 against M003 §§13–15; the three named commits and their stats/messages; current TUI source symbols and tests; `crates/codegg-protocol/src`; the effect guard, toast checker and wiring; M003 receipt paths; M003 roadmap/registry rows; and the docs diff from baseline. Guard commands listed above were run in this pass; cargo tests and live receipt capture were not.