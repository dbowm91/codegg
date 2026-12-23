# TUI Absence and Box Behaviour Milestone B004 — One toast per event

Status: implemented — closed; closure record `plans/closure/tui-absence-and-box-behaviour-corrective/004-status.md`.

Repository baseline: `1c40b84cb` (branch `feat-auto-20261128-eff72923`).

Source roadmap:

- `plans/subsystems/tui-absence-and-box-behaviour-corrective-addendum.md#7-milestones` (B004)

Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/001-terminology-and-domain-model.md`

Applicable ADRs:

- None. The toast surface's constructor and disposition rules are owned by the closed `tui-notification-surface` line and its guard; this milestone changes when one event announces itself, not which constructor a site may use.

Primary class: polish

## 1. Objective

One event produces one toast, and the toast layer is painted inside its own region so it cannot extend the composer's band. The owner's frame shows two identical warnings for one launch override.

## 2. Why this milestone is plannable now

The producer is one function and the hypothesis about why it repeats is specific and cheap to test. The milestone does not assume the hypothesis: work package A either confirms it or replaces it before any code changes.

## 3. Current implementation evidence

- `crates/codegg-tui/src/commands/manifest_restore.rs::record_launch_override` formats one sentence, records a restore diagnostic through `ui_state.diagnostics.record_restore_diagnostic`, and raises `messages_state.toasts.warning` with the same sentence. It is called from `apply_plan` when `preserve_launch_binding` reports an outcome other than `Unchanged`.
- `crates/codegg-tui/src/components/toast.rs` holds `toasts: VecDeque<Toast>` and a separate `history: VecDeque<ToastRecord>`. `Toast` has level constructors (`info`, `success`, `warning`, `error`) and the container has `add` at line 164. There is no identity or dedup key: two identical messages are two entries.
- `duration_for` gives warning a five-second base plus a per-wrapped-line allowance, clamped to `[MIN_TOAST_DURATION, MAX_TOAST_DURATION]`. A duplicate therefore occupies the surface for at least five seconds.
- The addendum's hypothesis: the restore is re-driven on catalog and project-detail arrival, and the flag that suppresses replay is set only when at least one restored entry opens a tab. A second pass with the flag unset would explain both the duplicate and the startup timing. **Unverified.**
- The closed `tui-notification-surface` line already delivered one-interaction-one-sentence collapse (M004) and a disposition guard over every toast call. This milestone adds replay identity and frame geometry; it does not reopen those decisions.

## 4. Invariants that must not regress

- The diagnostics surface keeps every restore diagnostic. The toast is deduplicated; the diagnostic is a different recorder and is not.
- `docs/toast-disposition.toml` may only shrink. A call removed by this milestone removes its entry in the same change.
- No toast is removed when it is the only completion signal for an asynchronous request (the notification line's rule).
- No guard weakened, no test `#[ignore]`d, no `#[allow]`/`#[expect]` added.

## 5. Scope

### In scope

- The replay that produces the duplicate, if work package A confirms it.
- A toast identity and a replace-within-window rule.
- The toast layer's composition relative to the composer.
- The tests that pin the duplicated frame.

### Explicitly out of scope

- The constructor set and the disposition manifest's classification (closed line).
- Toast history and dismissal persistence.
- A general notification centre.
- The restore's actual binding behaviour, which is correct.

## 6. Required production changes

### Frontend or operator surface

- The launch-override announcement becomes idempotent per launch binding: a re-driven `apply_plan` with the same binding does not announce again.
- The toast container gains an identity (message plus origin event) and replaces an identical live toast rather than appending a second.
- The toast layer is composed after the composer and painted inside its own region; it cannot extend the composer's band.

### Documentation and static guards

- `docs/toast-disposition.toml` shrinks if a call is removed.
- `architecture/tui.md` records the layer order if the toast region is architectural.
- `scripts/check_toast_disposition.py` must pass after the shrink.

## 7. Ordered work packages

### Work package A — Reproduce, then explain

Intent: the hypothesis is tested, not assumed.

Required changes: none. On an isolated lane, launch in a directory whose restored tabs disagree, and count: how many times `apply_plan` runs, how many times `record_launch_override` is called, and how many toasts and diagnostics result. Read the suppression flag's set condition.

Acceptance evidence: the counts and the named condition in the closure record. If the duplicate has a different cause, that cause replaces the hypothesis and this plan's package B is rewritten before code.

### Work package B — Make the announcement idempotent

Intent: one binding, one announcement.

Required changes: key the announcement on the launch binding (or the restore plan identity), not on the number of `apply_plan` passes; set the suppression flag whenever the plan has been applied, not only when an entry opens a tab.

Acceptance evidence: a test that two `apply_plan` passes over one plan produce one toast and one diagnostic; a live receipt of the owner's frame showing one warning.

### Work package C — Toast identity and replacement

Intent: identical messages do not stack.

Required changes: give `Toast` an identity (message plus origin event) and make the container replace a live toast with the same identity instead of appending. The history may record both if the replacement is observable; decide and state which.

Acceptance evidence: a unit test that an identical message inside the window replaces rather than appends; a test that a different origin does not replace.

### Work package D — The frame

Intent: the toast cannot widen the composer.

Required changes: compose the toast layer after the composer and paint it in its own region. If the current frame is already correct at both widths, record that finding and change nothing rather than inventing a defect.

Acceptance evidence: a render test at 150x45 and 240x45 with a toast and a dark composer band.

### Work package E — Tests and receipt

Intent: prove it.

Required changes: §10's tests and §15's receipt.

Acceptance evidence: both stored.

## 8. Failure, cancellation, restart, and contention semantics

- A toast raised while the restore is re-driven must replace, not append.
- A toast's expiry does not remove its history record.
- Two different events with identical text are two toasts (identity is message plus origin).
- A replacement resets the display duration to the new toast's computed duration.

## 9. Compatibility and migration

No protocol, storage or configuration change. The container's shape changes inside the TUI crate only.

## 10. Required tests

### Focused unit tests

- Identical message and origin replaces.
- Identical message, different origin appends.
- The announcement is idempotent across two `apply_plan` passes.
- The diagnostic count is two while the toast count is one, when the replay is genuine.

### Render tests

- The toast frame at 150x45 and 240x45.

### Negative tests

- A removed toast call has no stale manifest entry.

## 11. Required verification commands

```bash
cargo test -q -p codegg-tui --lib --locked
cargo test -p codegg-tui --test tui_render --locked
python3 scripts/check_toast_disposition.py
rustfmt --edition 2021 --check <each changed file>
```

The implementer does not run `scripts/verify.sh`; the orchestrator runs `scripts/verify.sh quick` before the milestone is reported complete.

## 12. Documentation updates

- `architecture/tui.md` — the layer order, if architectural.
- `docs/toast-disposition.toml` — shrink only.

## 13. Acceptance criteria

1. The owner's launch-override frame produces one warning.
2. An identical live toast is replaced, not stacked.
3. The diagnostics surface still records the diagnostic.
4. The manifest is smaller by exactly the removed call, or unchanged if none was removed.
5. `quick` passes.

## 14. Stop conditions

Stop and report rather than improvise when:

- work package A cannot reproduce the duplicate (then the plan is rebased on the real cause before code);
- deduplication would hide a genuine second event (identity must include the origin);
- the frame change needs a layout authority the TUI does not own;
- a removed toast is the only completion signal for an async request.

## 15. Closure evidence required

- The reproduction counts and the named condition.
- A live receipt at 150x45 and 240x45 of the owner's frame after the fix.
- The rewritten tests with old and new quoted.
- The manifest's before and after counts.
- `quick` result, labelled as run or not run.

## 16. Handoff notes

- Do not start from the dedup. Start from the replay: if the same event is emitted twice, a dedup hides a producer defect.
- The diagnostic is not noise; keep both records visible and dedup only the toast.
- The closed notification line's M004 is the precedent for one-interaction-one-sentence. Cite it in the closure record so the next corrective does not re-open it.
