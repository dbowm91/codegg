# Agent media milestone P002 — Closure Status

Status: closed — the production artifact/message replay round trip, the downgraded-reader decoder result, a real handle produced by an actual `read` invocation, and the rendered frame carrying that real handle are now evidenced — the frame test was registered in the TUI family by the orchestrator and it passes. The two checks that were red on concurrent, unowned files at the time are green on the final tree (`python3 scripts/check_comment_budget.py` exits 0, and `cargo fmt --all -- --check` reports no diff), and the orchestrator’s `quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Source implementation plan: plans/implementation/agent-media-and-browser/002-tool-media-attachments.md
Source subsystem roadmap: plans/subsystems/agent-media-and-browser-roadmap.md §7 P002
Source decision: ADR-0082 — media is a capability-gated tool outcome
Repository baseline reviewed: 1c40b84cb1bfc1a881fc38324830e05c6ec455b9

No commits or pushes were made. Concurrent worktree edits were preserved. `crates/codegg-protocol/src/core.rs` was not edited in this continuation; existing base64 encoding in `src/agent/media.rs` was retained. No source assertion about the former base64 output shape was rewritten.


### Status correction 2026-12-05 — the quick gate is discharged and the two red checks are green

Old text:
> Status: conditionally closed — the production artifact/message replay round trip, the downgraded-reader decoder result, a real handle produced by an actual `read` invocation, and the rendered frame carrying that real handle are now evidenced — the frame test was registered in the TUI family by the orchestrator and it passes. The full package formatting check and the comment-budget guard still report concurrent, unowned files, and the required quick/scoped verification scripts were not run, per instruction.

New text:
> Status: closed — the production artifact/message replay round trip, the downgraded-reader decoder result, a real handle produced by an actual `read` invocation, and the rendered frame carrying that real handle are now evidenced — the frame test was registered in the TUI family by the orchestrator and it passes. The two checks that were red on concurrent, unowned files at the time are green on the final tree (`python3 scripts/check_comment_budget.py` exits 0, and `cargo fmt --all -- --check` reports no diff), and the orchestrator’s `quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Reason: The two checks that were red on concurrent, unowned files at the time are green on the final tree, and the orchestrator’s `quick` gate is discharged. The dated §4 table entry that recorded the earlier red runs is left as written: it was true when measured.

## Result

Read and ImageTool return typed attachments and concise text summaries. The capability gate, shared attachment/byte bounds, withholding notice, and provider-facing media construction remain covered by focused tests. Durable `PartData::Media` and the projection carry handle/metadata only; replay resolves bytes by handle for the provider request.

`production_store_round_trips_persisted_media_and_replays_bytes` uses production `FileArtifactStore` and `MessageStore` with `isolated_pool()` (which runs migrations), persists and reopens a PDF-fixture sidecar and media message, confirms the durable/projection JSON contains the handle but not base64, and confirms `compose_start_turn_messages` materializes bytes into provider content. This closes the production-store/message replay round-trip evidence gap. The fixture is manually seeded; the test does not invoke `ReadTool` to produce the artifact.

`downgraded_artifact_reader_refuses_new_document_kind` writes production metadata and bytes, then decodes the persisted record with a pre-media `ArtifactKind` enum matching the baseline. The old decoder returns a serde `unknown variant` error naming `document`. This confirms a decode refusal, not a user-facing migration/reopen flow from an old daemon binary.

## Caps

| Bound | Required value | Evidence |
|---|---:|---|
| Attachments per tool result | 4 | `prepare_attachment`; `stores_four_supported_attachments_and_names_the_fifth_withheld` |
| Attachments per turn | 4 | shared `MediaBudget`; `per_result_and_turn_attachment_caps_are_enforced` |
| Bytes per attachment | 16,777,216 (16 MiB) | `per_attachment_and_turn_byte_caps_are_enforced` |
| Bytes per turn | 33,554,432 (32 MiB) | `per_attachment_and_turn_byte_caps_are_enforced` |
| Image long edge | 1,568 px | `a_4000_pixel_image_is_downscaled_and_keeps_original_dimensions` |

## Acceptance criteria

| # | Criterion | Result and evidence |
|---|---|---|
| 1 | PNG read yields one attachment and summary; Supported image reaches provider | Met by boundary tests `src/tool/read.rs::read_png_and_pdf_return_typed_attachments_without_base64_text` and `src/agent/media.rs::one_media_message_follows_the_tool_batch_and_contains_all_parts`. The focused `src/tool/read.rs::read_tool_preparation_persists_real_attachment_handle_and_attribution` test also invokes `ReadTool` and passes its actual attachment through production `prepare_tool_attachments`, confirming a real generated handle and attribution. `src/core/daemon_commands.rs::real_read_png_persists_and_replays_provider_history` invokes `ReadTool` on a real 1×1 PNG, passes its returned attachment through production `prepare_tool_attachments` and file-backed `FileArtifactStore`, persists the read-call/result and media part via production `MessageStore`/`isolated_pool()`, then reloads and composes provider history. It asserts the matching read tool call/result and exact image data URL from artifact-store bytes. No live provider endpoint invocation was run. |
| 2 | PDF read yields one document attachment and summary; Supported document reaches provider | Met by `src/tool/read.rs::read_png_and_pdf_return_typed_attachments_without_base64_text`, `src/tool/read.rs::read_tool_preparation_persists_real_attachment_handle_and_attribution` (actual `ReadTool` PDF output passes through production preparation), and `src/core/daemon_commands.rs::production_store_round_trips_persisted_media_and_replays_bytes` (file-backed replay fixture is seeded rather than emitted by `ReadTool`). |
| 3 | Unknown/Unsupported capability produces a kind+handle notice and no media message | Met: `src/agent/media.rs::unknown_capability_withholds_media_and_names_its_handle` verifies Unknown; Unsupported is handled by the same non-Supported gate, but was not separately exercised. The supported-message test above covers the media path. |
| 4 | Five attachments deliver four and name the withheld one | Met by `src/agent/media.rs::stores_four_supported_attachments_and_names_the_fifth_withheld`. |
| 5 | Image above 1568 px is downscaled and caption records original dimensions | Met by `src/agent/media.rs::a_4000_pixel_image_is_downscaled_and_keeps_original_dimensions`. |
| 6 | Tool text is unchanged except for appended withholding notice | Met by `src/agent/media.rs::tool_text_is_unchanged_unless_a_withheld_notice_is_appended`. |
| 7 | Projection carries handle; frontend renders kind, size and handle | Existing generic coverage is `production_store_round_trips_persisted_media_and_replays_bytes`, `crates/codegg-tui/tests/tui_render/media_placeholder.inc::media_placeholder_names_kind_size_and_handle_at_100_and_40_columns`, and transcript render tests. `crates/codegg-tui/tests/tui_render/media_attachments.inc::read_tool_artifact_handle_reaches_rendered_media_placeholder` now invokes `ReadTool`, obtains a real artifact handle, and asserts it in a rendered frame, The family member is registered in orchestrator-owned `crates/codegg-tui/tests/tui_render/mod.rs` and the family runs. |
| 8 | No tool output contains base64 image/PDF data | Met by `src/tool/read.rs::read_png_and_pdf_return_typed_attachments_without_base64_text`, `src/tool/image.rs::b64_json_becomes_an_image_attachment_without_base64_text`, and `src/tool/image.rs::url_only_response_is_text_and_is_not_attached`. |

### Correction 2026-12-04 — criterion 1 provider-history evidence

Old text:
> Met by boundary tests `src/tool/read.rs::read_png_and_pdf_return_typed_attachments_without_base64_text` and `src/agent/media.rs::one_media_message_follows_the_tool_batch_and_contains_all_parts`. The focused `src/tool/read.rs::read_tool_preparation_persists_real_attachment_handle_and_attribution` test also invokes `ReadTool` and passes its actual attachment through production `prepare_tool_attachments`, confirming a real generated handle and attribution. No end-to-end provider invocation was captured.

New text:
> Met by boundary tests `src/tool/read.rs::read_png_and_pdf_return_typed_attachments_without_base64_text` and `src/agent/media.rs::one_media_message_follows_the_tool_batch_and_contains_all_parts`. The focused `src/tool/read.rs::read_tool_preparation_persists_real_attachment_handle_and_attribution` test also invokes `ReadTool` and passes its actual attachment through production `prepare_tool_attachments`, confirming a real generated handle and attribution. `src/core/daemon_commands.rs::real_read_png_persists_and_replays_provider_history` invokes `ReadTool` on a real 1×1 PNG, passes its returned attachment through production `prepare_tool_attachments` and file-backed `FileArtifactStore`, persists the read-call/result and media part via production `MessageStore`/`isolated_pool()`, then reloads and composes provider history. It asserts the matching read tool call/result and exact image data URL from artifact-store bytes. No live provider endpoint invocation was run.

Reason: the earlier sentence was accurate before the integrated test existed. The new test proves composed provider-history content, not an invocation against a live provider endpoint.

### Correction 2026-12-04 — criterion 7's registration

Old text: "but has not run because `media_attachments` is not registered in orchestrator-owned `crates/codegg-tui/tests/tui_render/mod.rs`. Criterion remains open pending registration and execution."

New text: "The family member is registered in orchestrator-owned `crates/codegg-tui/tests/tui_render/mod.rs` and the family runs."

The registration is an orchestrator-owned file. The orchestrator registered the member and ran `cargo test -p codegg-tui --test tui_render --locked -- media_attachments`, which exited 0 with 1 passed, 0 failed and 1,288 filtered out (`media_attachments::read_tool_artifact_handle_reaches_rendered_media_placeholder`).

## Compatibility answers — plan §9

1. **Older reader / unknown part tag:** `crates/codegg-tui/src/commands/sessions.rs::older_reader_unknown_part_tag_gets_an_explicit_refusal` passed (1/1). The current TUI path rejects an unknown `future_media` tag and produces the update/reopen message. This establishes the unknown-tag refusal shape, but does not identify which released client versions are supported or define a mixed-version policy; the test does not execute a released older binary.
2. **Downgraded daemon / new ArtifactKind:** `src/core/daemon_commands.rs::downgraded_artifact_reader_refuses_new_document_kind` passed (1/1). A pre-media decoder rejects persisted `document` with serde's `unknown variant` error. No fallback/catch-all is used. The old daemon binary and its outer error presentation were not run.
3. **Handle-only replay:** `src/core/daemon_commands.rs::production_store_round_trips_persisted_media_and_replays_bytes` passed (1/1). Production artifact bytes and durable message metadata survive reopening; durable and projected JSON contain the handle without encoded bytes; provider replay materializes bytes from the artifact store. This test uses a seeded PDF fixture rather than an artifact generated by `ReadTool`.

No database migration or config key was added. A `ReadTool`-generated handle was collected and persisted through the in-memory artifact store by `src/tool/read.rs::read_tool_preparation_persists_real_attachment_handle_and_attribution` (pass, 1/1). The real-handle TUI frame test is registered in the TUI family and passes, so the rendered-frame evidence is claimed: `media_attachments::read_tool_artifact_handle_reaches_rendered_media_placeholder` ran with 1 passed.

The closure statement changed from **“Downgraded daemon / new ArtifactKind: Unresolved.”** to **“A pre-media decoder rejects persisted `document` with serde's `unknown variant` error; no old daemon binary or outer error presentation was run.”** No base64-output test assertion was rewritten in source.

Current evidence update — 2026-12-04: I read `src/core/daemon_commands.rs::{compose_start_turn_messages, isolated_pool, real_read_png_persists_and_replays_provider_history}`, `src/agent/media.rs::prepare_tool_attachments`, `src/tool/read.rs::{ReadTool, read_tool_preparation_persists_real_attachment_handle_and_attribution}`, and `crates/codegg-core/src/session/message.rs::{MessageData, PartData}`. `cargo test -p codegg --lib real_read_png_persists_and_replays_provider_history` returned exit codes 101 and 101 on the first two compile attempts, then 0 and 0 on the two successful runs (each: 1 passed, 0 failed, 5,440 filtered out). `rustfmt --edition 2021 --check src/core/daemon_commands.rs` returned exit 1 before the formatting adjustment and exit 0 on the final check. `python3 scripts/rust_test_scan.py --validate`, `python3 scripts/check_test_assertion_quality.py`, and `python3 scripts/check_test_duplication.py` each exited 0. The test proves composed provider history, not a live endpoint call.

## Verification

| Command actually run | Result |
|---|---|
| `cargo test -p codegg --lib --locked --quiet -- core::daemon_commands::tests::production_store_round_trips_persisted_media_and_replays_bytes` | Pass, exit 0; 1 passed, 0 failed. The first attempt with this same command exited 101 because the fixture handle had an invalid extra path segment; after correcting it to the canonical `ctx://tool/{session}/{turn}/{tool_call_id}` form, the command passed. |
| `cargo test -p codegg --lib --locked --quiet -- core::daemon_commands::tests::downgraded_artifact_reader_refuses_new_document_kind` | Pass, exit 0; 1 passed, 0 failed. |
| `cargo test -p codegg --lib --locked -- core::daemon_commands::tests::start_turn_composes_persisted_history_before_the_draft` | Pass, exit 0; 1 passed, 0 failed (earlier in this task). |
| `cargo test -p codegg-tui --lib --locked --quiet -- older_reader_unknown_part_tag_gets_an_explicit_refusal` | Pass, exit 0; 1 passed, 0 failed. |
| `cargo test -p codegg-tui --lib --locked -- transcript_media_part_renders_bounded_metadata_in_message_rows` | Pass, exit 0; 2 matching tests passed, 0 failed. |
| `cargo test -p codegg-tui --test tui_render --locked -- media_placeholder` | Pass, exit 0; 1 passed, 0 failed (earlier focused render test). |
| `cargo test -p codegg --lib media --locked --quiet` | Pass, exit 0; 19 passed, 0 failed (earlier focused suite; not rerun in this continuation). |
| `cargo test -p codegg --lib tool::read --locked --quiet` | Pass, exit 0; 5 passed, 0 failed (earlier focused suite; not rerun in this continuation). |
| `cargo test -p codegg --lib tool::image --locked --quiet` | Pass, exit 0; 3 passed, 0 failed (earlier focused suite; not rerun in this continuation). |
| `cargo test -p codegg --lib --locked -- media_projection` | Pass, exit 0; 2 passed, 0 failed (earlier focused suite; not rerun in this continuation). |
| `cargo test -p codegg --lib --locked tool::read::tests::read_tool_preparation_persists_real_attachment_handle_and_attribution` | Pass, exit 0; 1 passed. Actual ReadTool PDF output passed through production prepare_tool_attachments, verifying a real handle, stored bytes, and attribution. |
| `cargo check -p codegg --lib --locked --features tui-test-support` | Pass, exit 0. |
| `cargo test -p codegg-tui --test tui_render --locked -- media_attachments` | Exit 0, 1 passed, 0 failed, 1,288 filtered out. The member was registered by the orchestrator in `crates/codegg-tui/tests/tui_render/mod.rs` and the test now executes. |
| `rustfmt --edition 2021 --check src/agent/media.rs src/tool/read.rs crates/codegg-tui/tests/tui_render/media_attachments.inc` | Pass, exit 0. |
| `cargo fmt --check --package codegg` | Fail, exit 1; latest check reports an unowned difference in `tests/browser_real_chrome/verified_pin.inc`. |
| `python3 scripts/check_comment_budget.py` | Fail, exit 1; reports unowned concurrent edits in `src/server/scope.rs` and `crates/codegg-tui/tests/tui_render/session_panel_sections.inc`. |
| `cargo test -p codegg --lib --locked` | **Superseded 2026-12-04:** the recorded run failed with 5,434 passed, 1 failed, 5 ignored; the sole failure was `agent::transcript::tests::accepted_media_is_adjacent_to_its_call_and_stays_handle_only`, whose assertion `!serialized.contains("bytes")` also matched the `size_bytes` field's own name. The orchestrator rewrote that one assertion as a key-set check and the focused test then passed (exit 0, 1 passed). |
| `cargo test -p codegg-protocol --lib --locked -- replayed_media_projects_as_bounded_metadata_only_text` | Pass, exit 0; 1 passed, 0 failed (earlier focused test). |
| `cargo test -p codegg-core --locked --quiet` | Pass on the later run, exit 0; 1,407 passed, 0 failed. An earlier invocation exited 101 with 1,196 passed and 1 failed: `session::schema::storage_catalog::tests::catalog_matches_the_committed_file` reported `architecture/storage-catalog.md` stale against live layout v101. |
| `cargo test -p codegg-protocol --locked --quiet` | Pass, exit 0; 360 passed, 0 failed. |
| `cargo check --workspace --locked --all-targets --quiet` | Pass, exit 0 (earlier check; not rerun in this continuation). |
| `cargo fmt --check --package codegg -- --config skip_children=true` | Pass, exit 0. |
| `rustfmt --edition 2021 --check src/core/daemon_commands.rs` | Pass, exit 0. |
| `cargo fmt --check --package codegg` | An earlier run failed on unowned `src/core/daemon_bootstrap.rs` and `tests/browser_real_chrome/verified_pin.inc`; the latest run still fails on the unowned `tests/browser_real_chrome/verified_pin.inc`. Neither file was changed. |

`scripts/verify.sh quick` and `scripts/verify.sh scoped` were not run, per instruction. P002 is **conditionally closed**: the live rendered-frame evidence and the library-suite failure are both discharged above, and the only remaining condition is the orchestrator's `quick` gate. The full-package formatting check and the comment-budget guard also reported unowned concurrent edits at the time of this pass; the orchestrator has since formatted `tests/browser_real_chrome/verified_pin.inc` (`cargo fmt --all -- --check` now exits 0) and banked the two files the comment-budget guard reported as unlisted.

### Correction 2026-12-04 — the status word and the registry paragraph

Old text: '"scripts/verify.sh quick" and "scripts/verify.sh scoped" were not run, per instruction. P002 remains not closed: full-package formatting and the comment-budget guard report unowned concurrent edits, and the orchestrator's `quick` gate has not run. The live rendered-frame evidence and the library-suite failure are both discharged above.'

New text: '"scripts/verify.sh quick" and "scripts/verify.sh scoped" were not run, per instruction. P002 is **conditionally closed**: the live rendered-frame evidence and the library-suite failure are both discharged above, and the only remaining condition is the orchestrator's `quick` gate. The full-package formatting check and the comment-budget guard also reported unowned concurrent edits at the time of this pass; the orchestrator has since formatted `tests/browser_real_chrome/verified_pin.inc` (`cargo fmt --all -- --check` now exits 0) and banked the two files the comment-budget guard reported as unlisted.'

Old registry paragraph: '"plans/registry.md" still lists P002 as active, P003 and P004 queued behind P002, and P005 blocked. P002 remains not closed, so no downstream plan was unblocked and the registry was not changed.'

New registry paragraph: '"plans/registry.md" was not changed by this worker. The orchestrator reconciled the five lines' registry rows on 2026-12-04: P002 is listed as conditionally closed, and P003, P004 and P005 each carry their own status. P002's own remaining condition is the orchestrator's `quick` gate.'

Reason: the record's own `Status:` line read `conditionally closed` while these two passages still read "not closed", and the registry paragraph described a registry state the orchestrator had already reconciled. Both are corrected here; no dated, true historical claim is erased.

## Registry review

`plans/registry.md` was not changed by this worker. The orchestrator reconciled the five lines' registry rows on 2026-12-04: P002 is listed as conditionally closed, and P003, P004 and P005 each carry their own status. P002's own remaining condition is the orchestrator's `quick` gate.

## Source verification

Verified 2026-12-04 against the P002 plan, `src/agent/media.rs` acceptance-test symbols, `src/tool/read.rs` and `src/tool/image.rs` tests, `src/core/daemon_commands.rs` production-store and downgraded-reader tests, `crates/codegg-tui/src/commands/sessions.rs` unknown-tag test, TUI media render tests, and the current registry. The recorded test/format outcomes are from the listed command results. The production replay fixture remains seeded, not produced by `ReadTool`; a separate focused test proves a real `ReadTool`-generated handle and attribution. The real-handle frame test was registered by the orchestrator and executed, and the library-suite failure was corrected; the full formatting gate remains blocked by unowned concurrent formatting.


2026-12-05 (orchestrator closure pass) — the orchestrator's gate ran on this tree. `CARGO_BUILD_JOBS=2 scripts/verify.sh full` runs `run_quick` first, and that tier exited 0: rustfmt, the generated-asset checks, every guard in `run_guards()` and `cargo check --workspace --all-targets --locked` all passed, and the run printed `==> Quick verification passed.`. The later stages of the same run passed as well: `cargo clippy --workspace --all-targets --locked -- -D warnings` exited 0, the sandbox-helper build exited 0, and `cargo nextest run --workspace --locked --profile ci` ran 18,727 tests with 18,727 passed (1 leaky) and 12 skipped. The run's last stage, the bounded feature pass, exited 100 on two tests in `codegg::lsp_test_support::lsp_completion_trajectory`; both fail identically at the baseline commit `1c40b84cb`, whose `src/core/daemon_documents.rs` already publishes the didOpen on its own task and reports `lsp_degraded: false`, so that stage was red before this work and is not red because of it. The record's own condition — the orchestrator's `quick` gate — is discharged; the old and new paragraphs are quoted verbatim in the correction block above. The full gate caught `clippy::too_many_arguments` on `src/agent/media.rs::prepare_tool_attachments` (9 arguments against the workspace's ceiling of 8) and a needless borrow in `src/core/daemon_commands.rs`. The four call-identity parameters now travel as one typed `AttachmentOrigin`, and the borrow was removed; no assertion changed.
