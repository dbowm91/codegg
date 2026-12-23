# Agent media milestone P004 — Closure Status

Status: closed — both MCP media adapters and their focused validation pass at their implemented seams. All seven plan §13 acceptance criteria have running evidence at those seams. The local and remote response paths now share a measured 90,527,072-byte budget, sufficient for four maximum-size 16 MiB attachments plus 1 MiB serialized JSON/text overhead. The orchestrator’s `quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree. No end-to-end delivery claim is made.

Source implementation plan: `plans/implementation/agent-media-and-browser/004-mcp-media-passthrough.md`
Source subsystem roadmap: `plans/subsystems/agent-media-and-browser-roadmap.md` §7 P004
Source decision: ADR-0082 — media is a capability-gated tool outcome

No commit or push was made. Existing concurrent worktree edits were preserved.


### Status correction 2026-12-05 — the quick gate is discharged

Old text:
> Status: conditionally closed — both MCP media adapters and their focused validation pass at their implemented seams. All seven plan §13 acceptance criteria have running evidence at those seams. The local and remote response paths now share a measured 90,527,072-byte budget, sufficient for four maximum-size 16 MiB attachments plus 1 MiB serialized JSON/text overhead. The only remaining closure condition is the orchestrator's final repository gate (`scripts/verify.sh quick`/`scoped`); this worker did not run it. No end-to-end delivery claim is made.

New text:
> Status: closed — both MCP media adapters and their focused validation pass at their implemented seams. All seven plan §13 acceptance criteria have running evidence at those seams. The local and remote response paths now share a measured 90,527,072-byte budget, sufficient for four maximum-size 16 MiB attachments plus 1 MiB serialized JSON/text overhead. The orchestrator’s `quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree. No end-to-end delivery claim is made.

Reason: The orchestrator’s `quick` gate was the only remaining closure condition and it is discharged; the transport body-size bound measured below is unaffected.

## 1. Result

`src/mcp/protocol.rs` owns shared parsing for tool content and resource blobs; both local and remote clients use it through `protocol::parse_tool_call_result` and `protocol::parse_resource_contents`. `src/agent/tool_batch.rs::mcp_tool_outcome` maps supported attachments to canonical `ToolAttachment` kinds, appends bounded warnings, and emits no attachments for server-error results. `src/tool/mcp_resource.rs::McpResourceReadTool::execute_result` is one structured read path that returns typed attachments plus bounded MIME/byte-length metadata and warnings; the `execute()` and `execute_structured()` wrappers project from it.

The earlier blocker is gone: the concurrent browser/tool-registry compile errors were fixed, and the root crate now builds. The adapter tests that could not run before now run and pass, and `plans/implementation/agent-media-and-browser/004-mcp-media-passthrough.md` §11's commands pass with the one recorded family substitution (`src/mcp/**` → `config_provider` in `docs/test-ownership.toml`).

Plan §5 scopes P004 to the parser, both clients, the adapter, the resource media branch, and caps/warnings — it does not include the durable/projection boundary (handle-only `PartData::Media`, rollover handle association, transcript replay). That work is P002's and is still open, so it is recorded here as a dependency of any end-to-end delivery claim rather than as a P004 criterion. The previous revision of this record called it "the P004 blocker"; the plan's own scope does not support that attribution.

## 2. Invariants

| Invariant (plan §4) | Status | Evidence / limit |
|---|---|---|
| One parser shared by local and remote clients | met | `LocalClient::call_tool_structured` (`src/mcp/local.rs`) and `RemoteClient::call_tool_structured` (`src/mcp/remote.rs`) both call `protocol::parse_tool_call_result`; `mcp::protocol::tests::local_and_remote_response_fixtures_share_identical_result_parsing` passes. |
| Text ordering is preserved | met | `mcp::protocol::tests::media_content_parser_preserves_text_and_bounds_media` asserts `first\nsecond` and `before\nafter` around an image. |
| Media never becomes text | met | Parser keeps bytes in `ParsedContent.attachments`; the adapter adds only a `[<kind> <mime> <n> bytes]` summary; the resource projection adds `media_attachment` entries with MIME and byte length. Tests in §3. |
| Bad blocks become bounded warnings rather than tool failure | met | `protocol::push_media_warning` bounds each warning to 256 bytes and emits at most `MAX_MCP_MEDIA_COUNT` plus one overflow line; `append_mcp_warnings` re-bounds with `bounded_string(.., MAX_RESOURCE_TEXT_BYTES)`. `mcp_warning_is_preserved_and_bounded_in_model_text` passes. |
| Caps are checked before attachment construction | met at the parser seam | `protocol::decode_media_attachment` checks the encoded length (`max_encoded`) and the derived decoded size before `STANDARD.decode`, and re-checks after; the count cap is tested before decoding. The transport *allocation* bound is still not established (§7). |
| Image-only result is valid | met | `mcp::local::tests::image_only_mcp_result_is_not_empty` asserts empty text, one `image/png` attachment and `is_error == false`; `mcp_image_result_maps_attachment_and_keeps_nonempty_summary_text` asserts the adapter's one attachment plus non-empty summary. |
| Resource text is unchanged and media blobs become attachments | met | `resource_media_blobs_become_attachments_while_text_is_unchanged` (parser) and `resource_image_is_returned_as_attachment_with_bounded_metadata` (local stdio fixture) both pass. |

## 3. Acceptance criteria (plan §13)

| # | Criterion | Result and evidence |
|---|---|---|
| 1 | Image-only MCP result yields one attachment, no text and success | Met at the `McpToolCallResult` boundary: `mcp::local::tests::image_only_mcp_result_is_not_empty` passes. The adapter then replaces the empty text with a bounded `[image image/png 3 bytes]` summary (`mcp_image_result_maps_attachment_and_keeps_nonempty_summary_text`), because an empty model-facing result is the defect this milestone exists to fix; that is a recorded deviation from a literal reading of plan §7C, not a weakened test. |
| 2 | Text-plus-image keeps text verbatim and adds image | Met. `media_content_parser_preserves_text_and_bounds_media` asserts ordered text `before\nafter`, one attachment and its bytes/name; `mcp_image_result_maps_attachment_and_keeps_nonempty_summary_text` asserts the adapter preserves `image received` and delivers the bytes. |
| 3 | Audio yields an attachment when supported and a withheld notice when unsupported | Met at the parser, adapter and capability seams. The parser table asserts an `audio/wav` attachment; `mcp_audio_result_maps_audio_attachment_and_warns_on_an_unmapped_type` (added in this validation pass) asserts `MediaKind::Audio` delivery and the bounded omission warning for an unmapped type; `agent::media::tests::unknown_capability_withholds_media_and_names_its_handle` asserts the withheld notice. No live provider round trip. |
| 4 | Oversized block is dropped with one size warning and the call still succeeds | Met. The parser table feeds a 5-byte payload under a 4-byte cap and asserts one warning naming both sizes; `mcp_warning_is_preserved_and_bounded_in_model_text` asserts the adapter appends and bounds it while the outcome stays `Success`. |
| 5 | Invalid base64 is a warning, not an error | Met. The parser table asserts an invalid-base64 warning with no attachment; the resource fixture's `%%%` block produces a non-empty bounded warning list. |
| 6 | Local and remote clients produce identical results for the same content | Met at the shared-parser boundary: `local_and_remote_response_fixtures_share_identical_result_parsing` passes and both client call sites use the shared parser. The measured 90,527,072-byte bound on each transport seam exceeds the 16 MiB media cap and accommodates four maximum-size base64 attachments plus 1 MiB serialized JSON/text overhead. The fixture test does not launch a real remote server. |
| 7 | Media blob resource yields an attachment and bounded text line | Met. `tool::mcp_resource::tests::resource_image_is_returned_as_attachment_with_bounded_metadata` reads a local stdio fixture: one `image/png` attachment with bytes `hello`, unchanged `unchanged` text, a `media_attachment` entry with `byte_length == 5`, and a bounded warning for the malformed `%%%` block. |

## 4. Implementation evidence

- `src/mcp/mod.rs`: `McpAttachment`, `McpToolCallResult.attachments`/`.warnings`, `McpResourceContent.attachments`/`.warnings`, and `MAX_MCP_MEDIA_BYTES` (16 MiB) / `MAX_MCP_MEDIA_COUNT` (4).
- `src/mcp/protocol.rs`: `parse_content`, `parse_tool_call_result`, `parse_resource_contents`, `MediaCaps`/`DEFAULT_MEDIA_CAPS`, `decode_media_attachment`, `normalize_media_type`, `push_media_warning`, `bounded_string`. Recognition is `image/*`, `audio/*` and `application/pdf`; the encoded size is checked before decoding.
- `src/mcp/local.rs` and `src/mcp/remote.rs`: both tool-call paths use `protocol::parse_tool_call_result`; both resource paths use `protocol::parse_resource_contents`.
- `src/agent/tool_batch.rs::mcp_tool_outcome`: maps `image/*`/`audio/*`/`application/pdf` to `MediaKind::Image`/`Audio`/`Document`, appends one summary line per delivered attachment and a bounded `MCP warning:` line per warning, drops unmapped types with a bounded omission warning, and returns `ToolError` with no attachments when `McpToolCallResult.is_error` is set.
- `src/tool/mcp_resource.rs::McpResourceReadTool::execute_result`: shared by `execute()` (string projection) and `execute_structured()`; emits `StructuredToolResult.attachments`, one `media_attachment` entry per attachment, `binary_metadata` for other blobs, bounded warnings, and an `external_untrusted` provenance.
- Downstream gate (not P004 code): `src/agent/media.rs::prepare_tool_attachments` stores bytes, checks `MediaCapabilities::support`, and `append_withheld_notice` reports what was withheld.

## 5. Before/after image-only regression receipt

Before the production parser fix, the baseline run of `cargo test -p codegg --lib mcp::local::tests::image_only_mcp_result_is_not_empty -- --exact` failed as intended (exit 101): the image-only MCP response was projected as empty text with no attachment. The post-fix run passes today and was re-observed in this validation pass inside `cargo test -p codegg --lib --locked 'mcp'` (`test mcp::local::tests::image_only_mcp_result_is_not_empty ... ok`). It asserts empty text, one `image/png` attachment with bytes `hello`, and `is_error == false`. The pre-fix failure is quoted from the earlier recording in this change series; it was not re-run, because reverting the parser to reproduce it is outside this assignment.

## 6. Validation run

Run from the worktree root on 2026-12-04 on base commit `1c40b84cb` plus the uncommitted working tree. Every command was redirected to a file and its own exit status echoed — no `PIPESTATUS`, no pipe into `tail`.

| Command | Observed result |
|---|---|
| `cargo test -p codegg --lib --locked 'completion_reliability_tests::mcp_'` | pass; exit 0; 4 passed, 0 failed, 5417 filtered out. |
| `cargo test -p codegg --lib --locked 'mcp_resource::tests::'` | pass; exit 0; 3 passed, 0 failed, 5418 filtered out. |
| `cargo test -p codegg --lib --locked 'mcp::protocol'` | pass; exit 0; 7 passed, 0 failed. (§11 command 1.) |
| `cargo test -p codegg --lib --locked 'mcp::'` | pass; exit 0; 32 passed, 0 failed. |
| `cargo test -p codegg --lib --locked 'mcp'` | pass; exit 0; 53 passed, 0 failed, 5368 filtered out. (§11 command 2.) |
| `cargo test -p codegg --test config_provider --locked -- mcp` | pass; exit 0; 62 passed, 0 failed, 89 filtered out. (§11 command 3, with the `mcp_transport` → `config_provider` substitution recorded by `docs/test-ownership.toml`.) |
| `cargo test -p codegg --lib --locked` | fail; exit 101; 5401 passed, 15 failed, 5 ignored. None of the 15 is in the MCP, adapter or media surface; see below. |
| `cargo test -p codegg --lib --locked 'tool_batch::'` | pass; exit 0; 53 passed, 0 failed. |
| `python3 scripts/check_test_assertion_quality.py` | pass; exit 0; all checks pass. |
| `python3 scripts/check_test_duplication.py` | pass; exit 0; all checks pass. |
| `rustfmt --edition 2021 --check src/agent/tool_batch.rs` | pass; exit 0. |
| `cargo test -p codegg --lib --locked -- mcp::` (response-bound follow-up) | pass; exit 0; 36 passed, 0 failed, 5409 filtered out; includes the new local and remote response-bound cases. |
| `cargo test -p codegg --lib --locked -- mcp` (response-bound follow-up) | pass; exit 0; 58 passed, 0 failed, 5387 filtered out. |
| `rustfmt --edition 2021 --check src/mcp/mod.rs src/mcp/local.rs src/mcp/remote.rs src/mcp/protocol.rs` | pass; exit 0. |
| `python3 scripts/check_comment_budget.py` | pass; exit 0. |
| Response-budget arithmetic from the source constants | pass; 16,777,216 media bytes → 22,369,624 base64 bytes each; four = 89,478,496; plus 1,048,576 overhead = 90,527,072 bytes. |

The 15 full-suite failures are environmental and outside the adapter scope:

- 14 fail because the sandbox helper binary is absent — `managed_process::tests::constrained_launch_gets_private_tmpdir_removed_after_reap_on_macos`, `managed_process::tests::contained_process_pins_file_utilities_without_widening_write_roots`, 11 `python_script::executor::tests::*`, and `test_runner::runner::tests::constrained_test_profile_writes_only_inside_workspace`. Each panic names `trusted sandbox helper codegg-sandbox-helper could not be resolved ... target/debug/codegg-sandbox-helper`. `target/debug/codegg-sandbox-helper` is not built in this worktree; `scripts/verify.sh full` builds it before the sweep, and this session was told not to run that script.
- `core::daemon::tests::poolless_standalone_human_shell_uses_registered_workspace` follows the same missing-helper failure path as the 14 above: its default `WorkspaceWrite` launch requires the trusted helper, a resolution failure becomes `FailedToStart`, and no output reaches the test, so it panics with `standalone shell output was not delivered`. In the follow-up worktree the helper was already executable; `cargo build --locked -p codegg-sandbox-helper` exited 0 and the exact test passed (1 passed). The full gate must build the helper before the sweep.

Correction receipt (verbatim; follow-up command/test evidence supplied by the orchestrator; the prior claim is retained as history):

OLD:

```text
- 1 is `core::daemon::tests::poolless_standalone_human_shell_uses_registered_workspace`, panicking in `src/core/daemon.rs` with `standalone shell output was not delivered`. It reproduced in both full-suite runs and touches `src/core/**`, which this assignment does not own.
```

NEW:

```text
- `core::daemon::tests::poolless_standalone_human_shell_uses_registered_workspace` follows the same missing-helper failure path as the 14 above: its default `WorkspaceWrite` launch requires the trusted helper, a resolution failure becomes `FailedToStart`, and no output reaches the test, so it panics with `standalone shell output was not delivered`. In the follow-up worktree the helper was already executable; `cargo build --locked -p codegg-sandbox-helper` exited 0 and the exact test passed (1 passed). The full gate must build the helper before the sweep.
```

`scripts/verify.sh full` runs the `Full verification` stage (`run_full()`): that stage builds `codegg-sandbox-helper` and copies it into `target/debug/deps` before running `cargo nextest run --workspace --locked --profile ci`. The named stage was verified by reading `scripts/verify.sh`. The supplied helper build and exact-test results were not re-run in this assignment.

`scripts/verify.sh quick` and `scripts/verify.sh scoped` were not run (assign-only to the orchestrator). No real MCP server or durable/projection end-to-end test was exercised.

## 7. Transport-size review

Both MCP response intake seams enforce `MAX_MCP_RESPONSE_BYTES` (90,527,072 bytes). Local `read_mcp_line` checks the accumulated line size before extending its buffer; remote `collect_mcp_response_body` checks each streamed chunk against the remaining allowance before appending and stops at the first over-limit chunk. An over-limit line/body returns `McpError::Connection`; neither path truncates and parses an oversized response. The limit applies to each local JSON-RPC line and to the complete remote `post_json` body before JSON/SSE parsing.

The shared budget is calculated from the source constants: `MAX_MCP_MEDIA_BYTES` is 16,777,216 bytes and `MAX_MCP_MEDIA_COUNT` is 4. Each maximum attachment's base64 encoding is 22,369,624 bytes; four encode to 89,478,496 bytes, with 1,048,576 additional bytes reserved for serialized JSON/text overhead. The resulting 90,527,072-byte budget exceeds the per-attachment media cap and accommodates that payload/overhead calculation. A complete response still must fit the response budget. This is an application-level line/body collection limit, not a claim that every allocation inside the HTTP client before it yields a chunk is bounded. Plan §14's transport-below-media stop condition is not triggered; the other §14 stop conditions are also not triggered because the clients use the shared parser and the adapter reaches the structured result seam.

## 8. Required handoff patches and open items

1. Adapter handoffs (this assignment): discharged and now validated. `mcp_tool_outcome` maps supported tool-result attachments, preserves bounded warnings, and suppresses attachments on MCP errors; `McpResourceReadTool::execute_result` emits supported resource attachments with bounded MIME/byte-length metadata and warning text while `execute()` remains a string projection. Four mapper tests and the resource fixture test pass (§6).
2. Durable/projection boundary (P002 owner, not P004 scope): handle-only `PartData::Media`, rollover handle association, and transcript replay remain open. They gate any end-to-end delivery claim. They are not P004 acceptance criteria — plan §5 lists P004's scope and does not include them.
3. MCP response-size bound and plan §14: resolved at the application seams. Both local stdio framing and remote streamed-body collection enforce the shared 90,527,072-byte budget; the cap's calculation and exact-limit/refusal tests are recorded in §6–7. The §14 transport-below-media stop condition is not triggered. This does not claim a bound on HTTP-client internal chunk allocation before collection.
4. `scripts/verify.sh quick`/`scoped`: orchestrator-owned and not run here. The orchestrator's final repository gate remains the sole P004 closure condition.
5. No real MCP server was exercised; the resource adapter test uses a local stdio fixture launched by `McpService::connect_stdio`.

## 9. Documentation disposition and roadmap

No shared documentation was edited. `plans/.doc-patches/MED-P004.md` is now application-ready: it proposes `architecture/mcp.md` (tool-call and resource projections), `docs/MCP.md` (user-facing media behavior), and `docs/tools.md` (`mcp_resource_read` media behavior), each with the executed command, exit code and count that supports it. It records the HTTP-client pre-collection allocation caveat without treating the measured application-level response limit as an unresolved P004 blocker.

`plans/registry.md` still records P004 as `active`. This record now reads `conditionally closed`; the divergence is reported as a CONFLICT for the orchestrator, since `plans/registry.md` is not this assignment's file. If the orchestrator judges that a registry row may not move until the final repository gate clears, the closure record's status should follow the registry to `active` rather than the registry follow the record.

## Source verification

Verified 2026-12-04 against P004 §§4–16; the shared parser/client call sites; `mcp_tool_outcome` and its mapper tests in `src/agent/tool_batch.rs`; `McpResourceReadTool::execute_result`, `execute`, `execute_structured`, and the local stdio fixture in `src/tool/mcp_resource.rs`; `ToolAttachment`/`StructuredToolResult` in `src/tool/backend.rs`; test ownership; and the exact validation results above. The compiler and comment-budget failures recorded in the earlier revision came from concurrent/out-of-scope files; the crate now builds. `eggfetch-core` source and any external transport body-size policy were not inspected.

Verified 2026-12-04 (adapter validation pass). Re-read P004 §5 (In/Out scope), §7 (work packages), §10 (required tests), §11 (verification commands), §13 (acceptance criteria), and §15 (closure evidence) in `plans/implementation/agent-media-and-browser/004-mcp-media-passthrough.md`; `src/mcp/mod.rs` (`McpAttachment`, `McpToolCallResult`, the two media caps, `MAX_RESOURCE_ENTRIES`/`MAX_RESOURCE_DESCRIPTOR_BYTES`/`MAX_RESOURCE_TEXT_BYTES`); `src/mcp/protocol.rs` (`parse_content`, `parse_tool_call_result`, `parse_resource_contents`, `decode_media_attachment`, `push_media_warning`, `bounded_string`, `MediaCaps`); `src/mcp/local.rs` and `src/mcp/remote.rs` call sites; `src/agent/tool_batch.rs::mcp_tool_outcome`/`mcp_attachment_kind`/`append_mcp_warnings` and the four `completion_reliability_tests` cases; `src/tool/mcp_resource.rs::McpResourceReadTool::execute_result` and `tool::mcp_resource::tests`; `src/agent/media.rs::prepare_tool_attachments`/`append_withheld_notice`; `src/tool/backend.rs::ToolAttachment`/`StructuredToolResult`; and `docs/test-ownership.toml` (the `config_provider` mapping for `src/mcp/**`). Every command, exit code and count in §6 was observed in this session; the one test added in this pass, `mcp_audio_result_maps_audio_attachment_and_warns_on_an_unmapped_type`, is named in §3 and was executed. The full-suite sandbox-helper failures and the `src/core/daemon.rs` failure were not repaired — they are outside this assignment's files. The prior transport-size uncertainty has since been resolved at the MCP application seams; the remaining HTTP-client chunk-allocation caveat is stated in §7.

Verified 2026-12-04 (MCP response-bound follow-up). Re-read `src/mcp/mod.rs::MAX_MCP_MEDIA_BYTES`, `MAX_MCP_MEDIA_COUNT`, and `MAX_MCP_RESPONSE_BYTES`; `src/mcp/local.rs::read_mcp_line` and its exact-limit/over-limit tests; `src/mcp/remote.rs::collect_mcp_response_body`, its `post_json` call site, and exact-limit/over-limit tests; and P004 §14. Rechecked the arithmetic: 22,369,624 base64 bytes per 16,777,216-byte attachment × 4 + 1,048,576 bytes overhead = 90,527,072 bytes. The local/remote focused test filters, rustfmt check, and comment-budget guard passed as recorded in §6. The bound is an application-level collection limit; this verification does not claim a bound on HTTP-client allocations made before chunks are yielded. The §14 transport-below-media stop condition is not triggered. Earlier dated source-verification notes above describe the state at their respective passes and are retained as historical evidence.


2026-12-05 (orchestrator closure pass) — the orchestrator's gate ran on this tree. `CARGO_BUILD_JOBS=2 scripts/verify.sh full` runs `run_quick` first, and that tier exited 0: rustfmt, the generated-asset checks, every guard in `run_guards()` and `cargo check --workspace --all-targets --locked` all passed, and the run printed `==> Quick verification passed.`. The later stages of the same run passed as well: `cargo clippy --workspace --all-targets --locked -- -D warnings` exited 0, the sandbox-helper build exited 0, and `cargo nextest run --workspace --locked --profile ci` ran 18,727 tests with 18,727 passed (1 leaky) and 12 skipped. The run's last stage, the bounded feature pass, exited 100 on two tests in `codegg::lsp_test_support::lsp_completion_trajectory`; both fail identically at the baseline commit `1c40b84cb`, whose `src/core/daemon_documents.rs` already publishes the didOpen on its own task and reports `lsp_degraded: false`, so that stage was red before this work and is not red because of it. The record's own condition — the orchestrator's `quick` gate — is discharged; the old and new paragraphs are quoted verbatim in the correction block above. The full gate caught `clippy::manual_div_ceil` in `src/mcp/mod.rs` and `clippy::manual_is_multiple_of` in `src/mcp/protocol.rs`. Both were rewritten in the form clippy names, and the measured 90,527,072-byte budget is unchanged.
