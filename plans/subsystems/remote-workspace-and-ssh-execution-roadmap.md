# Remote Workspace and SSH Execution Roadmap

Status: active

Long-term references:

- `plans/000-long-term-specification.md` — product goal 8 (local and remote workspace
  support, including SSH-backed execution targets)
- `plans/000-long-term-specification.md` — authorization and principals; locality by
  default
- `plans/001-terminology-and-domain-model.md` — *workspace locator*, *workspace root*,
  *execution context*, *execution target*, *remote project*, *execution node*
- `plans/002-long-term-roadmap.md` — Phase 14 (remote workspace and SSH execution
  abstraction), Phase 15 (coordinator/leaf node enrollment and link), Phase 16 (cross-node
  scheduling and local execution)

Related ADRs:

- `plans/adrs/ADR-0072-remote-workspace-target-identity-and-node-execution-boundary.md`
  (accepted 2026-11-28) — target identity, the node's authority boundary, the wire, tool
  classification
- `plans/adrs/ADR-0073-ssh-transport-trust-and-host-configuration-surface.md`
  (accepted 2026-11-28) — the `ssh` launcher, trust store, configuration surface,
  credentials, cancellation
- `plans/adrs/ADR-0104-ssh-password-fallback-and-credential-storage.md` (**accepted**
  2026-12-18) — optional encrypted SSH password fallback, partial supersession of
  ADR-0073 D5/D6/D7
- `plans/adrs/ADR-0105-durable-ssh-host-lifecycle-and-restoration.md` (**accepted**
  2026-12-18) — durable host identity, auto-connect supervisor, tombstoned
  delete/re-add restoration
- `plans/subsystems/repos-panel-roadmap.md` — operator surfaces (`/ssh`, remote repos)
  delivered by RP003 (closed 2026-12-20)
- `plans/adrs/ADR-0046-composable-linux-execution-isolation.md` and the sandbox line —
  consumed unchanged; this roadmap adds no backend

Related decisions owned elsewhere:

- `plans/subsystems/remote-interactive-process-authorization-corrective-roadmap.md` R001 —
  the remote interactive-process authorization ADR, which this roadmap **quotes** for remote
  PTY and does not re-derive

Research records (inputs, not authority):

- `research/codegg-ssh-remote-workspaces-2026-11-28.md` — direction and options
- `research/codegg-remote-node-v1-2026-11-28.md` — v1 scope, naming, verified host
- `research/codegg-ssh-node-bootstrap-2026-11-28.md` — deferred install design

## 1. Purpose and ownership boundary

This roadmap owns **one capability**: a directory on a machine reached over SSH becomes a
CodeGG workspace that behaves like a local one, while `/workspace` marks it remote and
names the server — and the same mechanism can later serve several hosts.

**Owns**

- the workspace **target** dimension: its identity, its storage, and the rule that a remote
  root is never a local path;
- the SSH **launcher** in the daemon: process lifecycle, trust policy, deadlines,
  cancellation, typed failure taxonomy;
- the **node** role (`codegg node --run` / `--proxy`): its lifecycle, authority
  boundary, capability advertisement and obtained-isolation reporting;
- the **node wire** and the coordinator-side **tool proxy registry** with the per-tool
  remote classification;
- the projection of a workspace target into the session DTOs and the `/workspace` view.

**Does not own**

- sandbox backends (Landlock, Bubblewrap, Seatbelt) — consumed as obtained facts;
- the scheduler and admission control — unchanged; this roadmap adds no second scheduler;
- the project catalog's identity model — extended, not replaced;
- Eggwork and finite remote jobs — a different substrate for a different half of the work;
- Phase 15 enrollment, mutual TLS, node certificates and cross-node scheduling;
- remote interactive-process **authorization** — owned by the corrective roadmap named
  above.

## 2. Work classification

### Invariants

- **A remote path is never interpreted as a local path.** Type-enforced, plus a static guard
  with a `--self-test`.
- **One authority.** The daemon keeps the agent loop, model, permissions, audit, sessions,
  jobs and the projection. The node holds none of them.
- **Obtained, not declared.** Isolation is reported as obtained; a profile the host cannot
  satisfy fails closed before the tool runs.
- **A disconnect is not a new attempt.** Reconnect drains the same invocation id; a dead node
  is a typed `remote_lost`, never success.
- **Cancellation kills the process group**, not the child.
- **A tool that cannot run remotely is a declared refusal**, not a silent absence.

### Capabilities

- Register a host and a remote directory as a workspace; see it in `/workspace` as remote
  and named.
- Execute the ordinary tool surface against the remote root with local-equivalent semantics.
- LSP and Git operations that belong to the host run on the host.
- Later: place work across several targets (R009), and drive a remote terminal (R008).

### Infrastructure

- R001 target model and storage.
- R002 SSH connection manager and host probe.
- R003a node role, socket, proxy and wire.
- The per-tool remote classification and its guard.

### Polish

- R007 target badge, per-target health layer, `doctor remote`.
- R004 install and bootstrap (deferred).

## 3. Non-goals

- **Mounting a remote filesystem** (sshfs, rclone, FUSE of any kind). It creates a second
  path identity and makes "remote paths are never local paths" false.
- **Emulating file, search, patch, Git or LSP semantics over `ssh exec`.** That is a second
  implementation of each tool with subtly different semantics.
- **Folding Eggwork into this line.** Eggwork is the qualified batch substrate; the
  interactive workspace is a different channel. They meet in Phase 16, not here.
- **A TCP listener on the node.** A node that listens on TCP is a remote-execution service
  with a socket-authentication problem this design does not need.
- **Automatic install or upgrade of the node** (R004). v1 requires a pre-installed node; the
  install design exists and is deferred, not cancelled.
- **A second daemon.** `codegg server --standalone-core` is not the answer: it is a second
  daemon with its own sessions, jobs and store, and the command itself says it defeats the
  single-daemon invariant.
- **Accepting a host key automatically**, or offering an in-dialog override for a changed
  key.
- **Remote PTY in this line** (R008) — it needs the authorization ADR owned elsewhere.
- **Windows as a remote node.** No filesystem-enforcement backend is registered for Windows,
  so a node there could only run unconfined; the node refuses without an enforceable
  profile, and no Windows node evidence is claimed.
- **Multi-principal access to a remote host.** v1 is the local owner; team access is a later
  decision.
- **Replacing `codegg host --stdio`** or reusing its crate. Only its framing and capability
  conventions are reused.

## 4. Current state

### 4.1 What already specifies this work

Phase 14 declares workspace locators and execution targets, host registration, strict
host-key verification, credential references, connection pooling, process cancellation,
remote path canonicalization, project-relative remote file operations, artifact transfer,
binding LSP/Git/tool execution to the target, and remote health — with the exit criterion
that remote paths are never interpreted as local paths.

### 4.2 What already exists, and is deliberately inert

- `Locator::Ssh` exists in the project catalog with a `locator_kind` discriminator and
  persisted host/port/user/path/label columns. It has **no** `workspace_id`, so it cannot
  participate in a workspace binding at all. Its summary deliberately omits the remote path.
- `scripts/check_project_catalog_invariants.py` **fails the build** if a remote locator
  gains a method returning `&Path`/`PathBuf`, or if a remote arm starts populating
  `canonical_root`.
- The workspace table stores `canonical_root TEXT NOT NULL UNIQUE`, and
  `WorkspaceRegistry::get_or_register` canonicalizes locally and rejects anything that is
  not an existing local directory. A remote path cannot pass.
- The `ExecutionTarget` enum for jobs is `Local` or `EggworkNode { node_id }`, with a
  fail-closed admission policy and a production executor. It does not mean "this workspace
  lives over there".
- The TUI `/workspace` view is a pure projection with a `note` slot per row, and
  `ProjectWorkspaceSummaryDto` carries `workspace_id`, `display_name` and
  `canonical_root`.
- `codegg host --stdio` already runs a session over newline-delimited JSON-RPC with an
  `apiVersion` and a capability list that refuses unknown capabilities. It is an
  *embedding* contract: one session per process, no multiplexing, no durable work.

### 4.3 What is missing

A target dimension on the workspace; a way for a remote root to exist without being a
`PathBuf`; an SSH launcher with a typed taxonomy; a remote execution role with a wire; a
per-tool remote classification; and the projection of the target.

### 4.4 Corrections against the research record

Recorded rather than silently absorbed:

1. **R003a is *infrastructure*, not *capability*.** The research table classifies the node
   role as a capability. Under `plans/003-planning-process.md` an infrastructure milestone
   must not be presented as completed capability until a consumer path exists — and the
   consumer (R005) is a later milestone. The node role is therefore infrastructure, and its
   closure may claim only that the role exists and handshakes.
2. **R003 lands no user-facing surface.** Registration, storage and authorization are
   implemented and testable through the daemon request surface, but the "add remote"
   affordance ships with R005. Otherwise a user could register a workspace whose tools all
   refuse, which is a capability that does not work. The first reachable surface is
   therefore the first one that executes.
3. **The concurrency is real.** R001, R002 and R003a have no dependency on each other and
   may proceed as three parallel tracks. That is a change from a linear reading of the
   research's order, which is a *sequencing* statement rather than a dependency statement.

## 5. Target architecture

```text
coordinator host                                  remote host
+--------------------------------+                +---------------------------------+
| daemon (the only authority)     |                | codegg node --run                |
|  agent loop, model              |                |   real ToolRegistry              |
|  scheduler, jobs, audit         |                |   real sandbox (obtained facts)  |
|  sessions, RunStore, projection |                |   real Git, real LSP servers     |
|  ssh launcher (ControlMaster)   |                |   unix socket, 0600, 0700 dir    |
|  host table + its own trust     |                |   no store, no session,          |
|  per-tool proxy registry        |                |   no scheduler, no approval      |
+---------------+-----------------+                +----------------^-----------------+
                |                                                   |
                |  ssh host codegg node --proxy                      |
                |  (stdio JSON-RPC, one channel) --------------------+
```

Four load-bearing properties:

1. **The workspace root is target-scoped text.** The coordinator holds an opaque
   `TargetRoot` with no path accessor; the node holds the only `PathBuf` for it.
2. **The tools are the same tools.** The node constructs the real registry rooted at the
   remote path rather than reimplementing any tool.
3. **The node daemon outlives the link.** The proxy exits on a dropped connection; the node
   keeps the invocation running; the next proxy drains it under the same id.
4. **The daemon stays the only authority.** No approval, policy or audit authorship crosses
   to the host; only execution does.

## 6. Dependency graph

```text
            +--> R001 target model and storage --+
            |        (ADR-0072)                  |
R002 --------+                                    +--> R003 config and registration --+
 (ADR-0073) |                                    |        (needs R001+R002+R003a)     |
            +--> R003a node role and proxy ------+                                    |
                     (ADR-0072)                                                         |
                                                                                        v
                                                                              R005 tool wire and forwarding
                                                                                        |
                                                              +-------------------------+-------------------------+
                                                              |                                                   |
                                                              v                                                   v
                                                    R006 LSP and Git on the target                    R007 projection and health
                                                                                                              |
                                                                                                              v
                                                                                             R008 remote PTY (blocked on an ADR)
                                                                                             R009 multi-target placement (Phase 16)
```

`R004 install and bootstrap` is deliberately outside the graph: it is deferred until the
project produces release binaries, and nothing in v1 depends on it.

| Edge | Kind | State |
|---|---|---|
| R001 needs ADR-0072 accepted | hard (decision) | **closed** |
| R002 needs ADR-0073 accepted | hard (decision) | **closed** (R002 conditionally closed) |
| R003a needs ADR-0072 accepted | hard (decision) | **closed** |
| R003 needs R001, R002, R003a | hard (interface) | **closed** 2026-12-19 |
| R005 needs R003 and R003a | hard (interface) | **closed** 2026-12-20 |
| R006, R007 need R005 | hard (interface) | R006/R007 eligible for fresh planning |
| R008 needs R005 **and** the remote-authorization ADR | hard (decision) | blocked |
| R009 needs Phase 15 | hard (external) | future |
| Every milestone consumes the sandbox backends | interface | stable, closed |

## 7. Milestones

### R001 — Target model and storage

Class: **invariant**

Objective: a workspace carries an execution target; a remote root is a value that no local
resolver can accept; storage records it; **no behaviour change** (a remote workspace is still
refused everywhere).

Dependencies: ADR-0072 accepted.

Deliverable boundary: `WorkspaceRecord` and the `workspace` table gain a target;
`TargetRoot` exists; `ExecutionContext` carries a target; migration and layout version;
the project-catalog guard is rewritten into its successor; the catalog documentation is
regenerated. No SSH code, no node, no DTO change.

User or operator value: none directly — this is the change that makes every later change
safe, and doing it after tools start forwarding is the expensive version.

Exit conditions: the plan's §13 criteria, in particular that a remote root cannot reach
`canonicalize_workspace_root` at all and that the guard fails on an injected violation.

Deferred work: worktree binding for a remote workspace (R005/R006); any DTO field (R007).

Plan: `plans/implementation/remote-workspace/R001-target-model-and-storage.md`

### R002 — SSH connection manager

Class: **infrastructure**

Objective: the daemon can reach a host through the system `ssh` with strict host-key
policy, a typed failure taxonomy, bounded deadlines, one multiplexed connection per host, and
process-group cancellation — and can report what it found, without any remote CodeGG process.

Dependencies: ADR-0073 accepted.

Deliverable boundary: the launcher, the fixed probe script, the typed taxonomy, the host
trust store, the process-surface declarations, and a read-only diagnostic verb
(`codegg remote probe <host>`) that performs no durable write. No node, no registration, no
storage.

User or operator value: an operator can prove a host is reachable, trusted, POSIX-shelled,
writable and isolation-capable **before** anything is installed or registered — and a failure
names which of those it is.

Exit conditions: the plan's §13 criteria, including a host-key mismatch refusal with no path
that auto-accepts, and a cancelled forking command leaving no orphan.

Deferred work: the interactive-authentication path (out of scope by ADR-0073 D6);
persistent host records (R003).

Plan: `plans/implementation/remote-workspace/R002-ssh-connection-manager.md`

### R003 — Config and remote registration

Class: **capability** (daemon-side; the operator surface lands with R005)

Objective: a host and a remote directory can be registered durably, with the root the
**host** canonicalized, under the existing authorization model, and a remote workspace row is
refused by every tool until R005. The host lives under a daemon supervisor that auto-connects
with bounded retry/backoff, supports the optional passwordless-first fallback from ADR-0104,
and tombstones deletion so re-adding the same endpoint revives remote history (ADR-0105).

Dependencies: R001, R002, R003a; ADR-0073 for the config surface; ADR-0104 and ADR-0105
accepted for password fallback and host lifecycle/restoration.

Deliverable boundary: the host table and its migration, host/credential store and askpass
helper, host supervisor and connection client, `RemoteHost*` and
`WorkspaceRegisterRemote` request surface, the trust verb, authorization descriptors, audit
attribution, and a tombstoned removal path that stops the connection/removes the password but
preserves remote projects, workspaces, sessions and pins. **No** TUI sheet and no `remote add`
affordance: those ship in R005/RP003 so no user is invited to register a workspace that cannot
execute. Directory browse RPCs and tool invocation belong to R005.

User or operator value: durable host identity, a recorded fingerprint, an auditable
registration, and a daemon that reconnects active hosts independently — reachable through the
protocol first.

Exit conditions: a registered remote workspace survives restart with its target and host
intact; a local workspace is unchanged; two hosts with the same path are two workspaces; a
deleted host is tombstoned and revived by endpoint with its workspace history; auto-connect
backoff/status and passwordless-first auth pass deterministic tests; a tool call against the
remote workspace is a typed refusal naming the milestone-level limitation.

Deferred work: the operator surface and R005 execution; multi-principal access; per-host
policy stores; host hard-purge/GC.

Plan: `plans/implementation/remote-workspace/R003-config-and-remote-registration.md`

### R003a — Node role and proxy

Class: **infrastructure**

Objective: `codegg node --run` and `codegg node --proxy` exist: a store-less execution
daemon with a `0600` unix socket in a `0700` directory, a stdio proxy, a **real**
`ToolRegistry` constructed at the remote root, obtained-isolation reporting, and a refusal
to run when no enforceable sandbox profile is available.

Dependencies: ADR-0072 accepted.

Deliverable boundary: the wire crate, the node binary role, the lifecycle methods
(`initialize`, `attach`, `detach`, `health`, `shutdown`), the registry construction
and the sandbox preflight. **No** `invoke`: one forwarded tool call is R005's contract, and
this milestone's closure may not claim that a workspace executes.

User or operator value: a node can be proven to start, handshake, bind a workspace and report
what isolation it actually obtained — the operator's own check that the host is usable.

Exit conditions: the plan's §13 criteria, including an unknown capability refused rather than
ignored, a profile the host cannot satisfy failing closed, and the socket present in the
sandbox deny list from the first commit.

Deferred work: `invoke` and the proxy registry (R005); install and version selection (R004);
durable node identity (Phase 15).

Plan: `plans/implementation/remote-workspace/R003a-node-role-and-proxy.md`

### R004 — Node install and bootstrap

Class: **capability** — **deferred**

Objective: the coordinator resolves, verifies, streams, installs and proves a node artifact
in a version-keyed directory with consent, digest and an atomic publish.

Dependencies: release binaries exist. `RELEASING.md` states there is no automated release
pipeline, and a cross-platform remote (macOS laptop to Linux server) needs a per-triple
artifact that is a manual maintainer action.

Deliverable boundary: the artifact resolver, the install phases, consent, the version-keyed
layout, and the strict build-id rule that v1 relaxes.

Deferred work: all of it. The design lives in
`research/codegg-ssh-node-bootstrap-2026-11-28.md` and is not cancelled.

### R005 — Tool-call wire and forwarding

Class: **capability**

Objective: the first forwarded tool call executes on the host and returns a typed envelope;
every tool name has exactly one remote class; a bound applies at the boundary; remote
sessions execute through coordinator proxies; and the node exposes bounded directory-browse
RPCs needed by the operator surface, which ships as repos-panel RP003 on top of this
contract.

Dependencies: R003, R003a.

Deliverable boundary: `invoke`/`cancel` and bounded directory-browse RPCs on both sides,
remote-session execution-context/subagent propagation, the coordinator-side proxy registry,
the bounded output/artifact strategy, and the per-tool classification guard. The
`/ssh`/`/repos` operator surfaces are delivered by the repos-panel roadmap RP003 on top of
this contract.

User or operator value: **the capability the owner asked for.** A remote directory that
reads, edits, searches and shells like a local one, and a row in `/repos` that says so.

Exit conditions: a forwarded `read` and a forwarded `bash` execute on the host with the
local disk untouched; a remote session/turn/subagent runs through proxy tools; cancelling a
forking command kills the group; a disconnect reattaches and drains the same invocation id;
an unclassified tool fails the build; a remote directory can be listed/created through the
node RPC for registration.

Deferred work: LSP and Git forwarding including remote managed worktrees (R006); the badge
and health layer (R007); live operator UI and LAN receipt (RP003).

Plan: `plans/implementation/remote-workspace/R005-tool-call-wire-and-forwarding.md`

### R006 — LSP and Git on the target

Class: **capability**

Objective: language-server and Git operations for a remote workspace run on the host, with
host-relative diagnostic paths, and no local spawn for a remote workspace.

Dependencies: R005.

Deliverable boundary: the node hosts the existing LSP and Git services; the coordinator's
services dispatch by target; admission still passes through the existing gates.

User or operator value: diagnostics, symbol navigation and Git reads/writes work where the
code is.

Deferred work: LSP write operations beyond the existing checked-preview contract.

Plan: **not written** — R005's wire shape is a hard input.

### R007 — Projection, badge and health

Class: **polish** (on top of a correctness boundary)

Objective: `/workspace` renders the target, and health distinguishes "the daemon is up"
from "this host is reachable right now" without a probe storm.

Dependencies: R005 (and R003 for the target record).

Deliverable boundary: `ProjectWorkspaceSummaryDto` gains an additive target, the row note
renders `user@host · ssh`, and a bounded health layer feeds it from one cached answer
rather than a per-render connection.

User or operator value: the second half of the owner's request — that a remote workspace is
visibly remote and named.

Deferred work: cross-target dashboards (R009).

Plan: **not written** — R005 decides what an unhealthy target means.

### R008 — Remote PTY

Class: **capability** — **blocked**

Objective: a remote workspace's `terminal` tool drives a host PTY under a decided
authorization contract.

Dependencies: R005, and R001 of
`plans/subsystems/remote-interactive-process-authorization-corrective-roadmap.md`, whose
ADR must be accepted before any implementation. That contract is quoted, not re-derived; v1
ships a typed refusal for remote `terminal` rather than a second policy.

### R009 — Multi-target placement

Class: **capability** — future

Objective: one coordinator places work across several targets by capability and locality,
using leases and fencing, with Eggwork serving the batch half.

Dependencies: Phase 15. A remote workspace already constrains placement (ADR-0072 D7), so
this milestone extends one system rather than reconciling two.

## 8. Cross-cutting requirements

### Storage and migration

- One additive migration for the target dimension and one for the host table, each in the
  existing recorded-version pattern.
- `STORAGE_LAYOUT_VERSION` tracks the highest migration.
- The `workspace` table rebuild that target-qualified uniqueness requires is the riskiest
  mechanical step in the line: rows, foreign keys and indexes must be proven preserved by a
  migration test that migrates a populated v95 database.
- No secret material in any table; an identity is a reference.

### Protocol and compatibility

- `ProjectWorkspaceSummaryDto` and any host DTO gain **additive, optional** fields; an
  older frontend keeps working and simply does not show the badge.
- The node wire is versioned by `apiVersion`; an unknown capability is refused.
- `buildId` is reported and recorded; in v1 a mismatch is a diagnostic, not a refusal.

### Security and authorization

- Strict host keys; CodeGG's own trust store; no TOFU; no auto-accept (ADR-0073).
- Credentials by reference only; no key material in payloads, labels, logs, transcripts or
  artifacts.
- Registration is a configuration act under the existing `LocalOwner`-only rule, extended
  with a capability for "may reach this host".
- Every effect on a host is audited with **target attribution**.
- The node socket joins the sandbox home-relative deny list from the first commit that
  creates it.

### Concurrency, cancellation, and recovery

- One `ControlMaster` per host; bounded connect and read deadlines.
- Cancellation kills the process group; `cancel` answers `acknowledged: false` when it
  cannot, and that answer is meaningful.
- A reconnect drains the same invocation id; the attempt id never changes.
- The node daemon's idle timer is independent of the proxy's lifetime.

### Observability and audit

- Typed failure codes from day one: unreachable, DNS, TCP, host key unknown, host key
  changed, auth failed, auth requires interaction, node missing, version mismatch, path not
  a directory, path not absolute, sandbox unavailable, profile not satisfiable, link lost,
  cancelled, artifact too large, protocol mismatch, capability missing.
- `doctor remote` reports per host: reachable, node version, obtained isolation, socket
  path, last error.
- No remote file contents or command output in a health record.

### Performance and resource use

- A twenty-tool turn is one TCP connection, not twenty handshakes.
- Output is bounded at the boundary with a defined overflow (an artifact plus a fetch), never
  "the first N bytes and hope".
- The probe is one fixed script; the health layer does not reconnect per render.

### Documentation and operations

- `architecture/workspace.md`, `architecture/storage-catalog.md`,
  `architecture/project_catalog.md`, `docs/tools.md` and `architecture/tool.md` all
  describe the local-only rule today and would become false.
- A new `architecture/remote-workspace.md` owns the target model, the node role and the
  wire.
- Operator docs: how to install a node by hand (v1), how to trust a host, what "system" config
  mode means, and how to remove a host without deleting history.

## 9. Verification strategy

- **No test may skip when no SSH server is present.** The honest form is a loopback
  `sshd` in the Linux hosted lane, the pattern the Eggwork line already uses for a real
  loopback node. A fixture that returns early when `sshd` is absent is the "test that can
  never fail" this repository has removed repeatedly.
- **A fake node over a pipe** for the wire: initialize, attach, invoke, cancel, shutdown,
  version and build mismatch, and a mid-invocation disconnect that must resume under the same
  id. No network.
- **Type-level evidence** for the path identity: a test that fails to compile if a remote
  root is converted into a `PathBuf`, plus the static guard and its `--self-test`.
- **Negative tests first** for host keys, credential failure, path escape on the host,
  isolation not obtained, and cancellation of a forking command.
- **The LAN host in the research record is a manual receipt, not CI evidence.** It is a
  private address, not internet-exposed, and it is provided for operator checks; no closure
  may cite it as automated evidence, and no closure may cite a test it did not run.
- Every closure states local versus hosted evidence truthfully, and names what was not run.

## 10. Risks and decision points

| # | Risk or decision | Disposition |
|---|---|---|
| D1 | SSH configuration surface and its local-execution risk | ADR-0073 (proposed). Gates R002; nothing else may assume its answer |
| D2 | Target identity and the node's authority boundary | ADR-0072 (proposed). Gates R001 and R003a |
| D3 | Which side stores artifacts | Decided in R005's plan; the constraint (bounded, typed overflow, resumable) is fixed now |
| D4 | Node discovery: PATH through the login shell, or an explicit command per host | R003. Both, with PATH as the default, is the current expectation and is not yet a decision |
| D5 | Remote PTY authorization | Owned by the authorization corrective's R001 ADR. R008 stays blocked; v1 refuses |
| D6 | Does a remote workspace become a job target? | No in v1 (ADR-0072 D7). R009 extends placement rather than adding a second system |
| D7 | Node privileges on a shared host | Phase 15. v1 uses the SSH user's uid and says so |
| R1 | The `workspace` table rebuild | The highest mechanical risk in R001; a populated-database migration test is mandatory and an unsafe rebuild is a stop condition |
| R2 | Remote isolation differs per host | Obtained-fact reporting plus fail-closed; no host is assumed capable |
| R3 | Two configuration paths (`codegg` / `system`) | Test both; the opt-in's cost is printed, and its removal would be a supersession |
| R4 | Pre-installed node friction | Accepted for v1 by owner decision; R004 is deferred, not cancelled |
| R5 | Scope creep into federation | R009 is explicitly Phase 15 work; this roadmap does not open it |

## 11. Completion definition

This roadmap closes when a reader can state, from repository evidence:

1. that a remote root cannot be interpreted as a local path, proven by a type boundary and a
   guard that fails on injection;
2. that a user can add `user@host:/path`, see it in `/workspace` marked remote and
   named, and execute the ordinary tool surface there with local-equivalent semantics;
3. that LSP and Git operations for that workspace run on the host;
4. that a dropped link does not lose accepted work, does not mint a second attempt, and does
   not survive as an orphaned process;
5. that every effect on the host is audited with target attribution, and that the node holds
   no authority;
6. that host-key policy is strict, with a trusted fingerprint recorded by an explicit act;
7. that no closure in the line cites an unrun test or an environment it did not have.

R008 and R009 are explicitly **not** part of this completion: they are separate workstreams
that this line's contracts make possible.

## 12. Milestone status

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| R001 target model and storage | **closed** | `plans/implementation/remote-workspace/R001-target-model-and-storage.md` | `plans/closure/remote-workspace/R001-status.md` | — |
| R002 SSH connection manager | **conditionally closed** | `plans/implementation/remote-workspace/R002-ssh-connection-manager.md` | `plans/closure/remote-workspace/R002-status.md` | Live-host probe and on-host forked-survivor evidence not obtained; deterministic fake-`ssh` tests and both guards green |
| R003 config and registration | **closed 2026-12-19** (tool-call refusal carried to R005) | `plans/implementation/remote-workspace/R003-config-and-remote-registration.md` | `plans/closure/remote-workspace/R003-status.md` | — (R001/R002/R003a closed; ADR-0104/0105 accepted) |
| R003a node role and proxy | **closed** — closure `plans/closure/remote-workspace/R003a-status.md` | `plans/implementation/remote-workspace/R003a-node-role-and-proxy.md` | — | — |
| R004 install and bootstrap | **deferred** | — | — | No release binaries; `RELEASING.md` records a manual pipeline |
| R005 tool wire and forwarding | **closed 2026-12-20** | `plans/implementation/remote-workspace/R005-tool-call-wire-and-forwarding.md` | `plans/closure/remote-workspace/R005-status.md` | — (R003 closed 2026-12-19; R003a closed; live LAN receipt recorded by repos-panel RP003 closure `plans/closure/repos-panel/003-status.md`) |
| R006 LSP and Git on the target | eligible for fresh planning (R005 closed 2026-12-20) | — | — | — |
| R007 projection and health | eligible for fresh planning (R005 closed 2026-12-20) | — | — | — |
| R008 remote PTY | **blocked** | — | — | Remote-authorization ADR (owned elsewhere) |
| R009 multi-target placement | future | — | — | Phase 15 |

ADR-0072 and ADR-0073 were accepted on 2026-11-28; ADR-0104 and ADR-0105 were accepted on
2026-12-18. R001, R003, R003a and R005 are **closed**, and R002 is **conditionally closed**
on live-host evidence. R003 and R005 plans were registered as proposed on 2026-12-18
(workorder 5) and promoted to **ready for handoff** after review; R003 closed on 2026-12-19
(`plans/closure/remote-workspace/R003-status.md`) and R005 closed on 2026-12-20
(`plans/closure/remote-workspace/R005-status.md`). R005 delivers the forwarded tool wire,
proxy/refusal registry, remote session/turn/subagent execution and directory RPCs with
deterministic fake-node evidence; the live LAN receipt and `/ssh`/`/repos` operator
surfaces are completed by repos-panel RP003 (closed 2026-12-20,
`plans/closure/repos-panel/003-status.md`). R006 and R007 are now eligible for fresh planning.

## Source verification

2026-12-19: re-read §4–§12 against baseline `43e6f3043`; R003 is closed at
`plans/closure/remote-workspace/R003-status.md` and R005 is eligible with R003's closure
landed. Earlier 2026-12-18: re-read against `d0690908a` and the workorder-5 requirements;
linked the new R003/R005 plans, ADR-0104/0105 and repos-panel RP003 surface.
R001/R002/R003a closure states were verified from `plans/closure/remote-workspace/`.

2026-12-20: re-read §4–§12 and the dependency/status tables; R005 is closed at
`plans/closure/remote-workspace/R005-status.md` (deterministic evidence; live LAN receipt
carried to RP003), R006/R007 are eligible for fresh planning, and RP003 is unblocked.
R001/R002/R003/R003a/R005 closure states were verified from
`plans/closure/remote-workspace/`.

2026-12-20: RP003 closed at `plans/closure/repos-panel/003-status.md`; the live LAN
receipt (`/Users/davidbowman/projects/screenshots/workorder5/receipts/rp003-live/`) and
the `/ssh`/`/repos` operator surfaces are delivered, completing R005's carried live
evidence. ADR-0104 and ADR-0105 status confirmed `accepted` in their source records
(2026-12-18).
