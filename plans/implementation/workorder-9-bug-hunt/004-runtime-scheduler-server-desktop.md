# Workorder 9 Bug Hunt Milestone H004 — Runtime, Scheduler, Server and Desktop

Status: implemented

Repository baseline: `fef668d44`

Source roadmap:

- `plans/subsystems/workorder-9-bug-hunt-roadmap.md#milestone-h004--runtime-scheduler-server-and-desktop`

Long-term requirements:

- `plans/003-planning-process.md`

Applicable ADRs:

- `plans/adrs/ADR-0048-contained-git-execution-for-managed-worktree-creation.md` (containment unchanged).

Primary class: capability correctness and invariant

## 1. Objective

Fix `bugs.md` findings 8 and NEW-1 (desktop projection leak), 12 (TUI workspace dashboard shared request counter), 14 and NEW-2 (scheduler stranding paths), 36 (server `artifact_list` non-atomic ownership claim), 39 (blocking `SnapshotBuilder::build` on a runtime worker), and 41 (leaky `ToolRegistry` test/resource teardown).

## 2. Current implementation evidence

- `apps/desktop/src-tauri/src/route.rs`: `route_session_open` and `route_session_create` assign `route.session_id` without bumping the route generation or calling `stop_projection_owner()`; `projection_current` and `projection_watcher_current` fence only on generations, so session A's projection is returned and streamed after switching to B (bug 8 and NEW-1).
- `src/tui/app/state/workspace_dashboard.rs`: one `pub request: AsyncUiRequestState` is shared by refresh and inline expand. A refresh completion whose id was replaced by an expand returns early before clearing `loading`, leaving `Loading workspace...` forever; the reverse order leaves `expanded_loading` set (bug 12).
- `src/scheduler/scheduler.rs`: `set_attempt_source_subject_started`, `set_attempt_executor`, `mark_attempt_running`, and the cancellation re-read `get_job` all use `?` after `begin_attempt` left the job `Running`; an error leaves a durable `Running` job with no running map entry and no reaper (bugs 14 and NEW-2).
- `src/server/ws.rs`: `artifact_list` reads `owns_project` and `try_begin_artifact_read()` in two separate projection-lock acquisitions, unlike the atomic sibling `handle_projection_artifact_read` (bug 36).
- `src/agent/asset_refresh.rs`: synchronous `SnapshotBuilder::build` is called directly in async `refresh_with_cancellation` with no `spawn_blocking` (bug 39); the blocked-thread test is the known `same_scope_requests_coalesce_to_one_publication` hang.
- `src/tool/mod.rs`: `ToolRegistry` has no `Drop` or `shutdown`; a test process reports a LEAK in `test_research_subagent_registry_includes_websearch_and_research` (bug 41).

## 3. Invariants that must not regress

- A session switch always fences the previous session's projection and watcher; a renderer cannot receive the previous session's data labelled as the new session.
- Scheduler admission remains atomic with durable job state; no error path leaves the job `Running` without a live attempt or cleanup.
- Dashboard refresh and expand each own a completion identity that cannot stale-drop the other operation.
- Server ownership check and artifact-read claim remain one atomic lock acquisition; authorization is not weakened.
- A blocking filesystem build never runs on a tokio worker thread; job notifications and audit emission keep their current best-effort semantics.

## 4. Scope

### In scope

- `apps/desktop/src-tauri/src/route.rs` and its projection fence/tests.
- `src/tui/app/state/workspace_dashboard.rs` and its TUI commands/tests.
- `src/scheduler/scheduler.rs` and its scheduler/store tests.
- `src/server/ws.rs` artifact-list handler and tests.
- `src/agent/asset_refresh.rs` and its coalescing tests.
- `src/tool/mod.rs` registry teardown and the leaky test, if the resource is identified.

### Explicitly out of scope

- New desktop commands, new scheduler job states, new server routes, or changing projection protocol.

## 5. Required production changes

- Desktop: when `route_session_open` or `route_session_create` commits a new session, bump `route_generation` and stop the projection owner (or add `owner.session_id == route.session_id` to the fence), so `projection_current` and `projection_watcher_current` cannot return the previous session's data; add a regression test for session switch.
- TUI dashboard: give refresh and expand separate request states or make each completion's generation clear only its own loading flag; add tests for both interleavings so neither loading state can stick.
- Scheduler: make every fallible step after `begin_attempt` clean up on error (interrupt the attempt and return the job to a non-`Running` state or requeue) while preserving the cancellation race handling; add tests injecting a store error at each step including the post-insert `get_job` (NEW-2).
- Server: perform `owns_project` and `try_begin_artifact_read()` under one `projection.lock().await` acquisition, matching `handle_projection_artifact_read`; add a test with an outsider denied and an owner allowed.
- Asset refresh: run `SnapshotBuilder::build` inside `tokio::task::spawn_blocking` and propagate join/build errors; make the coalescing test deterministic without blocking a runtime worker.
- Tool registry: identify the leaked resource (or make `test_research_subagent_registry_includes_websearch_and_research` release it) and add an explicit teardown if needed; do not add a `Drop` that changes long-lived registry behavior without evidence.

## 6. Ordered work packages

### Work package A — Desktop projection fence

Fix route session switch fencing and add the regression test.

### Work package B — TUI dashboard and asset refresh

Separate dashboard request identities, move snapshot build to `spawn_blocking`, and run focused TUI tests and `tui-test` where the live surface is exercised.

### Work package C — Scheduler and server atomicity

Fix all four scheduler error paths and the server artifact claim; add tests.

### Work package D — Registry teardown and integration verification

Resolve the registry leak and run focused tests plus quick.

## 7. Failure, cancellation, restart, and contention semantics

The scheduler fixes are specifically the error, cancellation, and restart invariants. The desktop fix fences stale projection owners across session switches. The dashboard fix covers interleaved completions. The server fix preserves atomic ownership checks under contention.

## 8. Compatibility and migration

No wire or storage schema change; desktop route tokens and projection fence semantics stay compatible. Scheduler cleanup uses existing attempt/job transitions. No job state is added.

## 9. Security review

The desktop projection leak and server ownership race are disclosure boundaries; both fixes keep authorization intact. The scheduler cleanup prevents durable state corruption. `spawn_blocking` preserves task isolation.

## 10. Required tests and verification commands

```bash
cargo test -p codegg --lib -- scheduler
cargo test -p codegg --lib -- asset_refresh
cargo test -p codegg --lib -- tool
cargo test -p codegg-tui --lib -- workspace_dashboard
cargo test -p codegg --features server --lib -- ws
cargo test -p codegg-core --lib -- jobs
cargo fmt --check --all
git diff --check
scripts/verify.sh quick
```

Use `tui-test` when the workspace dashboard is verified through the live TUI surface.

## 11. Documentation updates

- `bugs.md` marks findings 8, 12, 14, 36, 39, 41 and NEW-1/NEW-2 fixed with evidence.
- Correct any architecture statement that claims the dashboard's single request state, the projection fence, or scheduler cleanup is already complete.

## 12. Acceptance criteria

Each defect is pinned by a regression test or reproduced evidence; TUI behavior is checked with `tui-test` where applicable; focused tests and quick pass; no runtime, scheduler, server, or desktop contract regresses.
