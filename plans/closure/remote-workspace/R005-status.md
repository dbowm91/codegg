# Remote Workspace Milestone R005 — Closure Status

Status: closed — the live LAN host and OpenScale execution receipt is carried to repos-panel RP003 (see §10 and §13)

Source implementation plan:

- `plans/implementation/remote-workspace/R005-tool-call-wire-and-forwarding.md`

Source subsystem roadmap:

- `plans/subsystems/remote-workspace-and-ssh-execution-roadmap.md` §7 (R005)

Repository baseline reviewed: `7bc13e813` (WP-D; WP-E adds docs, guards and this closure on top)

Implementation commits:

- `c923cfd60` — WP-A: node wire invoke/cancel/invoke_status/fetch_output/directory RPCs, invocation registry and real-registry dispatch
- `ab8457534` — WP-B: tool remote classes, proxy/refusal registry, classification guard and broker integration
- `8ab10e943` — WP-C: remote execution binding through turns, sessions and subagents
- `7bc13e813` — WP-D: reconnect/resume and remote directory browse daemon RPC
- WP-E — architecture/docs/skills, guard wiring, banked baselines, this closure and the RP003 handoff

## 1. Executive finding

R005 is complete as the **daemon/node/protocol execution contract**. The node runs
`invoke`, `cancel`, `invoke_status`, `fetch_output`, `directory.list` and
`directory.create` against its real `ToolRegistry`; every production `Tool`
declares exactly one ADR-0072 D8 remote class enforced by a static guard with its
self-test; the coordinator builds remote proxy registries whose calls still pass
through `ToolBroker`; remote sessions, turns and delegated subagents bind a
`RemoteExecutionBinding` and never touch local disk; a dropped connection
reconnects and resumes the same invocation id without double execution; and
`ReposDirectoryList`/`ReposDirectoryCreate` accept an additive `host_id` that
forwards bounded directory RPCs to the node.

R005 deliberately lands **no `/ssh` box and no `/repos` remote add flow**: those are
repos-panel RP003 and consume this contract. All R005 evidence is deterministic — a
real Unix-socket node runtime rooted at temporary workspaces, scripted node
connections over in-memory transports, and scripted host connections — with no live
LAN host and no live OpenScale session. Per plan §15 the manual live receipt is
executed under RP003; it is recorded here as the one carried condition rather than
claimed.

## 2. Requirement-to-evidence matrix

| Plan §13 acceptance criterion | Evidence | Result | Notes |
|---|---|---|---|
| 1. Node `invoke`/`cancel`/output bounds execute real tools on the remote host; frames bounded, overflow fetchable, cancellation kills a forking process group, duplicate invocation ids resume/replay without double execution | `crates/codegg-node-protocol/src/lib.rs` (`CAPABILITIES`, `Method`, `InvokeParams`, `InvokeResult`, bounds); `src/node/unix.rs` (`InvocationRegistry`, `StoredOutput`, `prepare_outputs_dir`, `directory_list`, `directory_create`); 11 node-protocol tests and 25 `node::unix::tests` including `invoke_read_and_bash_execute_through_real_registry`, `duplicate_invoke_replays_result_and_conflicting_arguments_are_refused`, `cancel_kills_forking_process_group_and_reports_acknowledged`, `oversized_inline_output_spills_to_private_artifact_and_fetches_in_chunks`, `disconnect_mid_invocation_resumes_same_invocation_once`, `invocation_registry_dedupes_conflicts_and_prunes_expired_artifacts`, `output_storage_honors_inline_artifact_and_size_bounds`, `fetch_output_chunks_respect_utf8_boundaries` | pass | Deterministic node runtime; no live host |
| 2. Coordinator proxy registry exposes forwarded tools with matching metadata through ToolBroker; every tool has one remote class and an unclassified tool fails the build/guard | `src/tool/mod.rs` (`Tool::remote_class`, `ToolRegistry::into_remote_registry`, `ToolRegistry::is_remote`); `src/tool/remote.rs` (`RemoteToolClass`, `RemoteProxyTool`, `RemoteRefusalTool`, `descriptor_for_tool`, `registry_remote_tool_descriptors`); `scripts/check_remote_tool_classification.py` self-test 5/5 and plain OK, wired in `scripts/verify.sh` and CI; 10 `tool::remote::tests` including `remote_registry_exposes_node_metadata_and_refuses_non_forwarded_classes`, `broker_denies_unverified_and_malformed_proxy_calls_before_node_dispatch`, `forwarded_read_write_and_bash_run_on_node_and_leave_local_disk_untouched`; `check_tool_broker_boundary.py` pass with recorded `src/node/unix.rs` exception | pass | ToolBroker remains the sole production boundary; unclassified tools fail the guard |
| 3. A registered remote workspace can launch/run a session turn and subagent child using remote tools; local disk untouched; model, permissions, audit and sessions stay coordinator; remote roots never become local `PathBuf` | `src/core/remote_execution.rs` (`RemoteExecutionBinding`, `coordinator_template_execution`) 3 tests; `src/core/session_runtime.rs` remote target helpers; `src/core/daemon_turns.rs` 40 tests including `remote_turn_binds_remote_execution_without_local_trust_and_attaches_live_node`, `remote_turn_refuses_when_the_node_attach_fails_before_the_agent_run`, `remote_turn_refuses_specialized_agent_before_claiming_the_session`, `remote_repository_options_and_launch_use_remote_root_without_local_paths`; `src/agent/worker.rs` 30 tests including `remote_subagent_executes_on_node_without_touching_local_paths`, `remote_subagent_request_with_a_local_workspace_root_is_refused`, `specialized_agent_is_refused_on_a_remote_host_before_provider_entry`; `check_project_catalog_invariants.py` 9/9 | pass | Remote worktree placement refused (`remote_worktree_r006_dependency`); specialized agents refused (`remote_agent_unsupported`) |
| 4. Disconnect/reconnect resumes the same invocation id; node loss returns typed failure; no local fallback | `src/tool/remote.rs` (`RemoteProxyTool::resume_after_disconnect`, `fetch_artifact`, reconnect/status/fetch timeouts) tests `proxy_resumes_the_same_invocation_id_after_a_disconnect` and `proxy_reports_a_lost_invocation_without_re_executing_on_a_restarted_node`; `src/core/remote_hosts.rs` (`SupervisorAttachmentReconnector`, `RemoteHostInner::reconnect_attachment`) 23 tests including `attachment_reconnector_reattaches_on_a_fresh_connection_after_loss`; node test `disconnect_mid_invocation_resumes_same_invocation_once` | pass | Status-first then same-id resume only while running; a missing invocation maps to a typed lost error and is never re-executed |
| 5. Remote directory list/create RPC (local handled daemon-side) supports the RP003 add flow with home start, canonicalization, bounds and typed errors | `crates/codegg-protocol/src/core.rs` and `dto.rs` additive `host_id: Option<String>` with `serde(default)`; `src/core/daemon_repos.rs` (`remote_directory_connection`, `remote_directory_list`, `remote_directory_create`, `remote_directory_transport_error`, `validate_directory_name`); node `directory_list`/`directory_create`; 384 `codegg-protocol` tests including `repos_directory_requests_default_host_id_and_round_trip_remote`; `core::remote_hosts::tests` (23) including `repos_directory_requests_forward_to_the_node_and_map_typed_errors`; `node::unix` directory tests (`directory_rpc_lists_creates_and_reports_typed_errors`, `directory_list_without_path_starts_at_node_home`, `directory_listing_caps_entries_and_sets_truncated`); `core_daemon repos_panel` 4 passed; `codegg-tui --lib repos` 51 passed | pass | Node home default, canonicalization, 500-entry cap, 255-byte name cap, separators/`.`/`..`/control characters refused, create audited with `remote.host_id` |
| 6. Focused tests, guard self-tests, `scripts/verify.sh quick` and docs/closure evidence pass; no `scripts/verify.sh full` | Focused test logs, rerun `guards.log`, `quick.log` under `/Users/davidbowman/projects/screenshots/workorder5/receipts/r005-tool-wire/`; `scripts/verify.sh quick` exit 0 after sanctioned banking; `scripts/verify.sh full` not run; this record | pass | macOS-only; no hosted CI or live lane |

## 3. Production implementation evidence

- `crates/codegg-node-protocol/src/lib.rs` — `CAPABILITIES` (`lifecycle`, `invoke`,
  `cancel`, `directory`), `Method` (`invoke`, `cancel`, `invoke_status`,
  `fetch_output`, `directory.list`, `directory.create`), `InvokeParams`,
  `InvokeResult`, `InvocationState`, `CancelResult`, `FetchOutputParams`/`Result`,
  `DirectoryListParams`/`Result`, `DirectoryCreateParams`/`Result`,
  `RemoteToolDescriptor`, bounds (`MAX_FRAME_BYTES` 1 MiB, `MAX_INVOCATION_ID_BYTES`
  128, `MAX_TOOL_NAME_BYTES` 128, `DEFAULT_INVOKE_TIMEOUT_MS` 120 s,
  `MAX_INVOKE_TIMEOUT_MS` 3,600,000, `DEFAULT_MAX_INLINE_OUTPUT_BYTES` 64 KiB,
  `MAX_INLINE_OUTPUT_BYTES` 512 KiB, `MAX_ARTIFACT_OUTPUT_BYTES` 16 MiB,
  `MAX_OUTPUT_CHUNK_BYTES` 128 KiB, `MAX_DIRECTORY_ENTRIES` 500,
  `MAX_DIRECTORY_PATH_BYTES` 4096, `MAX_DIRECTORY_NAME_BYTES` 255), error classes
  `invocation_conflict` and `artifact_too_large`.
- `src/node/unix.rs` — `InvocationRegistry` keyed by `(root, invocation_id)` with
  `arguments_digest` dedupe/conflict, `prune_locked`, `cancel_all`;
  `INVOCATION_TTL` 600 s, `MAX_RETAINED_INVOCATIONS` 512; `StoredOutput::Inline`/
  `Artifact`, `prepare_outputs_dir` private 0600 artifacts; process-group cancel with
  `CANCEL_ACK_WAIT` 3 s and `CANCEL_CLEANUP_GRACE` 10 s; `directory_list`/
  `directory_create` with node home, canonicalization and typed errors;
  `execute_structured` is the guard's single recorded node exception.
- `src/tool/mod.rs` — required `Tool::remote_class()` (no default),
  `ToolRegistry::into_remote_registry`, `ToolRegistry::is_remote`,
  `ToolRegistry::remote_attachment`; the remote registry clears the local default
  working directory.
- `src/tool/remote.rs` — `RemoteToolClass::{Forwarded, ForwardedProcess,
  CoordinatorOnly, PerTarget, MustRefuse}`, `RemoteProxyTool`, `RemoteRefusalTool`
  (`ToolError::Disabled`), `RemoteRegistryError`, `RemoteAttachment`,
  `RemoteAttachmentIdentity`, `RemoteReconnectError`, `RemoteAttachmentReconnector`,
  `descriptor_for_tool`, `registry_remote_tool_descriptors`; proxy invoke/cancel/
  status/fetch/resume, bounded chunked artifact fetch; `REMOTE_RECONNECT_WAIT` 20 s,
  `REMOTE_STATUS_TIMEOUT` 10 s, `REMOTE_FETCH_TIMEOUT` 30 s,
  `REMOTE_INVOKE_RESPONSE_GRACE` 15 s, `REMOTE_CANCEL_ACK_TIMEOUT` 5 s,
  `REMOTE_CANCEL_OBSERVE_GRACE` 5 s.
- `src/core/remote_hosts.rs` — `SupervisorAttachmentReconnector`,
  `RemoteHostInner::reconnect_attachment`, `attach_workspace`, typed reconnect error
  mapping, and directory request forwarding through the host connection.
- `src/core/remote_execution.rs` — `RemoteExecutionBinding::{from_attachment, resolve,
  validate_execution, workspace_path_policy, remote_registry}`,
  `RemoteExecutionResolveError`, `coordinator_template_execution`.
- `src/core/session_runtime.rs`, `src/core/daemon_turns.rs`, `src/agent/worker.rs` —
  remote session target (`is_remote`, `local_workspace_root`, `display_directory`, empty
  local root), turn admission refusals (`remote_workspace_attach_*`,
  `remote_execution_binding_invalid`, `remote_agent_unsupported`,
  `remote_worktree_r006_dependency`), `SubAgentRequest.remote_execution` with worker
  validation, coordinator template scratch and cancellation propagation.
- `crates/codegg-protocol/src/core.rs` + `dto.rs` — additive `host_id` on
  `ReposDirectoryList`/`ReposDirectoryCreate` and `ReposDirectoryListDto.host_id`;
  `src/core/daemon_repos.rs` — local path unchanged, remote directory connection/list/
  create, home handling, name validation, typed errors, `remote.host_id` audit.
- `crates/codegg-tui/src/commands/repos.rs`, `app/state/repos.rs`,
  `components/dialogs/repos.rs` — literal updates for the additive directory field;
  `tests/core_daemon/repos_panel.inc` remote coverage.
- `scripts/check_remote_tool_classification.py` — guard and self-test wired in
  `scripts/verify.sh` (self-test + plain) and `.github/workflows/ci.yml`;
  `scripts/check_tool_broker_boundary.py` records the node runtime exception;
  `docs/writer-disposition.toml` notes updated; `AGENTS.md` guard row added.

## 4. Verification executed

Locally on `darwin` (macOS) in this worktree. Logs are in
`/Users/davidbowman/projects/screenshots/workorder5/receipts/r005-tool-wire/`
(`summary.txt`, 15 per-command logs, `guards.log`, `quick.log`):

| Command | Result |
|---|---|
| `cargo test -p codegg-node-protocol` | 11 passed, 0 failed |
| `cargo test -p codegg-protocol` | 384 passed, 0 failed |
| `cargo test -p codegg-core --lib remote_host` | 2 passed, 0 failed |
| `cargo test -p codegg-core --lib workspace` | 40 passed, 0 failed |
| `cargo test -p codegg-core --lib project_catalog` | 22 passed, 0 failed |
| `cargo test -p codegg-core --lib authorization` | 28 passed, 0 failed |
| `cargo test -p codegg-core --test core_session remote` | 3 passed, 0 failed |
| `cargo test -p codegg --lib tool::remote::tests` | 10 passed, 0 failed |
| `cargo test -p codegg --lib core::remote_hosts::tests` | 23 passed, 0 failed |
| `cargo test -p codegg --lib core::remote_execution::tests` | 3 passed, 0 failed |
| `cargo test -p codegg --lib core::daemon_turns::tests` | 40 passed, 0 failed |
| `cargo test -p codegg --lib agent::worker::` | 30 passed, 0 failed |
| `cargo test -p codegg --lib node::unix::tests` | 25 passed, 0 failed |
| `cargo test -p codegg --test core_daemon repos_panel` | 4 passed, 0 failed |
| `cargo test -p codegg-tui --lib repos` | 51 passed, 0 failed |

Guard results (recorded in `guards.log`):

- `check_remote_tool_classification.py --self-test` — 5 checks passed (compliant tree
  accepted; injected unclassified tool, unknown remote class and default trait body
  each rejected; unmodified tree still passes).
- `check_remote_tool_classification.py` — `OK: every production Tool declares one
  ADR-0072 D8 remote class.`
- `check_remote_trust_policy.py --self-test` and plain — pass.
- `check_project_catalog_invariants.py` — 9/9 pass.
- `check_tool_broker_boundary.py` — pass; recorded exceptions `src/permission/reviewer.rs`
  and `src/node/unix.rs` (R005 execution-node invocation runtime, ADR-0072 D5).
- `check_execution_ownership.py`, `check_writer_disposition.py` (77 roots, 19 tools,
  45 modules), `check_comment_budget.py`, `check_test_portfolio.py` (19,975 functions,
  ceiling 19,975, banked 2026-12-20 at `8ab10e9437bb`), `check_doc_budget.py`
  (AGENTS.md 25,265 / 32,768 bytes, 28/28 skills indexed) — pass.
- `check_first_party_skills.py` — pass after the sanctioned
  `python3 scripts/check_first_party_skills.py --bank` (28 skills, 351,160 bytes).
- `scripts/verify.sh quick` — first run exposed one failure: `audit_legibility.py`
  measured AGENTS.md at 25,265 bytes against the 25,188 ceiling because WP-E added
  the new guard row; fixed with the sanctioned `python3 scripts/audit_legibility.py --bank`
  (visible diff in `docs/legibility-baseline.toml`); the rerun `scripts/verify.sh quick` passed 151 guards, 0 failed in 95.7s (exit 0).

**Not run:** `scripts/verify.sh full`, hosted CI, a live SSH/LAN host, the Windows
lane, and any release binary. A separate pre-existing unrelated `codegg-tui` test
compile failure (`frontend_parity/tui_reconstruction.inc` referencing removed
`SidebarWidget.agent_runs`/`run_groups`) prevents `cargo check --workspace --tests`
from completing; it is untouched by R005 and outside `quick`.

## 5. Invariant review

- **Node holds no approval, policy, audit, session, store or scheduler authority**
  (ADR-0072 D1–D9). The node executes against its real `ToolRegistry` and returns
  typed results; `check_tool_broker_boundary.py` names `src/node/unix.rs` as the one
  recorded execution-substrate exception.
- **ToolBroker remains the sole production tool-call boundary.** Proxy tools are
  ordinary registered tools executed through the broker;
  `broker_denies_unverified_and_malformed_proxy_calls_before_node_dispatch` proves
  unverified or malformed calls never reach the node; the local `ctx.cwd.is_dir()`
  path precheck is skipped only when `registry.is_remote()`.
- **Every production tool declares exactly one remote class.** `Tool::remote_class`
  has no default and `check_remote_tool_classification.py` rejects an injected
  omission, unknown class or default trait body in its self-test.
- **Remote roots never become local `PathBuf`.** `RemoteExecutionBinding` requires
  the exact remote target and an empty local workspace root;
  `workspace_path_policy` carries remote text with empty local fields;
  `ResolvedWorkspacePath::Remote` still refuses local conversion
  (`RemoteTargetNotLocal`); `check_project_catalog_invariants.py` 9/9.
- **Local-only classes cannot run locally in a remote session.**
  `CoordinatorOnly` tools stay local; `PerTarget` and `MustRefuse` tools become
  `RemoteRefusalTool` returning `ToolError::Disabled`; no forwarded call falls back
  to local execution.
- **Output is bounded and private.** Inline output is bounded (64 KiB default,
  512 KiB max), overflow spills to a private node artifact (16 MiB max, 0600 files
  in the private node directory), fetched in bounded chunks with UTF-8-safe cuts,
  and output beyond the artifact bound is a typed `artifact_too_large` refusal, never
  silent truncation.
- **Invocation identity is stable and idempotent.** The coordinator derives the
  invocation id from a valid `ctx.invocation_key` or a fresh UUID; the node keys
  entries by `(root, invocation_id)`, digests arguments, replays/rejoins identical
  duplicates, refuses conflicting arguments, prunes after 600 s and caps retained
  entries at 512; shutdown cancels all active invocations.

## 6. Failure and recovery review

- **Duplicate delivery/idempotency** — node tests
  `duplicate_invoke_replays_result_and_conflicting_arguments_are_refused` and
  `invocation_registry_dedupes_conflicts_and_prunes_expired_artifacts`; proxy test
  `proxy_uses_stable_invocation_ids_and_multiplexes_concurrent_calls`.
- **Cancellation races** — `cancel_kills_forking_process_group_and_reports_acknowledged`
  proves a forking command leaves no orphan and the acknowledgement is honest;
  `proxy_cancellation_sends_cancel_and_pre_dispatch_cancel_skips_node`;
  `remote_subagent_cancellation_cancels_the_node_invocation`; racing completion
  returns the observed result.
- **Disconnect and reconnect** — `disconnect_mid_invocation_resumes_same_invocation_once`,
  `proxy_resumes_the_same_invocation_id_after_a_disconnect`,
  `attachment_reconnector_reattaches_on_a_fresh_connection_after_loss`; resume is
  status-first and reissues only a running invocation with the same id.
- **Node restart / lost invocation** — the invocation registry is runtime-only;
  `proxy_reports_a_lost_invocation_without_re_executing_on_a_restarted_node` proves a
  typed transport error is returned and the tool is not executed a second time.
- **Stale attachment/binding** — `remote_turn_refuses_when_the_node_attach_fails_before_the_agent_run`
  and `from_attachment_refuses_identity_mismatch_with_typed_codes` refuse before
  model or tool progress; a missing remote workspace or deleted host refuses with
  typed codes.
- **Malformed or unauthorized input** — `remote_registry_rejects_bad_node_descriptors`,
  `invoke_refuses_missing_attachment_tool_and_maps_tool_failure`, broker denial test,
  directory name/path validation (`repos_directory_invalid_path`,
  `repos_directory_invalid_name`, `remote_directory_invalid_request`), and typed
  error mapping for every node failure class.
- **Contention and resource release** — proxy multiplexes concurrent calls over one
  connection; node connection/attachment/frame counts and error message sizes are
  bounded (`MAX_CONNECTIONS` 32, `MAX_ATTACHMENTS` 128,
  `MAX_ERROR_MESSAGE_BYTES` 16 KiB); expired invocations and artifacts are pruned;
  node shutdown cancels all active invocations.
- **Bounded output** — `oversized_inline_output_spills_to_private_artifact_and_fetches_in_chunks`,
  `output_storage_honors_inline_artifact_and_size_bounds`,
  `fetch_output_chunks_respect_utf8_boundaries`,
  `proxy_fetches_chunked_artifact_and_rejects_oversized_artifacts`.

## 7. Migration and compatibility review

No SQL migration is added by R005; R003's v107 `remote_host` layout is unchanged and
runtime output artifacts are never persisted. The node wire adds capabilities
`invoke`, `cancel` and `directory` alongside `lifecycle`; `validate_capabilities`
keeps unknown-capability refusal and no API version bump was required; a method call
against an older node surfaces a typed node error through the proxy rather than a
local retry. The daemon directory request gains an additive
`#[serde(default)] host_id: Option<String>` and `ReposDirectoryListDto.host_id`; a
request without `host_id` keeps the existing local daemon path. Local sessions and
workspaces stay on the existing local registry with no proxy overhead. Rollback is
a revert of WP-A..E with no schema or stored-data change.

## 8. Security review

- **Authorization** — every forwarded call is authorized, permission-checked and
  approved by the coordinator's `ToolBroker` before the node is contacted; the node
  never widens authority, and `RemoteRefusalTool` hides non-forwarded tools from
  invocation.
- **Path validation** — node attach and directory paths are canonicalized on the
  node; directory create takes one validated name component (separators, `.`, `..`,
  control characters and over-255-byte names refused); directory paths are bounded
  to 4096 bytes and listings to 500 entries with an honest `truncated` flag; remote
  roots remain opaque text on the coordinator.
- **Private artifacts and temp files** — output artifacts live under the node's
  private runtime directory (0700 directory, 0600 files), are bounded to 16 MiB and
  chunked at 128 KiB, and expire with their invocation.
- **Denial-of-service bounds** — frame 1 MiB, invocation id/tool name 128 bytes,
  invoke timeout 120 s default and 3,600,000 ms max, 32 connections, 128
  attachments, 16 KiB error messages, 512 retained invocations, 600 s TTL.
- **Secret handling and redaction** — node and transport errors carry typed codes
  and bounded messages, never raw host stderr; directory requests carry no secrets;
  create audit adds only `remote.host_id`; no OpenScale, SSH or password value is
  written to events, logs or receipts.
- **Guards** — `check_remote_tool_classification.py` (self-test + plain),
  `check_remote_trust_policy.py`, `check_tool_broker_boundary.py` and
  `check_project_catalog_invariants.py` all pass in the focused run.

## 9. Documentation and operations

- `architecture/remote-workspace.md` — new `## Tool-call wire and forwarding (R005)`
  covering node wire/invocation registry, remote tool classes and proxy registry,
  reconnect/resume, remote sessions/turns/subagents and directory RPCs; dated
  `## Source verification` 2026-12-20.
- `architecture/tool.md`, `architecture/tool_broker.md`, `architecture/agent.md`,
  `architecture/session.md` — remote class requirement, proxy registry, broker
  invariant, remote execution binding and session runtime target; dated checks added.
- `docs/tools.md` and `docs/remote-workspace.md` — user-facing remote execution and
  directory-browsing behavior, refusal codes, updated node RPC list; dated checks.
- Skills `tool-execution`, `agent` (Hard Rule 11: no remote fallback to local) and
  `security-hardening` updated; skill corpus banked at 351,160 bytes via
  `check_first_party_skills.py --bank`.
- `AGENTS.md` guard row names `check_remote_tool_classification.py`; the legibility
  baseline records AGENTS.md at 25,265 bytes through `audit_legibility.py --bank`.
- `docs/writer-disposition.toml` notes updated for `module.daemon_repos` and
  `module.remote_ssh_launcher`.
- `docs/remote-workspace.md` documents trust/probe/install/register/execution;
  the manual LAN handoff steps are restated in §13 for RP003.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| medium | No live LAN host or OpenScale execution receipt. All R005 evidence is deterministic: real node Unix-socket runtime at temporary roots, scripted node/host connections. The host `sugarwookie@192.168.182.143` (Linux x86_64, glibc 2.39) has no `codegg`/`cargo`/`rustc` and needs a hand-copied cross-built node. | The remote path is proven by deterministic doubles, not by an end-to-end SSH run against the real host. | RP003 owns the manual live receipt (plan §15): cross-build the Linux binaries, copy them, trust the host, register a repository and run a remote session; record it under RP003 receipts. |
| low | Remote Git/LSP (R006), projection/badge/health (R007), remote PTY (R008), remote worktree placement and specialized agents on remote hosts are out of R005 scope. | Remote sessions refuse new-worktree launches with `remote_worktree_r006_dependency` and specialized agents with `remote_agent_unsupported`; a remote session uses the registered root as-is. | R006/R007 plans are eligible for fresh planning; R008 stays blocked on its ADR. |
| low | Verification is macOS-only; no hosted CI run, Windows lane or release binary was exercised. | Platform coverage beyond macOS is unproven for this milestone. | Hosted CI/lanes when available; Windows node remains refused by construction. |
| low | Pre-existing unrelated `codegg-tui` `frontend_parity` test compile failure (`SidebarWidget.agent_runs`/`run_groups` removed) blocks `cargo check --workspace --tests`; `quick` does not compile it. | Full workspace test compilation cannot be claimed green; the failure is independent of R005. | Separate corrective; not part of R005. |
| low | R005 lands no operator surface: the `/ssh` box and `/repos` remote add flow are RP003. | The first user-visible remote affordance is in RP003 on top of this contract. | RP003 (ready for handoff). |

## 11. Roadmap disposition

R005 is closed as the execution contract; RP003 is ready for handoff (its
dependencies — R003 closed 2026-12-19, R005 closed 2026-12-20, ADR-0104/0105
accepted — are satisfied). R006 and R007 are eligible for fresh planning against
the tree R005 leaves; R008 remains blocked on its remote-authorization ADR. The
live LAN host and OpenScale receipt is not waived: it is explicitly carried to
RP003 under plan §15, which owns the operator surface that exercises it.

## 12. Registry updates

- `plans/registry.md`: remote-workspace active/detailed rows record R005 closed
  2026-12-20 with `plans/closure/remote-workspace/R005-status.md`; the R005 milestone
  row moves to closed with its implementation commits; the repos-panel row and
  RP003 row move from blocked to ready; the eligible table drops R005 and marks
  R006/R007 eligible after R005 closure; a 2026-12-20 changelog entry is appended.
- `plans/subsystems/remote-workspace-and-ssh-execution-roadmap.md` — R005 status,
  dependency table, prose and dated source verification updated.
- `plans/subsystems/repos-panel-roadmap.md` and `plans/implementation/repos-panel/003-remote-hosts-and-repos-integration.md` — RP003 blockers cleared and dependency note records R005 closed 2026-12-20.
- `plans/implementation/remote-workspace/R005-tool-call-wire-and-forwarding.md` —
  top status records closed 2026-12-20 with this closure record and the implementation
  commits.

## 13. Handoff to RP003 (deterministic and manual lanes)

Deterministic lane (already reproduced in this closure): the focused tests and
`scripts/verify.sh quick` above. RP003 consumes `ReposDirectoryList`/
`ReposDirectoryCreate` with `host_id`, `RemoteExecutionBinding`, the typed refusals
`remote_worktree_r006_dependency`/`remote_agent_unsupported`, and the `/ssh` box +
`/repos` remote host groups.

Manual live lane (not executed in this closure; the host has no Rust toolchain):

```bash
# On the macOS workstation — cross-build Linux x86_64 node binaries (zig/cargo-zigbuild
# are present at /usr/local/bin/zig and ~/.cargo/bin/cargo-zigbuild):
cargo zigbuild --release --target x86_64-unknown-linux-gnu -p codegg-cli --bin codegg
cargo zigbuild --release --target x86_64-unknown-linux-gnu -p codegg-sandbox-helper --bin codegg-sandbox-helper

# Copy both binaries into the same directory on deadpool (the node resolves its
# validated sandbox-helper sibling next to the binary):
scp target/x86_64-unknown-linux-gnu/release/codegg \
    target/x86_64-unknown-linux-gnu/release/codegg-sandbox-helper \
    sugarwookie@192.168.182.143:/usr/local/bin/
ssh sugarwookie@192.168.182.143 'chmod 755 /usr/local/bin/codegg /usr/local/bin/codegg-sandbox-helper'

# Trust the host in an attached terminal (prints fingerprints and requires `yes`),
# then probe it read-only:
codegg remote trust 192.168.182.143 --user sugarwookie --identity-file <identity-file>
codegg remote probe 192.168.182.143 --user sugarwookie --identity-file <identity-file> --path <remote-repo>
```

For an isolated acceptance lane use both `CODEGG_DAEMON_HOME` and `CODEGG_DATA_HOME`
under a private temporary directory (setting only `CODEGG_DAEMON_HOME` does not
isolate the data catalog). Supply the OpenScale credential only through the secure
prompt/credential path; never put it in argv, environment dumps, logs or receipts,
and never print the SSH password. After RP003 implements the `/ssh` box, add the
host there (or with `node_binary` set when the binary is not on the remote login
PATH), register the repository through `/repos`, and run the remote session receipt.
