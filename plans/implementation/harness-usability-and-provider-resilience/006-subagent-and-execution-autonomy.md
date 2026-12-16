# Harness Usability and Provider Resilience Milestone 006 — Subagent and execution autonomy

Status: closed

Closure record: `plans/closure/harness-usability-and-provider-resilience/006-status.md`

Repository baseline: `work/workorder2-20261215` at `7d6ecfe39`

Source roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md#16-durable-multilevel-agent-run-hierarchy`
- `plans/000-long-term-specification.md#26-reliability-and-recovery`

Applicable ADRs:

- `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`
- `plans/adrs/ADR-0098-unbounded-execution-budgets-with-opt-in-caps.md`

Primary class: capability

## 1. Objective

Remove default wall-clock and execution-budget caps, guarantee orchestrator visibility of every
subagent terminal outcome, provide reliable poll/steer/stop/restart controls, add `/retry` for
failed orchestrator turns with stopped-status and failed-subagent visibility, and keep long
autonomous runs alive across compaction.

## 2. Why this milestone is ready

The worker/task/notification/loop paths and durable delegated-run store exist; the reported
failures come from default 600 s wall-clock clamping and default ExecutionLimits. ADR-0096 and
ADR-0098 fix the decisions; no new storage protocol is required beyond additive optional fields and
a retry command request.

## 3. Current implementation evidence

- `crates/codegg-config/src/schema.rs` `SubagentConfig` has `wall_clock_timeout_secs` with
  `DEFAULT_SUBAGENT_WALL_CLOCK_TIMEOUT_SECS = 600` and
  `effective_wall_clock_timeout_secs()` defaulting to 600.
- `src/agent/worker.rs` `resolve_subagent_wall_clock_timeout_secs` always min-clamps to the
  configured ceiling; `run_with_subagent_wall_clock_timeout` wraps execution unconditionally and
  returns `ToolError::Timeout("subagent wall-clock timeout exceeded")` (class
  `deadline_exceeded`). It publishes `AppEvent::SubagentFailed` / `SubagentCompleted`.
- `src/tool/task.rs` supports actions status/get/message (steer)/interrupt/wait/cancel/continue/
  groups/claims/handoff; `continue` starts one new attempt of a failed durable child only for a
  recognized transient class, parent-only, at most once per terminal failure, preserving tools/
  paths/sandbox/worktree/model. `get` returns recorded result and transcript tail. The legacy
  in-process path has no terminal push notification; durable path pushes at next turn boundary.
- `src/core/daemon_bootstrap.rs` maps SubagentCompleted/Failed to persisted notifications;
  `src/agent/follow_up.rs` / notification recovery injects pending notifications at turn
  boundary.
- No `/retry` command exists in the catalog. TUI has stopped/failed turn state via
  `SessionState::last_error` but no retry action.
- `src/agent/loop.rs` `ExecutionLimits` defaults max_turns 100, max_tokens 1,000,000, timeout
  600 s; `turn_completion.rs` `check_limits()` stops on steps/turns/tool calls/tokens/timeout and
  `is_budget_stop_reason()` recognizes those strings. Limits are not config-exposed; builtin
  agents use `steps: None`; compaction does not reset counters. Progress recovery uses
  `max_turns` as an outer bound in addition to typed progress signals.
- Tests live across `src/agent/worker.rs`, `src/tool/task.rs`, `src/agent/turn_completion.rs`,
  `crates/codegg-config` and command catalog guards.

## 4. Invariants that must not regress

- Default subagent/orchestrator runs have no wall-clock or turn/token cap; timeout only when
  explicitly configured or explicitly supplied above the safety floor.
- Every terminal subagent outcome is durably persisted and delivered to the orchestrator, including
  when parent and child share a failing provider; /retry and follow-up turns see failed children.
- /retry never auto-restarts subagents; only the orchestrator's explicit restart/continue does.
- Restart preserves the child's recorded authority (tools/paths/sandbox/worktree/model), is
  parent-only and refuses duplicate live attempts.
- Typed progress-recovery termination remains effective when no cap is configured.
- Command catalog/frontend dispatch guards stay green; stopped status is truthful.

## 5. Scope

### In scope

- Opt-in wall-clock timeout (config and guarded per-spawn) and removal of default clamping.
- Durable terminal notifications for both durable and legacy paths; visibility on retry/follow-up.
- Orchestrator controls: poll/status/get, steer, stop/interrupt/cancel, explicit restart/continue
  of provider-timeout/deadline failures; task guidance updates.
- `/retry` command (catalog, daemon request, TUI dispatch/rendering) and stopped status display.
- Optional ExecutionLimits with no defaults, opt-in config caps, compaction/continuation continuity
  and progress-recovery alignment.

### Explicitly out of scope

- Automatic subagent restart or auto-retry of failed orchestrator turns without user action.
- New durable storage schema beyond additive optional fields if required.
- Provider timeout policy (Milestone 005) or approval policy (Milestone 007).

## 6. Required production changes

### Core/domain and config

- Change `SubagentConfig.wall_clock_timeout_secs` to `Option<u64>` default None; remove the
  600 s default; add a declared minimum floor for explicit per-spawn values (e.g., 1200 s) and
  validate explicit values; never derive timeout from `run_budget_secs`.
- Add optional execution cap config keys (turn/tool-call/token/wall-clock) with defaults unset;
  update `codegg.example.jsonc` and config docs. Existing child-total tool call cap remains opt-in.

### Runtime and concurrency

- Worker: wrap execution in timeout only when an explicit config/per-spawn timeout exists; emit
  distinct timeout failure class; ensure terminal event/notice emitted on every exit path.
  Extend `continue`/restart to recover provider-timeout/deadline failures (with same recorded
  attempt context, parent-only, duplicate-live refusal, no silent auto-start). Ensure poll/get/
  message/stop/cancel cover active and recently failed children and return useful state.
- Notification service: persist terminal notices for legacy in-process runs too (or route them
  through the durable notification store); dedupe; deliver at next turn boundary after parent
  provider failures, `/retry` and follow-up messages. Ensure ordering relative to queued prompts.
- Loop/turn completion: make `ExecutionLimits` fields optional with None defaults; only enforce
  configured caps; carry configured cap state across compaction/continuation for one logical run;
  rely on typed progress-recovery termination when unbounded; keep budget stop reason rendering for
  configured caps. Update agent docs.

### Protocol and DTOs

- Add daemon request/command for retrying a failed orchestrator turn (e.g., `SessionRetry` or
  equivalent) carrying session/turn identity and revision/idempotency so double-click/retry does
  not duplicate active turns; return typed states (retrying/refused/no failed turn/auth). Add
  additive fields for stopped/failed status and subagent notice visibility if not already on the
  projection.

### Frontend or operator surface

- Add `/retry` command entry with catalog version/guards updated; dispatch from TUI to daemon;
  render stopped/failed turn state and failed-subagent notices; provide clear feedback when no
  failed turn exists or a turn is already running. Update session panel/subagent display if needed
  for stopped status.

### Documentation and static guards

- Update `architecture/agent.md` (remove max-turns outer bound wording, document opt-in caps and
  progress signals), `architecture/tui.md` / `docs/tui.md` (retry/stopped status) and command
  docs; keep `check_command_catalog_ownership.py` and `check_frontend_action_set.py` passing.

## 7. Ordered work packages

### Work package A — Wall-clock opt-in and notification guarantees

Intent: remove default timeout and ensure every terminal outcome reaches the orchestrator.

Acceptance evidence: config/worker tests for None default and explicit floor, notification tests
covering parent failure then retry/follow-up and legacy path.

### Work package B — Orchestrator controls and restart

Intent: poll/steer/stop/restart provider-timeout failures reliably.

Acceptance evidence: task-tool tests for each action, parent-only/duplicate refusal, restart of
deadline-exceeded child preserving authority, no auto-restart.

### Work package C — /retry and stopped status

Intent: user-facing retry of failed orchestrator turn with failed-subagent visibility.

Acceptance evidence: command catalog, daemon handler tests (idempotent, refused when healthy),
TUI tests and tui-test receipt.

### Work package D — Optional execution caps and continuity

Intent: no default turn/token/time caps; opt-in config caps enforced across compaction.

Acceptance evidence: loop/completion tests for unbounded default, configured thresholds,
compaction continuity, and progress recovery stopping stuck loops.

## 8. Failure, cancellation, restart, and contention semantics

Wall-clock timeout off means cancellation/orchestrator stop/provider errors are the stop paths.
Notification persistence happens before best-effort delivery; daemon restart redelivers undelivered
notices once. /retry refuses while a turn is active, and repeated requests for the same failed turn
are revision/idempotency-guarded. Restart of a child refuses while a live attempt exists and is
parent-only. Cancellation/stop remains prompt. Compaction preserves operation and configured cap
counters.

## 9. Compatibility and migration

Existing configs omitting wall-clock now mean no timeout; explicit values still apply. Existing
notification rows remain readable with additive fields optional. Existing `/task` actions keep
meaning; continue broadens to recoverable provider-timeout failures. New command requires catalog
version update per existing conventions. No destructive migration.

## 10. Required tests

### Focused unit tests

- SubagentConfig default None, explicit floor validation, no clamping from parent budget.
- ExecutionLimits default None; check_limits only stops configured caps; progress recovery still
  stops typed no-progress loops.
- Notification persistence/dedup; task action state transitions.

### Integration tests

- Subagent spawned with no wall clock finishes past old 600 s logic (using simulated time/clock);
  explicit per-spawn below floor refused; config opt-in enforces timeout.
- Parent provider failure followed by /retry or follow-up injects failed-child notice; /retry does
  not restart child; explicit restart of deadline-exceeded child succeeds with same authority.
- Compaction/continuation with configured cap enforces cap; with default None does not stop.

### Restart and recovery tests

- Daemon restart with undelivered child notice delivers once on next turn admission.
- /retry after daemon restart still finds the failed turn state.

### Contention and cancellation tests

- Concurrent /retry requests do not duplicate turns; restart while child running refuses; stop
  during provider wait cancels promptly.

### Security and negative tests

- Parent-only restart/enforce checks; cross-session child access refused.
- Command dispatch guard proves /retry is daemon-effect and authorized.

### Migration and compatibility tests

- Old config without timeout key loads as None; old task actions still parse.

## 11. Required verification commands

```bash
cargo test -p codegg-config --lib -- subagent
cargo test -p codegg --lib -- worker
cargo test -p codegg --lib -- task
cargo test -p codegg --lib -- turn_completion
cargo test -p codegg-tui --lib -- retry
python3 scripts/check_command_catalog_ownership.py
python3 scripts/check_frontend_action_set.py
scripts/verify.sh quick
```

## 12. Documentation updates

- `architecture/agent.md` — opt-in wall clock, optional caps, progress recovery.
- `architecture/tui.md` / `docs/tui.md` — /retry, stopped status, subagent notices.
- `docs/configuration.md` / `codegg.example.jsonc` — new optional keys and defaults.
- Task tool description — restart/continue semantics and guidance not to impose short wall clocks.

## 13. Acceptance criteria

- Subagents and orchestrators run with no default wall-clock/turn/token cap; explicit opt-in
  config or guarded per-spawn wall clock works and rejects unsafe short values.
- Every subagent terminal outcome, including provider timeout, is durably reported to the
  orchestrator and visible after /retry or follow-up.
- Orchestrator can poll, steer, stop and restart failed (including provider-timeout) subagents.
- `/retry` retries the failed orchestrator turn, displays stopped status and failed subagents,
  and does not auto-restart subagents.
- Long turns continue through compaction without a default execution-budget stop; opt-in caps are
  enforced.

## 14. Stop conditions

- If a durable notification/protocol change would require a storage layout break beyond additive
  fields, stop and report.
- If removing the max-turns outer bound reveals a progress-recovery safety gap not covered by typed
  stop signals, stop and report rather than shipping an unbounded futile loop.
- If /retry would need a new command authority semantics beyond existing turn admission, stop and
  report.

## 15. Closure evidence required

Focused/integration/restart test output, command/provider guards, docs and config example updates,
tui-test /retry receipt if feasible, and live OpenScale evidence from Milestone 009.

## 16. Handoff notes

Existing tests may assume 100-turn or 600 s defaults; update them to set explicit caps rather than
reintroducing defaults. Never auto-restart children from /retry. Use absolute candidate paths; the
default shell cwd is another mixed worktree.
