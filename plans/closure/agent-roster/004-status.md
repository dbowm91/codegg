# Agent Roster M004 — Closure Status

Status: closed — specialized preparation runs on the scheduler-admitted route, and every other route refuses before provider entry

Source implementation plan: plans/implementation/agent-roster/004-specialized-runtime-on-the-delegated-path.md
Accepted decisions: plans/adrs/ADR-0059-research-runtime-ownership.md; plans/adrs/ADR-0068-agent-roster-axes-are-declared-and-enforced.md (accepted 2026-11-28)
Repository baseline / branch: 77f32ebed072dcbd58ae9981c7983eb50494a538 / feat/auto-20261126-cae46b00

## 1. Finding and scope

A spawned `research` or `security-review` child now receives the same host-owned
preparation the primary path gives it — plan or bundle, evidence coordination,
terminal finalization — and its finalized validation evidence and artifacts reach
the parent's recorded result. A child whose runtime is specialized but whose run is
not scheduler-admitted is refused with a typed error naming the runtime and stage,
before the provider is called.

## 2. The W1 answer, and the ruling that followed

**W1 answer: no, not in general.** `start_worker_loop` acquires a `SubAgentPool`
semaphore permit for unscheduled work and holds it across the whole
`run_subagent_task_with_cancel` (`src/agent/worker.rs:714-785`); the coordinator's
evidence children are queued through that same pool and awaited
(`src/agent/specialized_runtime.rs:102-119`, `:202-203`); `send_and_wait` is the
unscheduled form and `send_and_wait_scheduled` is the one that bypasses the
semaphore (`src/agent/worker.rs:1172-1185`). Under saturation, permits can all be
held by parents waiting on children that cannot start.

Both routes are reachable in production, which is why the answer is "not in
general" rather than "safe": `src/scheduler/executors.rs:2272` uses the scheduled
form when a durable run id exists and `:2275` falls back to the unscheduled form
when it does not, and `src/tool/task.rs:3589` uses `send_async` on the legacy
in-process path.

The plan's §14 stop condition was therefore correctly triggered, and the plan's W6
fallback — remove `research` and `security-review` from the spawnable set and amend
ADR-0068 — was **declined by the parent**. The fallback would remove the capability
from the route that works in order to protect a route that today does not deadlock
but silently runs an ordinary loop with no ledger, which is the exact defect this
milestone exists to remove. Amending an accepted ADR is a parent decision and was
not taken.

The ruling instead: prepare on the scheduler-admitted route; refuse everywhere
else. Refusing is the plan's own failure shape (§6 "Failure shape") and does not
make the coordinator optional per invocation (§14), because nothing is skipped —
the child fails before the model is called.

## 3. Changes, with anchors

- **Admission gate.** `prepare_delegated` returns `Ok(None)` for a non-specialized
  runtime and `Err(SpecializedRuntimeStageError)` when the runtime is specialized
  and `scheduler_admitted` is false (`src/agent/specialized_runtime.rs:126`).
  `SpecializedRuntimeStageError` renders as `specialized runtime {runtime} {stage}
  failed: {message}`.
- **Admission plumbed without a wire change.** The scheduler-owned bit travels from
  `WorkerRequest.scheduled` through `run_subagent_task_with_cancel` into
  `scheduler_admitted` (`src/agent/worker.rs:372`, `:686`, `:715`, `:780`, `:1089`,
  `:1144`, `:1457`, `:1585`, `:1675`). No serialized field was added.
- **Delegated dispatch and hold.** The specialized preparation runs after the
  profile is resolved and before the loop (`src/agent/worker.rs:1729`), racing
  child cancellation and cancelling the preparation token on that race.
- **Finalization and evidence mapping.** `finalize` runs at terminal
  (`src/agent/worker.rs:2609`), its validation evidence and artifacts are merged
  with those extracted from the loop's executed tool outcomes (`:2602-2616`), and
  they are carried on `SubAgentResult.validation` / `.artifacts` (`:1620-1621`).
  The durable subagent executor reads both (`src/scheduler/executors.rs:2314-2315`,
  recorded at `:2605-2711`).
- **Security path.** The prepared security bundle supplies the primary path's LSP
  flags and target files (`security_bundle_supplies_primary_path_lsp_flags_and_target_files`).
- **Prompt truthfulness.** The research prompt block names the host-supplied ledger
  (`ResearchEvidenceLedger::prompt_context`, `research_prompt_block_identifies_the_host_supplied_ledger`).
- **Documentation.** `architecture/agent.md` §"Delegated specialized runtimes"
  states the scheduler-admitted rule, the semaphore reason, the refusal, the
  evidence path, and the open capacity-ownership follow-up. Written by the parent
  after the worker was terminated; the worker had not reached its documentation
  step.

## 4. Tests and measured counts (parent re-run)

- `cargo test -p codegg --lib agent::` — 564 passed, 0 failed.
- `cargo test -p codegg --lib research::` — 152 passed, 0 failed.
- `cargo test -p codegg --lib security::` — 359 passed, 0 failed.
- `cargo test -p codegg --test agent_loop` — 572 passed, 0 failed, 1 ignored.
  One transient failure was observed once during a combined batch run and its name
  was lost to a truncated log; two subsequent clean runs were 572/0, and it is
  recorded here as unidentified rather than explained away.
- `cargo test -p codegg-tui` — library 3,355 passed, 0 failed, 1 ignored;
  `core_daemon` 56/0; three further targets 6, 6 and 56 passed. `tui_render` is
  1,250 passed / 8 failed, the pre-existing out-of-scope set.

New tests this milestone added: `unscheduled_specialists_are_refused_before_preparation`,
`ordinary_runtime_has_no_specialized_preparation`,
`host_prepared_research_ledger_is_recorded_in_the_child_system_transcript`,
`cancellation_before_preparation_skips_research_coordination`,
`research_prompt_block_identifies_the_host_supplied_ledger`,
`security_bundle_supplies_primary_path_lsp_flags_and_target_files`.

## 5. Guards and canonical gate (local)

- `python3 scripts/generate_builtin_agents.py --check` — all checks passed.
- `python3 scripts/check_agent_roster_consistency.py` — passed (10 builtins);
  `--self-test` passed.
- `python3 scripts/check_execution_ownership.py` — ok.
- `CARGO_BUILD_JOBS=2 scripts/verify.sh quick` — **passed** (`QUICK_EXIT=0`) on
  2026-11-28 in the parent session, with this milestone and M002 in the same tree.
  Reaching it required one repair the parent made: the injection anchor in
  `scripts/check_delegated_transcript_store.py` still matched the pre-M004 text
  (`let report = ...`); the line now reads `let mut report = ...`, and the guard's
  rule was left intact rather than relaxed.

## 6. Not done, and explicitly unverified

- **The plan's §15 cost comparison was not measured.** No primary-versus-delegated
  research wall-clock or token comparison exists, so the "fits the delegated
  wall-clock budget" question is open, not answered.
- **No end-to-end test** asserts that a finalized ledger survives into the durable
  run record; the propagation is established by reading the two call sites in §3.
- **Pool reentrancy and machine-capacity ownership remain an open decision.** The
  unscheduled route refuses specialized runs rather than coordinating on them;
  making it coordinate is a pool-ownership change that neither this milestone nor
  its parent took.
- A durable child that restarts re-runs preparation, because the ledger is
  in-memory. The plan asked for that to be stated with a cost; the cost is not
  measured.

## 7. Provenance of this record

Two worker attempts implemented this milestone and **both were terminated by an
upstream provider fault** — `BYOK provider custom_provider:openai-codex upstream
error: Codex SSE response headers timed out after 30000ms` — not by a stop
condition, not by a test failure, and not by a completed handoff. The first was
killed while investigating W1 (it left the blocked record this file replaces); the
second after implementing §3 and before writing documentation or this closure.

The parent therefore verified and completed the milestone: it re-read the admission
gate, the permit and send paths, and the evidence propagation; wrote the
`architecture/agent.md` section; ran every test, guard and gate quoted above; and
wrote this record. Nothing in §4 or §5 is quoted from a worker report — every count
was re-measured. Where the worker's claims could not be re-established (§6), they
are marked unverified rather than repeated.