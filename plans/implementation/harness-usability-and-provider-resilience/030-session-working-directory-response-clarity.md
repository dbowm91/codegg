# Harness Usability and Provider Resilience Milestone 030 — Session working directory response clarity

Status: closed

Closure record: `plans/closure/harness-usability-and-provider-resilience/030-status.md`
Repository baseline: `fb9b29a60`
Source roadmap: `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`
Long-term requirements: `plans/000-long-term-specification.md#26-reliability-and-recovery`
Applicable ADRs: `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`, `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`
Original plan: `plans/implementation/harness-usability-and-provider-resilience/009-live-acceptance-and-agentfindings.md`
Primary class: capability

## 1. Objective

Make a successful `session_working_directory` set explicitly say that it applies to later turns and does not retarget tools already captured in the current turn.

## 2. Why this corrective is ready

WP C iteration 4 set the session working directory and then saw same-turn `read` and `bash` still use the workspace root; the tool returned only relative/absolute/revision.

## 3. Current implementation evidence

- `src/tool/session_working_directory.rs` returns `{relative_path, absolute_path, revision}` and its description already says changes apply to later turns.
- Tools capture their workspace directory at registry/turn construction, so the stored value is applied on the next turn.

## 4. Invariants that must not regress

- Existing containment, revision compare-and-set and reset behavior.
- Same-turn tool execution continues to use its captured directory.

## 5. Scope

In: the structured output fields and description wording.
Out: re-resolving file/bash tools mid-turn from the persisted directory.

## 6. Required production changes

- Add `"applies_to": "later_turns"` and a short `"note"` to the success JSON; make the description state the same-turn limitation directly.

## 7. Ordered work packages

1. Extend the response and description.
2. Update/add focused output test.

## 8. Failure, cancellation, restart, contention semantics

Unchanged.

## 9. Compatibility and migration

Additive output fields.

## 10. Required tests

`session_working_directory` unit test asserting the new fields.

## 11. Required verification commands

```bash
cargo test -p codegg --lib tool::session_working_directory
```

## 12. Documentation updates

`architecture/tool.md` dated verification entry.

## 13. Acceptance criteria

The set response carries `applies_to: "later_turns"` and the note explains the next-turn effect.

## 14. Stop conditions

Report if tests require applying the directory mid-turn.

## 15. Closure evidence required

Focused test and iteration-5 receipt.

## 16. Handoff notes

Do not claim same-turn effect in the note.
