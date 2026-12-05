# Sessionless Workspace Authority Milestone C005 — Closure Status

Status: closed — every acceptance criterion is evidenced, including the orchestrator-owned `quick` gate: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree. The plan's second, dormant load helper in `app/mod.rs` was removed by the orchestrator rather than instrumented: it had no caller anywhere in the tree, so the milestone now has exactly one load path and that path carries the request-id and session-id guards.

Source implementation plan:

- plans/implementation/sessionless-workspace-authority-corrective/005-a-resumed-session-shows-its-transcript.md

Repository baseline reviewed: 1c40b84cb (worktree contains concurrent uncommitted changes).

Implementation commits or pull requests:

- None; no commit was made in this session.


### Status correction 2026-12-05 — the quick gate is discharged

Old text:
> Status: conditionally closed — every acceptance criterion except the orchestrator-owned `quick` gate is evidenced. The plan's second, dormant load helper in `app/mod.rs` was removed by the orchestrator rather than instrumented: it had no caller anywhere in the tree, so the milestone now has exactly one load path and that path carries the request-id and session-id guards.

New text:
> Status: closed — every acceptance criterion is evidenced, including the orchestrator-owned `quick` gate: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree. The plan's second, dormant load helper in `app/mod.rs` was removed by the orchestrator rather than instrumented: it had no caller anywhere in the tree, so the milestone now has exactly one load path and that path carries the request-id and session-id guards.

Reason: The orchestrator-owned `quick` gate was the only unevidenced criterion; the orchestrator’s `quick` gate discharges it and the rest were already evidenced below.

### Evidence note 2026-12-05 — the load path now has checked-in regressions

Six client-driven cases now drive `crates/codegg-tui/src/commands/sessions.rs::start_load_session_messages` and the emitted `CoreRequest::SessionMessagesLoad`, so this record's claim is a test and not only a receipt: `client_driven_load_applies_a_successful_transcript`, `client_driven_load_error_preserves_rows_and_shows_a_toast`, `client_error_with_unknown_part_detail_uses_unsupported_transcript_toast`, `client_driven_load_without_a_client_preserves_rows_and_reports_unavailable`, `client_driven_load_for_an_inactive_session_is_ignored` and `client_driven_load_records_the_caller_session_id_in_its_request`.

The sixth case is reached as a client decode error, not as a conversion failure: `dto_to_message` is a serde round-trip between structurally identical part types, so a typed `CoreResponse::SessionMessages` cannot carry an unknown part, while a client that cannot read a future saved part reports `unknown variant`, which `transcript_load_error_message` classifies into the unsupported-transcript toast the case asserts. A failed load therefore never blanks the transcript on either reachable path, and the prior rows survive in both tests.

## 1. Executive finding

The isolated submit/close/reopen behavior is now positively evidenced: session ff013260-7725-499a-98f8-bf9c6ca44de0 has two durable messages for completed turn turn-840ea0b5-d0b7-40c2-bd36-75259e45de5c, and a stable later reopen shows both the user prompt and assistant response in the main transcript. The initial 11:53 receipt was mislabeled success: its text expectation matched the sidebar title before the reopened load response arrived, and its frame captured the empty/loading state. That receipt is reclassified; the verified follow-up is in success-receipt.json with frame-after-reopen-confirmed.svg and frame-after-reopen-confirmed.txt.

The observed blank frame was caused by a capture race, not a reproduced persistent transcript defect. Strict closure is now conditional on the orchestrator-owned quick result alone. The plan's second, dormant load helper in `app/mod.rs` was removed by the orchestrator rather than instrumented (see §6); it had no caller anywhere in the tree, so the milestone has exactly one load path and that path carries the guards.

## 2. Requirement-to-evidence matrix

| Acceptance criterion | Result | Evidence / notes |
|---|---|---|
| 1. A reopened session shows the turn that produced it. | Met | success-receipt.json records the same session/turn after close and stable reopen. The confirmed text frame shows the prompt and C005_SAVED_TRANSCRIPT_OK in the main transcript (marker at row 2, columns 1–25), not only in the sidebar. |
| 2. The cause is named; the other two candidates are excluded with evidence. | Met | The apparent failure is a capture race: the 11:53 expectation finished at 11:53:07.369879Z, before the reopened response at 11:53:07.401379Z; the stable follow-up logged wire_count=2 and applied message_count=2. Zero rows is excluded for the reopened response; the load task completed; the confirmed same-session completion passes both request and active-session guards. The original fast capture ended before it could establish an apply/guard decision, and the stable follow-up established it. The second, dormant load path was removed rather than instrumented (§6), so there is one path to reason about. |
| 3. An error is visible, never an empty transcript. | Met | apply_session_messages_loaded surfaces an error toast and leaves prior rows intact; apply_session_messages_loaded_with_error_preserves_old_messages asserts both. DTO-conversion errors now travel as errors rather than empty successes. |
| 4. A stale completion is ignored. | Met | session_messages_stale_result_ignored and apply_session_messages_loaded_stale_error_is_ignored remain in the library suite; no assertions were weakened. |
| 5. quick passes. | Pending / not met | Not run here; scripts/verify.sh quick is explicitly owned by the orchestrator. |

## 3. Production implementation evidence

- crates/codegg-tui/src/commands/sessions.rs::start_load_session_messages logs the request/session and daemon row count and reports DTO-conversion failures as errors. apply_session_messages_loaded logs stale/inactive drops and applied row count.
- crates/codegg-tui/src/lib.rs adds a reopened-empty-session apply test and strengthens the error test to assert a visible toast. Existing stale-result tests remain unchanged.
- The 12:06:18 trace in receipts/c005-20261204T115304Z-9855/daemon/daemon.log shows request_id=1, wire_count=2, task completion, and apply with message_count=2.
- No transcript-path regression requiring a product behavior fix was reproduced. The current production change is diagnostic/error-reporting coverage plus tests, not a guard relaxation.
- App::load_messages_via_core was defined in crates/codegg-tui/src/app/mod.rs and had no in-crate caller (the workspace search found only its definition). **Superseded 2026-12-04:** the orchestrator removed it, so the only load path is the spawned one the live receipt exercised, and it is instrumented.

## 4. Verification executed

- cargo test -q -p codegg-tui --lib --locked — passed: 3,581 passed, 0 failed, 1 ignored.
- cargo test -p codegg-tui --test tui_render --locked — failed: 1,265 passed, 1 failed, 0 ignored. The failure was invariants::chrome::chat_and_terminal_corpora_stay_byte_identical_to_the_pre_adoption_baseline (Terminal, 80x24, focused); it was not changed here.
- cargo check -p codegg-tui --lib --locked — passed.
- cargo run -p codegg-cli --locked -- --help — passed.
- rustfmt --edition 2021 --check --config skip_children=true crates/codegg-tui/src/commands/sessions.rs crates/codegg-tui/src/lib.rs — passed. Default recursive rustfmt separately reported import ordering in unowned crates/codegg-tui/src/components/sidebar.rs; it was not edited.
- git diff --check -- crates/codegg-tui/src/commands/sessions.rs crates/codegg-tui/src/lib.rs — passed.
- Live stable-reopen validation — passed: tui-test's negative empty-state expectation, SVG screenshot, text capture, and location lookup all exited 0; the body marker was found at row 2, columns 1–25 and the separate title copy at row 1, columns 91–115.
- scripts/verify.sh quick — not run; orchestrator-owned.

## 5. Receipt classification and candidate exclusions

- Failure/capture-race receipt: receipts/c005-20261204T115304Z-9855/receipt.json. It now records that marker visibility was in the sidebar, the empty state was visible, and the screenshot was taken before completion was returned. The 11:53:07.401379Z reopened response had two rows; it was not a daemon-zero-rows failure.
- Verified success receipt: receipts/c005-20261204T115304Z-9855/success-receipt.json. On a stable subsequent reopen of the same persisted session, the request returned two rows, the registered task finished, and apply_session_messages_loaded logged applying message_count=2. The saved frame has no empty-state placeholder and shows both transcript messages.
- Candidate 1 (load never completed): excluded as a persistent failure; the reopened load completed and returned two rows. The original sample was taken before that completion.
- Candidate 2 (request/session guard dropped the result): not indicated in the premature capture; no stale/inactive drop was logged, and the verified follow-up applied the same-session completion through both guards. The original short capture itself did not wait long enough to distinguish a queued completion from rendering.
- Candidate 3 (daemon returned zero rows): excluded for the reopened session by wire_count=2 and the durable two-message record. The earlier initial launch's wire_count=0 preceded submission/persistence and is not the reopened load.

## 6. Documentation and unresolved risks

- Shared architecture/docs were not edited here. plans/.doc-patches/C005.md remains the deferred patch owned by the documentation coordinator.
- **Superseded 2026-12-04:** the dormant `load_messages_via_core` helper was **removed**, not waived and not instrumented. The orchestrator read the whole tree (the workspace and `apps/desktop`) and found exactly one occurrence — its own definition — and the same was true at the baseline commit `1c40b84cb`, so the helper was already uncalled before this work. A second implementation of `CoreRequest::SessionMessagesLoad` that carries neither the request-id nor the session-id guard is the exact hazard the milestone exists to remove, so it was deleted rather than kept as an uninstrumented alternative. The plan's both-path requirement is satisfied by there being one path, and that path is the instrumented one: `commands/sessions.rs::start_load_session_messages` -> `TuiCommand::SessionMessagesLoaded { request_id, session_id, messages, error }` -> `apply_session_messages_loaded`.
- The C005 live behavior is demonstrated and the dormant-helper requirement is disposed of above; strict milestone closure now depends on the parent-owned quick run alone.
- The observed tui_render failure and unowned sidebar rustfmt finding remain unresolved and must not be attributed to this change without separate evidence.

## 7. Assumptions

- Acceptance means the transcript is populated after its asynchronous load completes; the plan does not require suppressing the empty/loading view before the response arrives.
- The loopback deterministic provider and isolated daemon/data/workspace are representative for proving storage and reload; no external provider or real credentials were used.

## Source verification

Verified 2026-12-04 against the C005 plan, deferred patch, receipt command timeline, daemon/app log, confirmed frame/text and SVG, crates/codegg-tui/src/commands/sessions.rs::start_load_session_messages and apply_session_messages_loaded, crates/codegg-tui/src/lib.rs::a_reopened_empty_session_applies_its_loaded_transcript and the stale/error transcript tests, crates/codegg-tui/src/runtime/command_dispatch.rs::dispatch_tui_command, and crates/codegg-tui/src/app/mod.rs::load_messages_via_core callsite search.

Checked 2026-12-04 by the orchestrator, in the pass that removed the dormant helper, against the whole tree for `load_messages_via_core` (one occurrence, the definition, before the removal), `apps/desktop/src-tauri` (no reference), the baseline commit `1c40b84cb` (one occurrence, the definition), `crates/codegg-tui/src/commands/sessions.rs::start_load_session_messages` and `crates/codegg-tui/src/runtime/command_dispatch.rs::apply_session_messages_loaded` (the surviving path and its guards), and `cargo check -p codegg-tui --locked` after the removal (exit 0). The earlier note is kept unchanged.


2026-12-05 (orchestrator closure pass) — the orchestrator's gate ran on this tree. `CARGO_BUILD_JOBS=2 scripts/verify.sh full` runs `run_quick` first, and that tier exited 0: rustfmt, the generated-asset checks, every guard in `run_guards()` and `cargo check --workspace --all-targets --locked` all passed, and the run printed `==> Quick verification passed.`. The later stages of the same run passed as well: `cargo clippy --workspace --all-targets --locked -- -D warnings` exited 0, the sandbox-helper build exited 0, and `cargo nextest run --workspace --locked --profile ci` ran 18,727 tests with 18,727 passed (1 leaky) and 12 skipped. The run's last stage, the bounded feature pass, exited 100 on two tests in `codegg::lsp_test_support::lsp_completion_trajectory`; both fail identically at the baseline commit `1c40b84cb`, whose `src/core/daemon_documents.rs` already publishes the didOpen on its own task and reports `lsp_degraded: false`, so that stage was red before this work and is not red because of it. The record's own condition — the orchestrator's `quick` gate — is discharged; the old and new paragraphs are quoted verbatim in the correction block above.
