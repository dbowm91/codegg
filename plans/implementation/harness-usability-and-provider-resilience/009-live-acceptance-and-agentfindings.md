# Harness Usability and Provider Resilience Milestone 009 — Live acceptance and agentfindings

Status: closed

Closure record: `plans/closure/harness-usability-and-provider-resilience/009-status.md`

Repository baseline: `work/workorder2-20261215` at `7d6ecfe39`

Source roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md#26-reliability-and-recovery`
- `plans/000-long-term-specification.md#30-completion-criteria`

Applicable ADRs:

- `plans/adrs/ADR-0094-embedded-eggpass-oauth-provider-connections.md`
- `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`
- `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`
- `plans/adrs/ADR-0097-sandbox-scoped-approval-policy-and-live-mode-changes.md`
- `plans/adrs/ADR-0098-unbounded-execution-budgets-with-opt-in-caps.md`

Primary class: capability

## 1. Objective

Prove the harness end to end with live OpenScale runs: real subagent and orchestrator tasks, the
work-order agentfindings prompt at deepseek/deepseek-v4.1-flash max reasoning in YOLO mode, truthful
display/timeout/budget behavior, mid-turn /approval, and up to five review-and-fix iterations until
the agent reports no apparent issues.

## 2. Why this milestone is ready

Milestones 001–008 provide the UI, provider, resilience, subagent, approval and model changes.
The work-order key and provider are available; an isolated live-TUI driver pattern already exists
as precedent (`plans/closure/sessionless-ide-surface-corrective/receipts/s007-live-r4/driver/run-s007-live-r4.sh`).
Work-order provenance directory is available for receipts and screenshots.

## 3. Current implementation evidence

- Precedent driver uses isolated `HOME`/`CODEGG_DAEMON_HOME`/`CODEGG_TUI_CONFIG`,
  `tui-test` sessions, synthetic loopback provider, refusal to overwrite screenshots and manifest
  capture. Local `tui-test` binary exists at `/Users/davidbowman/.local/bin/tui-test`.
- OpenScale base `https://api.openscale.so/v1`; the work-order key can list 19 models including
  `deepseek/deepseek-v4.1-flash` (context ~1,048,568, max output 384,000, reasoning_effort
  none/low/high/max, input text+image). Expected TTFS can exceed 220 s; the prompt may take over an
  hour. Only this model may be used for live OpenScale testing.
- `/approval` exists but mid-turn propagation is added in Milestone 007; /models display and
  favorites are added in Milestone 002/008; /retry and subagent controls in 006.
- No owner daemon/config/session state may be touched; use isolated HOME/daemon dirs and never read
  `~/.config/eggpass` or provider secrets from owner state.

## 4. Invariants that must not regress

- The OpenScale key is read at runtime and never written to tracked files, logs, screenshots or
  committed provenance; only `deepseek/deepseek-v4.1-flash` is used on OpenScale.
- Live runs use isolated HOME/daemon/config/workspace state; owner runtime state and the mixed
  pre-existing worktree remain untouched.
- Every run records model, reasoning level, YOLO/approval mode, timestamps, outcome and artifact
  paths; failures/timeouts are reported honestly, not hidden.
- Corrective plans created from agentfindings are reviewed/implemented rather than ignoring
  findings; iterations stop only when the agent reports no apparent issues or 5 iterations occur.

## 5. Scope

### In scope

- Isolated live driver and provenance receipts under `/Users/davidbowman/projects/screenshots/workorder2/`.
- A live OpenScale connection/model-reasoning/YOLO verification, including a real orchestrator +
  subagent task proving delegated work and terminal notification.
- Repeated exact agentfindings prompt runs (up to 5 iterations), review findings, create/implement
  corrective plans in this subsystem (numbers 010+ as needed), rerun.
- Live mid-turn /approval test (ask agent to test harness and change /approval during the turn),
  truthful model display check, and long-duration/timeout/execution-budget resilience proof.

### Explicitly out of scope

- Committing/pushing anything from the live test workspace.
- Using any OpenScale model other than `deepseek/deepseek-v4.1-flash`.
- Guaranteeing interactive ChatGPT/x.ai OAuth sign-in if no user consent is available.

## 6. Required production changes

### Infrastructure and test harness

- Build/copy the candidate binary into the live environment (not from the mixed worktree or stale
  installed binary), with isolated data dirs and config under the workorder2 provenance area.
- Create an OpenScale connection pointing at `https://api.openscale.so/v1` with the key injected
  at runtime (prefer env interpolation over writing the key; if config requires a literal, store in
  isolated config with restrictive permissions outside the repo and never print it). Select
  `deepseek/deepseek-v4.1-flash` with max reasoning; use YOLO for prompt runs; confirm model
  display matches runtime.
- Use `tui-test` per the tui-test skill for TUI interaction where needed and direct daemon/CLI
  observation for long polling; capture screenshots/receipts without overwriting prior evidence.

### Corrective plans

- For each iteration's `agentfindings.md`, review findings, create bounded corrective plans under
  `plans/implementation/harness-usability-and-provider-resilience/` (starting at 010), register
  them, implement/verify, commit locally, then rerun the prompt. Record findings disposition
  (fixed, deferred with reason, rejected) in closure evidence.

### Documentation and provenance

- Write per-run manifest/README under the provenance directory: prompt text exact, model/reasoning,
  mode, start/end times, TTFS/outcome, agentfindings.md copy, screenshots, driver script, command
  log without secrets. Update the work order document with concise status if appropriate.

## 7. Ordered work packages

### Work package A — Isolated live driver and connection proof

Intent: prove OpenScale connection, catalog entry, model selection max reasoning, and truthful
display in isolated state.

Acceptance evidence: receipt showing connection created, model list containing deepseek model,
selected max reasoning, display matches runtime, no key leakage.

### Work package B — Real subagent/orchestrator live task

Intent: prove subagents conduct real work (file reads/writes) and orchestrator receives terminal
notification and can poll/steer/stop/restart as applicable.

Acceptance evidence: receipt with spawned subagent performing real workspace work, terminal notice
observed, output files; no wall-clock or budget stop.

### Work package C — Exact agentfindings prompt iterations (up to 5)

Intent: run the exact prompt from work order in YOLO mode on OpenScale deepseek/deepseek-v4.1-flash
max reasoning, poll to completion, review agentfindings.md, fix issues, rerun.

Acceptance evidence: agentfindings.md per iteration, receipts with timings, corrective plan commits,
final iteration with no apparent issues or documented 5-iteration stop.

### Work package D — Mid-turn /approval live check

Intent: during an agent turn, change /approval mode through the TUI and verify immediate effect.

Acceptance evidence: tui-test receipt/screenshots showing mode change during active turn and
subsequent tool behavior matching the new mode.

## 8. Failure, cancellation, restart, and contention semantics

If a live run fails/times out because of a code defect, preserve logs/receipts, create/execute a
corrective plan, and rerun. If OpenScale queue makes a run exceed an hour, poll at bounded intervals
and do not kill it prematurely; /stop remains available if truly stuck and the event is recorded. If
the key or network is unavailable, stop and report external unavailability rather than substituting
another provider/model. Each iteration starts from a clean isolated workspace or a clearly recorded
continuation.

## 9. Compatibility and migration

Live environment is disposable and isolated; no migration of owner state. Corrective plans follow
the same registry lifecycle and land in the candidate branch.

## 10. Required tests

### Focused unit tests

- Covered by milestones 001–008; live plan adds regression tests for every defect found in
  agentfindings iterations.

### Integration tests

- Live isolated driver script tests (can run with synthetic loopback provider first to validate
  capture/polling), then real OpenScale runs.

### Restart and recovery tests

- Verify a long run can survive harness compaction/continuation; verify /retry of a failed turn and
  failed-subagent visibility live if a failure occurs.

### Contention and cancellation tests

- Observe OpenScale concurrency-bound behavior (two calls) and cancellation/stop; record results.

### Security and negative tests

- Verify key is absent from git status/diff/logs/receipts/screenshots; isolated HOME differs from
  owner HOME; no writes to pre-existing mixed worktree.

## 11. Required verification commands

```bash
# build candidate binary from this worktree, then run the isolated driver
cargo build --bin codegg
# driver invocation documented in its script/receipt README
# targeted regression tests from any corrective plans
scripts/verify.sh quick
```

Do not run `scripts/verify.sh full` per the work order. Do not claim commands not actually run.

## 12. Documentation updates

- Provenance receipts/README under `/Users/davidbowman/projects/screenshots/workorder2/`.
- Update work order document status if appended.
- Any product docs corrected by findings.

## 13. Acceptance criteria

- Live OpenScale connection and `deepseek/deepseek-v4.1-flash` max-reasoning selection work and
  display truthfully.
- Live subagents conduct real tasks and orchestrators can supervise them; no default wall-clock or
  execution-budget stop prevents completion.
- The exact agentfindings prompt completes and yields `agentfindings.md`; issues found are fixed
  and rerun up to 5 times until no apparent issues or the iteration limit is reached and reported.
- Mid-turn /approval change is observed effective during a live turn.

## 14. Stop conditions

- If OpenScale is unreachable/key rejected or returns repeated provider errors unrelated to code,
  record external failure and stop that iteration rather than switching model/provider.
- If a live run reveals a required architectural change outside this roadmap's ownership, stop and
  report rather than expanding scope silently.
- Never commit or print the OpenScale key; if it would leak, stop and sanitize.

## 15. Closure evidence required

Exact prompt text, run manifests/receipts with timings/model/reasoning/mode, agentfindings.md copies
per iteration, corrective plan links and commits, screenshots/tui-test receipts for UI checks,
key-leak audit output, final outcome (no apparent issues or 5 iterations).

## 16. Handoff notes

Long runs may take over an hour; use bounded polling without busy loops. Never use/snoop the owner
daemon, owner config, or `~/.config/eggpass`. Use absolute candidate paths; default shell cwd is
another worktree. Prefer env interpolation for the OpenScale key; never commit or echo it.
