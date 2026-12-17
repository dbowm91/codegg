# Harness Usability and Provider Resilience Milestone 029 — Plan-mode git_query and shell honesty

Status: closed

Closure record: `plans/closure/harness-usability-and-provider-resilience/029-status.md`
Repository baseline: `fb9b29a60`
Source roadmap: `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`
Long-term requirements: `plans/000-long-term-specification.md#26-reliability-and-recovery`
Applicable ADRs: `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`, `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`
Original plan: `plans/implementation/harness-usability-and-provider-resilience/009-live-acceptance-and-agentfindings.md`
Primary class: capability

## 1. Objective

Allow read-only `git_query` in plan mode, describe the shell truthfully as POSIX `sh`, stop outside-workspace warnings on interpreter paths and quoted literal words, and label truncated timeout output.

## 2. Why this corrective is ready

WP C iteration 4 recorded `plan mode blocks 'git_query'` while its tool metadata is ReadOnly; `bash` claiming bash while running `/bin/sh` in POSIX mode; path-guard warnings for `/bin/sh`/`/bin/bash` and quoted echo words; and timeout output that does not say which stream was truncated.

## 3. Current implementation evidence

- `src/tool/disclosure.rs::PLAN_ALLOWED` lists `bash` etc. but not `git_query`.
- `src/tool/bash.rs` description and interpreter selection; `src/tool/bash/policy.rs::outside_workspace_warning` scans argv tokens only.
- `src/tool/bash/process.rs::partial_timeout_report` formats stdout/stderr sections without machine-readable truncation flags.

## 4. Invariants that must not regress

- Plan mode still blocks mutating tools; `git_query` remains ReadOnly.
- The path warning stays advisory and never denies; the sandbox remains the enforcer.
- Timeout termination and bounded output stay unchanged.

## 5. Scope

In: plan allowlist, shell description, warning precision, timeout report labels.
Out: changing the shell interpreter, changing sandbox policy, adding new git operations.

## 6. Required production changes

- `src/tool/disclosure.rs`: add `"git_query"` to `PLAN_ALLOWED`.
- `src/tool/bash.rs`: description states POSIX `sh` semantics; keep command behavior.
- `src/tool/bash/policy.rs`: skip known interpreter paths and skip quoted literal argv words (e.g. `echo '…'`) in the advisory scan.
- `src/tool/bash/process.rs`: add `timed_out: true`, `stdout_truncated`, `stderr_truncated` lines to `partial_timeout_report`.

## 7. Ordered work packages

1. Add `git_query` and a plan-allow test.
2. Correct the shell description and warning scan with tests for interpreter paths and quoted echo text.
3. Add timeout markers and update timeout tests.

## 8. Failure, cancellation, restart, contention semantics

Unchanged; timeout still terminates the child and returns the bounded partial report.

## 9. Compatibility and migration

Additive report lines; no schema change.

## 10. Required tests

`tool::disclosure`, `tool::bash::policy`, `tool::bash::process` focused tests.

## 11. Required verification commands

```bash
cargo test -p codegg --lib tool::disclosure
cargo test -p codegg --lib tool::bash::policy
cargo test -p codegg --lib tool::bash::process
```

## 12. Documentation updates

`architecture/tool.md` and `docs/tools.md` dated verification notes.

## 13. Acceptance criteria

`git_query(status)` passes plan-mode gating; a `bash` description says POSIX `sh`; warnings skip `/bin/sh` and quoted echo text; timeout output contains the new labels.

## 14. Stop conditions

Report if any `git_query` sub-operation performs a mutation or if plan gating uses a narrower allowlist test that rejects the addition.

## 15. Closure evidence required

Focused tests and the clean iteration-5 receipt.

## 16. Handoff notes

Keep the warning heuristic conservative: warn on real unquoted absolute paths, never refuse.
