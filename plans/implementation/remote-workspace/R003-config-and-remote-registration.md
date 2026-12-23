# Remote Workspace Milestone R003 — Config, Durable Hosts, and Remote Registration

Status: ready for handoff

Repository baseline: `d0690908a` on `feat/auto-20261217-8ab62ae2` (2026-12-18)

Source roadmap:

- `plans/subsystems/remote-workspace-and-ssh-execution-roadmap.md#r003--config-and-remote-registration`

Long-term requirements:

- `plans/000-long-term-specification.md#18-remote-projects-and-execution-targets`
- `plans/000-long-term-specification.md#8-deployment-profiles-and-authentication`
- `plans/000-long-term-specification.md#27-security-requirements`
- `plans/002-long-term-roadmap.md#phase-14`

Applicable ADRs:

- `plans/adrs/ADR-0072-remote-workspace-target-identity-and-node-execution-boundary.md`
- `plans/adrs/ADR-0073-ssh-transport-trust-and-host-configuration-surface.md`
- `plans/adrs/ADR-0104-ssh-password-fallback-and-credential-storage.md`
- `plans/adrs/ADR-0105-durable-ssh-host-lifecycle-and-restoration.md`

Primary class: capability

## 1. Objective

Make remote hosts durable and usable by the daemon before any tool call is forwarded:
a host record survives restart, an optional encrypted password fallback follows
passwordless preference, the daemon auto-connects with bounded retry/backoff, host
delete/re-add revives the same identity without deleting or archiving remote history,
and a host-canonicalized remote directory can be registered as a workspace/project.

This milestone owns the host table, host lifecycle/status supervisor, remote password
credential store/askpass transport, host and remote-workspace protocol requests,
authorization/audit and restoration semantics. R005 owns `invoke`/`cancel`, remote
session execution, directory browsing RPCs and the operator surfaces.

## 2. Why this milestone is ready

- R001 closed (remote target types/storage, target-qualified workspace identity,
  remote execution context refusals); R003a closed (node role/proxy/lifecycle and
  attach); R002 conditionally closed (system-`ssh` launcher, trust store, pinned
  options, process-group cancellation, typed failure codes).
- ADR-0104 and ADR-0105 settle the new password and host-lifecycle decisions that
  extend ADR-0072/0073 for the workorder; ADR-0073's trust policy remains unchanged.
- The existing credential-encryption primitives and node lifecycle protocol are
  available to build the dedicated remote credential file and host connection client
  without new foundational dependencies.

## 3. Current implementation evidence

- `src/remote/`: `HostDescriptor`, `IdentityReference::{File,AgentSocket}`,
  `ConfigSource::{Codegg,System}`, `RemoteFailureCode`, launcher with pinned options,
  `probe`, `trust`, and trust store. `RemoteConnectionManager` currently probes and
  trusts only; there is no host record, credential store, supervisor or persistent
  node connection.
- `src/node/`: `codegg node --run` (Unix socket in private directory, idle timer) and
  `codegg node --proxy` (stdio NDJSON bridge) exist; protocol `initialize/attach/
  detach/health/shutdown` exists with no `invoke` (R005).
- `crates/codegg-node-protocol`: API version 1, frame limit, capability validation;
  adding capabilities must refuse unknown ones.
- `crates/codegg-core/src/workspace.rs`: `WorkspaceTarget::{Local,Ssh}`,
  `RemoteHostRef`, `TargetRoot`, `WorkspaceRecord`, target-aware store and
  `ExecutionContext`; `WorkspaceRegistry::get_or_register_remote` is still a refusal
  stub. Migration v96 already added target-qualified uniqueness; storage is at v105.
- `crates/codegg-core/src/project_catalog.rs`: `Locator::Ssh` placeholder with
  host/port/user/path/label and guard restrictions; no remote registration path.
  `src/core/daemon_projects.rs` handles `WorkspaceRegister` locally and
  `ProjectRegister` through `register_local_project`.
- `crates/codegg-providers/src/auth_types.rs::CredentialStore`: encrypted credential
  file implementation using the CodeGG master key and atomic 0600 writes; suitable for
  a dedicated remote credential file.
- CLI `codegg remote probe|trust` exists; `RemoteHostArgs` carries host/user/port/
  identity flags. No host list/add/delete/connect or askpass role exists.

## 4. Invariants that must not regress

- Strict host key verification and the CodeGG trust store remain authoritative; no
  path auto-accepts or probes unauthenticated trust as authority. Trust is CLI-only
  `codegg remote trust`; `/ssh` only reports typed errors and fingerprint.
- Passwordless preference: every host first attempts `BatchMode=yes` without askpass;
  password fallback only after auth failure and only for a host with a stored password,
  under ADR-0104's pinned non-interactive askpass bounds.
- No secret material in SQLite, protocol responses/events, logs, transcripts,
  artifacts, argv or child environment; trust-store files and credential files are
  private (0700 dir / 0600 file).
- Host delete/re-add never deletes or archives remote projects, workspaces, sessions
  or pins; it only stops the connection, removes the stored password and tombstones the
  host record; revival reuses the same id.
- Remote roots are `TargetRoot` text until the node canonicalizes them; no local
  canonicalize/path resolution on a remote root.
- No process spawn outside the declared SSH/process surface; `ssh` invocation stays
  in `src/remote` launcher owned by the existing guard/disposition entries.
- Existing local workspace registration and local project behavior are unchanged.

## 5. Scope

### In scope

- Add the durable `remote_host` table/migration (expected v107, verify after RP001's
  v106), host service/manager, endpoint normalization/uniqueness, tombstone revival.
- Optional SSH password credential file + write-only protocol field + askpass helper
  role and two-stage launcher fallback per ADR-0104.
- Per-host background connection supervisor with backoff, force connect, cancellation,
  status transitions and live status projection/events.
- Host protocol requests (`RemoteHostList`, add/update-as-needed, `RemoteHostDelete`,
  `RemoteHostConnect`) with DTOs, authz, audit, and no secrets in responses.
- Remote workspace/project registration request and implementation using host id and
  node-canonicalized root; extend project locator/storage as needed; implement
  `WorkspaceRegistry::get_or_register_remote`.
- Node command resolution: default `codegg` on the remote login PATH; optional
  validated per-host node binary path for hand-installed nodes; typed `node_missing`
  failure.
- Documentation/architecture/guards/tests and a deterministic fake-SSH/fake-node
  verification path, plus manual live-host operator instructions for later receipt.

### Explicitly out of scope

- `invoke`/`cancel`, proxied tools, remote session turn execution (R005).
- Remote directory browse/mkdir RPC (R005; R003 only registers explicitly named roots
  and canonicalizes via node attach).
- `/ssh` and repos-panel UI (RP003 in the repos-panel roadmap).
- Remote Git/LSP (R006), remote PTY (R008), automatic node install (R004),
  multi-principal access, host hard-purge/GC UI.
- Password keyboard-interactive challenge support; interactive prompts remain
  refused.

## 6. Required production changes

### Core/domain

- Add a host service/store in `src/core` (for example `remote_hosts.rs`) or
  `crates/codegg-core` owning host records and lifecycle operations with transactional
  add/revive/delete; normalize endpoint key (trim/lowercase host, default port 22,
  preserve user case) and enforce uniqueness across tombstones.
- Define stable host status model: `Connected`, `Disconnected`, `Error{code}` mapped
  to green/gray/red and never persisted as secret/history. Supervisor per active host
  owns a generation token and cancellation handle; start on daemon init and add/revive;
  delete/shutdown cancels; force connect wakes immediately.
- Backoff: deterministic exponential interval from a small base (for example 1s
  doubling to a 60s cap), reset on successful attach/health; no overlapping connection
  attempts; status reflects attempt outcome. Tests use an injectable clock/timer.
- Connection establishment: build launcher args from host record, strict host-key
  options, config source, contact remote `codegg node --proxy` (default PATH or host
  node binary override) through SSH, perform node `initialize` and health/attach
  readiness; preserve connection for R005 through an interface/trait or shared client
  handle. Classify failures through the existing typed taxonomy plus node/remote codes
  (node missing, version/protocol mismatch, sandbox unavailable). Cleanly kill process
  group and waiters on cancel/delete.
- Password support: dedicated encrypted remote credential store (own file under the
  data/remote directory using existing master-key encryption and atomic write); host
  record stores only presence; delete removes the record. Extend `HostDescriptor`/
  launcher to accept an optional password-provider callback or askpass handoff; first
  attempt stays BatchMode; on auth failure and password present run bounded askpass
  attempt. Add `codegg remote askpass` role (one-shot, reads/prints/unlinks 0600
  secret from private runtime dir) without exposing secret in args/env.
- Workspace/project registration: implement remote workspace registration using host
  ref + node attach canonical root. Extend `Locator::Ssh`/project binding as needed to
  carry host ref and target root without a local path accessor; ensure
  `WorkspaceRegistry` remote path loads/stores correctly and refuses unknown/disabled
  hosts. Same path on two hosts yields two workspaces; re-adding a host keeps ids.
- Node command field validation: either default executable name `codegg` or a single
  absolute POSIX path without shell metacharacters; remote command remains a fixed
  `node --proxy` invocation, quoted safely by the launcher.

### Storage and migrations

- Add recorded-version migration v107 (verify v106 reserved/used by RP001; otherwise
  use next free) creating `remote_host` with id primary key, display name, host,
  port, user, config source, identity kind/path or agent socket, optional node binary,
  `has_password`/auth metadata, created/updated/deleted timestamps, normalized endpoint
  unique index; no plaintext/ciphertext secret columns. Bump
  `STORAGE_LAYOUT_VERSION`.
- Migration/reopen tests migrate a populated database, verify no existing workspace
  rows are altered and host/workspace foreign-key semantics where added remain safe.
- Credential file is outside SQLite; add tests for 0600 creation, atomic replace,
  reopen/decrypt, remove-on-delete and corruption refusal.

### Protocol and DTOs

- Add `CoreRequest`/`CoreResponse` variants:
  - `RemoteHostList` → bounded list with id, display name, host/port/user, config
    source, auth-mode booleans (`has_password`), optional node binary label, live
    status + typed failure code (no raw stderr/secret).
  - `RemoteHostAdd` (host, port, name, user, config source, identity/agent refs,
    optional password, optional node binary) → added/revived host summary; write-only
    password field never echoed.
  - `RemoteHostDelete { host_id }` → ack/event; cancels/stops/tombstones.
  - `RemoteHostConnect { host_id }` → force-connect request.
  - `WorkspaceRegisterRemote` or an additive `WorkspaceRegister` variant with host id
    + root → workspace/project registration result; consider separate project
    registration/attach flow if ProjectRegister DTO needs additive target field.
  - Status/invalidation `CoreEvent` variant(s) carrying host id/status code only (no
    secrets/raw diagnostics), subscribed by future TUI.
- Add authorization policy descriptors and audit metadata (`host.add`, `host.delete`,
  `host.connect`, `workspace.register_remote`, target attribution). Audit never
  contains passwords or identity secret material.

### Runtime and concurrency

- Daemon owns a host supervisor component initialized with the daemon, with a join
  set/cancellation token; restart starts active host tasks. Generation/cancellation
  prevents stale connect completions from clobbering newer status or reviving deleted
  hosts.
- Node client connection pool: one connection per host (shared for R005), bounded
  handshakes; transport loss marks status error/disconnected and triggers supervisor
  retry. Do not reconnect per request.
- Blocking/password file cleanup is bounded and async-safe; askpass child cleanup on
  child exit/cancel/daemon shutdown removes temp secret files.
- Registration operations are transactional over workspace/project binding and do not
  hold locks across network/node attach handshakes longer than needed; use idempotent
  intent keyed by host+root where retry is possible.

### Frontend or operator surface

- No TUI surface in this milestone (RP003). CLI may expose a diagnostic host list/status
  only if needed for operator testing, but keep secrets redacted; existing
  `remote probe/trust` behavior stays.
- Provide the operator workflow documentation needed for later RP003: trust host via
  CLI, install/copy node binary to remote host, optional node path config.

### Security and authorization

- Policy additions for all new requests; local-owner-only/remote principal rules as
  appropriate. Audit host lifecycle/connect failures and registration without secrets.
- Launcher includes strict host-key flags, pinned options, ControlMaster behavior and
  process-group cancellation from ADR-0073; password fallback options exactly per
  ADR-0104 and never used for host-key failures. Tests inspect child argv/env.
- Path/node-command validation prevents shell injection; host/root bounds apply.
- Ensure askpass/credential files live in private directories and never appear in
  snapshots/logs/errors; add refusal texts to manifests where applicable.

### Documentation and static guards

- Update `architecture/remote-workspace.md` (host lifecycle/supervisor/credential
  fallback/registration), `architecture/workspace.md`,
  `architecture/storage-catalog.md`, `architecture/project_catalog.md`,
  `architecture/security.md`/`audit.md` if authority/audit facts change,
  `docs/cli.md` for trust/node install notes, and relevant skills
  (`security-hardening`, `session-storage`). Each edited doc gets a dated
  `## Source verification` note.
- Update process-ownership/writer-disposition manifests only if a new surface is
  genuinely added; bank comment/test/refusal manifests via sanctioned commands. Do not
  weaken R002's host-key or launcher guards; add guard tests for password options if
  introduced.

## 7. Ordered work packages

### Work package A — Host storage and credential store

Intent: persist hosts, tombstones and secrets safely.

Required changes: migration v107, host store/domain types, endpoint uniqueness/revival,
dedicated encrypted credential file wrapper, remove-on-delete.

Acceptance evidence: migration/reopen tests, unit tests for normalization/revive,
credential-file permissions/encryption/remove/corruption; no secret in SQLite/audit.

### Work package B — Two-stage SSH auth and askpass

Intent: satisfy password fallback without changing passwordless default.

Required changes: launcher/askpass role, secret handoff file lifecycle, typed auth
failures, host arg generation; tests with fake ssh executable capturing argv/env and
simulating host-key/auth outcomes.

Acceptance evidence: first attempt BatchMode=yes/no askpass; fallback only on auth
failure with password; strict args; askpass unlink on all paths; unknown host key never
launches askpass; keyboard-interactive remains refused without password.

### Work package C — Supervisor and node connection client

Intent: daemon auto-connects independently with backoff and stable statuses.

Required changes: per-host supervisor/generation, connect via SSH to node proxy,
initialize/health, retry policy, force connect, delete/shutdown cancellation, status
events/projection.

Acceptance evidence: deterministic fake-clock/fake-transport tests for startup,
backoff/reset, overlap refusal, force connect, delete cancel, stale completion, status
mapping; process-group cleanup test.

### Work package D — Remote workspace/project registration

Intent: register a host-canonicalized remote directory under the target model.

Required changes: protocol requests/DTOs, authorization/audit, `get_or_register_remote`,
remote locator/binding, node attach canonicalization, duplicate-on-two-hosts and
tombstoned-host refusal.

Acceptance evidence: daemon integration tests with fake node/transport; migration test;
remote root never enters local path resolver (guard/type test); host delete/revive
preserves workspace binding and project rows.

### Work package E — CLI/operator readiness, docs and closure

Intent: prove operator path and leave a clean handoff to R005/RP003.

Required changes: docs/commands for trust and node install; focused fake-SSH/fake-node
receipt; closure record/roadmap/registry updates; optional manual live-host check only
if performed and clearly labelled.

Acceptance evidence: focused tests, guards, `scripts/verify.sh quick`, docs updates;
closure record names evidence and what remains for R005/RP003 live acceptance.

## 8. Failure, cancellation, restart, and contention semantics

- **Host add/revive race**: unique endpoint constraint plus transaction determines one
  id; concurrent add/delete serializes; deleting an in-flight add/revive leaves no
  active task.
- **Connect failure**: classified typed code, status error (red), backoff continues on
  bounded schedule; unknown host key shows unauthenticated fingerprint in diagnostic
  response/error but never auto-trusts; auth failure with no password refuses
  `auth_requires_interaction`.
- **Cancel/delete**: cancel connection attempt and node proxy process group, remove
  askpass temp file and stored password, mark tombstone; no orphan ssh/node process.
- **Daemon restart**: active host rows reload and reconnect from scratch; status starts
  disconnected/gray; backoff starts over; tombstoned rows remain hidden; remote
  workspace rows remain bound and loadable.
- **Transport loss**: status transitions to error/disconnected, one supervisor attempt
  sequence restarts; R005 later reattaches invocations under same id; no duplicate
  connections.
- **Node missing/mismatch**: typed failure, no crash, status red; node command override
  can be updated by re-add/update; existing host history untouched.
- **Password store failure**: add/update fails atomically without changing host record
  or leaving partial secret; missing/corrupt credential causes typed auth failure,
  never fallback guessing.

## 9. Compatibility and migration

- Additive migration only; existing workspaces/records remain valid; local path
  registration unchanged.
- Host records created in this milestone use the new schema; no pre-existing host rows
  need backfill. Clock/dates stored as existing timestamp format.
- Protocol additions are additive; no existing request meanings change. Existing CLI
  probe/trust syntax stays valid; trust store untouched by host delete.
- Password support is opt-in per host; passwordless behavior is identical to
  ADR-0073.

## 10. Required tests

### Focused unit tests

- Host endpoint normalization/uniqueness/revival; migration/reopen; host summary no
  secret; credential file encryption/atomic write/permissions/remove/corruption.
- Launcher arg/env snapshot for codegg/system config, BatchMode first, password
  fallback options, strict host keys, node command quoting/validation.
- Backoff sequence/reset/cap/force wake; status transition matrix; generation fence;
  supervisor cancellation.
- Remote workspace target/canonical root/project binding, duplicate roots per host,
  tombstoned/unknown host refusal, node attach canonicalization, node missing.

### Integration tests

- Fake `ssh` + fake node executable over pipes: add host → connect → registered remote
  workspace; delete → tombstone/close → re-add same endpoint revives id and workspace;
  same endpoint new password config; force connect; auth failure fallback requests.
- Daemon request handlers authz/audit for all new requests; event emission redaction.

### Restart and recovery tests

- Daemon restart after host add reconnects active host; after tombstone stays hidden;
  workspaces/sessions still bound to revived host; credential file survives/reopens;
  askpass files cleaned after simulated crash/restart sweep if applicable.

### Contention and cancellation tests

- Concurrent add same endpoint converges one id; delete during connect cancels and
  leaves no status overwrite; force connect during backoff wakes one attempt; two
  supervisors cannot overlap attempts; process-group cancel leaves no child.

### Security and negative tests

- Unknown/changed host key refuses; askpass never invoked; wrong password fails once
  bounded, no retry storm; no password in argv/env/log/audit/protocol; invalid
  node command/root/path refused; undeclared spawn guard/self-test; trust store writer
  remains CLI-only.

### Migration and compatibility tests

- Populated pre-v107 DB migration/reopen; legacy local register/list unchanged;
  existing remote probe/trust tests unchanged; older protocol requests unaffected;
  credential store absent/corrupt behavior.

## 11. Required verification commands

```bash
# narrow tests first (use actual test family/member names at implementation)
cargo test -p codegg-core
cargo test -p codegg --lib remote
cargo test -p codegg-node-protocol
cargo test -p codegg-cli remote
# static guards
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

Record any live-host check separately as manual evidence; never cite it as CI.

## 12. Documentation updates

- `architecture/remote-workspace.md`: host table/lifecycle/supervisor, two-stage auth,
  credential store, remote registration and node command discovery.
- `architecture/workspace.md`, `architecture/project_catalog.md`,
  `architecture/storage-catalog.md`, `architecture/audit.md` as facts change;
  `docs/cli.md` trust/node operator steps; relevant skills.
- Closure `plans/closure/remote-workspace/R003-status.md`; roadmap §12 and
  `plans/registry.md`; workorder-5 provenance references for later RP003 live receipt.

## 13. Acceptance criteria

1. A host can be added/revived/listed/deleted through the daemon protocol; host record
   survives restart; normalized endpoint uniqueness revives the same id; no password or
   key material appears in host rows/responses/audit/logs.
2. Passwordless-first auth works: BatchMode yes first; optional password fallback only
   after auth failure with bounded askpass; strict host keys and CLI-only trust remain;
   unknown/changed host key never invokes askpass.
3. Daemon auto-connects active hosts after startup/add/force with bounded exponential
   backoff and no overlapping attempts; status is green connected, red error, gray
   disconnected; delete/shutdown cancels with no orphans.
4. Delete marks a tombstone, stops the connection and removes stored password while
   preserving remote projects/workspaces/sessions/pins; re-adding the same endpoint
   revives the same host id and its bound remote workspaces.
5. A remote directory is registered only via node-canonicalized root under its host
   id; same path on two hosts is two workspaces; local registration is unchanged;
   remote root never enters a local path resolver.
6. Focused tests, migration/reopen tests, guards, docs and `scripts/verify.sh quick`
   pass; no `scripts/verify.sh full`; closure evidence recorded.

## 14. Stop conditions

Stop and report rather than improvise when:

- ADR-0104/ADR-0105 are not accepted or conflict with an existing canonical invariant;
- the migration would risk populated workspace/session data or cannot be made additive;
- strict host-key/trust policy would need weakening to connect a host;
- a secret would need to be stored in SQLite/argv/env/log/protocol to proceed;
- remote root canonicalization would require a local path resolver or shell injection;
- the node protocol/lifecycle cannot support a persistent connection without changing
  a closed milestone contract incompatibly.

## 15. Closure evidence required

- Commits with focused test logs, migration/reopen evidence, guard results, and
  `scripts/verify.sh quick` result (exit 0 and guard count).
- Fake-SSH/fake-node test names/results proving password/trust/supervisor/restore
  semantics and process cleanup.
- Docs/skills updated with dated verification notes; closure record
  `plans/closure/remote-workspace/R003-status.md` naming exact commands and any
  unverified manual/live items (live LAN host deferred to RP003/R005 acceptance).

## 16. Handoff notes

- Coordinate migration numbers with RP001: verify current highest at start; RP001
  expects v106 and R003 v107, but the schema ladder is authoritative.
- Fake transport tests must not require a real ssh server; keep fake binaries in a
  temporary directory and assert argv/env/permissions. Never skip a security test when
  sshd is absent.
- Keep host connection client interface ready for R005 invoke/cancel without exposing
  R005 responsibilities here; R005 owns tool wire and remote session execution.
- Password askpass tests must avoid printing the test secret in logs or assertion
  messages; use redacted failure messages.
- Never run `scripts/verify.sh full` or push.
