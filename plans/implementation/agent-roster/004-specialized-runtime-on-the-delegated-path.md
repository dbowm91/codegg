# Agent Roster Milestone 004 — Specialized Runtime on the Delegated Path

Status: ready for handoff — M001 closed 2026-11-28
Repository baseline: `77f32ebed`

Source roadmap: `plans/subsystems/agent-roster-roadmap.md` §7 (M004)
Long-term requirements:
- `plans/000-long-term-specification.md` §4.2 (Explicit ownership)
- `plans/001-terminology-and-domain-model.md` §7 (Agent terms)

Applicable ADRs:
- `plans/adrs/ADR-0059-research-runtime-ownership.md` (accepted; consumed)
- `plans/adrs/ADR-0068-agent-roster-axes-are-declared-and-enforced.md` (proposed)
- `plans/adrs/ADR-0002-agent-run-worktree-isolation-and-control.md` (boundary preserved)

Primary class: **capability**

## 1. Objective

Make a spawned `research` or `security-review` run the same host-owned
preparation and finalization it gets when selected as the session agent — or, if
that cannot be made to work on the delegated path, make it explicit that it does
not and remove the agents from the spawnable set.

## 2. Why this milestone is ready

The pieces exist and are already parameterised for exactly this:

- `PreparedSpecializedRuntime` has `Security { bundle }` and
  `Research { plan, ledger }` variants
  (`src/agent/specialized_runtime.rs`).
- `coordinate_research` already takes a `&SubAgentPool`, a session id, a
  workspace root and a model — the same inputs the worker holds.
- `research::runtime::build_plan` takes a question and a scope.
- `finalize` takes the prepared runtime and an `AgentLoopTerminalOutput`.
- The worker already resolves the profile, the provider and the model before the
  loop starts, and already holds `subagent_pool`.

## 3. Current implementation evidence

- `src/agent/turn_runtime.rs` is the only constructor of
  `PreparedSpecializedRuntime`: it builds the plan or the bundle, coordinates
  the evidence children, and calls `finalize` at terminal.
- `src/agent/worker.rs` mentions `runtime_kind` once, in a tracing call. It
  never dispatches on it, so a spawned `research` child is an ordinary loop with
  research's tools and prompt and no host-validated ledger; a spawned
  `security-review` child gets no `prepare_security_review` bundle, so no
  host-computed changed-file set and no `security_review_mode` LSP context.
- ADR-0059 owns what the research coordinator does. This milestone changes only
  **where** it runs.

## 4. Invariants that must not regress

- The coordinator is host-owned. A child must not be able to fabricate the ledger
  or skip finalization by declining to call it.
- `finalize` remains the only path that publishes a specialized terminal result.
- The delegated run's worktree and writer-fence semantics (ADR-0002) are unchanged:
  a read-only research child still inherits the parent workspace, and a mutating
  run still gets a managed checkout.
- Nesting bounds (`max_depth`) still apply to the coordinator's evidence
  children.

## 5. Scope

**In:** `runtime_kind` dispatch at the delegated boundary; reusing build/coordinate/
finalize; mapping the finalized result into the child's report shape; tests; the
fallback decision if it cannot be done.

**Out:** changing the coordinator's internals; a second research pipeline; making
`summary`, `title` or `compaction` spawnable; the primary path (it already
works).

## 6. Required production changes

**Delegated dispatch (`src/agent/worker.rs`).** After the profile is resolved and
before the loop runs, dispatch on `profile.runtime_kind`: build the plan or
bundle, coordinate the evidence children through the pool the worker already
holds, and hold the prepared value for the terminal step.

**Finalization.** At terminal, call `finalize(prepared, &terminal)` and map its
output into the worker's return shape (the child's report string, the optional
`SubAgentReport`, the validation evidence, and the artifacts). The mapping is the
substance of this milestone; do not discard validation evidence because the
existing return type is narrower.

**Security path.** Pass the `prepare_security_review` bundle into the same LSP
context seam `turn_runtime.rs` uses, so the child's `security_review_mode` and
changed-file set match the primary path.

**Prompt.** The child's prompt must state that the host supplies the ledger, so a
model does not re-derive it. Whatever M001 lands as the roster block must not
advertise a coordinator the child does not get.

**Failure shape.** If preparation fails, the child must fail with a specific error
naming the stage, not run unprepared. A silent downgrade to "ordinary loop" is
the defect this milestone exists to remove.

## 7. Ordered work packages

**W1 — read before build.** Establish whether `coordinate_research` can run
inside the worker without deadlocking on the pool the worker itself is executing
in (the pool is shared; the coordinator submits children through it). Record the
answer. This is the milestone's central feasibility question.

**W2 — research dispatch.** Build, coordinate, hold, finalize, map.

**W3 — security dispatch.** Bundle, LSP context, finalize, map.

**W4 — result mapping and evidence retention.** Ensure the validation evidence
reaches the parent's recorded result rather than being flattened to prose.

**W5 — prompt truthfulness and tests.**

**W6 — fallback, if W1 says no.** Record the decision, amend ADR-0068's target
table (research and security-review become `subagent = false`), and update the
prompt so neither is advertised as spawnable. Do **not** ship a spawnable agent
with a coordinator that silently does not run.

## 8. Failure, cancellation, restart, contention semantics

- Preparation failure fails the child before the model is called; no half-prepared
  run.
- Cancellation during coordination cancels the evidence children; the prepared
  ledger is dropped, not finalized.
- Restart: a durable child that restarts re-runs preparation, because the ledger is
  in-memory. State whether that is acceptable for the cost measured from
  `research_subagent_contract`'s own 11–19 s figure.
- Contention: evidence children are submitted through the same pool and are
  subject to the same depth and width bounds.

## 9. Compatibility and migration

No document, storage or protocol change. A behaviour change: a spawned
`research` run becomes slower and more expensive, and its result becomes
host-validated. That cost must be stated in the milestone's evidence, not
discovered by a user.

## 10. Required tests

- A spawned `research` run's recorded transcript contains the host-validated
  evidence ledger block.
- A spawned `security-review` run's LSP context carries
  `security_review_mode = true` and the bundle's changed files.
- A preparation failure fails the child before a model call.
- Cancellation mid-coordination leaves no finalized result.
- A read-only child still inherits the parent workspace (ADR-0002 unchanged).
- If W6 is taken: `research` and `security-review` are refused by the spawn
  path and absent from the disclosed set.

## 11. Required verification commands

```bash
cargo test -p codegg --lib agent::worker
cargo test -p codegg --lib agent::specialized_runtime
cargo test -p codegg --lib research::
cargo test -p codegg --lib security::
python3 scripts/check_agent_roster_consistency.py
CARGO_BUILD_JOBS=2 scripts/verify.sh scoped
CARGO_BUILD_JOBS=2 scripts/verify.sh quick
```

## 12. Documentation updates

- `architecture/agent.md` — the delegated path's specialized runtimes.
- `architecture/core.md` if the scheduler's role in evidence children changes.
- The ADR-0068 target table, only if W6 is taken (an amendment, not an edit to an
  accepted decision).

## 13. Acceptance criteria

1. A spawned `research` child's result is host-validated, not model-asserted.
2. A spawned `security-review` child sees the same changed-file set as the
   primary path.
3. No spawn silently downgrades to an unprepared loop.
4. Either outcome of W1 is recorded with evidence, including the fallback.

## 14. Stop conditions

- W1 says coordination cannot run inside the worker without deadlock, and fixing
  that requires changing pool ownership: stop and report. Pool ownership is not
  this milestone's to change.
- `finalize`'s output cannot be mapped into the child's report without discarding
  validation evidence and narrowing the parent's record: stop rather than drop
  evidence.
- The cost of preparation makes a spawned research run exceed the delegated run's
  wall-clock budget: report the measurement; do not raise the budget silently.
- Any pressure to make the coordinator optional per invocation: stop. That is an
  authority decision, not a performance knob.

## 15. Closure evidence required

- The W1 feasibility answer with evidence.
- Test transcripts per §10, including the failure and cancellation cases.
- A measured cost comparison (primary path versus delegated path) for research.
- `verify.sh quick` output, labelled local.

## 16. Handoff notes

- M001 must be closed: this milestone presupposes the agents are spawnable.
- The worker holds `subagent_pool` already; the coordinator takes it by
  reference. Check reentrancy before assuming it composes.
- Do not change what the coordinator does. If the ledger's content is wrong, that
  is ADR-0059's subsystem, not this one.
- The fallback in W6 is a legitimate outcome. A recorded "these agents are not
  spawnable" is better than a spawnable agent whose coordinator never runs.
