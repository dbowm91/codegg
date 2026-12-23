# Harness Usability and Provider Resilience Milestone 024 — Closure Status

Status: closed 2026-12-17

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/024-python-script-submission-identity-and-session-scratch.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Applicable ADRs: `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`, `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`. Repository baseline reviewed: `fb9b29a60`. Implementation commit: `2641db10c` (M024–M032). Live acceptance: WP C iteration 5 receipt `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-5/` at clean `2641db10c`; iteration 5 ended on a terminal provider `stream_interrupted` error after 260 ledger rows and wrote no `agentfindings.md`, so focused tests and observed run artifacts are the evidence source.

## 1. Executive finding

Milestone 024 is closed. `PythonScriptTool` now receives the session id and invocation key, `build_python_request` carries the session id, `python_submission_key` derives a bounded per-invocation key from source hash, mode, cwd, intent and the invocation nonce, and `JobPayload::Python` stores that `submission_key` so `payload_matches_submission_key` reconciles it exactly while retaining the legacy `python:{source_hash}` fallback for older rows. The iteration-4 P0 finding (identical code with different intent colliding or replaying, and the scratch-directory mismatch) is corrected. Focused `python_script` tests passed (222). The iteration-5 log contains no `submission key was reused` error.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Distinct invocations get distinct keys | `python_submission_key` hashes mode/cwd/intent/nonce; unit tests cover distinct, stable, intent-sensitive and fresh-without-key cases | pass | Focused tests |
| Same invocation retry reuses one key | Key is derived from `ctx.invocation_key`; stable across transport retry | pass | Unit test |
| Key stays within 256 bytes | Key shape `python:{source_hash}:{32hex}`; length-bound test | pass | Unit test |
| Session scratch parity | `build_python_request` receives `ctx.session_id`/`self.session_id`; registry wires `options.session_id` | pass | Unit test; iteration 5 did not exercise the scratch path directly |
| No repeat in live iteration 5 | No `submission key was reused` line in iteration-5 `daemon-log.txt` | pass | Observed log absence |

## 3. Production implementation evidence

- `crates/codegg-core/src/jobs/mod.rs::JobPayload::Python` gained optional `submission_key` (serde default/skip).
- `src/python_script/tool.rs::python_submission_key` derives the bounded key; `execute`/`execute_structured`/`execute_via_scheduler` thread the invocation key and session id.
- `src/tool/mod.rs` wires `options.session_id` into the Python tool.
- `src/scheduler/submission.rs::payload_matches_submission_key` matches stored key exactly with legacy fallback.
- `src/tool/bash/process.rs` passes the matching invocation key into scheduled Python dispatch.
- Payload literals updated in `src/scheduler/submission.rs`, `src/work_plan_eggplan.rs` and `tests/tool_programs/python_scheduler_execution.inc`; `tests/common/session_replay.rs` and `tests/session_replay/fixture_format.inc` gained the unit-variant `StreamActivity` pattern.

## 4. Verification executed

```bash
cargo test -p codegg --lib python_script   # 222 passed
cargo check -p codegg --tests               # passed
scripts/verify.sh quick                     # passed
```

Iteration-5 verdict: submitted `2026-12-17T19:28:36Z`, terminal `2026-12-17T21:56:40Z`, wall 8,884,155 ms, 260 ledger rows at `deepseek/deepseek-v4.1-flash|max`, `agentfindings_present=false`, `admission_status=failed`, `LEAK_FILES=none`. Iteration-4 report confirmed the pre-fix collision and scratch mismatch.

## 5. Invariant review

- Analyze/transform/verify mode gates, static risk analysis and writer-fence authority are unchanged.
- Same-invocation retry keeps one submission key; distinct invocations never share one.
- No second scheduler and no schema migration; legacy rows still reconcile through the fallback.

## 6. Failure and recovery review

A missing scheduler remains `ToolError::Disabled`; a missing invocation context gets a fresh UUID nonce so later calls are not poisoned by an earlier failure; restart reconciliation matches the stored key exactly and falls back to the legacy hash only for old rows.

## 7. Migration and compatibility review

Additive optional field on `JobPayload::Python` with serde default and skip; no storage schema change. Existing rows without the field match through `python:{source_hash}`.

## 8. Security review

Keys are hashes of source/mode/cwd/intent/nonce and stay under 256 bytes; no source text is added to the job identity beyond the existing hash. Iteration-5 key-leak audit is `LEAK_FILES=none`.

## 9. Documentation and operations

- `architecture/tool.md` and `architecture/jobs.md` carry dated 2026-12-17 verification notes naming `python_submission_key`, `JobPayload::Python` and `payload_matches_submission_key`. The tool description states the session-scratch parity.

## 10. Unresolved findings

| Finding | Severity | Disposition |
|---|---|---|
| Iteration-5 run ended on a terminal provider `stream_interrupted` error after three pre-output retries and wrote no report | high | Recorded in `009-status.md` §10; five-iteration cap reached |
| Cross-milestone deferred iteration-4 P2/P3 findings | low–medium | Listed in `009-status.md` §10 |

## 11. Roadmap disposition

Milestone 024 is closed and the roadmap row is marked closed. Plan 009 closes with a documented 5-iteration stop in `plans/closure/harness-usability-and-provider-resilience/009-status.md`; deferred iteration-4 P2/P3 items are listed there in §10.

## 12. Registry updates

- `plans/registry.md`: milestone row 024 marked closed with this closure record; subsystem row and changelog updated 2026-12-17.
- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md`: row 024 marked closed and a dated verification entry appended.

## Source verification

Verified 2026-12-17 against `2641db10c` (implementation and focused tests) and the WP C iteration-5/iteration-4 receipts under `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/`.
