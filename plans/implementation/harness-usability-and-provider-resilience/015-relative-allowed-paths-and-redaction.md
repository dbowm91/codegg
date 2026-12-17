# Harness Usability and Provider Resilience Milestone 015 — Relative allowed_paths resolution and redaction guard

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

Primary class: invariant

## 1. Objective

Resolve every `allowed_paths` entry against the task's workspace root before it is stored or used as a
child workspace root, and stop local-path redaction from replacing degenerate relative paths such as
`"."` inside tool output.

## 2. Why this corrective is ready

WP C iteration 1 spawned a task with `allowed_paths: ["."]`. The job stored `["."]`, the scheduler
set `workspace_root = "."`, and the loop redacted every `". "` boundary in the research child's
webfetch output as `<workspace>`, corrupting external content. The second spawn without
`allowed_paths` received the absolute root and its child read normally.

## 3. Current implementation evidence

- `src/tool/task.rs` reads `input["allowed_paths"]` verbatim and compares requested entries against
  `parent_allowed_paths` as raw strings.
- `src/scheduler/executors.rs` takes `allowed_paths.first()` as `workspace_root` without an
  absolute-path check.
- `src/agent/loop_output.rs::redact_local_paths` filters only empty paths and
  `replace_path_prefixes` matches any path at an alphanumeric boundary.

## 4. Invariants that must not regress

- A relative entry still narrows within the parent's allowed scope and can never escape it; `..`
  that climbs outside the workspace root is refused.
- An empty `allowed_paths` list still means the scheduler lease's `workspace_root`.
- Redaction still replaces real absolute workspace and home paths at path boundaries.
- No path validation or sandbox boundary is relaxed.

## 5. Scope

### In scope

- Resolve each non-empty requested path against the task's workspace root when relative; reject
  `""`, `"."`, and any resolved path outside the workspace/parent scope.
- Normalize `parent_allowed_paths` comparisons to resolved paths.
- Resolve a relative scheduler `allowed_paths` entry against `ctx.workspace_root` and fail closed if
  the result is not absolute.
- Skip degenerate/single-component/relative paths in `redact_local_paths`.
- Tests for task resolution, scheduler normalization, and redaction.

### Explicitly out of scope

- Changing allowed-path wire or job payload schema.
- Canonicalizing symlinks beyond the existing workspace boundary helpers.

## 6. Required production changes

- `src/tool/task.rs`: resolve and validate requested allowed paths before authority digest and job
  submission.
- `src/scheduler/executors.rs`: resolve a relative first entry against `ctx.workspace_root`; fail
  closed if the resulting root is not absolute.
- `src/agent/loop_output.rs`: only redact absolute paths with at least two components.

## 7. Ordered work packages

### Work package A — Resolution and redaction guard

Intent: relative input narrows to an absolute workspace path and never corrupts output.

Required changes and tests in the three files above.

Acceptance evidence: tests for `allowed_paths: ["."]` resolving to the workspace root, parent-scope
escape refusal, scheduler relative normalization, and `". "`-free redaction.

## 8. Failure, cancellation, restart, and contention semantics

Unchanged: an invalid path fails the task spawn before a durable job exists; a scheduler job with an
unresolvable root fails closed with its existing failure completion.

## 9. Compatibility and migration

No schema change. Existing jobs with absolute `allowed_paths` behave unchanged.

## 10. Required tests

- `src/tool/task.rs`: `relative_allowed_paths_resolve_against_workspace_root`,
  `allowed_paths_cannot_escape_parent_scope`.
- `src/scheduler/executors.rs`: `relative_allowed_paths_root_normalizes_to_absolute`.
- `src/agent/loop_output.rs`: `redaction_ignores_degenerate_relative_paths`.

## 11. Required verification commands

```bash
cargo test -p codegg --lib -- allowed_paths
cargo test -p codegg --lib -- redact_local_paths
scripts/verify.sh quick
```

## 12. Documentation updates

Describe allowed-path resolution in `src/tool/task.rs`'s parameter description; no public doc change
unless a user-facing claim changes.

## 13. Acceptance criteria

No stored or scheduled `allowed_paths` entry is `"."` or relative; output redaction never replaces
`". "`; all focused tests pass.

## 14. Stop conditions

Stop and report if the task tool has no workspace root to resolve against in a production constructor.

## 15. Closure evidence required

Focused tests and `scripts/verify.sh quick` pass; WP C iteration 2's research child output contains
uncorrupted fetched text.
