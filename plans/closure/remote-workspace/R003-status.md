# Remote Workspace Milestone R003 — Closure Status

Status: closed — one roadmap exit condition is carried to R005: a dedicated typed refusal for a tool call against a remote workspace (see §10)

Source implementation plan:

- `plans/implementation/remote-workspace/R003-config-and-remote-registration.md`

Source subsystem roadmap:

- `plans/subsystems/remote-workspace-and-ssh-execution-roadmap.md` §7 (R003)

Repository baseline reviewed: `43e6f3043` (the tree R003 and this closure landed on)

Implementation commits:

- `dfc67ea48` — WP-A: migration v107 `remote_host` table, host store and revival,
  dedicated encrypted credential store
- `301017b54` — WP-B: `codegg remote askpass` role, two-stage passwordless-first SSH
  auth, askpass handoff file lifecycle
- `580f8f5ca` — WP-C: host supervisor, backoff/status/generation fence, persistent
  node connection client, `RemoteHost*` requests and events
- `9c3a73961` — register the `remote_host` table owner and regenerate the storage
  catalog for layout 107
- `43e6f3043` — WP-D: `WorkspaceRegisterRemote`, host-canonicalized remote root,
  target-scoped locator and local-only consumers
- WP-E — operator docs, architecture, skills, receipt and this closure

## 1. Executive finding

R003 is complete as a **daemon-side capability**. A host can be added, listed,
force-connected and tombstoned over the daemon protocol; its endpoint identity is
normalized and revives the same id; a stored SSH password is encrypted in a
dedicated file, never in SQLite; passwordless-first auth falls back once to a
bounded askpass helper; the supervisor connects active hosts with bounded
exponential backoff and a generation fence; and a host-canonicalized remote
directory registers as a target-qualified workspace with a bound logical project.
It deliberately lands **no operator surface and no execution**: the `/ssh` box is
RP003 and tool-call forwarding is R005, so no user is invited to register a
workspace that cannot execute.

Two facts are weaker than the plan's wording and are recorded rather than
rounded up: **all connection evidence is deterministic fake-ssh/fake-node/fake-
connector testing** — no live LAN host was exercised — and the roadmap's exit
condition that a tool call against the remote workspace is a *typed refusal* is
only partially discharged: `ResolvedWorkspacePath::Remote` refuses local
conversion with `PathPolicyError::RemoteTargetNotLocal`, and no operator surface
selects a remote workspace to exercise it end to end. R005 owns the per-tool
remote classification guard and the tool wire.

## 2. Requirement-to-evidence matrix

| Plan §13 criterion | Evidence | Result |
|---|---|---|
| 1. Host add/revive/list/delete through the daemon protocol; survives restart; normalized endpoint uniqueness revives the same id; no password or key material in rows/responses/audit/logs | `RemoteHostStore` + `RemoteHostInput::normalize`/`endpoint_key` in `crates/codegg-core/src/remote_host.rs`; `crates/codegg-core/tests/core_session/remote_hosts.inc` (3 tests with reopen); `RemoteHostAddRequestDto::password` write-only `SecretInput`, `RemoteHostSummaryDto` carries `has_password` only; handler tests in `src/core/remote_hosts.rs` (20 `core::remote_hosts` tests + 21 `remote_host` matches) | met |
| 2. Passwordless-first auth: `BatchMode=yes` first; optional password fallback only after auth failure with bounded askpass; strict host keys and CLI-only trust remain; unknown/changed host key never invokes askpass | `RemoteLauncher::spawn_node_proxy` + `build_ssh_args_for_auth` + `create_askpass_handoff` in `src/remote/launcher.rs`; `RemoteFailureCode::allows_password_fallback` covers `auth_failed`/`auth_requires_interaction` only; `run_askpass_from_path` in `src/remote/askpass.rs` unlinks once; 50 `remote::` tests with a fake `ssh` executable capturing argv/env/permissions; `check_remote_trust_policy.py` passes | met |
| 3. Daemon auto-connects active hosts after startup/add/force with bounded exponential backoff and no overlapping attempts; status is green connected, red error, gray disconnected; delete/shutdown cancels with no orphans | `RemoteHostSupervisor` in `src/core/remote_hosts.rs`; backoff 1/2/4/8/16/32 s capped at 60 s, reset on success, early wake on force connect; generation fence (`install_connection_if_current`, `set_status_if_current`, `clear_connection_if_current`); `RemoteHostStatus::{Disconnected,Connected,Error}` wire tokens; deterministic connector tests; process-group cancellation in the fake-transport tests | met (deterministic fake transport; no live host) |
| 4. Delete marks a tombstone, stops the connection and removes the stored password while preserving remote projects/workspaces/sessions/pins; re-adding the same endpoint revives the same host id and its bound remote workspaces | `RemoteHostRecord::deleted_at`; `RemoteCredentialStore::remove_password`; `RemoteHostDeleteOutcome { credential_removed }`; `same_remote_root_on_two_hosts_registers_two_workspaces_and_survives_host_delete` deletes the first host, asserts workspace/project not archived, re-adds the endpoint to revive the same host id and re-registers to the same ids | met |
| 5. A remote directory is registered only via a node-canonicalized root under its host id; same path on two hosts is two workspaces; local registration is unchanged; remote root never enters a local path resolver | `WorkspaceRegistry::get_or_register_remote` + `RemoteWorkspaceHostGate` (refuses missing gate, `NotFound` and `Disconnected` before creating anything; deduplicates by `(RemoteHostRef, TargetRoot)`; writes `WorkspaceTarget::Ssh` with empty `canonical_root`); `ProjectCatalog::register_remote_project` (matching ssh workspace target + active host, `Locator::Ssh`, one immediate transaction); attach canonicalization and refusal mapping in `src/core/remote_hosts.rs`; `check_project_catalog_invariants.py` 9/9; `workspace` 38 + `project_catalog` 22 + `core_session remote` 3 tests | met |
| 6. Focused tests, migration/reopen tests, guards, docs and `scripts/verify.sh quick` pass; no `scripts/verify.sh full`; closure evidence recorded | Focused logs and guard output in the receipt (below); `scripts/verify.sh quick` exit 0; `scripts/verify.sh full` not run; this record | met |

## 3. Production implementation evidence

- `crates/codegg-core/src/remote_host.rs` — `remote_host` table (v107),
  `RemoteHostStore`, `RemoteHostInput::normalize`, `endpoint_key`,
  `validate_node_binary`, tombstone and revival; owned in
  `docs/storage-table-owners.toml`.
- `src/remote/credentials.rs` — `RemoteCredentialStore` at
  `<data-dir>/remote/credentials.json`, master-key encryption, atomic write,
  owner-only permissions, per-host removal.
- `src/remote/askpass.rs` + `crates/codegg-cli/src/main.rs` — the hidden askpass
  role, `ASKPASS_FILE_ENV`, `AskpassFileGuard`, `codegg remote askpass`.
- `src/remote/launcher.rs` — `spawn_node_proxy`, two-stage auth, askpass handoff,
  strict host-key policy, `node_command` (`<binary> node --proxy`).
- `src/remote/node_client.rs` — `NodeClient` NDJSON client, handshake
  (`initialize` + `health`), shutdown bounds, `RemoteNodeConnection`.
- `src/core/remote_hosts.rs` — `RemoteHostSupervisor`,
  `SupervisorRemoteHostGate`, `handle_remote_host_request` (list/add/delete/
  connect/register_remote), `handle_workspace_register_remote`, typed error and
  outcome mapping.
- `crates/codegg-protocol/src/core.rs` + `dto.rs` — `RemoteHostList/Add/Delete/
  Connect`, `WorkspaceRegisterRemote`, `RemoteHostStatusChanged`,
  `RemoteHostRemoved`, `RemoteHostAddRequestDto`, `RemoteHostSummaryDto`,
  `WorkspaceRegisterRemoteRequestDto`.
- `crates/codegg-core/src/workspace.rs` — `WorkspaceTarget::Ssh`,
  `get_or_register_remote`, `RemoteWorkspaceHostGate`,
  `RemoteWorkspaceHostState`, `set_remote_host_gate`.
- `crates/codegg-core/src/project_catalog.rs` — `register_remote_project`,
  `Locator::Ssh` validation (`MAX_LOCATOR_PATH_LENGTH` 4096).
- `crates/codegg-core/src/authorization/policy.rs`,
  `audit_instrumentation.rs`, `projection_replay/safe_publication.rs` —
  `Capability::NodeTarget` descriptors, audit outcome mapping, internal live-only
  event publication.
- `architecture/remote-workspace.md`, `architecture/workspace.md`,
  `architecture/project_catalog.md`, `docs/remote-workspace.md`, `docs/cli.md`,
  `.opencode/skills/session-storage/SKILL.md`,
  `.opencode/skills/security-hardening/SKILL.md` — updated with 2026-12-19 source
  verification.

## 4. Verification executed

Locally, on `darwin` (macOS), in this worktree. The focused run log is
`/Users/davidbowman/projects/screenshots/workorder5/receipts/r003-remote-hosts/`
(`summary.txt`, per-run logs, `guards.log`, `quick.log`):

| Command | Result |
|---|---|
| `cargo test -p codegg-core --lib remote_host` | 2 passed |
| `cargo test -p codegg-core --test core_session remote` | 3 passed |
| `cargo test -p codegg-core --lib workspace` | 38 passed |
| `cargo test -p codegg-core --lib project_catalog` | 22 passed |
| `cargo test -p codegg-core --lib authorization` | 28 passed |
| `cargo test -p codegg-core --lib audit_instrumentation` | 18 passed |
| `cargo test -p codegg-node-protocol` | 5 passed |
| `cargo test -p codegg-protocol remote` | 9 passed |
| `cargo test -p codegg --lib remote::` | 50 passed |
| `cargo test -p codegg --lib core::remote_hosts` | 20 passed |
| `cargo test -p codegg --lib remote_host` | 21 passed |
| `cargo test -p codegg-tui --lib commands::repos` | 12 passed |
| `python3 scripts/check_remote_trust_policy.py` | pass |
| `python3 scripts/check_project_catalog_invariants.py` | 9/9 pass |
| `python3 scripts/check_master_key_resolver.py` | pass |
| `python3 scripts/check_execution_ownership.py` | pass |
| `python3 scripts/check_writer_disposition.py` | pass |
| `python3 scripts/check_first_party_skills.py` | pass (skills banked 28 / 346,880 bytes) |
| `python3 scripts/check_comment_budget.py` | pass |
| `scripts/verify.sh quick` | exit 0 |

**Not run:** `scripts/verify.sh full`, hosted CI, any live SSH host, the Windows
lane, and any run against a release binary. Nothing in this closure is hosted or
live evidence.

## 5. Invariant review

- **A remote root never becomes a local path.** `WorkspaceRecord::canonical_root`
  is empty for `WorkspaceTarget::Ssh`; `TargetRoot` is validated text;
  `ResolvedWorkspacePath::Remote` returns `RemoteTargetNotLocal` on any local
  conversion; `check_project_catalog_invariants.py` rejects path accessors and
  conversions on locator/target types.
- **Secrets stay in one store.** Rows store `has_password`; the password lives only
  in the encrypted credential file; summary, event, audit and error values carry
  no plaintext, ciphertext or length. `check_master_key_resolver.py` covers the
  master-key path.
- **Host identity is endpoint-scoped.** `endpoint_key` is `(user, lowercase host,
  port)`; host case does not fork identity; two hosts with the same path are two
  workspaces; delete preserves history and revival re-binds the same ids.
- **Stale workers cannot win.** Every start or force connect takes a new
  generation; install/status/clear compare it; delete cancels and tombstones.
- **Local-only consumers filter the target.** `WorkspaceSummary`,
  `ProjectWorkspaceSummaryDto`, project-by-path lookups and repository init
  (`workspace_not_local`) all treat a remote workspace as non-local.
- **Trust is pin-only.** Daemon channels keep strict host-key checking; only the
  CLI trust verb uses `accept-new`; a changed key has no override.

## 6. Failure and recovery review

Covered by deterministic tests: unknown/tombstoned host refusal, disconnected
host refusal for registration, node attach path escape/unavailable/timeout/
malformed response mapping, credential store insecure-permissions/corruption/
decryption failure, askpass handoff unlink on success/error/drop, node client
connection loss draining waiters with typed codes, backoff reset and cap,
force-connect wake, delete/shutdown cancellation, generation fencing, daemon
restart hydration (status starts disconnected, tombstones hidden, remote
workspaces still loadable), and re-add revival.

## 7. Migration and compatibility review

Additive migration v107 only (`remote_host` table plus its two indexes; the
existing `workspace` target columns are unchanged). Existing local workspaces,
projects, sessions and pins are valid and unchanged. Legacy workspace JSON
decodes with `target_kind == "local"`. Protocol additions are additive; no
existing request meaning changes. No `scripts/verify.sh full` run, no release
binary, no live host.

## 8. Security review

- Every new request is local-owner only with `Capability::NodeTarget`; host and
  remote root stay opaque values. Add/delete/connect and remote registration
  emit post-effect audit with the host/workspace/project ids and typed outcome.
- No password reaches argv: the askpass role reads the 0600 handoff file through
  `CODEGG_REMOTE_ASKPASS_FILE`, prints it to stdout and unlinks it once; the
  ssh child gets only the file path, `SSH_ASKPASS`, `SSH_ASKPASS_REQUIRE=force`
  and `DISPLAY`.
- `validate_node_binary` accepts only `codegg` or a single absolute POSIX path
  without `//`, `..` or shell metacharacters, and the remote command is a
  fixed three-token argv, never a shell string.
- Two static guards were proven by their self-tests: `check_remote_trust_policy.py`
  (rejects `accept-new` outside the trust verb) and
  `check_project_catalog_invariants.py` (rejects path accessors on
  target/locator types).

## 9. Documentation and operations

- `architecture/remote-workspace.md` — host table, protocol/events/audit,
  two-stage auth, credential store, supervisor, node discovery/client, remote
  registration; R003a node content retained.
- `architecture/workspace.md`, `architecture/project_catalog.md` — remote
  registration is implemented (R001's "refused" wording replaced); dated
  `## Source verification` notes added.
- `docs/remote-workspace.md` — operator steps for trust, manual node install/
  copy, optional `node_binary` override, host lifecycle, registration and new
  refusal codes.
- `docs/cli.md` — `codegg remote probe|trust` and `codegg node --run|--proxy`
  entries.
- Skills `session-storage` and `security-hardening` updated; skill corpus
  banked at 346,880 bytes via `check_first_party_skills.py --bank`.

## 10. Unresolved findings

1. **No live-host evidence.** Every connection, auth, backoff and attach path is
   exercised with fake ssh/node/connector doubles. The live LAN host
   (`sugarwookie@192.168.182.143`) and its OpenScale credential remain for
   RP003/R005 acceptance; the host was reported unreachable/no-CodeGG during
   planning and needs a hand-installed node. Severity: medium — carried to
   RP003/R005, not a defect in the deterministic scope.
2. **No typed refusal for a tool call against a remote workspace in R003.**
   `ResolvedWorkspacePath::Remote` refuses local conversion
   (`RemoteTargetNotLocal`), but no operator surface selects a remote workspace
   yet, so the roadmap's exit condition is only partially exercised. R005 owns
   tool forwarding and the per-tool remote classification guard. Severity: low —
   no surface can trigger it.
3. **macOS-only verification.** `scripts/verify.sh quick` and the focused tests
   ran locally on macOS; the Windows lane and hosted CI were not exercised.
   Windows has no registered node isolation backend and refuses by construction,
   unexercised. Severity: low.
4. **Node must be installed by hand.** `RELEASING.md` records no automated
   release pipeline, so R003 requires the operator to copy a built `codegg`
   (and its sandbox-helper sibling) to the host. This is design, not a defect,
   and is documented in `docs/remote-workspace.md`.

## 11. Roadmap disposition

R003 is closed. R005 is eligible: its plan already exists
(`plans/implementation/remote-workspace/R005-tool-call-wire-and-forwarding.md`)
and its dependencies (R003 and R003a) are closed. RP003 remains blocked on R005
closure. R003 claims no execution and no operator surface: the first
user-visible affordance is still R005's, and the `/ssh` box is RP003's.

## 12. Registry updates

- Roadmap §12: R003 row `ready for handoff` → `closed 2026-12-19` with closure
  `plans/closure/remote-workspace/R003-status.md`; R005 row's blocker updated
  (R003 closed); prose and `## Source verification` updated.
- `plans/registry.md`: the remote-workspace rows and the repos-panel rows record
  R003 closed and RP003 blocked on R005; the R003 dependency-ready row moves to
  closed with its closure record; R003 leaves the "eligible for fresh planning"
  table; a 2026-12-19 changelog entry is appended.
