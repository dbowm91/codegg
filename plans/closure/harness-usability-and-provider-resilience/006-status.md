# Harness Usability and Provider Resilience Milestone 006 — Closure Status

Status: closed 2026-12-16

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/006-subagent-and-execution-autonomy.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Repository baseline reviewed: `work/workorder2-20261215` at `83a3877ff`.
Implementation commit: `81a667051` — feat(agent): subagent and execution autonomy with /retry (M006).
Follow-up test commit: `9b48c2bf0` — test(agent): prove omitted wall clock outlives the old default (M006).

## 1. Executive finding

Milestone 006 is closed. Subagent wall-clock timeouts are opt-in only: the config field is
`Option<u64>` with no default, an explicit per-spawn or configured value is never clamped to the
parent/run budget, and a value below `MIN_SUBAGENT_WALL_CLOCK_TIMEOUT_SECS = 1200` is refused. A
paused-time test sleeps past the former 600-second default with no timer installed and completes.
`ExecutionLimits` and `ExecutionConfig` caps are optional and enforced only when configured, and
configured caps survive compaction. The legacy in-process subagent path now records terminal notices
through the durable `JobNotificationService`; the restart test proves an undelivered notice survives
a restart and delivers once. The task tool's explicit `continue` action restarts a failed durable
child under its recorded tools, paths, sandbox, worktree and model, is parent-only and at most once per
terminal failure, and includes deadline-exceeded children. `/retry` is catalogued at version 25: it
reuses ordinary turn admission for the latest failed turn, returns typed refusals, records a durable
112-byte retry payload, falls back to the failed turn's recorded model only when no durable selection
exists, and never restarts a subagent. The clean-tree `tui-test` receipt at `9b48c2bf0` shows the
`/retry` hint on the failed turn, a successful retry, durable failed/completed receipts, four
provider events, and the `S007_RETRY_OK` reply. Live OpenScale evidence for this line remains owned
by Milestone 009 per plan §15 and is not claimed here.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| No default subagent wall clock; explicit config or per-spawn timeout works and rejects unsafe short values | `crates/codegg-config/src/schema.rs`: `SubagentConfig.wall_clock_timeout_secs: Option<u64>`, `MIN_SUBAGENT_WALL_CLOCK_TIMEOUT_SECS = 1200`, `SubagentConfig::validate`, `ExecutionConfig` optional caps, test `subagent_wall_clock_floor_and_execution_caps_are_opt_in`; `src/agent/worker.rs`: `resolve_subagent_wall_clock_timeout_secs`, `run_subagent_execution`, tests `explicit_timeout_is_optional_and_never_clamped_to_parent_budget`, `no_wall_clock_completes_past_the_old_six_hundred_second_default`, `timeout_signals_cancellation_and_returns_a_typed_timeout`, `wall_clock_timeout_classifies_as_deadline_exceeded`; `src/tool/task.rs`: `wall_clock_timeout_secs` schema minimum 1200 and per-spawn floor check | pass | `None` installs no timer; `Some(1800)` beside configured `Some(3600)` stays 1800; 600 s and 0 s are refused; the paused-time test reaches simulated 601 s and completes. `cargo test -p codegg --lib -- worker` ran 29 tests. |
| No default turn/token/tool-call cap; configured execution caps are enforced and survive compaction; typed progress recovery remains | `src/agent/loop.rs`: `ExecutionLimits { max_turns: Option<usize>, max_tokens: Option<usize>, timeout: Option<Duration> }`, `set_limits`, `set_max_tool_calls`, `tighten_max_tool_calls`; `src/agent/turn_completion.rs`: `check_limits`, tests `execution_limits_enforce_only_configured_caps`, `configured_execution_caps_survive_compaction`, `an_interrupt_outranks_a_retained_limit_reason`; `src/agent/progress_recovery.rs` suite | pass | `turn_completion` ran 9 tests; `progress_recovery` ran 31 tests; an omitted axis is never enforced, and configured counters carry across compaction. |
| Every subagent terminal outcome is durably recorded and visible at the next turn boundary, including after restart, `/retry` or follow-up | `src/agent/worker.rs`: `SubAgentSpawner::send_async_with_notice` records completed/timed_out/failed/cancelled through `JobNotificationService::record_terminal_for_watch`; `src/tool/task.rs`: `subscribe_delegated_notice` and the legacy subscription path; `src/scheduler/job_notifications.rs` tests `foreground_job_without_subscription_produces_no_notice`, `interrupted_never_produces_notice`, `the_delegated_notice_names_the_run`; `src/agent/job_notification_recovery.rs` test `a_legacy_notice_survives_restart_and_delivers_once` | pass | The restart test ran and passed; the durable notice row is committed before best-effort delivery and is injected by the existing turn-boundary path. |
| Orchestrator can poll, steer, stop and restart failed subagents, including provider-timeout/deadline failures | `src/tool/task.rs`: action schema and `continue_delegated_run`, tool description `/retry never restarts a child`; tests `task_tool_exposes_bounded_coordination_actions_without_handoff_control`, `terminal_run_guidance_stops_polling_and_bounds_continuation`, `cancel_acknowledged_leads_and_demotes_handoff_detail`; `tests/agent_loop/delegated_continuation_c004.inc`: `a_deadline_exceeded_child_is_continued_with_its_recorded_authority`, `a_duplicate_continuation_is_refused_and_never_replayed`, `two_concurrent_continuations_leave_exactly_one_winner`, `a_continuation_is_refused_for_each_failure_class_that_is_not_continuable`, `a_continuation_is_refused_for_a_wrong_principal`, `the_continuations_outcome_arrives_through_the_durable_notice_path`; `src/core/daemon.rs`: `turn_steer_wrong_id_rejected`, `turn_steer_correct_id_succeeds`; `src/core/daemon_commands.rs`: `the_subagent_send_row_steers_the_resolved_session_turn`; `src/agent/run_control.rs`: `controls_are_authorized_delivered_at_boundary_and_restart_safe` | pass | `cargo test -p codegg --lib -- task` ran 54 tests; `-- turn_steer` ran 2; the agent_loop continuation test ran and passed; continuation preserves recorded authority and refuses duplicate/concurrent attempts. |
| `/retry` retries the failed orchestrator turn once with typed refusals, idempotency and a durable prompt payload | `crates/codegg-core/src/command_catalog.rs`: version 25, `/retry`, test `the_catalog_version_includes_retry`; `crates/codegg-protocol/src/core.rs`: `CoreRequest::SessionRetry { session_id, expected_turn_id }`; `crates/codegg-core/src/authorization/policy.rs`: `SessionRetry` → `session_retry` (`ViaSession`, `AgentInvoke`); `crates/codegg-core/src/audit_instrumentation.rs`: `("session_retry", "prompt_submit")`; `src/core/daemon_turns.rs`: `TurnRetryPayload { text, plan_mode, model }`, `SessionRetry` admission rewrite of `TurnSubmit`, `resolve_prompt_submit_composition_with_fallback`; `src/core/session_control.rs`: `latest_failed_turn_receipt`; `src/core/daemon.rs` tests `session_retry_refuses_when_no_failed_turn_exists`, `session_retry_refuses_a_changed_or_active_failed_turn`, `session_retry_requires_a_captured_prompt_payload`, `session_retry_recomposes_the_failed_turn_once`, `session_retry_uses_the_recorded_model_without_a_selection`, `the_retry_command_admits_the_failed_turn`, `turn_submit_records_the_named_model_for_retry`, `session_retry_finds_the_failed_turn_after_a_restart` | pass | 6 `session_retry` tests plus the command-admission and model-recording tests passed; request-id admission makes a repeated retry converge; durable selection wins, including `LegacyUnresolved` → `model_unresolved`; the failed turn's recorded model is the fallback only without a selection. |
| `/retry` displays stopped/failed state and failed subagents, retries only on user action, and never auto-restarts subagents | `crates/codegg-tui/src/commands/turn_control.rs`: `retry`, `apply_retry_result`, tests `retry_result_admits_a_new_turn_and_clears_the_stopped_state`, `retry_result_from_another_session_is_ignored`, `retry_refusals_keep_the_failed_turn_and_say_why`, `a_failed_turn_advertises_retry_in_the_key_hint`, `a_working_turn_refuses_retry_without_sending`; `crates/codegg-tui/src/app/mod.rs`: `failed_turn_id`, `stopped_turn`, `llm_buffer_key_hints`; `crates/codegg-tui/src/command_route_tests.rs`: `the_retry_command_carries_the_failed_turn_id`; `crates/codegg-tui/src/runtime/app_events.rs`: `AppEvent::SubagentFailed` rendering; durable child notices | pass | `cargo test -p codegg-tui --lib -- retry` ran 12 tests; the TUI sends `expected_turn_id` only from `failed_turn_id`, clears stopped state only on an admitted retry, preserves it on refusal, and the daemon retry path composes a fresh `TurnSubmit` without touching child runs. The clean-tree receipt at `9b48c2bf0` confirms the live TUI path. |
| Config, protocol, storage and catalog compatibility | `crates/codegg-config/src/schema.rs` optional keys; `crates/codegg-core/src/session/schema.rs` and `storage/mod.rs`: layout 104 adds nullable `retry_payload_json`; `crates/codegg-core/src/storage/mod.rs`: `STORAGE_LAYOUT_VERSION = 104`; `crates/codegg-protocol/src/core.rs` additive `SessionRetry`; `crates/codegg-core/src/command_catalog.rs`: version 25; `crates/codegg-core/src/session/schema.rs` migration | pass | Old config without timeout loads `None`; old task actions still parse; migration is additive and nullable; the generated storage-catalog table names `retry_payload_json`. |
| Docs, guards and focused verification reflect the contract | `architecture/agent.md`, `architecture/command.md`, `architecture/config.md`, `architecture/config-catalog.md`, `architecture/overview.md`, `architecture/storage-catalog.md`, `architecture/tui.md`, `docs/configuration.md`, `docs/tui.md`, `codegg.example.jsonc`; focused tests and guards in §4 | pass | `architecture/command.md` catalog-version sentence corrected to 25 after `/test history` was confirmed to hold version 24; dated 2026-12-16 source verification. |

## 3. Production implementation evidence

- `crates/codegg-config/src/schema.rs`: `SubagentConfig.wall_clock_timeout_secs: Option<u64>`,
  `MIN_SUBAGENT_WALL_CLOCK_TIMEOUT_SECS = 1200`, `SubagentConfig::validate`,
  `ExecutionConfig { max_turns, max_tool_calls, max_tokens, wall_clock_timeout_secs }` all optional,
  `ExecutionConfig::validate` rejects zero; config-catalog, path and provenance metadata carry the new
  `execution` and `subagent.wall_clock_timeout_secs` keys.
- `src/agent/worker.rs`: `resolve_subagent_wall_clock_timeout_secs` validates both requested and
  configured values against the floor and returns the explicit value without clamping;
  `run_subagent_execution` installs the timeout only for `Some`; `run_with_subagent_wall_clock_timeout`
  signals cancellation and returns typed `deadline_exceeded`; `SubAgentSpawner::send_async_with_notice`
  records every legacy terminal outcome through `JobNotificationService::record_terminal_for_watch`
  after `handle_response`, with `completed`/`timed_out`/`failed`/`cancelled` statuses.
- `src/tool/task.rs`: `TaskTool` schema adds `wall_clock_timeout_secs` with `minimum: 1200` and
  rejects short explicit values; `subscribe_delegated_notice` owns the durable delegated job
  subscription; `continue_delegated_run` continues a recognized failed durable child under the
  recorded authority; the tool description documents opt-in wall clock, restart/continue semantics and
  that `/retry` never restarts a child.
- `src/agent/loop.rs` and `src/agent/turn_completion.rs`: `ExecutionLimits` fields are optional
  with `Default` all-`None`; `set_limits`, `set_max_tool_calls` and `tighten_max_tool_calls`
  carry configured caps across compaction and child execution; `check_limits` returns a configured cap
  reason and is otherwise silent; interrupts outrank retained limit reasons.
- `src/scheduler/job_notifications.rs` and `src/agent/job_notification_recovery.rs`: delegated
  terminal notices use the durable notification store; interrupt never produces a notice; a legacy
  notice committed before a restart is injected/delivered once.
- `src/core/daemon_turns.rs`: `TurnRetryPayload` stores the failed prompt text, `plan_mode` and
  the frontend-named model; `handle_turns_request` rewrites `CoreRequest::SessionRetry` into an
  ordinary `TurnSubmit` after checking request-id identity, active turn, latest failed receipt,
  expected turn id and captured payload; `resolve_prompt_submit_composition_with_fallback` prefers a
  durable session selection (including refusing `LegacyUnresolved`) and falls back to the recorded
  model only when no durable selection exists; `TurnSubmit` records `retry_payload_json` on the
  admission receipt.
- `src/core/daemon.rs`, `src/core/daemon_commands.rs`, `src/core/daemon_control.rs`,
  `src/core/daemon_family.rs`: route and dispatch `SessionRetry`, the `retry` command form and
  session owner filters; `src/core/daemon_bootstrap.rs` keeps the terminal notice recovery path.
- `crates/codegg-core/src/command_catalog.rs`: version 25, `retry` descriptor (daemon effect,
  `CommandExecute`); `crates/codegg-core/src/authorization/policy.rs`: `SessionRetry` → `session_retry`
  under `ViaSession` and `AgentInvoke`; `crates/codegg-core/src/audit_instrumentation.rs`:
  `("session_retry", "prompt_submit")`; `crates/codegg-core/src/session_control.rs`:
  `latest_failed_turn_receipt`; `crates/codegg-core/src/session/schema.rs` and
  `crates/codegg-core/src/storage/mod.rs`: layout version 104 and nullable `retry_payload_json`.
- `crates/codegg-protocol/src/core.rs`: `CoreRequest::SessionRetry { session_id, expected_turn_id }`.
- `crates/codegg-tui/src/command.rs`, `crates/codegg-tui/src/commands/turn_control.rs`,
  `crates/codegg-tui/src/command_route_tests.rs`, `crates/codegg-tui/src/runtime/command_dispatch.rs`,
  `crates/codegg-tui/src/app/mod.rs`: `/retry` registration, TUI dispatch, stopped/failed state,
  admission/refusal handling, key hint, and session-switch clearing.
- `tests/agent_loop/delegated_continuation_c004.inc`: deadline-exceeded continuation retains the
  recorded authority, duplicate and concurrent continuation refusals, and the durable notice path.

## 4. Verification executed

### Commands run at `9b48c2bf0`

```bash
CARGO_BUILD_JOBS=2 cargo test -p codegg-config --lib --locked -- subagent
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked -- worker
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked -- task
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked -- turn_completion
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked -- progress_recovery
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked -- a_legacy_notice_survives_restart_and_delivers_once
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked -- session_retry
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked -- turn_submit_records_the_named_model_for_retry
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked -- the_retry_command_admits_the_failed_turn
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked -- turn_steer
CARGO_BUILD_JOBS=2 cargo test --test agent_loop --locked -- a_deadline_exceeded_child_is_continued_with_its_recorded_authority
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib --locked -- retry
python3 scripts/check_command_catalog_ownership.py
python3 scripts/check_frontend_action_set.py
python3 scripts/check_toast_disposition.py
python3 scripts/check_no_session_named_refusals.py
python3 scripts/check_audit_coverage.py
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
python3 scripts/check_comment_budget.py
python3 scripts/check_test_portfolio.py
python3 scripts/command_surface_census.py
scripts/verify.sh quick
```

### Results

- `codegg-config -- subagent`: 2 passed, 0 failed.
- `codegg -- worker`: 29 passed, 0 failed.
- `codegg -- task`: 54 passed, 0 failed.
- `codegg -- turn_completion`: 9 passed, 0 failed.
- `codegg -- progress_recovery`: 31 passed, 0 failed.
- `a_legacy_notice_survives_restart_and_delivers_once`: 1 passed, 0 failed.
- `session_retry`: 6 passed, 0 failed; `turn_submit_records_the_named_model_for_retry`: 1 passed;
  `the_retry_command_admits_the_failed_turn`: 1 passed.
- `turn_steer`: 2 passed, 0 failed.
- `agent_loop` deadline-exceeded continuation: 1 passed, 0 failed.
- `codegg-tui -- retry`: 12 passed, 0 failed.
- Guards: command catalog clean; frontend action set clean; toast-disposition 565 sites across 55 files
  with 649 entries; refusal-disposition 104 observed with 119 recorded; audit coverage, test assertion
  quality, test duplication and comment budget all passed; test portfolio 19,462 functions, ceiling
  19,462, banked 2026-12-16 at `81a667051`.
- `scripts/command_surface_census.py`: `composer_rows=84`, `builtin_rows=79`, `catalog_ids=84`,
  `dispatch_arms=79`, `effect_rows=89`, `stubs=0`.
- `scripts/verify.sh quick`: exited 0 (`Quick verification passed`).

### Exact-head `/retry` TUI receipt

Receipt root: `/Users/davidbowman/projects/screenshots/workorder2/receipts/006-subagent-retry/`.

- `provenance.txt`: HEAD `9b48c2bf07f4742216814b4dfead7b3b3cf052ef`; clean status and diff
  sha `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855`; binary sha
  `41a1de2dbe3fbc450da5b3cebefb053fa89ba8ab73d043bf3756a4374bbfe507`.
- Driver output: failed turn visible with the `/retry` hint; retry succeeded and the receipt was
  captured.
- `provider-events.txt`: seq 1–2 `auth_failure`; seq 3–4 `retry_success`; model
  `s006-synthetic` on loopback.
- `db/turn-admission-receipts.txt`: failed `turn-71609e16-e408-458a-8292-584c274c8e65`, completed
  `turn-669d1df5-1cff-46c0-afe3-6aebcdf9a4c8`; both carry `has_retry_payload=1` and 112 bytes.
- `db/core-event-log.txt`: `turn_started` seq 3, `turn_failed` seq 6, retry `turn_started` seq 9,
  `turn_completed` seq 15.
- Captures: `screens/failed-turn.png`, `screens/retry-success.png`, `text/failed-turn.txt`,
  `text/retry-success.txt`; the success text contains `S007_RETRY_OK`.

## 5. Invariant review

- No default wall clock: an omitted `SubagentConfig.wall_clock_timeout_secs` and omitted per-spawn
  `wall_clock_timeout_secs` resolve to `None`; only an explicit value installs a timer, and an
  explicit value is never clamped to a parent or durable-run budget.
- Explicit wall-clock values below 1200 seconds are refused in config validation, the per-spawn schema
  and worker resolution; timeout expiry signals the existing cancellation channel, allows the 5-second
  cleanup grace and records `deadline_exceeded`.
- No default `ExecutionLimits` axis is enforced; configured axes remain effective across compaction
  and continuation; typed progress-recovery termination, cancellation and policy outcomes remain the stop
  paths when no cap is configured.
- Every terminal subagent outcome is persisted as a durable notice before best-effort delivery; a
  legacy notice survives restart and delivers once; `interrupted` never produces a notice.
- Only the spawning parent may `continue` a durable child; `continue` preserves the recorded
  tools, paths, sandbox, worktree and model, refuses a live duplicate or concurrent attempt, and is
  limited to one attempt per terminal failure.
- `/retry` is one admission path through `TurnSubmit`: it reuses request-id idempotency, authority,
  authz and audit; a durable selection wins (including `LegacyUnresolved` → `model_unresolved`);
  the failed turn's recorded model is a fallback only when no durable selection exists; it never
  restarts a child.
- The TUI refuses `/retry` while `Working` and without a session; a refusal preserves
  `failed_turn_id` and `stopped_turn`; a successful admission clears both and adopts the new
  active turn.

## 6. Failure and recovery review

- A failed subagent records `failed`; a timeout records `timed_out` with
  `deadline_exceeded`; a cancelled run records `cancelled`; each is persisted before delivery and
  survives a daemon restart. The notification recovery path backfills committed terminal notices and
  dedupes by notice id.
- `/retry` returns typed errors for no failed turn, active turn, changed failed turn,
  missing/invalid retry payload, unbound session, conflicting request identity and missing durable
  selection. A second request with the same request id converges on the admitted receipt instead of
  creating another turn; a new retry after a changed failure is refused with `retry_turn_changed`.
- A restart keeps the failed `turn_admission_receipt` and the `retry_payload_json`; the daemon
  finds the latest failed turn after restart and recomposes once.
- A deadline-exceeded child can be continued by its parent with its recorded authority; duplicate or
  concurrent continuations leave one winner and the outcome arrives through the durable notice path.
- `/retry` never automatically restarts a subagent; only an explicit parent `task` action
  `continue` does.

## 7. Migration and compatibility review

- Storage layout version 104 adds nullable `turn_admission_receipt.retry_payload_json`; the
  migration is additive, matches the generated storage catalog, and leaves existing rows readable with
  `None`.
- `CoreRequest::SessionRetry` is an additive protocol variant; its `expected_turn_id` is optional
  and absent in older callers.
- Existing configs that omit `subagent.wall_clock_timeout_secs` and `execution.*` load as
  `None`; explicit legacy timeout values remain valid; per-spawn `wall_clock_timeout_secs` is
  optional and omitted requests run without a timer.
- Existing task actions keep their meanings; `continue` broadens only to recognized recoverable
  failure classes including provider timeout/deadline; old task actions still parse.
- The command catalog moved to version 25; `/retry` is one new daemon-effect identity and one
  `BuiltinSlashAction` variant. `docs/configuration.md`, `docs/tui.md`,
  `codegg.example.jsonc`, and the architecture docs carry the user-facing and contract updates.

## 8. Security review

- `/retry` goes through the existing session-scoped authorization: `SessionRetry` maps to
  `session_retry` with `ViaSession` scope and `AgentInvoke` capability; the daemon preserves the
  original authority, authz decision and request-id digest when it rewrites the request into
  `TurnSubmit`; the audit mapping is `("session_retry", "prompt_submit")`.
- The failed prompt is stored in the durable session database only as the captured retry payload; the
  retry path does not read the frontend copy and does not log prompt text or credentials. No provider
  key was used by the receipt; the mock provider is loopback-only and synthetic.
- Subagent continuation is parent-only and refuses a wrong principal, a missing live parent, a
  cancelled run, a superseded run, an expired authorization, and every non-continuable failure class;
  it can never widen the recorded tool, path, sandbox, worktree or model authority.
- The TUI refuses `/retry` locally while a turn is active, while the session is `Working`, or
  without a failed turn; the daemon refuses an active turn, changed turn, missing payload, missing
  durable selection and identity conflict.

## 9. Documentation and operations

- `architecture/agent.md`: opt-in wall-clock timeout and floor, optional `ExecutionLimits` caps,
  compaction continuity, and progress-recovery stop paths; dated 2026-12-16 Source verification.
- `architecture/command.md`: built-in count 84, `/retry` and catalog version 25 (corrected from 24
  after `/test history` was found to hold 24); dated 2026-12-16 Source verification.
- `architecture/config.md` and `architecture/config-catalog.md`: `execution` and subagent timeout
  keys; optional shapes, defaults and validation; dated 2026-12-16 where the document carries a
  verification note.
- `architecture/overview.md`: verified counts updated for 301 CoreRequest variants, 203 CoreResponse
  variants, 296 authorized operations, 84 built-in slash commands, storage layout 104 and 19,462 test
  functions; dated 2026-12-16 reconciliation paragraph.
- `architecture/storage-catalog.md`: generated layout version 104 with nullable
  `retry_payload_json` (generated, not hand-edited).
- `architecture/tui.md`: `/retry`, stopped/failed state, failed-child notices and the receipt
  expectations; dated 2026-12-16 Source verification.
- `docs/configuration.md` and `codegg.example.jsonc`: opt-in `subagent.wall_clock_timeout_secs`
  and optional `execution` caps with no defaults; `docs/tui.md`: `/retry` and stopped-state
  behavior; dated 2026-12-16.
- `docs/toast-disposition.toml`: 649 entries / 565 sites after five retry toast decisions recorded
  through the sanctioned writer; `docs/refusal-disposition.toml` unchanged (the no-session message is
  data-state wording, not a session-named refusal).

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | The exact-head `/retry` receipt exercises the TUI path over a loopback synthetic provider (`s006-synthetic`) rather than a live OpenScale request. | The local TUI, daemon admission and retry behavior are proven; the live provider transport for this line is not separately captured here. | Plan §15 sources live OpenScale evidence from Milestone 009, which remains ready; this closure does not claim live provider acceptance. |
| low | `core::daemon::tests::turn_submit_uses_injected_runtime` fails at `src/core/daemon.rs:8217` with `agent_trust_unanswered` (no trust decision for the test directory). The test body is not touched by Milestone 006. | One pre-existing library test remains red, so the full `codegg` lib suite cannot be reported green. | Recorded as a pre-existing unrelated defect; the milestone's focused tests, integration continuation test, guards and quick gate are green. Fix the admission test helper separately rather than treating this as an M006 regression. |

## 11. Roadmap disposition

Milestone 006 is complete and closed. Milestones 007, 008 and 009 remain ready; Milestone 009 still
depends on 003, 005, 007 and 008, with 003, 005 and 006 now closed. The live OpenScale evidence
required by plan §15 remains Milestone 009's responsibility, as stated in its plan.

## 12. Registry updates

- Registry subsystem row updated to M001–M006 and M010 closed, M007–M009 ready, with the closure
  record for M006 added.
- Implementation-plan table row M006 marked closed with its closure record.
- Roadmap milestone status table row 006 marked closed with this closure record; row 009's blockers
  now name 003, 005, 007 and 008.

## Source verification

Verified 2026-12-16 against the tree at `9b48c2bf0` (Milestone 006 implementation plus the
paused-time test), the focused and integration test runs listed in §4, the command-surface census,
the listed guards, and the clean receipt under
`/Users/davidbowman/projects/screenshots/workorder2/receipts/006-subagent-retry/`. The unrelated
pre-existing `turn_submit_uses_injected_runtime` failure was reproduced on the same tree and is
recorded in §10; it is not counted as Milestone 006 evidence.
