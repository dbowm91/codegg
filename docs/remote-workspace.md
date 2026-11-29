# Local SSH diagnostics and trust

R002 adds only a local OpenSSH transport foundation. It can describe a host; it does not
start a remote CodeGG process, register a host or workspace, or create a durable host record.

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
known-host and safety options. It does not read the user's SSH config, Include files, or
fall back to the user's default agent.

--config-source system opts this invocation into the user's OpenSSH configuration and
~/.ssh/known_hosts. OpenSSH config can execute local commands during host resolution (for
example, Match exec or ProxyCommand). Therefore every system-source probe or trust command
also requires --confirm-system-config-risk; this is an explicit per-invocation consent, not a
stored host setting. Credentials remain references. R002 does not add host registration or a
remote execution surface.

## Refusal codes

- unknown_host_key: compare the labeled unauthenticated fingerprint, then explicitly trust.
- host_key_mismatch: host key changed; verify out of band and deliberately remove old trust.
- auth_not_configured: a CodeGG-source descriptor has no identity reference.
- auth_failed / auth_requires_interaction: check the key/agent; password and
  keyboard-interactive authentication are unsupported.
- system_config_consent_required: repeat with the system-config risk flag only if intended.
- cannot_trust_without_terminal: the trust flow requires terminal review and confirmation.
- target_not_directory: the requested remote target is not a directory.
- probe_incomplete, no_posix_shell, timeout, dns, tcp, unreachable,
  trust_store_invalid, and transport_failure: the diagnostic was incomplete, unavailable,
  malformed, or failed; raw SSH stderr is never included in the message.

No SSH forwarding is enabled. Channels use batch mode, strict host-key checking except during
explicit trust, bounded connection/server-alive deadlines, a constant locale, and a bounded
ControlMaster lifetime. Control sockets live under the CodeGG data directory and are reused
per host; there is no host pool or durable connection record.

## Local execution node

R003a adds a lifecycle-only Unix node; it is not remote SSH execution. Start it
explicitly with `codegg node --run` or use `codegg node --proxy` to bridge a
coordinator's raw stdio protocol. The proxy starts the same installed binary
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
