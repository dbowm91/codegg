# ADR-0073 — SSH Transport Trust and Host Configuration Surface

Status: accepted
Date: 2026-11-28
Decision owners: repository owner (David Bowman)

Related specification sections:

- `plans/000-long-term-specification.md` — authorization and principals; locality by default
- `plans/002-long-term-roadmap.md` — Phase 14 (host registration, strict host-key
  verification, credential references, connection pooling)

Affected subsystem roadmaps:

- `plans/subsystems/remote-workspace-and-ssh-execution-roadmap.md`

Companion ADR:

- `plans/adrs/ADR-0072-remote-workspace-target-identity-and-node-execution-boundary.md`
  (the execution boundary this transport carries; accepted independently)

## Context

The direction record recommends spawning the system `ssh` binary rather than embedding an
SSH implementation, for the same reason `egggit` spawns the system `git`: it is the
operator's configured client, it inherits jump hosts, agent auth, hardware keys and
`known_hosts`, and it adds no foundational dependency. That recommendation was left as an
open decision because it collides with a fact that is easy to miss and impossible to wish
away.

**An `ssh` child is a local command-execution surface.** From `ssh_config(5)` on this
host:

- `Match exec` "executes the specified command under the user's shell", **while the
  configuration is being parsed**, before any connection;
- `ProxyCommand` and `LocalCommand` run local commands under the user's shell;
- `KnownHostsCommand` obtains host keys by running a command;
- `IdentityAgent` selects an arbitrary UNIX socket as a credential-bearing channel.

There is no switch that disables `Match exec`. `ssh -G host` prints the effective
configuration but evaluates the same file, so "inspect before trusting" is not available:
any attempt to learn what the file says is itself the execution.

That makes the *mechanism* a binary choice. The *product* still has a choice, because the
daemon does not have to use the user's file for every host. This ADR decides both.

## Decision drivers

1. A daemon must never execute a command because it was asked to resolve a host name,
   without the operator knowing that is what it does.
2. A host key accepted for a human's interactive session must not silently authorize a
   daemon, and a key the daemon accepted must not widen the human's trust.
3. Credentials are the user's. The daemon borrows a reference, never a copy.
4. A daemon has no TTY. It must never park on a prompt nobody can answer.
5. The common case (a host, a key or an agent, a path) must be one command, not a
   configuration exercise.

## Considered options

### A — System `ssh` with the user's own configuration

Benefits: zero new dependency; every existing `~/.ssh/config` feature works (ProxyJump,
agent, MFA, hardware keys); it is what every SSH-using tool does. Costs: resolving a host
may execute local commands from a file the daemon does not own; trust and credentials are
shared between the human and the daemon principal. Failure mode: a config the user did not
write executes inside the daemon's process tree, and no audit record says so.

### B — Embed an SSH implementation (for example `russh`)

Benefits: full in-process control of host-key policy and channel framing; no subprocess.
Costs: a large new foundational dependency; reimplementing agent auth,
keyboard-interactive, ProxyJump and every option the operator's config already expresses;
and CodeGG's own dependency discipline treats a new foundational crate as a decision, not a
detail. Failure mode: a second, slower client that is missing the feature the operator
actually needs, maintained by this repository alone.

### C — System `ssh` with a CodeGG-owned configuration, per-host opt-in to the user's file

Benefits: the common case is pinned and auditable; the operator can still reach the awkward
host by opting in, and when they do, the text says what that means. Costs: two
configuration paths to test; the opt-in is a real risk the user accepts deliberately.
Failure mode: a user opts in to "system" mode everywhere and is back to A, but now by a
recorded choice rather than by accident.

### Comparison

| | New dependency | Local code execution risk | ProxyJump / MFA reached | Auditability of trust |
|---|---|---|---|---|
| A | none | **always, unrecorded** | yes | shared with the human |
| B | large | none | needs reimplementation | full |
| C | none | **only for opted-in hosts, stated at consent** | via opt-in | separate per principal |

## Decision

**D1 — The transport is the system `ssh` binary in v1**, spoken to as a child process with
a bounded argument vector. It is not an embedded library, and the child is not a shell
command string. Revisiting this requires a shipped platform needing behaviour `ssh` cannot
provide, and is a new ADR.

**D2 — The `ssh` child is a declared process surface.** It is listed in
`docs/execution-ownership.toml` and in `scripts/check_writer_disposition.py`'s
`PROCESS_SURFACE_FILES`, exactly as a new launcher must be. A new spawn site that the
guards cannot see is the failure this decision exists to prevent: the guard's purpose is
that adding a launcher is a deliberate edit rather than a silent omission.

**D3 — CodeGG keeps its own host trust store: `<data-dir>/remote/known_hosts`.**
The daemon is a distinct principal. A key accepted during interactive use does not authorize
the daemon, and a key the daemon accepted does not widen the user's file. Consequences,
stated because they are real:

- the first connection to any host requires one explicit `codegg remote trust <host>`,
  even when the user has trusted that host interactively for years;
- the refusal carries the fingerprint obtained by `ssh-keyscan`, **labelled
  unauthenticated**, and the trust command displays that same fingerprint for comparison
  before it re-probes with `accept-new` so the write happens inside ssh's own code;
- `ssh-keyscan | >> known_hosts` is never done automatically: that is
  trust-on-first-use with extra steps, and it converts every later mismatch into a silent
  success.

**D4 — Every host record declares a configuration source, and the default is CodeGG's
own.**

- `config_source = "codegg"` (default): the launcher emits a per-connection config from
  the host record and passes it with `-F`, and passes an explicit
  `UserKnownHostsFile` of D3's store. `Include` is not used. The record may name an
  identity file, an agent socket, a port and a user; it does not inherit anything else.
- `config_source = "system"`: the host is resolved through the user's own configuration
  and the user's `known_hosts`. Choosing it is an explicit per-host act, and the consent
  text says, in plain words, that resolving this host may execute commands from that file
  on this machine.

There is no third setting, because the mechanism has none. The product still has a choice
per host, and D4 is that choice.

**D5 — Credentials are references, never copies.** The host record may name an identity
file path or an agent socket; it never contains key material, a passphrase or a token. A
reference never appears in a job payload, a label, a log line, a transcript or an artifact.
Under `config_source = "codegg"` the launcher does **not** fall back to the user's default
agent: if the record names no identity, the connection is refused with
`auth_not_configured` rather than borrowing the human's keys by default.

**D6 — v1 is `BatchMode` only, and interactive authentication is a typed refusal.**
A daemon channel never parks on a prompt nobody can answer. A host that needs a password or
a keyboard-interactive challenge refuses with `auth_requires_interaction`, and the remedy
is named: configure an agent or an identity file. Password-only hosts are **out of scope for
v1**, which is a product limitation this record states rather than hides.

**D7 — What the launcher pins, in addition to D4:**

- `BatchMode=yes` on every daemon channel;
- `PermitLocalCommand=no`, because `LocalCommand` is a local execution primitive that
  nothing in this feature needs;
- `ForwardAgent=no` and `ForwardX11=no`, because forwarding the agent into a remote host
  turns one compromised host into the user's whole authorized-key set;
- bounded `ConnectTimeout`, `ServerAliveInterval`/`ServerAliveCountMax`, and
  `LC_ALL=C` so diagnostics parse deterministically;
- one `ControlMaster` per host with a `ControlPath` under the daemon's own directory and
  a bounded `ControlPersist`, so a twenty-tool turn is one TCP connection rather than
  twenty handshakes.

**D8 — Host-key policy is strict, and a mismatch is an incident.** Success requires the key
to be present and matching in D3's store. `REMOTE HOST IDENTIFICATION HAS CHANGED` refuses
with `host_key_mismatch`, never auto-accepts, and offers no in-dialog override. Changing
trust is an out-of-band act that requires deleting the entry deliberately.

**D9 — Cancellation terminates the process group, and no path waits unbounded.** A remote
command that forks must not survive a cancelled invocation; a dropped link produces a typed
`remote_lost` rather than a hang; a reconnect reattaches to the same invocation id and
never mints a second attempt.

## Consequences

### Positive

- A daemon never executes a local command because it was asked to resolve a host name, in
  the default configuration.
- Trust is per principal and auditable: the fingerprint a human approved is the fingerprint
  the daemon uses, and it is a recorded act.
- The common case needs no SSH configuration at all: host, user, identity, path.
- The awkward host is still reachable, by an opt-in whose cost is printed at the moment of
  consent.
- No new foundational dependency, and the process surface is visible to the existing guards.

### Negative

- One explicit trust step per host before first use, which users who already trust the host
  interactively will experience as friction. It is the cost of D3.
- `config_source = "system"` hosts regain the local-execution surface. That is the point
  of the opt-in; it is not a defect to be "fixed" later without superseding this record.
- Password-only hosts are unsupported in v1.
- Two configuration paths to test, and the generated `codegg` config is a small surface
  this repository now owns.

### Neutral

- `known_hosts` entries are per principal, so a host key rotation must be handled twice
  (human and daemon) if both are used. The refusal names which store refused.
- The `ssh` child's stderr is the only source of some failure detail, so the taxonomy
  maps bounded, pattern-matched stderr text to typed codes rather than exposing raw text.

## Compatibility and migration

- No SSH crate is in the dependency graph today, so there is nothing to remove.
- The host table, its trust store and its config directory are new and versioned with the
  storage layout; an existing installation gains them on first use.
- A later decision to embed an SSH implementation is a supersession of D1 only; D3, D5, D6
  and D8 survive it unchanged, which is why they are recorded separately from the
  mechanism.

## Security and reliability implications

- The highest-severity failure this record prevents is an unrecorded local command executed
  by the daemon as a side effect of name resolution.
- Credential-by-reference (D5) prevents a host record from becoming a secret store and
  prevents key material from reaching a transcript, a log or an artifact.
- Strict host keys (D8) make a man-in-the-middle a refusal rather than a silent success.
- Process-group cancellation and bounded deadlines (D9) are the difference between a
  cancelled turn and an orphaned remote process that keeps writing.
- The node socket the transport connects to is a separate sandbox-escape surface and is
  governed by ADR-0072, not by this record.

## Verification

The decision is implemented when:

1. a probe of a host absent from CodeGG's trust store refuses with `unknown_host_key` and
   prints an unauthenticated fingerprint, and `codegg remote trust` records it only after
   an explicit confirmation;
2. a changed host key refuses with `host_key_mismatch` and there is no code path that
   passes `accept-new` or `no` for a normal connection (the trust verb is the only
   writer);
3. a `config_source = "codegg"` host resolves with an explicit `-F`, an explicit
   `UserKnownHostsFile`, `PermitLocalCommand=no` and `ForwardAgent=no`, proven by
   capturing the child's argument vector in a test;
4. a `config_source = "system"` host is only reachable after the consent text is
   recorded, and the consent text states the local-execution surface;
5. a password-only host refuses with `auth_requires_interaction` and never waits;
6. cancelling a remote command kills its whole process group, and a dropped link yields
   `remote_lost` without a second attempt.

## Supersession

None. Supersedes no earlier record. Superseded only by an ADR that changes the transport
mechanism (D1) or the trust-store principal (D3); the credential, batch-mode, pinning and
cancellation rules are intended to survive such a change.
