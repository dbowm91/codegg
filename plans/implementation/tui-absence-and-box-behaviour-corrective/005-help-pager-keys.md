# TUI Absence and Box Behaviour Milestone B005 — Help pager keys

Status: implemented — closed; closure record `plans/closure/tui-absence-and-box-behaviour-corrective/005-status.md`.

Repository baseline: `1c40b84cb` (branch `feat-auto-20261128-eff72923`).

Source roadmap:

- `plans/subsystems/tui-absence-and-box-behaviour-corrective-addendum.md#7-milestones` (B005)

Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/001-terminology-and-domain-model.md`

Applicable ADRs:

- None. This adds two control keys inside one box and no chord.

Primary class: polish

## 1. Objective

`Ctrl+U` and `Ctrl+D` page the help box by the same step as `PageUp`/`PageDown`, clamping at both ends, and neither key is ever typed into the filter.

## 2. Why this milestone is plannable now

The box already pages with two keys through one helper. The change is two match arms against the same arithmetic, plus the test that currently asserts only that `Ctrl+D` does not pollute the query.

## 3. Current implementation evidence

- `crates/codegg-tui/src/components/dialogs/help.rs` defines `PAGE_STEP` ("Rows moved by PageUp/PageDown") and `scroll_by`.
- Its key match handles `PageUp` and `PageDown` with `scroll_by(-PAGE_STEP)`/`scroll_by(PAGE_STEP)`, and `Home`/`End` directly. A comment states paging is live in both modes because arrows and page keys are not text.
- `Ctrl+U` has no arm. `Ctrl+D` has no arm either; the existing test `control_modified_keys_do_not_pollute_the_query` sends `Ctrl+D` and asserts the query stays empty, so the key is currently inert rather than paging.
- No shared pager was found in the dialog; `scroll_by` is the local mechanism. The addendum's instruction was to reuse one if it exists, so the plan records that it does not.

## 4. Invariants that must not regress

- `Ctrl+D` remains unable to type into the query; the existing test is extended, never deleted.
- `PageUp`/`PageDown` keep their step and their both-modes behaviour.
- The scroll clamps at 0 and at the last row; no arithmetic may underflow.
- No new chord and no change to `scripts/check_tui_composer_key_authority.py` (this is not the composer).

## 5. Scope

### In scope

- The two control-key arms in `HelpDialog::handle_key`.
- The clamp tests and the extended control-key test.
- The live receipt.

### Explicitly out of scope

- Search inside help.
- A shared pager abstraction extracted from one caller.
- Mouse wheel and scrollbar behaviour.
- The help box's content or route.

## 6. Required production changes

### Frontend or operator surface

- `Ctrl+U` calls `scroll_by(-PAGE_STEP)`; `Ctrl+D` calls `scroll_by(PAGE_STEP)`, in the same arm group as the page keys and under the same both-modes rule.
- The keys are matched by code plus `KeyModifiers::CONTROL`, so a plain `u` or `d` in a filter stays text.

### Documentation and static guards

- `docs/tui.md` lists the help paging keys beside `PageUp`/`PageDown`.

## 7. Ordered work packages

### Work package A — Read the pager

Intent: confirm there is one mechanism, not two.

Required changes: none. Read `HelpDialog::handle_key`, `scroll_by` and `PAGE_STEP`; confirm no shared pager is reachable.

Acceptance evidence: the finding recorded in the closure record (reuse or local).

### Work package B — The two arms

Intent: the keys page.

Required changes: add `Ctrl+U` and `Ctrl+D` to the paging arm group.

Acceptance evidence: a test per key that one press moves by `PAGE_STEP`.

### Work package C — Clamp

Intent: the ends are safe.

Required changes: a test that repeated `Ctrl+U` stops at 0 and repeated `Ctrl+D` stops at the last row, with no panic.

Acceptance evidence: the tests in §10.

### Work package D — Extend the control-key test

Intent: the key does not become text.

Required changes: extend `control_modified_keys_do_not_pollute_the_query` to cover both keys and to assert they page; quote the old and new expectation in the commit message.

Acceptance evidence: the extended test; the commit message.

### Work package E — Receipt

Intent: prove it live.

Required changes: a `tui-test` lane at 150x45 with a help list longer than a page.

Acceptance evidence: the receipt in §15.

## 8. Failure, cancellation, restart, and contention semantics

- A page press during a filter query keeps the query and moves the selection window; it does not clear the filter.
- A resize recomputes the page step from the live height if the current step is derived from it; if `PAGE_STEP` is a constant, record that a short terminal pages by the constant rather than by a screen.

## 9. Compatibility and migration

None. Frontend-only keys.

## 10. Required tests

### Focused unit tests

- `Ctrl+U` and `Ctrl+D` move by one page.
- Repeated presses clamp at both ends.
- Both keys leave the query empty.

### Render tests

- The box at the top and the bottom of its list.

## 11. Required verification commands

```bash
cargo test -q -p codegg-tui --lib --locked
cargo test -p codegg-tui --test tui_render --locked
rustfmt --edition 2021 --check <each changed file>
```

The implementer does not run `scripts/verify.sh`; the orchestrator runs `scripts/verify.sh quick` before the milestone is reported complete.

## 12. Documentation updates

- `docs/tui.md` — the help paging keys.

## 13. Acceptance criteria

1. `Ctrl+U` and `Ctrl+D` page the help box.
2. Both clamp at the ends.
3. Neither key is typed into the filter.
4. `PageUp`/`PageDown` are unchanged.
5. `quick` passes.

## 14. Stop conditions

Stop and report rather than improvise when:

- a terminal or test harness swallows `Ctrl+U` before the box sees it;
- the page step must be derived from the rendered height and the box has no height at key time;
- an existing guard claims either key for another surface.

## 15. Closure evidence required

- The pager finding (reuse or local).
- A live receipt at 150x45.
- The extended control-key test with old and new quoted.
- `quick` result, labelled as run or not run.

## 16. Handoff notes

- `Ctrl+D` is already tested as "must not be typed". Extend that test; do not replace it with a paging-only test, or the pollution rule loses its pin.
- Do not extract a pager abstraction for two call sites. Reuse if one exists; otherwise keep `scroll_by`.
