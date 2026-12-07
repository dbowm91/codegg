# Closure Evidence Completion E007 — Run Survival and Transcript Guards Closure Status

Status: closed — the shutdown, disconnect and driver criteria are met, and each regression was demonstrated by injection and reverted. Criterion 1 is met under the plan's §8 as amended on 2026-12-05: five of the plan's six transcript load cases are literal, and the sixth outcome is measured through its only reachable producer, the client decode error, which the owner's decision named in place of the conversion failure the plan originally asked for. The former condition and its discharge are recorded in §5 and Correction 1.

Source implementation plan: `plans/implementation/closure-evidence-completion-corrective/007-run-survival-and-transcript-guards.md`
Source subsystem roadmap: `plans/subsystems/closure-evidence-completion-corrective-addendum.md#7-milestones`
Repository baseline: `612a575c1` (branch `feat/auto-20261128-eff72923`). Uncommitted worktree state.

## 1. Result

C005's and C006's claims are regressions rather than receipts.

The transcript load now has six client-driven cases. Each drives `crates/codegg-tui/src/commands/sessions.rs::start_load_session_messages` and the emitted `CoreRequest::SessionMessagesLoad`, then applies the completion through the same function the frontend uses — not through the apply function alone — and each asserts that pre-existing rows survive.

`crates/codegg-tui/src/lib.rs::prepare_shutdown_does_not_issue_core_requests_for_a_running_turn` asserts that a running turn makes `App::prepare_shutdown` emit no core request. `src/core/daemon.rs::a_client_disconnect_leaves_a_running_job_running` asserts that `CoreDaemon::note_client_disconnected` leaves a running durable job running. Both were demonstrated able to fail by temporarily injecting the forbidden transition, then reverted.

## 2. Acceptance criteria

| Criterion | Result | Evidence |
|---|---|---|
| 1. All six load cases pass through `start_load_session_messages` and the emitted command | Met — five of the plan's cases are literal and the sixth is measured through its only reachable producer, a client decode error, which the plan's §8 now names (amended 2026-12-05); see Correction 1 | the six `commands::sessions::tests::client_driven_*` and `client_error_with_unknown_part_detail_*` tests |
| 2. The recorded request is `CoreRequest::SessionMessagesLoad` with the caller's session id | Met | `client_driven_load_records_the_caller_session_id_in_its_request` asserts the variant and the id |
| 3. `prepare_shutdown` issues no core request while a turn is running, demonstrated by injection | Met | `prepare_shutdown_does_not_issue_core_requests_for_a_running_turn`; §4 |
| 4. `note_client_disconnected` leaves a running durable job running, demonstrated by injection | Met | `a_client_disconnect_leaves_a_running_job_running`; §4 |
| 5. The driver's `--check` passes on the committed receipt and fails on a broken copy | Met | §3 |
| 6. C005 and C006's rows name these tests, and the registry agrees | Met | `plans/closure/sessionless-workspace-authority-corrective/005-status.md` and `006-status.md` each carry the dated evidence note, and `plans/registry.md`'s C005 and C006 rows name `prepare_shutdown_does_not_issue_core_requests_for_a_running_turn` and `a_client_disconnect_leaves_a_running_job_running`; §6 |

## 3. Commands and results

All Cargo commands used `CARGO_BUILD_JOBS=2` and `--locked` and were run on this tree.

| Command | Result |
|---|---|
| `cargo test -p codegg-tui --lib commands::sessions::tests` | exit 0; the module's 19 tests passed, the six cases among them |
| `cargo test -p codegg-tui --lib prepare_shutdown` | exit 0; 3 tests passed |
| `cargo test -p codegg --lib core::daemon::tests` | exit 0; 45 tests passed |
| `python3 scripts/codegg_run_survives_tui.py --check plans/closure/sessionless-workspace-authority-corrective/receipts/c006-20261204T151715Z-8869/receipt.json` | exit 0 |
| the same command on a copy with one altered `turn_id` | exit 1, as designed |

`scripts/verify.sh` gained an opt-in `run-survival` mode that runs `scripts/codegg_run_survives_tui.py`; it is deliberately absent from `quick`, `full`, `scoped` and CI, so a live daemon is never a repository gate. `--check` is additive to the driver's CLI and its default remains the live run.

## 4. The demonstrations

- **Shutdown.** Temporarily adding an awaited `TurnCancel` to `App::prepare_shutdown` made `prepare_shutdown_does_not_issue_core_requests_for_a_running_turn` fail with the forbidden envelope named. The injection was reverted; the diff of the revert matched the pre-injection state, and the test passed again.
- **Disconnect.** Temporarily adding a cancellation to `CoreDaemon::note_client_disconnected` made `a_client_disconnect_leaves_a_running_job_running` fail. Reverted, and the 45-test daemon module passed again.

Neither regression asserts on a tracing log, and every `rx.recv()` is inside a bounded timeout whose failure message names the expected command.

## 5. The condition: the conversion-failure case has no producer

The plan's §8 asks for "a load error and a conversion failure" as two visible outcomes. The conversion half cannot be produced through the client boundary:

- `crates/codegg-tui/src/commands/sessions.rs::dto_to_message` converts by a serde round-trip, and `crates/codegg-protocol/src/projection/dto.rs::PartData` is structurally identical to the domain `PartData`. A typed `CoreResponse::SessionMessages` therefore cannot carry a part the conversion rejects, so the conversion's error arm is unreachable from that response.
- The reachable producer of the same user-visible outcome is a client that cannot decode a future saved part. That is the `unknown variant` detail `transcript_load_error_message` classifies into the unsupported-transcript toast, and `client_error_with_unknown_part_detail_uses_unsupported_transcript_toast` drives it through `start_load_session_messages` and asserts both the toast and that the prior rows survive.

The condition is a plan-wording condition, not missing evidence: closing it needs the plan's §8 sentence to name the client-decode producer instead of a conversion failure. This record does not re-word the plan and does not claim the conversion branch was exercised.

2026-12-05: the owner chose that amendment (E011's branch (i)). The plan's §8 now carries Correction 1 quoting the superseded sentences and §2's criterion 1 row reads Met; the amendment and its quotes are recorded in Correction 1 at the end of this record. The conversion branch itself is still not claimed as exercised.

### Correction 2 (2026-12-05) — E007's two source attributions

The §5 sentence carried, verbatim:

> `crates/codegg-tui/src/commands/sessions.rs::dto_to_message` converts by a serde round-trip, and `crates/codegg-protocol/src/projection/dto.rs::PartData` is structurally identical to the domain `PartData`.

For `dto_to_message`, the corrected attribution is:

> The conversion is defined at `crates/codegg-core/src/protocol_conversions.rs::dto_to_message`; `crates/codegg-tui/src/commands/sessions.rs` calls `dtos_to_messages`.

For `PartData`, the corrected attribution is:

> `crates/codegg-protocol/src/dto.rs::PartData` is structurally identical to the domain `PartData`.

`crates/codegg-protocol/src/projection/dto.rs` does not define `PartData`; this citation correction changes no conversion claim or criterion result.

## 6. Records updated

- `plans/closure/sessionless-workspace-authority-corrective/005-status.md` gained a dated evidence note naming the six cases and stating which producer the sixth uses.
- `plans/closure/sessionless-workspace-authority-corrective/006-status.md` gained its dated evidence note, and `plans/registry.md`'s C005 and C006 rows name the same tests. This record read all three back from disk before flipping criterion 6 from Pending to Met.

## 7. What this record does not claim

- No live lane was run for the load cases: they are unit-level and drive the real functions with scripted clients.
- `prepare_shutdown`'s test asserts only about core requests; the daemon-side detach that follows is C006's own receipt.
- Contention and daemon restart remain outside this milestone, as the plan requires.

### Correction 1 (2026-12-05) — the owner amended the plan, so criterion 1 is met

The two branches E011's work package C recorded, verbatim: **(i)** amend `007-run-survival-and-transcript-guards.md` §8 with a dated correction naming the client-decode producer, so the criterion can be read as met; **(ii)** leave the plan and keep the record's "not met as worded". The owner chose (i) on 2026-12-05; (ii) is recorded as **not chosen**.

`plans/implementation/closure-evidence-completion-corrective/007-run-survival-and-transcript-guards.md` §8 carried, verbatim:

> - A load error and a conversion failure are both visible outcomes; neither may leave the transcript blank, and both tests assert the prior rows survive.

It now reads:

> - A load error and a client decode error are both visible outcomes; neither may leave the transcript blank, and both tests assert the prior rows survive.

§10's case 3 carried, verbatim:

> 3. conversion failure: the unsupported-part wording is the toast and no row is written;

and now reads:

> 3. client decode error: the unsupported-part wording is the toast and no row is written;

The plan's own `### Correction 1` under §8 records why the superseded wording named an unreachable producer — the conversion is a serde round-trip between structurally identical part types — and names the producer the new wording names. This block records the decision and its consequence here: §2's criterion 1 row reads Met and cites the amendment, the header's status line reads `closed`, §5's condition paragraph points here, and `plans/registry.md`'s E007 row carries the same word. No test, no evidence and no other plan sentence changed, and the conversion branch itself is still not claimed as exercised.

## Source verification

Verified 2026-12-05 against `crates/codegg-tui/src/commands/sessions.rs` (`start_load_session_messages`, `transcript_load_error_message`, `dto_to_message`), `crates/codegg-tui/src/lib.rs::prepare_shutdown_does_not_issue_core_requests_for_a_running_turn`, `src/core/daemon.rs::note_client_disconnected` and `a_client_disconnect_leaves_a_running_job_running`, `crates/codegg-protocol/src/projection/dto.rs::PartData`, `scripts/codegg_run_survives_tui.py`, and the `run-survival` dispatch in `scripts/verify.sh`. The command results in §3 were run on this tree. 2026-12-05 (citation re-check): re-read the definition `crates/codegg-core/src/protocol_conversions.rs::dto_to_message`, confirmed `crates/codegg-tui/src/commands/sessions.rs` calls `dtos_to_messages`, re-read `crates/codegg-protocol/src/dto.rs::PartData`, and confirmed `crates/codegg-protocol/src/projection/dto.rs` contains no `PartData` definition.

### Citation correction (2026-12-07)

§5's two citations do not resolve to the symbols they name. Quoted, then
corrected:

> `crates/codegg-tui/src/commands/sessions.rs::dto_to_message` converts by a serde round-trip, and `crates/codegg-protocol/src/projection/dto.rs::PartData` is structurally identical to the domain `PartData`.

`dto_to_message` is defined in
`crates/codegg-core/src/protocol_conversions.rs::dto_to_message`; the TUI's
`crates/codegg-tui/src/commands/sessions.rs` calls it through
`dtos_to_messages`. The protocol `PartData` is defined in
`crates/codegg-protocol/src/dto.rs::PartData`, and
`crates/codegg-protocol/src/projection/dto.rs` contains no `PartData`
definition at all.

The argument is unmoved: the conversion is a serde round-trip between
structurally identical part types, so its error arm is unreachable from
`CoreResponse::SessionMessages`. Only the paths are corrected; no conclusion,
criterion or status in this record changes.
