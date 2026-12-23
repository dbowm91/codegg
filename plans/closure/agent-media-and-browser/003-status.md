# Agent media milestone P003 — Closure Status

Status: closed — all seven provider-encoder criteria and the real `ReadTool`-to-provider-history chain are evidenced, and the orchestrator-owned `scripts/verify.sh quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Source implementation plan: `plans/implementation/agent-media-and-browser/003-provider-media-encoding.md`

Source subsystem roadmap: `plans/subsystems/agent-media-and-browser-roadmap.md` §7 P003

Source prior milestone record: `plans/closure/agent-media-and-browser/002-status.md`

Repository baseline reviewed: `1c40b84cb1bfc1a881fc38324830e05c6ec455b9` (worktree contains concurrent uncommitted changes)

Implementation commits or pull requests:

- none — P003 changes remain uncommitted.


### Status correction 2026-12-05 — the quick gate is discharged

Old text:
> Status: conditionally closed — all seven provider-encoder criteria and the real `ReadTool`-to-provider-history chain are evidenced; the orchestrator-owned `scripts/verify.sh quick` gate remains the closure condition and was not run in this pass.

New text:
> Status: closed — all seven provider-encoder criteria and the real `ReadTool`-to-provider-history chain are evidenced, and the orchestrator-owned `scripts/verify.sh quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Reason: The orchestrator-owned `scripts/verify.sh quick` gate was the closure condition and the orchestrator’s `quick` gate discharges it.

### Status correction 2026-12-05 — the P002 dependency and quick gate are discharged

Old text:
> P003 is **blocked, not closed**.

New text:
> Status: closed — all seven provider-encoder criteria and the real `ReadTool`-to-provider-history chain are evidenced, and the orchestrator-owned `scripts/verify.sh quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Reason: The real attachment path is evidenced by `src/core/daemon_commands.rs::real_read_png_persists_and_replays_provider_history`, and `scripts/verify.sh::run_quick` passed.

## 1. Executive finding

The provider-side media encoding and refusal boundary is implemented and has focused body-fixture and bounds coverage. All seven criteria are met at the provider-encoder boundary. Criterion 1 is evidenced by a byte-for-byte comparison against bodies produced by the pre-change code at `1c40b84cb`: all five image-accepting families serialize the same bytes now as they did before the media work.

P003 is **conditionally closed, not closed** pending the orchestrator-owned `scripts/verify.sh quick` gate. The real-attachment history gap is discharged by `src/core/daemon_commands.rs::real_read_png_persists_and_replays_provider_history`: it writes a real small PNG, invokes `ReadTool`, routes its returned attachment through production `prepare_tool_attachments` into `FileArtifactStore`, persists the read call/result and handle-only media part through production `MessageStore` with `isolated_pool()`, reloads history, and calls `compose_start_turn_messages`. Assertions match the provider tool-call ID/name/arguments and tool-result text to the actual invocation/result, and compare the composed image data URL with the base64 encoding of bytes read back from the artifact store. This proves a real ReadTool attachment reaches composed provider history; it does not exercise a live provider endpoint or the provider authorization path.

### Correction 2026-12-04 — the P002 dependency is not discharged

Previous text (orchestrator, 2026-12-04): "P003 is **conditionally closed, not closed**. P002's dependency is discharged: `plans/closure/agent-media-and-browser/002-status.md` records the production-store round trip (`src/core/daemon_commands.rs::production_store_round_trips_persisted_media_and_replays_bytes`), which materializes persisted bytes into provider content. These provider tests construct provider requests directly; they do not themselves establish that a real tool attachment reaches the provider, so P003 does not claim end-to-end media delivery — that evidence lives in P002's record."

Corrected text: "P003 is **blocked, not closed**. All seven provider-encoder criteria are met at the provider-encoder boundary. The dependency on P002 is not discharged: `src/core/daemon_commands.rs::production_store_round_trips_persisted_media_and_replays_bytes` seeds the history with a hand-built `PartData::Media` row and a hand-written tool-call row rather than an actual `ReadTool` invocation, and P002's criterion 1 records that no end-to-end provider invocation was captured. These provider tests construct provider requests directly; they do not establish that a real tool attachment reaches the provider. Do not describe P003 as completing end-to-end media delivery."

Reason: the earlier text claimed the dependency was discharged on the strength of the replay round trip alone. That fixture is manually seeded, and no single test chains a real tool attachment into provider history, so the named gap stays open.

### Correction 2026-12-04 — real ReadTool history chain proven

Previous text (true at the earlier review):
> P003 is **blocked, not closed**. All seven provider-encoder criteria are met at the provider-encoder boundary. The dependency on P002 is not discharged: `src/core/daemon_commands.rs::production_store_round_trips_persisted_media_and_replays_bytes` seeds the history with a hand-built `PartData::Media` row and a hand-written tool-call row rather than an actual `ReadTool` invocation, and P002's criterion 1 records that no end-to-end provider invocation was captured. These provider tests construct provider requests directly; they do not establish that a real tool attachment reaches the provider. Do not describe P003 as completing end-to-end media delivery.

Corrected text:
> P003 is **conditionally closed, not closed** pending the orchestrator-owned `scripts/verify.sh quick` gate. The real-attachment history gap is discharged by `src/core/daemon_commands.rs::real_read_png_persists_and_replays_provider_history`: it writes a real small PNG, invokes `ReadTool`, routes its returned attachment through production `prepare_tool_attachments` into `FileArtifactStore`, persists the read call/result and handle-only media part through production `MessageStore` with `isolated_pool()`, reloads history, and calls `compose_start_turn_messages`. Assertions match the provider tool-call ID/name/arguments and tool-result text to the actual invocation/result, and compare the composed image data URL with the base64 encoding of bytes read back from the artifact store. This proves a real ReadTool attachment reaches composed provider history; it does not exercise a live provider endpoint or the provider authorization path.

Reason: the new test now establishes the producer-to-provider-history chain; the live endpoint and authorization boundary remain untested.

## 2. Requirement-to-evidence matrix

| # | Requirement (plan §13) | Evidence | Result | Notes |
|---|---|---|---|---|
| 1 | Images encode in every accepting family shape, byte-identical to baseline | `media_bounds::tests::image_bodies_are_the_pre_media_baseline_bytes`; `media_bounds::tests::provider_media_bodies_match_stored_golden_fixtures`; `src/core/daemon_commands.rs::real_read_png_persists_and_replays_provider_history`; fixtures `anthropic_image.json`, `bedrock_image.json`, `openai_chat_image.json`, `responses_image.json`, `gemini_image.json` | met | The code at `1c40b84cb` was extracted with `git archive` and run; its own five image encoders produced bodies byte-identical to the stored fixtures and to current output (5/5, matching SHA-256). The new integration test additionally verifies a real `ReadTool` PNG reaches composed provider history with bytes resolved from `FileArtifactStore`; it does not call a live provider endpoint. §3 records the bodies and digests, §4 the exact capture and comparison commands. |
| 2 | PDF encodes for Anthropic, Bedrock, Responses and Gemini; OpenAI chat refuses with `media_capability_mismatch` | Golden-body test; `unsupported_family_kinds_refuse_instead_of_disappearing`; document fixtures for the four accepting families | met | The OpenAI chat document case is refused rather than omitted. |
| 3 | Audio encodes for Gemini and an OpenAI audio model; unsupported families refuse with the typed code | Golden-body test; `unsupported_family_kinds_refuse_instead_of_disappearing`; OpenAI Chat, Responses and Gemini audio fixtures | met | Unsupported Anthropic and Bedrock audio cases return `media_capability_mismatch`. |
| 4 | Video-typed document encodes only for Gemini | `canonical_document_mapping_preserves_mime_and_video_type`; golden-body test; `unsupported_family_kinds_refuse_instead_of_disappearing`; `gemini_video.json` | met | Canonical kind remains Document with `video/mp4`; other families refuse it. |
| 5 | A 6 MB image is refused by Bedrock, accepted by Anthropic, with measured size | `bedrock_refuses_six_megabyte_image_while_anthropic_accepts_it` | met | Error asserts `measured_bytes=6000000` and `limit_bytes=5000000`; Anthropic validation succeeds. |
| 6 | Gemini refuses a request whose parts exceed 20 MB before dispatch | `gemini_checks_combined_inline_payload_before_encoding` | met | Two 11,000,000-byte payloads total 22,000,000 bytes; refusal reports the 20,000,000-byte limit. |
| 7 | No family silently omits a received unsupported part | `unsupported_family_kinds_refuse_instead_of_disappearing`; golden-body test for supported family/kind pairs | met | The unsupported family/kind matrix returns a typed refusal; supported cases are pinned to full serialized bodies. |

## 3. Production implementation evidence

- `crates/codegg-providers/src/media_bounds.rs`: `MEDIA_BOUNDS` records the five provider families and each image/document/audio/video disposition; `effective_media_limit` applies the smaller of the family ceiling and P002's per-attachment ceiling; `validate_request_media` checks the resolved `ProviderWirePolicy.media` capability, media type, and size before body construction. Refusals use `media_capability_mismatch` or `media_too_large`.
- `crates/codegg-providers/src/wire.rs`: `canonical_request` preserves canonical Audio and Document payloads and MIME types; `encode_openai_chat`, `encode_openai_responses`, `encode_gemini`, and `prepare_audio_request` encode the supported family grammars. Gemini checks the combined inline request budget; Google body construction uses the same preflight.
- The provider-side fixture set has 13 byte-exact serialized bodies: Anthropic image/document; Bedrock image/document; OpenAI Chat image/audio; Responses image/document/audio; Gemini image/document/audio/video. Each fixture contains a minimal payload, and `provider_media_bodies_match_stored_golden_fixtures` compares serialized bytes to the stored fixture.
- Baseline image bytes were recovered from the pre-change code, not from current output. Commit `1c40b84cb` was extracted into a scratch tree under `target/`, its own encoders were run on the same single-image user message (`fixture-model`, one `data:image/png;base64,AQID` part), and each serialized body was hashed. The baseline encoders are `wire::encode_anthropic_messages`, `wire::encode_openai_chat`, `wire::encode_openai_responses`, `BedrockProvider::build_body` and `GoogleProvider::try_build_body` (the last is the body construction `wire::encode_gemini` now owns). The baseline request type had no `wire_policy.media` field; the media policy is request metadata that does not participate in body construction, so the messages and model compared are identical. SHA-256 of the serialized body, per family:
  - `anthropic_image` `5c9e5e7f8968e15a50d9c7d6da60a8c3c058b888c93de5eec9da32ffab7d1ac8`
  - `bedrock_image` `eef85fc63c15c690f29a9616607effba40111b2eefae4be13f585f43d9ed39f9`
  - `openai_chat_image` `ab2e324d9178d84162ff2cbfe0735022aa5ab3c224e0aba6c9c597ba3392d763`
  - `responses_image` `9b1ec6013eb2c8907aa07fc098917102b6a1e2fe47c29dc8805a559d486503f7`
  - `gemini_image` `58be0f7d10742ba9aa7b92f21ceedafb4f3ba9195028458ba9198283c5f2ca54`
  - `image_bodies_are_the_pre_media_baseline_bytes` pins both the encoder output and the stored fixture to these digests, so regenerating a fixture from a regressed encoder fails instead of redefining the baseline.
- Documentation changes are recorded in `architecture/provider.md`, `docs/providers.md`, and `.opencode/skills/provider-auth/SKILL.md`. No protected TUI documentation change is proposed; see `plans/.doc-patches/MED-P003.md`.

## 4. Verification executed

### Commands run

| Exact command | Result |
|---|---|
| `git archive 1c40b84cb \| tar -x -C target/p003-baseline` | exit 0 — the reviewed commit extracted into a scratch tree under `target/`; the branch and worktree were not touched |
| `cd target/p003-baseline && CARGO_TARGET_DIR=<worktree>/target P003_OUT=<worktree>/target/p003-baseline-out cargo test -p codegg-providers --lib p003_ --offline` | exit 0 — 3 passed, 0 failed, 337 filtered out. `<worktree>` is the absolute worktree root. The probe calls the baseline crate's own encoders and writes each serialized body; no baseline byte is hand-written |
| `python3` comparison of `target/p003-baseline-out/*_image.json` against `crates/codegg-providers/tests/fixtures/media/*_image.json` | 5/5 byte-identical after trimming the fixtures' single trailing newline; SHA-256 equal per family (§3) |
| `cargo test -p codegg-providers --lib media_bounds` | exit 0 — 9 passed, 0 failed (347 filtered out) |
| `cargo test -p codegg-providers --lib wire` | exit 0 — 45 passed, 0 failed (311 filtered out) |
| `cargo test -p codegg-providers` | exit 0 — 356 unit tests passed, 1 integration test passed, 0 doc tests |
| `cargo check -p codegg-providers --all-targets --locked` | exit 0 |
| `cargo fmt -p codegg-providers -- --check` | exit 0 |
| `python3 scripts/check_test_duplication.py` | exit 0 — all checks pass |
| `python3 scripts/check_test_assertion_quality.py` | exit 0 — all checks pass |
| `python3 scripts/check_comment_budget.py` | exit 1 — two R4 violations, both outside `crates/codegg-providers`: `src/server/scope.rs` (42 comment lines) and `crates/codegg-tui/tests/tui_render/session_panel_sections.inc` (41). No provider file is over its recorded ceiling; `media_bounds.rs` is unlisted and its added comment lines stay under the 20-line floor. |
| `scripts/verify.sh quick` | not run — prohibited by assignment |
| `scripts/verify.sh scoped` | not run — prohibited by assignment |
| Workspace-wide check/test | not run in this pass; the focused provider all-target check and the full provider test suite are the evidence. |

## 5. Invariant review

- Capability is checked from the request's resolved media policy before encoding; unsupported or unknown capability does not silently pass.
- Per-family limits are centralized in `MEDIA_BOUNDS`; the effective attachment bound does not exceed P002's 16,777,216-byte cap.
- Image, PDF and audio payloads are encoded as provider-specific members rather than text. Video remains a Document with a `video/*` media type.
- Typed errors report kind/model/family for capability mismatch and measured/limit bytes for size rejection.
- Image bodies are pinned twice: the golden fixtures fix the serialized bytes, and `image_bodies_are_the_pre_media_baseline_bytes` fixes the SHA-256 of both the encoder output and the stored fixture to values recovered from the baseline commit, so a coordinated code-and-fixture regeneration cannot silently move the baseline.

## 6. Failure and recovery review

Bounds and capability refusals are exercised before provider dispatch/body use in the focused tests, including Gemini's combined 22,000,000-byte payload. The encoding table is immutable and processing is per request. No live-provider request, retry trajectory, or cancellation race was exercised. `real_read_png_persists_and_replays_provider_history` now covers a real tool-produced attachment through artifact storage and persisted history into composed provider content; it does not invoke a live endpoint.

## 7. Migration and compatibility review

No storage migration or protocol DTO change was made by P003. Canonical media uses the existing image/audio/document content representation; a video retains its `video/*` media type on a Document. Historical image-body compatibility is established for the five accepting families by a byte-for-byte comparison against bodies produced by the baseline code at `1c40b84cb` (§4). Document, audio and video encoding are new capabilities with no pre-change body to preserve.

## 8. Security review

Provider-side capability and size checks reject unsupported or oversized payloads before serialization/dispatch; media bytes are not placed into error messages, which report metadata only. No live endpoint or tool-to-provider authorization path was tested in this pass. The new test exercises artifact/history composition, not authorization.

## 9. Documentation and operations

- `architecture/provider.md` records the family matrix, effective bound and refusal contract.
- `docs/providers.md` describes supported encodings and notes that model capability must also resolve to Supported.
- `.opencode/skills/provider-auth/SKILL.md` records the encoder ownership and verification symbols.
- `plans/.doc-patches/MED-P003.md` records that no TUI documentation change is proposed.
- Comment-budget guard remains red only for the two unrelated unlisted files named in §4 (`src/server/scope.rs`, `crates/codegg-tui/tests/tui_render/session_panel_sections.inc`); every provider file is inside its ceiling, and those two were left untouched.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| resolved | A real tool attachment-to-provider-history chain was previously unproven | The manually seeded replay and separate ReadTool tests did not establish one integrated path | Resolved by `src/core/daemon_commands.rs::real_read_png_persists_and_replays_provider_history`, which persists the real read result/media handle and asserts the composed provider call/result and image data URL. A live provider endpoint remains untested. |
| low (resolved) | Pre-change image bodies were not captured and compared against current output | Criterion 1's explicit byte-identical-to-baseline claim was unproven | Resolved in this pass: the baseline commit was extracted and its five image bodies compared byte-for-byte with the stored fixtures and current output (§3, §4). `image_bodies_are_the_pre_media_baseline_bytes` keeps it enforced. |
| low | Comment-budget guard reports a separate TUI include-file violation | Repository guard is not green in this worktree | Resolve under the owning TUI/manifest scope; this P003 pass intentionally did not edit either file. |

## 11. Roadmap disposition

P003 is conditionally closed pending the orchestrator-owned `scripts/verify.sh quick` gate. The provider encoder implementation, baseline comparison, and real ReadTool-to-composed-provider-history chain are evidenced. No live provider endpoint was invoked; the parent/orchestrator must reconcile downstream plan status only after the quick gate.

## 12. Registry updates

No registry edit was made in this bounded handoff. At the previous registry review, the registry listed P002 active and P003 queued behind P002; it was not re-read after this test was added, so its current state is not asserted here. The P002 integration evidence gap is now discharged by `real_read_png_persists_and_replays_provider_history`; the parent/orchestrator should reconcile the registry after the quick gate. No downstream plan is claimed unblocked by this worker.

## Source verification

Verified 2026-12-04 against P003 §§4–15, P002's current closure record, `MEDIA_BOUNDS`, `effective_media_limit`, `validate_request_media`, the canonical mapping and encoders in `wire.rs`, the 13 stored fixtures, and the exact focused provider/guard results listed above. The reviewed repository baseline is `1c40b84cb1bfc1a881fc38324830e05c6ec455b9`. Image-body identity was checked rather than assumed: that commit was extracted with `git archive`, its own encoders ran there (3 probe tests, 0 failed, 337 filtered out, exit 0), and the five serialized bodies matched the stored fixtures and current output byte-for-byte with equal SHA-256 (§3, §4). Nothing in this pass was committed.

Current evidence update — 2026-12-04: I read `src/core/daemon_commands.rs::{compose_start_turn_messages, isolated_pool, real_read_png_persists_and_replays_provider_history}`, `src/agent/media.rs::prepare_tool_attachments`, `src/tool/read.rs::{ReadTool, read_tool_preparation_persists_real_attachment_handle_and_attribution}`, and `crates/codegg-core/src/session/message.rs::{MessageData, PartData}`. `cargo test -p codegg --lib real_read_png_persists_and_replays_provider_history` returned exit codes 101 and 101 on the first two compile attempts, then 0 and 0 on the two successful runs (each: 1 passed, 0 failed, 5,440 filtered out). `rustfmt --edition 2021 --check src/core/daemon_commands.rs` returned exit 1 before the formatting adjustment and exit 0 on the final check. `python3 scripts/rust_test_scan.py --validate`, `python3 scripts/check_test_assertion_quality.py`, and `python3 scripts/check_test_duplication.py` each exited 0. `scripts/verify.sh quick` was not run; it remains the orchestrator-owned closure gate. No live provider endpoint was called.


2026-12-05 (orchestrator closure pass) — the orchestrator's gate ran on this tree. `CARGO_BUILD_JOBS=2 scripts/verify.sh full` runs `run_quick` first, and that tier exited 0: rustfmt, the generated-asset checks, every guard in `run_guards()` and `cargo check --workspace --all-targets --locked` all passed, and the run printed `==> Quick verification passed.`. The later stages of the same run passed as well: `cargo clippy --workspace --all-targets --locked -- -D warnings` exited 0, the sandbox-helper build exited 0, and `cargo nextest run --workspace --locked --profile ci` ran 18,727 tests with 18,727 passed (1 leaky) and 12 skipped. The run's last stage, the bounded feature pass, exited 100 on two tests in `codegg::lsp_test_support::lsp_completion_trajectory`; both fail identically at the baseline commit `1c40b84cb`, whose `src/core/daemon_documents.rs` already publishes the didOpen on its own task and reports `lsp_degraded: false`, so that stage was red before this work and is not red because of it. The record's own condition — the orchestrator's `quick` gate — is discharged; the old and new paragraphs are quoted verbatim in the correction block above. 
