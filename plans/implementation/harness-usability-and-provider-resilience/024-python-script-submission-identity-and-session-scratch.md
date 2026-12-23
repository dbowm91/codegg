# Harness Usability and Provider Resilience Milestone 024 — Python script submission identity and session scratch

Status: closed

Closure record: `plans/closure/harness-usability-and-provider-resilience/024-status.md`
Repository baseline: `fb9b29a60`
Source roadmap: `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`
Long-term requirements: `plans/000-long-term-specification.md#26-reliability-and-recovery`
Applicable ADRs: `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`, `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`
Original plan: `plans/implementation/harness-usability-and-provider-resilience/009-live-acceptance-and-agentfindings.md`
Primary class: capability

## 1. Objective

Give each `python_script` invocation a submission identity that distinguishes distinct model tool calls (same source, different `intent`), and make `python_script` use the session scratch directory for `CODEGG_SCRATCH_DIR` like `bash`.

## 2. Why this corrective is ready

WP C iteration 4 at clean `0d0034891` showed two calls with identical `code` but different `intent` either failing with `submission key was reused for a different job request` or replaying the first run's output (`run_id 1199f67d-...` twice). The finding also recorded `CODEGG_SCRATCH_DIR` differing between `bash` (session scratch) and `python_script` (fresh `/private/tmp/codegg-run-*`).

## 3. Current implementation evidence

- `src/python_script/tool.rs::execute_via_scheduler` derives `SubmissionKey::new(format!("python:{source_hash}"))`; `PythonScriptTool::execute_structured` receives `ctx.invocation_key` and `ctx.session_id` but does not pass them; `build_python_request` sets `session_id: None`.
- `src/python_script/executor.rs::session_scratch_for_request` uses `request.session_id`, so the missing session falls back to the per-run temp dir.
- `src/tool/mod.rs` constructs `PythonScriptTool::with_scheduler` without the registry session id.

## 4. Invariants that must not regress

- Same-invocation transport retries keep one submission key and replay one job; distinct invocations never share a key.
- Keys stay within `MAX_SUBMISSION_KEY_BYTES = 256`.
- Python analyze/transform/verify mode gates, static risk analysis and writer-fence authority are unchanged.

## 5. Scope

In: `PythonScriptTool` session id and invocation identity; submission key derivation; request `session_id`; registry wiring; executor session scratch use.
Out: changing scheduler idempotency semantics, adding a second scheduler, workspace runtime storage.

## 6. Required production changes

- `src/python_script/tool.rs`: add `session_id: Option<String>` and `with_session_id`; pass `ctx.invocation_key` as the nonce for the key; set `request.session_id`; hash source+mode+cwd+intent+nonce into a bounded key.
- `src/tool/mod.rs`: call `with_session_id` from `options.session_id`.
- `src/python_script/executor.rs`: no signature change; the request session now selects the session scratch dir.

## 7. Ordered work packages

1. Thread session id and invocation key through `execute` and `execute_structured`; derive keys with a per-invocation nonce (fresh UUID when no context).
2. Wire `options.session_id` into the registry's Python tool.
3. Add focused tests for distinct keys on distinct invocations, stable key on same invocation, key length bound, and session scratch request propagation.

## 8. Failure, cancellation, restart, contention semantics

A missing scheduler remains `ToolError::Disabled`; a missing invocation context gets a fresh key; failed jobs do not poison later calls because later calls carry a new key.

## 9. Compatibility and migration

No storage schema change; existing submissions without a session id continue to use the per-run temp dir.

## 10. Required tests

Focused `cargo test -p codegg --lib python_script`, `scheduler::submission`, and `tool::broker` tests.

## 11. Required verification commands

```bash
cargo test -p codegg --lib python_script
cargo test -p codegg --lib scheduler
cargo fmt --all --check
```

## 12. Documentation updates

`architecture/tool.md` and `architecture/tool_programs.md` dated verification note; tool description notes the session scratch parity.

## 13. Acceptance criteria

Identical `code` with different `intent` executes twice (distinct `run_id`); same invocation retry reuses one key; `python_script` sees the same `CODEGG_SCRATCH_DIR` as `bash` for the same session.

## 14. Stop conditions

Report if the scheduler rejects per-invocation keys or if the session scratch dir is unavailable for a bound session.

## 15. Closure evidence required

Focused tests, guards, clean WP C iteration 5 receipt and no repeat of the finding.

## 16. Handoff notes

Keep the key derivation helper pure and unit-testable; do not store keys in process-global state.
