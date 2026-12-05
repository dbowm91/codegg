# Sessionless Workspace Authority Milestone C006 — Closure Status

Status: closed — every acceptance criterion below is evidenced by the end-to-end receipt, and both items this record did not itself satisfy are now discharged. The orchestrator’s `quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree, and the same run’s workspace sweep under the nextest `ci` profile passed 18,727 of 18,727 tests. The `plans/registry.md` row this record names as stale is updated in the same pass (§12).

Source implementation plan:

- `plans/implementation/sessionless-workspace-authority-corrective/006-proof-that-a-run-survives-the-tui.md`

Source subsystem roadmap:

- `plans/subsystems/sessionless-workspace-authority-corrective-addendum.md#7-milestones` (C006)

Repository baseline reviewed: `1c40b84cb1bfc1a881fc38324830e05c6ec455b9` (HEAD; the worktree contains unrelated pre-existing changes).

Implementation commits or pull requests:

- None. No production behavior changed; the proof-driver changes are uncommitted and test-harness-only.


### Status correction 2026-12-05 — the quick gate and the registry row are both discharged

Old text:
> Status: conditionally closed — every acceptance criterion below is evidenced by the end-to-end receipt, but closure is conditional on two items this record does not itself satisfy: repository-wide `scripts/verify.sh quick` and `cargo test` were not run, and `plans/registry.md` still describes C006 as blocked (§12).

New text:
> Status: closed — every acceptance criterion below is evidenced by the end-to-end receipt, and both items this record did not itself satisfy are now discharged. The orchestrator’s `quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree, and the same run’s workspace sweep under the nextest `ci` profile passed 18,727 of 18,727 tests. The `plans/registry.md` row this record names as stale is updated in the same pass (§12).

Reason: Both items this record did not itself satisfy are now discharged: the orchestrator’s `quick` gate covers the repository-wide `scripts/verify.sh quick` tier and the workspace test sweep, and this pass updates the `plans/registry.md` row it names.

### Status correction 2026-12-05 — the repository gate and reconciliation are discharged

Old text:
> No unresolved C006 behavior finding. Two closure conditions remain open, and neither is a behaviour finding: the repository-wide gate (`scripts/verify.sh quick`, `cargo test`) was not run because the task explicitly excluded it, and `plans/registry.md` still names C006 as blocked (§12). Only the end-to-end receipt, AST validation, isolated CLI build, and config validation are claimed here.
>
> C006's proof gate is satisfied; this record records the capability as **conditionally closed**, the condition being the repository-wide gate and the registry reconciliation that it does not own (§12). No sibling milestone or downstream dependency status is changed by this record.

New text:
> Status: closed — every acceptance criterion below is evidenced by the end-to-end receipt, and both items this record did not itself satisfy are now discharged. The orchestrator’s `quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree, and the same run’s workspace sweep under the nextest `ci` profile passed 18,727 of 18,727 tests. The `plans/registry.md` row this record names as stale is updated in the same pass (§12).

Reason: `plans/closure/sessionless-workspace-authority-corrective/006-status.md` §4 records `scripts/verify.sh::run_quick` and the workspace sweep; `src/agent/loop.rs::capture_assistant_message` supports the durable transcript evidence.

### Evidence note 2026-12-05 — the survival claim now has checked-in regressions

Two tests make this record's claim a regression rather than only a receipt. `crates/codegg-tui/src/lib.rs::prepare_shutdown_does_not_issue_core_requests_for_a_running_turn` asserts that a running turn makes `App::prepare_shutdown` emit no core request, and `src/core/daemon.rs::a_client_disconnect_leaves_a_running_job_running` asserts that `CoreDaemon::note_client_disconnected` leaves a running durable job running. Each was demonstrated able to fail by temporarily injecting the forbidden transition, then reverted.

`scripts/codegg_run_survives_tui.py --check` now verifies the recorded receipt's identities — it exits 0 on `receipts/c006-20261204T151715Z-8869/receipt.json` and non-zero on a copy with one altered `turn_id` — and `scripts/verify.sh` gained an opt-in `run-survival` mode that runs the driver. That mode is deliberately outside `quick`, `full`, `scoped` and CI, because it needs a live daemon.

## 1. Executive finding

C006's proof gate is met on its end-to-end receipt: the final isolated receipt proves that an accepted turn survives graceful TUI exit and that reopening the same session reattaches to the same turn. The `TurnAdmissionReceipt` is `accepted` before close, `completed` while closed, and `completed` after reopen, with the same session, submission, and turn identities. The closed-phase database snapshot contains a durable assistant-message row with all three markers, and the after-reopen frame shows those markers in the same session.

The final receipt is `plans/closure/sessionless-workspace-authority-corrective/receipts/c006-20261204T151715Z-8869/receipt.json`. The earlier reattach failure was a harness argument collision, not a product cancellation defect: CodeGG's app-level `--session <UUID>` had been parsed as tui-test's global `--session`. The driver now places app arguments after an explicit `--` and verifies the launched terminal name. The capture now completes the deterministic response after verified TUI exit and before reopening, so the response-boundary transcript row is durable while the UI is closed. No keep-alive or production workaround was added.

**What `conditionally closed` means here.** The milestone's own acceptance criteria are met by the receipt and by nothing else. This record does not claim the tree is green: §4 states that `scripts/verify.sh` and `cargo test` were not run, and §12 states that `plans/registry.md` still names C006 as blocked. The status may move to `closed` when the orchestrator runs the repository-wide gate and the registry rows are reconciled to receipt `c006-20261204T151715Z-8869`.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Accepted turn is visible and durable before close. | `frame-before-close.txt`; `turn-before-close.json`. | Met | The frame shows `C006_BEFORE_CLOSE`; the receipt is `accepted`. |
| Graceful close is verified before closed-phase release. | `close-observation.json`; `commands.jsonl`; `provider-events.jsonl`. | Met | The second-press hint is visible, the confirm and exit wait succeed, and process exit is observed before the closed marker is released. |
| The run makes progress while the TUI is closed, with durable evidence. | `turn-while-closed.json`; `transcript-while-closed.json`; `provider-events.jsonl`. | Met | The same receipt is `completed` while closed; a durable `message` row contains `C006_BEFORE_CLOSE`, `C006_DURING_CLOSE`, and `C006_COMPLETE`. The deterministic response was allowed to complete in this interval under implementation-plan §8. |
| The same accepted turn is observed after reopening. | `identity.json`; `turn-after-reopen.json`; `reattach-observation.json`; `frame-after-reopen.txt`. | Met | Session `867b80a2-6411-4b90-8444-78076ec34601`, submission `a1a77061-2786-4fbc-96eb-6cf5f252a49e`, and turn `turn-3ff7be74-510d-424b-bcb4-fe6140e439ba` match throughout; the reattached frame shows all markers. |
| The detach path is named. | `receipt.json::detach_path`. | Met | `crates/codegg-tui/src/runtime/event_loop.rs::run_event_loop -> crates/codegg-tui/src/app/mod.rs::App::prepare_shutdown -> src/core/transport/daemon_socket.rs::handle_client -> src/core/daemon.rs::CoreDaemon::note_client_disconnected`. `InteractiveProcessDetach` is not this run-detach mechanism. |
| Repeatable isolated driver and durable receipt are stored. | `scripts/codegg_run_survives_tui.py`; final receipt directory. | Met | Fresh receipt-scoped daemon/data/workspace roots, isolated HOME/XDG/TMP, and a loopback-only deterministic provider. |
| If the property fails, record a defect and owner. | Final receipt and harness-change record. | Not applicable | No product cancellation defect was found. The prior false-negative harness cause and correction are recorded in the receipt. |

## 3. Production implementation evidence

- No production implementation change was made.
- `scripts/codegg_run_survives_tui.py::_run_tui` now separates tui-test globals from CodeGG app arguments with `--` and validates the requested tui-test terminal name. The driver captures durable closed-phase markers before launching the second TUI and waits for the reattached frame to show them.
- `src/agent/loop.rs::capture_assistant_message` records the assistant text at the provider-response boundary; the receipt's closed-phase message row therefore records a completed response, not an unpersisted provider delta.

## 4. Verification executed

### Commands run

- `tui-test agent-context` — exit 0 (confirmed that tui-test's default `run` returns after spawn; `ready: false` is not an exit or readiness verdict).
- `python3 -m ast scripts/codegg_run_survives_tui.py` — exit 0.
- `python3 scripts/codegg_run_survives_tui.py` — exit 1 on the earlier inconclusive attempt, receipt `c006-20261204T150824Z-12867`; the reattach argument collision was corrected, but the closed-phase transcript row was not yet durable.
- `python3 -m ast scripts/codegg_run_survives_tui.py >/dev/null` — exit 0 on the final verification.
- `python3 scripts/codegg_run_survives_tui.py` — exit 0 on the final verification; receipt `c006-20261204T151715Z-8869`, verdict "the run survived", no failures.

The proof driver's final receipt records `cargo build --locked -p codegg-cli` — exit 0 — and this isolated config validation — exit 0:

`/Users/davidbowman/projects/codegg/.worktrees/feat-auto-20261128-eff72923/target/debug/codegg validate --config /Users/davidbowman/projects/codegg/.worktrees/feat-auto-20261128-eff72923/plans/closure/sessionless-workspace-authority-corrective/receipts/c006-20261204T151715Z-8869/workspace/.codegg/codegg.jsonc`.

`python3 scripts/codegg_run_survives_tui.py` also exited 0 for an intermediate receipt, `c006-20261204T151454Z-55907`; that attempt was not accepted as closure evidence because its first after-reopen frame preceded marker visibility. The final receipt corrects and verifies that capture ordering.

`scripts/verify.sh` and `cargo test` were not run, as explicitly excluded from this task. The implementation plan requires no new unit tests; its operational proof is the receipt. No claim is made that repository-wide quick verification passed.

## 5. Invariant review

- A graceful TUI detach is not a run cancellation: the daemon-owned turn reaches `completed` after the TUI process exits.
- The before-close, closed-phase, and after-reopen records retain one session, submission, and turn identity.
- The close handshake verifies the visible second-press Ctrl+C hint and observed process exit before releasing the provider's closed-phase marker.
- Each proof run uses isolated daemon/data/workspace roots, isolated HOME/XDG/TMP, and a loopback-only provider. No live daemon state or external provider was used.
- No production code, keep-alive, or workaround was added.

## 6. Failure and recovery review

The final receipt captures completion during the closed interval and a durable transcript row before reattachment. The reopened TUI reports the same session and shows the retained markers; its observation is recorded in `reattach-observation.json` and `frame-after-reopen.txt`. The earlier missing second terminal was caused by the argument collision documented above. A prior capture-order miss was resolved by waiting for transcript markers before capturing the final after-reopen frame.

C006 does not test daemon restart, scheduler restart, or contention; those are not required by this operational proof. No product failure or recovery defect remains open for C006.

## 7. Migration and compatibility review

None. No schema, protocol, configuration, or production behavior changed.

## 8. Security review

The proof used fresh isolated state roots and a loopback-only deterministic provider, with no external credentials or live daemon. No security-sensitive production path changed.

## 9. Documentation and operations

- `architecture/tui.md` and `docs/tui.md` were not changed; shared-document edits are outside this task's ownership.
- `plans/.doc-patches/C006.md` now contains proposed architecture and user-facing wording supported by this receipt.
- The proof remains explicitly invoked and is not wired into `quick`.

## 10. Unresolved findings

No unresolved C006 behavior finding. Two closure conditions remain open, and neither is a behaviour finding: the repository-wide gate (`scripts/verify.sh quick`, `cargo test`) was not run because the task explicitly excluded it, and `plans/registry.md` still names C006 as blocked (§12). Only the end-to-end receipt, AST validation, isolated CLI build, and config validation are claimed here.

## 11. Roadmap disposition

C006's proof gate is satisfied; this record records the capability as **conditionally closed**, the condition being the repository-wide gate and the registry reconciliation that it does not own (§12). No sibling milestone or downstream dependency status is changed by this record.

## 12. Registry updates

No registry or subsystem-roadmap edit was made because those paths are outside this worker's ownership. The active subsystem summary and C006 row in `plans/registry.md` still describe C006 as blocked, while the roadmap's C006 row remains `ready`. The owning coordinator must reconcile those stale statuses with this positive receipt; no downstream status transition is made here. Until that reconciliation happens this record stays `conditionally closed` and not `closed`: `closed` would claim every criterion, including the repository-wide gate that §4 records as not run.

## Source verification

Verified 2026-12-04 against the C006 implementation plan and subsystem roadmap, `scripts/codegg_run_survives_tui.py`, final receipt `c006-20261204T151715Z-8869` and its identity, turn, transcript, close, reattach, frame, provider, and command artifacts, `src/agent/loop.rs::capture_assistant_message`, the relevant existing text in `architecture/tui.md` and `docs/tui.md`, and the current C006 registry entries.

2026-12-04 (evidence/status pass) — the status word was corrected from `closed` to `conditionally closed`. The body's own §4 records that `scripts/verify.sh` and `cargo test` were not run and §12 records that `plans/registry.md` still names C006 as blocked, so `closed` (every criterion met) was unsupportable; the end-to-end receipt `c006-20261204T151715Z-8869` remains the evidence it was. No receipt artifact was re-read in this pass and no command was re-run; §4's recorded exits stand as the record's own history.


2026-12-05 (orchestrator closure pass) — the orchestrator's gate ran on this tree. `CARGO_BUILD_JOBS=2 scripts/verify.sh full` runs `run_quick` first, and that tier exited 0: rustfmt, the generated-asset checks, every guard in `run_guards()` and `cargo check --workspace --all-targets --locked` all passed, and the run printed `==> Quick verification passed.`. The later stages of the same run passed as well: `cargo clippy --workspace --all-targets --locked -- -D warnings` exited 0, the sandbox-helper build exited 0, and `cargo nextest run --workspace --locked --profile ci` ran 18,727 tests with 18,727 passed (1 leaky) and 12 skipped. The run's last stage, the bounded feature pass, exited 100 on two tests in `codegg::lsp_test_support::lsp_completion_trajectory`; both fail identically at the baseline commit `1c40b84cb`, whose `src/core/daemon_documents.rs` already publishes the didOpen on its own task and reports `lsp_degraded: false`, so that stage was red before this work and is not red because of it. The record's own condition — the orchestrator's `quick` gate — is discharged; the old and new paragraphs are quoted verbatim in the correction block above.
