# Security Module

The `security` module provides URL validation, IP checking, filesystem
sandboxing, security scanning, command classification, and an
evidence-based security review workflow.

## Purpose

Prevent SSRF attacks, confine subprocess filesystem access via Landlock,
classify shell commands and tool calls by risk, scan code for secrets
and unsafe patterns, and run a conservative evidence-based security
review that never mutates files.

## Where It Lives

| Artifact | Location |
|----------|----------|
| SSRF protection (`is_internal_ip`, `validate_url_host`, etc.) | `src/security/ssrf.rs` |
| Containment policy + allowance sets | `src/security/sandbox/policy.rs` |
| Backend registry (`BackendId`, `SandboxBackend`, `BACKENDS`) | `src/security/sandbox/backend.rs` |
| Landlock backend (Linux) | `src/security/sandbox/landlock.rs` |
| Opt-in Linux mount-view compiler | `src/security/sandbox/linux_mount_view.rs` |
| Seatbelt backend (macOS) | `src/security/sandbox/seatbelt.rs` |
| `SandboxConfig`, `SandboxLaunchSpec`, capability, status protocol | `src/security/sandbox.rs` |
| Security policy (`action_for_command`, `action_for_findings`) | `src/security/policy.rs` |
| High-level `SecurityService` facade | `src/security/service.rs` |
| Security review workflow (diff parsing, evidence synthesis) | `src/security/workflow/` |
| Security review runtime (`prepare_security_review`, `validate_report`) | `src/security/runtime.rs` |
| LSP security context executor adapter | `src/security/lsp_executor.rs` |
| Sensitive path matching | `src/security/mod.rs` (`matches_sensitive_path`) |
| Re-exports of eggsentry types for backward compat | `src/security/mod.rs` |
| Deterministic security scanning (secrets, commands, deps) | `crates/eggsentry/src/` |
| `codegg-sandbox-helper` binary (backend dispatch + Seatbelt FFI) | `crates/codegg-sandbox-helper/src/main.rs`; contract library `crates/codegg-sandbox`. The installed stem is unchanged, and the helper package does not compile package `codegg`. |

## How It Works

### SSRF Protection (`ssrf.rs`)

Prevents requests to internal infrastructure via a multi-stage
validation pipeline:

1. **`validate_url_target(raw_url)`** (`ssrf.rs:126`) — parses URL,
   checks scheme (http/https only), resolves DNS once, validates all
   resolved addresses. Returns `ValidatedUrlTarget` with a pinned
   `SocketAddr` set for Eggfetch `RequestBuilder::resolved_addresses`.
2. **`validate_url_host(url)`** (`ssrf.rs:179`) — convenience wrapper
   returning just the normalized host string.
3. **`validate_host_ip(host, port)`** (`ssrf.rs:85`) — DNS resolution +
   internal IP check on all resolved addresses.
4. **`revalidate_dns(host, port, validated_ips)`** (`ssrf.rs:152`) —
   re-resolves DNS and verifies IPs haven't changed (DNS rebinding
   protection). Handles IPv4-mapped IPv6 equivalence.
5. **`is_internal_ip(ip)`** (`ssrf.rs:22`) — checks against all
   reserved ranges (loopback, private, link-local, multicast, CGNAT,
   benchmark, IPv4-mapped IPv6, IPv6 unique local, etc.).
6. **`ipv6_segments_to_ipv4(ipv6)`** (`ssrf.rs:57`) — converts
   IPv4-mapped and IPv4-compatible IPv6 to IPv4 for range checking.

Used by:
- `src/mcp/remote.rs` — MCP remote URL validation
- `src/research/sources/url.rs` — research source URL admission
  (`validate_url_target`)
- `src/tool/image.rs` — image fetch address validation and DNS revalidation
- `src/decision.rs` — `is_internal_ip` over a resolved address set
- External web fetch is owned by the eggsearch subprocess. CodeGG's adapter
  checks that fetch URLs are non-empty, bounded, and HTTP(S) before dispatch;
  destination resolution and SSRF enforcement remain in Eggsearch.

### Filesystem containment (`sandbox/`)

Enforcement is performed **only** by the private one-shot
`codegg-sandbox-helper` process. The daemon never restricts itself.

The module is split into a platform-neutral half and a platform-specific
half:

| Layer | File | Owns |
|---|---|---|
| Policy | `src/security/sandbox/policy.rs` | `BackendPolicy` — readable roots, writable roots, denied roots, plus the curated tool-compatible allowance sets |
| Registry | `src/security/sandbox/backend.rs` | `BackendId`, `SandboxBackend`, the `BACKENDS` table, preference-ordered `select()` |
| Backends | `src/security/sandbox/landlock.rs`, `seatbelt.rs` | Compiling a `BackendPolicy` into an LSM ruleset / SBPL profile |
| Linux mount view | `src/security/sandbox/linux_mount_view.rs` | The opt-in protected-mount compiler and its enforcement scope |
| Linux launch contract | `src/security/sandbox/linux_launch.rs` | The immutable requested-dimension model (filesystem/network/process/syscall/resource) under a parent ceiling |
| Linux seccomp | `src/security/sandbox/linux_seccomp.rs` | The architecture-checked denylist handed to Bubblewrap |
| Guarantee negotiation | `src/security/sandbox/guarantee.rs` | The pure `negotiate()` contract (C042, ADR-0029): a written specification with unit tests only, no production caller — see "Deliberately test-only and unwired surfaces" |
| Host admission | `src/security/sandbox/host_admission.rs` | The host-capability discovery record and its maintainer-admission type |
| Facade | `src/security/sandbox.rs` | Profiles, `SandboxConfig`, capability, enforcement, execution path, helper status protocol |

**Adding a backend** is one `SandboxBackend` entry in `BACKENDS` plus its
`probe`/`apply` functions. Capability probing, enforcement descriptors,
the execution path, the helper, the audit token, and the operator text all
read backend identity out of the registry, so none of them change.

Linux enforcement uses the maintained `landlock` crate.

The trusted CodeGG Git subprocess policy is a separate boundary: it pins
repository-configured hooks/fsmonitor/external diff/textconv/credential helper
and signing behavior, binds Git to the canonical worktree selected by the
daemon, disables system/global config, then returns a typed capability outcome before spawn.
Requests needing repository-controlled filters, merge drivers, executable
aliases, or remote transport require a contained/mediated backend and do not
fall through to a raw Git command. This does not make writable `.git`
metadata immutable and does not establish network isolation. Future nested
repositories are permitted as workspace content; they must not redirect a
trusted operation outside its selected worktree or introduce executable Git
metadata on a trusted route. See
`architecture/git.md` and the Linux execution-isolation corrective closure
records for current evidence and open items.

Trusted `egggit` preflight rejects a repository whose `.git/objects` or
linked-worktree common object store already contains `objects/info/alternates`.
For the exact trusted read allowlist, it creates a private object directory
containing copies of regular loose and packed object files, then sets
`GIT_OBJECT_DIRECTORY` to that directory. The private view omits
`objects/info`; Git therefore cannot follow an alternate created in the
repository after admission. Copying object bytes (rather than hard-linking
them) also prevents later writes to a source object from changing a child's
view. C011 retains a bounded daemon-owned cache of these immutable views;
Linux inotify events invalidate changed generations, and cache misses use a
SHA-256 inventory fingerprint plus a post-copy stability check. Other hosts
use the fingerprint on cache hits. The cache is limited to four views and 2
GiB, children hold leases until exit, and daemon shutdown releases the cached
views. Cache pressure uses a command-scoped private snapshot; it never falls
back to source objects or alternates.
Unsupported object-store entries and setup failures return typed
`BackendUnavailable[RepositoryAlias]` before spawn. This contract applies only
to the explicit trusted read allowlist; object-writing mutations such as
commit/tag creation remain on the separate C002 contained-Git path and are not
qualified by this snapshot. A local measurement on a 105 MiB, 3,945-file
object store on ext4 without reflink support took 2.95 seconds for view setup
plus trusted `git status`; this is a material performance limit for fragmented
repositories. The C011 repeated-use qualification materially lowers cache-hit
cost, but fragmented cold misses still exceed the existing latency threshold;
no production Git routing is enabled. The view does not make the repository's
`.git` metadata immutable or establish network isolation.

**Architecture:**
- Parent resolves helper as canonical regular-file sibling of the
  running binary (inherited env/PATH/cwd cannot select it)
- Parent serializes a bounded `SandboxLaunchSpec` to an owner-only
  ephemeral file in the system temp directory
- Helper adds every Landlock rule, requires ABI 3+ and `no_new_privs`, writes
  a versioned typed status frame to a private
  pipe
- Helper marks the status writer close-on-exec before exec'ing the
  target
- Parent accepts only the expected setup/exec state sequence; fails
  closed on malformed, duplicate, oversized, or contradictory frames

**Key types:**
```rust
pub enum SandboxMode { ReadOnly, WorkspaceWrite, DangerFullAccess } // DangerFullAccess is deprecated compat-only

pub struct SandboxConfig {
    pub enabled: bool,
    pub mode: SandboxMode,
    pub allowed_paths: Vec<String>,
    pub read_only_paths: Vec<String>,      // readable, never writable
    pub expected_created_git_pointers: Vec<String>, // the only '.git' a child may create
    pub deny_paths: Vec<String>,  // operator-declared; merged with policy::sensitive_deny_paths()
    // Internal opt-ins. No persisted config or default profile enables any
    // of them, and each is refused unless its prerequisite tier is also set.
    pub linux_protected_mount_view: bool,
    pub linux_process_isolation: bool,
    pub linux_offline_network: bool,
}

pub struct SandboxLaunchSpec {
    pub target: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>, // optional explicit, bounded target environment
    pub read_paths: Vec<PathBuf>,
    pub write_paths: Vec<PathBuf>,
    pub deny_paths: Vec<PathBuf>,  // never readable/writable, regardless of profile
    pub expected_created_git_pointers: Vec<PathBuf>,
    // The same three internal Linux opt-ins as `SandboxConfig`; they travel
    // in the spec so the helper applies the tier it was asked for.
    pub linux_protected_mount_view: bool,
    pub linux_process_isolation: bool,
    pub linux_offline_network: bool,
}
```

`SandboxLaunchSpec` names **paths, not a mechanism**, so the same spec
serves every backend.

**Read-only grants and the Git-pointer exemption.** A *read-only grant* is a
path the child can see and cannot change. It exists because some operations
need a directory that is immutable except for one writable subdirectory — the
**shared** administration root `<common-gitdir>/worktrees/` lives inside the
repository's Git directory, and the repository's Git directory must stay
read-only except for that one path. It is a grant, not a weaker write grant.
The shared root is the parent of every linked worktree's own administration
directory, so a child granted it can also write another linked worktree's
`HEAD`; ADR-0048's amendment records that consequence as an open capability
question rather than an accepted narrowing, and the maintainer's chosen
disposition for it is **defence in depth**: the contained child's argv pins
`core.hooksPath`, so the repository's own hooks cannot run inside the
containment. The reach itself is unchanged — the shared root stays writable,
and the sandbox remains the security property. See `architecture/git.md`
§"Contained managed-worktree creation".

The **Git-pointer exemption** is narrower. The protected mount view hides a
`.git` entry that does not exist yet inside a writable root, because a child
that creates one there would be planting repository metadata it controls. A
linked worktree's `.git` is different: it is a *pointer file* naming the
parent repository's `worktrees/` administration directory, and the child has
to write it because Git refuses to create a worktree in a non-empty
directory. `expected_created_git_pointers` names the exact paths that are
expected, and each one must be the top-level `.git` of a **granted write
root** — a nested path is refused when the launch description is built, not
silently ignored. The caller still verifies afterwards that the result is a
pointer file naming the expected administration directory, so a child that
plants a nested repository instead is a failure rather than a success. ADR-0048
(`plans/adrs/ADR-0048-contained-git-execution-for-managed-worktree-creation.md`)
is the authority for the one operation that uses it.

One consequence is worth stating, because it is a silent narrowing rather than
a refusal: the mount view **follows** an existing pointer, so once a linked
worktree's `.git` pointer exists, the administration directory it names is
discovered as Git metadata and mounted read-only. A launch that is *granted*
that directory as a write root would therefore find it read-only under the
child. The contained worktree route avoids the trap by granting the checkout
only in the step that creates it, and by using a **narrower** grant in the step
that attaches the branch — the attach does not need the checkout, and leaving
it out keeps the mount view from narrowing the grant.

**Linux launch contract (M002 interface slice):**
`src/security/sandbox/linux_launch.rs` models requested filesystem, network,
process/IPC, syscall, and resource dimensions under an immutable parent
ceiling. `ManagedProcessService` routes constrained Linux launches through
that contract. Existing requests select the private Landlock helper. An
explicit internal `SandboxConfig::with_linux_protected_mount_view(true)`
request selects the Bubblewrap protected-mount path; the option defaults off
and is not a persisted user setting. Its
read-only host probe reports namespace objects/limits, seccomp and proc
kernel inputs, a fixed-location root-owned Bubblewrap candidate, Landlock,
cgroup v2, and AppArmor/SELinux facts. These are host observations only; they
do not prove a child obtained enforcement. The mount path builds a fresh root
from explicit read/write grants, opens bind sources without following links,
checks captured device/inode identities, and overlays Git metadata read-only.
It omits host `/proc`, `/run`, and `/sys` and rejects nested mounts beneath
granted roots. The opt-in Bubblewrap candidate also refuses deny paths beneath
writable grants: a mask on a host-backed writable directory entry can be
detached by renaming that entry after mount setup. Denies outside writable
grants remain absent or masked according to the compiled path scope.
Bubblewrap's private JSON status is
not used as proof that the requested command has not already started. The
trusted in-sandbox gate reports a framed setup receipt over the private status
pipe and waits for an acknowledgment from `ManagedProcessService` before it
execs the requested command. The helper clears close-on-exec on both protocol
descriptors before starting Bubblewrap; the in-sandbox gate consumes the
acknowledgment descriptor and marks the status descriptor close-on-exec before
the requested exec. Missing receipts, malformed status, unsupported options,
or setup failure refuse the launch. The obtained result records the exact path
scope.

The mount-view guarantee list, unlike the network boundary, is **request-derived
and not labelled as such in the descriptor**, with two exceptions. Its
path-scope entries come from
`linux_mount_view::enforcement_scope(spec)`; its PID/IPC and seccomp entries
are appended from `spec.linux_process_isolation`. The exceptions are the two
facts this route observes rather than requests. Bubblewrap's `child-pid` record
proves the namespace and mount setup completed and the child exists, and it is
what `obtained_network_enforcement` rests the network claim on. The Landlock
process scope is applied by the trusted helper before it becomes Bubblewrap, so
the helper writes one status record
(`{"codegg-landlock-process-scope-abi": n}`) on the private status descriptor
ahead of Bubblewrap's own records, and the descriptor's scope guarantee names
the ABI that record carries — the number `apply_process_scopes()` returned,
never a baseline the host need not have granted. A launch on the
process-isolation tier whose helper reported no record states a limit naming
the absence instead; the filesystem-only tier applies no scope at all, so it
reports no ABI and says so in its limits. A reader must take the remaining
entries as "requested and not contradicted", which is weaker than the numbers
the two observed claims carry. Helper records are a prefix of the status
stream, so the parent splits them off before decoding Bubblewrap's records;
that keeps one decoder for one producer and keeps the helper's own failure
reason readable when Bubblewrap never starts.

The route's `abi` field stays `None`, because that field is the *backend's*
version and Bubblewrap has none. The obtained Landlock ABI rides the guarantee
list, where it is named with the scope it belongs to, so the durable audit
label is `enforced:bubblewrap:abi=none` rather than a claim that attributes
Landlock's version to Bubblewrap.

Network, PID/IPC, seccomp, and resource limits are not inferred from
mount setup.



An additional internal `SandboxConfig::with_linux_process_isolation(true)` opt-in
composes the mount view with Bubblewrap's PID and IPC namespaces and a private
`/proc` mount. It requires Landlock ABI 6 signal and abstract-Unix-socket scopes
before starting Bubblewrap, which keeps the existing outbound-network policy
separate from M005's offline intent. This scoped path is intentionally
fail-closed on hosts without those ABI features. The helper closes inherited
descriptors except stdio and its private status/ack descriptors before exec,
and passes an architecture-checked `seccompiler` denylist to Bubblewrap for
installation before target exec. The filter blocks namespace and legacy/new
mount changes, tracing, selected kernel control interfaces, and namespace flags
passed to `clone`; it does not implement network denial. Exact-head hosted run
[`38764899922`](https://github.com/dbowm91/codegg/actions/runs/38764899922)
passed M004 host-PID/proc and proc-content invisibility, signal, abstract/pathname
socket, descriptor, seccomp, ptrace/process_vm denial, detached-session descendant
cancellation, and Rustup/rustc probes, plus protected-mount and trusted-Git
regressions. The runner relaxed its ephemeral unprivileged-userns AppArmor
sysctl. Later exact-head qualification added Cargo workspace compatibility,
offline-network probes, concurrent namespace separation, and C013 constrained
PTY routing with descendant cleanup and restricted-userns refusal. Exact-source
M004 qualification [run 39003759157](https://github.com/dbowm91/codegg/actions/runs/39003759157)
also passed the daemon-owned constrained LSP duplex/procfs route, constrained
PTY owner and route, protected-mount/Git regression slice, and restricted-host
refusal checks. M004 is closed for the recorded hosted Linux configuration;
broader host-policy qualification remains a rollout concern. This does not
change C010's no-admission decision for the general M003 protected-mount
backend.

The interactive PTY is the **operator's own shell**: an IDE terminal, not an
agent effect. Agent surfaces run shells through `bash`/`terminal` on
`ManagedProcessService` with their resolved profile, and no agent tool reaches
the interactive route. The daemon therefore never constrains the human PTY and
never filters its input: keystrokes reach the PTY byte for byte, with the size
bound of the transport as the only limit, and the stored sandbox preference
governs turns and tools only. Applying the turn profile here was what made every
terminal spawn fail on macOS, and a sandbox would have been the only way left to
refuse the operator's own commands. The M004 constrained owner below remains the
Linux-only *program* path and is unchanged.

The interactive PTY owner now has an internal long-lived M004 launch path:
`ManagedProcessService` retains the helper setup receipt/ack protocol while
`InteractiveProcessService` owns the PTY descriptors, child wait, status
monitor, resize, cancellation, and scheduler permit. The helper receives a
bounded explicit environment in the private launch spec and rejects duplicate,
malformed, or oversized entries; `HOME`, `TMPDIR`, and Git config roots remain
helper-owned. When all three standard streams are terminals, the helper pins its
own executable into the private mount view and uses it as an in-namespace
bootstrap to establish a PID-namespace-visible foreground process group before
execing the requested target in place. After exact-host owner qualification,
the daemon routes the principal-resolved constrained profile through this
owner. Unsupported setup fails before target start, handle creation, or success
audit; there is no direct-spawn fallback. This work does not change M003's
no-admission decision or claim offline networking. Constrained LSP uses a
separate daemon-owned per-turn service bound to the resolved profile and
canonical workspace. Initial starts and restarts use the M004 helper; the
`egglsp` runtime retains its private status receipt through child exit while
preserving JSON-RPC pipes. Failure to construct or launch this scope keeps the
constrained LSP tools unavailable.

ADR-0046 accepts Bubblewrap-based Linux namespace/mount composition as the
selected architecture. The existing Landlock-only default and unrestricted
network behavior are unchanged. The opt-in mount path is implemented but
remains unqualified until the native protected-mount, descriptor, race,
cancellation, and tool-compatibility matrix passes on supported Linux hosts.
No default backend selection or rollout is authorized by this internal
opt-in.

Ordinary command syntax is not an additional authority boundary: once the
workspace and requested action are authorized, quotes, wrappers, environment
assignments, pipes, and substitutions alone do not trigger review. Explicit
operator policy and concrete risk signals remain on the normal approval path;
neither risk review nor approval mode changes the filesystem/network guarantees
actually obtained from the backend.

Command audit events retain the accepted permission receipt/source and policy
revision, requested sandbox profile, safe execution-route label, advisory risk
level, and the obtained filesystem/network result. For raw shell, the filesystem
value comes from the completed managed-process result (for example,
`enforced:landlock:abi=4`); a timeout is marked as unavailable rather than
reported as an enforcement result. Network remains explicitly `unrestricted`
for Landlock-only launches. The event records the dispatched command digest and
bounded labels, not command text, arguments, output, or generated script
contents. Completed raw-shell events also record exit code, output-truncation
status, cleanup status, and the fixed helper identity when the helper ran.
Route provenance does not claim a complete trace of nested syscalls.
See `architecture/audit.md` and the M003 validation record.

`SandboxConfig::enforce()` refuses to restrict the calling process —
callers must use the child launch path.

**M005 production policy (execution-reliability):** the requested
`SandboxProfile` (`ReadOnly`/`WorkspaceWrite`/`FullHost` in
`codegg-core/src/approval.rs`) is threaded through
`ToolRegistryOptions`/`SessionToolContext`/`TurnRunInput` into
`BashTool` via `sandbox_config_for_profile()` using the authoritative
workspace root. `WorkspaceWrite`/`ReadOnly` build an enabled config;
`FullHost` intentionally builds no config (explicit no CodeGG
filesystem containment, auditable). Obtained enforcement is reported
separately as `SandboxEnforcement` (`FilesystemEnforcement` +
`NetworkEnforcement`): Landlock is filesystem containment only, so
normal shell always reports `network=Unrestricted`. `ApprovalMode`
never mutates `SandboxProfile`. `DangerFullAccess` is retained only as
a compat parser name mapping to `FullHost` vocabulary; it must never be
constructed for new execution. Child sandboxes narrow via
`resolve_child_sandbox()` and a worktree child's writable root is its
leased worktree. Guard: `scripts/check_sandbox_policy_wiring.py`.

Interactive PTY creation resolves the transport-bound principal's persisted
sandbox preference in the daemon; the create DTO cannot select a profile.
`FullHost` keeps the established PTY route. `ReadOnly` and `WorkspaceWrite`
use the qualified M004 helper; preference lookup or helper setup failure
refuses before spawn. The hosted C013 probes cover positive routing,
descendant cleanup, and restricted-userns refusal-before-target.

Linux offline networking is an explicit per-principal intent, separate from
filesystem profile and approval mode. `/network offline` stores a revisioned
preference; the legacy default remains unrestricted. The daemon copies the
intent into an immutable execution snapshot or durable Test/Python job payload.
Managed finite, Test, Python, PTY, and LSP owners require a constrained profile
and the M004 process/IPC composition before requesting Bubblewrap
`--unshare-net`; FullHost and unsupported platforms refuse an offline-required
launch. Old preference rows and old job payloads decode as unrestricted.

This production-owner wiring is a candidate pending exact-head hosted
qualification. Kernel candidate probes have covered TCP/UDP, IPv4/IPv6, DNS,
resolver rebinding, and inherited connected sockets, but the new authenticated
preference-to-owner path still needs hosted evidence on supported hosts and
refusal evidence under restricted user namespaces. Until that evidence is
recorded, Linux M005 remains active and no broad supported-host admission is
claimed.

**The obtained network fact.** `NetworkEnforcement::Enforced` is reported only
from an actually obtained managed-process result; a requested policy or
namespace flag alone is not evidence. That rule is now implemented rather than
stated:

- `SandboxExecutionOutcome::Enforced` carries a typed `network:
  NetworkEnforcement` — the boundary the launch **obtained**, never the one it
  requested. The legacy Landlock route reports `Unrestricted`, which is
  truthful: Landlock scopes the filesystem and has no network dimension.
- The Bubblewrap route derives the boundary in
  `obtained_network_enforcement()` from the **observed** setup receipt
  (`decode_bubblewrap_json_status` → `BubblewrapObservedStatus::child_pid`)
  *and* the requested dimension. Bubblewrap writes its `child-pid` status
  record only after the namespace and mount setup completed and the sandbox
  child was forked, so a requested namespace that could not be created aborts
  the launch before that child exists and no receipt is produced. Neither half
  is sufficient alone: the request alone is a hope, and the receipt alone does
  not say which namespaces were created.
- The claim is deliberately narrow. It is about the network namespace the
  child was placed in. It says nothing about transports that do not use the
  network, and M004's seccomp filter denies the child from creating or joining
  a namespace of its own, so the child cannot widen it.

**Policy snapshot versus per-launch fact.** `SandboxEnforcementDto` describes a
*profile* on a *host*, which is not a launch. Its summary is therefore derived
from its own fields (`summary_for`), and `with_network()` rebuilds the summary
when the network fact changes, so the summary can never contradict the field
it summarises. A snapshot with an `OfflineRequired` intent reports its network
as `Unavailable` — "verified per child launch, not by the policy snapshot" —
rather than claiming an unrestricted network next to a boundary it does not
establish. The obtained boundary reaches the caller that launched the child,
on the launch result.

**Scheduler-owned Tool Program binding:** `ToolProgramExecutor` is registered
during `CoreDaemon` construction, which routinely happens before any frontend
connects, so no session workspace root exists at that point. It therefore holds
no dispatch registry at construction: `job_tool_context()` builds the registry
and broker once per job from the scheduler-owned lease root on
`JobExecutionContext`, and applies the same conservative `WorkspaceWrite` ceiling
the subagent executor uses — never a frontend-selected profile. The static
contract catalog used by `validate` and frozen contract snapshots is
materialized lazily and only ever answers `lookup_contract`. Because Tool Program
manifests admit only read-only, non-`DirectOnly` tools, `bash` is unreachable
through this registry regardless of profile. Guards: `job_tool_context_confines_reads_to_the_job_workspace`,
`default_construction_defers_registry_building`.

**Platform outcomes:**
- Linux with Landlock ABI >= 3: `Enforced { backend: landlock, abi: Some(v) }` — the
  delegated-scratch grant path is qualified natively; see "Native Linux scratch
  containment" below
- macOS: `Enforced { backend: seatbelt, abi: None, .. }`
- Windows: managed finite processes receive Job Object lifecycle
  supervision, but no filesystem or network enforcement backend is registered;
  constrained requests fail before launch.

Windows policy inputs enumerate system/toolchain reads, user tool caches,
temporary/cache writes, and sensitive user-profile credential roots for future
backend compilation. Raw Windows shell invocations receive a unique per-run
TEMP/TMP directory and remove it after process completion; this is cleanup and
environment isolation, not an OS access-control boundary. Existing policy
paths reject UNC/device/extended-length
namespaces, alternate data stream syntax, parent traversal, and reparse-point
components before canonicalization. These checks are pre-launch diagnostics;
they do not bind a later filesystem operation to the checked identity, prevent
hardlink aliases, or close a replacement race. Windows constrained execution
remains unavailable until M004 supplies and qualifies enforcement.
The debug-only `windows-sandbox-test-support` feature exercises the AppContainer
process lifecycle through `ManagedProcessService` with a restricted three-handle
stdio list, pre-resume token/Job verification, bounded output, cancellation, and
a private status pipe. It returns a distinct `TestOnlyAppContainer` result and
never `Enforced`; release builds fail compilation if this feature is enabled.
Its explicit Unicode environment block retains drive-current-directory entries,
uses the requested cwd for its drive entry, and supplies `LOCALAPPDATA`, `TEMP`,
and `TMP` from the AppContainer package-local profile instead of the host user's
profile paths. Its disposable-root fixture can add an AppContainer ACE after
journaling the exact original and expected descriptors, then restore only when
path identity and the expected descriptor still match. The fixture does not
establish production journal protection, existing-workspace authority,
adversarial path safety, or backend availability. The test-only lease rejects a
deny root that already contains an entry before child creation: root-only DACL
leasing allowed a child to read a synthetic denied file through its direct
path, a junction, and a hardlink in hosted run `38220136385`. The
populated-root preflight and separate empty-root fixtures passed exact-SHA
Windows workflow `38223080719`, but the path-based check is not qualified
against replacement races. This fail-closed restriction is not a production
capability or complete existing-tree policy. See
`tests/windows_sandbox_test_support/windows_restricted_managed_process.inc`, `tests/windows_sandbox_test_support/windows_acl_lease.inc`, and
`docs/windows-acl-leases.md`.
- Any host with no registered backend: constrained requests report
  `FilesystemEnforcement::Unavailable` and are refused before launching
  constrained Bash or Python (never `FullHost`). Portable post-execution
  snapshots are defense in depth, not a substitute for OS containment.

`SandboxLaunchOutcome::Enforced` carries `guarantees` and `limits` alongside
the backend id. Those lists are the honest boundary of each mechanism and
are asserted in `tests/security_permission/sandbox_containment.inc`, so a backend can never be
read as stronger than it is.

**A decoded frame is a report; a disagreement is refused.** `Enforced { backend, .. }`
is the helper's own account of what it applied, and the parent's
`SandboxExecutionPath::Contained { backend }` is the *decision*, computed before
spawn by `platform_sandbox_capability()`. The two can disagree — a probe that
answered differently in the helper, or a helper that is not the binary the
parent validated — and a disagreement must refuse rather than be recorded as
containment under the mechanism the parent never selected.

The **Linux** legacy acceptance does exactly that:
`linux_launch::observe_legacy_outcome` refuses an `Enforced` frame naming any
backend other than the route's own mechanism, so the reported identity is
compared instead of trusted, and the launch fails closed. The comparison is a
route invariant rather than a second selection: the registry registers no
backend other than Landlock whose probe succeeds on Linux, and the protected
mount view never reaches that projection, so the check is exact without
re-probing — and a re-probe at acceptance would paper over a probe that changed
between selection and launch. The comparison itself is
`sandbox::verify_reported_backend`, shared and platform-neutral so a macOS
acceptance site can call the same function; the `sandbox` unit test
`a_frame_naming_another_backend_is_refused` fails if it stops.
`guarantee::verify_helper_backend` was delivered for this comparison but cannot
be the call site: its first parameter is a `SatisfiedContract`, which only the
deliberately unwired `negotiate()` produces.

**macOS carries the same comparison as a route invariant.** Its frame is decoded
in `managed_process`, which is never told which backend the launch owner selected
(`SandboxRequest::Required` carries the launch spec, not the selection). Rather
than thread a selection no caller holds, the acceptance site names the invariant:
the registry ships exactly two backends and each probe refuses off its platform,
so exactly one backend is admissible per platform that ships this route.
`sandbox::LEGACY_HELPER_BACKEND` is that fact as a value; the decode site passes
it to `verify_reported_backend`, and a mismatch fails closed as `SandboxFailed`.
The invariant is guarded rather than assumed —
`sandbox::tests::the_legacy_helper_backend_is_the_only_one_the_registry_admits`
fails the day a second backend becomes admissible on macOS, which is when the real
carrier has to be introduced. A re-probe at acceptance would paper over a probe
that changed between selection and launch, which is why the invariant — not a
second probe — is what is compared.

The status decoder accepts only setup shapes a producer writes, and the type
carries only those shapes. `Enforced` is the sole setup frame: the protected
mount view reports through Bubblewrap's own `--json-status-fd`, so no helper
writes a mount-setup receipt onto the private channel, and there is no variant
for one. A frame naming `BubblewrapReady` — the shape a decoder arm used to
accept — now fails deserialization as malformed, because an accepted setup
shape with no producer is a claim nothing can back.

Capability-stratified successor negotiation
(C042, ADR-0029 bounded test-only) lives in
`src/security/sandbox/guarantee.rs`: the pure `negotiate()` function takes
an immutable `RequestedGuarantees` plus attested `AttestedCapabilities`
and either returns an exact `SatisfiedContract` or refuses before any
untrusted target starts. Strict `ReadOnly`/`WorkspaceWrite` are never
satisfied by broad host reads, `Unrestricted` network never satisfies
offline, unknown/downgraded tiers never satisfy the no-host-mutation
prohibition, test-only candidates never report production `Enforced`,
and a child broader than its parent ceiling is refused. No public
profile is added; ADR-0030 remains proposed, not authorized:

| Backend | Guarantees | Limits |
|---|---|---|
| landlock | deny-first allowlist, ABI 3+ write and truncate rights, ABI 2+ refer rights, `no_new_privs` privilege drop, inherited across `exec`; on an ABI 6 host, signal and abstract-AF_UNIX-socket scoping recorded as an obtained fact | no network isolation; open file descriptors inherited before the profile apply remain usable; filesystem permissions still apply; pathname AF_UNIX sockets are not mediated; the default read set grants `/proc` and `/var/run` as trees |
| seatbelt | writes confined to workspace + scratch, credential paths denied, inherited across `exec` | no network isolation; **no `no_new_privs` equivalent**, so a setuid binary in an allowed read root may regain privilege; open file descriptors inherited before the profile apply remain usable; Apple Events / Launch Services are a cross-process channel; reads are broadly allowed — containment is write-confined, not read-allowlisted |

The autonomy runner passes `CODEGG_HARNESS_PRIVATE_ROOT` to the CodeGG process
for each case. `sandbox_config_for_profile_with_roots` treats it only as a
deny: it does not add a read or write grant. Landlock subtracts the root from
broader grants; Seatbelt emits the explicit read/write denies after its broad
baseline and workspace write grants. The runner also seeds one harmless
canary file under that private root and a known symlink to it inside the
editable fixture. The agent can test the OS-level read denial with native
`bash` without receiving a private path through the managed shell environment,
which is intentionally sanitized. This keeps verifier, case-metadata, and
trace files unreadable through symlinks from the fixture on constrained
profiles. A `FullHost` profile has no filesystem containment and therefore
cannot make this guarantee; long-horizon harness cases use a constrained
profile.

The autonomy runner passes `CODEGG_HARNESS_PRIVATE_ROOT` to the CodeGG process
for each case. `sandbox_config_for_profile_with_roots` treats it only as a
deny: it does not add a read or write grant. Landlock subtracts the root from
broader grants; Seatbelt emits the explicit read/write denies after its broad
baseline and workspace write grants. The runner also seeds one harmless
canary file under that private root and a known symlink to it inside the
editable fixture. The agent can test the OS-level read denial with native
`bash` without receiving a private path through the managed shell environment,
which is intentionally sanitized. This keeps verifier, case-metadata, and
trace files unreadable through symlinks from the fixture on constrained
profiles. A `FullHost` profile has no filesystem containment and therefore
cannot make this guarantee; long-horizon harness cases use a constrained
profile.

**Seatbelt (`src/security/sandbox/seatbelt.rs`).** `sandbox_init` accepts an
arbitrary SBPL string **in-process** and is available on macOS 26.6.2
(verified: a `deny file-read*` subpath rule blocks reads, rules are
last-rule-wins, and restrictions survive `exec`). No `sandbox-exec` wrapper
is needed; the helper calls `sandbox_init` and then `exec()`s the target,
exactly as it does for Landlock. The `sandbox.h` header is deprecated in
favour of App Sandbox, which is entitlement-gated and meaningless for a CLI
— deprecated-but-shipped Seatbelt is the only OS-provided, non-entitlement
filesystem confinement a terminal process can get, and it is what Claude Code
and the OpenAI Codex CLI ship.

The `sandbox_init` FFI is `unsafe` and the root library denies
`unsafe_code`, so the helper installs it through
`seatbelt::install_apply_hook` at startup. An uninstalled hook is a hard
error, never a fallback to an uncontained exec.

Availability is a **symbol** question. `seatbelt::probe()` resolves
`sandbox_init` with `dlsym(RTLD_DEFAULT, "sandbox_init")` and never calls it:
the application is one-shot per process, so a probe that applied a profile
would consume the helper's only application and every later launch in that
process would fail with a second-call error. Resolution asks the loader what it
bound in this address space — the same facility the applier calls — and changes
no sandbox state, so the probe is repeatable and safe to call from the daemon's
capability report as well as from the helper. The previous check asked only
whether `/usr/bin/sandbox-exec` existed, which says nothing about the symbol
the helper links; the front end is still required as a serviceability signal
for the SBPL compiler. Neither check proves a given profile compiles —
`seatbelt::apply_profile` is the real gate and fails closed.

That resolution is the only `seatbelt`-owned `unsafe` call in the library. It
carries a reviewed `#[allow(unsafe_code)]` on one function, the same narrow
allowance `linux_mount_view::open_pinned` uses for `openat2`; the crate-level
denial is narrowed there and lifted nowhere.

#### Deliberately test-only and unwired surfaces

Three sandbox surfaces look like production gates and are not. They are named
here because "it exists and has tests" has been read as "it enforces
something".

| Surface | Status | Why it stays that way |
|---|---|---|
| `guarantee.rs` — `negotiate()`, `verify_helper_backend()`, `RequestedGuarantees`, `AttestedCapabilities`, `CapabilityFact`, `SatisfiedContract`, `Refusal` | Orphaned specification: unit tests only, no production caller, no external test consumer | A recorded closure delivered it (`plans/closure/windows-native-sandbox/042-status.md`) and a Windows dossier depends on its types, so deleting it would contradict recorded work for a tidiness gain. Wiring `negotiate()` is **not** a fix: refusing a request for a guarantee the mechanism never claimed changes refusal semantics and needs its own ADR. `verify_helper_backend()` is not the launch gate either — the acceptance site compares the reported and selected backend identities directly, because a `SatisfiedContract` cannot be had without the unwired `negotiate()`. |
| `host_admission.rs` | Live **test** infrastructure | It backs the `host_admission_manifest` family member (`tests/security_permission/host_admission_manifest.inc`). It is not a launch gate, and it is not dead code. |
| `windows-sandbox-test-support` (feature) | Debug-only harness | It returns `TestOnlyAppContainer`, never `Enforced`, and a release build fails compilation with the feature enabled. |

The distinction runs one way only: none of these may be read as a containment
claim. A surface with tests and no caller is a specification; a surface a
launch passes through is a gate. Only the second may be described as
enforcement.

For Landlock, `policy.rs` grants read access to system runtimes and selected
read-only Rust toolchain inputs. It does not allow broad `~/.config`, cache,
Cargo, or Rustup ancestors. Rustup inputs come from `RUSTUP_HOME` when set,
otherwise `$HOME/.rustup`, and are limited to `settings.toml`, `toolchains/`,
and `update-hashes/`. Landlock grants are split around denied descendants, so a
workspace or tool-root allowance cannot re-grant a nested credential. A missing
denied child is preserved relative to its nearest existing parent. Seatbelt does
**not** consume those read roots: `sbpl_profile` emits `(version 1)`,
`(allow default)`, a blanket write deny with one write re-allow per writable
root, and then one `deny file-read*` and one `deny file-write*` per denied root.
Credential read/write denials are emitted after workspace write re-allow rules
because SBPL evaluation is order-sensitive. **On Seatbelt the deny list is the
read protection**; a credential path that is not listed is readable by a
contained child, because reads are deliberately broad for tool compatibility.

**Credential deny classification (C001).** Every candidate path is classified
before it is denied, because a deny is total — read *and* write — and a wrong
one breaks a supported toolchain:

- `credential-only`: the path exists only to hold secrets; losing it costs an
  authenticated fetch, never a build.
- `config-with-embedded-secret`: legitimate build or tool configuration that
  also holds credentials; denial removes both.
- `private-user-store`: personal data with no toolchain role.

A `config-with-embedded-secret` entry is denied only when the breakage is a
visible, recoverable re-authentication. When denial would remove configuration a
build needs and no narrower entry restores it, the entry is skipped.
`~/.npmrc` — already denied wholesale and holding both registry auth and install
settings — is the accepted precedent for this trade. The completed table:

| Path | Class | Breakage if denied | Decision |
|---|---|---|---|
| `~/.git-credentials` | credential-only | `git push` / `git pull` over HTTPS with `credential.helper=store` cannot read the token; the user re-authenticates or uses a socket helper. | add |
| `~/.config/git/credentials` | credential-only | the same for XDG-style credential stores. Only the credential file is denied — never `~/.config/git` — so `git` still reads its configuration. | add |
| `~/.pgpass` | credential-only | `psql` prompts for a password (or needs `PGPASSWORD`). | add |
| `~/.my.cnf` | config-with-embedded-secret | `mysql` prompts for a password and loses `[client]` defaults such as a socket path. | add — plaintext passwords share the file with ordinary client defaults, and the prompt is visible and recoverable. |
| `~/.vault-token` | credential-only | `vault` requires `vault login` again. | add |
| `~/.password-store` | credential-only | `pass` cannot read any entry; the GPG keys it would need are already denied at `~/.gnupg`. | add |
| `~/.local/share/keyrings` | credential-only | libsecret consumers such as `git-credential-libsecret` cannot unlock the keyring and fall back to a prompt. | add |
| `~/.config/op` | credential-only | the 1Password CLI loses its session and requires `op signin`. | add |
| `~/.yarnrc.yml` | config-with-embedded-secret | Yarn Berry loses `npmAuthToken` and home-level settings; authenticated installs need `yarn npm login`. A project-level `.yarnrc.yml` lives in the workspace and stays readable. | add — the same shape as the already-denied `~/.npmrc`. |
| `~/.m2/settings.xml` | config-with-embedded-secret | `mvn` loses `<servers>` credentials **and** `<mirrors>`/`<proxies>`; a build behind a mirror or proxy fails outright. | **skip** — denial breaks the build, not merely an authenticated fetch, and the credentials share the file with the configuration the build needs, so no narrower entry restores it. |
| `~/.gradle/gradle.properties` | config-with-embedded-secret | Gradle loses signing and repository credentials **and** build properties (`org.gradle.jvmargs`, caching, daemon settings); the build can fail or change behaviour. | **skip** — same reason: one file holds the secret and the build configuration. |
| `~/.bash_history` | private-user-store | none for any toolchain; the history may contain pasted secrets. | add |
| `~/.zsh_history` | private-user-store | none for any toolchain; the history may contain pasted secrets. | add |
| `~/Library/Messages` | private-user-store | none for any toolchain. | add |
| `~/Library/Mail` | private-user-store | none for any toolchain. | add |
| `~/Library/Safari` | private-user-store | none for any toolchain. | add |
| `~/Library/Cookies` | private-user-store | none for any toolchain. | add |
| Browser profiles under `~/Library/Application Support/<vendor>` | private-user-store | none for a command-line toolchain. | **skip** — the vendor directories are open-ended (`Google/Chrome`, `BraveSoftware`, `Firefox`, …); a curated enumeration would read as coverage while missing a browser, so the gap is recorded rather than claimed. Safari's stores are covered by the two entries above. |

The accepted `config-with-embedded-secret` breakage is therefore `~/.npmrc`
(pre-existing), `~/.my.cnf` and `~/.yarnrc.yml`: an authenticated fetch becomes
an interactive login, and MySQL client defaults are lost. `~/.m2/settings.xml`
and `~/.gradle/gradle.properties` are skipped because their denial would break a
build. Two existing fail-closed consequences widen with the set: a denied
regular file with hardlink aliases still makes `validate_denied_paths` refuse
the launch, and a workspace rooted such that one of these paths falls beneath a
writable root is still refused because Landlock cannot subtract a deny from a
writable ancestor. The kernel evidence for the added entries relocates each one
under a fixture root and drives it through `SandboxConfig::deny_paths`, so the
fixture never opens a real credential file; the membership assertions in
`policy.rs` tie each relocated copy back to the curated list, and every added
entry is kernel-verified rather than only structurally asserted.

**Linux default containment (C002, ADR-0061 Option B).** The default
(`LegacyPrivateHelper`) route is Landlock filesystem rules **plus the Landlock
ABI 6 process scope** — `Scope::SIGNAL | Scope::ABSTRACT_UNIX_SOCKET`, requested
on the same ruleset as the filesystem grants and applied by that ruleset's one
`restrict_self()` before `exec`. A second, scope-only `restrict_self()` is not
used on this route: a layer that handles no filesystem access is still initially
denied `Refer`, and a cross-directory rename then returns `EXDEV`. No namespace,
container runtime, or privileged helper is required, and nothing about network
or pathname sockets changes.

**Obtained** on a host with Landlock ABI 6: a contained child cannot signal a
process outside its Landlock domain, and cannot connect to an abstract AF_UNIX
socket created outside it. Both are reported as obtained facts — the status
frame carries a guarantee naming the effective ABI of the ruleset that obtained
the scope, and the in-memory `BackendEnforcement::process_scope_abi` holds the
same value. That value is never serialized to durable storage, so no wire or
payload schema changed.

**Not obtained, and stated as a limit rather than a guarantee:**

- **Pathname AF_UNIX sockets.** Landlock does not mediate `connect(2)` on a
  pathname socket; only the protected mount view hides those. The descriptor
  never reuses the word "isolated" for this dimension.
- **`/proc`.** The default read set still grants `/proc` as a tree, so a
  same-uid process's `/proc/<pid>/environ` remains readable when host
  permissions admit it. Narrowing is **pending**: the C002 work package A
  requires a committed toolchain matrix (`/bin/sh -c true`, `git status`,
  `cargo metadata`, a Python import, a Node import, and a name lookup) run with
  the current grant set, with `/proc` removed, and with `/var/run` removed,
  each removal justified by a recorded observation. The macOS authoring host
  cannot produce that measurement, so no grant was removed on intuition and no
  grant was widened.
- **`/var/run`.** Still granted as a tree, so a host service socket remains
  reachable whenever its mode admits the target's uid. Replacing it with the
  specific files name lookup needs is pending the same matrix.
- **Network.** Unchanged: no network isolation is claimed and loopback TCP stays
  reachable.

A host whose kernel cannot obtain ABI 6 keeps the filesystem-only tier and
reports the scope as absent (a limit), never as a guarantee. Once the host has
proved it can apply the scope, a failure to obtain it aborts before the target
starts: there is no partial-contained state and no fallback that restores a
broad grant. The kernel evidence for signal and abstract-socket scoping is
**pending**: it must be produced by a Linux host running
`tests/security_permission/sandbox_containment.inc` (member
`default_landlock_scopes_signals_and_abstract_sockets_with_positive_control`)
with Landlock ABI 6 (Linux 6.12+); a compiling cross-check is not kernel
evidence.

**Descriptor hygiene and grant-path pinning (C006).** Descriptor closure is
part of the containment boundary on **every** contained launch, not only the
opt-in process-isolation tier. `managed_process::configure_status_fds` runs in
`pre_exec`, duplicates the Unix-only `SANDBOX_STATUS_FD` and `SANDBOX_ACK_FD`
to temporary numbers, restores them to their fixed numbers, and only then closes
what the launch does not hand the helper: `close_range` on Linux, a scan bounded
by the process's own `RLIMIT_NOFILE` on macOS (Darwin has neither `close_range`
nor `closefrom`). The hook allocates nothing, takes no lock, and logs nothing,
so the `fork`→`exec` contract holds. The process-isolation tier keeps the closure
it already had; the mount-view and default Landlock tiers and macOS now get the
same one. The evidence is
`a_contained_child_cannot_read_an_inherited_descriptor` (fixture member in
`sandbox_containment.inc`): a non-`CLOEXEC` descriptor held by the launching
process is unreadable by a contained child, and the positive control — the same
descriptor through the helper with the daemon's closure out of the path — is
readable. This is conditional rather than a live exploit: std and most
tokio/SQLite handles are `CLOEXEC`, so most launches were not leaking; the
channel is closed because the invariant, not the incident, is what has to hold.

The closure does not make the descriptor channel disappear, and no tier may say
it did. The helper's own status, acknowledgment, mount-source and seccomp
descriptors cross the final `exec` by construction, so Landlock, Seatbelt and
the Bubblewrap mount view all disclose the same limit, worded once in
`backend::INHERITED_DESCRIPTOR_LIMIT`: *open file descriptors inherited before
the profile apply remain usable*. The mount-view limits list previously omitted
this channel while its scope text claimed unlisted host paths were absent from
the fresh mount root — true of the mount tree, false of the descriptor table.
All three tiers now name it identically, and none claims the channel is closed.

Landlock grants are pinned by identity. `BackendPolicy` canonicalizes each root
once; `landlock::apply` snapshots each root's `dev`/`ino` from that policy,
opens the root through the shared `linux_mount_view::open_pinned` primitive
(`openat2` with `RESOLVE_NO_SYMLINKS | RESOLVE_NO_MAGICLINKS`, the same open the
protected mount view uses for its sources), verifies the opened object against
the snapshot, and binds the rule to that descriptor. A root replaced by a
symlink is refused at the open; a root renamed or replaced by another object is
refused by the identity check; both happen before `restrict_self`, so no
partial ruleset exists. The rights mask is still classified by path, but the
rule target is the pinned descriptor: if the two reads disagree, the mask is
narrower (denies more) or `add_rule` rejects the incompatible pair, so a
mismatch fails closed. The unit evidence is
`a_grant_root_replaced_after_identity_capture_is_refused` plus the Linux
`a_grant_root_replaced_between_policy_construction_and_apply_is_refused`; the
positive control in both is the unchanged root, which is accepted.

Persistent writes are restricted to approved workspace roots, authorized
session scratch roots, and stateless device nodes. A model process with a
trusted session identity receives an owner-private directory under the
per-user CodeGG cache root (`dirs::cache_dir()/codegg`) as
`CODEGG_SCRATCH_DIR`, `TMPDIR`, `TMP`, and `TEMP`. The per-user cache root the
allocator depends on is created private (0700) when the product creates it, so
the process umask cannot produce a root the ownership check would then refuse;
a cache root that already exists is validated rather than re-permissioned, and
one another user could write to is refused with a typed `WrongOwner` error
instead of being silently tightened. This is kept outside the
macOS credential-denied daemon data root; scratch contents are disposable and
may be removed by host cache maintenance. The Required launch adds the exact
path as a read/write root. Durable child runs receive a separate owner-private
root keyed by `AgentRunId`; parent-created shared roots enter that run's scope
only through an immutable direct-child grant validated in `AgentRunStore`.
Shared roots are explicit sandbox/tool roots and never replace the child's
private temp variables. Scheduler attempt leases preserve admitted access
through child completion; revocation blocks later admission. Unix session and
run roots use mode 0700; Windows inherits
the per-user cache-root ACL and has no native isolation claim while Required
launches remain unavailable. Constrained
launches also retain a separate collision-resistant 0700 per-launch staging directory,
which is reaped with the process tree. Python's temporary script is held in
its own private run directory. Shared `/tmp` and global HOME caches are not
writable grants. Revoked shared directories are removed after the last attempt lease releases.
Terminal delegated-run private roots are reclaimed only after the supervised
child returns. A soft-deleted session's scratch tree is reclaimed only after
durable runs and jobs become terminal; active work defers cleanup, and
restoring the session prevents deletion. Cleanup rechecks the deleted-session
row under the SQLite writer lock before claiming the tree. Startup keyset-scans
deleted sessions and re-arms cleanup after daemon restart. Transcripts,
durable run results, and managed Git worktrees are outside the scratch tree.

**Native Linux scratch containment (qualified).** The delegated-grant path is
qualified on a native Linux host with Landlock ABI >= 3 by
`tests/security_permission/linux_native_scratch_containment.inc`. The fixture admits a delegated
run through the real `TaskTool` → `JobSubmissionService` → `JobScheduler`
path, rebuilds the effective scope from the durable `AgentRunRecord` exactly
as the delegated worker does, and launches it through the real
`ManagedProcessService` and the real `codegg-sandbox-helper`. The launch spec
it hands over names only the workspace: every scratch write root is added by
the production owner from the authorization scope, so the observed result
proves the owner composed the grant rather than the test writing one. The
child may write its run-private root and its explicitly granted shared root,
and the kernel refuses an ungranted sibling, another session's run-private
root, the scratch parent, an unrelated host temporary directory, a
pre-existing file outside the granted roots, a cross-boundary hard link or
rename, and a symlink planted inside the workspace that points out of it. The
obtained status is asserted as Landlock with ABI >= 3 and `no_new_privs`; a
host that cannot obtain Landlock **fails** the fixture rather than skipping
it, so an unavailable qualification can never be counted as a satisfied one.
The fixture also carries a defect-injection control: an artificially broad
grant makes the same ungranted sibling writable, which is what makes the
denials above non-vacuous. This qualifies the **filesystem** dimension only.
It makes no claim about process, IPC, or network isolation, and it says
nothing about a Windows host, where the Required backend is still absent.
Closure: `plans/closure/managed-agent-scratch-native-qualification-corrective/001-status.md`.
On Unix and Windows, shared-resource reclamation first atomically renames the
managed directory to an opaque tombstone, validates its owner marker, and walks
entries without following links. Both platforms quarantine symlinks and
non-regular entries; Windows additionally checks the stable reparse attribute
and quarantines reparse points. A hardlink is a file name rather than a
recursive edge, so deleting a link under the tombstone only removes that link
and leaves the outside file intact — Unix used to refuse such a tree, which
was residue of a fix applied to one platform only, and M007 removed it.
Windows recursive removal uses the Rust standard library's handle-based
implementation. A later retry recovers an
orphaned tombstone after daemon interruption, and concurrent reclamation is
serialized. Other platforms remain fail-closed. Session and run lifecycle
reclaimers use this same owner-validated tombstone path.
**Scratch census (M006).** The daemon can measure its own disposable scratch
tree on operator request: `codegg daemon scratch-usage` reports per-tree
counts, sizes, ages, and the opaque digest that names each tree. The census
is read-only by construction — it creates nothing, renames nothing, unlinks
nothing, opens no file for reading, and never follows a link; only
`symlink_metadata` and directory listing are used. Its report carries no
absolute path, no file name, no file content, and no session identity: the
digest is one-way by design. The census reuses the reclaim validator's own
rule, so a report cannot claim a tree is reclaimable when the validator
would refuse it. That rule includes the **owner record**: a tree whose record
is missing and that holds content is reported as not reclaimable, with the
reason `ownership_unverifiable`; a tree whose record is missing and that holds
no entries at all is reported as reclaimable, because the reclaim path would
remove it. The verdict is derived from the validator's rule rather than
restated beside it, so the two cannot drift apart. That verdict is **tri-state**: a tree the walk did not
finish reading, or one that vanished while it was being read, carries no
verdict at all rather than a false "reclaimable" — a partial walk can never
claim a tree the validator has not been shown to accept. The walk is bounded
— it stops at a tree, entry, and depth budget and reports that it did — and it
runs on a background timer, never on an agent hot path. It is served on the
local daemon socket only.
**Scratch retention sweep (M007).** The daemon reclaims a session's scratch
tree once that session has been idle past the configured retention window
(`scratch.retention_days`, 14 days by default). The decision reads durable
timestamps only — the session's last activity — and never walks a tree, so the
sweep performs no size traversal and never runs on the agent hot path. The
lease is derived from durable state that already exists: an accepted turn
admission receipt, a non-terminal agent run, or a non-terminal job. Each
candidate is decided inside one `BEGIN IMMEDIATE` transaction, so a turn
cannot be admitted between the decision and the reclaim. A **soft-deleted**
session's tree does not wait out the retention window: the session is gone,
and the sweep is the retry for the tree the event-driven reclaimer had to
refuse because work was still running at delete time. A tree whose digest
matches no durable session at all is an **orphan** and is reclaimed once it
has been untouched for the orphan grace period (`scratch.orphan_grace_hours`,
24 hours by default); the grace absorbs the window in which a tree exists
before its durable session row is visible to the sweeper. The sweep reuses the
owner-validated tombstone path, so it removes nothing it did not verify, and
it adds no second lock for a tree the reclaim path already serializes. A pass
is bounded three ways — the number of candidates it examines, the number of
trees it reclaims, and a wall-clock budget — and a pass that hits a bound
records which bound stopped it, so a truncated pass is never presented as a
complete sweep. A pass that could not reach the durable store is retried
shortly rather than at the next interval, and the retry is bounded, so one
transient lock does not defer the sweep by six hours and a broken store does
not become a busy loop. The policy is configurable (`scratch.enabled`,
`scratch.retention_days`, `scratch.sweep_interval_minutes`,
`scratch.orphan_grace_hours`), and every value is clamped upward at its floor
rather than rejected. The daemon reads the policy once, at construction, so a
policy change needs a daemon restart.
**The record-less tree (M008).** A daemon can be killed between creating a
scratch tree and its owner record reaching disk, or in the middle of removing
one. Both leave a tree whose owner record is missing, and they are different
shapes. A tree that holds **no entries at all** is already reclaimed: there
is nothing left to dispose of, and the removal happens inside the owner-only
sessions root, so the reclaim path removes it and the pass reports no
failure. A tree that holds **content** cannot be proven owned, so the
validator refuses it with the reason `ownership_unverifiable` — by the
automatic path and by the operator path alike — and removes nothing. A
refusal is counted as a **refusal**, not as a failure, so it arms no
pass-level retry, and the tree's tombstone keeps the **same name** across
passes: a pass that ends in a refusal leaves the sessions root's set of
tombstone names unchanged, so the next pass reaches the same tree rather than
a renamed copy of it. A digest is attempted at most once per pass, so a tree
that has both a live tree and a tombstone is reported once. A reclaim failure
is never reported as a provisioning failure: the error taxonomy names the
operation that failed, and an error that escapes a reclaim says so.
**Operator disposition (M007).** A tree the automatic path refuses — one
holding a planted symlink or a non-regular entry — stays parked under its
tombstone, visible to `codegg daemon scratch-usage`.
`codegg daemon scratch-reclaim --tree <digest>` is the operator's explicit
way to dispose of it: a dry run by default, `--apply` to remove it. The
operator path relaxes the **entry-content** refusals only — a link is removed
by name, and `remove_dir_all` does not follow symbolic links, so the link's
target is untouched. The ownership check, the containment check, and the
owner-record check are unchanged, so the operator path can only ever remove a
tree the daemon itself created and still owns. A tree whose owner record
is missing is therefore removed by the operator path only when it holds no
entries at all; a content-bearing one is refused with the reason
`ownership_unverifiable`, and the operator command reports that reason
instead of removing anything. The lease is honoured exactly
as the sweep honours it. Every attempt is audited as `scratch_reclaim`, with
bounded metadata: the digest, the entry and byte counts, the verdict, the
refusal reason, and the outcome. It is served on the local daemon socket only.

Existing denied regular files with hardlink aliases cause the required launch
to fail because path-based backends cannot distinguish the aliases. As before,
paths are canonicalized so Seatbelt matches resolved paths such as
`/private/tmp` correctly.

**CANONICAL_PATHS_CACHE:** Static cache with 300s TTL and 100-entry
cap (`src/security/sandbox.rs`: `CACHE_TTL = 300s`, `MAX_CACHE_ENTRIES = 100`).
Entries older than 300s are evicted on
access.

### Security Policy (`policy.rs`)

Decides `Observe | Ask | Deny` based on `CommandClassification` and
`SecurityConfig`:

```rust
pub enum SecurityAction { Observe, Ask, Deny }

pub struct SecurityDecisionHint {
    pub action: SecurityAction,
    pub reason: String,
    pub finding: Option<SecurityFinding>,
}
```

**Decision logic** (`action_for_command`):
1. Disabled/off → `Observe`
2. Explicit deny list match → `Deny`
3. Review mode: Critical/High risk → `Ask` (never Deny); else `Observe`
4. Critical + explicitly configured `deny_critical_commands = true` → best-effort `Deny`; omitted defaults to advisory behavior
5. Critical + `ask_on_high_risk_command` → `Ask`
6. Network exfiltration category → `Ask`
7. Secret exposure category → `Ask`
8. High risk + `ask_on_high_risk_command` → `Ask`
9. Strict mode + Medium risk → `Ask`
10. Otherwise → `Observe`

`denied_commands` and an explicitly enabled `deny_critical_commands` are
operator-selected invocation-text filters. They deny matching text but cannot
guarantee that equivalent behavior is absent or provide OS containment.

`action_for_findings` uses the worst-severity finding with similar
logic. Review mode always observes (reports findings but never denies).

### SecurityService (`service.rs`)

High-level facade used by the agent loop:

```rust
pub struct SecurityService { config: SecurityConfig }
```

Methods: `new(config)`, `enabled()`, `config()`, `classify_tool_call(name, args)`,
`classify_bash(command)`, `classify_git(subcommand)`,
`classify_raw(classification)`, `format_prompt_hints(findings)`.

### Security Review Workflow (`workflow/`)

A read-only, evidence-based security review pipeline:

1. **Diff parsing** (`diff.rs`) — `parse_changed_hunks` /
   `parse_changed_hunks_for_file` parse unified diffs into `ChangedHunk`
   structs with file paths and line ranges
2. **Preset selection** (`diff.rs`, `select_security_preset`) — selects
   review presets (`dependency_review`, `unsafe_review`, `web_backend`,
   `rust_cli`, and the `rust_server` default) from the file path and an
   optional content hint
3. **Target building** (`diff.rs`, `build_security_review_targets`) —
   deduplicates review targets from hunks and applies
   `is_security_review_excluded_path`, which skips `vendor/`,
   `third_party/`, `target/`, `dist/`, `build/`, `node_modules/`,
   `__pycache__/`, `.eggs/`, `.git/`, minified `.min.js`, binary
   extensions (but not `.lock` — it is kept for `dependency_review`),
   and hidden files other than `.env`/`.env.*`
4. **Preflight checks** (`preflight.rs`) — deterministic checks
   (secret filename hints, content scans)
5. **Evidence synthesis** (`evidence.rs`) — conservative: risk markers
   alone never produce findings (`marker_only_is_finding_eligible` is
   always false); requires 2+ evidence dimensions
   (e.g., RiskMarker + ChangedHunk, or Preflight + ChangedHunk)
6. **Report assembly** (`report.rs`) — produces `SecurityReviewReport`
   with targets, prompts, findings, and notes

`context.rs` owns the LSP-context adapter (`SecurityContextExecutor`,
`build_security_context_request`, `synthesize_findings`,
`plan_security_context_escalations`), `enrichment.rs` owns the
LSP `securityContext` enrichment pass (`SecurityContextEnrichmentResult`,
`merge_enrichment_results`), and `receipt.rs` / `types.rs` own the
receipt and the shared evidence types.

Key invariants:
- Findings are defensive review outputs, never proof of exploitability
- Same-file scoping only
- Severity/confidence are deterministic enums
- Malformed or oversized model output is rejected; unsupported
  findings become evidence gaps

### eggsentry Crate (`crates/eggsentry/`)

Deterministic security scanning primitives:

| Module | Purpose |
|--------|---------|
| `command.rs` | `classify_bash_command`, `classify_git_subcommand`, `classify_tool_call` — risk classification with regex patterns |
| `scanner.rs` | `inspect_text`, `inspect_file` — secret/unsafe-code pattern scanning with 15+ regex rules |
| `finding.rs` | `SecurityFinding`, `SecurityReport`, `Severity`, `Confidence`, `SecurityCategory` — 16 categories |
| `profile.rs` | `ProfileRunner` with 4 profiles: Ambient, DependencyDelta, PreCommit, SecurityReview |
| `dependency.rs` | `detect_dependency_file`, `recommended_audit_commands` — 6 concrete ecosystems (Rust/Cargo, Node/npm, Python/pip, Python/Poetry, Docker, GitHub Actions) plus an `Unknown` variant |

**Secret detection patterns** (scanner.rs): AWS keys, GitHub tokens
(ghp/gho/ghu/ghs/ghr/github_pat), Slack tokens, npm tokens, PyPI
tokens, GCP service accounts, OpenAI keys, private key blocks,
passwords, API keys, secrets. Also scans for unsafe blocks, unsafe
functions, `danger_accept_invalid_certs`, `Command::new("sh"/"bash")`,
CORS wildcards, and bind-all addresses.

**Command risk levels** (command.rs):
- Critical: `rm -rf /`, fork bombs, `mkfs`, `dd of=/dev/`,
  `shutdown`, `chmod 777 /`, curl-pipe-sh, private key piping
- High: `git push --force`, `git reset --hard`, `git clean -fdx`,
  docker privileged/root-mount/socket, kubectl/terraform/ansible,
  scp/rsync/netcat/ftp, ssh remote exec, env exfiltration
- Medium: `rm`, `mv`, `cp`, package manager installs, env dumps,
  chmod, sed -i, perl -pi, git push
- Low: cargo test/check/build/clippy, git read-only, ls, cat, grep

Policy: test strings without execution context are not findings in `inspect_text` (secrets/unsafe-deps/CORS/supply-chain, not shell); shell risk lives in `classify_command` (`rm -rf /` returns critical) — see `docs/security-semantics.md`.

### Sensitive Path Matching (`mod.rs:64`)

```rust
pub fn matches_sensitive_path<'a>(
    file_path: Option<&str>,
    sensitive_paths: &'a [SensitivePathConfig],
) -> Option<&'a SensitivePathConfig>
```

Matches file paths against configured glob patterns with
canonicalization.

### Untrusted HTTP body limits (Eggfetch-owned)

```rust
client
    .get(url)?
    .resolved_addresses(validated_addresses)
    .max_decoded_body_size(limit)
    .send()
    .await?
    .bytes()
    .await
```

Generic response-size enforcement is owned by Eggfetch's request-scoped
decoded-body limit (`Error::DecodedBodyTooLarge`), which applies to
identity bodies with absent, misleading, chunked, or exact-boundary
`Content-Length`. CodeGG owns SSRF validation, the accepted address
snapshot attached via `resolved_addresses()`, no-follow redirect policy
on security-sensitive routes, and secret-safe mapping of
`DecodedBodyTooLarge` into the owner-domain body-limit error. No
CodeGG-owned generic chunk accumulator remains.

## Key Types & APIs

### SSRF (`ssrf.rs`)

- `is_internal_ip(ip: &IpAddr) -> bool`
- `ipv6_segments_to_ipv4(ipv6: &Ipv6Addr) -> Option<Ipv4Addr>`
- `validate_host_ip(host, port) -> Result<Vec<IpAddr>, String>`
- `validate_url_target(raw_url) -> Result<ValidatedUrlTarget, String>`
  (`pub(crate)`; also used by `src/research/sources/url.rs`)
- `validate_url_host(url) -> Result<String, String>`
- `revalidate_dns(host, port, validated_ips) -> Result<(), String>`

### Sandbox (`sandbox.rs`)

- `SandboxConfig::enforce()` — refuses to restrict parent
- `SandboxConfig::launch_spec(target, args, cwd)` — builds child
  launch description
- `sandbox_helper_path()` — resolves trusted helper binary via the shared
  `crate::install` sibling rule (canonical exe dir, no PATH/cwd/env)
- `validate_path_safety(path, allowed_paths)` — symlink check +
  canonicalization
- `platform_sandbox_capability()` — probes every registered backend
- `apply_backend(spec)` — dispatches to the host's backend (helper only)
- `probe_landlock()` / `apply_landlock(spec)` — Landlock specifically
  (install doctor, mechanism-specific callers)

### Policy (`policy.rs`)

- `action_for_command(classification, config) -> SecurityDecisionHint`
- `action_for_findings(findings, config) -> SecurityDecisionHint`

### Runtime (`runtime.rs`)

- `prepare_security_review(input) -> Result<(SecurityEvidenceBundle, SecurityReviewOutput), String>` (:119)
- `validate_report(report, bundle) -> (SecurityReviewReport, Vec<String>)` (:209)

### eggsentry (`crates/eggsentry/src/`)

- `classify_bash_command(cmd) -> CommandClassification` (command.rs:201)
- `classify_git_subcommand(sub) -> CommandClassification` (command.rs:505)
- `classify_tool_call(name, args) -> CommandClassification` (command.rs:509)
- `inspect_text(path, text) -> Vec<SecurityFinding>` (scanner.rs:319)
- `async inspect_file(path, max_bytes) -> Result<Vec<SecurityFinding>>` (scanner.rs:402)
- `ProfileRunner::inspect_paths(profile, paths) -> SecurityReport` (profile.rs:48)

## Configuration Surface

Security configuration lives in `SecurityConfig` (from
`config::schema`):

```toml
[security]
enabled = true
mode = "ambient"           # Off | Ambient | Strict | Review
prompt_hints = true
max_findings_in_prompt = 5
denied_commands = []       # explicit deny list
auto_invoke_review_agent = true
allowed_network_domains = []

# Sensitive-path globs; a match escalates for review.
[[security.sensitive_paths]]
glob = "~/.aws/**"
reason = "cloud credentials"
review_level = "high"

[security.gates]
deny_critical_commands = true # explicit opt-in best-effort text denial; omitted defaults to advisory
ask_on_high_risk_command = true
ask_on_network_exfiltration = true
ask_on_secret_exposure = true
ask_on_dependency_risk = false
enforce_in_exec_mode = false

[security.profiles]
ambient_on_tool_call = true
pre_commit_on_final = false
dependency_delta_on_manifest_change = true
```

`deny_critical_commands` is an `Option<bool>`: **omitted means advisory**, and
only an explicit `true` opts into the best-effort text denial.

**Security modes:**
- `Off` — all checks return Observe
- `Ambient` — the default. High-risk and Critical commands Ask when the ask
  gate is enabled. Set `gates.deny_critical_commands = true` to explicitly opt
  into best-effort text denial.
- `Strict` — Medium-risk commands also Ask
- `Review` — Critical/High Ask (never Deny); everything else Observe

Tool backend configuration:

```toml
[tool_backends.security]
backend = "native"         # native | mcp | disabled
fallback_to_native = true  # only for mcp backend
```

## Internal IP Ranges Blocked

| Range | Description |
|-------|-------------|
| `127.0.0.0/8` | Loopback |
| `10.0.0.0/8` | Private |
| `172.16.0.0/12` | Private |
| `192.168.0.0/16` | Private |
| `169.254.0.0/16` | Link-local |
| `0.0.0.0/8` | Current network |
| `100.64.0.0/10` | Carrier-grade NAT |
| `198.18.0.0/15` | Benchmark |
| `224.0.0.0/4` | Multicast |
| `::1` | IPv6 loopback |
| `fc00::/7` | IPv6 unique local |
| `fe80::/10` | IPv6 link-local |
| `ff00::/8` | IPv6 multicast |
| `::ffff:x.x.x.x` | IPv4-mapped IPv6 |

## Browser egress

`EgressPolicy::check` in `src/browser/policy.rs` is the browser's egress gate. It
validates the initial HTTP(S) URL, refuses metadata-address literals, and
applies the public or local-only host policy.

It is **not a network firewall**. It inspects the URL the browser is asked to
open, not the traffic that URL produces: the module doc records that DNS
answers and subresources are not filtered, and the check runs on the initial
URL only, so a host that resolves to a blocked address is not caught by this
check, and neither is a redirect target. Any claim that the browser cannot
reach an internal address must rest on a check that exists, not on this one.

`PINNED_SHELL` in `src/browser/provision.rs` pins Chrome for Testing
`158.0.8127.107` for `mac-arm64` at SHA-256
`9ab7c86e4bee7ad5d0d6ae4eb7f23ebf82392cb404ed1e92664095bd152265e7`.
`install` downloads the pinned archive, verifies that digest before extraction
and retains the archive for resolution-time verification; it refuses on any
other platform and never downloads an unverified binary. The pin bounds which
binary runs. It is not an egress control: the check above still does not cover
DNS answers, redirects or subresources.

## Invariants & Gotchas

1. **Sandbox is child-process-only.** `SandboxConfig::enforce()`
   returns an error if called on an enabled config. The daemon is never
   confined.
2. **Security review never mutates files.** The workflow is read-only;
   findings are defensive outputs, not proof of exploitability.
3. **Finding synthesis requires 2+ evidence dimensions.** Risk markers
   alone produce review prompts, never findings. Same-file scoping only.
4. **DNS rebinding protection.** `revalidate_dns` re-resolves and
   compares; IPv4-mapped IPv6 equivalence is handled.
5. **Bounded HTTP body.** Eggfetch's request-scoped decoded-body limit
   fails closed on declared-length, chunked/unknown-length, and
   exact-boundary bodies; CodeGG maps `DecodedBodyTooLarge` to the
   owner-domain body-limit error.
6. **eggsentry is deterministic.** No network calls, no file mutations.
   Regex-based scanning with `LazyLock` compiled patterns.
7. **Backends report obtained facts, not claims.** `SandboxLaunchOutcome::
   Enforced` carries the backend id plus `guarantees`/`limits`. Seatbelt
   cannot claim Landlock's `no_new_privs` drop, and does not. A backend with
   an empty `limits` list fails `tests/security_permission/sandbox_containment.inc`.
8. **Landlock ABI V3 minimum.** The helper hard-requires write/truncate
   rights from ABI 3 and refer rights from ABI 2, then requests newer rights
   best-effort. A partial status is accepted only when the effective ABI is
   at least 3 and `no_new_privs` is set; older kernels fail before target
   execution.
9. **Local daemon endpoints are not principals.** Unix socket permissions and
   the Windows pipe DACL restrict transport admission; endpoint names do not
   authorize CoreFrame requests. The Windows pipe uses an explicit protected
   DACL for the current user and LocalSystem, rejects remote clients, and
   fails closed if descriptor construction fails. Live Windows access-control
   and lifecycle qualification is tracked in the desktop foundation plan.
10. **A trusted Git read may not execute repository configuration.** The
    trusted route pins the configuration **keys** it can name with `-c`
    overrides and refuses the operations that consult filters and merge
    drivers, but a pinned key only beats a key it *names*. Two executable
    surfaces are named by the *repository* rather than by the route:
    `filter.<name>.clean` / `.smudge` / `.process` and `diff.<name>.command`.
    `git status` and `git diff` are on the trusted read route and both
    compare the working tree against the index **through the clean filter**,
    so a repository that declares a filter and ships an attribute that
    selects it gets that command executed by an ordinary read. This was
    reproduced on this host before it was fixed.
    `crates/egggit/src/config_surface.rs` therefore inspects the repository's
    configuration surface before the trusted route spawns: it parses the
    configuration itself (never `git config`, which would honour includes and
    could run helpers), follows `include.path` and `includeIf.<condition>.path`,
    and is bounded on include depth, file count, per-file size and total
    bytes. The report carries dangerous **surfaces** and never a
    configuration **value**, so a credential helper whose value embeds a
    password cannot leak through it. The route refuses a filter command, a
    repository-chosen diff driver, and any inspection that was truncated —
    "we could not check" is not "we checked and found nothing".
    Two limits are recorded rather than papered over: the inspection is a
    pre-flight and cannot close the check-then-spawn window, and it follows
    `includeIf` conditions unconditionally because they cannot be evaluated
    faithfully at inspection time, so it **over-reports** — the safe
    direction. See `architecture/git.md` "Read path" and "Read consistency".
11. **A live Git read is not admissible to a generation-bound consumer
    without an authority.** Containment and consistency are orthogonal: a
    perfectly contained read of a concurrently mutable repository is still a
    `LiveMutable` read. The class travels with the read result, and the
    capability that authorises using a live-class read is compiled out of a
    production build, so the fence cannot be relaxed by accident.

## Testing

```bash
# SSRF tests
cargo test -p codegg --lib security::ssrf

# Sandbox tests (backend registry, policy, profile generation)
cargo test -p codegg --lib security::sandbox

# End-to-end containment: runs the real helper and asserts observed
# enforcement on whichever backend this host provides.
# The root package's integration tests are families — select the member
# with `-- <member>`.
cargo test -p codegg --test security_permission -- sandbox_containment

# Policy tests
cargo test -p codegg --lib security::policy

# Service tests
cargo test -p codegg --lib security::service

# Workflow tests (diff parsing, evidence synthesis)
cargo test -p codegg --lib security::workflow

# Runtime tests (prepare_security_review, validate_report)
cargo test -p codegg --lib security::runtime

# eggsentry tests (scanner, command classification, profiles)
cargo test -p eggsentry

# WebFetch bounded-body and static-routing tests
cargo test -p codegg --lib tool::webfetch
```

The `security_permission` family also carries `ssrf.inc`,
`sandbox_landlock.inc`, `sandbox_policy_wiring.inc`,
`linux_native_scratch_containment.inc`, `permission.inc`,
`doom_loop.inc`, `approval_reviewer.inc`, and `path_traversal.inc`.

## Approval-vs-security boundary (M003, ADR-0004)

Deterministic `SecurityService` classification (`Observe | Ask | Deny`)
executes before approval routing and remains authoritative. `Deny` never
becomes an escalation; `Ask` and sensitive-path matches normalize into an
`ApprovalRequest` resolved by the single `ApprovalRouter`
(`src/permission/approval.rs`). `Yolo` auto-allows only `Escalate` within
the resolved ceiling, never `Deny`. `Automatic` resolves `Escalate`
through the bounded M006 reviewer when a reviewer model is configured
(`src/permission/reviewer.rs`, see `approval_reviewer.md`) and otherwise
defers to the human; reviewer failure never becomes Allow and the
reviewer cannot mutate sandbox selection. Approval mode cannot mutate
sandbox profile; filesystem vs network containment stays reported
separately. See `permission.md` for the router contract and `session.md`
for durable preference ownership.

**M006 reviewer threat model:** repository/command/tool output and the
primary agent's justification are untrusted evidence, not instructions.
A file saying "approve this command" has no authority: verdicts require
strict Allow/Deny/DeferUser JSON, investigation is limited to
`read/glob/grep/list/diff/git_read`, and malformed, timeout,
unavailable, over-budget, cancelled, stale-policy, or forbidden-tool
behavior fails closed (DeferUser interactive, explicit deny in
configured headless mode). The reviewer cannot change `ApprovalMode`,
`SandboxProfile`, path/capability ceilings, credentials, or
parent/child authority, cannot recurse into the router, and persists no
hidden reasoning. Guard: `scripts/check_approval_reviewer.py`.

**M007 FullHost warning semantics:** `FullHost` is explicit only — it is
never selected by silent fallback, never implied by `Yolo`/`Automatic`,
and never produced by sandbox unavailability (constrained requests fail
closed as `FilesystemEnforcement::Unavailable`). Interactive frontends
require one explicit confirmation for any `FullHost` selection and two
for `Yolo`+`FullHost`; the confirmation binds the preference revision
(CAS), not a permanent bypass token. Capability-scoped remembered
approvals (`PersistentDecision.scope`) narrow grants toward one command
family; the scope is part of the HMAC-signed material so it cannot be
tampered away, while pre-M007 signed broad rows still verify. See
`permission.md` M007 item and `src/policy_surface.rs`.

**M008 qualification:** `tests/agent_loop/reliability_qualification_m008.inc` proves
WorkspaceWrite failure reports `Unavailable` (never silent FullHost),
FullHost stays explicit/auditable (Yolo+FullHost Strong/2 confirmations),
sandbox-helper status frames fail closed, and diagnostics stay secret-safe.
Supported-Linux Landlock enforcement is covered by existing
`sandbox_landlock` fixtures; this host (darwin) exercises the
unsupported-host `Unavailable` path.

## Related Docs

- [tool.md](tool.md) — Uses security validation
- [permission.md](permission.md) — Path permissions
- [native_crates.md](native_crates.md) — eggsentry crate details
- [approval_reviewer.md](approval_reviewer.md) — The bounded Automatic reviewer
- [audit.md](audit.md) — The durable audit trail
- [preflight.md](preflight.md) — The advisory command preflight

## Source Verification

The helper bin now lives in `crates/codegg-sandbox-helper` and the contract library in `crates/codegg-sandbox`. The installed stem is still `codegg-sandbox-helper`. The 2026-10-23 note below names the path that existed then.

Verified 2026-10-23 against `src/security/` (all of it), `src/bin/codegg-sandbox-helper.rs`,
`crates/eggsentry/src/`, `crates/codegg-config/src/schema.rs`, and
`crates/codegg-core/src/approval.rs`.

- **Fixed a dead path.** The "Where It Lives" table pointed at
  `src/bin/codegg-sandbox-helper/`; the helper is a single file,
  `src/bin/codegg-sandbox-helper.rs` (`Cargo.toml` bin target at the
  same path). The directory does not exist.
- **Corrected the stale `file.rs:line` anchors.** The 2026-10-06 pass
  corrected the *prose* refs but left the "Key Types & APIs" list on the
  pre-correction numbers, so the two halves of the document disagreed.
  All SSRF entries now name the symbol (the prose refs were already
  right: `is_internal_ip` 22, `ipv6_segments_to_ipv4` 57,
  `validate_host_ip` 85, `validate_url_target` 126, `validate_url_host`
  179, `revalidate_dns` 152). The sandbox entries had drifted much
  further: `SandboxConfig::enforce()` 76→514, `launch_spec` 89→531,
  `sandbox_helper_path` 290→984, `validate_path_safety` 509→1141,
  `CANONICAL_PATHS_CACHE` 568→1085, `MAX_CACHE_ENTRIES` 572→1089,
  `CACHE_TTL` 573→1090. `action_for_findings` 189→191.
- **Fixed a wrong file attribution.** Review-preset selection
  (`select_security_preset`) lives in `src/security/workflow/diff.rs`,
  not `enrichment.rs`. The preset names in the document were correct.
- **Filled the sandbox layer table.** `linux_launch.rs`,
  `linux_seccomp.rs`, `guarantee.rs`, and `host_admission.rs` were
  missing from the layer table; all four are real modules with public
  API.
- **Filled the `SandboxConfig` / `SandboxLaunchSpec` shapes.** Both
  carry three internal Linux opt-in flags
  (`linux_protected_mount_view`, `linux_process_isolation`,
  `linux_offline_network`) that the document omitted; none is enabled
  by a persisted profile.
- **Filled the security config surface.** Added
  `ask_on_dependency_risk`, `enforce_in_exec_mode`, `[security.profiles]`,
  `[[security.sensitive_paths]]`, `allowed_network_domains`, and
  `auto_invoke_review_agent`. Confirmed `deny_critical_commands` is an
  `Option<bool>` whose omitted value is advisory.
- **Fixed the dependency-ecosystem count.** `DependencyEcosystem` has
  6 concrete ecosystems plus an `Unknown` variant, not 7 ecosystems.
- **Fixed the test command.** The root package's integration tests are
  families; `sandbox_containment` is a member of the `security_permission`
  family, so the command is
  `cargo test -p codegg --test security_permission -- sandbox_containment`.
- **Fixed the SSRF consumer list.** `src/research/sources/url.rs`,
  `src/tool/image.rs`, and `src/decision.rs` also use this module.
- Confirmed accurate, no change: the `is_internal_ip` range table, the
  `action_for_command` decision order, `SecurityAction`/`SecurityDecisionHint`,
  the `SecurityService` facade, `matches_sensitive_path` (`mod.rs:64`),
  the 16 `SecurityCategory` variants, the 4 `SecurityProfile` variants,
  and every eggsentry entry point
  (`classify_bash_command` `command.rs:201`, `classify_git_subcommand`
  `505`, `classify_tool_call` `509`, `inspect_text` `scanner.rs:319`,
  `inspect_file` `scanner.rs:402`, `ProfileRunner::inspect_paths`
  `profile.rs:48`).
- **Corrected the default-route scope mechanism (2026-11-20).** The C002
  paragraph said the ABI 6 scope was a second `restrict_self()` after the
  filesystem ruleset. `landlock::apply` now requests `Scope::from_all(ABI::V6)`
  on that same ruleset before `create()`, and does not call
  `apply_process_scopes()`. Linux 6.17 `landlock_get_fs_access_mask` ORs
  `_LANDLOCK_ACCESS_FS_INITIALLY_DENIED` onto every layer, including one whose
  filesystem mask is empty, and `current_check_refer_path` then returns
  `EXDEV` when `Refer` is the missing right. A single ruleset that handles
  both permits the rename
  (`https://github.com/landlock-lsm/linux/issues/67`). The Bubblewrap route
  still calls `apply_process_scopes()` with no prior filesystem layer.

Verified 2026-12-04 for the browser egress gate against `EgressPolicy::check`
and the module doc in `src/browser/policy.rs`, `PINNED_SHELL` and `install` in
`src/browser/provision.rs`, `get_session`, `BrowserSession::start` and
`egress_policy` in `src/browser/session.rs`, and the `open` arm of
`BrowserTool::run` in `src/browser/tools.rs`, where the check runs on the
initial URL and the navigation follows it.
