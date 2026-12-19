# Remote workspace

R002 adds a local OpenSSH transport and trust store; R003 adds durable remote
hosts, encrypted SSH passwords, a per-host connection supervisor, a persistent
node connection client, and target-qualified remote workspace registration.
R003a adds the local Unix execution node. No milestone in this tree forwards a
tool call or runs a remote session; that is R005.

## Durable hosts (R003, ADR-0105)

Schema v107 adds the `remote_host` table, owned by
`crates/codegg-core/src/remote_host.rs` and registered in
`docs/storage-table-owners.toml`:

- `RemoteHostRecord` holds an opaque `RemoteHostRef` id (`rh_<uuid>`), the
  display name, connection metadata (host, port, user, config source, identity
  reference, optional `node_binary`), `has_password`, and `deleted_at`.
- `RemoteHostStore` is the SQLite persistence layer. `RemoteHostInput::normalize`
  produces a `NormalizedRemoteHost` whose `endpoint_key` is
  `(user, lowercase host, port)`: host case does not create a second identity,
  and the SSH user stays case-sensitive. Adding an existing active endpoint
  revives that id; adding the same endpoint after a delete revives the
  tombstoned row instead of creating a second host. A delete writes
  `deleted_at` and leaves every remote workspace, project and session row
  untouched.
- Bounds: display name 128 bytes, address 253, user 64, path 4096, port
  1-65535. An address must not start with `-` and carries no shell
  metacharacters. `validate_node_binary` accepts only the literal `codegg` or a
  single absolute POSIX path without `//`, `..`, or unsupported characters.

Host rows never hold password material; they store only `has_password`. No
response, event, audit record or log line carries a password, its length or
ciphertext.

## Protocol and audit (R003)

`CoreRequest` gains `RemoteHostList`, `RemoteHostAdd { request:
RemoteHostAddRequestDto }`, `RemoteHostDelete { host_id }`, `RemoteHostConnect
{ host_id }` and `WorkspaceRegisterRemote { request:
WorkspaceRegisterRemoteRequestDto }`. `RemoteHostAddRequestDto::password` is a
write-only `SecretInput` that is never echoed. `RemoteHostSummaryDto` is the
bounded, secret-free view: `host_id`, `display_name`, `host`, `port`, `user`,
`config_source`, `identity_kind`, `identity_path`, `node_binary`,
`has_password`, `status` (`connected`, `error` or `disconnected`) and
`status_detail`, which is a typed failure code and never raw stderr.

Responses are `RemoteHostList { hosts }`, `RemoteHostAdded { host }`,
`RemoteHostDeleted { host_id }`, `RemoteHostConnectRequested { host_id }` and
`WorkspaceRegisteredRemote { workspace, project }`.
`CoreEvent::RemoteHostStatusChanged { host_id, status, status_detail }` and
`RemoteHostRemoved { host_id }` are internal live-only events: they are never
persisted or replayed, and `projection_replay/safe_publication.rs` lists them.

All five requests are local-owner only and carry `Capability::NodeTarget` in
`authorization/policy.rs`; host ids and remote roots stay `Opaque`. Audit
actions are `host.add`, `host.delete` and `host.connect`, each with
`host.operation` and `host.outcome` metadata, plus `workspace.register_remote`
(class `config_change`). Add, delete, connect and remote registration skip the
pre-effect audit and emit a post-effect record with the host/workspace/project
ids and the typed error code; `error_outcome` in `src/core/remote_hosts.rs`
maps those codes.

## Two-stage SSH authentication (R003, ADR-0104)

`RemoteLauncher::spawn_node_proxy` connects under `HostKeyPolicy::Strict`
(`BatchMode=yes`, explicit `UserKnownHostsFile`, `GlobalKnownHostsFile=/dev/null`)
first. Only a failure that `RemoteFailureCode::allows_password_fallback`
permits (`auth_failed` or `auth_requires_interaction`) retries once with a
stored password:

- The password is read through `RemoteCredentialStore::load_password` and only
  for a host with `has_password`.
- A 0600 handoff file is created under `<data-dir>/remote/askpass/`
  (`handoff-<pid>-<nonce>.secret`). The ssh child gets `SSH_ASKPASS` pointing
  at the running `codegg` executable, `SSH_ASKPASS_REQUIRE=force`,
  `DISPLAY=codegg:0`, and `CODEGG_REMOTE_ASKPASS_FILE` naming the file.
- `codegg` handles the askpass role before clap parses arguments
  (`run_askpass_from_path`): it prints the secret to stdout and unlinks the
  file exactly once. `AskpassFileGuard` removes it on every error and drop
  path.
- Unknown host keys, changed host keys and transport failures never launch
  askpass. Keyboard-interactive authentication remains refused without a
  password.

## Encrypted password store (R003, ADR-0104)

`RemoteCredentialStore` (`src/remote/credentials.rs`) is a dedicated JSON file
at `<data-dir>/remote/credentials.json`, format version 1, mapping each host
id to a string encrypted with the CodeGG master key through
`codegg_providers::crypto::{encrypt_to_string, decrypt_from_string}` and
`codegg_config::encryption::{master_key_with_source,
get_or_create_master_key_for_store}`. It validates owner-only permissions,
writes atomically through a private temporary file, and removes one host's
entry on delete. Insecure permissions, invalid JSON, an unsupported version
and a decryption failure are typed `RemoteCredentialError` values whose
messages never include plaintext, ciphertext or password length.

## Connection supervisor (R003)

`RemoteHostSupervisor` (`src/core/remote_hosts.rs`) owns one background
worker per active host, bounded to `MAX_REMOTE_HOST_LIST = 512`:

- **Connect** - the worker runs `NodeClient::handshake` (bounded `initialize`
  and `health`, `HANDSHAKE_TIMEOUT` 10 s) through the launcher's two-stage
  auth, and keeps the returned `RemoteNodeConnection` for a later R005
  forwarding call.
- **Status** - `RemoteHostStatus` is `Disconnected` (gray), `Connected`
  (green) or `Error(code)` (red, with the typed failure code as detail).
  `wire()` emits `disconnected`, `connected` or `error`.
  `RemoteHostStatusChanged` fires only when the status changes.
- **Backoff** - a failed attempt retries on a deterministic exponential
  schedule: 1 s, 2 s, 4 s, 8 s, 16 s, 32 s, capped at 60 s. A successful
  connection resets the attempt; `wait_backoff` wakes early on a force-connect
  wake or cancellation.
- **Generation fence** - every start or force connect takes a new generation
  token (`next_generation`). A stale completion cannot overwrite a newer
  runtime or revive a deleted host: `install_connection_if_current`,
  `set_status_if_current` and `clear_connection_if_current` compare it.
- **Cancel and delete** - delete and daemon shutdown cancel the worker and
  terminate the node proxy process group; delete writes the tombstone and
  removes the stored password. Connecting refuses an unknown or tombstoned
  host.
- **Restart** - the supervisor materializes active rows at startup, each
  starting `Disconnected` with a fresh backoff; tombstoned rows stay hidden;
  remote workspaces remain loaded and bound to the host id.

`handler` entry points are `handle_remote_host_request` (list/add/delete/
connect/register_remote) and `handle_workspace_register_remote`. The
supervisor's `attach_error_from_client` maps a node attach failure to its typed
`RemoteWorkspaceAttachError`.

## Node discovery and connection client (R003)

`node_command` in `src/remote/launcher.rs` resolves the remote node command:
the host's `node_binary` override when set, otherwise `codegg` from the remote
login PATH. The SSH remote command is always `<binary> node --proxy`; nothing
else is interpolated.

`NodeClient` (`src/remote/node_client.rs`) is the persistent newline-delimited
JSON client for that child. It owns the child's stdio and process-group
lifetime: one writer, one reader, one bounded stderr sampler and one monitor
task. Requests correlate by numeric id, and a closed or failed transport
drains every waiter with a typed `NodeClientError` (`Node`, `Closed`,
`Timeout`, `InvalidResponse`). `NodeClientError::failure_code` maps to
`RemoteFailureCode`: protocol-mismatch errors become `NodeProtocolMismatch`,
`isolation_not_obtained` and `unsupported_platform` become
`SandboxUnavailable`, `remote_lost` becomes `RemoteNodeLost`, and the rest
become `TransportFailure`. Raw remote messages never escape the module.

Dropping the last `NodeClient` handle requests `shutdown`; `handshake` fails
`initialize` or `health` and shuts the client down, terminating the process
group and removing any askpass handoff. Bound limits are
`SHUTDOWN_REQUEST_TIMEOUT` (500 ms) and `SHUTDOWN_WAIT_LIMIT` (5 s). The
connection implements `RemoteNodeConnection`, which is the seam R005's
`invoke`/`cancel` use.

## Remote workspace and project registration (R003, ADR-0105 D4)

`WorkspaceRegistry::get_or_register_remote` (`crates/codegg-core/src/workspace.rs`)
registers a host-canonicalized remote root under a stable host id:

- A replaceable `RemoteWorkspaceHostGate` slot (`set_remote_host_gate`, held
  by `SupervisorRemoteHostGate`) answers `host_state`. A missing gate refuses
  `RemoteHostUnavailable`; `Disconnected` and `NotFound` refuse
  `RemoteHostDisconnected` and `RemoteHostNotFound` before anything is
  created.
- Registration deduplicates by `(RemoteHostRef, TargetRoot)`: the same path on
  two hosts is two workspaces. The record is `WorkspaceTarget::Ssh` with an
  empty `canonical_root`, the validated `TargetRoot` (absolute, at most
  `MAX_TARGET_ROOT_LENGTH` 4096 bytes) and a display name from the root's
  final component. Remote text never enters the local canonicalizer.
- `ProjectCatalog::register_remote_project` requires the workspace row to carry
  a matching SSH target (same host id and root) and the host to be active. It
  binds or reuses the workspace's project and records an `Ssh` locator (host
  id, path = remote root, no `canonical_root`) in one `begin_immediate`
  transaction. It performs no local Git lineage probe.
- Workspace summaries carry `WorkspaceTarget`; `WorkspaceSummary::canonical_root`
  is empty for a remote workspace, and local-only consumers filter
  `.target.is_local()`. `ProjectWorkspaceSummaryDto::canonical_root` is `None`
  for remote workspaces. Repository initialization refuses a remote workspace
  with `workspace_not_local`.
- Deleting the host never archives the workspace or project. Re-registering a
  remote project whose project is archived calls
  `restore_project_for_panel`.

## Local execution node (R003a)

`codegg node` is a Unix-only, local execution-node role with two modes:

- `codegg node --run [--socket ABSOLUTE_PATH]` serves a private local Unix socket.
- `codegg node --proxy [--socket ABSOLUTE_PATH] [--no-start]` bridges raw stdin/stdout bytes to the socket. Unless `--no-start` is set, a missing listener is started from the same installed `codegg` executable and the proxy waits for a bounded startup interval.

The default socket is `~/.codegg/node/node.sock`. The default data directory and node directory are created owner-only (`0700`); the socket is `0600`. An explicit socket path must be absolute, have no `..` component, and name a file under an existing same-UID `0700` parent directory. A symlinked socket, non-socket collision, live listener, or lock contention is refused. Proven stale socket files are removed. The listener is Unix-only: it uses Linux `SO_PEERCRED` or macOS `LOCAL_PEERCRED`, rejects an unverifiable or different-UID peer, and never opens TCP.

### Wire and lifecycle

The private JSON-RPC 2.0 wire is newline-delimited UTF-8 JSON, with a 1 MiB maximum frame. `initialize` accepts API version 1 and only the `lifecycle` capability. A successful connection may then call `attach`, `detach`, `health`, or `shutdown`. Invalid framing and parameters return typed errors; unknown capabilities and methods are refused. `attach` canonicalizes the workspace and optional working directory, constructs the canonical session tool registry for that root, and reports the count and requested isolation profile. Multiple roots may be attached; the coordinator, not the node, owns workspace arbitration.

The real registry factory is reused. The node passes `<node-dir>/scratch/` as the RunStore root instead of creating `<workspace>/.codegg/runs/`. This scratch is node-local disposable working state, not a session artifact store. Registry construction grants no new authority and performs no invocation.

### Isolation and authority boundary

Startup probes registered filesystem sandbox backends and validates the installation-owned sandbox-helper sibling. If no backend or helper is available, the node refuses with `isolation_not_obtained`, including the backend probe reasons. The attach response's isolation facts name the backend availability and validated helper; they do **not** claim a policy was applied to a process. R003a implements no `invoke` method, so per-process enforcement is not exercised and no tool is executed. A requested profile is retained separately from those observed facts.

The node holds no approval or policy decision, audit authorship, session, project, scheduler, or job authority. The registry is constructed only to bind the canonical root and report its actual size. `invoke`, cancellation, and tool dispatch belong to later milestones. Proxy death closes one connection but leaves the node serving; `shutdown` is graceful and bounded, and an idle listener exits after its timeout.

The socket and scratch live below the user-scoped `.codegg` tree and are an explicit sandbox deny root. A workspace process must not be able to replace the local node listener, send it lifecycle requests, or tamper with its disposable RunStore.

## Source verification

Verified 2026-12-19 against `crates/codegg-core/src/remote_host.rs`
(`RemoteHostStore`, `RemoteHostInput::normalize`, `endpoint_key`,
`validate_node_binary`), `src/remote/credentials.rs` (`RemoteCredentialStore`),
`src/remote/launcher.rs` (`spawn_node_proxy`, `node_command`),
`src/remote/askpass.rs` (`run_askpass_from_path`, `ASKPASS_FILE_ENV`),
`src/remote/node_client.rs` (`NodeClient::handshake`, `RemoteNodeConnection`),
`src/core/remote_hosts.rs` (`RemoteHostSupervisor`, `RemoteHostStatus`,
`handle_remote_host_request`, `handle_workspace_register_remote`),
`crates/codegg-core/src/workspace.rs` (`get_or_register_remote`,
`RemoteWorkspaceHostGate`), `crates/codegg-core/src/project_catalog.rs`
(`register_remote_project`), `crates/codegg-protocol/src/core.rs`
(`WorkspaceRegisterRemote`, `RemoteHostStatusChanged`),
`architecture/storage-catalog.md` (`remote_host`, v107), and
`architecture/audit.md` (no remote host actions listed). R003a facts were
verified 2026-12-19 against `src/node/unix.rs`, `crates/codegg-cli/src/main.rs`
(`Commands::Node`), and `crates/codegg-sandbox/src/policy.rs`.
