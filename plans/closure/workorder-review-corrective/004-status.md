# Workorder Review Corrective Milestone 004 — Closure Status

Status: **closed** (2026-12-22)

Source implementation plan:

- `plans/implementation/workorder-review-corrective/004-debug-publication-and-launcher-copy.md`

Source subsystem roadmap:

- `plans/subsystems/workorder-review-corrective-addendum.md#12-milestone-status`

Repository baseline reviewed: `f0e063c8a` (HEAD; worktree carries the Workorder 9 Goal 2 changes).

Implementation commits or pull requests:

- Local Workorder 9 Goal 2 commit on `feat/auto-20261217-8ab62ae2` (no push); this record lands with it.

## 1. Executive finding

R004 is complete. `set_breakpoints` publishes a breakpoint vector only after the adapter apply succeeds: each source key serializes apply attempts, takes a pre-request snapshot, and restores or compares it when the DAP request fails or times out, without holding the cache mutex across awaits. The Debug panel launcher no longer renders `No active session`; it renders the truthful `Debug launcher` heading and its pinned tests reject the old literal. The fake DAP adapter gained reject and hang modes for the apply path. Focused tests (core debug 29, TUI dialog 14, TUI debug render 8, isolated timeout regression) and `scripts/verify.sh quick` (151 guards, 0 failed) pass.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| A failed `setBreakpoints` leaves `BreakpointsGet` at the pre-request state for one-session and multi-session partial-failure cases; no provisional vector is published | `src/debug/manager.rs` `set_breakpoints`, `apply_breakpoints`, `breakpoint_apply_lock`, `restore_breakpoints`; `rejected_breakpoint_set_removes_new_key_and_normal_retry_publishes`, `rejected_breakpoint_set_with_two_sessions_restores_pre_request_cache` | pass | Apply is serialized per session key; cache lock is not held across DAP awaits |
| A failed clear does not remove or corrupt the prior entry; a successful set/clear publishes exactly the merged result | `failed_clear_keeps_cache_and_successful_clear_removes_it`, `failed_set_restores_prior_cache_and_restart_replays_it`, `timed_out_set_does_not_clobber_a_queued_successful_set` | pass | Timeout cannot clobber a queued successful set |
| The debug launcher no longer renders `No active session`; its five pinned assertions require the truthful heading and prohibit the literal | `crates/codegg-tui/src/components/dialogs/debug.rs` `launcher_lines`; three dialog tests; two `crates/codegg-tui/tests/tui_render/tui_debug_panel.inc` assertions | pass | `Debug launcher` renders the honest state |
| Focused debug/TUI tests and quick pass; no DAP/protocol regression | commands in §4 | pass | 29 / 14 / 8 focused; quick 151 passed, 0 failed |

## 3. Production implementation evidence

- `src/debug/manager.rs`: `set_breakpoints` now serializes adapter apply per source key, snapshots the pre-request breakpoint cache, and compares/restores it after a failed DAP apply. A newer successful publish is not overwritten by an older failure.
- `src/core/tests/fake_dap_adapter.py`: adds reject and hang modes for `setBreakpoints` so rollback and timeout contention are reproducible.
- `crates/codegg-tui/src/components/dialogs/debug.rs`: `launcher_lines` uses `Debug launcher`; the three unit tests and two render assertions pin the new heading and reject the removed literal.

## 4. Verification executed

### Commands run

```bash
cargo test -p codegg --lib -- debug
cargo test -p codegg-tui --lib -- components::dialogs::debug::tests
cargo test -p codegg-tui --test tui_render -- tui_debug_panel
scripts/verify.sh quick
```

### Results

- Core debug tests: 29 passed.
- TUI `DebugDialog` tests: 14 passed.
- TUI debug render tests: 8 passed.
- Isolated timeout contention regression passed.
- `scripts/verify.sh quick`: 151 guards passed, 0 failed.

## 5. Invariant review

- The published breakpoint cache equals the pre-request state after a failed set or clear; it publishes exactly the merged result after success.
- The cache mutex is not held across a DAP await; per-source serialization applies only to the apply attempt.
- A failed request cannot overwrite a later successful request's published state.
- The launcher copy is truthful and never uses the prohibited absence phrase.

## 6. Failure and recovery review

- Reject mode returns an adapter failure without publishing the provisional vector; a retry publishes normally.
- Hang mode exercises timeout contention and proves a timed-out set does not clobber a queued successful set.
- A failed clear keeps the prior cache; a failed set restores the pre-request cache and a restart replays that state.
- Two-session partial failure restores both affected keys to the pre-request snapshot.

## 7. Migration and compatibility review

No DAP/protocol DTO, storage layout or capability change. The fake adapter's reject/hang modes are test-fixture only; real adapter behavior and launch modes are unchanged. The TUI launcher copy change is presentation-only.

## 8. Security review

No authority or execution boundary changed. Debug requests remain scoped to their session and source key; the timeout path is bounded; no secrets were added to logs or fixtures.

## 9. Documentation and operations

Updated `architecture/debug.md` with the post-apply breakpoint publication contract and launcher wording, and updated `.opencode/skills/debug/SKILL.md` (condensed to fit the skill budget at the time), each with dated source verification. No historical closure receipt was rewritten.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | A real debug adapter was not exercised; the breakpoint apply and rollback evidence uses the fake DAP adapter. | Real-adapter failure timing could differ from the fake reject/hang modes. | None required by R004; keep live DAP as a recorded environment-dependent limitation. |

## 11. Roadmap disposition

Milestone R004 closed. R001–R003 and R005–R007 are independent and closed in the same local Workorder 9 Goal 2 pass.

## 12. Registry updates

Updated the roadmap status table and `plans/registry.md` row to closed with this record; Workorder 9 progress recorded locally. No push was performed.

## Source verification

**2026-12-22** — re-read `set_breakpoints`, `apply_breakpoints`, `launcher_lines`, the fake DAP adapter modes, and the pinned TUI assertions; ran the focused commands above and `scripts/verify.sh quick` on the worktree at baseline `f0e063c8a` with the Goal 2 changes uncommitted.
