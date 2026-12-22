# Workorder Review Corrective Milestone R004 — Debug Publication and Launcher Truthfulness

Status: ready for handoff

Repository baseline: `bbd7fb55b`

Source roadmap:

- `plans/subsystems/workorder-review-corrective-addendum.md#milestone-r004--debug-publication-and-launcher-truthfulness`

Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/000-long-term-specification.md#26-reliability-and-recovery`
- `plans/001-terminology-and-domain-model.md#6-session-and-interaction-terms`
- `plans/002-long-term-roadmap.md#phase-13-acp-adapter` (debug surface contracts follow the existing daemon debugger design)

Applicable ADRs:

- `plans/adrs/ADR-0108-daemon-owned-debug-sessions-and-dap-adapter-boundary.md` if a debugger contract is stated there; read the accepted ADR at implementation time. Otherwise no ADR change.

Primary class: capability correctness

## 1. Objective

Publish debug breakpoints only after the adapter apply succeeds for every selected session, restoring the pre-request cache entry on failure, and replace the prohibited `No active session` heading in the debug launcher with truthful copy.

## 2. Why this milestone is ready

The Workorder 9 Goal 1 audit confirmed the breakpoint publication defect in Workorder 8's new code and the launcher copy regression in both Workorder 1 and Workorder 8. The breakpoint cache, adapter apply loop, fake DAP adapter modes, and launcher tests already exist.

## 3. Current implementation evidence

- `src/debug/manager.rs` `set_breakpoints`:
  - builds `initial` with every line `verified: false`;
  - when `!initial.is_empty()`, locks `self.breakpoints`, checks `MAX_DEBUG_BREAKPOINT_KEYS`, and inserts `initial.clone()` before calling any adapter;
  - loops active session entries and returns `error_result(error)` when `apply_breakpoints` fails, leaving the provisional `initial` in the cache (or leaving the old entry for a failed clear);
  - only after the loop replaces the cache with the merged result or removes it for an empty result.
- The existing tests `breakpoint_key_cap_empty_cleanup_and_session_disagreement_are_enforced` and the fake-adapter lifecycle test cover the cap, empty clear success, and disagreement merge; none covers an adapter apply failure.
- `src/core/tests/fake_dap_adapter.py` accepts a mode from argv or `CODEGG_FAKE_DAP_MODE`; its `setBreakpoints` branch only toggles `verified` with mode `unverified` and always answers `success: true`. There is no failure mode.
- `crates/codegg-tui/src/components/dialogs/debug.rs` `DebugDialog::launcher_lines` pushes the bold heading `"No active session"` above the notice, Breakpoints, and Sessions sections. Three tests in the same file and two assertions in `crates/codegg-tui/tests/tui_render/tui_debug_panel.inc` pin that literal.
- The workorder record `plans/closure/daemon-debugger/003-status.md` also records the launcher copy in a receipt row; check whether that historical closure record should be left as historical evidence or annotated in R007.

## 4. Invariants that must not regress

- The `MAX_DEBUG_BREAKPOINT_KEYS` cap refuses a new source key before any adapter is contacted; an existing key can always be updated.
- Breakpoint ownership and workspace path validation stay before cache mutation; a non-owner or invalid path gets the existing error and no cache change.
- A successful set merges per-session verified results exactly as today; disagreement between sessions remains represented and reported.
- An empty set on success removes the cache entry; a set with no active sessions still stores the desired unverified breakpoints for a later launch as today.
- The debug launcher still shows its notice, Breakpoints, and Sessions sections; only the false absence heading changes.
- No new debug request, DAP frame, or protocol field; no real adapter is required by tests.

## 5. Scope

### In scope

- `src/debug/manager.rs` `set_breakpoints` cache publication/restore.
- `crates/codegg-tui/src/components/dialogs/debug.rs` launcher heading and its three tests.
- `crates/codegg-tui/tests/tui_render/tui_debug_panel.inc` two assertions.
- `src/core/tests/fake_dap_adapter.py` failure mode and the focused debug tests.

### Explicitly out of scope

- Real debug adapter interop (`lldb-dap`, `dlv`, `debugpy`), which remains recorded as a limitation.
- DAP protocol framing, timeouts, adapter registry, or debug session lifecycle changes.
- The debug panel's separate `DebugDialog` headings for Sessions/Breakpoints empty states (they are different strings and not the workorder 1 prohibited sentence).
- Other `No active session` toasts in queue/control/sessions commands; those are separate surfaces and not part of the debug launcher review defect.

## 6. Required production changes

### Core/domain

- Snapshot the prior cache value for `key` before the provisional insert: `Option<Vec<DebugBreakpointDto>>` (or a cloned prior value), including the case where the key was absent.
- Keep the cap check under the same lock; a new key at the cap still returns `debug_breakpoint_limit` before apply.
- On any `apply_breakpoints` error return, restore the snapshot: re-insert the prior value if one existed, or remove the key if it did not. Do not restore over a newer concurrent request's published state: reacquire the lock and restore only when the current entry still equals the provisional `initial` (or the key is still absent for a clear path); otherwise leave the newer state.
- For a successful result, keep the final merge/remove logic; publish only the merged result.
- For an empty `initial` (clear), keep the old entry until success; on failure, leave it in place (or restore the snapshot if any earlier state changed), and do not remove it.

### Storage and migrations

- None. The breakpoint cache is in-memory.

### Protocol and DTOs

- None. `DebugBreakpointDto` and the debug request/response DTOs stay unchanged.

### Runtime and concurrency

- Do not hold the breakpoints lock across the adapter await; snapshot and restore with the compare-and-restore guard above. If a concurrent set interleaves, the provisional-value check prevents a stale restore from overwriting a newer publish.
- Preserve the existing per-session apply order and merge function.

### Frontend or operator surface

- Replace the `launcher_lines` heading `"No active session"` with truthful copy that does not contain the prohibited phrase (case-insensitive), for example `"Debug launcher"` or another concise heading that describes the panel's launch state without claiming the app has no session. Keep the notice, Breakpoints, and Sessions sections.
- Update the three `debug.rs` tests and the two `tui_debug_panel.inc` assertions to the new heading and add an assertion that the rendered body does not contain `No active session`.

### Security and authorization

- Keep the owner-client check and path validation before any cache mutation; the rollback must not bypass them.
- No local filesystem or debug adapter access is added.

### Documentation and static guards

- Update any debugger contract text in `architecture/` and its matching skill if it describes the launcher heading or breakpoint cache publication. Historical closure receipt rows in `plans/closure/` stay as historical evidence; R007 decides whether to annotate them.
- No new guard is required; the focused debug tests carry the behavior.

## 7. Ordered work packages

### Work package A — Breakpoint cache rollback

Intent:

A failed adapter apply leaves the published breakpoint state equal to the pre-request state and never exposes provisional unverified breakpoints.

Required changes:

- Add the pre-request snapshot and restore-on-error path in `set_breakpoints`.
- Extend `src/core/tests/fake_dap_adapter.py` with a mode that answers `setBreakpoints` with `success: false` and a message (for example `reject-breakpoints`), while `unverified` keeps its current behavior.
- Add focused tests: failed set for one session leaves `BreakpointsGet` equal to pre-state; failed set for the second of two sessions restores the pre-state; failed clear leaves the old entry; successful set still publishes the verified merge.

Acceptance evidence:

- No `verified: false` provisional vector remains after a failed set; the cap and ownership refusals are unchanged.

### Work package B — Launcher heading and test copies

Intent:

The debug launcher does not claim there is no active session.

Required changes:

- Change the heading in `DebugDialog::launcher_lines`.
- Update the three tests in `crates/codegg-tui/src/components/dialogs/debug.rs` and the two assertions in `crates/codegg-tui/tests/tui_render/tui_debug_panel.inc` to the new copy; assert the prohibited literal is absent from the rendered body.

Acceptance evidence:

- All five assertions pass; grep for `No active session` finds no debug launcher source or debug test assertion; the launcher still renders notice, breakpoints, and sessions.

## 8. Failure, cancellation, restart, and contention semantics

- A failed adapter apply restores the pre-request cache value unless a newer request replaced it first; the newer value wins.
- A cancelled or timed-out apply is an error path and restores the same way.
- A restart of a debug session does not inherit a failed request's provisional state; the next explicit set publishes normally.
- A cap refusal and a non-owner refusal do not modify the cache.

## 9. Compatibility and migration

No DTO, persistence, or protocol change. A caller that relied on reading unverified breakpoints immediately after a failed apply now reads the truthful prior state; that is the intended correction. The launcher heading is copy-only and keeps the same accessible structure.

## 10. Required tests

### Focused unit tests

- `debug`: failed set of one source restores the pre-request cache.
- `debug`: failed set with two sessions (one success, one failure) leaves the cache at the pre-request state.
- `debug`: failed clear keeps the pre-request entry; successful clear removes it.
- `debug`: concurrent/late failure does not overwrite a newer successful publish.

### Integration tests

- Fake-adapter lifecycle with the reject mode: request a set, assert error and `BreakpointsGet` pre-state, then retry with a normal adapter and assert the verified publication.

### Restart and recovery tests

- After a failed set, terminate and relaunch a session and confirm the pre-request set is what replays.

### Contention and cancellation tests

- A timeout during `setBreakpoints` restores; a second set issued before the first failure completes is not clobbered by the first restore.

### Security and negative tests

- A non-owner set and an invalid path still fail before any cache change; a new key at the cap still fails with `debug_breakpoint_limit`.

### Migration and compatibility tests

- Existing breakpoint merge, disagreement, and cap tests pass unchanged; the debug panel render tests pass with the new heading.

## 11. Required verification commands

```bash
cargo test -p codegg --lib debug
cargo test -p codegg-tui --lib -- components::dialogs::debug::tests
cargo test -p codegg-tui --test tui_render -- tui_debug_panel
scripts/verify.sh quick
```

Use the exact module/filter names present at implementation time; do not claim a command that was not run.

## 12. Documentation updates

- Update the `set_breakpoints` doc comment to state that the cache publishes only after adapter apply and restores on failure.
- Update the launcher copy description if `architecture/` or the debug skill states it. Leave historical closure receipts as historical evidence unless R007 explicitly annotates them.

## 13. Acceptance criteria

- A failed `setBreakpoints` leaves `BreakpointsGet` at the pre-request state for one-session and multi-session partial-failure cases; no provisional unverified vector is published.
- A failed clear does not remove or corrupt the prior entry; a successful set/clear publishes exactly the merged result.
- The debug launcher no longer renders `No active session`; its five pinned test copies assert the truthful heading and the absence of the prohibited literal.
- Focused debug/TUI tests and `scripts/verify.sh quick` pass; no DAP/protocol regression.

## 14. Stop conditions

- Restoring the cache would require changing the breakpoint DTO or adapter error contract; stop and report.
- The fake adapter cannot express a failing `setBreakpoints` without changing its test harness protocol; stop and report the harness gap.
- A focused test shows that a failed clear is expected to drop the cache even though the adapter retained the breakpoints; record the contradiction before changing behavior.
- The launcher has another render path that independently emits the prohibited phrase and cannot be changed without a UI redesign; stop and report.

## 15. Closure evidence required

Record the changed paths/symbols, the snapshot/restore logic, the fake-adapter mode, the one-session/two-session/clear tests, the launcher copy and all five updated assertions, exact focused test results, `scripts/verify.sh quick`, and unverified real-adapter evidence with reasons.

## 16. Handoff notes

- `set_breakpoints` currently inserts `initial` only when non-empty; for the clear path, the pre-request entry is already the cache value, so a single-session failed clear is already pre-state. Verify the multi-session partial-failure case explicitly and record the result.
- Do not hold the tokio mutex across `apply_breakpoints`. Use a snapshot and compare-and-restore so a newer publish cannot be overwritten.
- The fake adapter derives mode from argv or `CODEGG_FAKE_DAP_MODE` in launch arguments; add a mode rather than changing the `unverified` mode.
- Search all five `No active session` debug assertions (three unit, two render) and update them together; do not touch other commands' unrelated toast strings.

## Source verification

2026-12-22 — re-read `set_breakpoints`, `apply_breakpoints`, the fake DAP adapter modes, `DebugDialog::launcher_lines`, its three unit assertions, and the two `tui_debug_panel.inc` assertions at `bbd7fb55b`. No Cargo, build, test, or formatting command was run during planning.
