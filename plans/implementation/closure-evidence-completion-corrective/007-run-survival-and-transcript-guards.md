# Closure Evidence Completion E007 — Run Survival and Transcript Guards

Status: implemented — closed; §8 was amended on 2026-12-05 by the owner's decision so the sixth case names its reachable producer. Closure record `plans/closure/closure-evidence-completion-corrective/007-status.md` records the amendment and criterion 1 as met.
Repository baseline: `612a575c1` (branch `feat-auto-20261128-eff72923`, clean tree)

Source roadmap: `plans/subsystems/closure-evidence-completion-corrective-addendum.md#7-milestones`
Source closures: `plans/closure/sessionless-workspace-authority-corrective/005-status.md`, `plans/closure/sessionless-workspace-authority-corrective/006-status.md`
Source plans: `plans/implementation/sessionless-workspace-authority-corrective/005-a-resumed-session-shows-its-transcript.md`, `plans/implementation/sessionless-workspace-authority-corrective/006-proof-that-a-run-survives-the-tui.md`
Applicable ADRs: none new. The property is the existing split between the user-scoped daemon and the frontend (`architecture/core.md`), not a decision this line makes.
Primary class: invariant

## 1. Objective

Turn C005 and C006's receipt-backed claims into checked-in regressions, so a later change that cancels a run on detach, or that drops the transcript load's request and session guards, fails a test instead of staying green.

## 2. Why this milestone is ready

- C006's end-to-end proof exists and is reproducible: `scripts/codegg_run_survives_tui.py` with receipt `plans/closure/sessionless-workspace-authority-corrective/receipts/c006-20261204T151715Z-8869/receipt.json`.
- Both seams that could acquire a cancellation are small, synchronous-adjacent functions with existing tests beside them: `crates/codegg-tui/src/app/mod.rs::App::prepare_shutdown` and `src/core/daemon.rs::CoreDaemon::note_client_disconnected`.
- The fake-client pattern is already in the tree twice: `crates/codegg-tui/src/commands/transcript_follow.rs`'s `wire` helper (sets `tui_cmd_tx`, `set_core_client`, drains the receiver, dispatches) and `crates/codegg-tui/src/document_session.rs`'s `FakeCoreClient` (`#[async_trait]` `CoreClient` over a scripted queue).
- C005's production load path is one function with four response arms, and its four checked-in tests all call the *apply* half directly. Driving the *start* half needs no new production seam.
- `crates/codegg-tui/src/commands/sessions.rs` already has a `#[cfg(test)] mod tests` that builds an app with `crate::app::App::new_for_testing`, so the new load test has a home beside its subject.

## 3. Current implementation evidence

### 3.1 The load path C005 exercises by receipt only

`crates/codegg-tui/src/commands/sessions.rs::start_load_session_messages` begins a request id on `dialog_state.session_messages_request`, clones `app.core_client` and `app.tui_cmd_tx`, and spawns a registered task. That task has four exits:

1. no client — `SessionMessagesLoaded` with the error `"Core unavailable — check daemon status with /doctor"`;
2. `CoreResponse::SessionMessages { session_id, messages }` — `codegg_core::protocol_conversions::dtos_to_messages`, then the success command; a conversion failure becomes `transcript_load_error_message(e)`;
3. `CoreResponse::Error { message }` — `"Failed to load messages: {message}"`;
4. any other response — the unexpected-response arm.

`crates/codegg-tui/src/commands/sessions.rs::apply_session_messages_loaded` then applies two guards before it writes anything: `session_messages_request.finish(request_id)` (a superseded request is dropped) and an active-session comparison (`active_session_id != Some(session_id)`). Its empty-load rule is `if !messages.is_empty() || app.messages_state.messages.messages.is_empty()`: an authoritative empty page must not erase rows the local turn wrote.

### 3.2 What C005 actually checked in

Five tests in `crates/codegg-tui/src/lib.rs` — `a_reopened_empty_session_applies_its_loaded_transcript`, `apply_session_messages_loaded_with_error_preserves_old_messages`, `session_messages_stale_result_ignored`, `apply_session_messages_loaded_stale_error_is_ignored`, and the empty-load-preserves-local-rows case directly above the first — call `apply_session_messages_loaded` with a request id the test itself began. None constructs a request, and none crosses the client boundary. So the four exits in §3.1 are untested, and the two-process submit/close/reopen cycle is receipt-only.

### 3.3 The two seams a cancellation could enter

- `crates/codegg-tui/src/app/mod.rs::App::prepare_shutdown` is synchronous. It invalidates a pending submit, rejects the change review, cancels the file-tree scan, calls `task_registry.cancel_all()`, kills the shell handles and flushes the tab manifest. It issues no `CoreRequest`: it cannot, because it never awaits a client.
- `src/core/daemon.rs::CoreDaemon::note_client_disconnected` removes the client's presence contributions and spawns `documents.detach_client`. It touches no scheduler, job store or run.
- The only TUI path that sends `TurnCancel` is `crates/codegg-tui/src/commands/turn_control.rs::stop`, and it is user-initiated (`/stop`, `Ctrl+Alt+X`).
- Existing neighbour tests: `crates/codegg-tui/src/lib.rs::prepare_shutdown_cancels_registered_tasks` and `prepare_shutdown_drains_shell_handles`; `src/core/daemon_shutdown.rs`'s phase-order and scheduler-shutdown members.

### 3.4 The driver is not in any lane

`scripts/codegg_run_survives_tui.py` is referenced only by planning documents and the two closure records. No script, guard or verify mode names it, so nothing about it runs by default and nothing about it is validated when it is edited. Its receipt is the sole evidence for C006.

## 4. Invariants that must not regress

- A graceful TUI exit is not a run cancellation. A frontend that is closing sends no request that stops a daemon-owned turn.
- A client disconnect expires that client's presence and document attachments and nothing else. It does not cancel a job or a run.
- A transcript load is addressed by a request id and a session id, and a completion that fails either guard writes no row and no toast.
- An authoritative empty transcript never erases locally written rows.
- A load error is visible and leaves the existing transcript intact.
- The receipt's identity triple — session, submission, turn — is equal across the before-close, closed-phase and after-reopen observations; a driver that cannot show that fails rather than reporting success.

## 5. Scope

In scope:

- a client-driven transcript-load test over the four response exits and the two apply guards;
- a TUI shutdown regression that asserts no core request is issued;
- a daemon disconnect regression that asserts a durable job is untouched;
- hardening `scripts/codegg_run_survives_tui.py` with a self-check mode and registering its lane;
- the C005 and C006 record rows and the registry rows this evidence changes.

Out of scope:

- a second live two-TUI cycle as a gate (the driver stays opt-in; see §14);
- daemon restart, scheduler restart or contention under C006 (§6 of that record excludes them);
- any production behaviour change to the load path, shutdown path or disconnect handler;
- the keyed-workspace terminal, the panel and the browser lines (their own milestones own them).

## 6. Required changes

### A — A client-driven load test

In `crates/codegg-tui/src/commands/sessions.rs`'s `mod tests`, add a scripted `CoreClient` modelled on `document_session.rs`'s `FakeCoreClient` — a queue of `CoreResponse` values plus a recorded `Vec<CoreRequest>` — and one `#[tokio::test]` per exit:

1. success: two `codegg_protocol::dto::Message` rows for the active session produce two `UIMessage` rows after the emitted command is dispatched;
2. `CoreResponse::Error`: no row is written, prior rows survive, and the error text reaches a toast;
3. client decode error: the unsupported-part wording is the toast and no row is written;
4. no client: the `"Core unavailable"` wording is the toast;
5. inactive session: a success for a session that is no longer active writes nothing;
6. request envelope: the recorded request is `CoreRequest::SessionMessagesLoad { session_id }` with the id the caller passed.

Drive each test the way `transcript_follow.rs::tests::wire` does: `app.tui_cmd_tx = Some(tx)`, `app.set_core_client(Arc::new(fake))`, call `start_load_session_messages`, `rx.recv()` inside a bounded `tokio::time::timeout`, then `crate::runtime::command_dispatch::dispatch_tui_command(&mut app, command).await`. Assert on `app.messages_state.messages` and `app.messages_state.toasts`, never on the tracing log.

If `sessions.rs`'s test module cannot reach `start_load_session_messages` because it is `pub(crate)` in a sibling module, place the tests in `src/lib.rs` beside the existing four instead; do not widen the function's visibility for a test.

### B — The TUI shutdown regression

In `crates/codegg-tui/src/lib.rs`, beside the two existing `prepare_shutdown` tests, add one that:

- binds a session and sets `session_state.session_status = SessionStatus::Working` with an `active_turn_id`;
- installs a recording client that stores every `RequestEnvelope<CoreRequest>` it receives;
- calls `app.prepare_shutdown()` inside a `tokio::test` and yields once (`tokio::task::yield_now().await`) so any spawned task could run;
- asserts the recorded request list is empty, with the list printed in the failure message, and that `active_turn_id` and the session id are unchanged.

The assertion is deliberately "no request at all", not "no `TurnCancel`": a shutdown that starts talking to the daemon is the defect, and enumerating the allowed set would leave the next request variant uncovered.

### C — The daemon disconnect regression

In `src/core/daemon.rs`'s `mod tests` (or a `pooled` member beside `src/core/daemon_shutdown.rs`'s existing tests if the store needs a pool), add one test that:

- builds a daemon over a migrated pool (`crate::session::schema::migrate`, as the neighbouring tests do);
- creates a durable job through `daemon.deps.job_store.create_job(NewJob { … kind: JobKind::AgentTurn, source: JobSource::Api, priority: JobPriority::Normal, … })` and moves it to running through the store's own transition;
- calls `daemon.note_client_disconnected("client-1")` and awaits the spawned document detach;
- asserts `get_job` still reports the running state and that the daemon's scheduler is still installed.

Name the test for the invariant, not for the function: `a_client_disconnect_leaves_a_running_job_running`.

### D — The driver's self-check and its lane

- Add a `--check` mode to `scripts/codegg_run_survives_tui.py` that validates a receipt without launching a TUI: the identity triple is equal across `turn-before-close.json`, `turn-while-closed.json` and `turn-after-reopen.json`; the closed-phase transcript row carries all three markers; `detach_path` names production symbols. It exits non-zero and names the failing comparison.
- Run it against the committed receipt `c006-20261204T151715Z-8869` and record the exit code. Then break one identity in a copy under a temporary directory, confirm the non-zero exit, and delete the copy. This proves the check can fail.
- Ask the orchestrator to add one opt-in mode to `scripts/verify.sh` — `live` or `run-survival`, with a `usage()` line — that runs the driver. `scripts/verify.sh` is orchestrator-owned: this milestone supplies the command, the expected runtime and the fact that it needs two TTY-capable terminal launches, and does not edit the script. Until the lane exists, the closure record names the exact command and this is a recorded gap, not a claim.
- No `#[ignore]` and no skipping: the lane is opt-in by *mode*, and the seam tests in A–C run in the default library suite.

### E — Records and registry

- C005's record gains the new test names beside the existing five, and its "the plan's second, dormant load helper" paragraph is left untouched (§6 already corrected it).
- C006's §§10–11 are reconciled by E001's dated correction; this milestone contributes the two new test names and the driver's lane status.
- Both registry rows name the new regressions and stop resting the claim on the driver alone.

## 7. Ordered work packages

### A — The client-driven load test

Acceptance: the six cases pass; the recorded request matches the envelope; no test reads a tracing log.

### B — The shutdown regression

Acceptance: the test fails if `prepare_shutdown` gains any awaited core request, demonstrated once by temporarily adding one to a scratch copy and reverting it.

### C — The disconnect regression

Acceptance: the test fails if `note_client_disconnected` gains a job or scheduler transition, demonstrated the same way.

### D — The driver

Acceptance: `--check` exits 0 on the committed receipt and non-zero on a copy with a broken identity; the lane request is written into the closure record with its command.

### E — Records

Acceptance: C005 and C006 name the new tests; the registry rows and `plans/registry.md`'s closure section agree.

## 8. Failure, cancellation, restart, contention semantics

- A fake that never answers must not hang the suite: every `rx.recv()` is inside a bounded timeout, and the timeout's failure message names the expected command.
- A load error and a client decode error are both visible outcomes; neither may leave the transcript blank, and both tests assert the prior rows survive.

### Correction 1 (2026-12-05) — the conversion failure has no producer

Owner decision of 2026-12-05: correct this section rather than keep a case the type system cannot produce. The superseded sentence, verbatim:

> - A load error and a conversion failure are both visible outcomes; neither may leave the transcript blank, and both tests assert the prior rows survive.

It now reads:

> - A load error and a client decode error are both visible outcomes; neither may leave the transcript blank, and both tests assert the prior rows survive.

In §10 the superseded case, verbatim:

> 3. conversion failure: the unsupported-part wording is the toast and no row is written;

now reads:

> 3. client decode error: the unsupported-part wording is the toast and no row is written;

Why: `crates/codegg-core/src/protocol_conversions.rs::dto_to_message` converts by a serde round-trip between structurally identical part types (`crates/codegg-protocol/src/dto.rs::PartData` and `crates/codegg-core/src/session/message.rs::PartData`), so a typed `CoreResponse::SessionMessages` cannot carry a part the conversion rejects and that error arm is unreachable from the response. The reachable producer of the same user-visible outcome is a client that cannot decode a future saved part: the `unknown variant` detail that `transcript_load_error_message` classifies, driven by `client_error_with_unknown_part_detail_uses_unsupported_transcript_toast`.

This corrects an unreachable producer; it does not relax the evidence. The six cases, the functions they drive and the assertions that prior rows survive are unchanged, and the conversion branch itself is still not claimed as exercised.
- The disconnect test asserts only what the handler owns. The spawned `documents.detach_client` is awaited through a concrete observation (the client's document attachment is gone) rather than a sleep; if no observable seam exists, assert the job and scheduler facts and say so.
- Contention and daemon restart remain outside this milestone; the record must not imply otherwise.

## 9. Compatibility and migration

No wire, storage or config change. The new tests use existing types. `--check` is additive to the driver's CLI; its default remains the live run.

## 10. Required tests

Family/member form:

- `cargo test -p codegg-tui --lib commands::sessions::tests` (A) and `cargo test -p codegg-tui --lib prepare_shutdown` (B);
- `cargo test -p codegg --lib core::daemon::tests` (C);
- `python3 scripts/codegg_run_survives_tui.py --check plans/closure/sessionless-workspace-authority-corrective/receipts/c006-20261204T151715Z-8869/receipt.json` (D), plus the broken-copy run;
- `python3 scripts/check_test_assertion_quality.py` and `python3 scripts/check_test_duplication.py`, because A adds six bodies and C adds one.

## 11. Required verification commands

```bash
cd /Users/davidbowman/projects/codegg/.worktrees/feat-auto-20261128-eff72923
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib commands::sessions::tests
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib prepare_shutdown
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib core::daemon::tests
python3 scripts/codegg_run_survives_tui.py --check plans/closure/sessionless-workspace-authority-corrective/receipts/c006-20261204T151715Z-8869/receipt.json
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
```

Append `echo "EXIT=$?"` or redirect and echo after each command; a piped `tail` hides the exit code.

## 12. Documentation updates

- `architecture/tui.md`: the shutdown contract — a graceful exit cancels TUI-local work and issues no core request — and the load path's two guards. One paragraph each, citing the tests.
- `architecture/core.md`: the disconnect contract — presence and document attachments expire, jobs do not.
- C005 and C006 closure records: the new test names and the driver's lane status.
- `plans/registry.md`: the two rows named in §6 E.

## 13. Acceptance criteria

1. All six load cases pass through `start_load_session_messages` and the emitted command, not through the apply function alone.
2. The recorded request is `CoreRequest::SessionMessagesLoad` with the caller's session id.
3. `prepare_shutdown` issues no core request while a turn is running; the regression fails when one is added (demonstrated, then reverted).
4. `note_client_disconnected` leaves a running durable job running; the regression fails when a transition is added (demonstrated, then reverted).
5. The driver's `--check` passes on the committed receipt and fails on a broken copy.
6. C005 and C006's rows name these tests, and the registry agrees with them.

## 14. Stop conditions

Stop and report rather than improvise if:

- the fake client cannot be installed without widening production visibility, and the `src/lib.rs` home also cannot reach the function — record the seam gap instead of exposing a production setter;
- the daemon test cannot observe job state without a live scheduler, and the cheaper invariant (no scheduler call) has no seam to assert;
- the receipt's own fields contradict the identity equality the `--check` mode asserts — that is a finding about the receipt, not a reason to loosen the check;
- a live two-TUI lane cannot be expressed as a verify mode, which leaves the driver opt-in and must be said in the record;
- the work would need a `#[ignore]`, a narrowed assertion or a raised ceiling to pass.

## 15. Closure evidence required

- The six test names and their exit codes.
- The twice-run demonstration for B and C: failing with the injected defect, passing after the revert.
- The `--check` exit codes on the committed receipt and on the broken copy.
- The old and new C005 and C006 status paragraphs, quoted, if a status word changes.
- A statement of whether the verify lane exists; if not, the command and the gap.

## 16. Handoff notes

The live proof is good and stays. What is missing is the cheap half: nothing in the suite notices if a frontend starts cancelling runs on the way out, and nothing drives the transcript load across its client boundary. Do not re-run the two-TUI driver as a substitute for the seam tests — a receipt records one run, and the regressions are what a future change has to pass.
