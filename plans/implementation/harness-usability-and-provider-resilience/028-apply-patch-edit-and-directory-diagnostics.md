# Harness Usability and Provider Resilience Milestone 028 — apply_patch, edit and directory diagnostics

Status: closed

Closure record: `plans/closure/harness-usability-and-provider-resilience/028-status.md`
Repository baseline: `fb9b29a60`
Source roadmap: `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`
Long-term requirements: `plans/000-long-term-specification.md#26-reliability-and-recovery`
Applicable ADRs: `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`, `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`
Original plan: `plans/implementation/harness-usability-and-provider-resilience/009-live-acceptance-and-agentfindings.md`
Primary class: capability

## 1. Objective

Give clear edit diagnostics: accurate `apply_patch mode=create` wording, rejection of an empty `edit old_string`, and actionable directory-target errors for `write` and `apply_patch`.

## 2. Why this corrective is ready

WP C iteration 4 recorded `mode=create` rejecting a unified diff with inverted wording and then accepting raw contents; `edit` with `old_string: ""` prepending at line 1 with a confusing diff; and raw OS errors when `write`/`apply_patch` target a directory.

## 3. Current implementation evidence

- `src/tool/apply_patch.rs::apply_create` rejects `is_unified_diff_shape(content)` with `mode=create takes file contents, not a diff; use mode=update with @@ hunks`.
- `src/tool/edit.rs::execute_inner` accepts an empty `old_string` and `try_edit` inserts at position 0.
- `src/tool/write.rs` and `apply_patch.rs` map `std::fs` failures with the raw OS message.

## 4. Invariants that must not regress

- `mode=create` still never writes diff shapes before validation; path containment and writer-fence outcomes stay unchanged.
- `edit` still requires exactly one match or `replace_all`; directory targets never get written.

## 5. Scope

In: diagnostic wording and empty-`old_string` validation in the three file tools.
Out: auto-routing a diff to create, adding a unified-diff create mode, changing writer fencing.

## 6. Required production changes

- `apply_patch.rs`: message `mode=create expects raw file contents; you supplied a unified diff (found `@@`). Pass raw contents, or use mode=update with @@ hunks for an existing file.`
- `edit.rs`: reject empty `old_string` with an actionable message naming `write`/`apply_patch`.
- `write.rs` and `apply_patch.rs`: detect a directory target (`metadata().is_dir()` or `ErrorKind::IsADirectory`) and say so.

## 7. Ordered work packages

1. Update `apply_patch` create wording and its test.
2. Add empty-`old_string` rejection and test; keep legacy tests aligned.
3. Add directory target diagnostics and tests.

## 8. Failure, cancellation, restart, contention semantics

No effect semantics changed; refusals occur before any write and keep their writer-fence outcome.

## 9. Compatibility and migration

Empty-`old_string` prepend behavior is removed intentionally; no schema or wire change.

## 10. Required tests

`src/tool/apply_patch.rs`, `src/tool/edit.rs` and `src/tool/write.rs` focused tests.

## 11. Required verification commands

```bash
cargo test -p codegg --lib tool::apply_patch
cargo test -p codegg --lib tool::edit
cargo test -p codegg --lib tool::write
```

## 12. Documentation updates

`architecture/tool.md` dated verification entry; tool descriptions unchanged.

## 13. Acceptance criteria

The three calls return the new actionable messages and make no filesystem change.

## 14. Stop conditions

Report if an existing legitimate flow uses an empty `old_string` prefix insertion.

## 15. Closure evidence required

Focused tests and the clean iteration-5 receipt.

## 16. Handoff notes

Keep the empty-string guard before path resolution so no request is read for a refused call.
