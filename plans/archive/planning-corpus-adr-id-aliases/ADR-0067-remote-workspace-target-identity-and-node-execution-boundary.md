# ADR-0067 — Remote Workspace Target Identity and Node Execution Boundary

Status: accepted
Date: 2026-11-28
Decision owners: repository owner (David Bowman)

Related specification sections:

- `plans/000-long-term-specification.md` — product goal 8 (local and remote workspace
  support, including SSH-backed execution targets)
- `plans/001-terminology-and-domain-model.md` — *workspace locator*, *workspace root*,
  *execution context*, *execution target*, *remote project*
- `plans/002-long-term-roadmap.md` — Phase 14 (remote workspace and SSH execution
  abstraction), Phase 15 (coordinator/leaf enrollment), Phase 16 (cross-node scheduling)

Affected subsystem roadmaps:

- `plans/subsystems/remote-workspace-and-ssh-execution-roadmap.md`

Companion ADR (independently accepted, gates only the transport):

- `plans/adrs/ADR-0068-ssh-transport-trust-and-host-configuration-surface.md`

## Context

The owner asked for a Cursor-style capability: register an SSH target, add a directory on
that host as a workspace, have it behave as a local workspace except that `/workspace`
marks it remote and names the server, and eventually let one daemon work across several
remote hosts as well as local environments. The direction research
(`research/codegg-ssh-remote-workspaces-2026-11-28.md`) established that SSH is the right
*transport* and the wrong *execution model*: thirteen rooted tool families, LSP, Git, the
PTY, the RunStore, the sandbox and the writer fence all assume a local `PathBuf`.

Phase 14 already declares this work and its exit criteria, including the load-bearing one:
**remote paths are never interpreted as local paths**. Two pieces already exist and are
deliberately inert: `Locator::Ssh` in the project catalog (with a static guard that fails
if it gains a `&Path` accessor), and the `workspace` table's
`canonical_root TEXT NOT NULL UNIQUE`, which makes "a workspace is a local directory" a
storage-level invariant. So this is not a green-field feature; it is the activation of a
recorded dead end, which is exactly the kind of change that needs a decision record before
code.

## Decision drivers

1. **Identity.** A workspace's root must remain interpretable by exactly one authority. Two
   hosts may both hold `/srv/app`; a mount path and a remote path are different things
   and must not be comparable.
2. **Authority.** The daemon is the single authority (singleton daemon, one scheduler, one
   audit trail). A remote execution process must not become a second one.
3. **Equivalence.** "Behaves like a local workspace" is true only if the *same tool
   implementations* run against the remote root. Reimplementing file, search, patch, Git or
   LSP semantics over SSH primitives produces a second, subtly different workspace.
4. **Honesty.** Isolation is reported as obtained, never as requested; a capability that is
   unavailable is a typed refusal, never a silent fallback; a disconnect never mints a
   second attempt.
5. **Reversibility.** The change must be additive for every existing local workspace, and it
   must be possible to land the identity change with **no** behaviour change.

## Considered options

### A — SSH only, no remote process

Run `bash`, `test` and `git` as remote commands; refuse file and search tools for
remote workspaces.

Benefits: smallest transport surface. Costs: no `read`, `edit`, `apply_patch`,
`grep`, LSP or artifact store; CodeGG degrades to a shell driver, and the model must be
told that most of its tools are gone. Failure mode: users conclude the feature is a toy.

### B — Mount the remote filesystem

Benefits: file tools work with almost no code. Costs: a third path identity — the workspace
root is the mount path while every command needs the remote path; LSP reports paths the
editor cannot open; the writer fence keys on a FUSE path the host does not have. Failure
mode: the phase's own exit criterion becomes false while every test still passes, because
the tests would be written against the mount.

### C1 — SSH transport plus a remote CodeGG process exposing one tool-call operation

The remote process builds the *real* `ToolRegistry` rooted at the remote path, with the
real sandbox, LSP and Git services, and accepts "execute this tool call in this execution
context". The coordinator's agent loop, model, permissions, audit, sessions, jobs and
RunStore stay local; for a remote workspace it registers a proxy tool per name.

Benefits: equivalence by construction; one implementation of each tool; the same process
becomes Phase 15's leaf node. Costs: a new binary role, a wire, a version story and remote
sandbox qualification.

### C2 — Whole turn executed remotely

Benefits: the Phase 15/16 end state. Costs: event projection across a link, permission
round trips, a far-side RunStore, budget accounting and reconnect semantics for a live turn
— several milestones before anything is visible.

### D — Eggwork as the channel

Already qualified in this tree (mTLS, leases, generation reconciliation, node-local
Landlock). It cannot carry an interactive workspace: `ExecutionSpec` is a bounded argv for
a finite job; the workspace is an uploaded snapshot rather than a directory; there is no
filesystem, LSP or PTY channel; and the pinned node admits only unrestricted specs.

### E — eggress

A forward proxy that is not in this workspace's dependency graph. It can help *reach* a node
through corporate egress and cannot execute anything.

### Comparison

| | Remote filesystem fidelity | Sandbox honesty | Meets "identical" | Path to Phase 15 |
|---|---|---|---|---|
| A | none | local policy meaningless | no | no |
| B | approximate, third identity | local policy wrong | appears to | no |
| C1 | exact (same code) | host-enforced | **yes** | **yes** |
| C2 | exact | host-enforced | yes | yes (later) |
| D | n/a (snapshot) | node-enforced | no (batch only) | jobs only |

## Decision

**D1 — A workspace carries an execution target.** `WorkspaceRecord` gains a target
identity (kind plus, for SSH, a durable host id) alongside its root. The root's
interpretation belongs to the target; it is never ambient.

**D2 — A remote root is not a `PathBuf`, and that is a type boundary, not a
convention.** The coordinator represents a remote root as an opaque `TargetRoot` that
exposes no `Path`/`PathBuf` accessor and no conversion into one. Every existing local
resolver (`resolve_relative_cwd`, `resolve_read_path`, `resolve_write_path`,
`canonicalize_workspace_root`) therefore cannot be handed a remote root: the change is a
compile error at each call site rather than a runtime check that someone must remember.

**D3 — A remote root is canonicalized on the host, once, at attach**, and stored as the
text the host returned. No local canonicalization ever runs on it. Shape validation
(absolute, bounded, no NUL, no control characters) happens before connecting; existence and
canonical form are the host's answer.

**D4 — Storage records the target and makes uniqueness target-qualified.** The invariant
"two workspaces cannot share a local canonical root" is preserved; "two workspaces cannot
share `/srv/app` on two different hosts" would be a false refusal, so the uniqueness rule
becomes (kind, host, root). This requires a table rebuild in the migration and a
`STORAGE_LAYOUT_VERSION` bump. A nullable `canonical_root` is **rejected**: it weakens
the constraint's meaning and invites a reader to treat absence as "not yet known".

**D5 — The remote process is `codegg node`, and it holds no authority.** It has no
approval, no policy decision, no audit authorship, no session, no store, no scheduler and no
project state. It is told a root, allowed roots, a default working directory, a sandbox
profile and a cancellation token; it executes and answers. Every human decision reaches the
human through the coordinator, on the channel that actually has a human. The word "agent"
is **not** used for it: in this codebase an agent is an LLM agent (`src/agent/`,
`AgentSelect`, `assets/agents/*.toml`).

**D6 — The node wire is newline-delimited JSON-RPC over stdio, and never TCP.** The
coordinator reaches a stdio proxy which connects to a per-user unix socket owned by the node
daemon, so a dropped link does not kill running work and a reconnect drains the same
invocation id. `apiVersion` is the compatibility axis and a capability list that refuses
unknown capabilities is inherited from the existing host protocol's convention; `buildId`
is reported and recorded, and in v1 a mismatch is a diagnostic rather than a refusal,
because a pre-installed node may be built from any commit. The wire types live in a new
`crates/codegg-node-protocol` (types only, no authority) rather than extending
`codegg-host-protocol`: the embedding wire and the node wire have different trust
directions and different evolution pressure.

**D7 — v1 adds no `ExecutionTarget` variant.** A remote workspace constrains where work
may run; it is not itself a schedulable job target. The seam where a workspace target
becomes a placement decision belongs to R009/Phase 16, and pre-empting it would create two
placement systems. Eggwork remains the batch substrate and is not merged with this line.

**D8 — Every tool name has exactly one remote class, enforced by a guard.** The classes are
forwarded to the host, forwarded as a process, coordinator-local, per-target, and
must-refuse. An unclassified tool is a build failure, not a runtime surprise. A tool that
becomes unavailable on a remote workspace without being declared is a defect that looks like
a bug.

**Not decided here**, deliberately: which side stores artifacts (R005, bounded on both
sides); the SSH trust and configuration surface (ADR-0068); remote PTY (R008 — blocked on
`remote-interactive-process-authorization-corrective` R001's ADR, whose contract must be
quoted rather than re-derived); node privileges on a shared host (Phase 15); and any
multi-principal access to a remote host (v1 is the local owner).

## Consequences

### Positive

- Equivalence is a property of construction: one implementation of each tool, so a remote
  workspace cannot drift from a local one.
- The same process becomes the Phase 15 leaf node, so the work is not thrown away.
- The identity change is type-enforced, so "remote path read as a local path" fails to
  compile rather than at 3 a.m.
- A dropped link does not kill work and does not mint a second attempt.

### Negative

- A new binary role and a new wire are a real ongoing cost: two processes to version, and a
  compatibility matrix that must be tested.
- The migration rebuilds the `workspace` table, which is the highest-risk mechanical step
  in R001.
- v1 requires a node the user installed; the friction is real and is not hidden (R004 is
  deferred only because there is no automated release pipeline to build an artifact story
  on).
- A remote workspace is inert between R003 and R005. The roadmap answers that by landing no
  user-facing registration surface before R005.

### Neutral

- `Locator::Ssh` stops being inert. Its guard is **rewritten into its successor**
  ("never coerced to a local path"), not deleted; the invariant survives the activation.
- The node socket becomes a sandbox-escape surface on the host and must join the
  home-relative deny list from the first commit, whether or not install is automated.

## Compatibility and migration

- Existing local workspaces are unchanged: the new target column defaults to local, and the
  local uniqueness rule is preserved verbatim.
- `STORAGE_LAYOUT_VERSION` tracks the new highest migration. `architecture/storage-catalog.md`
  and the project-catalog guard are regenerated in the same change.
- Older durable payloads and older clients keep their behaviour: the new field is additive
  and serde-defaulted where it crosses the protocol.
- A node built before this ADR does not exist, so no node compatibility burden is inherited.

## Security and reliability implications

- Strict host-key verification is not relaxed by a pre-installed node (ADR-0068).
- Isolation is reported as **obtained**; a profile the host cannot satisfy fails closed
  before the tool runs.
- Cancellation kills the process group, not the child; a forking command must not survive.
- A disconnect reattaches to the same invocation id; a dead node yields a typed
  `remote_lost`, never a silent success.
- The node holds no authority (D5), so a compromised node cannot approve its own effects; it
  can only execute what the coordinator already authorized, and every effect is audited with
  target attribution.

## Verification

The decision is implemented when:

1. a remote root cannot be passed to any local resolver — proven by a test that fails to
   compile when the conversion is attempted, plus the rewritten static guard and its
   `--self-test`;
2. a registered remote workspace survives a daemon restart with its target intact, and a
   local workspace registered before the migration still resolves identically after it;
3. two hosts holding the same path register as two workspaces, and two workspaces on one
   host cannot share a path;
4. a forwarded tool executes on the host, the local disk is untouched and the result is a
   typed envelope;
5. a capability the node does not advertise is refused, not ignored.

## Supersession

None. This ADR supersedes no earlier record. It activates an inert contract
(`Locator::Ssh`) that was itself recorded elsewhere, and it is superseded only by a later
ADR that changes the target identity or the node's authority boundary.
