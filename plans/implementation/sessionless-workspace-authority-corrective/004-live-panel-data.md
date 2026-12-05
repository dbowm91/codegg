# Sessionless Workspace Authority Milestone C004 — Live panel data

Status: implemented — closed; closure record `plans/closure/sessionless-workspace-authority-corrective/004-status.md`.

Repository baseline: `1c40b84cb` (branch `feat-auto-20261128-eff72923`).

Source roadmap:

- `plans/subsystems/sessionless-workspace-authority-corrective-addendum.md#7-milestones` (C004)

Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`

Applicable ADRs:

- ADR-0080 — the binding this milestone reads.

Primary class: capability

## 1. Objective

The file tree follows what the agent is doing without a keypress, and the readouts that can move do move — or the documentation says truthfully that they are turn-completion data.

## 2. Why this milestone is plannable now

Its interface dependency is C001; the event path and the rebuild entry point were read at `1c40b84cb`. One product decision (D3, the diff stat) remains open and is a stop condition, not a blocker for the rest.

## 3. Current implementation evidence

- `crates/codegg-tui/src/runtime/app_events.rs` handles `AppEvent::FileChanged` by updating the changed-file row's diff state only; the arm does not touch the tree.
- `crates/codegg-tui/src/file_diff.rs`'s module comment states the design: on `FileChanged` the event loop performs only cheap state work.
- `crates/codegg-tui/src/commands/file_tree.rs::rebuild(app)` is the daemon-backed listing path, with tests for a missing command channel and a remote-only root.
- `crates/codegg-tui/src/app/state/file_tree.rs::rebuild_rows_if_stale` is the state-side staleness path.
- The token and context readouts' update cadence was not established in the planning pass; the addendum requires determining whether they are turn-completion data by design.
- D3 — where a `+N/-M` belongs — is unanswered; the addendum records a discrepancy between two evidence passes about whether the sidebar already renders one.

## 4. Invariants that must not regress

- `FileChanged` stays cheap on the event loop; a rebuild is scheduled, not performed inline.
- A rebuild is bounded and cancellable; an in-flight rebuild for a stale root is discarded.
- A readout never implies a live counter when it is turn-completion data.
- No guard weakened, no test `#[ignore]`d, no `#[allow]`/`#[expect]` added.

## 5. Scope

### In scope

- Wiring `AppEvent::FileChanged` to a debounced tree rebuild.
- Establishing and documenting the token/context readout cadence.
- The D3 question's answer, if the owner answers it.

### Explicitly out of scope

- A filesystem watcher for out-of-band changes.
- The review dialog's diff rendering.
- The scheduler, the run store and the writer fence.
- The tree's layout and filtering.

## 6. Required production changes

### Frontend or operator surface

- A `FileChanged` event schedules a rebuild of the tree for the session's root, coalesced so a burst produces one rebuild.
- A rebuild that targets a root the panel no longer shows is discarded.
- The token/context readouts either update on the cadence the docs claim, or the docs are corrected.

### Documentation and static guards

- `architecture/tui.md` records the coalescing and the readout cadence.
- `docs/tui.md` tells a user when the tree refreshes.

## 7. Ordered work packages

### Work package A — Measure and read

Intent: know the rate and the path.

Required changes: none. Measure how many `FileChanged` events a representative turn produces; read `rebuild`, `rebuild_rows_if_stale` and the event arm; determine the readouts' update sites.

Acceptance evidence: the event count and the readout finding in the closure record.

### Work package B — Wire the rebuild

Intent: the tree follows the agent.

Required changes: coalesce `FileChanged` into one scheduled rebuild; discard a stale target.

Acceptance evidence: a test that one event causes a rebuild; a test that a burst causes one; a live receipt of a tool-written file appearing without a keypress.

### Work package C — Readouts

Intent: the docs and the behaviour agree.

Required changes: either move the readouts on the established cadence or state that they are turn-completion data.

Acceptance evidence: the statement in the docs and, if changed, a test.

### Work package D — The diff stat (D3)

Intent: do not guess a product decision.

Required changes: if the owner wants `+N/-M` on the session's changed-file rows, plumb the counts; if the review dialog is the right home, record that and change nothing. Resolve the discrepancy first.

Acceptance evidence: the decision and the resulting change, or the recorded "no change".

### Work package E — Tests and receipt

Intent: prove it.

Required changes: §10's tests and §15's receipt.

Acceptance evidence: both stored.

## 8. Failure, cancellation, restart, and contention semantics

- A rebuild that fails shows the reason; it does not leave a stale tree presented as current.
- A rebuild cancelled by a root change does not write into the new root's tree.
- A workspace switch discards the pending rebuild.
- A rebuild during a filter keeps the filter.

## 9. Compatibility and migration

No protocol or storage change. The event shape is unchanged.

## 10. Required tests

### Focused unit tests

- Coalescing: N events, one rebuild.
- A stale target is discarded.
- The tree keeps its filter across a rebuild.

### Integration tests

- A tool-written file appears after the event.

### Negative tests

- A failed rebuild shows the reason, not an empty tree.

## 11. Required verification commands

```bash
cargo test -p codegg-tui --lib --locked
cargo test -p codegg-tui --test tui_render --locked
rustfmt --edition 2021 --check <each changed file>
```

The implementer does not run `scripts/verify.sh`; the orchestrator runs `scripts/verify.sh quick` before the milestone is reported complete.

## 12. Documentation updates

- `architecture/tui.md` — coalescing and readout cadence.
- `docs/tui.md` — when the tree refreshes.

## 13. Acceptance criteria

1. A `FileChanged` event refreshes the tree without a keypress.
2. A burst coalesces to one rebuild.
3. A stale rebuild is discarded.
4. The readout cadence is documented and true.
5. D3 is answered or explicitly deferred with the discrepancy recorded.
6. `quick` passes.

## 14. Stop conditions

Stop and report rather than improvise when:

- the rebuild requires a core client the panel does not hold;
- the event rate makes a rebuild per event unsafe and no coalescing point exists;
- the diff counts do not exist at the row's source (then D3 is a product answer, not an engineering one);
- a readout cannot be moved without a new projection field.

## 15. Closure evidence required

- The event count.
- A live receipt at 150x45 and 240x45 of a tree updated by a tool call.
- The D3 answer.
- `quick` result, labelled as run or not run.

## 16. Handoff notes

- The event loop's cheap-state rule is deliberate; do not rebuild inline.
- The diff-stat discrepancy is two evidence passes disagreeing. Reproduce before deciding.
- A filesystem watcher is out of scope; only agent-caused changes are covered.
