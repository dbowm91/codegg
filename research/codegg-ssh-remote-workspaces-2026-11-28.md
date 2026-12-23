# CodeGG SSH Remote Workspaces — Research Record (2026-11-28)

Status: research artifact only. No production code changed. Consolidated direction,
bootstrap flow and handshake are in
`research/codegg-ssh-node-bootstrap-2026-11-28.md`; **v1 scope is pre-installed
nodes only**, decided in `research/codegg-remote-node-v1-2026-11-28.md`. Informs a future
`plans/subsystems/remote-workspace-and-ssh-execution-roadmap.md`; it does not
register one.

Baseline: `77f32ebed` (`origin/feat/auto-20261126-cae46b00`). The investigation
tree was rebased onto that commit before reading, so every citation below is
against that exact tree. No build or test run was performed: the working tree is
byte-identical to the upstream tip, which is a property of the rebase, not test
evidence.

## Why this record exists

The owner asked for a Cursor-style capability, in four parts:

1. configure SSH to remote servers;
2. add a directory on a remote server as a workspace;
3. have it behave exactly like a local workspace, except that `/workspace`
   shows that it is remote and which server;
4. ultimately let one daemon do work across many remote servers as well as local
   environments.

The question to answer was: is SSH the right substrate, can `eggwork`/`eggress`
serve instead, and is it worth installing a small client on the remote host?

**Short answer.** SSH is the right *transport* and the wrong *execution model*.
The connection is the easy half; ~13 tool families, LSP, Git, the PTY, the
RunStore, the sandbox and the writer fence all assume a local `PathBuf`, and none
of them can be emulated over `ssh exec` without either reimplementing them in
shell or accepting a workspace that only *looks* like the local one. The
capability that satisfies all four requirements is a CodeGG execution *node* on
the remote host, reached over SSH — which is what Cursor, VS Code and Zed all
actually do. `eggwork` cannot carry it (argv-first, finite-job, snapshot-upload,
no filesystem or LSP channel) and `eggress` is a forward proxy, not an execution
substrate.

The good news is that CodeGG is unusually well prepared for this: the long-term
spec already declares the phase, the catalog already stores inert SSH locators,
the scheduler already has a typed remote execution target, and the tool registry
is already constructed from a single `workspace_root`.

## 1. What the tree already specifies

### 1.1 The target is declared, not invented

`plans/002-long-term-roadmap.md:595` — **Phase 14, "Remote workspace and SSH
execution abstraction"** — is this request, written as deliverables: workspace
locators and execution targets; local and SSH targets behind a common backend;
host registration, strict host-key verification, credential references,
connection pooling, process cancellation, remote path canonicalization;
project-relative remote file operations and artifact transfer; **"bind remote
LSP/Git/tool execution to the target rather than coordinator-local paths"**; and
remote health/capability reporting. Its exit criteria are that a session can
bind to an SSH workspace, tools execute on the intended host, **remote paths are
never interpreted as local paths**, and cancellation/disconnect produce
deterministic attempt state. `plans/000-long-term-specification.md:58` lists
"local and remote workspace support, including SSH-backed execution targets" as
primary product goal 8.

Phase 15 (coordinator/leaf enrollment over mutual TLS) and Phase 16 (cross-node
scheduling) are the multi-server end state the owner described. Phase 14 is
deliberately the stepping stone that ships a single-direction remote workspace
before federation exists.

So the shape of the work is already decided at the roadmap level. What has not
been decided is the execution model, which is the whole substance of this record.

### 1.2 The catalog already stores SSH locators — and keeps them inert on purpose

`crates/codegg-core/src/project_catalog.rs:64` defines:

```rust
pub enum Locator {
    Local { workspace_id: WorkspaceId, canonical_root: PathBuf },
    Ssh { host: String, port: Option<u16>, user: Option<String>, path: String, label: Option<String> },
    LinkedNode { node_id: NodeId, alias: Option<String>, path_hint: Option<String> },
}
```

`project_locator` persists `ssh_host`, `ssh_port`, `ssh_user`, `ssh_path`,
`ssh_label`, with a `locator_kind` discriminator. `attach_locator`
(`project_catalog.rs:1313`) validates a `Local` locator against
`workspace_project_binding` and, for `Ssh`/`LinkedNode`, "only placeholder data
is stored". `Locator::summary()` (`:103`) deliberately **omits** the remote path
so no caller can mistake it for a local one.

Three invariants are enforced, not merely documented:

- `scripts/check_project_catalog_invariants.py` fails the build if `Locator::Ssh`
  or `Locator::LinkedNode` gains a method returning `&Path`/`PathBuf`, or if the
  storage tuple starts populating `canonical_root` from a remote arm.
- `plans/closure/project-catalog/001-status.md` records the acceptance evidence
  ("Remote locators are inert and cannot be coerced to local paths").
- `Locator::Ssh` has no `workspace_id`, so it cannot participate in
  `workspace_project_binding` at all.

This is the single most important existing fact for the design: **the "add a
remote directory as a workspace" primitive exists as a deliberately dead end.**
Activating it is a recorded decision with a guard to update, not a green-field
feature.

### 1.3 Jobs already have a typed remote target

`crates/codegg-core/src/jobs` (`ExecutionTarget`) is `Local` or
`EggworkNode { node_id }`. `src/scheduler/eggwork.rs` is a 4,120-line production
executor over it; `src/core/remote_targets.rs` is the fail-closed admission
policy (no node approved ⇒ everything refused); `eggwork-fixed-target-remote-execution`
M001–M003 are closed with hosted-CI evidence.

That means "run this finite job on another machine" already works, with real
mTLS, leases, idempotency and workspace transfer. It does not mean "this
workspace lives over there".

### 1.4 Remote *frontend* attachment already exists

`codegg server --standalone-core` runs the Axum HTTP/WS server with token auth
(`crates/codegg-cli/src/main.rs:5348`, `src/server/http.rs`); `codegg attach
http://host:port --token` drives it (server-feature-gated, `main.rs:5432`). A
remote TUI can therefore already attach to a daemon on another machine **today**,
over an SSH port-forward if the operator wants encryption in transit.

But `cmd_server` refuses to start without `--standalone-core` and prints: "this
defeats the single-daemon invariant and is for development use only"
(`main.rs:5320`–`:5333`). It also initialises a *legacy project store* at the
server's process cwd (`main.rs:5344`). So the existing remote path is explicitly
non-canonical: each such server is a second daemon with its own sessions, its own
jobs, its own store, and no coordination with the local one. It is a demo of the
topology, not an implementation of it.

### 1.5 A headless host protocol exists

`codegg host --stdio` (documented in `docs/embedding.md`, types in
`crates/codegg-host-protocol`, client in `crates/codegg-sdk`) runs one session in
one process over newline-delimited JSON-RPC on stdio, with a caller-supplied
workspace root and no daemon. The obvious temptation is `ssh host codegg host
--stdio`. It is a genuine option to consider (see §3.3 C2), but as shipped it is
an *embedding* contract: one process per session, no multiplexing, no durable
jobs, no workspace registry, no Git worktree model. It is the right protocol
shape and the wrong feature set.

### 1.6 The `/workspace` view is a projection with a place for the badge

`/workspace` is `FrontendEffect`, `CommandDomain::Project`
(`crates/codegg-core/src/command_catalog.rs:1156`): "Global Workspace dashboard:
every authorized project with running, future, and attention state".
`crates/codegg-tui/src/app/state/workspace_view.rs` builds a project → workspace
→ worktree tree of `TreeRow { kind, id, label, note, ... }`, and performs no I/O:
"Every cache here is a projection of a daemon answer" (`:1`–`:10`). Workspace rows
render from `ProjectWorkspaceSummaryDto { workspace_id, display_name,
canonical_root }` (`crates/codegg-protocol/src/dto.rs:371`).

Requirement 3 is therefore a **DTO field plus a `note` string**: add the target
kind and a redacted endpoint to `ProjectWorkspaceSummaryDto`, and the row reads
`srv-a (ssh)` in the existing `note` slot. No new view is needed. The one rule
that must be restated: `Locator::summary()` currently hides the remote path *and*
`path` is never shown because it was never needed; for a remote workspace the
useful label is `user@host:/path`. Displaying it is safe — the invariant that
matters is "never coerced into a local path", not "never displayed", and the guard
already tests the coercion half. That distinction should be written down before
the first patch, or the guard's intent will be misread.

## 2. Why "identical to local" is the hard part

The phrase in the request — "otherwise work more or less the same as locally, but
through the remote shell" — is where the difficulty is. The *shell* half is easy:
`ssh host -- bash -lc '<cmd>'` is a complete answer for `bash`. The other half is
that CodeGG's value is in the tools that are *not* the shell, and every one of
them materialises a local path.

| Coupling | Where | What it assumes |
|---|---|---|
| `WorkspaceRecord.canonical_root: PathBuf` | `crates/codegg-core/src/workspace.rs:93` | a workspace **is** a local directory. Schema: `canonical_root TEXT NOT NULL UNIQUE` (`session/schema.rs:1359`) |
| `WorkspaceRegistry::get_or_register` | `workspace.rs:462` → `canonicalize_workspace_root` (`:597`) | absolute, existing, non-symlink, `is_dir()`, then `tokio::fs::canonicalize`. **A remote path can never pass this** |
| `ExecutionContext` | `workspace.rs:637` | `workspace_root`, `working_directory`, `allowed_read_roots`, `allowed_write_roots` are all `PathBuf`; `resolve_relative_cwd`/`resolve_read_path`/`resolve_write_path` (`:734`, `:757`, `:765`) canonicalize locally |
| 13 rooted tool families | `src/tool/mod.rs:726`–`:1222` (`with_allowed_root`) | `read`, `edit`, `write`, `glob`, `grep`, `list`, `apply_patch`, `diff`, `replace`, `terminal`, the `git` family, `lsp`/`lsp_read`/`lsp_preview_apply`, `codesearch`, `repo_map`, `ci_watch` |
| File tools use `std::fs`/`tokio::fs` directly | e.g. `src/tool/read.rs:389`–`:431` | there is no filesystem trait to substitute. `read` alone re-implements symlink-escape refusal at `:157`–`:203` |
| `edit`/`apply_patch`/`replace` semantics | `src/tool/edit.rs`, `apply_patch.rs`, `replace.rs` | SHA-256 base comparison, workspace lock, atomic replace, checkpoints. Reimplementing these over `sftp` is not a transport problem, it is a correctness problem |
| Sandbox | `src/security/sandbox.rs` re-exports `codegg_sandbox` (Seatbelt / Bubblewrap / Landlock) | enforcement is **local-process** enforcement. A local Seatbelt profile cannot confine a write that happens on another host |
| PTY | `src/interactive_process.rs:1405` (`libc::openpty`) | local PTY only; the attach protocol is a local socket protocol |
| LSP | `src/lsp/` shim over `egglsp` | spawns a language server as a local child with local paths, admission-controlled by the same sandbox machinery |
| Git | `src/git_*.rs`, `egggit` | spawns the system `git` against a local `--git-dir` |
| RunStore / artifacts | `src/tool/factory.rs:241` → `FsRunStore` at `<workspace>/.codegg/runs/` | artifact storage lives *inside the workspace* |
| Writer permit / checkout reservation / worktree lease | `crates/codegg-core/src/writer_permit.rs`, `checkout_reservation.rs`, `run_placement.rs` | every one is keyed on a local canonical checkout path |
| Human shell (`!`/`!!`) | `src/shell/` | a workspace-owned finite local dispatch; the roadmap already says "unsupported remote targets fail explicitly" |

Two consequences follow, and they are the reason this document rejects the two
cheap designs.

**Consequence 1 — per-call SSH forwarding is a rewrite, not a transport.** For the
file family you would need remote `stat`/`readdir`/`realpath`/`open`/`rename`
with the same refusal semantics, for search a remotely-installed `rg`, for
patches a remote application engine, and for edits a remote
`O_EXCL`+`rename` with hash revalidation. Each round trip is a network hop; a
`grep` that visits 400 files is 400 hops or a remote binary the user did not
install. And the local sandbox would be enforcing a policy about files that are
not there.

**Consequence 2 — a mount is a third path identity.** `sshfs`/`rclone` makes the
file tools work with almost no code, and it fails the phase's own exit criterion.
With the remote `/srv/app` mounted at `/Users/me/mnt/app`, the workspace root is
the mount path while every command must use `/srv/app`; `resolve_relative_cwd`
would hand `/Users/me/mnt/app` to a remote shell, LSP diagnostics would report
remote paths the editor cannot open, `apply_patch` would send mount-prefixed
paths to the remote, and the writer fence would key on a FUSE path that the
remote does not have. It also silently makes "remote paths are never interpreted
as local paths" false. Mount is a demo, not a foundation.

## 3. The options

### 3.1 A — SSH only, no remote agent

`bash`/`verify`/`test`/`python_script`/`git` run as `ssh host -- <argv>` with cwd
rewritten to the remote path; file and search tools are refused for remote
workspaces; the model is told to use the shell for everything else.

- Cost: small. One transport, one path-mapping function, one refusal table.
- Effect: a remote workspace that is *not* the same as a local one. No `read`,
  no `edit`, no `apply_patch` preflight, no LSP, no artifact store, no writer
  fence. CodeGG degrades to a shell driver.
- Verdict: useful as an internal stepping stone (and as an honest fallback when
  no agent can be installed), not as the shipped feature.

### 3.2 B — mount the remote filesystem, `ssh` for commands

- Cost: small at first, unbounded in the tail (FUSE on Windows, attribute
  caching, atomicity, rename semantics, inotify for file-change events).
- Effect: file tools appear to work; the two path identities described in §2
  break path policy, LSP, Git and the writer fence; every file op is a FUSE
  round trip.
- Verdict: rejected. It optimises the first hour of work and mortgages the
  architecture.

### 3.3 C — SSH transport + a CodeGG execution node on the host

The local daemon keeps authority. A CodeGG process on the remote host does the
work. Two sub-shapes:

**C1 — remote tool RPC (recommended first target).** The remote process builds a
*real* `ToolRegistry` rooted at the remote path — the same
`build_session_tool_registry` call, the same sandbox, the same LSP and Git
services — and exposes one typed operation: "execute this tool call in this
execution context". The coordinator's agent loop, model, permissions, audit,
sessions, jobs and RunStore stay local. For a remote workspace, the coordinator
registers a proxy `Tool` per name whose body is "serialise, send, await, return
the typed result". Because the remote side runs the real implementations, the
semantics are identical by construction rather than by reimplementation — which
is exactly what "works the same as locally" means when it is true.

The execution context must cross the boundary explicitly: remote root, remote
allowed roots, remote default working directory, sandbox profile, cancellation
token. That is also the clean place to enforce "a remote path is never a local
path": the coordinator's context for a remote workspace carries the remote root
as an opaque string and *no* local `PathBuf`, and the proxy refuses any argument
that resolves against a local root.

**C2 — remote turn worker.** The whole turn runs remotely (Phase 15/16 shape,
and the deferred Eggwork M004 "whole remote AgentRun worker"). Bigger: event
projection back across a link, permission round trips, RunStore on the far side,
budget accounting, reconnect semantics for a *live* turn.

- Cost: a new role for the binary, a tool-call wire, an install/version story,
  remote sandbox qualification, and the artifact question (§5.3).
- Effect: a remote workspace that is genuinely identical, because the tools are
  the same tools on the same kind of machine.
- Verdict: recommended. It is also what the precedent does (§4), and it is the
  only option that satisfies Phase 14's "bind remote LSP/Git/tool execution to
  the target" without inventing a second implementation of each tool.

### 3.4 D — Eggwork as the channel

Already in the tree and already qualified: `eggwork-client` + `eggwork-core`
pinned to `81f34e0`, mTLS, leases, generation reconciliation, retained-manifest
workspace transfer, node-local Landlock enforcement, and a typed remote outcome
model. Any proposal to write a *new* remote execution transport must justify
itself against it.

It cannot carry an interactive workspace, for four structural reasons:

1. **argv-first, finite.** `ExecutionSpec` is a bounded argv plus resources; the
   contract forbids synthesising shell strings to bypass it. There is no
   "open this file", "rename this", "run this LSP request".
2. **Workspace is a snapshot, not a directory.** `build_snapshot` walks the local
   tree, digests it, uploads a manifest and blobs, and the remote materialises a
   *copy*. The roadmap's invariant 9 says a remote workspace is a
   "snapshot/materialization"; "Eggwork cannot mutate the authoritative local
   CodeGG worktree in place". An interactive workspace is the opposite: edits
   must land in the real directory.
3. **No interactive channel.** Events are a bounded journal, output is captured
   artifacts. No PTY, no LSP framing, no fs RPC.
4. **Node posture is coarse.** The pinned node admits only unrestricted specs
   (HTTP 409 otherwise) per the corrective closure, so the isolation model is
   not yet fine-grained enough to hand it a whole interactive session.

Verdict: Eggwork is the right substrate for *batch* work on build nodes — the
half of "work across many servers" that is jobs, not editing — and the wrong
substrate for the interactive half. The two are complementary and should not be
merged. Concretely: keep Phase 14 (interactive SSH workspace) and the Eggwork
line (finite remote jobs) separate, and let Phase 16 place jobs on either.

### 3.5 E — eggress

`eggress` is **not** in this workspace's dependency graph (the only hits are the
eggstack repository URLs). It is "a Rust-native, embeddable, multi-protocol proxy
framework and CLI targeting practical and behavioral parity with Python
`pproxy`" — an outbound proxy. `eggwork-client` already consumes it behind an
`eggress-route` feature (`with_eggress`/`with_eggress_route`), so the only place
it can help today is **reaching** a node or a daemon through a corporate proxy
(HTTP CONNECT), not executing anything.

Verdict: not an alternative to SSH. A candidate connector for the Phase 15 link
when an operator requires proxy egress — which is a real need, and is worth
recording as such, but it is a different milestone.

### 3.6 Comparison

| | Remote fs fidelity | Sandbox honesty | Code cost | Meets "identical" | Multi-server ready |
|---|---|---|---|---|---|
| A — ssh exec only | none | local policy meaningless | low | no | no |
| B — mount + ssh | approximate, third path identity | local policy wrong | low then unbounded | appears to | no |
| C1 — ssh + tool RPC | exact (same code) | remote-enforced | medium-high | **yes** | path to it |
| C2 — ssh + turn worker | exact | remote-enforced | high | yes | **yes (Phase 15/16)** |
| D — Eggwork | n/a (snapshot) | node-enforced | already paid | no (interactive) | yes (jobs only) |
| E — eggress | n/a | n/a | n/a | no | proxy only |

## 4. What the precedent actually does

Cited because the request named Cursor explicitly and because all three systems
converged on the same answer.

- **VS Code Remote-SSH**: "The extension will install VS Code Server on the
  remote OS; the server is independent of any existing VS Code installation on
  the remote OS." "No source code needs to be on your local machine … the
  extension runs commands and other extensions directly on the remote machine."
  Extensions are split into local (UI-ish) and remote (most of them).
- **Cursor**: the same model, being a VS Code fork — a standard OpenSSH session,
  then a small backend installed in the remote home directory that "handles file
  reads, terminal commands, and code indexing on the host", with the local window
  displaying UI and sending edits over the tunnel.
- **Zed**: "Your local machine will attempt to connect to the remote server using
  the `ssh` binary on your path … Zed will download the server on the remote host
  and start it." It uses a **ControlMaster** connection, checks the binary in
  `~/.zed_server` and its version, and then runs the server in **proxy mode**:
  "start the daemon if it is not running, and reconnect to it if it is. This way
  when your connection drops and is restarted, you can continue to work without
  interruption." The local side keeps the UI, Tree-sitter, and unsaved changes;
  "the source code, language servers, tasks, and the terminal all run on the
  remote server."

Three transferable facts:

1. **Nobody emulates a filesystem over SSH primitives.** All three install a
   server and RPC to it.
2. **The system `ssh` binary is the transport, not an embedded SSH library.**
   Zed shells out to `ssh` and relies on ControlMaster. CodeGG already has this
   precedent for Git: `egggit` spawns the system `git`.
3. **The remote server is versioned and reconnects**, so a dropped link is not a
   lost session. That is the requirement that `codegg server --standalone-core`
   currently fails.

## 5. Recommended shape

### 5.1 Topology

```text
local daemon (authority)                    remote host
  session / workspace record                  codegg node --run
  agent loop, model, permissions                real ToolRegistry
  scheduler, jobs, audit                        real sandbox (Landlock/bwrap)
  RunStore, projection, TUI                     real git, real LSP servers
        |                                            ^
        |  ssh (ControlMaster, one mux)              |
        +--- stdio JSON-RPC over 'ssh host codegg node --proxy' ---------+
```

A new role rather than a new binary family: **`codegg node`** reuses the existing
tool registry, LSP service, Git service and sandbox, and owns **no** store, **no**
session, **no** scheduler, **no** approval. It is told the workspace root, allowed
roots, sandbox profile and a cancellation token; it executes and answers.
Authority stays on the coordinator, which is the invariant Phase 15 will need
anyway. The naming rationale (node vs agent vs Eggwork node) is in
`research/codegg-remote-node-v1-2026-11-28.md` §2.

### 5.2 Tool classification

Every tool must be classified once, explicitly, because a tool that is silently
unavailable on a remote workspace is a defect that looks like a bug.

| Class | Tools | Behaviour on a remote workspace |
|---|---|---|
| Forwarded (runs on the host) | `read`, `write`, `edit`, `apply_patch`, `replace`, `diff`, `glob`, `grep`, `list` | proxy to the agent; identical semantics |
| Forwarded process | `bash`, `verify`, `test`, `python_script`, `terminal`, `job` | proxy; the remote scheduler/sandbox owns admission |
| Forwarded source intelligence | `lsp`, `lsp_read`, `lsp_preview_apply`, `codesearch`, `repo_map`, `ci_watch` | proxy; the language server runs on the host |
| Forwarded VCS | `git`, `git_read`, `git_query`, `commit` | proxy; the host's repository is authoritative |
| Coordinator-local | `memory_*`, `skill`/`skill_proposal`, `question`, `todoread`/`todowrite`, `goal_*`, `work_plan_*`, `work_order`, `tool_search`, `context_read`, `image`, `task` | unchanged; these are durable state or human interaction |
| Per-target | `review`, `security`, `research*`, `repo_search`, `websearch`, `webfetch`, `batch`, `batch_fetch`, `evidence_bundle` | decide per backend: the offline/eggsact ones follow the workspace; the network ones stay on the coordinator |
| Must refuse | anything whose local-only nature is load-bearing | typed refusal naming the target, never a silent fallback |

The classification belongs in code as a total function over the tool-name set,
guarded statically, so adding a tool cannot quietly acquire "unavailable when
remote".

### 5.3 Data model and storage

`canonical_root` cannot be reused. Concretely:

1. `workspace` gains a target dimension — either a `locator_kind` column
   (`local`/`ssh`/`linked_node`) plus the existing remote columns, or a nullable
   `canonical_root` with a `CHECK` that a remote row has none. The second is
   simpler but weakens the `UNIQUE` constraint's meaning; the first is cleaner
   and matches `project_locator`'s existing shape.
2. `WorkspaceRegistry::get_or_register` needs a sibling, not a branch: it must
   remain impossible to register a remote path as a local root
   (`canonicalize_workspace_root` is the guard today). The remote path is
   validated by its own rule: absolute POSIX path, no NUL, no control characters,
   canonicalized **on the host** after connection (`realpath -m`-equivalent), and
   stored as text.
3. `ExecutionContext` gains a target, or a remote variant, so that no
   `resolve_*` helper can be handed a remote path and silently canonicalize it
   against the local disk. This is the single most important type change: making
   it a compile error is worth more than any guard.
4. `STORAGE_LAYOUT_VERSION` (`crates/codegg-core/src/storage/mod.rs:61`, currently
   95) must track the new highest migration, and
   `scripts/check_project_catalog_invariants.py` + `architecture/storage-catalog.md`
   must be regenerated in the same commit.
5. `ProjectWorkspaceSummaryDto` gains `target` (kind + redacted endpoint) so the
   `/workspace` badge is a projection, not a guess. `ProjectHealthDto` gains a
   target layer, since "is the host reachable" is now part of health.
6. **Artifacts**: `FsRunStore` is anchored at `<workspace>/.codegg/runs/`
   (`src/tool/factory.rs:241`). For a remote workspace that path is on the host.
   Either the remote agent keeps its own store and the coordinator fetches on
   demand (bounded, sized, resumable) or the agent streams artifacts back and the
   coordinator stores them. Both are defensible; picking one is a milestone-level
   decision, and `max_output`-style bounds must apply at the boundary either way.

### 5.4 Transport: system `ssh`, not an SSH library

No SSH crate is in the dependency graph today (no `russh`, `ssh2`, or
`openssh` in any `Cargo.toml`). Two candidates:

- **System `ssh` subprocess** (Zed's choice; CodeGG's own choice for `git`).
  Zero new dependency, inherits the user's `~/.ssh/config`, agent, ProxyJump,
  known_hosts, hardware keys and MFA prompts, and works behind whatever the
  operator already trusts. Costs: process management, error taxonomy from stderr,
  and the config threat surface in §5.5.
- **`russh`** (pure Rust, async, client and server, no C library). Full control of
  host-key policy and port forwarding in-process; the cost is a large new
  dependency plus reimplementing agent auth, keyboard-interactive, and every
  option the user's config already expresses.

Recommendation: **system `ssh` first**, for the same reason `egggit` uses system
`git` — it is the operator's configured client, and the repository's own
dependency discipline treats a new foundational crate as a decision, not a
detail. Revisit only if a shipped platform needs behaviour `ssh` cannot provide.

Operational requirements that come with it:

- one ControlMaster per host (`ControlMaster=auto`, a `ControlPath` under the
  daemon's own directory, `ControlPersist`) so a 20-tool turn is one TCP
  connection, not 20 handshakes;
- `BatchMode=yes` for non-interactive channels, with an explicit interactive
  path for password/MFA hosts, because a daemon must never block on a TTY it
  does not have;
- bounded connect and read deadlines, and a typed taxonomy that distinguishes
  *host unreachable*, *auth failed*, *host key mismatch*, *agent missing*,
  *binary missing*, *version mismatch* — a single "ssh failed" is not operable;
- cancellation that terminates the process group, not just the child;
- reconnect that does **not** mint a second attempt (the Eggwork line already
  learned this lesson and wrote it into its invariants 5 and 6).

### 5.5 Security: `ssh_config` is a local command-execution surface

This is the finding most likely to be missed, and it interacts badly with the
existing helper-pinning design. From `ssh_config(5)` on this host:

- **`Match exec`** — "The `exec` keyword executes the specified command under the
  user's shell." It is evaluated **while parsing configuration**, before any
  connection. A hostile or merely surprising config file therefore executes local
  code inside the daemon's process tree as soon as we ask `ssh` to resolve a host.
- **`ProxyCommand`** — "executed using the user's shell"; a local process.
- **`LocalCommand`** — "execute on the local machine after successfully connecting".
- **`KnownHostsCommand`** — "a command to use to obtain a list of host keys …
  executed after the files have been read".
- **`IdentityAgent`** — selects an arbitrary UNIX socket for agent auth, which is a
  credential-bearing channel.

Consequences:

1. An `ssh` child is a **process surface** and must be declared in
   `docs/execution-ownership.toml` and in `scripts/check_writer_disposition.py`'s
   `PROCESS_SURFACE_FILES`, exactly as a new launcher is. That guard exists so a
   new launcher is a deliberate edit rather than a silent omission.
2. The invocation must pin what it can (`-o PermitLocalCommand=no`,
   `-o ControlMaster=…`, explicit `UserKnownHostsFile`/`GlobalKnownHostsFile`,
   `-o BatchMode=yes` for non-interactive channels) and must *probe* the rest.
   `Match exec` has no "disable" switch, which makes it an **open question**
   (§9) rather than a solved one: either the first connection runs with the user's
   real config and accepts that parsing it executes their expressions (the status
   quo for every SSH-using tool), or CodeGG requires an explicit per-host config
   file it controls. `ssh -G host` is the only way to read the effective
   configuration, and it evaluates the same file, so "inspect before trusting" is
   not available.
3. Host-key policy must be **strict**: `StrictHostKeyChecking=yes` with the
   operator's known_hosts, and a mismatch must be a typed refusal
   (`host_key_mismatch`) requiring an out-of-band decision. A daemon that
   auto-accepts a key has no authentication story.
4. Credentials stay daemon-owned references, never copied into job payloads,
   labels, logs or artifacts — the rule `remote_targets.rs` already states for
   Eggwork nodes, applied to SSH.
5. Agent forwarding and X11 must be **off** by default; forwarding the local
   agent into a remote host turns one compromised host into the user's whole
   authorized-key set.
6. The remote agent must enforce its **own** sandbox (`Required` Landlock or
   Bubblewrap on Linux; Seatbelt or an explicit refusal on macOS). The local
   profile is not an authority over a remote write. "Required isolation but the
   host cannot enforce it" must refuse before upload, mirroring the Eggwork
   executor's preflight.

### 5.6 Authority, audit, and permissions

- Registering a remote workspace is a configuration act, not a project act:
  `CoreRequest::WorkspaceRegister` is already `LocalOwner`/`proven-local` only
  (`crates/codegg-protocol/src/core.rs:3297`, `architecture/workspace.md`). A new
  `WorkspaceRegisterRemote` should carry the same restriction plus a capability
  for "may reach this host".
- Every forwarded tool call must be auditable with **target attribution** — the
  audit record must say which host performed the effect, or "who deleted that
  file" becomes unanswerable. `NodeId`/`host fingerprint` belongs in the record.
- Permission prompts stay coordinator-side (the human is there); the remote agent
  must not hold an approval authority. That is the same split the WS-attach
  frontend already uses, and it is why `is_ws_attach_transport()` exists as a
  discriminator rather than an `AppMode` check: a remote *answer* must travel the
  remote channel, and the same trap waits here.
- Remote PTY is **already blocked** on an ADR: `remote-interactive-process-authorization-corrective`
  R001 is `proposed` and "no implementation may open before that ADR is accepted".
  A remote workspace's `terminal` tool therefore needs R001's contract, not a new
  one — quote it, do not re-derive it.

### 5.7 Failure taxonomy

Phase 14 already lists the cases. They should be typed values from day one, not
strings: host unreachable, DNS, TCP, host-key mismatch, auth failure (publickey /
agent / password / keyboard-interactive), agent unavailable, remote binary
missing, remote binary version mismatch, remote path not a directory, remote path
not absolute, sandbox unavailable on host, sandbox profile not satisfiable, link
lost mid-call, cancellation acknowledged vs refused, artifact too large, protocol
version mismatch, capability missing. Each needs a stable wire code, because the
TUI must render an actionable line and the audit record must be queryable.

## 6. Work breakdown

Sized as milestones for a future roadmap; **none of this is started**.

| # | Milestone | Class | Notes |
|---|---|---|---|
| R001 | Target model and storage | invariant | `workspace` target dimension, `ExecutionContext` target, remote path type that cannot be a `PathBuf`, migration, layout version, guard + catalog updates. No behaviour change: remote workspaces still refusable |
| R002 | SSH connection manager | infrastructure | system-`ssh` launcher, ControlMaster, deadlines, typed taxonomy, host-key policy, cancellation, pooling, no attempt duplication on reconnect |
| R003 | Config and registration | capability | `[remote.hosts.*]`, credential references, `/workspace add-ssh user@host:/path`, `WorkspaceRegisterRemote`, authorization |
| **R003a** | **Node role (v1 target)** | capability | `codegg node` with `--run` (daemon) and `--proxy` (stdio bridge): no store, no session, no scheduler, no approval; refuses to run without an enforceable sandbox profile. **Pre-installed only** — the coordinator resolves the binary through the remote login shell |
| R004 | Node install and bootstrap | **deferred** | streamed artifact, digest, consent, version-keyed directories, cross-triple resolution. Blocked on release binaries existing; see `research/codegg-ssh-node-bootstrap-2026-11-28.md` |
| R005 | Tool-call wire and forwarding | capability | typed invocation/result, execution-context propagation, per-tool classification, proxy registry, bounded output, artifact strategy |
| R006 | LSP and Git on the target | capability | the node hosts `egglsp`/`egggit` services; diagnostics paths stay host-relative; no local spawn for a remote workspace |
| R007 | `/workspace` projection and health | polish | `target` in DTO, badge in `TreeRow.note`, per-target health layer, reachability without probe storms |
| R008 | Remote PTY | capability | blocked on R001 of the authorization corrective + an accepted ADR; do not fold in |
| R009 | Multi-target placement | capability | the Phase 15/16 direction: one coordinator, several targets, jobs placed by capability/locality. Eggwork serves the batch half |

Ordering matters: R001 before anything, because retrofitting a target dimension
after tools start forwarding is the expensive version. R002 can proceed in
parallel with R003. R005 is the first milestone that produces user-visible
capability and should be scoped to **one tool class** (filesystem) for its first
verification, not to all classes.

**v1 order is R001 → R002 → R003 → R003a → R005 → R006 → R007.** R004 (install)
is deferred until release binaries exist, and R008 stays blocked on its ADR. The
operative v1 scope, the naming decision, and the verified test host are in
`research/codegg-remote-node-v1-2026-11-28.md`.

## 7. Guards and manifests a first patch must touch

- `scripts/check_project_catalog_invariants.py` — it currently asserts remote
  locators stay inert; activating them requires rewriting the assertion into its
  successor ("never coerced to a local path") rather than deleting it. It has
  teeth and should keep them.
- `docs/execution-ownership.toml` — new `ssh` spawn sites.
- `docs/writer-disposition.toml` + `scripts/check_writer_disposition.py`'s
  `PROCESS_SURFACE_FILES` — the launcher list.
- `scripts/check_daemon_cwd_usage.py` — no `std::env::current_dir()` may appear
  in the new module; a remote workspace's root is threaded, never ambient.
- `scripts/check_queue_write_transaction_shape.py`, `check_projection_*` — only if
  the target dimension reaches the queue or the projection.
- A **new** guard for the classification: every registered tool name has exactly
  one remote class, and no class is `unclassified`. Without it, adding a tool
  silently changes remote behaviour.
- `architecture/workspace.md`, `architecture/storage-catalog.md`,
  `architecture/project_catalog.md`, `docs/tools.md` — all describe the local-only
  rule today and would become false.

## 8. Tests Phase 14 already requires, made concrete

Host-key mismatch; credential failure and rotation; remote path escape
(`../`, symlink out, absolute path outside allowed roots — all **on the host**);
connection loss mid-call with a deterministic attempt state; process-tree
cancellation (a remote command that forks must not survive); artifact size
limits; Git and LSP locality (prove the local disk is untouched and the remote
one changed); audit attribution; Linux→Linux end to end; macOS→Linux as the
realistic first pair. Plus two the roadmap does not name but this tree's history
demands: **version mismatch** between coordinator and agent, and **reconnect does
not mint a second attempt**.

Fixtures must not skip when no SSH server is present — that is the
"test that can never fail" pattern this repository has removed repeatedly. A
loopback `sshd` in the Linux hosted lane (the Eggwork line already runs a real
loopback node over mTLS) is the honest form.

## 9. Open decisions for the owner

1. **Config surface for hosts.** Reuse `~/.ssh/config` host aliases (Cursor/Zed
   behaviour, zero new config, inherits `Match exec`) or require a CodeGG-owned
   host table with an explicit config file it controls (safer, more friction)?
   §5.5 makes this a security decision, not a taste decision.
2. **`Match exec`.** Accept that asking `ssh` to resolve a user's host may
   execute the user's own config expressions (status quo for every SSH client), or
   refuse any config containing `exec` and require a dedicated file. There is no
   middle option, and it should be decided before R002.
3. **Artifact storage.** Coordinator-side store with upload, or host-side store
   with bounded fetch? It determines whether a remote workspace works at all when
   the link drops.
4. **Agent distribution.** Ship the whole binary (simplest, matches "one codegg
   executable") or a slim role-only artifact? The binary is ~the same binary; the
   install/verify path is the real question, and it needs a signature/version
   story.
5. **Remote PTY scope.** R008 needs R001's ADR. Ship a workspace without remote
   `terminal` initially (honest, typed refusal) or block on the ADR?
6. **Does an SSH workspace also become a job target?** If yes, does it become an
   `ExecutionTarget` variant next to `EggworkNode`, or does it stay a workspace
   property that constrains placement? This is the seam where Phase 14 meets
   Phase 16, and getting it wrong means two placement systems.

## 10. Suitability verdict, one line each

- **SSH as transport**: yes. Mature, operator-configured, key-based, supports
  multiplexing, tunneling and jump hosts. It is the right wire and the precedent's
  wire.
- **SSH as the execution model**: no. `ssh exec` cannot provide file tools,
  LSP, Git, the artifact store, or an honest sandbox, and pretending otherwise
  produces a workspace that only looks local.
- **Eggwork**: no for interactive workspaces — argv-first finite jobs over
  uploaded snapshots, no fs/LSP/PTY channel. Yes for batch work on build nodes,
  where it is already qualified.
- **eggress**: no. A forward proxy; relevant to reaching nodes through corporate
  egress, not to executing work.
- **Small client on the remote host**: yes, and it is the recommended design.
  It is what Cursor, VS Code and Zed do, it keeps one implementation of each tool,
  it makes "identical to local" true instead of approximate, and it is the same
  process that Phase 15 will need as a leaf execution node. The cost is an
  install-and-version story, which is smaller than reimplementing 13 tool families
  over SSH primitives and then debugging a second, subtly different workspace.

## Sources

CodeGG tree at `77f32ebed`:

- `plans/002-long-term-roadmap.md:595` (Phase 14), `:633` (Phase 15), `:673` (Phase 16)
- `plans/000-long-term-specification.md:58` (product goal 8)
- `plans/001-terminology-and-domain-model.md:211`, `:245`, `:249`, `:462`
  (workspace locator, execution target, remote project, executor)
- `crates/codegg-core/src/project_catalog.rs:64`, `:103`, `:1313`
- `crates/codegg-core/src/workspace.rs:93`, `:462`, `:597`, `:637`, `:734`–`:765`
- `crates/codegg-core/src/session/schema.rs:1359`, `:1703`
- `crates/codegg-core/src/storage/mod.rs:61` (layout version 95)
- `crates/codegg-core/src/command_catalog.rs:1156`
- `crates/codegg-protocol/src/dto.rs:371`; `src/core.rs:3297`
- `crates/codegg-tui/src/app/state/workspace_view.rs:1`, `:52`
- `src/tool/mod.rs:726`–`:1222`; `src/tool/factory.rs:241`; `src/tool/read.rs:157`–`:431`
- `src/security/sandbox.rs`; `src/interactive_process.rs:1405`
- `src/scheduler/eggwork.rs`; `src/core/remote_targets.rs`; `crates/codegg-core/src/run_placement.rs:22`
- `crates/codegg-cli/src/main.rs:5320`, `:5344`, `:5348`, `:5432`
- `docs/embedding.md`; `architecture/workspace.md`; `architecture/workspace_services.md`;
  `architecture/server.md`; `architecture/core.md`
- `plans/subsystems/eggwork-fixed-target-remote-execution-roadmap.md` (§3 invariants 9–11)
- `plans/subsystems/remote-interactive-process-authorization-corrective-roadmap.md` (R001)
- `ssh_config(5)` on this host: `Match exec` ("executes the specified command under
  the user's shell"), `ProxyCommand`, `LocalCommand`, `KnownHostsCommand`, `IdentityAgent`

External:

- VS Code Remote-SSH — https://code.visualstudio.com/docs/remote/ssh/
- Zed Remote Development — https://zed.dev/docs/remote-development
- eggstack/eggress — https://github.com/eggstack/eggress
- Cursor remote SSH (VS Code-derived model, installs a backend in the remote home
  directory) — https://notes.kodekloud.com/docs/Cursor-AI/Understanding-and-Customizing-Cursor/Demo-Remote-Development/page
