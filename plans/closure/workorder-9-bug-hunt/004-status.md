# Workorder 9 Bug Hunt Milestone H004 — Closure Status

Status: **closed** (2026-12-23)

Source implementation plan:

- `plans/implementation/workorder-9-bug-hunt/004-runtime-scheduler-server-desktop.md`

Source subsystem roadmap:

- `plans/subsystems/workorder-9-bug-hunt-roadmap.md#milestone-h004--runtime-scheduler-server-and-desktop`

Repository baseline reviewed: `fef668d44` (the worktree carries the Workorder 9 Goal 4 changes).

Implementation commits or pull requests:

- Local Workorder 9 Goal 4 commit on `feat/auto-20261217-8ab62ae2` (no push); this record lands with it.

## 1. Executive finding

H004 is complete. Seven assigned defects are resolved or dispositioned: desktop session-switch projection fencing (8, NEW-1), TUI workspace-dashboard refresh/expand state separation (12), all four scheduler admission stranding paths (14, NEW-2), atomic server artifact-list ownership claims (36), non-blocking snapshot builds (39), and bug 41 recorded as not reproducible (41). Two verification-found defects were also repaired in this pass: stale desktop host protocol initializers and the inherited-red LSP-sharing test (NEW-3), and the checked-in M003 receipt expectation (NEW-4). Focused suites, the desktop host suite and a live TUI `tui-test` receipt pass.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| A session switch fences the previous projection owner (8, NEW-1) | `HostState::projection_current` and `projection_watcher_current` require `route.session_id` to match `owner.session_id`; `opening_another_session_fences_the_previous_projection_owner` | pass | Opening session B leaves session A's owner attached but the previous projection is stale and the watcher refuses it |
| Dashboard refresh and expand keep independent completion state (12) | `WorkspaceDashboardState` owns a separate `expand_request`; refresh start cancels expansion and `clear_expansion` resets it; `refresh_completion_survives_expand_started_in_flight`, `refresh_start_cancels_in_flight_expansion` | pass | A live `tui-test` receipt exercises the Project view refresh during an in-flight expansion |
| Scheduler admission failures cannot strand a durable `Running` job (14, NEW-2) | `interrupt_failed_admission` interrupts the attempt and returns the job to a non-running state for source-subject, executor, mark-running and cancellation re-read errors; `post_begin_attempt_store_failures_interrupt_without_stranding_running_jobs` | pass | The test injects a store error at each of the four points and checks no job remains `Running` |
| Server artifact-list ownership is one atomic claim (36) | `src/server/ws.rs` checks `owns_project` and calls `try_begin_artifact_read()` under one projection lock; `real_tui_foreign_projection_operations_fail_closed` | pass | A foreign `ProjectionArtifactListRequest` is refused |
| Blocking snapshot build does not run on a runtime worker (39) | `refresh_with_cancellation` runs `SnapshotBuilder::build` through `tokio::task::spawn_blocking`; the coalescing test records the build thread | pass | The build finishes on a different thread id from the runtime worker |
| Tool registry test leak (41) | `cargo nextest run -p codegg --lib test_research_subagent_registry_includes_websearch_and_research --profile ci` and isolated worker runs show no leak | not reproduced | No production change; the default registry holds no background resource |
| Checked-in M003 receipt recomputes against the current task schema (NEW-4) | `m003_checked_in_receipt_matches_recomputation` strips the post-M003 `wall_clock_timeout_secs` field and expects the line-numbered `apply_patch.content` description | pass | The checked-in receipt was not edited |
| Desktop host compiles against current protocol and the shared-LSP test passes (NEW-3) | DTO initializers, `SessionOrigin::Explicit`, `session_id` assertion, desktop lockfile sync and bounded startup/diagnostics waits; desktop host suite 121 passed, 1 ignored | pass | The LSP-sharing test passed five consecutive focused runs |
| Focused tests and guards | §4 | pass | 169 scheduler, 6 asset refresh, 1,471 tool, 85 dashboard, 150 ws, 121 desktop |

## 3. Production implementation evidence

- `apps/desktop/src-tauri/src/projection.rs`: `projection_current` rejects a projection whose `owner.session_id` differs from `route.session_id`; `projection_watcher_current` adds the same session fence so a watcher for session A cannot report for session B after `route_session_open` or `route_session_create`.
- `crates/codegg-tui/src/app/state/workspace_dashboard.rs`, `crates/codegg-tui/src/commands/workspace_dashboard.rs` and `crates/codegg-tui/src/app/mod.rs`: dashboard refresh keeps `request` and `expand_request` separate, and expansion cleanup is centralized in `clear_expansion`; starting a refresh cancels an in-flight expansion and closing clears both requests.
- `src/scheduler/scheduler.rs`: `interrupt_failed_admission` removes the attempt from `running`, completes it as `Interrupted` with a bounded error stage and returns the triggering store error (or a combined internal error when cleanup also fails). The four post-`begin_attempt` error paths call it; the store error is never swallowed and no job stays `Running` without a live attempt.
- `src/server/ws.rs`: `artifact_list` performs `owns_project` and `try_begin_artifact_read()` inside one `projection.lock().await` block, matching the existing atomic `handle_projection_artifact_read` path.
- `src/agent/asset_refresh.rs`: the blocking `SnapshotBuilder::build` runs inside `tokio::task::spawn_blocking` and join errors are mapped to the retained report; the coalescing test is deterministic and checks the executing thread id.
- `src/tool_advisor/causal_frontier.rs`: the receipt recomputation asserts the post-M003 `wall_clock_timeout_secs` field is present and expects the current line-numbered `apply_patch.content` description.
- `apps/desktop/src-tauri/src/document.rs`, `route.rs`, `projection.rs`, `lib.rs`: LSP request initializers carry `project_id` and `workspace_id`, session creation carries `SessionOrigin::Explicit`, the test projection assertion uses `session_id`, and the shared-LSP test uses bounded 5-second waits for the fixture server start and warm diagnostics to become observable without changing any assertion.
- `apps/desktop/src-tauri/Cargo.lock`: synchronized to the current manifests so the desktop `--locked` gate resolves. The original lock fails `cargo metadata --locked`; the updated lock passes.
- Bug 41: no code change. `ToolRegistry` has no background resource in the default configuration; `nextest` profile `ci` and worker-isolated runs show no leak.

## 4. Verification executed

### Commands run

```bash
cargo test -p codegg --lib -- scheduler::
cargo test -p codegg --lib -- agent::asset_refresh::
cargo test -p codegg --lib -- tool
cargo test -p codegg-tui --lib -- workspace_dashboard
cargo test -p codegg --features server --lib -- ws
cargo test -p codegg --features server --test server_feature -- real_tui_foreign_projection_operations_fail_closed
cargo nextest run -p codegg --lib test_research_subagent_registry_includes_websearch_and_research --profile ci
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --lib
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --lib opening_another_session_fences_the_previous_projection_owner
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --lib production_tui_and_desktop_adapters_share_one_live_lsp_service
cargo metadata --manifest-path apps/desktop/src-tauri/Cargo.toml --locked --format-version 1
cargo fmt --check --all
git diff --check
scripts/verify.sh quick
```

```bash
# live TUI receipt in isolated fixture /tmp/codegg-receipt-w9g4
tui-test run --session w9g4 --cwd /tmp/codegg-receipt-w9g4/repo --cols 130 --rows 40 \
  --env HOME=/tmp/codegg-receipt-w9g4/home \
  --env CODEGG_DATA_HOME=/tmp/codegg-receipt-w9g4/data \
  -- target/debug/codegg
tui-test key press --session w9g4 y
tui-test key press --session w9g4 Ctrl+O
tui-test key press --session w9g4 Space
tui-test key press --session w9g4 Ctrl+R
tui-test wait idle --session w9g4 --timeout 5000
tui-test expect text 'Loading' --not --session w9g4
tui-test key press --session w9g4 Ctrl+R
tui-test screenshot --session w9g4 --out plans/closure/workorder-9-bug-hunt/receipts/w9g4-project-view.svg
tui-test close --session w9g4
```

### Results

- `cargo test -p codegg --lib -- scheduler::`: 169 passed, 1 ignored.
- `cargo test -p codegg --lib -- agent::asset_refresh::`: 6 passed.
- `cargo test -p codegg --lib -- tool`: 1,471 passed, 4 ignored; this covers the repaired M003 receipt test.
- `cargo test -p codegg-tui --lib -- workspace_dashboard`: 85 passed.
- `cargo test -p codegg --features server --lib -- ws`: 150 passed.
- `cargo test -p codegg --features server --test server_feature -- real_tui_foreign_projection_operations_fail_closed`: 1 passed.
- `cargo nextest run -p codegg --lib test_research_subagent_registry_includes_websearch_and_research --profile ci`: passed with no leak; an isolated worker run also passed.
- `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --lib`: 121 passed, 1 ignored, 0 failed.
- The focused desktop projection test passed; the shared-LSP test passed five consecutive runs (1.14 s, 0.99 s, 0.96 s, 0.98 s, 0.96 s).
- `cargo metadata --manifest-path apps/desktop/src-tauri/Cargo.toml --locked --format-version 1`: exit 0 with the updated lock; the original lock exits 101 under `--locked`.
- `cargo fmt --check --all`: exit 0; `git diff --check`: clean.
- `scripts/verify.sh quick`: exit 0; 151 guards passed, 0 failed.
- Live TUI receipt: expansion was in flight during refresh and the second refresh; `Loading` did not remain, `repo` remained visible and the Project view screenshot was saved at `plans/closure/workorder-9-bug-hunt/receipts/w9g4-project-view.svg`; session closed.
- These are local runs; the hosted desktop lane remains reduced and was not run.

## 5. Invariant review

- A session switch always fences the previous session's projection and watcher; no renderer can receive the previous session's data labelled as the new session.
- Dashboard refresh and expand each own a completion identity that cannot stale-drop the other operation; both interleavings are tested.
- Scheduler admission remains atomic with durable job state; no injected error path leaves a job `Running` without a live attempt or cleanup.
- Server ownership check and artifact-read claim are one lock acquisition; existing owner behavior and foreign refusal are both preserved.
- Blocking filesystem builds never run on a tokio worker thread; coalescing and notification behavior are preserved.
- The desktop LSP-sharing test keeps every original assertion (warm status `ready`, non-empty diagnostics, one client key and one process start); only bounded asynchronous waits were added.
- No test or guard was weakened, and no `Drop` was added to `ToolRegistry` without evidence.

## 6. Failure and recovery review

- The scheduler regression tests inject a store failure at the source-subject, executor, mark-running and cancellation re-read steps and verify the durable job is not stranded; cleanup failures are surfaced in the returned error.
- Dashboard refresh/expand interleavings are tested in both orders; a refresh start cancels an in-flight expansion and a late completion cannot clear the other request.
- The desktop projection test opens session A, attaches its owner, opens session B and proves the old owner is fenced; the test then stops the owner cleanly and joins the fake server.
- The server artifact-list test covers a foreign caller and an owner path under the same lock.
- The LSP-sharing fixture now waits up to five seconds for the fixture server start and for the authoritative diagnostics pull to become `ready`; it does not mask a failure because the assertions still fail at the deadline.
- Bug 41 has no reproduction under `nextest --profile ci` or worker isolation; no teardown path was invented.

## 7. Migration and compatibility review

- No wire protocol, database schema, job state or storage migration changes. Desktop route tokens keep their shape; the projection fence uses the existing owner session id.
- No new job state or scheduler transition is added; cleanup uses the existing `Interrupted` attempt completion and job transition validation.
- The desktop lockfile update repairs dependency resolution only; no new runtime dependency or capability is introduced.
- No production configuration key changes.

## 8. Security review

- The desktop projection leak and server artifact-ownership race are disclosure boundaries; both keep existing authorization checks and close cross-session and cross-caller disclosure.
- Scheduler cleanup prevents durable state corruption without weakening attempt validation.
- `spawn_blocking` preserves runtime task isolation and does not widen file access.
- No authorization policy, secret handling or path containment rule changed.

## 9. Documentation and operations

- `bugs.md` records the resolution status for findings 8, 12, 14, 36, 39 and 41, NEW-1, NEW-2, NEW-3 and NEW-4 with this evidence.
- `architecture/desktop.md` notes that the shared-LSP test was repaired locally on 2026-12-23 and that the reduced hosted lane still runs no host tests.
- `.github/workflows/desktop-e2e.yml` comment updated to the same truthful state; the lane's gate wiring is unchanged.
- The live TUI receipt is saved under `plans/closure/workorder-9-bug-hunt/receipts/w9g4-project-view.svg`.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | The reduced hosted desktop lane still runs no host tests; the repaired LSP-sharing test and full desktop host suite pass only locally. | The desktop host compile and test repair is not enforced by hosted CI while the lane stays paused. | Restore the host and e2e phases when desktop development resumes, as recorded in `architecture/desktop.md`. |
| low | Bug 41's leak was not reproducible in `nextest` profile `ci` or in an isolated worker run. | No production leak was proven and no code was changed; the finding remains a possible environment-dependent test leak. | Keep the not-reproduced disposition in `bugs.md`; reopen only with a reproducible command. |
| low | The scheduler's `begin_attempt` store-error return (`src/scheduler/scheduler.rs`) propagates without cleanup. | Theoretical: both job stores make `begin_attempt` atomic, so a failure leaves no `Running` job. | Revisit if a store can fail after a partial admission write. |

## 11. Roadmap disposition

Milestone H004 is closed. All of H001–H005 are closed in this local Workorder 9 Goal 4 pass, so the Workorder 9 bug-hunt roadmap closes and Workorder 9 Goal 4 is complete. The blocked-work audit found no registered plan whose dependency is H004, so nothing moved to `ready`.

## 12. Registry updates

- `plans/subsystems/workorder-9-bug-hunt-roadmap.md`: H004 status row closed with this closure link and roadmap status closed.
- `plans/registry.md`: Workorder 9 bug-hunt row and H001–H005 rows marked closed; this closure linked and the recently-closed row added.
- `plans/closure/workorder-9-bug-hunt/004-status.md` is the closure record.
