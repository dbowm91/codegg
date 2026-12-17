# Harness Usability and Provider Resilience Milestone 018 — Agent tool usability fixes from agentfindings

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

Primary class: polish

## 1. Objective

Remove the agent-facing usability defects that `agentfindings.md` iteration 1 reported and that do
not change authority or contracts: noisy grep scanning, ambiguous apply_patch wording, verbose task
and tool_search output, and missing remediation hints.

## 2. Why this corrective is ready

Iteration 1's `agentfindings.md` lists concrete tool defects: `grep` with
`include_ignored:true` scanned `.codegg/context_artifacts` and binary `.git/index`; `apply_patch`
schema wording suggested no line numbers; `tool_search` returned ~30 KB plus a ~15 KB page;
`task` spawn output included internal compatibility/scheduler ids; `present` refusal lacked a hint
to include only files touched this turn; `todowrite` ids appeared regenerated.

## 3. Current implementation evidence

- `src/tool/grep.rs` walk includes hidden and ignored files and does not filter `.codegg`,
  `.git`, or binary contents.
- `src/tool/apply_patch.rs` description says "bare @@ hunks" beside the line-numbered form.
- `src/tool/tool_search.rs` listing includes full descriptions.
- `src/tool/present.rs` refusal emits `not_written_this_turn` without a remediation hint.
- `src/tool/todo.rs::parse_item` already preserves a supplied `id`; the churn needs a regression
  test confirming the state keeps it across replace/read.
- `src/tool/task.rs` spawn response includes `Compatibility task` and `Scheduler job`.

## 4. Invariants that must not regress

- `grep` still searches ignored files on request (except `.git` internals and binary files), still
  bounds pages, and still validates paths.
- Tool schemas and authority categories are unchanged except documentation wording.
- `present` still refuses files not written this turn.
- `task` still exposes the task id a caller needs to wait/get; only internal ids are hidden.

## 5. Scope

In scope: grep excludes `.codegg`/`.git` internals and binary files; apply_patch wording;
tool_search concise listing with one-line descriptions by default; task spawn output concise;
present hint; todowrite id-stability test.

Explicitly out of scope: websearch provider warning formatting, new tools, and any authority change.

## 6. Required production changes

- `src/tool/grep.rs`: skip `.git` and `.codegg` path components in the walk and skip binary
  files; update the description.
- `src/tool/apply_patch.rs`: state that update hunks require line numbers and remove "bare @@".
- `src/tool/tool_search.rs`: cap listing descriptions to a one-line summary.
- `src/tool/task.rs`: concise spawn output (task/run/status) with internal ids omitted.
- `src/tool/present.rs`: add "include only files written or modified this turn" to the refusal.
- `src/tool/todo.rs`: regression test for id preservation; fix only if the test fails.

## 7. Ordered work packages

### Work package A — grep and apply_patch
### Work package B — tool_search, task output, present hint, todowrite test

Acceptance evidence: focused tests in each touched module and `scripts/verify.sh quick`.

## 8. Failure, cancellation, restart, and contention semantics

Unchanged; all changes are output shaping and optional filters.

## 9. Compatibility and migration

No schema or wire change. grep's default still searches ignored files only when requested.

## 10. Required tests

- `src/tool/grep.rs`: `grep_skips_codegg_and_git_binary_hits`.
- `src/tool/task.rs`: `spawn_output_is_concise`.
- `src/tool/present.rs`: refusal hint asserted.
- `src/tool/todo.rs`: `replace_preserves_supplied_todo_ids`.
- `src/tool/tool_search.rs`: listing description is bounded.

## 11. Required verification commands

```bash
cargo test -p codegg --lib -- grep
cargo test -p codegg --lib -- tool_search
cargo test -p codegg --lib -- present
cargo test -p codegg --lib -- todo
scripts/verify.sh quick
```

## 12. Documentation updates

Tool descriptions are the user-facing contract; update them in place.

## 13. Acceptance criteria

Agentfindings' tool complaints are addressed; focused tests and quick guards pass.

## 14. Stop conditions

Stop and report if a concise task output breaks an existing consumer test.

## 15. Closure evidence required

Focused tests pass; iteration 2 agentfindings does not repeat these findings.
