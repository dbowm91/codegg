# Remote Node v1 — Scope, Naming, and Verified Test Host (2026-11-28)

Status: research/design artifact; supersedes the v1 portion of
`research/codegg-ssh-node-bootstrap-2026-11-28.md`. No production code changed.

Baseline: `77f32ebed` (`origin/feat/auto-20261126-cae46b00`).

## 1. Decision recorded here

**v1 requires a pre-installed node on the remote host.** CodeGG does not transfer,
install, or upgrade a binary in v1. It connects to a node the user has already put
there, handshakes, and uses it. Automated bootstrap stays designed but deferred
until the project ships release binaries.

Consequences, stated plainly so they do not leak back in:

| Concern | v1 | Deferred |
|---|---|---|
| Getting the binary there | the user builds/copies it | streamed install, cross-triple artifact resolution |
| Version selection | whatever is installed | version-keyed directories, side-by-side installs |
| Mismatch handling | refuse the handshake, name what to install | automatic install of the matching version |
| Install consent, digest, atomic rename | not applicable | the whole install flow in the bootstrap record |
| Node path discovery | `codegg` on the remote PATH, or a configured absolute command | fixed `~/.codegg/node/<version>/` layout |

Everything else from the direction record is unchanged and still required in v1:
the SSH transport, the node daemon and its socket, the tool-forwarding wire, the
workspace target dimension, and the `/workspace` badge.

## 2. Naming: node, not agent

Three words are already taken, and using any of them would make every later
conversation ambiguous:

| Term | Already means | Verdict |
|---|---|---|
| agent | an LLM agent — `src/agent/`, `AgentSelect`, `assets/agents/*.toml` | **never** use for the remote process |
| host | `codegg host --stdio`, the embedding protocol (`docs/embedding.md`) | do not reuse |
| server | `codegg server`, the Axum HTTP/WS listener | do not reuse |
| Eggwork node | an external Eggwork execution node, `ExecutionTarget::EggworkNode { node_id }` | different subsystem, same concept |

**Decision: the process is a *node* and the command is `codegg node`.** Phase 15
already calls these "leaf nodes", so the vocabulary converges instead of inventing
a fourth word. Two neighbouring uses stay distinct and should be named as such in
any user-facing text:

- **CodeGG node** — a CodeGG execution process on a machine, reached over SSH (v1)
  or a durable link (Phase 15). Owns tools, sandbox, Git, LSP. Owns no session,
  store, scheduler, or approval.
- **Eggwork node** — an external execution substrate for finite jobs. Unrelated
  transport, unrelated lifecycle, batch only.

## 3. Verified test host

Provided by the owner for immediate testing; private address, not internet-exposed.
Every row below was measured on 2026-11-28 by read-only SSH probes, not assumed.

Target: `sugarwookie@192.168.182.143` (port 22).

| Fact | Measured value | Consequence for v1 |
|---|---|---|
| OS / arch | Linux `x86_64` | `x86_64-unknown-linux-gnu` — one of the four targets the tree already supports |
| Distro | Ubuntu 24.04.5 LTS | apt-based, mainstream |
| Kernel | `6.8.0-149-generic` | Landlock is in the LSM list; **ABI 6 needs 6.12**, so process scope is not available by upstream mapping. Filesystem confinement is. Prove at runtime |
| glibc | 2.39 | a gnu artifact runs; no musl problem |
| Landlock | present in `/sys/kernel/security/lsm` | filesystem confinement available; the ABI must be measured by the sandbox probe, not inferred from the kernel version |
| bubblewrap | `/usr/bin/bwrap` | the Linux backend has a second route available |
| User | `sugarwookie`, uid 1000 | ordinary user; `sudo -n` succeeds but must not be used by CodeGG |
| Home | `/home/sugarwookie`, writable, **exec-capable** | proved by copying `/bin/true` and executing it; the first probe said no because it executed a stub file — see §5 |
| Free space on `/` | about 96 GiB | ample |
| CPU | 16 | host-side builds are practical |
| Rust toolchain | **absent** (`cargo`, `rustc` not found) | v1 needs rustup on the host, or a binary built elsewhere |
| C build deps | build-essential, libsqlite3-dev, libssl-dev, pkg-config **installed**; `sqlite3.h` and `openssl/ssl.h` present | cargo build will work once rustup lands |
| Egress | rustup 200, GitHub 200, crates reachable | a host-side build is feasible |
| codegg | **not installed**; `~/.codegg` absent | the first install is ours to do by hand |
| ripgrep | absent | any remotely executed command using `rg` fails; keeps network and search tools coordinator-side |

## 4. Bringing the host up for v1

This is environment preparation, not product behaviour. It exists so the first
implementation milestone has somewhere to run.

```sh
# 1. toolchain (the host has egress; the C deps are already installed)
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
. "$HOME/.cargo/env"          # Rust 1.89+ is the workspace minimum

# 2. source (git clone, or rsync the working tree from the coordinator)
git clone <repo> codegg && cd codegg

# 3. build (16 cores; the repo caps CI jobs only for reproducibility)
cargo build --release -p codegg-cli

# 4. place it on PATH so the coordinator can resolve it through the login shell
install -m 500 target/release/codegg "$HOME/.local/bin/codegg"
install -m 500 target/release/codegg-sandbox-helper "$HOME/.local/bin/codegg-sandbox-helper"
```

The helper must sit beside the binary: `src/install.rs:135`
(`validate_installation_sibling`) resolves it as a strict sibling and refuses a
missing, symlinked, or non-executable one. Installing only `codegg` produces a node
that starts and then fails every sandboxed tool.

Then from the coordinator:

```sh
codegg remote probe sugarwookie@192.168.182.143
codegg remote add   sugarwookie@192.168.182.143:/path/to/project
```

Neither command exists yet; this is the target shape, not current behaviour.

## 5. Two probe-methodology findings from doing it

Both were bugs in my own design, found by running it against the real host. They
belong in the plan because they would otherwise be re-implemented wrongly.

1. **Do not build remote control commands by nested quoting.** Two of three
   attempts failed: `ssh … -- host -- true` put a literal `--` into the remote
   command (the *second* `--` is not an option terminator, it is argv), and a
   script containing `printf 'os=%s\n'` lost its format string through a second
   layer of shell quoting. The reliable form sends the script on **stdin** and lets
   the remote shell read it:

   ```sh
   ssh -T host /bin/sh -s <<'PROBE_EOF'
   ... probe body, no interpolation ...
   PROBE_EOF
   ```

   No escaping, no interpolation, no csh hazard — and it worked for every probe in
   §3. Reserve `sh -c` for the cases that genuinely need positional arguments.
2. **A noexec probe must execute a real program.** Writing a stub file and
   executing it returns ENOEXEC on a perfectly executable filesystem, so the first
   run reported `home_exec=no` for a host whose `/` is `rw,relatime,stripe=32`
   with no noexec. Copy `/bin/true` (or any real ELF) and execute that; the mount
   options are corroboration, not the test.

## 6. What v1 relaxes, and what it must not

Relaxed, because a hand-built node cannot satisfy the original rule:

- **No build-id equality.** The user may have built any commit. The contract is
  `apiVersion` plus the required capability list; the node still *reports* a
  `buildId` and the coordinator records and displays it, but a mismatch is a
  diagnostic line, not a refusal. The stricter rule returns when install is
  automated.
- **No version-keyed path.** The node lives wherever the user put it; discovery is
  `command -v codegg` through the remote login shell, with a configured absolute
  override for hosts where PATH is unusual.
- **No install consent flow.** There is nothing to install.

Not relaxed — these are properties of the feature, not of distribution:

- **Host-key verification stays strict.** A pre-installed node does not make an
  unverified host acceptable.
- **The node socket stays a sandbox-escape surface.** It must join the
  home-relative deny list (`crates/codegg-sandbox/src/policy.rs:635`, `:706`)
  from the first commit, whether or not install is automated.
- **Isolation is reported as obtained**, never as requested. On this host that
  means proving what Landlock ABI 4 (or bubblewrap) actually granted, and refusing
  a profile that cannot be satisfied.
- **The node holds no authority.** No approvals, no policy, no audit authorship.
- **Cancellation kills the process group**, and a disconnect never mints a second
  attempt.

## 7. v1 acceptance criteria

The feature is testable when all of these hold against the host in §3:

1. `codegg remote probe <host>` prints the §3 fact set, and each failure is a
   typed code with an actionable message (unreachable, host key unknown, host key
   changed, auth failed, path not a directory, no POSIX shell).
2. `codegg remote add <host>:/path` registers a workspace whose target is ssh,
   carrying the root the **host** canonicalized, and `/workspace` renders
   `sugarwookie@192.168.182.143 · ssh` in the row note.
3. `initialize` and `attach` negotiate apiVersion 1 and a capability list; an
   unknown capability is refused, not ignored.
4. One forwarded `read` and one forwarded `bash` execute on the host; the local
   disk is untouched and the result is a typed envelope.
5. Cancelling a forking remote command kills the whole group — no orphan survives
   (`sleep 300 & wait` is the fixture that catches a shallow cancel).
6. A disconnect mid-invocation reattaches and drains the same invocation id, with
   no duplicated side effect; a dead node yields `remote_lost`, never success.
7. Obtained isolation is reported; a profile the host cannot satisfy fails closed
   before the tool runs.
8. The audit record names the target host for every effect performed there.

## 8. What is deferred, and where it lives

`research/codegg-ssh-node-bootstrap-2026-11-28.md` keeps the full bootstrap
design: artifact resolution (sources A–E), the install phases, version-keyed
directories, the digest and consent flow, and the cross-triple problem. It is
**deferred design**, not cancelled work. It becomes active when the project
produces release binaries — at which point its install-root layout and strict
build-id rule come back into force.

The one thing that must not be deferred with it is the socket deny-list entry
(§6), because the socket exists from v1.

## 9. Open decisions narrowed by this scope

Only two of the five from the bootstrap record remain live for v1:

1. **Config source** — the user's `~/.ssh/config` (convenient, inherits
   `Match exec`) or a CodeGG-owned host table with its own config file. Still a
   security decision, still undecided.
2. **Node discovery** — PATH via the login shell (proposed), an explicit
   `node_command` per host, or both with PATH as the default. Affects the probe
   script and the error message when the node is missing.

Resolved by this record: artifact infrastructure (deferred, not blocking), install
root (irrelevant in v1), privileges (the SSH user's uid in v1; a dedicated uid
stays a Phase 15 question).

## Sources

Measured on the host above, 2026-11-28, via read-only SSH: `uname`, `id`,
`/etc/os-release`, `ldd --version`, `df -Pk`, `nproc`, `command -v`,
`dpkg-query`, `/sys/kernel/security/lsm`, a `/bin/true` copy-and-exec test, and
bounded `curl -o /dev/null` probes.

CodeGG tree at `77f32ebed`:

- `src/install.rs:135` (`validate_installation_sibling`)
- `crates/codegg-sandbox/src/policy.rs:635`, `:706` (home-relative deny list)
- `crates/codegg-sandbox/src/backend.rs:121`, `landlock.rs:45`, `:106` (obtained facts)
- `plans/002-long-term-roadmap.md:595` (Phase 14), `:633` (Phase 15)
- `crates/codegg-host-protocol/src/lib.rs:15`, `:648` (apiVersion, capability refusal)
