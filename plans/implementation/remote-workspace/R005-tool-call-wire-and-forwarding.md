# Remote Workspace Milestone R005 — Tool-Call Wire, Forwarding, and Remote Sessions

Status: closed 2026-12-20 — closure record `plans/closure/remote-workspace/R005-status.md`

Repository baseline: `d0690908a` on `feat/auto-20261217-8ab62ae2` (2026-12-18)

Implementation commits:

- `c923cfd60` — WP-A: node wire invoke/cancel/invoke_status/fetch_output/directory RPCs, invocation registry and real-registry dispatch
- `ab8457534` — WP-B: tool remote classes, proxy/refusal registry, classification guard and broker integration
- `8ab10e943` — WP-C: remote execution binding through turns, sessions and subagents
- `7bc13e813` — WP-D: reconnect/resume and remote directory browse daemon RPC
- WP-E — docs, guards, closure record and handoff to RP003

Source roadmap:

- `plans/subsystems/remote-workspace-and-ssh-execution-roadmap.md#r005--tool-call-wire-and-forwarding`

Long-term requirements:

- `plans/000-long-term-specification.md#18-remote-projects-and-execution-targets`
- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/000-long-term-specification.md#27-security-requirements`
- `plans/000-long-term-specification.md#29-system-invariants`

Applicable ADRs:

- `plans/adrs/ADR-0072-remote-workspace-target-identity-and-node-execution-boundary.md`
- `plans/adrs/ADR-0073-ssh-transport-trust-and-host-configuration-surface.md`
- `plans/adrs/ADR-0104-ssh-password-fallback-and-credential-storage.md`
- `plans/adrs/ADR-0105-durable-ssh-host-lifecycle-and-restoration.md`

Primary class: capability

## 1. Objective

Make the first forwarded tool call and the first remote agent session real: the node
runs `invoke`/`cancel` against its real `ToolRegistry`, every tool has exactly one
remote class enforced by a guard, coordinator proxy tools execute tools on the remote
host through one node connection per host, session turns/subagents use the remote
execution context without touching local disk, and the node exposes bounded directory
listing/creation RPCs needed by the repos-panel add flow.

This plan owns the wire, proxy registry, remote session execution and directory browse
RPC. The `/ssh` and `/repos` operator surfaces are owned by repos-panel RP003 and
consume this contract; remote Git/LSP (R006), remote PTY (R008) and automatic node
install (R004) remain out of scope.

## 2. Why this milestone is ready

- R003a closed the node role, Unix socket/stdio proxy and lifecycle wire; R003 adds
  durable hosts/supervisor and remote workspace registration; R001 adds target-aware
  workspace storage and remote `ExecutionContext` path refusals.
- R005 is the first milestone whose dependency graph allows tool execution; the
  coordinator remains the sole model/session/policy/audit authority (ADR-0072).
- Existing `Tool`, `ToolRegistry`, `ToolBroker`, `SubAgentRequest`,
  `ExecutionContext` and `WorkspaceRegistry` provide the seams to classify, proxy and
  propagate target context.

## 3. Current implementation evidence

- `crates/codegg-node-protocol/src/lib.rs`: API version 1, `MAX_FRAME_BYTES=1MB`,
  capabilities `["lifecycle"]`, methods initialize/attach/detach/health/shutdown,
  `AttachResult` reports canonical root, working directory, tool count and isolation.
  Unknown capabilities are refused. No invoke/cancel/directory methods.
- `src/node/unix.rs` and `src/node/mod.rs`: node daemon/proxy, socket security,
  real `ToolRegistry` construction at attach root with obtained-isolation reporting;
  no execution registry, cancellation, output overflow handling, or directory browse.
- `src/tool/mod.rs`: `Tool` trait (`name`, `description`, `parameters`, `execute`),
  `ToolRegistry` constructed with `ToolRegistryOptions { workspace_root,
  working_directory, sandbox_profile, process_admission, run_store, ... }`; many tool
  families assume a local `PathBuf`. `ToolBroker` in `src/tool/broker.rs` is the only
  production tool-call boundary. No remote class or proxy registry exists.
- `src/agent/worker.rs::SubAgentRequest` carries `workspace_root`/
  `default_working_directory`/`workspace_id`/`writer_fence` etc. but no remote target;
  `src/core/daemon_turns.rs` constructs `ExecutionContext::new` from
  runtime `workspace_root`. `src/core/session_launch.rs` handles local managed
  checkouts only; `SessionCreate` accepts project/workspace ids.
- `crates/codegg-core/src/workspace.rs` has `WorkspaceTarget::Ssh`,
  `TargetRoot`, remote `ExecutionContext` fields (`remote_working_directory`,
  `remote_allowed_*_roots`) and `ResolvedWorkspacePath::Remote`; the remote resolver
  refuses conversion to local `PathBuf`.
- `src/remote/` has SSH launch/probe/trust/typed failures but no node invocation or
  stream multiplexing.

## 4. Invariants that must not regress

- The coordinator remains the only authority: model calls, session storage, RunStore,
  permissions/approval, audit and job/scheduler ownership stay local; the node holds
  no store, no session, no approval policy and no authority authorship (ADR-0072 D5).
- Tools are the same tools: the node executes its real `ToolRegistry` rooted at the
  remote host path; no tool is reimplemented as shell snippets over `ssh exec`.
- Every tool has exactly one remote class; a new/unclassified tool fails the build/
  guard. Forwarded tool names/metadata must match between coordinator and node.
- All remote roots remain `TargetRoot`/opaque text outside the node; no local
  canonicalize or local `PathBuf` conversion. No local disk read/write for a remote
  session.
- Every production tool call still crosses `ToolBroker`; remote proxy tools do not
  bypass permission/approval/contract validation.
- Node wire frames stay bounded; output overflow uses an explicit fetchable artifact
  or typed refusal, never silent first-N-byte truncation. Cancellation kills a forking
  process group; a reconnect resumes the same invocation id without minting a second
  attempt.
- No new undeclared process spawn; node socket remains in the sandbox deny list.

## 5. Scope

### In scope

- Node protocol extensions: `invoke`, `cancel`, bounded output fetch/artifact
  behavior, invocation status/resume semantics, `directory.list`/`directory.create`
  (names/encoding can follow protocol style), capability advertisement and version
  validation.
- Node runtime: invocation registry keyed by invocation id with dedupe/args identity,
  real tool registry dispatch, per-invocation cancellation token/process group,
  bounded output envelope/artifact storage, cleanup/expiry, node directory browse
  with home resolution and bounds.
- Coordinator: per-host node client connection reuse from R003, attachment cache,
  proxy tool registry for forwarded tools combined with coordinator-side tools,
  per-tool remote classification (trait/constant + static guard/self-test), bounded
  output fetch/reassembly, invocation reconnect/resume, cancellation propagation.
- Remote session execution: session binding to a registered remote workspace,
  `ExecutionContext` remote propagation in daemon turns and subagent/task child
  requests, remote tool registry selection for agent turns, refusal for local-only
  tools and remote worktree launches, cancellation/disconnect handling.
- Remote directory browse requests (`DirectoryList`/`DirectoryCreate` with optional
  host id on daemon protocol, local handling and node forwarding) and canonical
  remote path resolution for add-repo registration.
- Tests with fake node over pipes and fake SSH/node transport, plus focused daemon
  tests; manual live receipt is executed under RP003.

### Explicitly out of scope

- `/ssh` and `/repos` UI surfaces (RP003); node installation/bootstrap (R004);
  remote Git/LSP (R006); remote PTY (R008); multi-target placement (R009).
- Remote managed worktree/branch creation; remote session launch for a new worktree
  is refused with a typed R006 dependency while root/existing workspace launch works.
- Changing coordinator provider/model/auth, permission policy authorship, or RunStore.
- Remote node durable identity/authentication beyond host SSH transport.

## 6. Required production changes

### Core/domain

- Add a remote execution domain seam carrying host/workspace/attachment identity and
  remote `ExecutionContext` around agent turns. Add additive target/context fields to
  `SubAgentRequest` (and construction sites in `task`/worker/scheduler/specialized
  runtime) so descendants inherit the same host/root and cannot fall back to a local
  workspace root. Add remote target to session/runtime binding as needed; store remote
  directory as target text, never local canonical path.
- Remote session creation/launch: accept an existing remote workspace/project binding
  (from R003) and create/bind a session with a remote `ExecutionContext`; refuse
  placement that requires local managed worktrees with a typed R006 dependency.
- Classify every `Tool` implementation: e.g. associated const/remote class
  (`Forwarded`, `CoordinatorOnly`, `LocalOnly`) or an equivalent strongly typed
  mechanism that makes omission a compile error; add a static guard with `--self-test`
  that rejects an unclassified or misregistered tool. Forwarded tools must exist on the
  node attachment; coordinator-only/local-only tools are handled explicitly.
- Add proxy tool registry/attachment manager: node attach reports tool metadata;
  coordinator creates proxy `Tool` implementations using node metadata and forwards
  execute calls through the node client. Combine with coordinator-only/refused tools
  according to session mode; do not expose forwarded tools to local sessions through
  proxy types.
- ToolBroker integration: proxy tools are registered in the broker-facing catalog/
  registry so validation/permissions/contract checks run before forwarding; no
  direct side channel.

### Storage and migrations

- No new durable secret/table expected beyond R003 remote workspace/session binding
  columns if session directory/target needs an additive field; if an additive migration
  is needed, use the next contiguous recorded version (R003 expects v107; verify at
  implementation) and migration/reopen tests. Invocation state and output artifacts are
  runtime-only on the node, not main-storage rows.
- If any session target metadata is persisted, it stores host/workspace refs or
  opaque text only, never local paths or secrets.

### Protocol and DTOs

- Extend `crates/codegg-node-protocol`:
  - capabilities include `invoke`/`cancel` (and directory capability), with unknown
    capability refusal retained; API version/compatibility rules and tests.
  - `invoke` params: attachment/workspace id, invocation id, tool name, arguments,
    optional timeout/bounds; result carries output (or output artifact ref/preview),
    is_error/typed error, and completion state. Define idempotency keyed by invocation
    id and args digest.
  - `cancel` params/result includes `acknowledged: bool` when kill cannot be
    acknowledged; `fetch_output`/chunk retrieval and `invoke_status` if needed for
    reconnect.
  - `directory.list`/`directory.create` with optional path (home default for list),
    canonicalization by node, bounded entries/results, typed errors.
  - Keep NDJSON framing bounded (`MAX_FRAME_BYTES`); chunk large output and enforce
    total/artifact bounds.
- Add daemon `CoreRequest`/`CoreResponse` variants for remote directory list/create
  (optional host id; local handled by daemon) and any session/runtime request needed to
  start a remote session; DTOs carry only display/target refs, no secrets. Events for
  session activity/completions continue through existing session/projection channels.
- Update protocol tests for serialization, capability negotiation, frame/bounds and
  older/missing capability refusal.

### Runtime and concurrency

- Coordinator node client (built on R003 connection pool) multiplexes requests over one
  NDJSON channel per host; map request/invocation ids, bound in-flight requests,
  propagate timeouts/cancellation, and route session/subagent invocations to the
  correct attachment/workspace. One TCP/host connection per host for a twenty-tool
  turn.
- Node invocation runtime: map `invocation_id → state` (running/done/cancelled/error)
  with waiters; duplicate invoke with same id+args reattaches/replays; different args
  is refused; concurrent calls use the real tool registry; cancellation token reaches
  process-group killing; completed entries expire with bounded TTL and artifact cleanup;
  node shutdown cancels/cleans.
- Output strategy: node caps inline result size; overflow goes to a private bounded
  artifact (0600 in node runtime dir) with a typed reference fetched in bounded chunks
  by the coordinator; too-large beyond max is a typed `artifact_too_large` refusal,
  never silent truncation. Coordinator reassembles/fetches to the tool result boundary
  and cleans up refs when done; output is never stored in health/audit logs.
- Disconnect/resume: if SSH/proxy drops during an invocation, node keeps the invocation
  alive; coordinator reconnects (same host supervisor), reattaches workspace, and
  reissues status/invoke with the same invocation id to resume/drain result; no second
  execution/attempt id. A cancellation racing completion is idempotent and returns the
  observed outcome.
- Remote turn execution: daemon turn builds remote `ExecutionContext` with remote
  roots, wires proxy registry, cancels node invocation on turn cancellation/interrupt
  and cleans waiters; local-only tools refused; model/provider/approval/audit remain
  coordinator. Subagent requests inherit target/context and their tool registries are
  remote proxies as well.

### Frontend or operator surface

- No new TUI dialog here; RP003 consumes directory RPCs and remote host/session
  actions. Existing CLI `node` roles remain; optionally add operator-facing diagnostics
  (tool list/attach facts) without secrets.

### Security and authorization

- Every forwarded tool call is still authorized/approved at the coordinator before
  invoke; node cannot widen authority. Node validates invocation args/tool existence
  and applies its own sandbox/workspace policy at the real tool layer.
- Directory browse/create RPCs require an active trusted host connection and apply
  node path validation/bounds; daemon requests require existing authorization and
  audit, with target attribution; errors carry typed codes, not raw host stderr/secrets.
- Per-tool classification guard rejects any unclassified tool and any forwarded tool
  not present on the node; ensure local-only tools cannot be sent remote and
  coordinator-only tools cannot be silently forwarded.
- Output artifacts and temp files are private (0700 dir/0600 file), bounded and
  cleaned; no secrets/paths leak into events or audit beyond target attribution.
- Process-group cancellation test must prove a forking command leaves no orphan.

### Documentation and static guards

- Update `architecture/remote-workspace.md`, `architecture/tool.md`,
  `architecture/tool_broker.md`, `architecture/agent.md` (remote target propagation),
  `architecture/session.md` if remote binding facts change, `docs/tools.md` where
  remote execution semantics are user-relevant, and relevant skills
  (`tool-execution`, `agent`, `security-hardening`).
- Add and wire the per-tool remote classification guard with `--self-test` in
  `scripts/verify.sh` and CI; update manifests through sanctioned commands. Update
  existing node protocol tests/docs and architecture counts via
  `scripts/measure_overview_counts.py` if applicable.
- Record commands actually run in the closure record; never cite unrun tests.

## 7. Ordered work packages

### Work package A — Node wire invoke/cancel and bounds

Intent: make the node execute a real tool call and return a typed bounded envelope.

Required changes: protocol methods/capabilities/frames; node invocation registry;
process-group cancellation; output artifact/fetch/bounds; node directory RPCs;
protocol unit tests and fake node handler.

Acceptance evidence: wire round-trip tests for invoke/cancel/directory, unknown
capability refusal, bounds/frame overflow and artifact fetch, dedupe/args mismatch,
cancel acknowledged semantics; node unit/integration tests with real registry rooted
at a temp workspace.

### Work package B — Coordinator proxy tools, classification and broker integration

Intent: expose remote tools with local-equivalent definitions while preserving broker
authority.

Required changes: tool class mechanism, proxy tool/registry, attachment metadata sync,
ToolRegistry remote mode, guard + self-test, coordinator client multiplexing.

Acceptance evidence: classification guard fails injected unclassified tool; proxy tool
names/descriptions/parameters match node metadata; ToolBroker still gates proxy calls;
forwarded read/write/bash tests with fake node prove local disk untouched and remote
paths resolved on node.

### Work package C — Remote session/turn/subagent execution

Intent: run a session agent loop against remote workspace through proxy tools.

Required changes: remote session binding/launch from registered workspace; remote
ExecutionContext in daemon turns; SubAgentRequest target propagation across task/
scheduler/specialized paths; cancellation and disconnect handling; local-only tool
refusal and remote worktree refusal.

Acceptance evidence: focused daemon tests construct a remote workspace with fake
node, run a turn/tool invocation and subagent child, assert tools execute only on
node, local paths untouched, model/approval/audit remain coordinator, cancellation
cancels node invocation; remote root never canonicalized locally.

### Work package D — Reconnect/resume and directory browse

Intent: satisfy dropped-link and add-repo browse semantics.

Required changes: node invocation retained across proxy disconnect; coordinator
reconnect/reamatch same invocation id; directory browse daemon RPC local+remote,
node home/canonicalization/bounds, typed errors.

Acceptance evidence: fake node pipe disconnect mid-invocation resumes same id/result;
second execution not started; local directory browse/mkdir tests and remote browse
through fake node; node socket/deny-list guard remains.

### Work package E — Docs, guards, closure and handoff to RP003

Intent: leave a verified contract for RP003 and closure.

Required changes: architecture/docs/skills, guard wiring, manifests, closure record
`plans/closure/remote-workspace/R005-status.md`, roadmap/registry statuses, handoff
notes with deterministic and manual LAN commands.

Acceptance evidence: focused tests, guard self-tests, `scripts/verify.sh quick`,
documentation verification notes; closure names what remains for RP003 live receipt.

## 8. Failure, cancellation, restart, and contention semantics

- **Duplicate invoke**: same invocation id+args replays/rejoins the existing invocation;
  different args refused; a completed result is not executed again. Concurrent callers
  share waiters safely.
- **Cancellation**: coordinator cancel propagates via RPC; node kills the process group
  and reports acknowledged true/false honestly; racing completion returns observed
  result; node shutdown cancels all active invocations; no orphan process remains.
- **Disconnect**: proxy exit does not kill node invocations; host supervisor marks
  connection lost, reconnects, reattaches, and resumes the same invocation id; if the
  node is gone/restarted, result is a typed `remote_lost`/not-found, never a silent
  second attempt. Turn cancellation during disconnect still cancels if reattached or
  reports lost.
- **Node restart**: invocation registry is runtime-only; lost invocations return typed
  failure, coordinator surfaces tool error to agent loop, no local fallback.
- **Output overflow**: inline below limit; larger goes to bounded artifact and fetch
  chunks; over max returns typed `artifact_too_large`; partial output is never returned
  as if complete. Artifact cleanup TTL/delete on ack.
- **Stale attachment/session**: session runtime missing remote workspace or deleted
  host returns typed refusal before model/tool progress; stale proxy completions are
  fenced by session/turn/invocation identity.
- **Concurrent tool calls**: multiple invocations share one node connection; bounded
  in-flight queue and per-invocation cancellation; a slow tool does not block unrelated
  request framing.

## 9. Compatibility and migration

- Node wire adds capabilities/methods; unknown capability refusal remains. The
  coordinator requires invoke capability and reports typed missing-capability failure
  against an older node; no API version bump unless required by existing protocol
  rules (if bumped, document negotiation and tests).
- Existing lifecycle attach/proxy tests stay valid, extended for new capability list.
- Additive daemon request/DTO fields; local sessions/local workspaces remain on the
  existing local registry path with no proxy overhead. Existing remote workspace
  refusal until remote launch is wired becomes typed remote execution; remote new
  worktree remains a typed R006 dependency.
- No secret/schema migration beyond R003's; runtime artifacts are not persisted.

## 10. Required tests

### Focused unit tests

- Node protocol encode/decode/frame bounds for invoke/cancel/status/fetch/directory;
  capability validation; invocation registry dedupe/args mismatch/cancel ack/TTL.
- Tool classification guard test and self-test; proxy metadata/description/parameter
  parity; output chunk/artifact limits; directory browse bounds/path canonicalization.
- Remote ExecutionContext/SubAgentRequest propagation and local-path refusal tests.

### Integration tests

- Fake node over pipes/pipe-backed transport: invoke/tool matrix (read/write/edit/
  bash/grep/glob), cancel of forking command, output overflow fetch, directory browse;
  local disk spy/assertions untouched; ToolBroker permission denial prevents invoke;
  coordinator model/approval/audit still local.
- Remote session turn with a deterministic fake model/provider response that requests
  a remote read/bash call and subagent child; assert execution on node.

### Restart and recovery tests

- Disconnect mid-invocation then reconnect same invocation id drains result, no
  duplicate; node shutdown/restart yields typed remote_lost; daemon restart reattaches
  remote workspace/session and resumes future calls.

### Contention and cancellation tests

- Concurrent invokes ordered multiplexing; cancel vs completion race; turn cancel with
  in-flight tool kills group; deleting host during invoke cancels/errors without orphan;
  directory browse concurrent with write returns consistent typed result.

### Security and negative tests

- Unclassified/unknown tool fails guard/build; node missing forwarded tool refused;
  local-only tool refused in remote session; path escape on node refused; frame/output
  bounds enforced; no secret in events/logs; sandbox/profile refusal fails closed; node
  socket deny-list guard passes.

### Migration and compatibility tests

- Existing R003a lifecycle protocol tests updated for capabilities; optional fields
  decode; sessions/workspaces local path unchanged; remote worktree placement typed
  refusal; older node missing invoke capability typed failure.

## 11. Required verification commands

```bash
# narrow tests first (use actual family/member names at implementation)
cargo test -p codegg-node-protocol
cargo test -p codegg-core
cargo test -p codegg --lib
cargo test -p codegg-cli
# static guards
python3 scripts/check_tool_broker_boundary.py
python3 scripts/check_remote_tool_classification.py --self-test
python3 scripts/check_remote_tool_classification.py
python3 scripts/check_execution_ownership.py
python3 scripts/check_writer_disposition.py
python3 scripts/check_comment_budget.py
python3 scripts/check_test_portfolio.py
# formatting and linting
cargo fmt --all -- --check
git diff --check
# broader suite appropriate to the change (never full)
scripts/verify.sh quick
```

## 12. Documentation updates

- `architecture/remote-workspace.md`: wire methods/capabilities/envelopes, invocation
  lifecycle/resume/cancel/output artifact strategy, directory RPC and remote session
  execution model.
- `architecture/tool.md`, `architecture/tool_broker.md`, `architecture/agent.md`:
  remote tool classes, proxy registry/broker boundary, SubAgentRequest target
  inheritance; `architecture/session.md` for remote session binding.
- `docs/tools.md` remote tool behavior; skills `tool-execution`, `agent`,
  `security-hardening`; add/update guards docs and counts.
- Closure `plans/closure/remote-workspace/R005-status.md`; roadmap/registry statuses.

## 13. Acceptance criteria

1. Node `invoke`/ `cancel` and output bounds execute real tools on the remote host;
   frames bounded, overflow fetchable, cancellation kills a forking process group,
   duplicate invocation ids resume/replay without double execution.
2. Coordinator proxy tool registry exposes forwarded tools with matching metadata
   through ToolBroker; every tool has exactly one remote class and an unclassified tool
   fails the build/guard.
3. A registered remote workspace can launch/run a session turn and subagent child
   using remote tools; local disk is untouched; model, permissions, audit and sessions
   stay coordinator; remote roots never become local `PathBuf`.
4. Disconnect/reconnect resumes the same invocation id; node loss returns typed
   failure; no local fallback.
5. Remote directory list/create RPC (local handled daemon-side) supports the RP003 add
   flow with home start, canonicalization, bounds and typed errors.
6. Focused tests, guard self-tests, `scripts/verify.sh quick` and docs/closure
   evidence pass; no `scripts/verify.sh full`.

## 14. Stop conditions

Stop and report rather than improvise when:

- a tool cannot be classified or requires a second remote implementation instead of
  the real node tool registry;
- ToolBroker/scheduler authority would be bypassed or the node would gain session/
  approval/store authority;
- a remote root would need local canonicalization/conversion to `PathBuf`;
- node capability/wire changes would break existing lifecycle contracts incompatibly;
- cancellation/resume cannot guarantee no double execution/orphan without weakening
  ADR-0072 D9;
- a requirement expands into R006 Git/LSP, R008 PTY or R004 installer.

## 15. Closure evidence required

- Focused/protocol/node/daemon test logs and guard self-test results; `scripts/verify.sh
  quick` result.
- Fake-node/fake-SSH integration evidence for invoke/cancel/resume/output/directory/
  remote-session/subagent/local-disk-untouched.
- Updated architecture/docs/skills and guard manifests.
- Closure `plans/closure/remote-workspace/R005-status.md` naming commands run, what
  remains for RP003 operator/live receipt, and known limitations (remote worktree
  deferred to R006).

## 16. Handoff notes

- Coordinate with R003: node client/pool and host supervisor come from that plan; do
  not spawn a second `ssh` path outside the declared launcher/process surface.
- Fake-node tests should use pipes/loopback, never require an external SSH server in
  unit tests; live LAN test is manual evidence under RP003.
- Watch test time: keep focused tests under three minutes per workorder rule; use
  existing nextest families and targeted members.
- Remote output/tool tests must not print secrets or real remote contents; use temporary
  fixture paths and redacted assertions.
- Never run `scripts/verify.sh full` or push.
