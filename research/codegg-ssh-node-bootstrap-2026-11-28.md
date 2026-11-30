# CodeGG Remote Node — Bootstrap and Handshake Design Record (2026-11-28)

Status: **partially deferred design.** The handshake and connect path are v1
work; the install and bootstrap half (phases 5–6 and §6) is deferred until the
project ships release binaries. v1 requires a pre-installed node — see
`research/codegg-remote-node-v1-2026-11-28.md`, which is the operative record.

No production code changed. Follows
`research/codegg-ssh-remote-workspaces-2026-11-28.md` (which established the
direction: SSH as transport, a CodeGG execution process on the host, coordinator
keeps authority). This record works out the part that direction left open:
**what the coordinator actually does when a user adds a remote server**, how the
node binary gets there, and how the two sides agree they are talking the same
thing.

Terminology: this record was drafted calling the remote process an "agent". It is
a **node** (`codegg node`), because "agent" already means an LLM agent here, and
the identifiers below use `node_` for the same reason.

Baseline: `77f32ebed` (`origin/feat/auto-20261126-cae46b00`).

## 1. The question

Given `ssh user@host:/srv/app`, what happens inside CodeGG between the user
typing that and the first tool call executing on the host — with no manual step
on the remote machine beyond having an SSH account and a path?

Four sub-questions:

1. How is the host verified before anything is written to it?
2. How is the agent artifact obtained, given that the coordinator may be on a
   different platform?
3. How is it installed so a partial transfer cannot leave a broken executable?
4. How do the two processes handshake, and what happens on version skew,
   disconnect, and upgrade?

## 2. Answer in one paragraph

SSH carries one long-lived **stdio channel** to a `codegg node` process on the
host. The node is a **storeless execution daemon** listening on a unix socket in
the user's home; the SSH channel is a *proxy* to it, so a dropped link does not
kill a running tool. Installation is a **plan before an effect**: probe the host,
resolve an artifact source, show the plan, take consent, then stream a verified
archive into a version-keyed directory with an atomic rename — never a download
on the remote unless the operator opts in. Handshake is newline-JSON-RPC with an
`apiVersion` (compatibility), a build id (identity) and a target triple (artifact
identity). Detection is heuristic; **executing `--version` on the host is the
obtained fact**, consistent with how this codebase already refuses to claim facts
it did not observe.

## 3. What already exists to build on — and the one blocker

| Piece | Where | Reusable as |
|---|---|---|
| Hardened download → checksum → extract → payload chain, target-triple mapping for exactly four targets | `install.sh:170`–`:400` | the *semantics* of artifact verification, and the triple map (`amd64`/`arm64`/`aarch64`/`x86_64`) |
| Installation-owned sibling validation: canonicalizes, refuses escape from the install root, requires a regular executable file | `src/install.rs:135` (`validate_installation_sibling`) | the node install-root rule, verbatim |
| Verified staged replacement: `SUPPORTED_TARGETS`, `codegg-<target>.tar.gz`, `checksums.txt`, SHA-256 before opening the archive, bounded extraction, staged probe, Eggup commit with rollback and a recovery receipt | `src/upgrade/managed.rs:25`–`:48`, `architecture/upgrade.md` | the cross-triple artifact acquisition path |
| Newline-delimited JSON-RPC, `API_VERSION: u32 = 1`, capability list that **refuses unknown capabilities** with `unsupported_capability` | `crates/codegg-host-protocol/src/lib.rs:15`, `:227`–`:242`, `:648` | the handshake shape, not the crate |
| Obtained-vs-requested facts discipline ("Enforcement is reported as obtained facts, not as a claim derived from the request") | `crates/codegg-sandbox/src/backend.rs:121`, `landlock.rs:45`, `:106` | the sandbox half of the handshake |
| A home-relative sensitive deny list `~/.ssh`, `~/.aws`, `~/.gnupg`, … | `crates/codegg-sandbox/src/policy.rs:635`, `:706` | the node socket must join it (§10) |

**The blocker.** `RELEASING.md:1`–`:14`: "This document describes the manual
crates.io release procedure… **There is no automated release pipeline.** All steps
are maintainer-operated and sequential… GitHub Actions does not publish, create
tags, create releases… GitHub tags and binary releases are optional separate
actions performed manually after crates.io publication."

That is decisive for §6: a cross-platform remote (the common case — macOS laptop
to Linux server) needs `codegg-aarch64-unknown-linux-gnu.tar.gz`, and whether
that asset exists is a **manual maintainer action**, not a guarantee. The design
must therefore *resolve artifact availability before promising an install*, and
must have a typed refusal when it cannot.

## 4. Topology: three processes, one authority

```text
coordinator host                                    remote host
┌──────────────────────────────┐               ┌──────────────────────────────┐
│ daemon (authority)           │               │ codegg node --run            │
│  agent loop · model          │               │   real ToolRegistry          │
│  scheduler · jobs · audit    │               │   real sandbox (obtained)    │
│  sessions · RunStore · TUI   │               │   real git · real LSP        │
│  ssh launcher (ControlMaster)│               │   unix socket, 0600, 0700 dir│
│  artifact resolver           │               │   NO store · NO session      │
│  remote host store           │               │   NO scheduler · NO approval │
└───────────┬──────────────────┘               └──────────────▲───────────────┘
            │                                                │
            │  ssh host -- ~/.codegg/node/<v>/codegg node --proxy
            │            (stdio JSON-RPC, one channel) ────────┘
```

Why a node *daemon* rather than one `ssh host -- agent` per turn:

- **A dropped link must not kill work.** The proxy exits; the node keeps the tool
  running; the next proxy reattaches and drains. This is Zed's "proxy mode"
  (start the daemon if absent, reconnect if present) and it is the difference
  between "my agent stopped when my VPN blipped" and a usable remote workspace.
- **It is the Phase 15 leaf node.** The same process later accepts a durable
  link instead of an SSH stdio channel, so the work is not thrown away.
- **One place to enforce the sandbox on the host**, rather than per-invocation
  flags that could diverge.
- **Cancellation survives the disconnect**, because the cancellation registry
  lives in the node, not in the dying channel.

Why not `codegg host --stdio`: it is one session per process, no multiplexing, no
durable anything, and it is an *embedding* contract (documented in
`docs/embedding.md`). Reusing its **framing and capability convention** is right;
reusing its process model is not.

Naming: `agent` already means an LLM agent in this codebase (`src/agent/`,
`AgentSelect`, `assets/agents/*.toml`). Use **`codegg node`** — Phase 15 already
calls them leaf nodes — with `--run` (daemon), `--proxy` (stdio bridge), and a
hidden `--stdio` alias if a future transport wants it.

## 5. The flow: adding a remote server

Ten phases. Each names its remote command, its typed failure, and what it
persists. Nothing is written to the host before phase 6, and nothing is written
to the local database before phase 8.

### Phase 0 — entry points

```
codegg remote add user@host:/srv/app [--label srv-a] [--port 2222] [--identity ref]
/workspace  →  a  →  "Add remote workspace" sheet
CoreRequest::RemoteHostRegister { host, port, user, path, label, identity_ref }
```

All three converge on one daemon-side function. The TUI path must not do its own
probing: it renders the plan the daemon returns (the `/workspace` view already
"performs no I/O and owns no durable object", `workspace_view.rs:1`–`:10`).

### Phase 1 — parse and normalise the target

Accept `[user@]host[:port]:path` and `ssh://[user@]host[:port]/path`. Rules,
all fail-closed:

- `host`: bounded, no control characters, no shell metacharacters, no leading
  `-` (an argv injection in phase 2 would otherwise read as an option).
- `port`: 1–65535.
- `user`: bounded, same character rule.
- `path`: must be absolute on the host (starts with `/`); bounded; no NUL; no
  control characters. **It is never parsed as a local `PathBuf`** — this is the
  existing inert-locator contract (`project_catalog.rs:103`, and the guard that
  enforces it).

Failure: `invalid_remote_target`.

### Phase 2 — host key policy, before anything else

The daemon has no TTY, so it cannot answer ssh's prompt. Policy:

1. Probe with `ssh -o BatchMode=yes -o StrictHostKeyChecking=yes -o ConnectTimeout=10 -- host -- true`.
2. **Success** → the host is already trusted in `known_hosts`; continue.
3. **"Host key verification failed"** → refuse with `unknown_host_key`. The
   refusal carries the SHA-256 fingerprint obtained by
   `ssh-keyscan -p <port> -t ed25519,rsa,ecdsa <host>` **labelled as
   unauthenticated**, and the instruction: `codegg remote trust <host>` (which
   displays the fingerprint and requires an explicit confirmation, then re-probes
   with `accept-new` so the write happens inside ssh's own code) or connect once
   manually.
4. **"REMOTE HOST IDENTIFICATION HAS CHANGED"** → refuse with
   `host_key_mismatch`, never auto-accept, and never offer an override in the same
   dialog. A changed key is an incident, not a UX hiccup.

Never `ssh-keyscan | >> known_hosts` automatically: that is TOFU with extra
steps, and it converts every future mismatch into a silent success.

Failure: `unknown_host_key`, `host_key_mismatch`, `host_unreachable`,
`auth_failed`.

### Phase 3 — probe the host (advisory facts)

One command, no user data interpolated. The safe pattern for every remote control
command in this design — and it is safe because of a lesson measured against the
real host, not because it looks tidy:

```sh
LC_ALL=C ssh -T -o BatchMode=yes host /bin/sh -s <<'PROBE_EOF'
... fixed script body, no interpolation ...
PROBE_EOF
```

Why: `ssh` concatenates its arguments with spaces and hands the result to the
**remote login shell** — which may be csh. Sending the script on **stdin** means
no user data ever reaches shell parsing and nothing needs quoting at all. Two
nested-quoting variants were tried against `192.168.182.143` and both failed:
`ssh … -- host -- true` put a literal `--` into the remote command (the second
`--` is argv, not an option terminator), and a script containing
`printf 'os=%s\n'` lost its format string through the second shell layer. The
stdin form worked for every fact in
`research/codegg-remote-node-v1-2026-11-28.md` §3. Reserve `sh -c` for the cases
that genuinely need positional arguments. Every probe is prefixed `LC_ALL=C` so
`uname` and error text parse deterministically.

The script emits `key=value` lines:

| Fact | Command | Use |
|---|---|---|
| `os`, `arch` | `uname -s`, `uname -m` | triple mapping (`Darwin arm64` → `aarch64-apple-darwin`, `Linux aarch64` → `aarch64-unknown-linux-gnu`). `install.sh:170` already owns this table |
| `libc` | `ldd --version 2>&1 \| head -1`, or presence of `/lib/ld-musl-*` | advisory only: a musl host cannot run a `-gnu` artifact |
| `home`, `home_writable` | `$HOME`, `test -w` | install root |
| `noexec` | copy `/bin/true` into the target dir, chmod 700, execute it | `$HOME` on `noexec` is a real failure mode. A stub text file is **not** a valid probe: `execve` returns `ENOEXEC` on a perfectly executable filesystem, which is how the first run mis-reported this host |
| `disk_kb` | `df -Pk "$HOME"` | artifact size ceiling |
| `sh` | `command -v sh` | guarantee a POSIX shell |
| `existing` | `<root>/<version>/codegg --version` if present | reuse instead of install |
| `landlock`, `bwrap`, `seatbelt` | ABI probe / `command -v bwrap` | **declared** isolation, re-proved later |
| `path` | `test -d <path>`, then canonicalize with `cd <path> && pwd -P` | refusal if not a directory |

Locale, missing `realpath`, missing `readlink -f`, and csh all bite here; the
fixed-script-plus-`sh` shape handles all four.

Failure: `remote_path_not_a_directory`, `remote_path_not_absolute`,
`remote_home_unwritable`, `remote_no_space`, `unsupported_remote_platform`.

### Phase 4 — resolve the artifact source

This is the phase that decides whether the feature works at all. See §6. Output
is a typed `ArtifactPlan { source, target, version, bytes, digest, needs_local_fetch }`.

Failure: `node_artifact_unavailable` (with the manual install command, the way
`upgrade` already refuses on an unsupported host).

### Phase 5 — consent

One dialog, before any remote write. It must state:

- host (`user@host:port`) and the known_hosts state (`verified` / `newly trusted`);
- detected triple and **how** it was detected, plus which artifact will be used,
  its version, its size, and whether the coordinator must download it first;
- the exact install path (`~/.codegg/node/<version>`) and whether it replaces an
  existing install;
- what will run: `codegg node`, a unix socket in that directory, no TCP listener;
- the isolation the host **declares**, and that it will be re-proved after
  install.

A second, separate consent only for a coordinator-side download (§6 source C).

This is a new remote process and a new file on someone else's machine. It is a
permission-class decision, not a silent convenience, and it should be recorded in
the audit store with the artifact digest.

### Phase 6 — install

Steps, in order, each one refusing rather than repairing:

```sh
# 1. create the version root, refusing symlinked parents
sh -c 'umask 077; set -e
       test ! -L "$1"; test ! -L "$1/node"
       mkdir -p "$1/node/$2"
       test ! -L "$1/node/$2"' -- "$HOME/.codegg" "$VERSION"

# 2. stage: stream the archive over the channel into a dot-temp in the SAME
#    directory (same filesystem, so the rename in step 4 is atomic)
#    coordinator: read artifact, write bytes to ssh stdin, counting and hashing
sh -c 'umask 077; cat > "$1/node/.incoming.$$"' -- "$HOME/.codegg"

# 3. extract into a temp directory and set modes explicitly
sh -c 'set -e; mkdir -p "$1/node/$2.tmp"; cd "$1/node/$2.tmp"
       tar -xzf "$1/node/.incoming.$$"
       chmod 500 codegg; test -f codegg; test -x codegg' -- "$HOME/.codegg" "$VERSION"

# 4. atomic publish
sh -c 'set -e; mv "$1/node/$2.tmp" "$1/node/$2"; rm -f "$1/node/.incoming.$$"' -- ...

# 5. prove: this is the obtained fact, not a claim
sh -c '"$1/node/$2/codegg" --version' -- "$HOME/.codegg" "$VERSION"
```

Deliberate choices:

- **No remote hashing tool is required.** The channel is integrity-protected by
  SSH (MAC/AEAD), the coordinator hashes what it sent, and step 5 executes the
  result. Requiring `sha256sum` would exclude macOS and minimal images for no
  security gain — the digest we could compare against is the one we already
  computed. Say this plainly instead of performing theatre.
- **Version-keyed directories**, like Zed's `~/.zed_server`:
  `~/.codegg/node/<version>/`. A coordinator upgrade installs alongside instead of
  mutating; rollback is deleting a directory; two versions never share a path.
- **`umask 077`** and a `0700` root: the socket and the binary are the user's.
- **Refuse symlinked parents.** `$HOME` is user-writable; without the `test -L`
  checks an attacker with a foothold could redirect the install.
- **The archive, not a bare binary.** The bundle is the same runfile set the
  release already ships (`codegg` + `codegg-sandbox-helper` + the eggsearch
  sidecar), and the helper is required because `src/install.rs` resolves it as a
  strict sibling (`validate_installation_sibling`).

Failure: `install_staging_failed`, `install_extract_failed`,
`install_publish_failed`, `node_version_mismatch`, `node_not_executable`
(the `noexec` case proves itself here).

### Phase 7 — handshake

Start the node, then negotiate. See §7 for the wire.

```
spawn: ssh -T host -- /home/u/.codegg/node/<v>/codegg node --proxy
send:  initialize { protocol: 1, clientName: "codegg-coordinator", clientVersion, buildId,
                    capabilities: ["fs","process","git","lsp","cancel","artifact-pull"] }
recv:  { apiVersion: 1, codeggVersion, buildId, target,
          facts: { os, arch, libc, uid, socketPath },
          capabilities: [...], isolation: { declared, proof } }
send:  attach { workspace: "/srv/app", profile: "workspace-write",
                allowedReadRoots, allowedWriteRoots, defaultCwd: "." }
recv:  { canonicalRoot: "/srv/app", defaultCwd, isolation: { requested, obtained } }
```

Three rules:

1. **`apiVersion` is compatibility; `buildId` is identity.** A mismatched build is
   refused even when the apiVersion matches — the two processes are one artifact
   set and must be the same build. (The upgrade path already treats version
   strings as exact-string identities, `architecture/upgrade.md`.)
2. **Unknown capability → refuse**, not ignore. The host protocol already does
   this (`lib.rs:648`–`:656`); the node must inherit the rule, because silently
   ignoring `artifact-pull` means silently losing output.
3. **`obtained` is the only sandbox fact that counts.** `attach` answers with what
   the launch actually got, mirroring `SandboxExecutionOutcome`. If the profile
   requested required isolation and the host obtained none, the attach **fails
   closed** before any tool runs — the same discipline the Eggwork executor uses
   in its preflight.

Failure: `protocol_mismatch`, `build_mismatch`, `unsupported_capability`,
`node_start_failed`, `isolation_not_obtained`, `workspace_unavailable`.

### Phase 8 — register, persist, project

Only now does durable state change, in this order (so a crash cannot leave a
workspace pointing at a host nobody recorded):

1. `remote_host` row: `id`, `host`, `port`, `user`, `known_hosts_fingerprint`,
   `node_version`, `install_root`, `last_seen`, `policy_ref`. **No private key
   material, ever** — an `identity_ref` names a key file or an agent, it does not
   contain one.
2. A workspace row with target `ssh` plus the host id, carrying the
   **host-canonicalized** root returned by `attach`, not the user's spelling.
3. `project_locator` `Locator::Ssh` carrying user/host/port/path/label, through the
   existing `attach_locator`.
4. Projection: `ProjectWorkspaceSummaryDto` gains `target`, and the `/workspace`
   row's `note` reads `srv-a · ssh`. Health gains a target layer fed by a bounded
   `health` call, not by reconnecting on every render.

### Phase 9 — steady state

- **Lazy connect.** A workspace is reachable only while a turn or job needs it.
  An idle timeout closes the proxy; the node stays up under its own idle timer.
- **Reconnect is not a new attempt.** `attach` to the same node and workspace
  resumes; the coordinator's durable attempt id is unchanged. The Eggwork line
  wrote this down as invariants 5 and 6 after getting it wrong once.
- **Version skew.** Missing version → install it (phase 6). Present but different
  → use the coordinator's own version directory if it exists, else install it,
  then re-handshake. Old directories are removed only by an explicit
  `codegg remote gc`.
- **Link loss mid-tool.** The proxy exits; the tool result is buffered in the
  node; the next `attach` drains it under the same invocation id. If the node
  itself died, the invocation is unknown and the coordinator surfaces a
  deterministic `remote_lost` — never a silent success.
- **Host health.** `codegg doctor remote` and `/workspace` show reachable, agent
  version, obtained isolation, socket path, last error.

### Phase 10 — teardown

`codegg remote remove <host>`: `shutdown` over the socket, terminate the proxy,
archive the workspace rows (never delete a project's history), keep the install on
disk — it is the user's file now — and print the `rm -rf` for it. Deleting someone
else's directory unasked is not ours to do.

## 6. Artifact resolution — the phase that decides feasibility

The coordinator may be `aarch64-apple-darwin` and the host
`x86_64-unknown-linux-gnu`. **Streaming `current_exe()` only works on a matching
triple**, which is the minority case for real use (laptop → server). So the
resolver needs precedence and an honest refusal.

| # | Source | Applies when | Trust | Network |
|---|---|---|---|---|
| A | Host already has a matching agent | its `--version` equals the coordinator's | the previous install | none |
| B | Stream the coordinator's own runfiles | remote triple == local triple | SSH channel + local digest | none |
| C | Coordinator fetches `codegg-<remote-triple>.tar.gz` + `checksums.txt`, verifies, then streams | cross-triple, asset exists | checksums.txt = **integrity, not publisher authenticity** (`architecture/upgrade.md` says so) | local egress |
| D | Remote downloads it itself (`curl`) | C impossible, operator opts in | the *host's* trust of GitHub | remote egress |
| E | Refuse with the manual command | none of the above | — | — |

Precedence A → B → C → (D only with explicit opt-in) → E. The **plan is computed
before consent** so the user sees "will download 24 MB from the release host"
rather than discovering it.

Two consequences that need saying out loud in any roadmap:

1. **B is not the default path.** A design that streams its own binary is a design
   that works on two same-platform machines and fails on the deployment everyone
   wants.
2. **C depends on infrastructure the project does not automate** (`RELEASING.md`).
   Either add a reproducible per-triple artifact job, or make the first shipped
   version require a pre-installed agent on cross-platform hosts (E, with a good
   message). The second is respectable; pretending C always works is not.

## 7. Wire protocol v1

Framing: newline-delimited JSON-RPC 2.0 over stdio, one object per line, UTF-8.
Same as `codegg host` (`docs/embedding.md`), so there is one framing rule in the
codebase rather than two.

Transport, in order of preference:

1. `ssh -T host -- <install>/codegg node --proxy` — stdio to the proxy, proxy to
   the socket. Survives disconnects.
2. A local unix socket — for a node on the same machine (tests, and a future
   co-located case).
3. **Never TCP.** A node that listens on TCP is a remote-execution service with a
   socket-authentication problem this design does not need.

Methods for v1 (deliberately small):

| Method | Purpose |
|---|---|
| `initialize` | protocol / build / target / capabilities / facts |
| `attach` | bind a workspace, profile and allowed roots; returns the canonical root and obtained isolation |
| `detach` | release the workspace without stopping the node |
| `invoke` | one tool call: `{ tool, arguments, cwd, timeoutMs, invocationId }` |
| `cancel` | `{ invocationId }` → `{ acknowledged: bool }` (`false` is meaningful) |
| `health` | bounded status for `/workspace` and `doctor`; no probing storm |
| `shutdown` | stop the node |

`invoke` result envelope: `{ ok, exitCode?, stdout/stderr or structured value,
truncated, bytes, artifacts[], durationMs }` with a **hard bound** and a defined
overflow — spill to a node-local artifact plus an `artifact-pull` fetch, never
"return the first N bytes and hope". Cancellation is a first-class field, not a
dropped connection.

Error classes: `protocol_mismatch`, `build_mismatch`, `unsupported_capability`,
`unknown_method`, `invalid_params`, `workspace_unavailable`, `path_escape`,
`isolation_not_obtained`, `cancelled`, `busy`, `remote_lost`, `internal`. Every
class has a stable wire string, because the TUI renders an action and the audit
record is queried.

Crate placement: a new `crates/codegg-node-protocol` (wire types only, no
authority) is cleaner than extending `codegg-host-protocol`. The embedding wire
and the node wire have different trust directions and different evolution
pressure, and the repo already keeps ACP, CoreFrame and the host protocol
separate for exactly this reason. Reuse the *conventions* (`apiVersion`,
capability refusal, framing), not the crate.

## 8. Version and compatibility policy

Three independent axes — conflating them is how remote systems rot:

| Axis | Value | Mismatch behaviour |
|---|---|---|
| Protocol | `apiVersion: u32` | different → refuse (`protocol_mismatch`) |
| Identity | `buildId` (git sha + target) | different → install that version, never "try anyway" |
| Artifact | target triple | no artifact → `node_artifact_unavailable` with the manual command |

A node older than the coordinator is never silently used for a capability it did
not advertise; a node *newer* is used only if every required capability is present
and the apiVersion matches. Rollback is "delete the version directory", which is
why the directory is version-keyed.

## 9. What must be built

| Area | File / crate | Work |
|---|---|---|
| Node role | `crates/codegg-cli/src/main.rs` (`Commands::Node { run, proxy, stdio }`), new `src/node/` | store-less execution daemon; reuses `build_session_tool_registry`, `egglsp`, `egggit`, `codegg_sandbox`; unix socket 0600 in a 0700 dir |
| Wire | `crates/codegg-node-protocol/` | types, capability list, error classes, framing helpers |
| SSH launcher | `src/remote/ssh.rs` | system-`ssh` child, ControlMaster, `BatchMode`, `LC_ALL=C`, deadlines, process-group kill, stderr → typed taxonomy |
| Probe | `src/remote/probe.rs` | the fact script, triple map (reuse `install.sh:170`'s table as the single source), `noexec`/space/home checks |
| Artifact | `src/remote/artifact.rs` | A–E resolver; reuse `src/upgrade/managed.rs` fetch + verify for C; archive construction for B |
| Install | `src/remote/install.rs` | staged stream, symlink refusal, atomic publish, `--version` proof; mirror `validate_installation_sibling`'s refusals |
| Host store | `crates/codegg-core/src/remote_host.rs` + migration | durable host records, fail-closed allowlist (`RemoteTargetPolicy` is the precedent) |
| Workspace target | `crates/codegg-core/src/workspace.rs`, `session/schema.rs` | target dimension, `ExecutionContext` target, layout version + catalog regeneration |
| Protocol / DTO | `crates/codegg-protocol/src/core.rs`, `dto.rs` | `RemoteHostRegister/List/Probe/Remove`, `WorkspaceRegisterRemote`, `target` on the workspace summary |
| CLI | `codegg remote add \| list \| status \| trust \| remove \| gc` | thin client over the daemon requests |
| TUI | `workspace_view.rs` + a new sheet | "Add remote" wizard rendering the plan; badge in `TreeRow.note`; no I/O in the view |
| Doctor | `DoctorSubsystem` | `remote`: per-host reachability, agent version, obtained isolation |

## 10. Security requirements

1. **`ssh_config` is a local command-execution surface.** Verified on this host
   from `ssh_config(5)`: `Match exec` "executes the specified command under the
   user's shell" **during configuration parsing**; `ProxyCommand` and
   `LocalCommand` run local commands; `KnownHostsCommand` obtains keys by running
   a command; `IdentityAgent` selects an arbitrary agent socket. The launcher must
   pin what it can (`-o PermitLocalCommand=no`, explicit known-hosts files,
   `BatchMode=yes`), and the roadmap must decide the config-source question — user
   config (inherits `Match exec`) or a CodeGG-owned file. `ssh -G host` evaluates
   the same file, so "inspect before trusting" does not exist.
2. **The node socket is a sandbox-escape surface** and must join the existing
   home-relative deny list (`crates/codegg-sandbox/src/policy.rs:635`, `:706`).
   Without it, a sandboxed agent child on the host can connect to a socket that
   executes unsandboxed commands as the same user — an escape hatch built by this
   feature. This is the most important non-obvious requirement here.
3. **Integrity is not authenticity.** The release `checksums.txt` proves the bytes
   match a manifest fetched over the same channel; it does not prove the
   publisher. Streaming over SSH is stronger (end-to-end channel integrity), so B
   is preferred over C, and neither should be described as "signed".
4. **Consent before the remote write**, with the plan in front of the user, and an
   audit record carrying the digest.
5. **No secrets on argv, in files, or in logs** — the rule `docs/embedding.md`
   already states for descriptors. The SSH credential is the user's own agent or
   key file, referenced, never copied.
6. **Agent forwarding and X11 off by default.** Forwarding the agent into a remote
   host turns one compromised host into the user's whole key set.
7. **Obtained isolation or refusal.** A remote workspace must never be labelled
   "workspace-write" when the host obtained nothing; the attach fails closed.
8. **The node holds no authority.** No approvals, no policy decisions, no audit
   authorship. It executes and reports. Every ask reaches the human through the
   coordinator, on the channel that actually has a human — the trap
   `is_ws_attach_transport()` exists to prevent.

## 11. Test plan

Unit and static: triple mapping against `install.sh`'s table; target parsing
rejections (leading `-`, control characters, relative path, port 0); artifact
resolver precedence including "no asset"; install refusal on a symlinked parent
and on `noexec`; capability refusal; error-class stability.

Integration, no network: a fake node over a pipe exercising
initialize/attach/invoke/cancel/shutdown, plus version and build mismatch refusals
and a mid-invocation disconnect that must resume under the same invocation id.

Live, Linux hosted lane, loopback `sshd` in a container — the Eggwork line already
runs a real loopback node over mTLS, so the pattern exists: full install of a real
artifact, handshake, one forwarded file read and one forwarded command,
cancellation of a forking command, host-key mismatch refusal, and an upgrade that
installs a second version directory. It must **not** skip when no server is
present; this repo has removed too many tests that pass by not running.

Static guards to add or update: `execution-ownership` (ssh and node spawn sites),
`writer-disposition` `PROCESS_SURFACE_FILES` (the launcher), the remote-locator
guard (rewrite, do not delete), and a new guard asserting every tool name has
exactly one remote class.

## 12. Open decisions

1. **Artifact infrastructure.** Add a per-triple artifact job (making C real), or
   ship v1 requiring a pre-installed agent on cross-platform hosts (E with a good
   message)? This single decision determines whether "add a remote server" works
   out of the box.
2. **Config source.** User `~/.ssh/config` (convenient, inherits `Match exec`) or a
   CodeGG-owned host table with its own config file (safer, more friction)?
3. **Install root.** `~/.codegg/node/<version>/` (proposed; unused today, matches
   Zed's shape) or the platform data dir? The home directory is the only place
   reliably writable on a shared server.
4. **Node privileges.** Same uid as the SSH login (simple) or an optional dedicated
   uid (isolation, more setup)? The Windows C044 work already established a
   dedicated-user feasibility line; that question is not new.
5. **Add flow location.** Daemon-side is required for jobs and audit, and it also
   means the probe runs where the ControlMaster lives. Confirming this closes the
   last ambiguity in the flow.

## Sources

CodeGG tree at `77f32ebed`:

- `RELEASING.md:1`–`:14` (no automated release pipeline)
- `install.sh:170` (triple map), `:222` (asset naming), `:312` (checksum verify)
- `src/install.rs:85`, `:122`, `:135` (`installation_dir_for`,
  `validate_installation_sibling`)
- `src/upgrade/managed.rs:25` (`SUPPORTED_TARGETS`), `:32`, `:43`;
  `src/upgrade/mod.rs:31`, `:44`, `:50`; `architecture/upgrade.md`
- `crates/codegg-host-protocol/src/lib.rs:15` (`API_VERSION`), `:227`–`:242`
  (`initialize`), `:648` (capability refusal)
- `docs/embedding.md` (framing, process model, security rules)
- `crates/codegg-cli/src/main.rs:294` (subcommands), `:523` (`Commands::Host`),
  `:5320`–`:5432` (`server` / `attach`)
- `crates/codegg-sandbox/src/backend.rs:121`, `landlock.rs:45`, `:106`
  (obtained facts)
- `crates/codegg-sandbox/src/policy.rs:635`, `:706` (home-relative deny list)
- `crates/codegg-core/src/project_catalog.rs:64`, `:103`, `:1313`
- `crates/codegg-core/src/team.rs:245` (`Capability` names)
- `crates/codegg-tui/src/app/state/workspace_view.rs:1`, `:52`
- `plans/002-long-term-roadmap.md:595` (Phase 14), `:633` (Phase 15), `:673` (Phase 16)

`ssh_config(5)` on this host: `Match exec`, `ProxyCommand`, `LocalCommand`,
`KnownHostsCommand`, `IdentityAgent`.

External: Zed remote development (ControlMaster, versioned server in
`~/.zed_server`, proxy-mode reconnect) — https://zed.dev/docs/remote-development
