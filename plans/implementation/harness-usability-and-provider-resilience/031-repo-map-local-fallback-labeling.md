# Harness Usability and Provider Resilience Milestone 031 — repo_map local fallback labeling

Status: closed

Closure record: `plans/closure/harness-usability-and-provider-resilience/031-status.md`
Repository baseline: `fb9b29a60`
Source roadmap: `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`
Long-term requirements: `plans/000-long-term-specification.md#26-reliability-and-recovery`
Applicable ADRs: `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`, `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`
Original plan: `plans/implementation/harness-usability-and-provider-resilience/009-live-acceptance-and-agentfindings.md`
Primary class: capability

## 1. Objective

Label the `repo_map` local tree as a fallback after the remote lookup failed, in both the human-facing first line and the structured value.

## 2. Why this corrective is ready

WP C iteration 4 got a local tree for a nonexistent repository without the human-facing output saying the remote lookup failed or that it was a local fallback (the structured path already had internal fallback provenance).

## 3. Current implementation evidence

- `src/tool/repo_map.rs::local_tree_fallback` builds `[local_tree root=... entries=... truncated=... include_ignored=... filtered_by=...]`.
- `local_fallback_hint` exists but is added only on the hinted path; `is_no_native_tree` detects the trigger.

## 4. Invariants that must not regress

- The fallback stays bounded, containment-checked, symlink-skipping and internal-filter respecting.
- `include_ignored:true` still widens only its documented filters.

## 5. Scope

In: the fallback header and structured fields/provenance.
Out: remote backend behavior, aborting a nonexistent repo instead of falling back.

## 6. Required production changes

- Prefix the local tree header with `[repo_map fallback] remote lookup failed (no_native_tree); local tree follows` or extend `[local_tree ... fallback=local remote_status=no_native_tree]`.
- Add `fallback: "local"`, `remote_status: "no_native_tree"` to the structured value and keep local provenance.

## 7. Ordered work packages

1. Update the header/structured value.
2. Update and add tests for the fallback label and the hinted no-root path.

## 8. Failure, cancellation, restart, contention semantics

Unchanged.

## 9. Compatibility and migration

Structured additive fields; output gains a prefix line.

## 10. Required tests

`src/tool/repo_map.rs` focused tests.

## 11. Required verification commands

```bash
cargo test -p codegg --lib tool::repo_map
```

## 12. Documentation updates

`architecture/tool.md` dated note; tool description notes the fallback label.

## 13. Acceptance criteria

A `no_native_tree` result with a bound root starts with the fallback line and reports `fallback: "local"` in its value; the no-root hint still says no local root is bound.

## 14. Stop conditions

Report if the framing helper truncates the new prefix or tests assert the exact old header.

## 15. Closure evidence required

Focused tests and the clean iteration-5 receipt.

## 16. Handoff notes

Update tests that match the exact `[local_tree` prefix.
