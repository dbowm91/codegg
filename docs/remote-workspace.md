# Remote hosts and SSH

R002 adds a local OpenSSH transport foundation. R003 adds durable remote hosts,
an encrypted SSH password store, automatic connection attempts with backoff, and
remote workspace registration. Neither runs a remote agent session or forwards
tool calls: that is R005. The first operator surfaces are the repositories
panel's `/ssh` box and remote repositories, which arrive with RP003.

## Probe a host

A probe is read-only and uses the fixed remote /bin/sh -s script over stdin. Example:

    codegg remote probe build-host --identity-file ~/.ssh/build_ed25519 --path /srv/build

The report includes the remote OS and architecture, libc, home and home writability, whether
a copied real ELF executes in a temporary directory, disk capacity, login shell, CodeGG
presence/version, Landlock and bubblewrap detection, and the host-canonical target directory.
The target is passed as data, never interpolated into a shell command. A non-directory target
returns target_not_directory.

In the default codegg configuration source, CodeGG uses only its own
<data-dir>/remote/known_hosts; the user's interactive ~/.ssh/known_hosts is not trusted.
The --identity-file and --identity-agent flags are references only. CodeGG never reads or
copies private key material, and with codegg source it refuses authentication unless one of
those references is supplied.

## Trust a host

The first probe to an untrusted host refuses with unknown_host_key and prints one or more
UNAUTHENTICATED SHA256:... fingerprints obtained with ssh-keyscan. Those fingerprints are
not authenticated evidence: compare them with the host operator using a trusted, out-of-band
channel. Then run the explicit trust command in a terminal:

    codegg remote trust build-host --identity-file ~/.ssh/build_ed25519

The command prints the unauthenticated fingerprint set and requires the exact answer yes.
Without both stdin and stdout attached to a terminal it refuses without scanning or writing.
OpenSSH itself performs the trust-store entry write, with StrictHostKeyChecking=accept-new
for that invocation only. A repeated trust of the same key is idempotent. A changed key is
refused; there is no override. To handle a verified rotation, remove the old CodeGG entry
manually after confirming the new key out of band, then repeat the trust flow.
The CodeGG trust file is owner-only and malformed or truncated content is a refusal, never a cue to re-trust. System mode validates the user's existing known_hosts format but does not rewrite its permissions.

## Configuration sources

--config-source codegg is the default. It creates a short-lived per-invocation OpenSSH
configuration containing only the declared host, port, and optional user, and passes explicit
known-host and safety options. It does not read the user's SSH config, Include files, or fall
back to the user's default agent.

--config-source system opts this invocation into the user's OpenSSH configuration and
~/.ssh/known_hosts. OpenSSH config can execute local commands during host resolution (for
example, Match exec or ProxyCommand). Therefore every system-source probe or trust command
also requires --confirm-system-config-risk; this is an explicit per-invocation consent, not a
stored host setting. Credentials remain references.

## Durable hosts

R003 stores each host as a `remote_host` row (schema v107) and adds it to the daemon
through the `RemoteHostAdd` request: host, optional port (default 22), user, config source,
identity reference, optional `node_binary`, and an optional write-only password. There is no
`codegg remote host add` command yet: the `/ssh` box (RP003) is the operator surface.

- Adding the same normalized endpoint (user, lowercase host, port) revives the existing host
  id instead of creating a second host.
- `RemoteHostList` returns each host's summary with live status: connected (green), error
  (red, with a typed failure code), or disconnected (gray).
- `RemoteHostDelete` tombstones the host, stops its connection, and removes its stored
  password. Remote workspaces, projects and sessions bound to the host are preserved, and
  re-adding the same endpoint revives the same host id and its bound workspaces.
- A host row stores only `has_password`. A supplied password is encrypted into
  <data-dir>/remote/credentials.json with the CodeGG master key and is never echoed,
  logged, or written to SQLite.
- `RemoteHostConnect` requests an immediate connect attempt; the daemon also connects
  active hosts automatically after startup and after add. Failed attempts retry with
  exponential backoff (1 s up to a 60 s cap); a successful connection resets the delay.
  Daemon shutdown cancels attempts and terminates the node proxy process group.

## Install the node by hand

R003 requires an existing CodeGG node on the remote host, because there is no
automated release pipeline (`RELEASING.md`). Copy a built `codegg` binary to the remote
host's login PATH (for example `/usr/local/bin/codegg`) and make it executable. The
daemon runs `<binary> node --proxy` over SSH stdio. When `codegg` is not on the remote
login PATH, set the host's `node_binary` to an absolute path when adding the host; plain
names and paths with `..` or shell characters are refused.

The node needs an available filesystem sandbox backend and its validated
installation-owned sandbox-helper sibling. A host without one refuses with a typed
`sandbox_unavailable` status.

## Register a remote workspace

After a host is connected, the daemon can register a directory on that host as a
target-qualified workspace with `WorkspaceRegisterRemote { host_id, root }`. The daemon does
not resolve `root` locally: it asks the connected node to canonicalize the directory, and
the node's canonical absolute path becomes the remote root. The workspace record carries the
host id and that text root with no local canonical path, and its logical project is bound
with an `ssh` locator. The same path on two hosts is two separate workspaces.

Registration refuses an unknown or tombstoned host (`remote_host_not_found`), a host
that is not connected (`remote_host_disconnected`), a non-absolute or escaping root
(`remote_path_escape`, `remote_workspace_root_invalid`), and an unavailable directory
(`remote_workspace_root_unavailable`). The host stays connected; registration grants no
execution. Local workspace registration, local repositories and sessions are unchanged.
Repository initialization refuses a remote workspace.

## Refusal codes

- unknown_host_key: compare the labeled unauthenticated fingerprint, then explicitly trust.
- host_key_mismatch: host key changed; verify out of band and deliberately remove old trust.
- auth_not_configured: a CodeGG-source descriptor has no identity reference.
- auth_failed / auth_requires_interaction: check the key/agent; keyboard-interactive
  authentication is unsupported without a stored password.
- system_config_consent_required: repeat with the system-config risk flag only if intended.
- cannot_trust_without_terminal: the trust flow requires terminal review and confirmation.
- target_not_directory: the requested remote target is not a directory.
- invalid_host: a host, user, identity path or node binary field failed validation.
- node_missing / node_protocol_mismatch: the remote node command is absent or answered
  with an unsupported protocol or version.
- sandbox_unavailable: the node reported no usable isolation backend or helper.
- remote_node_lost: the node connection closed while in use.
- probe_incomplete, no_posix_shell, timeout, dns, tcp, unreachable,
  trust_store_invalid, and transport_failure: the diagnostic was incomplete, unavailable,
  malformed, or failed; raw SSH stderr is never included in the message.

No SSH forwarding is enabled. Channels use batch mode, strict host-key checking except during
explicit trust, bounded connection/server-alive deadlines, a constant locale, and a bounded
ControlMaster lifetime. Control sockets live under the CodeGG data directory and are reused
per host; there is no host pool or durable connection record.

## Local execution node

R003a adds a lifecycle-only Unix node for local use; it is not remote SSH execution.
Start it explicitly with `codegg node --run` or use `codegg node --proxy` to bridge
a coordinator's raw stdio protocol. The proxy starts the same installed binary
when the listener is absent; `--no-start` refuses instead. Both modes accept
`--socket ABSOLUTE_PATH`; the default is `~/.codegg/node/node.sock`.

The node requires an available filesystem sandbox backend and its validated
installation-owned helper at startup. It uses a same-UID private socket, reports
backend/helper preflight facts separately from the requested profile, and refuses
when preflight cannot be established. R003a only initializes, attaches,
detaches, reports health, and shuts down: it constructs the real registry at
the canonical attach root but does not invoke tools or claim that per-process
policy has been applied. Its RunStore is under node-local disposable
`<node-dir>/scratch/`, never in the workspace. The socket contract and
authority limits are described in [the node architecture](../architecture/remote-workspace.md).

## Source verification

Verified 2026-12-19 against `crates/codegg-cli/src/main.rs` (`Commands::Node`,
`RemoteCommand`), `src/remote/launcher.rs` (`spawn_node_proxy`, `node_command`),
`crates/codegg-core/src/remote_host.rs` (`validate_node_binary`,
`RemoteHostInput`), `src/remote/credentials.rs` (`RemoteCredentialStore`),
`src/core/remote_hosts.rs` (`RemoteHostSupervisor`, `RemoteHostStatus`),
and `crates/codegg-protocol/src/core.rs` (`RemoteHostAdd`,
`WorkspaceRegisterRemote`).
