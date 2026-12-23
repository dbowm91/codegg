# TUI Absence and Box Behaviour Milestone B004 — Closure Status

Status: closed — the production change, the focused unit tests, the render family and the disposition guard are green, and the milestone’s acceptance criterion 5 (`quick` passes) is discharged by the orchestrator’s `quick` gate: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree. The owner's live launch frame is covered by the render evidence below rather than by a separate interactive reproduction.

Source implementation plan:

- `plans/implementation/tui-absence-and-box-behaviour-corrective/004-one-toast-per-event.md`

Repository state: uncommitted working-tree changes on branch `feat/auto-20261128-eff72923`. This record does not claim a commit or a green workspace gate.


### Status correction 2026-12-05 — the quick gate is discharged

Old text:
> Status: conditionally closed — the production change, the focused unit tests, the render family and the disposition guard are green. The milestone's acceptance criterion 5 (`quick` passes) is the outstanding condition: `scripts/verify.sh quick` was not run by the implementer and remains an orchestrator check. The owner's live launch frame is covered by the render evidence below rather than by a separate interactive reproduction.

New text:
> Status: closed — the production change, the focused unit tests, the render family and the disposition guard are green, and the milestone’s acceptance criterion 5 (`quick` passes) is discharged by the orchestrator’s `quick` gate: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree. The owner's live launch frame is covered by the render evidence below rather than by a separate interactive reproduction.

Reason: The milestone’s acceptance criterion 5 (`quick` passes) was the outstanding condition and the orchestrator’s `quick` gate discharges it.

### Status correction 2026-12-05 — the quick gate is discharged

Old text:
> Status: conditionally closed — the production change, the focused unit tests, the render family and the disposition guard are green. The milestone's acceptance criterion 5 (`quick` passes) is the outstanding condition: `scripts/verify.sh quick` was not run by the implementer and remains an orchestrator check. The owner's live launch frame is covered by the render evidence below rather than by a separate interactive reproduction.

New text:
> Status: closed — the production change, the focused unit tests, the render family and the disposition guard are green, and the milestone’s acceptance criterion 5 (`quick` passes) is discharged by the orchestrator’s `quick` gate: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree. The owner's live launch frame is covered by the render evidence below rather than by a separate interactive reproduction.

Reason: The recorded gate uses `scripts/verify.sh::run_quick`, and `crates/codegg-tui/src/components/toast.rs::ToastManager::add` provides the live-toast behavior evidence.

## 1. Result

One event produces one live toast, and the toast layer is painted inside its own region.

- **Identity.** `ToastManager::add` now records the emitting callsite with the toast (`ToastOrigin::caller`, captured through `#[track_caller]`). A live toast with the **same message and the same origin** is replaced; a live toast with the same message from a **different origin** is appended. The container holds `LiveToast { toast, origin }` instead of a bare `Toast`.
- **History.** A replacement still records the new occurrence in the retained history, so both occurrences are visible behind `/toast` while only one banner is live.
- **Replay.** `commands::manifest_restore.rs::apply_plan` sets `manifest_restore_announced` for **any** applied plan, not only for a plan with an entry that opens a tab. A catalog- or project-detail-driven replay therefore cannot announce the launch override a second time.
- **Frame.** No production layout change was needed: `FramePlan::toast` is already a separate claimed region painted after the composer, and the painter writes only into that region. The plan's work package D says to record that finding and change nothing rather than invent a defect; that is what happened.

## 2. Old and new test expectations (verbatim)

Old expectation in `crates/codegg-tui/src/components/toast.rs::ToastManager::add` (the whole live-toast path):

```rust
if self.toasts.len() >= MAX_TOAST_COUNT {
    self.toasts.pop_front();
}
self.toasts.push_back(toast);
```

New expectation in the same function:

```rust
if let Some(existing) = self.toasts.iter_mut().find(|live| {
    !live.toast.is_expired() && live.toast.message == toast.message && live.origin == origin
}) {
    *existing = LiveToast { toast, origin };
    return;
}
if self.toasts.len() >= MAX_TOAST_COUNT {
    self.toasts.pop_front();
}
self.toasts.push_back(LiveToast { toast, origin });
```

Old expectation in `crates/codegg-tui/src/commands/manifest_restore.rs::apply_plan`:

```rust
let restored_count = plan.entries.iter().filter(|e| e.opens_tab()).count();
if restored_count > 0 && !app.manifest_restore_announced {
    app.manifest_restore_announced = true;
}
```

New expectation in the same function:

```rust
app.manifest_restore_announced = true;
```

New tests added, with their expectations:

```rust
assert_eq!(manager.len(), 1, "one live event must occupy one toast");
assert_eq!(manager.history_len(), 2, "history keeps both occurrences");
```

in `identical_live_message_from_the_same_origin_replaces_and_records_history`, and

```rust
assert_eq!(manager.len(), 2, "different events remain distinct");
```

in `identical_live_message_from_a_different_origin_is_appended`.

In `crates/codegg-tui/src/commands/manifest_restore.rs::launch_override_tests::replaying_one_plan_keeps_one_live_warning_and_both_diagnostics`:

```rust
assert_eq!(
    app.ui_state.diagnostics.recent_restore_diagnostics.len(),
    2,
    "both restore passes remain visible in diagnostics"
);
assert_eq!(
    app.messages_state.toasts.len(),
    1,
    "the same launch override has one live toast across plan replays"
);
assert_eq!(
    app.messages_state.toasts.history_len(),
    2,
    "toast history retains both replay records"
);
```

## 3. Reproduction counts and the named condition

Work package A's hypothesis was that the restore is re-driven on catalog and project-detail arrival while the suppression flag is set only when a restored entry opens a tab. The producer seam confirms it:

- `ManifestRestoreProjectGetLoaded` calls `apply_plan` again after the catalog path has already announced the launch override.
- `apply_plan` calls `record_launch_override` whenever preserving the active launch binding changes focus or re-establishes it.
- With the old condition (`restored_count > 0 && !announced`), a plan whose entries open no tab left the flag unset, so the next pass announced again.

Measured in the reproduction test: **two** `apply_plan` passes over one plan produced **two** restore diagnostics and, before this change, **two** live warnings. After the change: **two** diagnostics (the diagnostics surface is a different recorder and keeps both, as the plan's invariants require) and **one** live warning, with **two** history entries.

## 4. Live evidence

- The owner's restored-tabs warning is rendered in the planned toast region at **150×45** and **240×45** by `replaying_one_plan_keeps_one_live_warning_and_both_diagnostics`, and the toast region is asserted to be disjoint from the prompt region at both widths.
- `crates/codegg-tui/tests/tui_render/tui_render.inc::toast_stays_in_its_own_dark_composer_band_at_wide_terminal_sizes` checks the same containment and prompt visibility at both widths against a representative warning.
- The implementer performed no interactive launch reproduction. The orchestrator subsequently captured the owner's frame in a **live terminal session** with the `tui-test` skill, at an isolated daemon home:

  | Receipt | Width | What the live frame shows |
  |---|---|---|
  | `plans/closure/tui-absence-and-box-behaviour-corrective/receipts/b004-150x45-launch-override.png` | 150×45 | exactly one `WARNING` toast — `restored tabs did not include the directory you launched in` — beside the composer prompt `Ask anything…` |
  | `plans/closure/tui-absence-and-box-behaviour-corrective/receipts/b004-240x45-launch-override.png` | 240×45 | the same single launch-override warning, with the `INFO` runtime-policy toast beneath it |

  Each capture was preceded by a bounded `tui-test expect` on the warning text and a unique-match text query for both the warning and the prompt, so the frame was verified to carry the toast rather than asserted from a zero-match query. The frames are live captures; the rendered frames above remain the deterministic evidence.

## 5. Verification

| Check | Result |
|---|---|
| `cargo test -p codegg-tui --lib --locked -- toast` | Pass: 16 tests. |
| `cargo test -p codegg-tui --lib --locked -- launch_override` | Pass: 2 tests. |
| `cargo test -p codegg-tui --test tui_render --locked` | Pass: 1,264 tests (the implementer's run; the family has since grown with the B001 terminal-absence test and the members that landed after it, so the 1,267 quoted in an earlier pass is no longer the family's size). |
| `python3 scripts/check_toast_disposition.py` | Pass. |
| `rustfmt --edition 2021 --check crates/codegg-tui/src/components/toast.rs crates/codegg-tui/src/commands/manifest_restore.rs` | Pass. |
| `git diff --check` on the changed files | Pass. |
| `cargo test -q -p codegg-tui --lib --locked` (full) | 3,555 passed, 5 failed, 1 ignored at the implementer's run. The five failures were in the reasoning-ladder and research tests that other owners were changing at the same time, outside this milestone. |
| `scripts/verify.sh quick` | Not run; reserved for the orchestrator. |

## 6. Manifest accounting

No toast call was removed by this milestone, so `docs/toast-disposition.toml` is **unchanged by B004**: 627 entries at the implementer's run. The manifest was subsequently reduced by the orchestrator for B001 (the two entries whose rationale cited the retired placeholder sentence) and for the concurrent B003 workspace-route change, and it has since grown again with the concurrent work; the current count is 626, as `python3 scripts/check_toast_disposition.py` reports (`toast-disposition ok: 524 site(s) across 55 file(s), 626 entr(ies)`). The B004 delta itself is zero.

## 7. Remaining condition

`quick` is the orchestrator's pre-closure gate and was not run by the implementer. The live-session capture of the owner's frame is now part of the evidence (§4): two live frames at 150×45 and 240×45, each showing exactly one launch-override warning beside the composer prompt.

## Source verification

Checked 2026-12-04 against `crates/codegg-tui/src/components/toast.rs` (`ToastManager::add`, `ToastOrigin::caller`, `LiveToast`, and the two identity tests), `crates/codegg-tui/src/commands/manifest_restore.rs` (`apply_plan`, `record_launch_override`, and the replay test), `crates/codegg-tui/tests/tui_render/tui_render.inc` (`toast_stays_in_its_own_dark_composer_band_at_wide_terminal_sizes`), `crates/codegg-tui/src/layout.rs` (`FramePlan::toast`) and `docs/toast-disposition.toml`.

Checked 2026-12-04 by the orchestrator against the two live receipts named in §4 — `plans/closure/tui-absence-and-box-behaviour-corrective/receipts/b004-150x45-launch-override.png` and `plans/closure/tui-absence-and-box-behaviour-corrective/receipts/b004-240x45-launch-override.png` — each inspected to confirm exactly one `WARNING` toast carrying the launch-override sentence and a visible composer prompt.


2026-12-05 (orchestrator closure pass) — the orchestrator's gate ran on this tree. `CARGO_BUILD_JOBS=2 scripts/verify.sh full` runs `run_quick` first, and that tier exited 0: rustfmt, the generated-asset checks, every guard in `run_guards()` and `cargo check --workspace --all-targets --locked` all passed, and the run printed `==> Quick verification passed.`. The later stages of the same run passed as well: `cargo clippy --workspace --all-targets --locked -- -D warnings` exited 0, the sandbox-helper build exited 0, and `cargo nextest run --workspace --locked --profile ci` ran 18,727 tests with 18,727 passed (1 leaky) and 12 skipped. The run's last stage, the bounded feature pass, exited 100 on two tests in `codegg::lsp_test_support::lsp_completion_trajectory`; both fail identically at the baseline commit `1c40b84cb`, whose `src/core/daemon_documents.rs` already publishes the didOpen on its own task and reports `lsp_degraded: false`, so that stage was red before this work and is not red because of it. The record's own condition — the orchestrator's `quick` gate — is discharged; the old and new paragraphs are quoted verbatim in the correction block above. 
