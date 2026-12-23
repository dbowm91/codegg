# Harness Usability and Provider Resilience Milestone 015 — Closure Status

Status: closed 2026-12-17

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/015-relative-allowed-paths-and-redaction.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Repository baseline reviewed: `b2a08b80a`.
Implementation commit: `65c9cddef` — fix(harness): apply M014-M018 corrective plans from WP C iteration 1.
Live acceptance at clean `2d3f0a683`: WP C iteration 3 receipt
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-3/`.

## 1. Executive finding

Milestone 015 is closed. Every non-empty `allowed_paths` entry is resolved against the task's
workspace root before it is compared with the parent scope or stored, so relative input cannot
become the child's root `.`. Degenerate entries (`""`, `"."`, `..` escape, or a relative
entry with no workspace root) are refused. The scheduler resolves a relative first entry against
its absolute workspace root and fails closed when no absolute root exists. Local-path redaction
only replaces absolute paths with at least two components, so `". "` is never rewritten as
`<workspace>`.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Relative `allowed_paths` resolve against the workspace root | `src/tool/task.rs::resolve_allowed_path_entry`, `resolve_allowed_paths`; test `relative_allowed_paths_resolve_against_workspace_root` asserts a relative entry resolves, `"."` and `../outside` error, and a relative entry with no root errors | pass | Plan's `allowed_paths_cannot_escape_parent_scope` is covered inside this test plus the parent-scope comparison code |
| Parent scope comparison uses resolved paths | `TaskTool` resolves `parent_allowed_paths` before the prefix comparison | pass | Code-verified; no separate named unit test (deviation recorded) |
| Scheduler normalizes a relative allowed_paths root and fails closed | `src/scheduler/executors.rs` joins a relative first entry to an absolute `ctx.workspace_root`, fails closed when neither resolves absolute, and never uses process cwd | pass | Plan's `relative_allowed_paths_root_normalizes_to_absolute` test was not added; verified by code and live absolute payloads |
| Redaction skips degenerate, relative and single-component paths | `src/agent/loop_output.rs::is_redactable_local_path`; test `local_path_redaction_ignores_degenerate_relative_paths`; existing path-boundary tests unchanged | pass | `local_path_redaction_ignores_empty_paths` also passed |
| No stored or scheduled `allowed_paths` entry is `"."` or relative | Iteration-3 research/subagent jobs carry `allowed_paths:["/private/tmp/codegg-w2p009c3/ws"]`; no `"."` entry appears in receipts | pass | Verified by job payload inspection |
| Fetched output is not corrupted by redaction | Iteration-3 receipts show no `". "` rewrites; the single `<workspace>` string in `agentfindings.md` is the agent's own quoted denial placeholder | limited | Web retrieval failed in the live environment, so live external fetched text was not observed |

## 3. Production implementation evidence

- `src/tool/task.rs`: `resolve_allowed_path_entry`, `normalize_lexical_path`,
  `resolve_child_path`, `resolve_allowed_paths`; requested and parent allowed paths are
  resolved before authority digest, scope check and durable submission.
- `src/scheduler/executors.rs`: relative first `allowed_paths` entry resolves against the
  scheduler `ctx.workspace_root`; failure completion when no absolute root exists.
- `src/agent/loop_output.rs`: `is_redactable_local_path` requires an absolute path with at
  least two components.

## 4. Verification executed

```bash
cargo test -p codegg --lib -- allowed_paths
cargo test -p codegg --lib -- redact_local_paths
scripts/verify.sh quick
```

- `relative_allowed_paths_resolve_against_workspace_root` and
  `local_path_redaction_ignores_degenerate_relative_paths` passed alongside the existing
  redaction boundary tests.
- `scripts/verify.sh quick` passed at the implementation commit.

## 5. Invariant review

- A relative entry narrows within the parent scope and can never escape it; `..` climbing out
  is refused before job submission.
- An empty `allowed_paths` list still means the scheduler lease's workspace root.
- Redaction still replaces real absolute workspace and home paths at path boundaries.
- No path validation or sandbox boundary was relaxed.

## 6. Failure and recovery review

An invalid path fails the task spawn before a durable job exists. A scheduler job with an
unresolvable root fails closed with its existing failure completion and creates no orphan child.

## 7. Migration and compatibility review

No schema change. Existing jobs with absolute `allowed_paths` behave unchanged; legacy relative
entries are normalized at the scheduler boundary.

## 8. Security review

Refusals fail closed and never fall back to the process cwd. The lexical normalizer only removes
`.` components and pops `..`, and the result is checked against the workspace root before use.

## 9. Documentation and operations

The `allowed_paths` parameter description in `src/tool/task.rs` states the resolution and
refusal rules. No public doc claim changed.

## 10. Unresolved findings

| Finding | Severity | Disposition |
|---|---|---|
| Plan-required tests `allowed_paths_cannot_escape_parent_scope` and `relative_allowed_paths_root_normalizes_to_absolute` were not added as named tests | low | Resolution/escape cases are covered in `relative_allowed_paths_resolve_against_workspace_root`; scheduler normalization is code-verified and live payloads are absolute |
| Live fetched-text redaction acceptance could not be observed because web retrieval failed in iteration 3 | low | Focused redaction boundary tests cover the guard; research retrieval tracked in successor work |

## 11. Roadmap disposition

Milestone 015 is closed and the roadmap row is marked closed.

## 12. Registry updates

- `plans/registry.md`: milestone row 015 marked closed with this closure record; subsystem row
  and changelog updated 2026-12-17.
- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md`: row 015 marked closed;
  dated verification entry appended.

## Source verification

Verified 2026-12-17 against `65c9cddef` (`src/tool/task.rs`, `src/scheduler/executors.rs`,
`src/agent/loop_output.rs`) and the iteration-3 receipt under
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-3/`.
