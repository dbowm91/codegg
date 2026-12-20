# Remote workspace

R002 adds a local OpenSSH transport and trust store; R003 adds durable remote
hosts, encrypted SSH passwords, a per-host connection supervisor, a persistent
node connection client, and target-qualified remote workspace registration.
R003a adds the local Unix execution node. R005 adds the tool-call wire, the
coordinator proxy tool registry, remote session execution and bounded directory
RPCs. The `/ssh` box and remote repository surface are delivered by repos-panel
RP003 on top of this contract.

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

An auto-started node (`codegg node --run`) receives a cleared environment
carrying only `HOME` and `PATH`: the proxy's non-empty `PATH` when present,
otherwise the standard system search path. The proxy never forwards arbitrary
SSH session variables, and the explicit `PATH` lets the sandbox resolve its
target shell (`sh`) on the node.

The private JSON-RPC 2.0 wire is newline-delimited UTF-8 JSON, with a 1 MiB maximum frame. `initialize` accepts API version 1 and only the `lifecycle` capability. A successful connection may then call `attach`, `detach`, `health`, or `shutdown`. Invalid framing and parameters return typed errors; unknown capabilities and methods are refused. `attach` canonicalizes the workspace and optional working directory, constructs the canonical session tool registry for that root, and reports the count and requested isolation profile. Multiple roots may be attached; the coordinator, not the node, owns workspace arbitration.

The real registry factory is reused. The node passes `<node-dir>/scratch/` as the RunStore root instead of creating `<workspace>/.codegg/runs/`. This scratch is node-local disposable working state, not a session artifact store. Registry construction grants no new authority and performs no invocation.

### Isolation and authority boundary

Startup probes registered filesystem sandbox backends and validates the installation-owned sandbox-helper sibling. If no backend or helper is available, the node refuses with `isolation_not_obtained`, including the backend probe reasons. The attach response's isolation facts name the backend availability and validated helper; they do **not** claim a policy was applied to a process. R003a implements no `invoke` method, so per-process enforcement is not exercised and no tool is executed. A requested profile is retained separately from those observed facts.

The node holds no approval or policy decision, audit authorship, session, project, scheduler, or job authority. The registry is constructed only to bind the canonical root and report its actual size. `invoke`, cancellation, and tool dispatch belong to later milestones. Proxy death closes one connection but leaves the node serving; `shutdown` is graceful and bounded, and an idle listener exits after its timeout.

The socket and scratch live below the user-scoped `.codegg` tree and are an explicit sandbox deny root. A workspace process must not be able to replace the local node listener, send it lifecycle requests, or tamper with its disposable RunStore.

## Tool-call wire and forwarding (R005)

### Node wire and invocation registry

The node protocol (`crates/codegg-node-protocol/src/lib.rs`) advertises
`CAPABILITIES = ["lifecycle", "invoke", "cancel", "directory"]` and the methods
`invoke`, `cancel`, `invoke_status`, `fetch_output`, `directory.list` and
`directory.create`. An unknown capability or method is refused, and the frame
limit (`MAX_FRAME_BYTES`) and output bounds remain enforced on the wire:
`MAX_INVOCATION_ID_BYTES` 128, `DEFAULT_MAX_INLINE_OUTPUT_BYTES` 64 KiB,
`MAX_INLINE_OUTPUT_BYTES` 512 KiB, `MAX_ARTIFACT_OUTPUT_BYTES` 16 MiB and
`MAX_OUTPUT_CHUNK_BYTES` 128 KiB.

`InvokeParams` carries `root`, `invocation_id`, `tool`, `arguments`,
`timeout_ms` and `max_inline_bytes`. `InvokeResult` carries the same
`invocation_id`, an `InvocationState` (`running`, `completed`, `cancelled`),
inline `output`, an optional `output_artifact` reference, `is_error` and a typed
`NodeError`. `invoke_status` returns the same result shape,
`CancelResult` carries `acknowledged` honestly, and `FetchOutputParams` /
`FetchOutputResult` fetch bounded chunks by offset and total size.

The node's real tool registry executes the call at the attached root;
`src/node/unix.rs` keeps an `InvocationRegistry` keyed by
`(root, invocation_id)` with the invocation's arguments digest. A duplicate
invoke with the same id and arguments rejoins or replays the existing
invocation; different arguments are refused with `invocation_conflict`.
Cancellation reaches the invocation's process group, so a forking command leaves
no orphan; repeated cancellation is idempotent and reports the observed outcome.
Completed entries expire after `INVOCATION_TTL` (600 s), the retained set is
capped at `MAX_RETAINED_INVOCATIONS` (512), and node shutdown cancels and
cleans active invocations.

Inline output stays bounded. Larger output is stored as a node-local artifact
returned through `output_artifact` and fetched in bounded chunks; output beyond
`MAX_ARTIFACT_OUTPUT_BYTES` is a typed `artifact_too_large` refusal, never a
silent first-N-bytes truncation.

### Remote tool classes and the proxy registry

ADR-0072 D8 gives every `Tool` exactly one `RemoteToolClass`
(`src/tool/remote.rs`): `Forwarded` (executes on the remote host registry
without a process surface), `ForwardedProcess`, `CoordinatorOnly` (stays on the
coordinator), `PerTarget` (requires a target-specific service; deferred to
R006) and `MustRefuse`. `Tool::remote_class()` has no default, so an
unclassified tool is a compile error; `scripts/check_remote_tool_classification.py`
independently verifies every production declaration and runs with its
`--self-test` in `scripts/verify.sh` and CI.

After node attach, `ToolRegistry::into_remote_registry` converts the
coordinator's registry for the attachment (`RemoteAttachment`):

- `Forwarded` and `ForwardedProcess` tools become `RemoteProxyTool` values
  using the node-reported `RemoteToolDescriptor` (name, description, parameters,
  category, remote class, contract, visibility flags). The tool must exist on the
  node, and its class, category and metadata must match the coordinator's;
  mismatch, duplicate node names or an invalid node class/contract is a typed
  `RemoteRegistryError`.
- `CoordinatorOnly` tools stay registered locally.
- `PerTarget` and `MustRefuse` tools become `RemoteRefusalTool` stubs that
  preserve the metadata and contract, hide the tool from model definitions and
  return a typed `ToolError::Disabled` reason, never execute locally.

The conversion clears the registry's local default working directory and stores
a `RemoteAttachmentIdentity` (host id, canonical root, working directory, tool
count and node tool names). Forwarded arguments are passed through unchanged so
relative paths resolve on the node against its attached working directory; no
proxy touches the local filesystem. `RemoteProxyTool` is an ordinary `Tool`
registered in the same registry, so `ToolBroker` remains the single production
call boundary: every forwarded call still passes validation, permission, contract
and grant checks before dispatch. The broker's `ToolExecutionContext` supplies
the timeout and cancellation token, and a valid `invocation_key` is the node
invocation id (otherwise a fresh UUID is used).

### Reconnect and resume

`RemoteAttachmentReconnector` is implemented by the host supervisor
(`SupervisorAttachmentReconnector` in `src/core/remote_hosts.rs`) and injected
into the attachment, so proxy tools stay decoupled from the supervisor. On a
closed connection during an in-flight invoke, `RemoteProxyTool` reconnects and
reattaches through the reconnector, bounded by the request timeout and
`REMOTE_RECONNECT_WAIT` (20 s). `RemoteHostInner::reconnect_attachment`
validates the active host, waits for a fresh `Connected` connection different
from the stale one, sends the node `attach` RPC on it and caches the refreshed
attachment.

The proxy then calls `invoke_status` for the same invocation id on the fresh
connection. A node reporting `running` reissues `invoke` with the same
invocation id and arguments, which the node deduplicates rather than executing
twice. A `completed` or `cancelled` result is used directly, and a lost
invocation (`invocation_not_found`) becomes a typed `ToolError::Network`
saying the tool was not re-executed; the proxy never silently mints a second
invocation. Any reconnect/reattach failure maps a typed `RemoteReconnectError`
(host not found, host unavailable, disconnected, path escape, workspace
unavailable, invalid response or node failure code) to `ToolError::Network`
with no local fallback.

### Remote sessions, turns and subagents

`RemoteExecutionBinding` (`src/core/remote_execution.rs`) carries the bound
`WorkspaceId`, `RemoteHostRef`, `TargetRoot` and live `RemoteAttachment`.
`RemoteExecutionBinding::resolve` re-attaches through the host supervisor at
turn admission and returns `None` for a local workspace; `from_attachment`
refuses a host or root that differs from the workspace registration.
`validate_execution` requires a matching workspace and target and forbids a
non-empty local `workspace_root`. The binding supplies the remote
`WorkspacePathPolicy` and converts a locally built template registry with
`remote_registry`.

`SessionRuntime` carries the bound `WorkspaceTarget` and keeps
`workspace_root` empty for a remote workspace; `local_workspace_root()`
returns `None`, and `display_directory()` returns the remote root text. In
`src/core/daemon_turns.rs`, a remote turn resolves the binding at turn
admission and refuses an unregistered workspace
(`remote_workspace_attach_*`) or an invalid binding
(`remote_execution_binding_invalid`). The turn's `ExecutionContext` carries
the remote target, and its tool registry is the proxy/refusal registry above.
Specialized agents are refused on a remote workspace
(`remote_agent_unsupported`); a new remote worktree or branch launch is refused
as an R006 dependency (`remote_worktree_r006_dependency`) because sessions start
at the registered remote root. Remote PTY remains out of scope (R008).

`SubAgentRequest` carries `remote_execution: Option<Arc<RemoteExecutionBinding>>`.
`src/agent/worker.rs` refuses a remote child that also carries a local
`workspace_root`, refuses specialized agents, builds a coordinator template
scratch directory only to construct the local template tools, then converts the
registry to remote proxies and uses the remote path policy for the child. The
model call, permissions, audit, session and job ownership remain on the
coordinator.

### Directory RPCs for repository add

`CoreRequest::ReposDirectoryList` and `ReposDirectoryCreate` carry additive
`#[serde(default)] host_id: Option<String>`, and `ReposDirectoryListDto`
returns `host_id` for target attribution. Without a host id the daemon's local
directory handling is unchanged. With one, `src/core/daemon_repos.rs` requires
an active, connected host and sends the node's `directory.list` or
`directory.create` RPC over the supervisor connection, bounded by
`REMOTE_DIRECTORY_TIMEOUT` (10 s).

On the node, `directory.list` starts at the user's home when the path is
absent or `~`, canonicalizes the path, caps entries at
`MAX_DIRECTORY_ENTRIES` (500) and returns `truncated` honestly;
`directory.create` creates one validated name component under an existing
parent, refusing separators, `.`, `..`, control characters or names over
`MAX_DIRECTORY_NAME_BYTES` (255). The daemon validates the name before the
RPC as well. Node and transport failures map to stable `repos_directory_*`
codes plus remote-specific codes such as `remote_directory_timeout`,
`remote_directory_invalid_response`, `remote_host_disconnected` and
`remote_host_not_found`; create requests audit with `remote.host_id`
metadata. The node owns the remote filesystem effect; the daemon owns
authorization, audit and attribution.

## Source verification

Verified 2026-12-20 for R005 against `crates/codegg-node-protocol/src/lib.rs`
(`CAPABILITIES`, `Method`, `InvokeParams`, `InvokeResult`, `CancelResult`,
`FetchOutputResult`, `DirectoryListResult`, `DirectoryCreateResult`),
`src/node/unix.rs` (`InvocationRegistry`, `StoredOutput`, `directory_list`,
`directory_create`), `src/tool/remote.rs` (`RemoteToolClass`,
`RemoteAttachment`, `RemoteProxyTool`, `RemoteRefusalTool`,
`ToolRegistry::into_remote_registry`, `RemoteAttachmentReconnector`),
`src/core/remote_execution.rs` (`RemoteExecutionBinding`),
`src/core/daemon_turns.rs` (remote binding admission),
`src/agent/worker.rs` (`SubAgentRequest.remote_execution`),
`src/core/daemon_repos.rs` (`remote_directory_list`,
`remote_directory_create`, `validate_directory_name`), and
`crates/codegg-protocol/src/core.rs` (`ReposDirectoryList`,
`ReposDirectoryCreate`).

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

Checked 2026-12-20 for the auto-started node environment:
`src/node/unix.rs::{node_process_environment,node_autostart_command}` and the
test `autostarted_node_receives_only_home_and_a_nonempty_path`.
