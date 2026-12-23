# ADR-0104: Optional SSH Password Fallback and Credential Storage

Status: accepted

Date: 2026-12-18

Decision owners: project maintainers

Related specification sections:

- `plans/000-long-term-specification.md#8-deployment-profiles-and-authentication`
- `plans/000-long-term-specification.md#18-remote-projects-and-execution-targets`
- `plans/000-long-term-specification.md#27-security-requirements`

Affected subsystem roadmaps:

- `plans/subsystems/remote-workspace-and-ssh-execution-roadmap.md`
- `plans/subsystems/repos-panel-roadmap.md`

## Context

ADR-0073 established the SSH transport policy: the system `ssh` binary, strict CodeGG
trust store, credential references, `BatchMode=yes` channels and no password or
keyboard-interactive authentication in v1. The work order for the `/ssh` host box
requires adding a connection with the information needed to connect "such as
host/name/port/password etc.", while explicitly preferring passwordless authentication.
The owner answered that CodeGG should be modified to allow an optional password while
keeping passwordless (key/agent) preference, and that host-key trust stays CLI-only.

That answer conflicts with ADR-0073 D5 ("credentials are references, never copies"),
D6 ("BatchMode only; interactive authentication is a typed refusal") and the
`BatchMode=yes` clause of D7. Accepted ADRs are immutable, so this record partially
supersedes those clauses while preserving the rest of ADR-0073.

## Decision drivers

1. Password-configured hosts must work without a human at the daemon channel, while
   passwordless authentication remains the preferred path whenever configured.
2. Passwords must never appear in the host table, protocol responses, audit records,
   logs, transcripts, artifacts, argv or child environment.
3. Strict host-key verification and the explicit CLI trust act must still happen before
   authentication; password availability must never become a TOFU shortcut.
4. A daemon must never park on an interactive prompt or retry a password without a
   bound.

## Considered options

### Option A — Keep ADR-0073 D5/D6 unchanged (passwordless only)

Benefits: no new secret storage and no askpass surface. Costs: fails the work order's
`/ssh` add-host requirement for password-configured hosts. Failure mode: users with
password-only hosts cannot add them at all.

### Option B — Optional encrypted password with a two-stage passwordless-first connect (selected)

A host record may carry an optional password in a dedicated encrypted credential
store. The first connection attempt always uses `BatchMode=yes` with the configured
identity/agent reference (or the opt-in system configuration). Only when that attempt
reaches an authentication failure and a password is configured does the daemon retry
once through a one-shot `SSH_ASKPASS` channel. Benefits: passwordless hosts behave
exactly as before and password-configured hosts work non-interactively. Costs: a
secret exists in encrypted storage, a transient 0600 askpass handoff exists, and one
extra connection attempt may occur on auth failure.

### Option C — Try password on every password-configured host first

Benefits: one connection attempt. Costs: violates the owner's passwordless
preference, exposes the askpass path and a password attempt even when keys work, and
makes key rotation failures look like password prompts. Not selected.

## Decision

**D1 — Optional password credential in a dedicated encrypted store.** A host record
may reference one optional SSH password. The password is stored only in an encrypted
credential file owned by the remote subsystem (under the daemon's remote directory,
backed by the existing CodeGG master key and atomic file write), keyed by host
identity. The host table stores only a `has_password` boolean. The protocol accepts a
write-only password field on add/update; no response, event, audit record, log line,
transcript or artifact returns or contains the plaintext. Identity-file and agent
references remain references, never copies, and a host with no password configured
keeps the existing refusal for interactive authentication.

**D2 — Passwordless authentication is always attempted first.** Every connection
first runs the existing strict-key, `BatchMode=yes` attempt with the host's configured
identity/agent (under `config_source = "codegg"`) or the opted-in system configuration.
If that attempt succeeds, no password askpass channel is ever created. Only on an
authentication failure (`auth_failed` or `auth_requires_interaction`) and only when
the host has a stored password does the daemon perform one password-fallback attempt.

**D3 — The fallback is a bounded, non-interactive askpass handoff.** The fallback
launches the system `ssh` with `BatchMode=no`, `NumberOfPasswordPrompts=1`,
`PasswordAuthentication=yes`, `KbdInteractiveAuthentication=no`,
`PreferredAuthentications=password`, the existing strict host-key options, and an
askpass helper invoked through `SSH_ASKPASS` with `SSH_ASKPASS_REQUIRE=force` (and
`DISPLAY` set for clients that still require it). The helper is CodeGG's own
`remote askpass` role. The password is delivered through a one-shot 0600 file in a
private 0700 runtime directory; the helper reads it, prints it to the askpass stdout,
and unlinks it. The secret is never passed in argv or environment variables and the
daemon never attaches a TTY. On any failure, timeout, cancel or child exit the daemon
removes the handoff file. The fallback never runs for host-key unknown/mismatch
refusals; those remain typed refusals.

**D4 — Strict host-key policy and CLI trust are unchanged.** ADR-0073 D3, D4, D8 and
D9 remain in force. Password fallback does not alter the trust store, does not
auto-accept keys, and offers no in-UI trust confirmation. The `/ssh` surface reports
`unknown_host_key` with the unauthenticated fingerprint and directs the operator to
the existing `codegg remote trust` CLI command.

**D5 — Partial supersession of ADR-0073.** This record supersedes only:

- D5 to the extent it forbade any password copy: key/agent material remains
  reference-only, while the optional password exception of D1 above applies;
- D6: password authentication is supported through the bounded fallback of D2/D3;
  interactive keyboard-interactive challenges with no stored password remain the typed
  refusal `auth_requires_interaction`;
- the `BatchMode=yes` sentence of D7: non-password attempts keep `BatchMode=yes`, and
  only the bounded password fallback channel relaxes it with the pinned options above.

ADR-0073 D1–D4, D7 (other than the BatchMode clause), D8 and D9 remain fully in force.

## Consequences

### Positive

- Password-configured hosts are usable from the daemon and `/ssh` while passwordless
  hosts follow the original stricter path.
- Secrets stay out of host rows, protocol responses, argv, environment and logs.
- Trust verification still precedes any authentication attempt.

### Negative

- A transient 0600 askpass file exists for the lifetime of one fallback attempt; its
  handling adds a secret-file cleanup surface and tests.
- A host with both a broken key and a password can take two auth attempts, extending
  connect time by one bounded attempt.
- The encrypted credential file becomes a second secret file to back up/rotate.

### Neutral or deferred

- Keyboard-interactive/MFA challenges remain unsupported. A future challenge-capable
  design requires a new ADR; it is not silently added here.
- Host password rotation is an add/update operation; the CLI may also expose it later.

## Compatibility and migration

- No existing host table exists at the repository baseline. The table records only a
  password-presence flag; credential records are new and encrypted. Deleting a host
  removes its credential record.
- Existing passwordless host records behave exactly as ADR-0073 described.
- The protocol field is optional and write-only; older clients simply do not send it.
- System-config hosts remain opt-in under ADR-0073 D4 and retain their known-host
  store; `config_source = codegg` remains the default and uses the CodeGG trust store.

## Security and reliability implications

- Password storage uses the existing master-key encryption path and atomic 0600 file
  replacement; file permissions and cleanup are tested.
- Auto-connect retry/backoff bounds repeated password attempts; a delete or daemon
  shutdown cancels an in-flight attempt and its secret file.
- Host-key refusal happens before auth in SSH; tests assert the askpass helper is never
  invoked for an unknown or changed host key.
- Audit records name the host, decision and failure code, never the password or its
  length/hash.

## Verification

- Unit/integration tests with a fake `ssh` executable prove the first attempt contains
  `BatchMode=yes` and no askpass env, that the fallback only occurs on auth failure with
  a stored password, and that arguments pin the strict options.
- A test proves the askpass file is 0600, read and unlinked by the helper, and absent
  after success, failure and cancellation.
- Negative tests prove unknown/changed host key never invokes askpass, a host with no
  password still refuses `auth_requires_interaction`, and no secret appears in
  protocol responses, logs, audit metadata, argv or child environment.
- The remote-workspace and repos-panel plans cite these tests and a live manual receipt
  that does not expose the credential.

## Supersession

Partially supersedes `plans/adrs/ADR-0073-ssh-transport-trust-and-host-configuration-surface.md`
D5, D6, and the `BatchMode=yes` clause of D7 as described in D5 above. All other
ADR-0073 decisions remain in force.
