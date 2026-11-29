# Remote Workspace Milestone R002 — SSH connection manager

Status: ready for handoff (ADR-0073 accepted 2026-11-28)

Repository baseline: `77f32ebed` (`origin/feat/auto-20261126-cae46b00`)

Source roadmap:

- `plans/subsystems/remote-workspace-and-ssh-execution-roadmap.md` §7 R002

Long-term requirements:

- `plans/002-long-term-roadmap.md` — Phase 14 (host registration, strict host-key
  verification, credential references, connection pooling, process cancellation)

Applicable ADRs:

- `plans/adrs/ADR-0073-ssh-transport-trust-and-host-configuration-surface.md`
  (**proposed** — must be accepted before implementation opens)
- `plans/adrs/ADR-0072-remote-workspace-target-identity-and-node-execution-boundary.md`
  (companion; not a dependency of this milestone)

Primary class: **infrastructure**

## 1. Objective

The daemon can reach a host through the **system `ssh` binary**, with strict host-key
verification against a CodeGG-owned trust store, a typed failure taxonomy, bounded deadlines,
one multiplexed connection per host, process-group cancellation, and a read-only diagnostic
verb that reports what it found. **No remote CodeGG process exists yet**, and nothing is
persisted except an explicitly trusted host key.

This milestone is infrastructure: it produces no user-visible workspace. Its closure may claim
only that a host can be reached, trusted and described — never that a workspace executes.

## 2. Why this milestone is ready

Not ready yet: ADR-0073 is `proposed`. Nothing else gates it. It is independent of R001 and
R003a, so it is one of three parallel first tracks.

## 3. Current implementation evidence

At baseline `77f32ebed`:

- **No SSH implementation is in the dependency graph** — no `russh`, `ssh2` or
  `openssh` in any `Cargo.toml`. There is nothing to replace and no version to reconcile.
- Process spawning is inventoried: `docs/execution-ownership.toml` must declare every
  production spawn site, and `scripts/check_execution_ownership.py` fails the build when a
  spawn is undeclared. `scripts/check_writer_disposition.py` carries a
  `PROCESS_SURFACE_FILES` tuple that must name every CodeGG-managed process launcher.
- `scripts/check_daemon_cwd_usage.py` forbids `std::env::current_dir()` in workspace-bound
  daemon code; a new module inherits that rule, and its root must be threaded rather than
  ambient.
- `crates/codegg-sandbox/src/policy.rs` holds the home-relative sensitive deny list
  (`~/.ssh`, `~/.aws`, `~/.gnupg` and others) that a later node socket must join.
- The CLI's subcommand surface is a single enum in `crates/codegg-cli/src/main.rs`, so a
  read-only diagnostic verb costs one variant plus its handler.
- `crates/codegg-host-protocol` shows the house conventions for a handshake: a numeric
  `API_VERSION`, an `initialize` exchange, and a capability list that **refuses** an
  unknown capability. This milestone borrows no code from it; R003a borrows the conventions.
- `install.sh` already owns a target-triple table for the four supported targets. R002 does
  not need it; the probe reports raw `uname` facts and the mapping belongs to R003/R004.

## 4. Invariants that must not regress

- **No automatic trust.** No code path passes `accept-new`; the single writer of the trust
  store is the explicit trust verb, and it writes only after a confirmation.
- **No TTY wait.** Every daemon channel is `BatchMode=yes`; a host needing interaction is a
  typed refusal.
- **No credential copies.** The host record holds a reference; the launcher passes it to
  `ssh` and logs neither the reference nor anything derived from it.
- **No unbounded wait.** Every child has a deadline and a process group.
- **No local path authority.** The probe runs a fixed script; no user-supplied value reaches
  a shell, and no remote path is ever interpreted locally.

## 5. Scope

### In scope

- A `src/remote/` module: launcher, trust store, fixed probe, typed taxonomy.
- The `codegg` and `system` configuration sources, per host, as ADR-0073 decides them.
- One `ControlMaster` per host with a bounded `ControlPersist`.
- `codegg remote probe <host>` as a **read-only** local diagnostic verb.
- `codegg remote trust <host>` as the only writer of the trust store.
- The process-surface declarations and their guards.

### Explicitly out of scope

- Any remote CodeGG process, node, socket or wire (R003a).
- Any durable host table, registration or workspace (R003).
- Artifact resolution, install, version selection (R004).
- Password or keyboard-interactive authentication (refused by ADR-0073 D6).
- Agent forwarding, X11 forwarding, remote port forwarding.
- A TUI surface of any kind.

## 6. Required production changes

### Core/domain

- A transport-neutral host descriptor value (host, port, user, identity reference, config
  source) in the remote module. It is **not** a `codegg-core` domain type: nothing durable
  reads it in this milestone, and putting it in the core crate would drag a transport concern
  across the boundary the core's own guard enforces.

### Storage and migrations

- None. The trust store is a file the `ssh` binary owns the format of
  (`<data-dir>/remote/known_hosts`), not a database table. A host table is R003.

### Protocol and DTOs

- None. The probe verb is local; it issues no daemon request in this milestone, so no
  `CoreRequest` variant is added. If it later needs to run where the ControlMaster lives,
  that is R003's daemon-side probe.

### Runtime and concurrency

- The launcher builds an explicit argument vector — never a shell string — and pins, per
  ADR-0073 D7: `BatchMode`, `StrictHostKeyChecking=yes`, explicit
  `UserKnownHostsFile` and `GlobalKnownHostsFile`, `PermitLocalCommand=no`,
  `ForwardAgent=no`, `ForwardX11=no`, `ControlMaster`, `ControlPath`,
  `ControlPersist`, `ConnectTimeout`, `ServerAliveInterval`/`ServerAliveCountMax`, and
  a constant locale.
- The child is placed in **its own process group** (`CommandExt::process_group`) so
  cancellation kills the group rather than the proxy alone, and the launcher enforces an
  overall deadline independent of ssh's own timeouts.
- Remote control commands send the script on **stdin** to `/bin/sh -s`, never through
  nested quoting. This is measured behaviour from the research record: two quoting variants
  failed against the real host and the stdin form worked for every fact.
- Failure text is mapped from bounded stderr patterns to typed codes. Raw stderr never
  reaches a user-facing message, a log or an audit record.

### Frontend or operator surface

- Two CLI verbs under a `remote` command: `probe` (read-only) and `trust` (writes one
  known_hosts entry after an explicit confirmation). Both refuse rather than prompt when no
  TTY is available for the confirmation.

### Security and authorization

- The trust verb is the only writer. It displays the SHA-256 fingerprint obtained by
  `ssh-keyscan`, **labelled unauthenticated**, and requires the operator to compare it.
- `GlobalKnownHostsFile` is set explicitly so trust has exactly one source; a host key in
  the system-wide file does not silently satisfy the daemon.
- A changed key refuses with a distinct code and offers no override.
- The child's environment is bounded: no inherited variable can change the resolved host key
  policy.

### Documentation and static guards

- `docs/execution-ownership.toml`: the launcher's spawn site.
- `scripts/check_writer_disposition.py` `PROCESS_SURFACE_FILES`: the launcher file.
- `docs/writer-disposition.toml`: the disposition entry the guard requires.
- A new guard assertion — or an extension of an existing one — that **no source file passes
  `accept-new`** outside the trust verb, with a non-vacuity proof.
- `docs/remote-workspace.md`: how to trust a host, what `codegg` and `system` config
  sources mean, and what the probe reports.

## 7. Ordered work packages

### Work package A — Taxonomy and descriptor

Intent: name every failure before building the thing that produces them.

Required changes: typed codes (unreachable, DNS, TCP, unknown host key, changed host key, auth
failed, auth requires interaction, timeout, no POSIX shell, probe incomplete,
cannot trust without a terminal), the host descriptor, and a table-driven mapping from bounded
stderr samples.

Acceptance evidence: a unit test per code from a recorded stderr sample; a test that an
unrecognised sample maps to a generic transport failure rather than to a specific code.

### Work package B — Trust store and the trust verb

Intent: make trust an explicit, single-writer act.

Required changes: the trust-store path, fingerprint retrieval and display, confirmation, and
the write performed by `ssh` itself (`accept-new` on that one invocation only).

Acceptance evidence: an unknown host refuses the probe; the trust verb writes exactly one
entry; a second trust is idempotent; a changed key still refuses after a trust; the
`accept-new` guard passes and fails on injection.

### Work package C — Launcher

Intent: a pinned, bounded, cancellable ssh child.

Required changes: argv construction, process group, deadline, ControlMaster management,
config-source handling, identity reference handling.

Acceptance evidence: an argument-vector test asserting every pin and the **absence** of any
permissive option; a test that cancellation kills a forking remote command and leaves no
orphan; a test that `ssh -O check` reports a live master after a first probe and that a
second probe reuses it.

### Work package D — Probe

Intent: one fixed script that answers the questions the operator actually has.

Required changes: the script (os, arch, libc, home, home-writable, **exec-capable via a real
ELF copy**, disk, shell, whether `codegg` is present and its version, Landlock presence,
bubblewrap presence, target path is a directory and its host-canonical form), the parser, and
the verb's rendering.

Acceptance evidence: a loopback-sshd test that each fact is reported; a test that a stub-file
exec probe is **not** accepted as evidence (the measured misread in the research record); a
test that a non-directory path refuses with its own code.

### Work package E — Declarations and documentation

Intent: leave the new process surface visible to the guards and to a reader.

Required changes: the two manifests, the disposition entry, the new trust guard assertion, the
document.

Acceptance evidence: both guards pass, and each fails on a deliberately removed declaration.

## 8. Failure, cancellation, restart, and contention semantics

- **Dropped link**: the child exits; the caller receives a typed transport failure; nothing
  durable changed, so a retry is a fresh attempt — there is no attempt identity to duplicate
  in this milestone.
- **Cancellation**: kill the process group, then reap. A remote command that forked must not
  survive; the test fixture is a backgrounded long sleep plus a wait.
- **Deadline expiry**: same path as cancellation, with its own code.
- **Stale control socket**: `ControlMaster=auto` re-establishes; a stale socket is not
  surfaced as a failure.
- **Concurrent probes to one host**: share the master; the launcher must not require exclusive
  access to the socket path.
- **Restart**: nothing to recover. The trust store is a file that survives restart by being a
  file; an invalid or truncated file is a refusal, never a silent re-trust.

## 9. Compatibility and migration

- No storage layout change and no database migration.
- The trust store is new; its first creation is within the daemon's data directory with
  owner-only permissions.
- A host trusted interactively in the user's own file is **not** trusted here; the refusal
  says so explicitly, which is the ADR-0073 D3 consequence and must not read as a bug.

## 10. Required tests

### Focused unit tests

- One per taxonomy code; unrecognised stderr maps to the generic failure.
- Probe parser: complete input, missing key, duplicate key, unexpected key.

### Integration tests

- A loopback `sshd` in the Linux hosted lane: probe success, unknown host key, changed host
  key, auth failure, non-directory path, missing POSIX shell.
- **The fixture must not skip when no server is present.** If the lane cannot provide
  `sshd`, the test fails rather than returning early.

### Restart and recovery tests

- A malformed trust file refuses rather than re-trusting.
- A second process observes the same trust entry.

### Contention and cancellation tests

- Cancelling a forking remote command leaves no orphan (assert by process-group inspection on
  the host).
- Two concurrent probes to one host both succeed and share one master.

### Security and negative tests

- No `accept-new` outside the trust verb, proven by the guard and by its injected-failure
  case.
- A credential reference never appears in output, logs or error text.
- A bounded stderr sample containing a path or a fingerprint is not echoed verbatim.

### Migration and compatibility tests

- Not applicable; recorded as such rather than skipped silently.

## 11. Required verification commands

```bash
cargo test --lib remote
cargo test --test remote_workspace
python3 scripts/check_execution_ownership.py
python3 scripts/check_writer_disposition.py
python3 scripts/check_daemon_cwd_usage.py
cargo fmt --all
./scripts/verify.sh quick
```

The integration family name is a proposal; the implementation agent declares it in
`Cargo.toml` and records the final commands. No closure may cite a command it did not run,
and no closure may cite the LAN host in the research record as automated evidence.

## 12. Documentation updates

- `docs/remote-workspace.md` — new: trust, config sources, probe output, refusal codes.
- `docs/execution-ownership.toml`, `docs/writer-disposition.toml` — the launcher.
- `architecture/process-tool-execution-ownership.md` — one sentence on why an `ssh` child is
  a writer surface at all.
- `plans/subsystems/remote-workspace-and-ssh-execution-roadmap.md` §12 status.

## 13. Acceptance criteria

1. `codegg remote probe <host>` prints the measured fact set, and every failure is a typed
   code with an actionable message.
2. A host absent from CodeGG's trust store refuses with `unknown_host_key` and prints an
   unauthenticated fingerprint; `codegg remote trust` records it only after an explicit
   confirmation.
3. A changed host key refuses and has no override path.
4. The child's argument vector contains every pin ADR-0073 requires and no permissive option.
5. Cancelling a forking remote command leaves no surviving process on the host.
6. Both static guards fail when the new spawn site's declaration is removed.
7. Nothing is persisted except the trust entry, and no workspace can be registered as a result
   of this milestone.

## 14. Stop conditions

Stop and report rather than improvise when:

- ADR-0073 is not accepted, or its decision on the configuration source is changed while the
  work is open;
- pinning a required option proves impossible on a supported platform;
- the probe cannot be made locale- and shell-independent without interpolation;
- a loopback `sshd` cannot be provided and the only alternative is a fixture that skips;
- the work requires a durable host record or a daemon request — that is R003.

## 15. Closure evidence required

- The argument-vector capture for both config sources.
- The trust-store transcript: refusal fingerprint, confirmation, write, and the changed-key
  refusal.
- Cancellation evidence on the host (no orphan), including the fixture used.
- Loopback test output, labelled by lane, with anything unrun named.
- The manifest and guard diffs, plus one injected-failure run per guard.

## 16. Handoff notes

- Never build a remote command by nested quoting. Send the script on stdin to `/bin/sh -s`;
  this is the only form that survived contact with a real host.
- A `noexec` probe must execute a real ELF. A stub text file returns `ENOEXEC` on a
  perfectly executable filesystem and will report a false negative.
- The child is a writer surface by declaration even though it writes nothing locally; the
  guards exist so the next launcher is a deliberate addition.
- Do not use `std::env::current_dir()` for the trust-store path; thread the data directory.
