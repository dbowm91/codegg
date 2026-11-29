# Remote Workspace Milestone R003a — Node role and proxy

Status: ready for handoff (ADR-0072 accepted 2026-11-28)

Repository baseline: `77f32ebed` (`origin/feat/auto-20261126-cae46b00`)

Source roadmap:

- `plans/subsystems/remote-workspace-and-ssh-execution-roadmap.md` §7 R003a

Long-term requirements:

- `plans/002-long-term-roadmap.md` — Phase 14 (a remote execution boundary bound to the
  target) and Phase 15 (the same process becomes a leaf node)
- `plans/001-terminology-and-domain-model.md` — *execution node*

Applicable ADRs:

- `plans/adrs/ADR-0072-remote-workspace-target-identity-and-node-execution-boundary.md`
  (**proposed** — must be accepted before implementation opens)
- `plans/adrs/ADR-0073-ssh-transport-trust-and-host-configuration-surface.md` (transport;
  not a dependency of this milestone)

Primary class: **infrastructure**

## 1. Objective

`codegg node` exists as a role with two modes: `--run` starts a store-less execution daemon
on a unix socket, and `--proxy` bridges stdio to it and starts it when absent. The daemon
constructs the **real** tool registry at the attach root, proves which sandbox it actually
obtained, and refuses to run when it can obtain none.

**It does not execute a tool call.** `invoke` is R005's contract. This milestone's closure
may claim only that the node starts, handshakes, binds a workspace, reports obtained isolation
and serves health — never that a remote workspace runs anything.

## 2. Why this milestone is ready

Not ready yet: ADR-0072 is `proposed`. Nothing else gates it. It is independent of R001 and
R002 — the node speaks stdio to a local socket, so it can be built and tested with no SSH
anywhere.

## 3. Current implementation evidence

At baseline `77f32ebed`:

- **The role has a precedent.** The CLI's subcommand enum carries `Commands::Host` for
  `codegg host --stdio`; a second role is one variant plus a module, not a second binary
  family.
- **The framing and capability conventions exist.** `crates/codegg-host-protocol` defines a
  numeric `API_VERSION`, an `initialize` exchange and a capability list that **refuses**
  an unknown capability with `unsupported_capability`. Only the conventions are reused: the
  embedding wire and the node wire have different trust directions, so the node gets its own
  types crate.
- **Obtained facts have a shape.** `crates/codegg-sandbox` reports enforcement as obtained
  facts rather than as a claim derived from the request (`SandboxExecutionOutcome`,
  `landlock.rs`), and the AGENTS contract states the rule: "Enforcement is reported as
  obtained facts, not as a claim derived from the request."
- **The sensitive-path deny list exists** in `crates/codegg-sandbox/src/policy.rs` and
  covers home-relative credential stores. The node's socket must join it.
- **The tool registry is built from one root.** Thirteen families are constructed with
  `with_allowed_root` in `src/tool/mod.rs`, and the factory wires a `FsRunStore` at
  `<workspace>/.codegg/runs/`. That last fact is this milestone's one genuine design
  question (see §6, "the run store question").
- **The sandbox helper is a strict sibling.** `src/install.rs` validates that
  `codegg-sandbox-helper` sits beside the binary and refuses a missing, symlinked or
  non-executable one. A node installed without it starts and then fails every sandboxed tool,
  which is why this plan's §13 requires a startup refusal rather than a later failure.

## 4. Invariants that must not regress

- **The node holds no authority**: no approval, no policy decision, no audit authorship, no
  session, no project, no scheduler, no job.
- **Obtained, not declared.** `attach` answers with what the launch actually got; a profile
  the host cannot satisfy fails closed **before** any tool could run.
- **A capability that is not implemented is not advertised.** In this milestone the node
  advertises lifecycle only; a request for `fs` is refused, not ignored.
- **The socket is private**: a `0700` directory, a `0600` socket, and a peer-uid check.
- **The socket is a sandbox-escape surface** and joins the deny list in the same commit that
  creates it, not later.
- **Never TCP.** No listener on any network interface, ever, in any mode.

## 5. Scope

### In scope

- A new `crates/codegg-node-protocol`: wire types, method and capability names, error
  classes, framing helpers. Types only, no authority, no I/O beyond the frame codec.
- `src/node/`: socket lifecycle, handshake, attach/detach, health, shutdown, registry
  construction, isolation preflight, proxy and auto-start.
- `codegg node --run` and `codegg node --proxy` with explicit flags for the socket path.
- The socket's deny-list entry and its test.
- The construction proof: the registry is built at the attach root and reports how many tools
  it constructed.

### Explicitly out of scope

- `invoke`, `cancel`, the proxy tool registry, per-tool classification (R005).
- LSP and Git service dispatch on the node (R006 — the services are constructed, not
  exercised).
- Install, version selection, artifact verification (R004). The node reports its `buildId`
  and version; it does not compare them to anything.
- Any SSH code. The proxy is transport-agnostic stdio.
- Durable node identity, enrolment, certificates (Phase 15).
- A Windows node: no filesystem-enforcement backend is registered for Windows, so a node there
  could only run unconfined. A Windows build refuses with a typed code.

## 6. Required production changes

### Core/domain

- Nothing in `codegg-core`. The node is an executor: it must not gain a durable identity or
  a store, and putting its types in the core crate would invite exactly that.

### Storage and migrations

- No database and no migration. The node's only on-disk footprint is its private directory:
  the socket, a lock file, a disposable scratch root, and nothing else.

- **The run store question.** The tool factory wires a run store inside the workspace. The node
  must not create one there: that directory belongs to the user's project and would make the
  node a second artifact authority. The node therefore constructs the registry with its run
  store rooted in its **own disposable scratch** (`<node-dir>/scratch/`) and states in its
  closure that this scratch is node-local working space, not a session artifact store. If the
  factory cannot express that without duplicating tool construction, that is a **stop
  condition** — a second tool implementation is forbidden by ADR-0072 D1/§3.

### Protocol and DTOs

- `crates/codegg-node-protocol`: `initialize`, `attach`, `detach`, `health`,
  `shutdown`; a capability set; the error classes from the research record
  (`protocol_mismatch`, `build_mismatch`, `unsupported_capability`, `unknown_method`,
  `invalid_params`, `workspace_unavailable`, `path_escape`, `isolation_not_obtained`,
  `cancelled`, `busy`, `remote_lost`, `internal`).
- Newline-delimited JSON, one object per line, UTF-8, with a hard maximum line length. The
  same framing rule as the embedding wire, so the codebase has one rule rather than two.
- `initialize` answers with `apiVersion`, `codeggVersion`, `buildId`, target triple,
  uid, socket path, the capability set and declared isolation. `attach` answers with the
  **host-canonical** root, the default working directory, the tool count, and requested versus
  obtained isolation.

### Runtime and concurrency

- `--run`: create the private directory (`0700`), bind the socket (`0600`), refuse to
  start if the path is a symlink, write a lock file, serve until `shutdown` or an idle
  timeout.
- Peer-uid check on accept (`SO_PEERCRED` on Linux, `getpeereid` on macOS); a different
  uid is refused. This is unix-only code in a unix-only role.
- `--proxy`: connect to the socket; if absent, start `--run` detached from the same binary
  path and wait a bounded interval for the socket; forward bytes both ways; exit when either
  side closes. The node keeps running after the proxy exits. A `--no-start` flag exists for
  tests and for an operator who manages the daemon themselves.
- Isolation preflight at startup: probe the available backend, and refuse to start when no
  profile can obtain filesystem confinement. The refusal names which backends were looked for
  and what was found — Landlock presence and ABI, bubblewrap presence, Seatbelt on macOS.
- No cancellation surface yet. `shutdown` is the only stop, and it is graceful with a bounded
  deadline.

### Frontend or operator surface

- The two CLI modes and their flags. No TUI surface, no daemon request.

### Security and authorization

- The socket's deny-list entry (`crates/codegg-sandbox/src/policy.rs`) with a test that the
  path is covered.
- Refuse to run as a different uid than the socket owner; refuse a socket path inside a
  world-writable directory.
- `attach` validates the root: absolute, a directory on the host, no symlinked parent
  escape; the canonical form it returns is the one the coordinator stores later.
- The node's environment is not inherited blindly: it does not need the coordinator's
  credentials and must not be given them.

### Documentation and static guards

- `docs/execution-ownership.toml`: the node's own process start (the auto-start path) and
  the socket listener.
- `scripts/check_writer_disposition.py` `PROCESS_SURFACE_FILES`: the node launcher.
- `docs/writer-disposition.toml`: the disposition entry.
- `architecture/remote-workspace.md`: the role, the wire, the socket contract, the
  authority boundary, and why the socket is in the deny list.

## 7. Ordered work packages

### Work package A — Wire types

Intent: freeze the contract before the processes that speak it.

Required changes: the crate, the method and error enums, the capability names, the framing
codec with its bound.

Acceptance evidence: round-trip tests per method; a line longer than the bound is refused; an
invalid JSON line produces a typed error and does not kill the connection; the crate has no
dependency on the tool, sandbox or daemon crates.

### Work package B — Socket and process lifecycle

Intent: a private socket and a supervised daemon.

Required changes: path resolution (explicit flag, else the node's private directory), directory
and socket modes, symlink refusal, lock file, idle timeout, graceful shutdown, stale-socket
recovery.

Acceptance evidence: modes asserted on disk; a symlinked path refused; a stale socket file
from a dead process is recovered rather than fatal; shutdown reaps within its deadline.

### Work package C — Handshake, attach and health

Intent: the four lifecycle methods, with obtained facts.

Required changes: `initialize` with the fact set and capability refusal; `attach` with root
canonicalization, registry construction and isolation reporting; `detach`; `health` with a
bounded answer; `shutdown`.

Acceptance evidence: initialize succeeds and reports the protocol version; a request for an
unadvertised capability is refused with its own code; attach on a missing directory refuses
with `workspace_unavailable`; attach reports a requested profile and a different obtained
fact when the host cannot satisfy it, and **fails closed**; the tool count is non-zero and
matches the registry actually built.

### Work package D — Proxy and auto-start

Intent: one command the coordinator can run, with a reconnect story.

Required changes: the byte bridge, the absent-socket start path, the bounded wait, the
`--no-start` flag.

Acceptance evidence: with no daemon, the proxy starts one and completes a handshake; a second
proxy connects while the first is open; killing the proxy leaves the daemon serving; killing
the daemon turns the next request into a typed `remote_lost` rather than a hang.

### Work package E — Declarations, deny list and documentation

Intent: make the new surface visible to the guards and safe on the host.

Required changes: the manifests and disposition entry, the deny-list entry and its test, the
architecture document.

Acceptance evidence: both guards pass and each fails when its declaration is removed; the
deny-list test fails if the socket path is removed from the policy.

## 8. Failure, cancellation, restart, and contention semantics

- **Daemon crash**: the socket file remains; the next proxy removes a stale socket only after
  proving no process holds it, and a held socket is `busy` rather than stolen.
- **Proxy death**: the daemon keeps serving; an attach from the next proxy is a new
  connection, and because no invocation exists yet there is nothing to drain.
- **Shutdown during an attach**: attach either completes or refuses; it never half-binds.
- **Two attaches for the same root**: both succeed and report the same canonical root; the node
  does not arbitrate ownership, because that authority is the coordinator's.
- **Two attaches for different roots**: allowed. The node is not a one-workspace process.
- **Idle timeout**: the node exits only when no connection is open and no work is in flight. A
  timeout is not an error and leaves no state.

## 9. Compatibility and migration

- No storage, no durable payload, no protocol shared with an existing peer.
- The wire is versioned from the first commit; there is no pre-existing node to be compatible
  with, so `apiVersion` starts at 1 and a mismatch is refused rather than negotiated down.
- An older coordinator does not exist either, so no downgrade path is claimed.

## 10. Required tests

### Focused unit tests

- Framing: round trip, over-long line, invalid JSON, partial line at EOF.
- Capability refusal; unknown method; invalid params.
- Socket path validation: symlink, world-writable parent, relative path.

### Integration tests

- A forked `--run` plus `--proxy` over pipes: initialize, attach, health, detach, shutdown.
- Auto-start: no daemon present, proxy starts one, handshake completes.
- Registry construction: thirteen families constructed at the attach root; the count is
  reported and non-zero.
- Isolation: a simulated unavailable backend refuses to start, with the typed code naming what
  was looked for.

### Restart and recovery tests

- Kill the daemon, leave the socket, start again: the stale socket is recovered.
- Kill the proxy mid-handshake: the daemon stays healthy and the next proxy succeeds.

### Contention tests

- Two proxies, one daemon, both handshakes complete.
- Two sequential attach/detach cycles leave no leaked connection.

### Security and negative tests

- Socket mode is `0600` and the directory `0700`, asserted from the filesystem.
- A peer with a different uid is refused (Linux; if the lane cannot create a second uid, the
  code path is unit-tested at the credential check and the closure says the live case was not
  run — it must not be silently skipped).
- The socket path is covered by the sandbox deny list.

### Migration and compatibility tests

- Not applicable; recorded as such.

## 11. Required verification commands

```bash
cargo test -p codegg-node-protocol
cargo test --lib node
cargo test --test remote_workspace -- node
cargo clippy -p codegg-node-protocol --all-targets -- -D warnings
python3 scripts/check_execution_ownership.py
python3 scripts/check_writer_disposition.py
cargo fmt --all
./scripts/verify.sh quick
```

The implementation agent records the final commands; nothing unrun is cited.

## 12. Documentation updates

- `architecture/remote-workspace.md` — new: the role, the wire, the socket contract, the
  authority boundary, the run-store decision.
- `docs/remote-workspace.md` — how to run a node by hand, and what it refuses.
- The two manifests and the disposition entry.
- `plans/subsystems/remote-workspace-and-ssh-execution-roadmap.md` §12 status.

## 13. Acceptance criteria

1. `codegg node --run` starts, binds a `0600` socket in a `0700` directory, and refuses to
   start when no enforceable sandbox profile is available.
2. `codegg node --proxy` bridges stdio, starts the daemon when absent, and survives the
   daemon's lifetime independently of its own.
3. `initialize` negotiates `apiVersion 1` and a capability set; an unadvertised capability
   is refused, not ignored.
4. `attach` returns the host-canonical root, a non-zero tool count, and **obtained**
   isolation; a profile the host cannot satisfy fails closed.
5. The socket is covered by the sandbox deny list, and the guard test fails if that entry is
   removed.
6. Nothing is executed: no `invoke` path exists, and the closure says so.

## 14. Stop conditions

Stop and report rather than improvise when:

- the real registry cannot be constructed without writing a run store into the workspace, or
  without duplicating tool construction;
- obtained isolation cannot be reported truthfully for a backend the repository supports;
- the socket cannot be peer-checked on a supported platform and the only alternative is an
  unauthenticated local socket;
- the node needs a durable identity, a database or an approval surface — all three belong to a
  later decision;
- the wire would need types from `codegg-host-protocol` rather than its conventions.

## 15. Closure evidence required

- The wire transcript of one full lifecycle, from a real forked process, not a mock.
- Filesystem modes of the directory and socket.
- The isolation preflight output on the host it ran on, including the case where it refuses.
- The tool count and the registry construction site.
- The deny-list test, and its failure when the entry is removed.
- The exact commands run, labelled by platform, with anything unrun named — in particular any
  peer-uid case the lane could not create.

## 16. Handoff notes

- `codegg-sandbox-helper` must sit beside the node binary. `src/install.rs` treats it as a
  strict sibling and refuses a missing, symlinked or non-executable one; an operator who copies
  only `codegg` gets a node that starts and then fails every sandboxed tool. Fail at startup
  instead.
- Do not reuse `codegg-host-protocol` as a crate. Reuse its conventions: a numeric protocol
  version, an explicit initialize, and a capability list that refuses rather than ignores.
- The node is unix-only in v1. A Windows build refuses; it does not silently run unconfined.
- Never add a TCP listener "for testing". A test can use a socket path in a temporary
  directory.
- The proxy must not be the daemon's parent in any sense that matters: killing the proxy must
  not kill the daemon.
