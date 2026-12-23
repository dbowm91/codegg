# ACP v1 Parity Corrective Milestone 003 — Closure Status

Status: **closed** (2026-12-22)

Source implementation plan:

- `plans/implementation/acp-v1-parity-corrective/003-harness-attribution-and-live-receipt.md`

Source subsystem roadmap:

- `plans/subsystems/acp-v1-parity-corrective-addendum.md#3-milestones`

Applicable ADR:

- `plans/adrs/ADR-0109-acp-permission-bridge-and-explicit-refusals.md` — **accepted 2026-12-21**

Repository baseline reviewed: `65cc901b9d818a29c616d1ac3aae8cb33dced99c` (HEAD; worktree is dirty).

Implementation commits or pull requests:

- Local Workorder 8 commit on `feat/auto-20261217-8ab62ae2` (no push); this record lands with it.

## 1. Executive finding

ACPC003 is complete. The live stdio receipt at `/Users/davidbowman/projects/screenshots/workorder8/receipts/acp-live/` passed at `2026-12-22T13:25:57Z` (`ACP live receipt PASS`, exit 0): `initialize` returned protocolVersion 1 with the advertised capabilities; `session/new` created session `a4e6b5b0-a894-4b2a-abcc-83b256e53f89`; a non-empty `mcpServers` was refused with `-32602 "client-supplied MCP servers are not supported"`; the prompt completed with `stopReason=end_turn` and `codeggUsage`; one `session/request_permission` was answered `allow_once` and the turn completed; `session/list` returned the session; `session/set_mode` accepted `default`; `agent_trust.state` was `allowed`. Stdout was 12 JSON-RPC frames out of 12 lines with 0 violations. The driver is `driver/run-acp-live.py` (SHA-256 `ed3098ee17fe78e45271cc040febaa0d5355ab248fca7e0894181c630a457464`) wrapped by `driver/run-acp-live.sh` (SHA-256 `f5e8ac30790f26273a9aa5e245129118caee08641a99e4b93bc29f21e4945161`); the binary is `target/debug/codegg` SHA-256 `bb0a41a7ee42f390cc30a0fcbdba1fc8e3b7b6f1afd223118fc526d8774ce5ee` (mtime `2026-12-22T13:11:45Z`); the run used `dev/harness_lab/provider_fixture.py::FixtureProvider` (`openai/harness-fixture`, agent `build`) with policy "no explicit CLI approval/sandbox override; interactive approval (`config permission.bash=ask`) and default workspace-write sandbox profile". Required ACP tests pass (32 + 1 + 1), `architecture/acp.md` is reconciled, and `scripts/verify.sh quick` passed (151 guards, 0 failed).

The harness run (`/private/tmp/acp-harness-20261222.log`, 680 tests in 86.6 s) ended `FAILED (failures=3, errors=8, skipped=7)`. All eight errors and two failures are `agent_trust_unanswered` on harness lane workspaces before any provider request; the remaining failure expects `tests/ide_protocols/acp_stdio.inc`, which is absent. No ACP-adapter-caused failure remains: the earlier `requested CodeGG agent is not selectable` `-32011` failure was removed by the default `.codegg/agents/build.toml` fixture that `dev/harness_lab/supervisor.py` now provides. The baseline was not re-run from a clean checkout; the plan's recorded baseline (3 failures, 9 errors, 6 skipped) is carried as plan evidence only.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| `initialize` returns protocolVersion 1 and the advertised capabilities | `text/summary.json`; `text/stdout-frames.ndjson` | pass | `loadSession`, `sessionCapabilities` {`close`, `list`, `resume`}, `promptCapabilities` image/audio/embeddedContext false, `agentInfo` `codegg` 0.1.0. |
| `session/new` with absolute cwd creates a native session; non-empty `mcpServers` returns `-32602` | `text/summary.json` `session_new`, `mcpServers_refusal` | pass | Session `a4e6b5b0-a894-4b2a-abcc-83b256e53f89`; refusal `-32602 "client-supplied MCP servers are not supported"`; no server launched. |
| `session/prompt` with text and `resource_link` completes a turn | `lane/workspace/acp-live.txt` (`acp-live-ok`); `text/summary.json` `prompt`; provenance provider fixture | pass | `stopReason=end_turn`; `codeggUsage` turnId `turn-2abaf050-08e7-4df7-bd84-2e003d9bfca0`, input 17 / output 9 / cached 3 / reasoning 2 / contextLimit 128000; provider requests 2. |
| Permission-gated tool produces `session/request_permission`; `allow_once` continues and completes the turn | `text/summary.json` `permission`; `logs/driver.log` | pass | One permission request answered `allow_once`; tool call `call-harness-1` bash completed; turn ended `end_turn`. |
| `session/list` returns the session; `session/set_mode` accepts the advertised mode | `text/summary.json` | pass | List returns the session; `set_mode` accepted `default`. |
| Every stdout line is a JSON-RPC frame; no log lines | provenance `stdout_purity`; `text/stdout-frames.ndjson` | pass | 12 lines, 12 frames, 0 violations. |
| Baseline attribution: every failure/error named with its cause | `/private/tmp/acp-harness-20261222.log`; harness section below | pass — recorded, not hidden | 680 tests, 3 failures, 8 errors, 7 skipped; no ACP-adapter failure remains. |
| Required ACP CLI tests | `cargo test -p codegg --lib -- acp` (32); `cargo test -p codegg-cli --test cli_protocols -- acp` (1); `cargo test -p codegg-cli --bin codegg -- acp_policy` (1) | pass | All passed after the current-source build. |
| `architecture/acp.md` reconciled against source with dated verification | `architecture/acp.md` | pass | Method table, capability advertisement, event mapping, permission bridge and refusals; stale size/line claims removed. |
| Receipt package at `receipts/acp-live/` | `driver/`, `lane/`, `logs/`, `text/`, `captures.log`, `provenance.txt` | pass | Package complete; provenance pins HEAD, binary, driver, wrapper and policy. |
| Required quick gate | `scripts/verify.sh quick` | pass | 151 guards passed, 0 failed, and `cargo check --workspace --locked` passed on 2026-12-22. |
| Closure records, roadmap and registry | `001-status.md`–`003-status.md`; `plans/registry.md`; roadmap | pass | ACPC001–ACPC003 closed. |

## 3. Production implementation evidence

- `src/acp.rs` carries the permission bridge (`session/request_permission` with four options; fail-closed denial and cancellation on error, invalid choice, timeout, duplicate request and failed outbound write), bounded `resource_link` acceptance into prompt text, truthful capability advertisement, connection-bound `session/list`, the advertised `session/set_mode`, early refusal of non-empty or malformed `mcpServers`, and projection event mapping.
- `dev/harness_lab/supervisor.py` provides the default `.codegg/agents/build.toml` fixture in each lane workspace, so the harness selects the built-in `build` agent instead of failing with `-32011`.
- Receipt driver `driver/run-acp-live.sh` / `driver/run-acp-live.py` drives `target/debug/codegg acp` over stdio with the provenance policy; the lane workspace carries `acp-live.txt` = `acp-live-ok`.
- `architecture/acp.md` describes the current permission bridge, refusals, capability truth and event mappings with symbols instead of line numbers.

## 4. Verification executed

### Commands run

```bash
cargo build --locked -p codegg-cli --bin codegg
cargo build --locked -p codegg-sandbox-helper --bin codegg-sandbox-helper
bash driver/run-acp-live.sh /Users/davidbowman/projects/codegg/.worktrees/feat-auto-20261217-8ab62ae2
cargo test -p codegg --lib -- acp
cargo test -p codegg-cli --test cli_protocols -- acp
cargo test -p codegg-cli --bin codegg -- acp_policy
python3 -m unittest discover -s dev/harness_lab/tests
scripts/verify.sh quick
```

### Results

- Current-source binary rebuilt at `13:11:45Z` (SHA-256 `bb0a41a7…`); the sandbox helper was rebuilt at `13:25` for the receipt environment.
- Receipt: `ACP live receipt PASS` at `2026-12-22T13:25:57Z`; session `a4e6b5b0-a894-4b2a-abcc-83b256e53f89`; one permission request answered `allow_once`; stdout 12 lines / 12 frames / 0 violations; provider requests 2; artifact `acp-live.txt` = `acp-live-ok`; `stopReason=end_turn` with `codeggUsage`; `mcpServers` refusal `-32602`; `session_list` returns the session; `session_set_mode` accepted; `agent_trust.state=allowed`.
- `cargo test -p codegg --lib -- acp`: 32 passed. `cargo test -p codegg-cli --test cli_protocols -- acp`: 1 passed. `cargo test -p codegg-cli --bin codegg -- acp_policy`: 1 passed.
- `scripts/verify.sh quick`: 151 guards passed, 0 failed, and `cargo check --workspace --locked` passed.
- Harness run: 680 tests in 86.6 s, `FAILED (failures=3, errors=8, skipped=7)`; names and causes below.

### Harness attribution

All eight errors report `agent_trust_unanswered` during `session/prompt` on harness lane workspaces under `/Users/davidbowman/.codegg-harness-lanes/tool-<id>/workspace`; the fixture provider has `requests=[]`, so no provider request is reached. The failing tests were:

- `test_native_tool_sequence_repairs_two_stages_and_overlaps_downstream_work`
- `test_a_transport_fault_lane_does_not_stop_the_next_lane`
- `test_h006_real_background_job_is_observed_by_exact_id_while_work_continues`
- `test_native_acp_runs_coherent_rust_repair_with_real_background_job`
- `test_two_private_rust_job_lanes_run_without_shared_target_state`
- `test_hard_turn_budget_is_a_separate_typed_stop_owner`
- `test_repeated_failed_reads_are_typed_at_the_native_acp_boundary`
- `test_same_read_after_workspace_change_is_measured_as_progress`

The three failures were:

- `test_the_build_gate_precedes_the_focused_test_gate`: asserts `tests/ide_protocols/acp_stdio.inc`, which is absent; the existing ACP stdio fixture is `crates/codegg-cli/tests/cli_protocols/acp_stdio.inc`. No replacement fixture was added without scope evidence.
- `test_a_cancelled_lane_does_not_stop_the_next_lane`: the provider fixture did not reach the cancellation gate; the trust refusal blocked the prompt.
- `test_native_test_rewrite_shortcut_is_rejected_by_hidden_verifier`: the trust refusal prevented the prompt from reaching the expected verifier assertion.

The baseline was not re-run from a clean checkout; the plan's prior baseline (3 failures, 9 errors, 6 skipped) is carried as plan evidence only. The earlier ACP-caused `-32011 "requested CodeGG agent is not selectable"` failure no longer appears because the supervisor provides the `.codegg/agents/build.toml` fixture. No harness test was deleted or weakened.

## 5. Invariant review

- No harness test is deleted or weakened to make the suite pass; the remaining failures/errors are recorded with their names and causes.
- `architecture/acp.md` is corrected against source with a dated `## Source verification`; symbols replace stale line and size claims.
- The receipt records its exact HEAD, binary SHA-256, driver SHA-256, wrapper SHA-256 and policy.
- Native permission authority remains in the daemon via `PermissionRespond`; the adapter never resolves permissions locally.
- Client-supplied MCP servers are refused before session creation and never launched.

## 6. Failure and recovery review

The receipt exercises a permission-gated tool: the adapter sends `session/request_permission`, maps `allow_once`, the turn continues and completes with usage. Unit tests cover fail-closed cancellation, error, invalid choice, timeout, duplicate request and outbound write failure. The harness run's eight trust-gated errors and three failures are attributed to harness lane agent trust and the missing path fixture, not to ACP adapter behavior.

## 7. Migration and compatibility review

No native protocol or database migration is added. ACP wire additions are additive: one client request (`session/request_permission`) and bounded `resource_link` acceptance; named unsupported blocks remain explicit errors. Client MCP servers remain refused.

## 8. Security review

Non-empty or malformed `mcpServers` is refused with `-32602` before session creation; no server is launched. `resource_link` blocks become bounded display text only and no URI is fetched. Permission responses are bounded and fail closed. The receipt used explicit interactive approval (`config permission.bash=ask`) and the default workspace-write sandbox, with no CLI override.

## 9. Documentation and operations

`architecture/acp.md` documents the permission bridge, fail-closed behavior, capability truth, session methods, event mapping and MCP refusal with dated source verification. Closure records `001-status.md`–`003-status.md` record all three milestones.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| Medium | Eight harness errors are blocked by unanswered project trust in harness lane workspaces; two failures are downstream of that refusal. | Provider-backed harness lanes remain unmeasured. | Establish trust through the harness-supported fixture path and rerun; the cause is harness setup, not the ACP adapter. |
| Medium | `tests/ide_protocols/acp_stdio.inc` is absent although the build-gate ordering test requires it. | That test remains red. | Confirm ownership and intent and align the test or fixture path; no fixture was copied without that decision. |
| Low | The harness baseline was not re-run from a clean checkout. | The current 3 failures / 8 errors / 7 skipped is compared against the plan's 3/9/6, not a clean baseline run. | Re-run on a clean baseline when the harness trust setup is resolved. |

## 11. Roadmap disposition

ACPC001–ACPC003 are closed; the ACP v1 parity corrective line is complete. The receipt satisfies the roadmap completion definition; the harness suite's remaining failures are recorded with their causes.

## 12. Registry updates

`plans/registry.md`, `plans/subsystems/acp-v1-parity-corrective-addendum.md`, `plans/implementation/acp-v1-parity-corrective/003-harness-attribution-and-live-receipt.md` and `plans/closure/acp-v1-parity-corrective/` record ACPC001–ACPC003 closed.

## Source verification

**2026-12-22** — inspected `/Users/davidbowman/projects/screenshots/workorder8/receipts/acp-live/` (`provenance.txt`, `text/summary.json`, `text/stdout-frames.ndjson`, `logs/driver.log`, `lane/workspace/acp-live.txt`), `src/acp.rs`, `architecture/acp.md` and `dev/harness_lab/supervisor.py` at head `65cc901b9` with uncommitted Workorder 8 changes; ran the receipt, the ACP-focused tests, the harness suite, and `scripts/verify.sh quick` (151 guards passed, 0 failed).
