# Session Panel Milestone P002 — Closure Status

Status: closed — the MCP summary read, the daemon-backed Skills catalogue and the restart-then-attach acceptance item are in place, and the orchestrator-owned `scripts/verify.sh quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Source implementation plan:

- plans/implementation/session-panel-information-and-snippet/002-mcp-and-skills-sections.md

Source subsystem roadmap:

- plans/subsystems/session-panel-information-and-snippet-addendum.md

Repository baseline reviewed: 1c40b84cb1bfc1a881fc38324830e05c6ec455b9

Implementation commits or pull requests:

- None claimed. The shared worktree contains uncommitted implementation and concurrent work.


### Status correction 2026-12-05 — the quick gate is discharged

Old text:
> Status: conditionally closed — the MCP summary read, the daemon-backed Skills catalogue and the restart-then-attach acceptance item are in place; the orchestrator-owned `scripts/verify.sh quick` gate remains outstanding.

New text:
> Status: closed — the MCP summary read, the daemon-backed Skills catalogue and the restart-then-attach acceptance item are in place, and the orchestrator-owned `scripts/verify.sh quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Reason: The orchestrator-owned `scripts/verify.sh quick` gate was the only outstanding condition and the orchestrator’s `quick` gate discharges it.

### Status correction 2026-12-05 — the quick gate is discharged

Old text:
> P002 is **conditionally closed, not closed**. The status word is the orchestrator's: this record's §10 states that the registry is orchestrator-owned, and the orchestrator set P002's word to `conditionally closed` on 2026-12-04 because every acceptance item is now evidenced and the only remaining condition is the repository-wide gate. The MCP summary read and daemon-backed Skills catalogue are implemented. The restart-then-attach acceptance item is now covered by daemon_restart_followed_by_attach_rereads_and_rejects_stale_completion: it changes the fake daemon snapshot, invokes the forced refresh used by App::on_reconnect, verifies the second request and replacement rows, then replays the pre-restart completion and confirms it is rejected. This is a focused unit test simulating daemon replacement, not a live daemon process restart. An earlier broad sidebar filter run reported an unrelated snippet assertion failure; the follow-up full TUI library suite passed, and that broader filter was not rerun. See §4 and §10.

New text:
> Status: closed — the MCP summary read, the daemon-backed Skills catalogue and the restart-then-attach acceptance item are in place, and the orchestrator-owned `scripts/verify.sh quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Reason: `plans/closure/session-panel-information-and-snippet/002-status.md` §4 records `daemon_restart_followed_by_attach_rereads_and_rejects_stale_completion` and `scripts/verify.sh::run_quick`.

## 1. Executive finding

P002 is **conditionally closed, not closed**. The status word is the orchestrator's: this record's §10 states that the registry is orchestrator-owned, and the orchestrator set P002's word to `conditionally closed` on 2026-12-04 because every acceptance item is now evidenced and the only remaining condition is the repository-wide gate. The MCP summary read and daemon-backed Skills catalogue are implemented. The restart-then-attach acceptance item is now covered by daemon_restart_followed_by_attach_rereads_and_rejects_stale_completion: it changes the fake daemon snapshot, invokes the forced refresh used by App::on_reconnect, verifies the second request and replacement rows, then replays the pre-restart completion and confirms it is rejected. This is a focused unit test simulating daemon replacement, not a live daemon process restart. An earlier broad sidebar filter run reported an unrelated snippet assertion failure; the follow-up full TUI library suite passed, and that broader filter was not rerun. See §4 and §10.

### Exact corrections to the prior record

Old §1 claim: “post-edit focused cargo commands fail during compilation in concurrent root MCP/media changes, before test assertions run.”

Correction (2026-12-04): at that earlier check, the focused filters reached and passed their tests: the TUI MCP filter passed 7, the session-panel render filter passed 22, the root MCP filter passed 54, and the CLI package passed 2. The broader TUI sidebar filter reached assertions and reported 43 passed, 1 failed; the failure was the unrelated snippet assertion expecting Some("offline") but receiving Some("tui error: offline"). The earlier compile-blocker wording was stale. The follow-up full TUI library result is recorded in §4.

Old §1 claim: “No isolated-daemon 150x45 receipts or restart/request-count proof exists.”

Correction (2026-12-04): four receipts now exist and were visually reviewed: no-service and configured-disabled fixtures at both 150×45 and 240×45. At this check, the request-count unit test covered same-session binding and forced refresh, but the restart-then-attach test had not yet been added.

Follow-up (2026-12-04): daemon_restart_followed_by_attach_rereads_and_rejects_stale_completion now simulates daemon restart by changing the fake client snapshot and exercises the production forced-refresh path. It verifies a second request, removes the prior row, installs the new row, and rejects replay of the pre-restart completion by request id. The test does not stop or restart a daemon process.

Old §2 claim: “a focused older-daemon unknown-tag test was not found in crates/codegg-tui”.

Correction (2026-12-04): crates/codegg-tui/src/commands/mcp_sidebar.rs now has unknown_tag_refusal_renders_mcp_unavailable_not_empty, included in the passing MCP TUI filter. This verifies the refusal-to-unavailable UI mapping, not an end-to-end old-daemon wire session.

Old §2 claim: “No P002 receipts captured.”

Correction (2026-12-04): the four files listed in §4 are present, show the expected panel states, and have been visually inspected. The configured fixture shows eggsearch explicitly disabled; it is not evidence of a connected server.

Old §10 claim: the comment-budget check reports only tui_terminal_absence.inc.

Correction (2026-12-04): the current run reports two unlisted-file violations, src/server/scope.rs (42 comment lines) and crates/codegg-tui/tests/tui_render/session_panel_sections.inc (41 comment lines). Neither file nor the manifest was changed here.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| MCP read returns server name, origin, daemon-reported status and tool count; absent service is unavailable. | MCP request/handler source; passing MCP tests; no-service live receipt. | PARTIAL | The no-service and configured-disabled isolated fixtures are evidenced. No live connected server was exercised. |
| MCP header count matches displayed rows; rows are bounded and truncation is explicit. | Sidebar component tests; passing TUI MCP filter and session-panel render filter. | MET for component/render behavior | No three-server isolated-daemon frame was captured. |
| Status, origin and error text are truthful; unavailable is not rendered as zero. | MCP row/absence tests; unknown-tag refusal test; no-service and disabled-state receipts. | MET for tested and captured states | The configured live row is disabled, not connected. |
| Older-daemon refusal, transport failure, unexpected response and missing service render unavailable. | snapshot_from_response; unknown_tag_refusal_renders_mcp_unavailable_not_empty; missing-service receipt. | PARTIAL | The unknown-tag mapping is unit-tested. No old-daemon end-to-end or live transport-failure run was performed. |
| Fetch is not per frame; unchanged binding deduplicates; reconnect refreshes; stale completion cannot replace a new session. | unchanged_binding_deduplicates_fetch_and_forced_refresh_reloads; daemon_restart_followed_by_attach_rereads_and_rejects_stale_completion; stale_mcp_completions_are_dropped_after_a_session_switch; production binding and reconnect call sites. | MET for the tested unit paths | The new test simulates daemon state replacement with two named snapshots, asserts the second request and wholesale row replacement, and verifies the pre-restart request id cannot overwrite the new answer; it does not restart a live daemon process. |
| Skills catalogue is bounded, source-labelled, distinguishes unavailable/empty, and does not claim a loaded count. | Daemon catalogue request and sidebar render; passing session-panel render filter; both live receipts show Skills (12). | PARTIAL | Live reads show the catalogue is present; no restart/rebind integration test was performed. The source is the daemon catalogue, not AgentState.snapshot. |
| Required P002 session-panel render filter passes. | cargo test -p codegg-tui --test tui_render --locked -- session_panel. | MET for this filter | 22 passed, 0 failed. An earlier broader sidebar filter had an unrelated snippet failure; it was not rerun in the follow-up. |
| Two isolated-daemon receipts exist at 150×45, one without MCP service and one with an MCP server configured. | The no-service and configured-disabled receipts listed in §4. | MET for the requested configured/no-service states | The configured state is explicitly disabled eggsearch; it is not called connected. Two additional 240×45 receipts were captured. |

## 3. Production implementation evidence

- crates/codegg-tui/src/commands/mcp_sidebar.rs factors response handling through snapshot_from_response. Its unknown_tag_refusal_renders_mcp_unavailable_not_empty test exercises a refusal response. unchanged_binding_deduplicates_fetch_and_forced_refresh_reloads covers same-session deduplication and forced refresh. daemon_restart_followed_by_attach_rereads_and_rejects_stale_completion changes the CountingMcpClient snapshot between reads, verifies the production forced refresh requests the new answer, and confirms a replayed old request id is rejected.
- crates/codegg-tui/src/components/sidebar.rs applies MCP snapshots with session/request identity checks and renders unavailable rather than an empty table when the read fails. stale_mcp_completions_are_dropped_after_a_session_switch covers stale-session rejection.
- The Skills section reads the daemon catalogue through crates/codegg-tui/src/commands/skills_sidebar.rs::refresh_for_binding and the daemon-side catalogue handler, not AgentState.snapshot. It renders unavailable, empty, or bounded rows as distinct states and does not report a loaded-skill count.
- The four TUI images are stored under plans/closure/session-panel-information-and-snippet/receipts/. At 150×45 and 240×45, the no-service frame shows “MCP servers unavailable”; the configured fixture shows “MCP Servers (1)” and “eggsearch · disabled”; all four show “Skills (12)”. The prompt itself ended with “Provider '' not found”; the frame demonstrates panel state, not successful model output.

## 4. Verification executed

### Focused tests and build

- cargo test -p codegg-tui --lib --locked mcp — PASS: 7 passed, 0 failed.
- cargo test -p codegg-tui --test tui_render --locked -- session_panel — PASS: 22 passed, 0 failed.
- cargo test -p codegg --lib --locked mcp — PASS: 54 passed, 0 failed.
- cargo test -p codegg-cli --locked — PASS: 2 passed, 0 failed.
- cargo build -p codegg-cli --bin codegg --locked — PASS.
- target/debug/codegg validate --config "$PWD/target/p002-live/no-service.jsonc" — PASS.
- target/debug/codegg validate --config "$PWD/target/p002-live/disabled-server.jsonc" — PASS.
- target/debug/codegg --help and tui-test agent-context — PASS.

### Follow-up test for restart/attach gap (2026-12-04)

- cargo test -p codegg-tui --lib --locked daemon_restart_followed_by_attach_rereads_and_rejects_stale_completion — PASS, exit 0: 1 passed, 0 failed.
- cargo test -p codegg-tui --lib --locked mcp_sidebar — PASS, exit 0: 3 passed, 0 failed.
- cargo test -p codegg-tui --lib --locked — PASS, exit 0: 3,653 passed, 0 failed, 1 ignored. No failure was in a file changed for this follow-up.
- rustfmt --edition 2021 --check crates/codegg-tui/src/commands/mcp_sidebar.rs — PASS, exit 0.
- python3 scripts/check_comment_budget.py — FAIL, exit 1: two R4 unlisted-file findings, src/server/scope.rs (42 comment lines) and crates/codegg-tui/tests/tui_render/session_panel_sections.inc (41 comment lines); neither is owned or changed here.
- python3 scripts/rust_test_scan.py --validate — PASS, exit 0: test attributes reconcile with parsed functions and macro templates (residual 0); no mask newline mismatches.

### Broader and guard results

- An earlier cargo test -p codegg-tui --lib --locked sidebar run reported 43 passed, 1 failed on the unrelated snippet assertion: expected Some("offline"), got Some("tui error: offline"). This broader filter was not rerun during the follow-up; the required full TUI library run passed. No snippet code was changed.
- python3 scripts/check_comment_budget.py — FAIL: R4 reports src/server/scope.rs with 42 comment lines over the 20-line unlisted-file floor, and crates/codegg-tui/tests/tui_render/session_panel_sections.inc with 41 comment lines over that floor. No manifest or unrelated owner file was changed.
- scripts/verify.sh quick and scripts/verify.sh scoped — NOT RUN, as instructed.

### Live isolated-daemon TUI evidence

The no-service and explicitly disabled eggsearch fixtures validated. After each TUI session was bound, text checks confirmed the MCP state and Skills (12); both sessions were also resized and checked at 240×45. The frames were visually reviewed. The harmless prompt could not complete because the active configuration reports Provider '' not found.

- plans/closure/session-panel-information-and-snippet/receipts/p002-mcp-no-service-150x45.png — no service, 150×45.
- plans/closure/session-panel-information-and-snippet/receipts/p002-mcp-configured-150x45.png — eggsearch explicitly disabled, 150×45.
- plans/closure/session-panel-information-and-snippet/receipts/p002-mcp-no-service-240x45.png — no service, 240×45.
- plans/closure/session-panel-information-and-snippet/receipts/p002-mcp-configured-240x45.png — eggsearch explicitly disabled, 240×45.

## 5. Invariant review

1. The MCP header count is based on displayed rows; component tests cover the bound and remainder.
2. Unavailable and authoritative empty states are distinct; the no-service receipt shows unavailable rather than zero.
3. MCP status and origin are taken from the daemon DTO, not inferred from successful request completion.
4. Skills data comes from the daemon catalogue. Unavailable and empty remain distinct; the rendered header counts shown rows, and no loaded-skill count is shown.
5. Requests are initiated at binding/refresh boundaries, not in the rendering path. The new unit test proves that a changed fake-daemon snapshot is fetched by forced attach refresh, replaces the old row, and survives stale-completion replay; no live daemon process restart was run.
6. Session/request identity prevents stale MCP completion from replacing the current session; the stale-completion test passed in the MCP-focused filter.
7. No key, activation behavior, or mutation command was added by this bounded change.

## 6. Failure and recovery review

Missing MCP service, refusal, unexpected response, and transport failure map to unavailable in the TUI response adapter. An unchanged session binding is deduplicated; forced refresh performs another request; stale completions are rejected after a session switch. The new test models daemon restart by changing the fake daemon answer, then verifies post-restart request count, replacement rows, and request-id rejection. A real daemon process restart followed by attach/reconnect was not exercised.

## 7. Migration and compatibility review

The MCP request/response additions are additive and do not require storage migration. The unknown-tag refusal test confirms the TUI maps the peer refusal to unavailable. No end-to-end old-daemon session was run. Skills refusal handling is covered by the Skills command's corresponding unknown-request test; no wire compatibility session was run for it either.

## 8. Security review

This change adds read-only MCP summary and Skills catalogue display paths; no mutation command or secret-bearing MCP tool definitions are shown in these sidebar rows. No separate security audit was run during this evidence correction.

## 9. Documentation and operations

plans/.doc-patches/P002.md remains an unapplied proposal; its status header now records the restart-then-attach unit test and its limits. No shared architecture or user-facing documentation was edited as part of this P002 follow-up. Other shared-document work in the worktree is not attributed to P002 here.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| Low | The restart/attach case is covered by a unit test that simulates changed daemon state; it does not stop and restart a live daemon process. | The focused test verifies production forced-refresh request count, response replacement, and the request-id guard, but not process lifecycle wiring end to end. | The assigned acceptance item is met; live-process evidence is separate if requested. |
| Low | An earlier broad sidebar filter failed on an unrelated snippet assertion; the current full TUI library suite passed and that filter was not rerun. | The earlier filter failure was not confirmed in this follow-up. | Resolve only if it reproduces; no snippet work was in scope. |
| Low | The comment-budget guard reports two unlisted files outside this bounded ownership. | The current global comment-budget check is red. | Their owners should disposition the findings; do not adjust the manifest in this P002 change. |

## 11. Roadmap disposition

P002 is **conditionally closed, not closed**. The configured/no-service live reads and focused render tests are evidenced, and the formerly missing restart-then-attach acceptance test now passes using two daemon snapshots and the production forced-refresh path. This record does not claim a live daemon process restart. The status word is the orchestrator's, set on 2026-12-04; the registry is orchestrator-owned.

## 12. Registry updates

No registry or roadmap status was changed by this worker; the registry is orchestrator-owned, and the orchestrator set P002's registry row to `conditionally closed` on 2026-12-04 to match this record. No dependency was unblocked by this work.

## Source verification

Rechecked 2026-12-04 against plans/implementation/session-panel-information-and-snippet/002-mcp-and-skills-sections.md §§10, 11, 13 and 15; plans/registry.md; crates/codegg-tui/src/commands/mcp_sidebar.rs::snapshot_from_response, unknown_tag_refusal_renders_mcp_unavailable_not_empty and unchanged_binding_deduplicates_fetch_and_forced_refresh_reloads; crates/codegg-tui/src/components/sidebar.rs MCP read identity and stale completion test; crates/codegg-tui/src/commands/skills_sidebar.rs daemon-catalogue request and refusal mapping; the focused-test results listed in §4; the comment-budget output; and visual inspection of all four receipt images listed in §4. No scripts/verify.sh command was run.

Follow-up source verification (2026-12-04): rechecked crates/codegg-tui/src/commands/mcp_sidebar.rs::refresh_for_session, apply_mcp_servers_loaded, CountingMcpClient, mcp_snapshot and daemon_restart_followed_by_attach_rereads_and_rejects_stale_completion; crates/codegg-tui/src/app/project_session.rs::App::on_reconnect; crates/codegg-tui/src/components/sidebar.rs::SidebarWidget::begin_mcp_server_read, apply_mcp_server_read and set_mcp_servers; and the P002 plan's §10 and §13. The test simulates daemon replacement; it does not restart a live daemon process. The follow-up command results are recorded in §4.


2026-12-05 (orchestrator closure pass) — the orchestrator's gate ran on this tree. `CARGO_BUILD_JOBS=2 scripts/verify.sh full` runs `run_quick` first, and that tier exited 0: rustfmt, the generated-asset checks, every guard in `run_guards()` and `cargo check --workspace --all-targets --locked` all passed, and the run printed `==> Quick verification passed.`. The later stages of the same run passed as well: `cargo clippy --workspace --all-targets --locked -- -D warnings` exited 0, the sandbox-helper build exited 0, and `cargo nextest run --workspace --locked --profile ci` ran 18,727 tests with 18,727 passed (1 leaky) and 12 skipped. The run's last stage, the bounded feature pass, exited 100 on two tests in `codegg::lsp_test_support::lsp_completion_trajectory`; both fail identically at the baseline commit `1c40b84cb`, whose `src/core/daemon_documents.rs` already publishes the didOpen on its own task and reports `lsp_degraded: false`, so that stage was red before this work and is not red because of it. The record's own condition — the orchestrator's `quick` gate — is discharged; the old and new paragraphs are quoted verbatim in the correction block above. 
