# ADR-0105: Durable SSH Host Lifecycle, Automatic Connection, and Tombstoned Restoration

Status: proposed

Date: 2026-12-18

Decision owners: project maintainers

Related specification sections:

- `plans/000-long-term-specification.md#18-remote-projects-and-execution-targets`
- `plans/000-long-term-specification.md#26-reliability-and-recovery`
- `plans/000-long-term-specification.md#27-security-requirements`

Affected subsystem roadmaps:

- `plans/subsystems/remote-workspace-and-ssh-execution-roadmap.md`
- `plans/subsystems/repos-panel-roadmap.md`

## Context

The `/ssh` host box needs a durable list of remote hosts, per-host connection status,
automatic daemon connection with retry/backoff, an explicit delete action, and the
requirement that deleting a host and adding it again restores its previously added
repositories and sessions without additional action. Existing R001–R003a work provides
target identity (`RemoteHostRef`, `TargetRoot`, remote `WorkspaceRecord`) and a node
protocol, but no durable host table or connection supervisor. The remote-workspace
roadmap's earlier R003 boundary calls for removal to archive rather than delete history;
the work order makes clear that host deletion is a connection operation with no
cleanup/archiving, while repository deletion in the repos panel is the separate
archival operation.

## Decision drivers

1. Stable host identity must outlive a deleted connection so remote workspaces and
   sessions remain bound and become visible again on re-add.
2. Deleting a connection must stop its live transport and credential use without
   touching repository files, workspaces, projects or sessions.
3. The daemon must attempt connections independently, survive restart, and bound retry
   behavior rather than hammering a host or leaking tasks.
4. Host status is a live projection; secrets and raw SSH diagnostics never leave the
   daemon.
5. Host registration, canonical remote root registration and repository visibility must
   use one target-aware model.

## Considered options

### Option A — Delete host rows and cascade projects/sessions

Benefits: simple storage. Costs: violates restoration without losing history, deletes
organizational state, and destroys remote workspaces the user may need again. Rejected.

### Option B — No durable host identity; keep only display config client-side

Benefits: no host table. Costs: workspaces cannot bind to a stable host, daemon cannot
auto-connect or restore sessions, and re-adding cannot match previously added repos.
Rejected.

### Option C — Tombstoned durable host record keyed by normalized endpoint (selected)

The daemon keeps one `remote_host` row with a stable `RemoteHostRef`, including a
`deleted_at` tombstone. Deleting stops the connection and removes the stored password
but leaves rows and bound projects/sessions intact. Re-adding the same endpoint revives
the same id, so all previously bound remote workspaces and sessions reappear.

## Decision

**D1 — Durable host table with stable id and endpoint uniqueness.** The daemon owns a
`remote_host` table in the main storage. Each row has a stable `RemoteHostRef`
identity, display name, address, port, user, configuration source, optional identity
file/agent reference, optional node command override, password-presence flag and
`deleted_at` tombstone. No secret material is stored in the table. A normalized
endpoint key `(user, host, port)` is unique across active and tombstoned rows; adding
an endpoint matching a tombstone revives that row and its id instead of creating a
second identity. Workspaces keep their host ref and target root across the revival.
Expected migration: the next free recorded-version migration after the repos-panel
migration (expected v107; implementation verifies the highest applied version).

**D2 — Add, delete and revive semantics.** Adding a host creates or revives the row
and stores an optional password through ADR-0104's dedicated encrypted credential
store. Deleting a host marks it tombstoned, cancels and stops its active connection and
process group, removes any stored password secret, and leaves trust-store entries,
projects, workspaces, worktrees, sessions and pins untouched and unarchived. Tombstoned
hosts are hidden from `/ssh` and `/repos`. Re-adding the same endpoint clears the
tombstone with the newly supplied settings and reconnects automatically; its remote
projects and sessions become visible/usable again without further action. Trust is
independent: an entry already present in the CodeGG trust store remains usable, and a
missing entry still requires the CLI trust command.

**D3 — Daemon auto-connect supervisor.** After daemon startup, host add/revive, or a
forced connect request, the daemon runs one connection task per active host. Each task
attempts the connection independently with exponential backoff (reset on success,
bounded maximum interval, no overlapping attempts). A forced connect cancels any
backoff wait and attempts promptly. Deleting a host, daemon shutdown or a superseding
connection generation cancels the task and its transport; a stale completion cannot
overwrite a newer status. Each host status is live in memory with three states:
`connected` (green), `error` (red, with a typed failure code) and `disconnected`
(gray, no live connection and no current failure); status is not a durable secret or
history record.

**D4 — Remote workspace and project registration.** A remote workspace is registered
through the host id and a host-canonicalized directory root (the node canonicalizes it
at attach; the daemon never uses a local path resolver for it). Registration creates
or reuses the target-qualified workspace row, binds the logical project with a remote
locator, and is refused for an unknown/tombstoned host, a disconnected/unattached host,
a non-directory root, or a path escape. The same path on two hosts is two workspaces.
Remote host deletion does not archive these rows; repository removal from the repos
panel follows ADR-0103's archival semantics for any target.

**D5 — Protocol and operator surface boundary.** The daemon protocol owns bounded
`RemoteHost` list/add/delete/connect/status operations and remote directory browsing.
The `/ssh` box and repos-panel remote add flow are frontend projections; they never
spawn SSH or read local/remote directories directly. Host add accepts optional password
without returning it, and list responses expose only a password-presence boolean and
typed status/failure facts.

**D6 — Authorization, audit and process ownership.** All host lifecycle and remote
registration requests are subject to the existing local-owner/authorization policy
with a capability for reaching the host; effects are audited with host target
attribution and never include secrets. SSH spawning remains inside the declared
transport/process surface from ADR-0073; the supervisor adds no undeclared process
spawner.

## Consequences

### Positive

- Deleting and re-adding a host restores previously added remote repositories and
  sessions with no extra cleanup or manual rebind.
- Host status and automatic connection are daemon-owned and shared across future
  frontends.
- Retry storms and stale completions are bounded by per-host generation/cancellation.
- Repository archival and host deletion stay conceptually distinct.

### Negative

- Permanently purging a host requires a future explicit cleanup operation; tombstones
  remain in storage.
- Endpoint identity means re-adding with a different user/host/port creates a new id
  and does not restore the old host's repos until the original endpoint is added again.
- Password secrets are removed on host deletion and must be re-entered on re-add.

### Neutral or deferred

- Per-host policy stores, multi-principal access, automatic node install and remote
  Git/LSP remain later milestones.
- Host tombstone garbage collection and password rotation UI are deferred.

## Compatibility and migration

- Additive migration and storage layout bump; no existing remote host rows exist at
  the planning baseline. Workspace rows created by R001 keep their target/host refs.
- Existing `WorkspaceRegister` local semantics are unchanged; remote registration is
  an additive request/variant.
- Existing remote host probe/trust CLI stays valid; trust entries are not removed by
  host deletion.
- Protocol responses/events are additive and redact secret fields.

## Security and reliability implications

- Tombstoned rows keep no password secret; a re-added host must supply credentials
  again. Key/agent paths remain references.
- A connection task holds a generation; delete/shutdown cancels the transport and any
  retry timer. A disconnect/reconnect never leaves orphan `ssh` processes.
- Host status contains typed codes and bounded display data, not raw stderr or secrets.
- Remote workspace roots are opaque `TargetRoot` values until the node canonicalizes
  them; no local path or canonicalization API is used on them.

## Verification

- Storage/migration/reopen tests prove host records and tombstones survive restart,
  endpoint uniqueness revives the same id, and delete preserves projects/workspaces/
  sessions/pins without archiving them.
- Supervisor tests prove startup auto-connect, exponential retry/backoff, forced
  connect, delete cancellation, stale-generation fencing and stable status transitions.
- Remote registration tests prove host-canonicalized roots, distinct host identities
  for the same path, and refusal for tombstoned/unknown hosts.
- Security tests prove password deletion on host delete, no secret in list/event/audit
  output, strict host-key refusal before connection, and no undeclared process spawn.
- A live manual receipt proves delete/re-add restoration on the provided LAN host.

## Supersession

None. Extends ADR-0072 and ADR-0073; ADR-0104 partially supersedes ADR-0073's
credential and BatchMode clauses. This record clarifies that the remote-workspace
roadmap's R003 removal expectation preserves remote history while host connection
deletion is tombstoned; repository removal from a panel is governed by ADR-0103.
