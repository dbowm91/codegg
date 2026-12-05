# TUI Absence and Box Behaviour Milestone B003 — A box can become a panel

Status: implemented — closed; closure record `plans/closure/tui-absence-and-box-behaviour-corrective/003-status.md`.

Repository baseline: `1c40b84cb` (branch `feat-auto-20261128-eff72923`).

Source roadmap:

- `plans/subsystems/tui-absence-and-box-behaviour-corrective-addendum.md#7-milestones` (B003)

Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/001-terminology-and-domain-model.md`

Applicable ADRs:

- ADR-0042 — the four-chord model. The placement keys are the existing `Shift+H/J/K/L`, not a new chord.

Primary class: capability

## 1. Objective

A command opens its picker as a box, and `Shift+H/J/K/L` places that box into a panel, moving the same instance and preserving its filter and selection. `/toast` is the named case that cannot be placed today.

## 2. Why this milestone is plannable now

The placement primitives already exist and are read in §3. What is missing is the handoff: a box that can be adopted, and a command that opens a box rather than binding a panel. The dependency on B002 is real but narrow — B003 uses whatever dispatch B002 establishes, and does not change a close or filter key.

## 3. Current implementation evidence

- `crates/codegg-tui/src/panels/mod.rs::SidePanelHost::with_placement` constructs a host at a placement and there are tests that a placement restores without disturbing a loaded panel.
- `crates/codegg-tui/src/commands/panels.rs::select_panel` calls `materialize_hosted_panel`, which adopts a hosted box into the column. The module's own comments record a past recursion when a materialized panel was re-adopted, so the adoption path is load-bearing and must be read before it is widened.
- `/toast` is registered at `crates/codegg-tui/src/command.rs` as `BuiltinSlashAction::Toast`. Its dispatch sets `pending_logs_view = Some(LogsView::Notifications)` (`app/mod.rs`), and `App::open_logs_window` (`app/modal.rs`) opens an `InfoDialog` of `InfoType::Logs`, taking the pending view as a one-shot.
- Whether `/toast` today binds a panel immediately or opens a box that a panel later adopts is **not verified**. The addendum says it binds a panel; the dispatch read in this pass sets a pending view and opens an info dialog. Work package A resolves the discrepancy before any change.

## 4. Invariants that must not regress

- A placement moves the same instance. The filter, the selection and the scroll survive.
- The four-chord model is unchanged: `Shift+H/J/K/L` is the placement gesture and no new chord is added.
- Adoption does not recurse: a materialized panel is not re-materialized (`materialize_hosted_panel`'s comment records the stack death).
- No guard weakened, no test `#[ignore]`d, no `#[allow]`/`#[expect]` added.

## 5. Scope

### In scope

- The destination inventory for every command that opens a surface.
- Opening `/toast` as a placeable box.
- The placement dispatch from a box and the state-preserving move.
- One additional command migrated from immediate-bind to box-then-place.

### Explicitly out of scope

- Persisting a placement across restart (the sibling line's per-session state).
- Panel geometry and the panel manager's layout.
- The close and filter keys (B002).
- A new command or a catalog change.

## 6. Required production changes

### Frontend or operator surface

- A box opened by a command is a hosted box the panel host can adopt, not a panel bound at open time.
- `Shift+H/J/K/L` on a focused box places it; the placement uses `SidePanelHost::with_placement` or the existing placement field rather than constructing a second instance.
- `/toast` opens the notifications view as a box that can be placed, and the view survives the move.

### Documentation and static guards

- `architecture/tui.md` records the box-to-panel handoff.
- `docs/tui.md` tells a user how to move a box into a panel.
- If `check_frontend_action_set.py` or `check_command_catalog_ownership.py` reads the affected surface, the change is declared there, not worked around.

## 7. Ordered work packages

### Work package A — The destination inventory

Intent: know where every opening command lands today.

Required changes: none. For each command that opens a surface, record: command, open path, whether it opens a box or binds a panel, and whether the surface can be placed. Resolve the `/toast` discrepancy in §3 by reading `app/mod.rs`'s Toast dispatch and `open_logs_window` end to end.

Acceptance evidence: the table in the closure record; the `/toast` question answered with the read, not the addendum's claim.

### Work package B — `/toast` opens a placeable box

Intent: the named case works.

Required changes: the notifications view opens as a box; the pending-view one-shot is consumed once and is not lost when the box moves.

Acceptance evidence: a live receipt showing the box, the placement, and the filter or scroll preserved.

### Work package C — The placement dispatch

Intent: the gesture moves the instance.

Required changes: route `Shift+H/J/K/L` from a focused box to the placement path; do not clone the box's state into a new one.

Acceptance evidence: a unit test that placement preserves filter and selection; a test that a second placement moves rather than duplicates.

### Work package D — Migrate a second command

Intent: the pattern is not a one-off.

Required changes: at least one existing immediate-bind command opens a box instead; the inventory's next candidate is chosen by user value, not by ease.

Acceptance evidence: the command's box can be placed and closed; its old immediate-bind path is removed.

### Work package E — Tests and receipt

Intent: prove it.

Required changes: the tests in §10 and the live receipt in §15.

Acceptance evidence: both stored.

## 8. Failure, cancellation, restart, and contention semantics

- A box whose data load is in flight can be placed; the load's completion applies to the placed instance.
- Closing a placed panel does not close the box's command; reopening re-enters loading rather than showing stale data.
- Two placements cannot own one instance; a second placement moves it.
- A command that binds a panel and then fails must not leave an empty panel with no way back.

## 9. Compatibility and migration

No protocol or storage change. Placement is frontend state and is not persisted by this milestone.

## 10. Required tests

### Focused unit tests

- Placement preserves filter and selection.
- A second placement moves rather than duplicates.
- The pending view is consumed exactly once.

### Render tests

- The box before and after placement, at one width.

### Integration tests

- `/toast` opens, places and closes.

### Negative tests

- Materializing a placed panel does not re-materialize it.

## 11. Required verification commands

```bash
cargo test -q -p codegg-tui --lib --locked
cargo test -p codegg-tui --test tui_render --locked
python3 scripts/check_command_catalog_ownership.py
python3 scripts/check_frontend_action_set.py
rustfmt --edition 2021 --check <each changed file>
```

The implementer does not run `scripts/verify.sh`; the orchestrator runs `scripts/verify.sh quick` before the milestone is reported complete.

## 12. Documentation updates

- `architecture/tui.md` — the box-to-panel handoff.
- `docs/tui.md` — how to move a box into a panel.

## 13. Acceptance criteria

1. `/toast` opens a box that can be placed.
2. A placement preserves filter and selection, proven by a receipt.
3. At least one other command is migrated off immediate binding.
4. Materialization cannot recurse.
5. `quick` passes.

## 14. Stop conditions

Stop and report rather than improvise when:

- the box cannot be adopted without changing a public type outside the TUI crate;
- placement requires persisting state (that is the sibling line);
- the `/toast` destination cannot be a box without changing the Logs panel's contract;
- the adoption path's anti-recursion invariant cannot be preserved.

## 15. Closure evidence required

- The destination inventory.
- A live receipt at 150x45 and 240x45 showing `/toast` placed with its filter preserved.
- The migrated command named.
- `quick` result, labelled as run or not run.

## 16. Handoff notes

- Read `materialize_hosted_panel`'s comments before touching adoption; the recursion was real.
- The placement gesture belongs to the existing chord model. If it appears to need a new key, the design is wrong.
- Do not persist placement here. That is the sibling line's per-session state and adding it now would put storage in a presentation milestone.
