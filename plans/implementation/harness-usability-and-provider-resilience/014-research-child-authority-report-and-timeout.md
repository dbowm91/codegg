# Harness Usability and Provider Resilience Milestone 014 — Research child authority, report contract, and timeout

Status: implemented
Repository baseline: `b2a08b80a`

Source roadmap: `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md#26-reliability-and-recovery`

Applicable ADRs:

- `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`
- `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`
- `plans/adrs/ADR-0097-sandbox-scoped-approval-policy-and-live-mode-changes.md`
- `plans/adrs/ADR-0098-unbounded-execution-budgets-with-opt-in-caps.md`

Original plans and closures:

- `plans/implementation/harness-usability-and-provider-resilience/009-live-acceptance-and-agentfindings.md`
- `plans/closure/harness-usability-and-provider-resilience/013-status.md`

Primary class: invariant

## 1. Objective

Make host-coordinated research evidence children carry the parent's delegated authority so their
tools are authorized, remove the blanket 120-second child timeout, and make the research final
answer survive a provider that ignores `response_format`: prompt for the exact JSON report and
extract it leniently before falling back to a host-recorded coverage gap.

## 2. Why this corrective is ready

Plan 009 WP C iteration 1 ran at clean `b2a08b80a` and produced `agentfindings.md` and
`live-observations.txt`. The three research evidence children (task ids 1-3, session ids
`ab899b8a-...-sub-1/2/3`) were denied every tool with `verified tool authority is missing
workspace identity` and cancelled by the scheduler at the 120-second `MAX_CHILD_TIMEOUT`. The
research child `c707e25d-2b31-4985-b814-2b19b594e88f` then failed after ~31 minutes with
`research report validation failed: malformed JSON: expected value at line 1 column 1` because
OpenScale's generic compatible wire omits `response_format` and the research prompt never asked for
JSON.

## 3. Current implementation evidence

- `src/agent/specialized_runtime.rs::prepare_delegated` takes only plan, session, workspace and
  model; `run_research_child` sets `workspace_id: None`, `parent_approval_mode: None`,
  `parent_sandbox_profile: None`, `process_admission: None`, `writer_fence: None`,
  `execution_audit: None` and wraps the child in `tokio::time::timeout(MAX_CHILD_TIMEOUT, ..)`.
- `src/agent/worker.rs::execute_agent_task` calls `prepare_delegated` with no request authority.
- `src/job_dispatcher.rs::SubAgentJobDispatcher` also emits `workspace_id: None`.
- `src/agent/specialized_runtime.rs::finalize` parses `terminal.public_text` with strict
  `serde_json::from_str` and fails the whole run; `src/research/runtime.rs::report_schema`
  leaves item arrays untyped.
- `crates/codegg-providers/src/openai_compatible.rs::try_build_body` omits
  `response_format`, and `crates/codegg-providers/src/wire.rs` asserts that omission.
- `assets/prompts/agents/research.md` has no JSON output contract.

## 4. Invariants that must not regress

- A delegated child can never exceed the parent's approval mode, sandbox ceiling, process admission,
  writer fence, or execution audit; read-only evidence children narrow further.
- Research children keep the read-only tool surface (no `apply_patch`, `write_file`, `edit`,
  `task`) and their `max_tool_calls` bound.
- A research report citing an unknown source id or exceeding bounds still fails the turn when a
  structured report was returned.
- No provider wire contract changes: OpenScale generic compatible still omits unsupported fields.

## 5. Scope

### In scope

- Thread an explicit `SpecializedChildAuthority` (parent workspace id, workspace locks, approval
  mode, sandbox profile, process admission, writer fence, execution audit) from
  `SubAgentRequest` through `prepare_delegated` and `coordinate_research` into each
  `SubAgentRequest`; set `workspace_id` in the durable job dispatcher from the job payload.
- Remove the hard 120-second child timeout; rely on the parent cancellation token and the child's
  `max_tool_calls`. Retire `MAX_CHILD_TIMEOUT` and its comments.
- Add the JSON report contract to `assets/prompts/agents/research.md` and regenerate builtin
  assets.
- Extract JSON from fenced or embedded text; on total parse failure preserve the answer as a
  host-built report with ledger sources/evidence and an explicit limitation.
- Focused tests for authority propagation, timeout removal, extraction, and fallback.

### Explicitly out of scope

- Sending `response_format` to providers that omit it.
- Changing the research report schema fields or persistence schema.
- Running live WP C here.

## 6. Required production changes

- `src/agent/specialized_runtime.rs`: add `SpecializedChildAuthority` (Default), pass it through
  `prepare_delegated`/`coordinate_research`/`run_research_child`, drop
  `MAX_CHILD_TIMEOUT`, extract JSON, and build a fallback report.
- `src/agent/worker.rs`: construct the authority from the incoming `SubAgentRequest`.
- `src/job_dispatcher.rs`: carry the job's workspace identity into the child request.
- `src/research/runtime.rs`: type the `report_schema` item arrays.
- `assets/prompts/agents/research.md`: require one JSON object with the exact field names and
  ledger ids; regenerate via `scripts/generate_builtin_agents.py`.

## 7. Ordered work packages

### Work package A — Authority and timeout

Intent: research children authorize their tools against the parent's workspace identity and are not
killed at 120 seconds.

Required changes: authority struct, worker/job-dispatcher wiring, timeout removal.

Acceptance evidence: tests assert `workspace_id` and approval/sandbox/audit fields reach the child
request and that no hard child timeout wraps the wait.

### Work package B — Report contract and tolerant finalization

Intent: the research model is asked for JSON and a Markdown/fenced answer is still salvaged.

Required changes: prompt contract, schema typing, lenient extraction and fallback.

Acceptance evidence: tests parse direct JSON, fenced JSON, and Markdown fallback; unknown citations
still fail.

## 8. Failure, cancellation, restart, and contention semantics

A cancelled parent cancels its evidence children through the existing child cancellation token. A child
that runs long is bounded by `max_tool_calls` and its own provider retry bounds, not a wall clock. A
child provider failure becomes a failed evidence report; it never stalls siblings.

## 9. Compatibility and migration

No database, wire or configuration schema change. `MAX_CHILD_TIMEOUT` remains a removed public
constant; no external consumer is registered in the workspace.

## 10. Required tests

- `src/agent/specialized_runtime.rs`: `research_child_request_inherits_parent_authority`,
  `research_finalize_extracts_fenced_json`, `research_finalize_preserves_markdown_answer`.
- `src/job_dispatcher.rs`: workspace identity carried when the durable job has one.

## 11. Required verification commands

```bash
cargo test -p codegg --lib -- research
python3 scripts/generate_builtin_agents.py --check
scripts/verify.sh quick
```

## 12. Documentation updates

Update `architecture/agent.md` research coordination and `.opencode/skills/agent/SKILL.md` only if
the documented contract changes materially; otherwise record the source verification in this plan.

## 13. Acceptance criteria

Evidence children reach the provider with an explicit workspace identity; no blanket child timeout
exists; a Markdown research answer produces a recorded report instead of a failed run; structured
reports still validate strictly.

## 14. Stop conditions

Stop and report if threading authority requires changing the child approval-mode contract or if
removing the timeout would leave no cancellation path for a stuck child.

## 15. Closure evidence required

Focused tests pass, `scripts/verify.sh quick` passes, and the WP C iteration 2 receipt shows the
research child and its evidence children authorized and completing.
