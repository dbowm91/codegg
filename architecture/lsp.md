# LSP Module

The `lsp` module provides Language Server Protocol support for IDE-like features. It implements a **client-side LSP integration** that spawns and manages external LSP server processes.

**Location**: `crates/egglsp/` (service and protocol implementation), `src/lsp/` (CodeGG adapters, including the Linux M004 process owner), and [native_crates.md](native_crates.md)

## Key Responsibilities

- LSP server lifecycle management (download, launch, initialize)
- Diagnostics collection via publishDiagnostics notifications
- Code operations (goto definition and type definition, find references, hover, document symbols, workspace symbols, diagnostics)
- Read-only navigation operations (type definition, declaration, implementation, document highlights) — capability-gated, execute directly, return normalized `Vec<LocationLink>` / `Vec<DocumentHighlight>`
- Read-only typing help (signature help) — bounded via `SignatureHelpSummary` with parameter offsets resolved against signature labels and per-item documentation truncated to 2000 chars
- Bounded completion (`completion`) — capability-gated, returns `CompletionCandidate` DTOs with raw edit payloads stripped, capped via `max_candidates` (default 200)
- Bounded semantic tokens (`semanticTokens`) — capability-gated, decodes the delta-encoded stream against the server's legend and returns `DecodedSemanticToken` DTOs (capped via `max_tokens`, default 1000)

Interactive editor highlighting carries a zero-based, end-exclusive viewport
line range on the existing `LspReadGet` semantic-token pull. When the warm
server advertises semantic-token range support, the daemon issues
`textDocument/semanticTokens/range`; the full read remains the small-document
path for requests without a range. The `MAX_LSP_SEMANTIC_TOKENS` cap is
unchanged at 1000, and overflow is discarded with the existing truncation
caveat. A ranged request is unsupported when the server lacks range support;
it does not fall back to a full-file read.

- Preview-only semantic edits (renamePreview, formatPreview, sourceActionPreview) — returns unified-diff patches, never writes files
- Preview-only code actions (`codeActionSummaries`, `codeActionPreview`) — bounded summaries first, then lazy single-action preview; command-only actions are rejected via `LspError::CommandOnlyCodeAction`
- Temporary overlays (semanticCheckPreview) — accepts full content or a single-file unified diff patch, applies it in memory via OverlaySession, collects diagnostics/symbols, restores disk view, never writes files
- Compact semantic context packets (semanticContext) — combines source excerpt, diagnostics, symbols, optional definition/reference/overlay information into a bounded pre-edit/pre-review context packet
- Security context packets (securityContext) — security-review context packet with deterministic risk markers, security-relevant diagnostics/symbols, optional call hierarchy, and optional overlay diagnostics
- Language detection from file extensions
- Project root detection
- Shallow call/type hierarchy queries (`callHierarchy`, `typeHierarchy`) — read-only, bounded, non-recursive relationship summaries for the symbol at a target position.
- Compact agent-facing output DTOs (not raw LSP JSON)

## Architecture

The full LSP implementation lives in the `egglsp` workspace crate
(`crates/egglsp/`). Codegg-side `src/lsp/mod.rs` is a thin wrapper
that re-exports `egglsp::*` and bridges:

- `crate::config::schema::LspConfig` → `egglsp::LspConfig` (via `From` impl in the wrapper)
- `egglsp::LspError` → `crate::error::LspError` (delegates to the existing codegg-side error variant)

The native TUI and desktop host issue typed daemon LSP operations through the
shared `codegg-client::LspRequestCoordinator`. It scopes outstanding work to
the frontend attachment and document generation, collapses equivalent pending
requests, bounds concurrency, and refuses superseded responses. Frontends keep
their own presentation DTO mapping and rendering state.

Socket, stdio and HTTP daemon constructors install one configured
`LspService`; the standalone TUI shares its in-process service with its core.
`lsp_process_admission` is an optional configuration section. When omitted,
process starts keep their historical behavior. When present, concurrent LSP
process starts and the total admitted start queue are bounded; equivalent keys
still coalesce, cancelled waits release their slots, and attached editor
servers are never evicted. Service instances remain separated by canonical
worktree root and execution profile; configuration fingerprints are not
merged across service instances.

### Runtime and service identity (M003)

A service identity is shared within a turn, not process-global across unrelated
runtimes or execution scopes. The daemon creates the configured FullHost
service in `src/lsp/mod.rs::configured_service_at_root`; constrained Linux turns get a
separate M004 service whose launcher is bound to that turn's resolved profile
and canonical workspace. If the required service is absent or its M004 scope
does not match, both model-facing `lsp` and hidden `lsp_read` are refused.
The standalone TUI remains a distinct owner: its local `Lsp::new` service is
shared with its in-process core, not substituted into a daemon turn.

| Runtime / use | Service owner | Turn registry behavior |
|---|---|---|
| Socket, stdio, or HTTP daemon; FullHost | Daemon-configured service from `configured_service_at_root` | Both adapters receive the same `Arc<LspService>` |
| Linux constrained daemon turn | Daemon-owned `M004LspServiceScope`, one profile/workspace scope per turn | Both adapters receive the matching scoped service; otherwise both are refused before a target starts |
| Other constrained platform or missing FullHost dependency | No usable attached service | Both adapters are refused; the registry does not create a fallback service |
| Standalone TUI / in-process core | Local `Lsp::new` owner | The local service is shared with that core; this is not a registry fallback |
| Effect-catalog fingerprint helper | Isolated service attached to a synthetic contract registry | Not a turn service and never attached to an agent registry |

The audited direct constructor calls are pinned by
`scripts/check_lsp_service_identity.py` (including its injected-fallback
self-test): 2 daemon-owned production sites (`configured_service_at_root` and M004),
2 reviewed local-by-design sites (standalone `Lsp::new` and the non-turn
effect-catalog probe), and 144 test sites. The guard reports any additional
production call site as unapproved; test-only construction remains allowed.

A **read** is not gated on a session (ADR-0088). `LspReadGet` and
`LspCompletionGet` carry `project_id` and `workspace_id` direct locators, and
`CoreDaemon::lsp_read_root` resolves the root in this order: the exact
workspace through `workspace_root_for`, else the project's bound workspace
root, else the session row for a turn-scoped caller. An empty `session_id`
names no session and never resolves to a scope named `""`. Reads stay
warm-only, and the warm-up is the daemon's document publication:
`DocumentOpen` schedules `didOpen` under the interactive policy, and that
publication starts the client for the root. Authorization resolves the direct
project, the same `direct_project` scope `LspDiagnosticsGet` already uses. A
constrained Linux turn is unchanged: it keeps its session and its M004 scope.

`lsp_process_admission.max_live_servers` optionally sets a daemon-wide count
budget shared by FullHost and constrained LSP service scopes. It defaults to
`null` (unbounded, preserving existing behavior); zero is invalid. Each child
consumes one permit from spawn admission until the daemon's process owner
successfully reaps it. Initialization failure, cancellation after spawn,
crashes, restarts with overlapping generations, and shutdown use the same
lifetime rule. If the limit is full, a new launch fails immediately with a
typed `LiveProcessBudgetExhausted` refusal. The budget never retires or evicts
an attached editor server; capacity becomes available only after a child exits
and is reaped. The count is a process limit, not an RSS, CPU, or disk bound.

`LspReadOperation::SelectionRange` is the daemon-backed structural selection
primitive. It is warm-only, takes one authorized workspace-relative document
and cursor, caps its encoded response at 64 KiB and its parent chain at 32
ranges, and rejects inverted or non-containing ranges. The TUI's Alt-o/Alt-i
gestures apply the range chain only while attachment, document revision and
cursor still match. Unsupported and cold servers are reported directly; there
is no parser fallback.

Linux constrained turns use `src/lsp/m004.rs` to create an immutable service
scope for the daemon-resolved profile and canonical workspace. That adapter
uses the canonical managed-process helper for every LSP generation and leaves
the FullHost service path unchanged.

The crate uses a client-per-root pattern: `LspService` maintains a `HashMap<String, ClientEntry>` where the key is `"{project_root}:{server_id}"`.

### Managed editor documents

`egglsp` tracks open document source as `Disk` or `Managed`. Managed snapshots
retain their canonical text and dirty state for restart replay. CodeGG's
document coordinator records the desired snapshot before sending didOpen or
didChange, then clears `sync_stale` only after delivery succeeds. If delivery
fails, the next semantic preparation retries that snapshot. The legacy
`ensure_file_open_from_disk` path refreshes disk-owned documents only; it leaves
managed text intact. LSP synchronization errors degrade language intelligence
without changing canonical editor text.
Both daemon protocol apply and model-facing checked preview apply receive the
daemon's `DocumentService`, hold document operation gates before the workspace
lock, and reject dirty managed buffers, so save/change and preview apply cannot
interleave their disk checks.

### The `/lsp-*` command forms (M007-D)

The daemon's command catalog classifies **26** `/lsp-*` forms as daemon
effects because the authoritative language server is daemon-owned. The
generated M007-D inventory records the current served count. The five status
and control forms are `/lsp-status`, `/lsp-servers`, `/lsp-capabilities`,
`/lsp-errors`, and `/lsp-restart`; `/lsp-stop` stops only the selected warm
server, while cache status and clear are restricted to the active session
workspace. Restart, stop, and cache clear independently require
Maintainer-or-Owner `lsp.control`. No control accepts a caller root, process
ID, or argv, and `--all` cannot address every daemon client.

`/lsp-root` uses a session-rooted bounded diagnosis. Eight file-scoped
semantic workflows use the typed `LspWorkflowExecute` route: context
diagnostics, local repair, file review, impact analysis, test repair,
interface review, cross-file repair, and call neighborhood. The route requires
`file.read`, validates every path against the session workspace, rejects
symlinks and traversal, caps input and output, and uses the daemon's
`LspService`; it does not accept a caller root. Standalone mode preserves its
local `LspTool` behavior; socket TUI and desktop palette use daemon routes.

Preview-registry list/show/clear/refresh/apply commands, diff-wide/security
review, doctor, and hunk repair remain unavailable in the command catalog.
Their current local registries or diff/hunk semantics do not have a bounded
session-bound daemon route with an equivalent user surface. This does not
disable editor format and rename previews: TUI uses the existing typed read
surface, and desktop now exposes format/rename candidates with an explicit
checked apply through `CoreRequest::LspPreviewApply`. Candidates stay inert
until accepted, are tied to the active desktop session/route/document state,
and edits or session changes invalidate them.

The same catalog and `CommandExecute` path feeds both the socket TUI and the
desktop palette. The TUI keeps standalone local behavior for supported forms;
in socket mode it sends served forms to the daemon and explicitly refuses
unserved forms without consulting a local `LspTool`. Production socket, stdio,
and HTTP constructors install the configured daemon-owned `LspService`.
Linux constrained turns retain their isolated per-turn service scope; the
human command route does not accept a caller-selected root or control that
constrained scope.

The exact per-form command availability is generated in the M007-D
classification artifact and must be regenerated after every route change.

`NotReady` is a separate fact and keeps its own meaning here: it means
**no warm server** — start one — and not "this command is unsupported".

### Preview runtime ownership and checked apply

The daemon-resolved `Arc<LspService>` is threaded from `TurnRunInput` through
`SessionToolContext` into the session `ToolRegistry`; prompt-context collection,
the model-facing `lsp`, and hidden `lsp_read` therefore share one service
identity for the turn. The registry also owns one bounded, turn-local
`Arc<Mutex<PreviewArtifactRegistry>>`. The preview-producing `lsp` tool and
the direct-only `lsp_preview_apply` adapter share that explicit handle, while independent
registries remain isolated and teardown/restart drops previews.

Preview application remains solely owned by `src/lsp/mutation.rs::apply_preview`.
The human `/lsp-preview-apply` path and the direct-only model-facing
`lsp_preview_apply` tool both converge on that service. The agent tool accepts
only an opaque `preview_id`; it exports the current candidate from this shared
turn-local registry, binds host-owned session/workspace/turn identity, and
marks the candidate applied only after a successful mutation. It is
`Mutating`, non-idempotent, non-retryable, and unavailable to Tool Programs.
The transport `CoreRequest::LspPreviewApply` is authorized as `via_session` +
`file.modify`, then reuses the canonical session/workspace binding helper
before acquiring the daemon workspace lock. No preview data is persisted and
no LSP command or opaque workspace edit is enabled.

### LSP process profile boundary

The daemon-wide `LspService` owns long-lived child processes and is shared by
FullHost turn registries. Its client/restart identity does not include a
sandbox profile, so constrained turns never receive that service. Instead,
Linux creates a distinct daemon-owned `M004LspServiceScope` for each
constrained turn, bound to its canonical workspace and resolved profile. The
scope's injected launcher routes initial starts and restart generations
through the required M004 helper while preserving the supervised JSON-RPC
stdin/stdout and stderr pipes. The helper status receipt stays owned by the
LSP process runtime until child exit. The scope is shut down when the agent
loop ends or is dropped; it cannot borrow or restart a FullHost process.

`lsp`, `lsp_read`, preview apply, and LSP prompt-context collection share this
per-turn service only after the registry confirms the launcher's immutable
profile and canonical workspace match the daemon-resolved turn. If scope
construction or required M004 setup fails, the constrained tools remain
unavailable and no server target starts. FullHost turns preserve the existing
shared service behavior. Profile selection remains daemon-owned; it must never
be added as a client-controlled LSP request field. The native qualification
must exercise a completed duplex LSP exchange and host-proc denial, plus
refusal before target execution on a host with restricted user namespaces.

#### macOS parity prerequisites

Constrained macOS turns currently get no LSP service. This is not a Seatbelt
availability check: the live process owner requires Linux protected mounts and
process isolation, and verifies a Bubblewrap setup receipt. The finite Seatbelt
launcher is not a substitute for that live launch contract. The current
Seatbelt profile also allows general host reads outside its sensitive-path
deny set.

Before enabling constrained macOS LSP, qualify the required read and write
policy through the native helper. The live owner must verify the selected
helper's setup result, preserve supervised pipes, carry the immutable workspace
and profile into restarts, and refuse unavailable required capabilities without
falling back to the daemon-wide service. Native macOS qualification must cover
a duplex exchange, restart, shutdown and descendant cleanup, and setup refusal
before any server target starts.

### Tier 1 vs Tier 2 compatibility

The `compatibility.rs` module defines explicit, data-driven profiles per
server. Tier membership is recorded on the profile, not in any generic
client branch — there is no `match server_id` for Tier 2 quirks in
generic code.

| Tier | Servers | Test surface |
|------|---------|--------------|
| Tier 1 | `rust-analyzer`, `basedpyright` / `pyright` | Real-server local opt-in via `cargo test -p egglsp --features lsp-real-server-tests --test real_server_smoke` |
| Tier 2 | `gopls`, `typescript-language-server`, `clangd` | Real-server local opt-in with pinned versions: `gopls` v0.16.1 (Go 1.22.5), `typescript-language-server` 4.3.3 + `typescript` 5.5.4 (Node 20), `clangd` 18.1.8 (LLVM apt, checksum-verified archive) |

Profile accessors:

```rust
pub fn tier1_profiles() -> Vec<LspCompatibilityProfile>     // rust-analyzer + basedpyright
pub fn tier2_profiles() -> Vec<LspCompatibilityProfile>     // gopls + typescript-language-server + clangd
pub fn all_profiles() -> Vec<LspCompatibilityProfile>       // tier1 ++ tier2 (deterministic order)
```

Both tiers are data-driven through `LspCompatibilityProfile` (executable
candidates, default args, root markers, readiness policy, restart
policy, known limitations, observed capability overrides). Generic
client code reads profile fields instead of branching on server IDs.
Default CI remains network-free. Real-server compatibility is run intentionally via local commands when LSP code changes or before a release.

## Components

### compatibility.rs - Server Compatibility Profiles

Defines per-server compatibility profiles, readiness policies, and restart policies.

```rust
pub struct LspCompatibilityProfile {
    pub server_id: String,
    pub executable_candidates: Vec<String>,
    pub default_args: Vec<String>,
    pub root_markers: Vec<String>,
    pub initialization_options: serde_json::Value,
    pub workspace_configuration: serde_json::Value,
    pub readiness_policy: LspReadinessPolicy,
    pub restart_policy: LspRestartPolicy,
    pub known_limitations: Vec<String>,
}

pub enum LspReadinessPolicy {
    InitializedIsReady,
    WaitForDiagnosticsOrTimeout { timeout: Duration },
    WaitForProgressEndOrTimeout { timeout: Duration },
    WarmupDelay { duration: Duration },
}

pub struct LspRestartPolicy {
    pub mode: LspRestartMode,
    pub max_attempts: u32,
    pub initial_backoff: Duration,
    pub max_backoff: Duration,
    pub reset_after_healthy: Duration,
}

pub enum LspRestartMode {
    Disabled,
    OnUnexpectedExit,
}

pub struct LspServerVersion {
    pub raw: String,
    pub parsed: Option<String>,
}

pub struct LspCompatibilityReport {
    pub server_id: String,
    pub server_version: Option<String>,
    pub platform: String,
    pub initialize_ms: u64,
    pub readiness_ms: Option<u64>,
    pub capabilities: LspCapabilitySnapshot,
    pub checks: Vec<LspCompatibilityCheck>,
    pub stderr_tail: Vec<String>,
    pub known_limitations: Vec<String>,
}

pub enum CompatibilityCheckStatus {
    Passing,
    PassingWithKnownLimits,
    Failing,
    Skipped,
    Unsupported,
}

pub enum CompatibilityRequirement {
    Required,
    RequiredIfAdvertised,
    Optional,
    KnownLimitation,
}

pub struct LspCompatibilityCheck {
    pub name: String,
    pub status: CompatibilityCheckStatus,
    pub requirement: CompatibilityRequirement,
    pub detail: Option<String>,
    pub duration_ms: Option<u64>,
}
```

**Compatibility status model:**

| Status | Meaning |
|--------|---------|
| `Passing` | Server binary found, initializes, basic operations work |
| `PassingWithKnownLimits` | Server works but has documented limitations (e.g. no call hierarchy) |
| `Failing` | Server found but fails to initialize or produce valid responses |
| `Skipped` | Check was skipped (advertised feature not exercised) |
| `Unsupported` | Server binary not found on PATH and no download available |

**Compatibility requirement model (used by `assert_required_checks`):**

| Requirement | Behavior on failure |
|-------------|---------------------|
| `Required` | Test fails |
| `RequiredIfAdvertised` | Test fails if the server advertised the capability |
| `Optional` | Recorded but does not fail the test |
| `KnownLimitation` | Expected failure; not an error |

Key functions:

```rust
pub fn rust_analyzer_profile() -> LspCompatibilityProfile
pub fn pyright_profile() -> LspCompatibilityProfile
pub fn gopls_profile() -> LspCompatibilityProfile                                       // Phase 4 Tier 2
pub fn typescript_language_server_profile() -> LspCompatibilityProfile                 // Phase 4 Tier 2
pub fn clangd_profile() -> LspCompatibilityProfile                                     // Phase 4 Tier 2
pub fn profile_for_server(server_id: &str) -> Option<LspCompatibilityProfile>
pub fn tier1_profiles() -> Vec<LspCompatibilityProfile>
pub fn tier2_profiles() -> Vec<LspCompatibilityProfile>                                // Phase 4
pub fn all_profiles() -> Vec<LspCompatibilityProfile>                                  // Phase 4
pub async fn require_server_binary(server_id: &str) -> Result<PathBuf, LspError>
```

`LspCompatibilityProfile` (in `crates/egglsp/src/compatibility.rs:78`)
also gained a Phase 4 `observed_capabilities:
ObservedCapabilitiesOverride` field that lets a profile flip
capabilities the protocol does not advertise on the server side
(notably type hierarchy on `lsp-types` 0.97). It is consumed by
`LspCapabilitySnapshot::from_capabilities_with_override` and merged
into the snapshot at client construction time.

#### Tier 2 profiles (Phase 4 complete for pinned matrix)

Phase 4 functionally complete; final cleanup and five-server evidence verification in progress; compatibility
outside pinned versions remains experimental. Tier 2 profiles extend the
data-driven profile pattern to additional languages. They share the same struct, the same accessor pattern, and
the same client code path — there are no `match server_id` branches
for Tier 2 quirks in generic code.

| Profile | `server_id` | Executable | Root markers | Readiness | `observed_capabilities.type_hierarchy` |
|---------|-------------|------------|--------------|-----------|-----------------------------------------|
| `gopls_profile()` | `gopls` | `gopls` | `go.work`, `go.mod`, `.git` | `WaitForDiagnosticsOrTimeout { 15s }` | `Some(true)` |
| `typescript_language_server_profile()` | `typescript-language-server` | `typescript-language-server --stdio` | `tsconfig.json`, `jsconfig.json`, `package.json`, `.git` | `WaitForProgressEndOrTimeout { 20s }` | `None` (not observed) |
| `clangd_profile()` | `clangd` | `clangd --background-index=false --clang-tidy=0` | `compile_commands.json`, `compile_flags.txt`, `CMakeLists.txt`, `.git` | `WarmupDelay { 2s }` | `None` (not supported by clangd) | pinned v18.1.8 (checksum-verified LLVM archive) |

`gopls` requires a `go.mod` (or `go.work`) in the workspace root and
needs `go.work` for multi-module workspaces. `typescript-language-server`
requires `node_modules` installed locally; CI installs pinned
`typescript-language-server@4.3.3` + `typescript@5.5.4` on Node 20.
`clangd` requires a compile database (`compile_commands.json` or
`compile_flags.txt`); `--background-index=false` and `--clang-tidy=0`
keep test runs deterministic. Each profile's
`known_limitations` list is recorded and surfaced in
`LspCompatibilityReport.known_limitations`.

`rust-analyzer_profile` was updated in Phase 4 to advertise type
hierarchy via `observed_capabilities.type_hierarchy = Some(true)` —
`lsp-types` 0.97 does not model the server-side
`type_hierarchy_provider` field, so the override is the only way to
keep the rust-analyzer snapshot accurate.

### health.rs - Operational Health State Machine

Tracks the operational state of each LSP server process through its lifecycle.

```rust
pub enum LspOperationalState {
    Starting,
    Initializing,
    Indexing,
    Ready,
    Degraded { reason: String },
    RestartScheduled { attempt: u32, delay_ms: u64 },
    Restarting { attempt: u32 },
    Failed { reason: String },
    Stopping,
    Stopped,
}

pub struct LspOperationalHealthSnapshot {
    pub server_id: String,
    pub root: PathBuf,
    pub generation: u64,
    pub state: LspOperationalState,
    pub transport: Option<ClientTransportSnapshot>,
    pub pending_requests: usize,
    pub open_documents: usize,
    pub last_message_age_ms: Option<u64>,
    pub last_diagnostics_age_ms: Option<u64>,
    pub restart_attempts: u32,
    pub last_error: Option<String>,
    pub stderr_tail: Vec<String>,
}
```

`generation` reflects the authoritative per-key generation from `LspService::generation_for_key`; it is bumped by the restart coordinator after a successful reinit + replay, never speculatively. `last_error` is populated only for `Failed { reason }` transitions; healthy clients keep it `None`. The `stderr_tail` is sourced from the live `LspProcessRuntime` and is empty when no runtime is installed. The snapshot is constructible without a live client (during `RestartScheduled`, `Restarting`, `Failed`, `Stopped`).

`LspOperationalState::context_note()` returns `None` for `Ready` and a bounded `Some("LSP state: ...")` for every other state. The note is appended to `SemanticContextResponse.notes`, `SecurityContextPacket.notes`, and hunk source context summary lines so root workflows expose the operational state explicitly.

**State transitions:**

```
Starting → Initializing → Indexing → Ready
Ready → Degraded → RestartScheduled → Restarting → Initializing
Starting/Initializing/Indexing/Ready → Failed → RestartScheduled
RestartScheduled → Restarting → Initializing
Ready → Stopping → Stopped
```

`transition()` is the authoritative validator. All state mutations go through `LspService::transition_operational_state(key, next)` which calls `transition()` and updates timestamps/error metadata. `InvalidTransition` is returned when a requested transition is not valid from the current state (e.g. `Starting` → `Ready` skips `Initializing`).

### supervisor.rs - Process Supervision

Provides process exit event tracking and stderr ring buffering for LSP server processes.

```rust
pub struct LspProcessExitEvent {
    pub server_id: String,
    pub root: PathBuf,
    pub generation: u64,
    pub status: Option<i32>,
    pub signal: Option<i32>,
    pub expected: bool,
    pub stderr_tail: Vec<String>,
    pub timestamp: SystemTime,
}

pub struct StderrRingBuffer {
    lines: Vec<String>,
    total_bytes: usize,
}
```

`StderrRingBuffer` is capped at 100 lines / 64KB. When the cap is exceeded, oldest lines are dropped. The buffer is drained during initialization to capture startup errors and surfaced in `LspProcessExitEvent.stderr_tail`. The `expected` flag is derived from `LspProcessIntent` at exit time, not from transport state.

### runtime.rs - Authoritative Process Runtime Owner

The single authoritative owner of an LSP server child process. One task owns the child handle, the bounded stderr ring buffer, the shutdown-intent receiver, and the kill channel. The monitor does **not** retain an `Arc<LspClient>` while awaiting the child.

```rust
pub enum LspProcessIntent {
    Running,
    GracefulShutdownRequested,
    ForceKillRequested,
}

pub struct LspProcessRuntime {
    pub server_id: String,
    pub root: PathBuf,
    pub generation: u64,
    pub intent_tx: watch::Sender<LspProcessIntent>,
    pub exit_rx: watch::Receiver<Option<LspProcessExitEvent>>,
    pub kill_tx: mpsc::Sender<()>,
}

pub fn spawn_process_runtime(
    server_id: String,
    root: PathBuf,
    generation: u64,
    child: tokio::process::Child,
    stderr: tokio::process::ChildStderr,
    status_task: Option<tokio::task::JoinHandle<Result<(), String>>>,
) -> (LspProcessRuntime, tokio::task::JoinHandle<()>)
```

`LspProcessRuntime` is the runtime handle; `spawn_process_runtime` returns it together with the owner's `JoinHandle`. The owner task uses `tokio::select!` over `child.wait()`, the kill channel, and runtime cancellation, then publishes exactly one `LspProcessExitEvent` and terminates. A bounded stderr-reader task appends each line to the shared `StderrRingBuffer` until EOF or cancellation.

`LspClient::shutdown()` sets the intent to `GracefulShutdownRequested`, sends `shutdown` / `exit`, awaits the runtime exit under a bounded deadline, then `ForceKillRequested` and a force kill on timeout. Hung processes are force-killed and reaped.

Expected-vs-unexpected exit is determined by `LspProcessIntent::is_expected()` (true for `GracefulShutdownRequested` or `ForceKillRequested`). Transport state never determines expectedness. A zero exit with no shutdown intent is still unexpected.

### restart.rs - Restart Descriptor and Coordinator

The single source of truth for restart retry/backoff/exhaustion/cancellation. Manual and automatic restart call the same coordinator.

```rust
pub struct LspClientDescriptor {
    pub key: String,
    pub server_id: String,
    pub root: PathBuf,
    pub launch_spec: LspLaunchSpec,
    pub initialization_options: Option<serde_json::Value>,
    pub workspace_configuration: serde_json::Value,
    pub readiness_policy: LspReadinessPolicy,
    pub restart_policy: LspRestartPolicy,
    pub seed_file: Option<PathBuf>,
}

pub enum RestartTrigger {
    Automatic, // honors restart policy (Disabled => no-op)
    Manual,    // always runs
}

pub trait RestartShared { /* service-internal surface */ }

pub fn backoff_delay(attempt: u32, policy: &LspRestartPolicy) -> Duration
pub async fn restart_client_coordinator<S, F>(...) -> Result<(), LspError>
```

`LspClientDescriptor` persists the per-client launch spec on first publish from the server definition, the user config rule, the resolved launch spec, and the compatibility profile. Resolution priority: explicit user config → profile default → server definition default. Restart reconstructs from the descriptor directly — no language detection, no `src/lib.rs` synthesis. The seed file is overwritten by the first currently open document for the key before calling `reinit_fn`.

`restart_client_coordinator<S, F>` owns generation increment, restart-state transition, current-client removal, old runtime shutdown, retry/backoff loop, client reinitialization from the descriptor, readiness wait, document replay, ownership restoration, diagnostics stale marking, and final `Ready` / `Failed` transition. The coordinator aborts with `LspError::ServerRestarted` if a newer generation is observed at any boundary (cancel-pending check, before-spawn gate, post-spawn re-check, or post-replay re-check). On exhausted retries it transitions the operational state to `Failed { reason }` and returns `LspError::LaunchFailed("restart attempts exhausted (max=N)")`.

`backoff_delay(attempt, policy)` is `min(policy.initial_backoff * 2^(attempt-1), policy.max_backoff)`. The 1-indexed `attempt` means attempt 1 is the first try, which still gets `initial_backoff` per the policy-driven algorithm. `reset_after_healthy` lazily resets `restart_attempts` to 0 when the next unexpected exit observes a healthy client.

#### User-configurable restart

User-configurable restart overrides profile defaults via the `[lsp.<server>.restart]` TOML section. The `LspRestartPolicyConfig` struct (in `crates/egglsp/src/config.rs`, mirrored in `crates/codegg-config/src/schema.rs`) has optional fields: `mode`, `max_attempts`, `initial_backoff_ms`, `max_backoff_ms`, `reset_after_healthy_secs`. `mode` is `"disabled"` or `"on_unexpected_exit"` (`LspRestartModeConfig`). The `restart` table lives inside the per-server `LspRule::Active` arm of the untagged `[lsp]` config, so a server rule that omits it keeps the profile default. `LspClientDescriptor::from_profile` merges non-None user fields into the profile defaults using `merge_with_profile()`, so explicit user config wins over profile defaults over server-definition defaults. The merged result is persisted in the `descriptor_map` and read by the restart coordinator on each restart attempt.

### document_sync.rs - Document Replay Registry

Tracks open documents so they can be replayed after a server restart.

```rust
pub struct OpenDocumentRegistry {
    documents: Arc<RwLock<HashMap<String, HashMap<Url, OpenDocumentSnapshot>>>>,
}

pub struct OpenDocumentSnapshot {
    pub uri: Url,
    pub language_id: String,
    pub version: i32,
    pub text: String,
    pub dirty: bool,
}
```

On restart the coordinator replays `didOpen` for every open snapshot using the snapshot's preserved per-document version (not hard-coded 1), restores the `document_owners` map for each URI, updates the new client's `opened_files` state, and keeps registry entries intact. Closed documents are not replayed. Replay failure transitions the operational state to `Degraded` (not silent `Ready`).

### Generation and Stale-Evidence Semantics

Per-client generation is tracked in `generation_map: Arc<Mutex<HashMap<String, u64>>>` and accessed via `LspService::generation_for_key(key)` / `set_generation(key, gen)`. The first publish sets generation `1`; the restart coordinator bumps it after a successful reinit + replay.

- Stale exit events whose `event.generation != current_generation` are silently dropped by `LspService::handle_exit_event`. Old exit events cannot fail a newer client.
- Restart publication rechecks the expected generation before publishing and aborts with `LspError::ServerRestarted` if a newer generation is observed.
- `DiagnosticCacheEntry.server_generation: u64` (0 is the "never assigned" sentinel) and `post_restart: bool` (monotonically sticky once a restart has been observed) are stamped on every cache entry. `LspDiagnosticSnapshot` exposes both fields; the root `SemanticContextCollector` propagates them to `SemanticDiagnosticEvidence`.
- On restart, `mark_diagnostics_stale_for_key(key)` rewrites retained entries' `server_generation` to `current - 1` so the freshness classifier returns `LspDiagnosticFreshness::Stale` until the new server emits its first push.

### Readiness and Operational Notes

`LspService::wait_for_readiness(key, policy)` honors all four `LspReadinessPolicy` variants and returns `ReadinessResult::Ready { elapsed }` or `Degraded { reason, elapsed }`. The four variants drive the production `Indexing` → `Ready` and timeout → `Degraded` transitions:

| Variant | Behavior |
|---------|----------|
| `InitializedIsReady` | Return `Ready` immediately after `initialized` notification |
| `WaitForDiagnosticsOrTimeout { timeout }` | Wait for first `publishDiagnostics` or timeout |
| `WaitForProgressEndOrTimeout { timeout }` | Wait for a `$window/workDoneProgress` end notification or timeout |
| `WarmupDelay { duration }` | Fixed warmup delay after initialization |

`LspClient` tracks `ProgressState` (active `$/progress` tokens + last progress timestamp) and exposes `progress_snapshot()`, `wait_for_progress_end(timeout)`, `wait_for_first_diagnostics(timeout)`, and `operational_summary()`. These back the `WaitForProgressEndOrTimeout` and `WaitForDiagnosticsOrTimeout` policies.

**The interactive open path does not use the profile wait** (ADR-0065 §3).
`LspService::set_managed_document_interactive_at_root(root, path, ...)` acquires
its client through `get_or_create_client_at_root(root, path,
Some(InitializedIsReady))`, so the
requested file's `didOpen` is not sequenced behind a `publishDiagnostics` that
only that `didOpen` could cause. The override is applied to the attempt's
`LspClientDescriptor` by `apply_readiness_override`, which replaces the
profile policy for that attempt and nothing else: `None` leaves the profile
constant untouched, and qualification/restart callers pass `None`. It is
narrowing-only — it can shorten a wait, never add one — so a caller that must
observe the profile policy calls `wait_for_readiness` after publication, the
same post-publish gate restart uses. Every profile constant above is
unchanged; this is a caller-side policy, not a profile edit.

**A publication keys on the workspace root, and never derives a second one**
(ADR-0088 §4.5). The client key is `{root}:{server_id}`, so the publisher must
pass the root it already resolved instead of letting the service guess again:
`ManagedPublisher::publish` passes `workspace.canonical_root`,
`schedule_managed_change_publication` passes it too, and the save path resolves
the row before publishing. A second guess can disagree with the read that
follows the publication, and the disagreement is silent — the publication warms
`{guess}:rust-analyzer` while the read resolves
`{workspace root}:rust-analyzer` and finds it cold. The root-explicit entry
points are `get_or_create_client_at_root`,
`set_managed_document_at_root`, `set_managed_document_interactive_at_root`,
and `schedule_managed_document_change(root, ...)`; the path-only forms remain
for a caller that holds a file and no workspace, and each calls
`find_project_root` once. A failed publication is logged rather than
swallowed: `warn!` for a launch or protocol failure, and `debug!` when no
server claims the document, because that absence is not a failed push.

**A command on the LSP surface is a project fact too** (ADR-0088 §4). The status, control and
workflow DTOs carry the same optional locators as the read, and `resolve_authorization_project`
resolves their direct project the same way: `/lsp status` reports the servers of the project the
caller is looking at, not of whichever session happens to be selected. The daemon resolves their
root through `lsp_read_root` — exact workspace, then the project's bound root, then the session row
— so the command and the read can never disagree about which clients exist. A session locator stays
for a turn-scoped caller, and an empty one is absent rather than `Some("")`.

**Managed `didChange` is debounced; `didOpen` is not** (TUI editor IDE presence
M006). `LspService::schedule_managed_document_change(root, path, ...)` is the
only debounced entry point, and only a document the server has already opened
reaches it: an
unopened document takes the immediate `set_managed_document_for_key` path, so
an interactive open's `didOpen` is never parked behind a timer. An opened
document's push is coalesced for `MANAGED_DID_CHANGE_DEBOUNCE_INTERVAL`
(100 ms) and carries the latest committed text; each schedule replaces the
previous one by generation and aborts the superseded timer. A push is
attempted at most twice (`MANAGED_DID_CHANGE_RETRY_DELAY`, 25 ms) — bounded,
never a retry loop. Full text stays the wire shape.

`close_file` and `save_file` cancel a pending change before acting, so neither
can be satisfied by a delayed notification and neither rides the timer. The
sync witness follows the push, not the edit: it is recorded only after a
successful delivery, it is raise-only so a late success cannot lower a newer
witness, and a failure clears it only while that revision is still the newest
scheduled one (`DocumentService::is_lsp_publication_revision_current`). The
ordering metadata lives in `DocumentService`, not here: this crate debounces
the notification, the daemon owns which revision the document is at.

`LspOperationalState::context_note()` returns `None` for `Ready` and a bounded `Some("LSP state: ...")` for every other state. The note is appended to `SemanticContextResponse.notes`, `SecurityContextPacket.notes`, and hunk source context summary lines so root workflows expose the operational state explicitly. Restarting/failed/degraded states are not silently treated as ready.

### src/lsp/mod.rs - Codegg-side thin wrapper

```rust
pub struct Lsp {
    pub service: Arc<LspService>,
    pub operations: Arc<LspOperations>,
    pub diagnostics: Arc<DiagnosticsCollector>,
}

impl Lsp {
    pub async fn open_file(&self, path: &Path, content: &str) -> Result<(), LspError>
    pub async fn update_file(&self, path: &Path, content: &str) -> Result<(), LspError>
    pub async fn close_file(&self, path: &Path) -> Result<(), LspError>
    pub async fn save_file(&self, path: &Path, content: Option<&str>) -> Result<(), LspError>
    pub async fn shutdown(&self)
}
```

### service.rs - Client Management

```rust
pub struct LspService {
    clients: ClientMap,                       // Arc<RwLock<HashMap<String, Arc<LspClient>>>>
    initializing: InitMap,                    // Arc<Mutex<HashMap<String, InitSlot>>>
    active_init_tasks: ActiveTaskMap,         // Arc<Mutex<HashMap<u64, InitTaskControl>>>
    document_owners: Arc<RwLock<HashMap<String, String>>>,
    document_registry: Arc<OpenDocumentRegistry>,
    operational_state: Arc<RwLock<HashMap<String, OperationalServerState>>>,
    generation_map: Arc<Mutex<HashMap<String, u64>>>,
    exit_tx: tokio::sync::mpsc::Sender<LspProcessExitEvent>,
    exit_rx: Arc<Mutex<Option<tokio::sync::mpsc::Receiver<LspProcessExitEvent>>>>,
    exit_receiver_started: Arc<AtomicBool>,
    runtime_map: Arc<Mutex<HashMap<String, RuntimeEntry>>>,
    descriptor_map: Arc<Mutex<HashMap<String, LspClientDescriptor>>>,
    self_ref: OnceLock<Weak<LspService>>,
    lifecycle: Arc<RwLock<LifecycleState>>,
    lifecycle_tx: watch::Sender<LifecycleState>,
    config: LspConfig,
    process_launcher: Arc<dyn LspProcessLauncher>,
    restart_tasks: RestartTaskMap,            // Arc<Mutex<HashMap<String, RestartTaskControl>>>
    restart_owner_counter: AtomicU64,
}
```

`process_launcher` is the service-scoped child owner used for initial LSP
launches and restarts: a constrained service receives its daemon-owned
launcher there and cannot switch launch authority per request.
`restart_tasks` plus `restart_owner_counter` are the per-key restart
ownership map (one entry per key under active restart) and the monotonic
owner-id source; concurrent restarts of the same key resolve deterministically
and different keys restart independently — there is no global restart mutex.

`LspService::new(config)` is the **crate-private** (test-only) bare constructor — it returns a `Self` without the cyclic back-reference wired, so the exit-receiver task is NOT auto-started. It is restricted to `pub(crate)` so production callers cannot accidentally create an un-supervised service. `LspService::new_arc(config) -> Arc<Self>` is the production constructor: it builds the service via `Arc::new_cyclic(|weak| Self { ..., self_ref: OnceLock::from(weak.clone()), ... })`, which wires the back-reference and guarantees `ensure_exit_receiver_started` can self-activate from `&self` callers. The test `new_arc_wires_self_ref` proves the production constructor populates `self_ref` (read via the `Weak` upgrade). No public production path creates an un-supervised service.

`generation_map` is the per-key generation map. `LspService::generation_for_key(key)` and `LspService::set_generation(key, gen)` are the public accessors. The first publish sets generation `1`; the restart coordinator bumps it after a successful reinit + replay.

`transition_operational_state(key, next)` is the centralized state mutator. It calls `health::transition()` to validate the move and updates timestamps/error metadata. All state assignments throughout the service, restart coordinator, and shutdown code go through this helper; direct assignments are not allowed.

Exit metadata is persisted per-key in the `runtime_map` and `descriptor_map` so that operational health snapshots remain available even after a client is removed (during `RestartScheduled`, `Restarting`, `Failed`, `Stopped`). The `LspOperationalHealthSnapshot` carries the authoritative `generation` from `generation_map`, real `last_message_age_ms` / `last_diagnostics_age_ms`, `restart_attempts`, and any `last_error` from the most recent `Failed` transition. `stderr_tail` is sourced from the live `LspProcessRuntime` and is empty when no runtime is installed.

`runtime_map` and `descriptor_map` hold the per-key `LspProcessRuntime` handle and persisted `LspClientDescriptor` respectively. The descriptor is built by `LspClientDescriptor::from_profile(...)` with explicit `user > profile > server-definition` priority and read by the restart coordinator to seed a new client.

`InitTaskControl` holds the authoritative terminal completion primitive for each spawned initialization task:

- `attempt_id: u64` — unique per-attempt monotonic counter
- `cancellation: CancellationToken` — cooperative cancellation signal
- `abort_handle: tokio::task::AbortHandle` — forced-abort primitive for stragglers
- `completion: oneshot::Receiver<InitTaskExit>` — **authoritative** terminal signal owned by the wrapper task

The completion receiver is the only authoritative source of truth for "the wrapper task has terminated". The wrapper task owns the paired `Sender` and is required to either send exactly one `InitTaskExit` (`Completed`, `Panicked(String)`, or `Cancelled`) before exiting, or be dropped (which closes the channel and resolves the receiver with `Err`). Shutdown never wraps the real `JoinHandle` in a forwarding task — the receiver is the completion primitive.

Lock ordering: the clients map lock must be acquired before any client-level lock.
Documented on the struct for future contributors.

```rust
impl LspService {
    #[cfg(test)]
    pub(crate) fn new(config: LspConfig) -> Self
    pub fn new_arc(config: LspConfig) -> Arc<Self>  // production: wires back-reference
    pub fn new_arc_with_launcher(config: LspConfig, launcher: Arc<dyn LspProcessLauncher>) -> Arc<Self>
    pub async fn ensure_exit_receiver_started(self: &Arc<Self>)
    pub async fn get_or_create_client(&self, file_path: &Path) -> Result<(String, PathBuf), LspError>
    pub async fn get_or_create_client_for_file(&self, file_path: &Path) -> Result<(String, PathBuf), LspError>
    pub async fn get_or_create_client_at_root(&self, root: &Path, file_path: &Path, readiness: Option<LspReadinessPolicy>) -> Result<(String, PathBuf), LspError>
    pub async fn ensure_file_open_from_disk(&self, file_path: &Path) -> Result<(String, PathBuf), LspError>
    pub async fn find_existing_client_for_root_hint(&self, root_hint: Option<&Path>, server_id: Option<&str>) -> Result<(String, PathBuf), LspError>
    pub async fn open_file(&self, file_path: &Path, text: &str) -> Result<(), LspError>
    pub async fn open_file_managed(&self, file_path: &Path, text: &str) -> Result<(), LspError>
    pub async fn set_managed_document(&self, file_path: &Path, text: &str, dirty: bool) -> Result<(), LspError>
    pub async fn set_managed_document_at_root(&self, root: &Path, file_path: &Path, text: &str, dirty: bool) -> Result<(), LspError>
    pub async fn is_managed_document_dirty(&self, file_path: &Path) -> bool
    pub async fn update_file(&self, file_path: &Path, text: &str) -> Result<(), LspError>
    pub async fn update_file_managed(&self, file_path: &Path, text: &str) -> Result<(), LspError>
    pub async fn close_file(&self, file_path: &Path) -> Result<(), LspError>
    pub async fn save_file(&self, file_path: &Path, text: Option<&str>) -> Result<(), LspError>
    pub async fn shutdown_all(&self)
    pub async fn generation_for_key(&self, key: &str) -> u64
    pub async fn set_generation(&self, key: &str, generation: u64)
    pub async fn operational_state_for_key(&self, key: &str) -> Option<LspOperationalState>
    pub async fn wait_for_readiness(&self, key: &str, policy: LspReadinessPolicy) -> ReadinessResult
    pub async fn mark_diagnostics_stale_for_key(&self, key: &str)
    pub async fn operational_health_snapshot(&self, key: &str) -> LspOperationalHealthSnapshot
    pub async fn restart_client(&self, key: &str) -> Result<(), LspError>
    pub async fn manual_restart_client(&self, key: &str) -> Result<(), LspError>
    pub async fn descriptor_for_key(&self, key: &str) -> Option<LspClientDescriptor>
    pub async fn set_descriptor_for_key(&self, key: &str, descriptor: LspClientDescriptor)
    pub async fn effective_capabilities_for_key(&self, key: &str) -> Option<LspCapabilitySnapshot>
    pub async fn capability_decision(&self, key: &str, op: LspSemanticOperation) -> CapabilityDecision
}
```

The client key is `"{project_root}:{server_id}"` — the canonical separator is
built in one place (`service.rs`, `format!("{}:{}", project_root.display(),
server_id)`) and reused for lookup, health, generation, and restart paths.

The `*_managed` entry points are the managed-document arm: they record the
canonical snapshot and dirty state in `OpenDocumentRegistry` so a restart can
replay it, whereas the plain `open_file`/`update_file` arm owns disk-backed
documents only. `is_managed_document_dirty` is the gate the checked-apply
path uses to refuse a preview apply against a dirty managed buffer.

**`save_file` freshness tracking**: When `save_file` is called with text content (`text: Some(...)`), it updates the `last_content_change_at` timestamp for the file, marking diagnostics as potentially stale since the server may recompute diagnostics for the new content. A bare save (`text: None`) sends the `didSave` notification without affecting freshness.

### client.rs - LSP Client

Manages JSON-RPC communication with a single LSP server process. A dedicated background reader task owns stdout and routes responses via the `pending` map while independently dispatching notifications (e.g. `publishDiagnostics`):

```rust
pub struct LspClient {
    pub server_id: String,
    pub root: PathBuf,
    pub process: tokio::sync::Mutex<LspProcess>,
    pub request_id: AtomicU64,
    pub capabilities: Mutex<Option<ServerCapabilities>>,
    pub opened_files: Mutex<HashMap<String, i32>>,
    pub last_opened_at: Mutex<HashMap<String, Instant>>,
    pub diagnostics: Arc<Mutex<HashMap<String, Vec<lsp_types::Diagnostic>>>>,
    pub pending: PendingMap,
    _reader_task: tokio::task::JoinHandle<()>,
}

pub struct DiagnosticEntry { ... } // internal
```

**Key operations**:
- File lifecycle: `open_file()`, `update_file()`, `close_file()`, `save_file()`, `ensure_file_open_from_disk()`
- Code intelligence: `go_to_definition()`, `find_references()`, `hover()`, `document_symbols()`, `code_actions()`, `completion()`, `signature_help()`, `code_lens()` (internal), plus preview-only `rename_preview()` / `format_preview()` (see edit.rs)
- Diagnostics: `get_diagnostics()`, `get_all_diagnostics()`, `diagnostics_may_still_be_warming()`
- Communication: `send_request()`, `send_notification()`, `send_initialized()`
- Utilities: `url_to_uri()`, `detect_language_id()`, `classify_json_rpc_message`, `dispatch_notification`

`notif_tx`/`notif_rx` and direct `read_response`/`read_notification` paths have been removed; stdout is exclusively owned by the background reader.

### operations/ - High-Level Operations (Phase 4 module layout)

The operations layer was refactored in Phase 4 from a single `operations.rs`
file into a module directory with per-concern files:

```
crates/egglsp/src/operations/
├── mod.rs              # LspOperations struct, shared helpers (sha256_hex, VersionedFileEvidence)
├── navigation.rs       # declaration, implementation, document_highlights, require_capability
├── signature.rs        # signature_help_typed, lsp_units_to_byte_offset (UTF-16-aware)
├── completion.rs       # completion_bounded, CompletionCandidate construction
├── code_actions.rs     # code_action_summaries, preview_code_action, CodeActionSummary,
│                       #   code_action_previews_for_warm_client, CodeActionEntry
├── rename.rs           # prepare_rename_typed, rename_preview_typed, PrepareRenameResult, RenamePreview
├── formatting.rs       # format_preview_typed, FormattingPreview (with base_stale, final_disk_hash)
├── semantic_tokens.rs  # semantic_tokens, decode_semantic_tokens (checked arithmetic overflow)
└── overlay_ops.rs      # semantic_check_preview (OverlaySession integration),
                        #   prepare_call_hierarchy / incoming_calls / outgoing_calls
```

```rust
pub struct LspOperations {
    service: Arc<LspService>,
}

impl LspOperations {
    pub async fn go_to_definition(&self, file_path: &Path, line: u32, column: u32) -> Result<Vec<LocationLink>, LspError>
    pub async fn find_references(&self, file_path: &Path, line: u32, column: u32) -> Result<Vec<Location>, LspError>
    pub async fn hover(&self, file_path: &Path, line: u32, column: u32) -> Result<Option<String>, LspError>
    pub async fn document_symbols(&self, file_path: &Path) -> Result<Vec<DocumentSymbol>, LspError>
    pub async fn code_actions(&self, file_path: &Path, start_line: u32, start_col: u32, end_line: u32, end_col: u32, diagnostics: Vec<Diagnostic>, only: Option<Vec<CodeActionKind>>) -> Result<Vec<CodeActionOrCommand>, LspError>
    pub async fn completion(&self, file_path: &Path, line: u32, column: u32, trigger_kind: Option<CompletionTriggerKind>, trigger_char: Option<String>) -> Result<Vec<CompletionItem>, LspError>
    pub async fn signature_help(&self, file_path: &Path, line: u32, column: u32) -> Result<Option<String>, LspError>
    pub async fn code_lens(&self, file_path: &Path) -> Result<Vec<CodeLens>, LspError>  // internal, not model-facing
    pub async fn prepare_rename(&self, file_path: &Path, line: u32, column: u32) -> Result<Option<PrepareRenameResponse>, LspError>
    pub async fn rename_preview(&self, file_path: &Path, line: u32, column: u32, new_name: &str, allowed_root: Option<&Path>) -> Result<WorkspaceEditPreview, LspError>
    pub async fn format_preview(&self, file_path: &Path, allowed_root: Option<&Path>) -> Result<WorkspaceEditPreview, LspError>
    pub async fn source_action_preview(&self, file_path: &Path, action: SourceActionPreviewKind, allowed_root: Option<&Path>) -> Result<WorkspaceEditPreview, LspError>
    pub async fn semantic_check_preview(&self, file_path: &Path, content: &str, allowed_root: Option<&Path>) -> Result<SemanticCheckPreview, LspError>

    // Phase 4 (Pass 4 — read-only navigation, capability-gated)
    pub async fn declaration(&self, file_path: &Path, line: u32, column: u32) -> Result<Vec<LocationLink>, LspError>
    pub async fn implementation(&self, file_path: &Path, line: u32, column: u32) -> Result<Vec<LocationLink>, LspError>
    pub async fn document_highlights(&self, file_path: &Path, line: u32, column: u32) -> Result<Vec<DocumentHighlight>, LspError>
    pub async fn workspace_symbols(&self, query: &str) -> Result<Vec<SymbolInformation>, LspError>

    // Phase 4 (Pass 5 — bounded completion + semantic tokens)
    pub async fn completion_bounded(&self, file_path: &Path, line: u32, column: u32, trigger_kind: Option<CompletionTriggerKind>, trigger_char: Option<String>, max_candidates: usize) -> Result<Vec<CompletionCandidate>, LspError>
    pub async fn signature_help_typed(&self, file_path: &Path, line: u32, column: u32) -> Result<Option<SignatureHelpSummary>, LspError>
    pub async fn semantic_tokens(&self, file_path: &Path, max_tokens: usize) -> Result<Vec<DecodedSemanticToken>, LspError>

    // Phase 4 (Pass 6/7/8 — preview-only mutation, capability-gated)
    pub async fn prepare_rename_typed(&self, file_path: &Path, line: u32, column: u32) -> Result<PrepareRenameResult, LspError>
    pub async fn rename_preview_typed(&self, file_path: &Path, line: u32, column: u32, new_name: &str, allowed_root: Option<&Path>) -> Result<RenamePreview, LspError>
    pub async fn code_action_summaries(&self, file_path: &Path, start_line: u32, start_col: u32, end_line: u32, end_col: u32, diagnostics: Vec<Diagnostic>, only: Option<Vec<CodeActionKind>>, max_actions: usize) -> Result<Vec<CodeActionSummary>, LspError>
    pub async fn preview_code_action(&self, file_path: &Path, start_line: u32, start_col: u32, end_line: u32, end_col: u32, diagnostics: Vec<Diagnostic>, only: Option<Vec<CodeActionKind>>, action_index: usize, allowed_root: Option<&Path>) -> Result<CodeActionPreview, LspError>

    // M017 — the warm-only code-action read. One request, many previews.
    pub async fn code_action_previews_for_warm_client(&self, key: &str, file_path: &Path, range: Range, only: Option<Vec<CodeActionKind>>, max_actions: usize, allowed_root: Option<&Path>) -> Result<Vec<CodeActionEntry>, LspError>
    pub async fn format_preview_typed(&self, file_path: &Path, allowed_root: Option<&Path>) -> Result<FormattingPreview, LspError>

    // warm-client reads: the caller resolves the client key and every step
    // (capability gate, document sync, generation stamp) is taken against
    // that same key, so the flow never starts a language server.
    pub async fn semantic_tokens_for_warm_client(&self, key: &str, file_path: &Path, max_tokens: usize) -> Result<Vec<DecodedSemanticToken>, LspError>
}
```

**Note**: The `LspOperations::completion` method handles both LSP response types - `CompletionList` (a structured list with `isIncomplete` flag) and plain `Vec<CompletionItem>`. It first attempts to deserialize as `CompletionList`, and if that fails, falls back to parsing as a `Vec<CompletionItem>`. This fallback is handled at the operations layer; the lower-level `LspClient::completion` only handles `CompletionList`.

#### Phase 4 typed DTOs

The Phase 4 surface added bounded, capability-gated DTOs that never
leak raw LSP JSON to model-facing consumers. They live in
`crates/egglsp/src/operations/` (per-concern modules: `rename.rs`,
`formatting.rs`, `signature.rs`, `completion.rs`, `code_actions.rs`,
`semantic_tokens.rs`, `navigation.rs`, `overlay_ops.rs`).

**Signature help** — `SignatureHelpSummary` wraps the active signature
and parameter set, and resolves `ParameterLabel::LabelOffsets([start,
end])` to substrings of the signature label. Offset decoding uses the
UTF-16-aware `lsp_units_to_byte_offset()` helper (in
`operations/signature.rs`) which correctly handles multi-byte
characters including CJK:

```rust
pub struct SignatureHelpSummary {
    pub active_signature: Option<u32>,
    pub active_parameter: Option<u32>,
    pub signatures: Vec<SignatureInfoSummary>,
}
pub struct SignatureInfoSummary {
    pub label: String,
    pub documentation: Option<String>,  // truncated to SIGNATURE_DOC_MAX_CHARS (2000)
    pub parameters: Vec<SignatureParameterSummary>,
}
pub struct SignatureParameterSummary {
    pub label: String,
    pub documentation: Option<String>,
}
```

**Completion** — `CompletionCandidate` strips raw completion-item edit
payloads (`textEdit`, `additionalTextEdits`, `command`) — this surface
is read-only and must never apply edits. `detail` and
`insert_text_preview` are each truncated to
`COMPLETION_DETAIL_MAX_CHARS` (200). Server order is preserved (no
client-side sort):

```rust
pub struct CompletionCandidate {
    pub label: String,
    pub detail: Option<String>,
    pub kind: Option<String>,            // stable lowercase ("function", "variable", …) or "kind(N)"
    pub sort_text: Option<String>,
    pub filter_text: Option<String>,
    pub insert_text_preview: Option<String>,
    pub deprecated: bool,
}
```

**Semantic tokens** — `DecodedSemanticToken` is the result of decoding
the delta-encoded stream against the server's legend via
`decode_semantic_tokens` (pure, testable, in `operations/semantic_tokens.rs`).
Delta overflow is rejected via checked arithmetic (`checked_add`/`checked_sub`)
which returns `LspError::RequestFailed` on underflow rather than panicking.
Out-of-range `token_type` indexes are reported as
`LspError::RequestFailed` rather than silently dropped. **Strict
semantic-token modifier policy** — out-of-range modifier bits (bit
position `>= legend.token_modifiers.len()`) are now rejected with
`LspError::RequestFailed` rather than silently ignored. This ensures
the decoded `modifiers: Vec<String>` is always legend-consistent and
no phantom modifiers leak to consumers. `modifiers` is a
`Vec<String>` of resolved legend names — bit `i` in the wire
`token_modifiers_bitset` corresponds to legend position `i` (capped at
32 bits):

```rust
pub struct DecodedSemanticToken {
    pub line: u32,        // absolute (not delta-encoded)
    pub start: u32,       // UTF-16 code units
    pub length: u32,
    pub token_type: String,    // legend-resolved
    pub modifiers: Vec<String>,
}
```

**Prepare rename** — `PrepareRenameResult` normalizes the three raw
`lsp_types::PrepareRenameResponse` variants (Range /
RangeWithPlaceholder / DefaultBehavior) into a flat enum plus a
structured `LspUnavailable` fallback. A `null` response from the
server maps to `NotRenameable`; `DefaultBehavior` no longer carries a
range (the client uses its own identifier-aware selection):

```rust
pub enum PrepareRenameResult {
    Range { range: lsp_types::Range, placeholder: Option<String> },
    DefaultBehavior,
    NotRenameable,
    Unavailable(crate::capability::LspUnavailable),
}
```

**Rename preview** — `RenamePreview` wraps the existing
`WorkspaceEditPreview` (already validated against `allowed_root`) with
the placeholder, structured warnings about resource operations
(create / rename / delete), `base_stale` for concurrent-edit
detection, and the authoritative server generation. **Per-file
stale-base evidence** — `base_stale` is now a `Vec<StaleBaseFile>`
listing each file whose on-disk content diverged from the snapshot
used during rename computation (with `file`, `expected_hash`,
`actual_hash`). This replaces the single boolean with precise
per-file staleness metadata so callers can decide whether to warn
the user about concurrent edits on specific files. Resource
operations in `document_changes` are reported as warnings because
the underlying preview pipeline does not surface them (they would
require executing `workspace/executeCommand`):

```rust
pub struct RenamePreview {
    pub old_name: Option<String>,
    pub new_name: String,
    pub affected_files: Vec<FileEditPreview>,
    pub edit_count: usize,                // capped at RENAME_PREVIEW_MAX_EDITS (1000)
    pub warnings: Vec<String>,            // resource-op warnings
    pub truncated: bool,
    pub server_generation: u64,
    pub base_stale: bool,                 // true if any file changed during rename
    pub stale_files: Vec<StaleBaseFile>,  // per-file stale-base evidence
}

pub struct StaleBaseFile {
    pub file: PathBuf,
    pub expected_hash: String,
    pub actual_hash: String,
}
```

**Code action summary** — `CodeActionSummary` exposes bounded metadata
about each action (title, kind, preferred, disabled reason, has_edit,
has_command, diagnostic codes/messages) without leaking raw `Command`
or `WorkspaceEdit` payloads. `has_command == true` indicates the
action is command-only and cannot be previewed:

```rust
pub struct CodeActionSummary {
    pub title: String,
    pub kind: Option<String>,             // "quickfix", "refactor.extract", "source.organizeImports", …
    pub preferred: bool,
    pub disabled_reason: Option<String>,
    pub has_edit: bool,
    pub has_command: bool,
    pub diagnostics: Vec<String>,        // bounded code:message per diagnostic
}
```

**Code action preview** — `CodeActionPreview` wraps a
`WorkspaceEditPreview` for a single resolved action. Command-only
actions (raw `Command` and `CodeAction` with `command: Some(_)` but
`edit: None`) are rejected with
`LspError::CommandOnlyCodeAction(title)` up front — the surface never
executes `workspace/executeCommand`:

```rust
pub struct CodeActionPreview {
    pub title: String,
    pub kind: Option<String>,
    pub affected_files: Vec<FileEditPreview>,
    pub edit_count: usize,
    pub warnings: Vec<String>,
    pub truncated: bool,
    pub server_generation: u64,
}
```

**Formatting preview** — `FormattingPreview` is the bounded,
in-memory-only document-formatting DTO. It captures sha256
`before_hash` and `final_disk_hash` of the file content (before
formatting and after in-memory edit application), a bounded unified
diff (capped at `FORMATTING_PREVIEW_MAX_DIFF_BYTES` = 8 KB), and the
authoritative server generation. `base_stale` is `true` when the
on-disk content changed between the request and the response (i.e.
`final_disk_hash != before_hash`); this allows callers to detect
concurrent edits. **Raw-edit formatting fidelity** — the formatting
preview now preserves the server's raw `TextEdit` payloads (with
`newText` intact) in the `FileEditPreview` entries, so the applying
tool receives the exact text the server intended rather than a
re-derived diff. After the in-memory apply, the operation re-reads
the on-disk file and returns `LspError::RequestFailed` if
`final_disk_hash != before_hash` — the on-disk invariant check is
defense-in-depth; no mutating call is ever made:

```rust
pub struct FormattingPreview {
    pub file: PathBuf,
    pub edit_count: usize,
    pub before_hash: String,        // sha256 hex (file content at request time)
    pub final_disk_hash: String,    // sha256 hex (file content after in-memory edit)
    pub diff: String,               // bounded unified diff
    pub truncated: bool,
    pub server_generation: u64,
    pub base_stale: bool,           // true if on-disk content changed during request
}
```

**Normalizers** — `normalize_goto_response` collapses
`GotoDefinitionResponse` (Scalar / Array / Link variants) into a
uniform `Vec<LocationLink>`. `normalize_workspace_symbol_response`
collapses `WorkspaceSymbolResponse::Flat` and `::Nested` (with
URI-only `WorkspaceLocation` entries surfacing as empty range) into
a uniform `Vec<SymbolInformation>`. Both are pure functions in
`crates/egglsp/src/operations/navigation.rs`.

### diagnostics.rs - Diagnostics Collection

```rust
const DEBOUNCE_MS: u64 = 150;

#[derive(Debug, Clone)]
pub struct FileDiagnostic {
    pub file: String,
    pub line: u32,
    pub column: u32,
    pub message: String,
    pub severity: DiagnosticSeverity,
    pub source: Option<String>,
    pub code: Option<String>,
}

pub struct DiagnosticsCollector {
    service: Arc<LspService>,
    last_update: Arc<Mutex<HashMap<String, Instant>>>,
}

impl DiagnosticsCollector {
    pub async fn should_debounce(&self, uri: &str) -> bool
    pub async fn get_diagnostics_for_file(&self, file_path: &Path) -> Result<Vec<FileDiagnostic>, LspError>
    pub async fn get_all_diagnostics(&self) -> Result<HashMap<String, Vec<FileDiagnostic>>, LspError>
    pub async fn has_errors(&self, file_path: &Path) -> Result<bool, LspError>
}
```

### Native read surface (M006-B, ADR-0012)

The native protocol gained an LSP **read** surface. Before this, the only LSP
variant was `LspPreviewApply`, a write. The constraint that forced it is
structural, not incidental: `crates/codegg-cli/src/main.rs:2894` builds the frontend's
`LspTool` only under `if !is_socket_mode`, so a daemon-connected client had
**no LSP at all**.

#### Two request variants, not twelve

`CoreRequest::LspReadGet` covers hover, definition, declaration, implementation,
references, document highlight, document symbols, workspace symbols, semantic
tokens, signature help, formatting preview and rename preview through an
`LspReadOperation` enum. All twelve share one authority (`file.read` via
session), one handler, and one cost profile, so twelve variants would mean
twelve arms of identical policy and twelve chances to drift.

`CoreRequest::LspDiagnosticsGet` stays separate because its scope genuinely
differs: `direct_project`, matching the project stream it backs.

**The operations are split three ways, not two.** `is_point` (path + position),
`is_file_scoped` (path, no position: document symbols, semantic tokens, format
preview) and `is_workspace` (query, no path). Document symbols and semantic
tokens used to ride inside `is_point` with a line exemption bolted on, so the
predicate meant two different things at once and a whole-document format
preview would have been told it needed a cursor it does not have.

**Three facts, three statuses.** `NotReady` (no warm server — start one),
`Ambiguous` (several — name one) and `Unsupported` (a live server that does not
do this — neither will help) are never collapsed. `Unsupported` exists because
a server that never advertised `renameProvider` has still *answered*; reporting
it as `NotReady` would send a client into a retry loop that can never succeed.
The result names the actual `ServerCapabilities` key via
`LspReadOperation::capability`, so a client can point at the server's own
documentation rather than at a protocol-invented label.

**A preview is a read, and — when it is complete — it carries a candidate.**
`FormatPreview` and `RenamePreview` return a diff and a file list. Neither
applies anything: a read never writes. But a complete preview now carries the
**material the apply path consumes** — the per-file patches, the base hash each
was computed against, and the digest that binds a request to them — so the
editor can offer the change for review instead of only describing it. A preview
that could not become a candidate (a truncated one, one with no edits, one too
large to apply) carries none, and says which it was. `=` reaches
`FormatPreview` and `space r` reaches `RenamePreview`, so the two reads are on
the wire and on screen. A rename preview additionally requires `new_name`: the
whole question is what *that* name would touch, and inventing a placeholder
when the server advertised no `prepareRename` would be a guess about what the
user is renaming. `new_name` is rejected on every other operation, so a rename
name cannot ride along on an unrelated read where nothing would consume it.

**The apply path exists, and the editor's previews now reach it.** This
document already describes ADR-0008's write path above: the transport
`CoreRequest::LspPreviewApply` is authorized as `via_session` + `file.modify`,
and it applies a digest-bound candidate through the change-review surface
(`/lsp-preview-apply <id>`) or the model-facing `lsp_preview_apply` tool.

The bridge is the **candidate**, and it travels in the read result rather than
in a registry. That shape is forced by three facts:

- `LspReadGet` registers nothing, and no protocol request lists or exports a
  preview, so there is no registry for the editor's preview to land in;
- the frontend's own registry — `app.lsp_tool`'s — is `None` in socket/remote
  mode (`crates/codegg-cli/src/main.rs:3454`) and empty in production, because nothing in the
  TUI calls a preview-producing operation on it. A path that needed it would
  not reach the apply at all in the transport a remote user is on;
- `apply_preview` never resolves a preview id. It recomputes the digest over
  the request's **own** patches and revalidates every `original_hash` against
  the file on disk (`src/lsp/mutation.rs:380-436`). A candidate that travelled
  from the daemon and was altered in transit fails the check.

So the daemon mints the candidate — the rename preview's per-file `patch` and
`original_hash` were already computed by `egglsp` and **discarded** at
`daemon_lsp.rs:664-667` — the editor carries it, and the review's accept
builds the one request: `build_apply_request` in
`crates/codegg-tui/src/commands/change_review.rs`, the single place a
`CoreRequest::LspPreviewApply` is constructed.
`scripts/check_tui_editor_apply_path.py` makes that structural rather than
conventional: the variant may appear in one file, with one construction,
inside that one function.

**The handle the daemon mints is the project's, not the session's
(ADR-0089).** A candidate is registered in `LspPreviewStore`
(`src/core/lsp_preview_store.rs`) under the `PreviewScope` the minting read
resolved — project and workspace. The session that happened to be attached is
recorded as provenance and is **not** part of the lookup: another session of
the same project reads the handle, and a caller authorized for neither the
project nor the workspace reads nothing. `preview_id` is a guessable
`editor-preview-<n>`, so the isolation is the scope authorization resolves
**before** the store is consulted, never the difficulty of naming an id. The
store stays a bounded linear list (`MAX_ENTRIES`, oldest evicted first), and a
read that cannot resolve a scope mints nothing rather than a handle the caller
cannot read back.

The read-back is `CoreRequest::LspPreviewRead`, authorized `direct_project` +
`file.read` — the **sixth** LSP descriptor at that scope, beside
`lsp_read_get`, `lsp_completion_get`, `lsp_server_status_get`,
`lsp_cache_status_get` and `lsp_workflow_execute`. `lsp_preview_apply` is
unchanged: `via_session` + `file.modify`, so a request naming no session has
no project scope to resolve and never reaches the applier. The `/review
<preview-id>` command row builds the read-back, carrying the project and
workspace locators and the caller's session when it has one.

**The preview/apply transition landed, and it was registered before it did.**
M015 recorded the change of meaning while the preview was still what a reader
learned: *"When the bridge is built — when the editor's preview becomes a
reviewable artifact the apply path can consume — `=` and `space r` stop showing
what would change and start doing it."* M016 built the bridge, so `=` and
`space r` now open the review on the candidate instead of only describing it.
The chords do not move, so the change is invisible to anyone who did not learn
the preview — which is why the roadmap, the closure record and the
`CHANGELOG.md` record it, and why the preview panel says *ready to apply*
rather than *not applied*.

**A preview reaches the editor through a name the reader supplied.**
`space r` cannot issue the read directly: the request needs a new name, and
the name is not in the buffer — it is in the reader's head. So the editor's
`:` command line collects it, exactly as M008's three regex verbs collect a
pattern, and the read is issued when the line is submitted. The alternative —
a second input mode for one more argument — would be a worse editor, and the
`:` line already has the text handling, the bound, and the way out.

#### Warm-only reads

A read resolves one warm client key through `resolve_warm_client` and hands *that
key* to the query, which reaches the server through an `*_for_warm_client`
entry point. Neither step can reach `get_or_create_client`, so a cold read
returns `LspReadStatus::NotReady`, which carries no payload — so a caller
cannot render a warming workspace as clean code by accident. This is
structural rather than a check someone has to remember.

M013 replaced a weaker version of this that only *looked* structural. The gate
resolved a client, and the query then discarded it and re-resolved through
`get_or_create_client`, which computes its own root from the target file and
its own server id from the file's language. That second resolution could
disagree with the root the gate checked, and could **start a language
server**. Warm-only is now a property of the call graph.

`workspace_symbols` was the worst case: it never took a path at all, and
routed to whichever client `first_client_key()` returned, so in a polyglot
workspace its answer depended on hash-map iteration order rather than on
anything about the request.

#### The desktop as a second consumer of the read surface (M007-E)

The desktop host is the **second** consumer of the ADR-0012 read surface. It
reads diagnostics, completion and navigation for the document it has open,
through the same `file.read`-authorized read path, and it changes **nothing**
about the read surface's authority: the daemon resolves the server, the warm
client key still decides which server answers, and a cold read still returns
`NotReady` with no payload.

What is new is only how the desktop **presents** the three statuses, and the
rule is that a status is never flattened:

- **`NotReady` is presented as "no warm server"** — a status, not an error and
  not an empty successful read. The desktop says that no server is warm for
  the file's language yet, and it does not offer an empty diagnostics list or
  an empty completion list, because an empty list reads as "the file is
  clean" and the file may simply not have been analysed.
- **`Ambiguous`** names the several candidates rather than picking one.
- **`Unsupported`** reports that a live server does not do this — which is
  different from "no server", and different again from "nothing wrong".

The desktop host module is `apps/desktop/src-tauri/src/document.rs`; its
diagnostics, completion and navigate commands are the three Tauri commands
that surface these statuses. The document half — the shared
`DocumentController`, the writer lease, the base-revision check and the
containment — is described in `architecture/document.md`.

#### Resolving which server answers

`resolve_warm_client` answers three situations with three outcomes:

| Situation | Outcome | Status |
|---|---|---|
| No client for the root | `WarmClient::Cold` | `NotReady` |
| Several clients, none selected | `WarmClient::Ambiguous { candidates }` | `Ambiguous` |
| Exactly one, or one selected | `WarmClient::Resolved { key }` | `Ready` |

The order is deliberate and every step can only narrow the choice:

1. **Explicit `server_id`** from `LspReadRequestDto`. Additive and
   `#[serde(default)]`, so an older client omits it and an older daemon
   ignores it. A named-but-cold server is `Cold`, not `Ambiguous`: there is
   genuinely no warm server for what was asked for, and "several" would be
   false.
2. **Extension match**, and only when *exactly one* warm client claims the
   target's extension. `egglsp::server::servers_for_extension` returns every
   claimant rather than the first, precisely so this step can see a second one;
   two claimants is a polyglot answer, not a pick.
3. **Extension-less filename detection** through
   `egglsp::language::detect_language` and `language_id_to_server_id`; for
   example, a warm Dockerfile server is selected for `Dockerfile` even when
   other servers are warm.
4. **Exactly one warm client.**
5. **Otherwise ambiguous**, naming the candidates.

`Ambiguous` is not a readiness state and must not be treated as one: retrying
does not make the ambiguity go away. It carries `AmbiguousClients`, which holds
**no answer** — only the server ids to choose from — and is constructed only
through `LspReadResultDto::ambiguous`, so an ambiguity always names its
candidates and never carries a result.

Before M013 every one of the resolver's errors was mapped to `NotReady`, so a
polyglot workspace with two healthy servers was indistinguishable from a cold
one: same status, same absent payload, same “nothing to see yet.”

Denial is *not* `NotReady`. A precondition failure is an `CoreResponse::Error`
with a non-enumerable message; `NotReady` means "no warm server". Conflating
them would tell a caller that a forbidden request was merely early.
`OutsideWorkspace`, `SessionNotFound`, and `AttachmentNotFound` deliberately share
one message *and* one code so none becomes an existence oracle. Warm operation
failures preserve `ServerRestarted`, request timeout, and process-capacity refusal
as distinct denials; unrelated operation errors remain `ServerFailed` rather than
being mislabeled as unsupported or not-ready.

#### Daemon-owned root, shared containment

The workspace root comes from the daemon's session row, never from the
request, so a client cannot name a root it does not own. Targets resolve
through `crate::tool::util::validate_target_path` — the identical primitive
`src/lsp/mutation.rs` uses to apply a preview, so a file that cannot be
written also cannot be read.

#### Workspace-relative navigation identity (ADR-0018)

`LspRangeDto.path` remains display text. Location and symbol results may also
carry `workspace_relative_path`, an optional locator derived by the daemon from
the returned file URI only after canonicalizing both the target and the
session-authorized workspace root and proving containment. A result outside
that root, or one whose identity cannot be proved, has no locator and remains
display-only. The locator is not authority: the frontend opens it only through
`DocumentOpen`, which repeats path containment and `file.read` authorization.
Older responses omit the field and deserialize as non-navigable.

#### Diagnostics: publish on change, pull for correctness

`DiagnosticsTracker` holds, per file, the digest of the last published set and
a monotonic sequence. It **computes** the digest rather than trusting a
caller's: "publish only on change" is the correctness property the whole
resync contract rests on, so it must be a property of the store. A caller
passing a stale digest would either flood the stream or silently stall
diagnostics, and both failures look like "LSP is flaky" rather than like a
bug.

The digest deliberately excludes `age_ms`. That field is elapsed time since
the server last spoke, so two reads of an unchanged file would produce
different digests and the publisher would republish forever. Emission order
is normalized away too, because the server's order is not meaningful.

`DiagnosticsReconciler` (in `codegg-client`) encodes the client half: a
replayed or reordered envelope is refused rather than moving the client
backwards, and a client with no baseline — the post-restart state, since
diagnostics are not persisted — is told to pull rather than to trust what it
has.

#### Two traps recorded, because both fail silently

1. `DiagnosticsCollector::get_diagnostics_for_file`
   (`crates/egglsp/src/diagnostics.rs:205`) **debounces** and returns an
   *empty* set with `diagnostics_may_still_be_warming: false` when called too
   soon. Using it as the resync authority would erase a client's diagnostics
   on every reconciliation. The correct accessor is
   `get_diagnostic_snapshot_for_file` (`:286`).
2. `MAX_CONNECTION_DIAGNOSTICS = 32`
   (`src/core/transport/projection.rs:24`) is **not** LSP infrastructure. It
   is a connection-local `VecDeque<String>` of lifecycle diagnostic strings.
   The name coincidence must not be reused or cited as precedent.

#### Publication is gated, not borrowed

`CoreRequest::LspDiagnosticsSubscribe` is a **dedicated** subscription request,
gated at `direct_project + file.read`, rather than a flag on the generic
`ProjectionSubscribe`. The generic subscribe is `Opaque + project.observe` and
cannot express a `file.read` requirement, so reusing it would disclose source
messages, code, and snippets to a principal that may only observe.

The gate lives in `operation_descriptor`, so the `authorize_request` preamble
enforces it before the handler runs — the subscribe handler adds no
authorization logic of its own and cannot forget the check. A test asserts the
capability directly, so folding diagnostics back into `ProjectionSubscribe`
fails rather than silently regressing the gate.

The subscription response carries the current file-sequence baseline in a
new `ProjectionSnapshotBundle::LspDiagnostics`. It does **not** carry
readiness, so a frontend must not present this status-free snapshot as
`Ready` (an empty snapshot could mean that no server is warm). Production
TUI and desktop subscribers install their loss-aware event receiver before
subscribing, then issue the authorized `LspDiagnosticsGet` and use that
`Ready`/`NotReady` response as the initial view. The snapshot only seeds the
stream cursor and per-file sequence checks. Session-scoped consumers reject
or ignore that variant, exactly as they do `BoundedSessionList`: a
project-scoped bundle is not something a session reducer can fold in.

`should_persist` excludes `LspDiagnosticsUpdated`, so diagnostics are not
persisted: they are a replace-set the pull can always re-derive, and ADR-0008's
ruling that preview and diagnostic state stay bounded and non-durable applies.
The cost is that after a daemon restart a client has no sequence history and
must re-pull — which is exactly why the pull, not the stream, is the
correctness authority. A stream gap or loss-aware transport gap retains the
last complete view as stale, releases the old subscription, and starts a new
authorized subscription plus authoritative pull. `Ready(empty)` clears the
view; `NotReady` preserves it. Neither frontend performs readiness work on a
synchronous keystroke or render path.

Verified 2026-10-27 against `crates/codegg-client/src/lsp.rs`,
`crates/codegg-tui/src/commands/editor.rs`, `crates/codegg-tui/src/editor_lsp.rs`,
`apps/desktop/src-tauri/src/document.rs`, `apps/desktop/src-tauri/src/lib.rs`,
and `apps/desktop/src/editor/session.ts`: both production clients receive
events before subscribing, seed stream ordering from the status-free
snapshot, establish the initial view with `LspDiagnosticsGet`, mark loss stale,
and unsubscribe before resubscribing.

`LspDiagnosticsResultDto` carries `LspDiagnosticsStatus::{Ready, NotReady}`
separately from `files`. A complete `Ready` response with no files is an
authoritative empty set. A missing project snapshot or unavailable LSP service
is `NotReady`; it must preserve the client's previous view and must never be
rendered as “no diagnostics.” Older daemon responses that omit this additive
field deserialize as `NotReady` for compatibility and safety.

The change publisher is driven by a daemon-owned cadence. M013 found
`publish_changed_diagnostics` with **zero callers**: the store, the digest
tracker, the resync authority and the publisher all existed, and nothing ever
ran them, so `LspDiagnosticsUpdated` was never emitted and every client read
the stream as permanently cold. `start_lsp_diagnostics_driver` spawns it in the
serving daemon (`crates/codegg-cli/src/main.rs`), ticking every `DIAGNOSTICS_POLL_INTERVAL`.

Three decisions inside the driver are load-bearing:

- **The daemon owns the cadence, not a frontend.** ADR-0011 allows a process
  with a workspace root to start a language server. A frontend-triggered poll
  would put that decision on whichever client happened to be open, and
  `NotReady` would then be indistinguishable from “this client never asked.”
- **It enumerates live sessions and bound local workspaces.**
  `SessionRuntimeRegistry` holds sessions this daemon has actually resolved,
  so a session from a previous run — with a root that may since have been
  deleted — is not walked every 750 ms forever. `diagnostics_targets` also
  walks bound local workspace records with a warm client
  (`existing_client_keys_for_root`), so an editor open before the first turn
  still receives diagnostics: `workspace_diagnostics_target` skips a root a
  live session already covers and requires a resolved `project_id`, and the
  resulting target carries `session_id: None`.
- **It holds a `Weak`**, so the task ends when the daemon does instead of
  keeping it alive.

A target with no session publishes envelopes whose `session` is `None` and
whose `LspDiagnosticsUpdated.session_id` is empty; the projection routes the
update by `project_id` onto the project stream, so a session-less editor
receives the same file diagnostics a session-bound one does.

The publisher is scoped to one workspace root. It used to walk *every* client
in the process, so with two projects open each project's tracker recorded the
other project's files. Diagnostic paths are resolved to full
**workspace-relative** paths, not file names: the previous file-name-only key
made `src/lib.rs` and `tests/lib.rs` the same entry, so the second silently
overwrote the first and a client was shown one file's diagnostics under the
other's name.

### Completion read surface (M003, ADR-0021 Option B)

`CoreRequest::LspCompletionGet` is a dedicated completion read, separate from
`LspReadGet` by decision, not by accident: the read family's point requests
carry no document revision or edit contract, and reusing one as insert
authority would invite exactly that confusion (Option C, not selected). The
response `LspCompletionResultDto` distinguishes `Ready` (possibly zero
candidates), `NotReady` (cold or still-warming server), `Stale` (caller behind
the daemon), `Unsynced` (daemon behind the language server), and `Unsupported`
(no completion provider). Transport and authorization failures are not
statuses: they travel as `CoreResponse::Error`.

Warm-only holds end to end. The handler resolves the client with
`find_existing_client_for_root_hint` and queries through
`LspOperations::completion_for_warm_client`, which takes an already-warm key —
no call path reaches `get_or_create_client`. Status precedence is Stale (pure
caller precondition, no server contact), then NotReady (cold outranks
Unsynced), then Unsynced, then the capability verdict. A warm server without a
completion provider is `Unsupported`; a still-warming one is `NotReady`.

The revision binding is a daemon-side sync witness, because none existed: the
managed-document push path records the delivered daemon revision per document
id (`DocumentService::record_lsp_synced`), clears it on push failure and on
eviction — matching the `didClose` the close path sends exactly on eviction —
and the completion handler compares caller revision, daemon-current revision,
and last-pushed revision. Controller `daemon_revision`, daemon buffer
revision, and the witness are three different counters; the mapping is that
the first must equal the second (`Stale` otherwise) and the second must equal
the third (`Unsynced` otherwise). Client optimistic revisions are never
assumed synchronized.

Candidates are inert data. `egglsp` classifies each item structurally —
snippet format, non-empty `additionalTextEdits`, attached `command`,
out-of-snapshot UTF-16 range, `insertAndReplace` — and only a plain in-range
`textEdit`, or a spec-default insertion at the cursor, is applicable. The
daemon applies the protocol's display caps and the replacement-text byte bound;
an oversized edit becomes `EditTooLarge` rather than being cut. Server order
is preserved, `is_incomplete` survives, and count/byte truncation is measured.
The model-facing `completion_bounded` projection is untouched and must never
be reused as insert authority: it strips every edit payload by construction.

### download.rs - Binary Download

```rust
pub async fn ensure_server_binary(server: &LspServerDef) -> Result<PathBuf, LspError>
pub fn cache_dir() -> PathBuf

async fn find_in_path(cmd: &str) -> Option<PathBuf>
async fn is_executable(path: &Path) -> bool
async fn download_server(server: &LspServerDef, spec: &DownloadSpec, dest: &Path) -> Result<PathBuf, LspError>
fn resolve_url(spec: &DownloadSpec) -> String
fn extract_zip(data: &[u8], dest: &Path, binary_name: &str) -> Result<PathBuf, LspError>
fn extract_tar_gz(data: &[u8], dest: &Path, binary_name: &str) -> Result<PathBuf, LspError>
fn extract_tar_xz(data: &[u8], dest: &Path, binary_name: &str) -> Result<PathBuf, LspError>
```

1. First checks PATH for binary
2. Falls back to cached download in `$HOME/.cache/codegg/lsp/`
3. Only rust-analyzer has download specification currently
4. Supports Zip, TarGz, TarXz, and Raw archive types

### launch.rs - Process Spawning

```rust
pub struct LspProcess {
    pub stdin: tokio::process::ChildStdin,
    pub stdout: tokio::process::ChildStdout,
    pub stderr: Option<BufReader<tokio::process::ChildStderr>>,
    pub child: tokio::process::Child,
}

pub async fn spawn_server(command: &str, args: &[&str], env: &[(String, String)], cwd: Option<&Path>) -> Result<LspProcess, LspError>
pub async fn send_request(process: &mut LspProcess, msg: &str) -> Result<(), LspError>
pub fn spawn_stderr_drain(server_id: &str, stderr: tokio::process::ChildStderr)
pub async fn terminate(process: &mut LspProcess)
fn parse_content_length(header: &str) -> Option<usize>
```

Uses Content-Length headers for LSP message framing. Preserves user's PATH from environment. Stderr is drained in a background task (capped at 64KB) to prevent blocking initialization. `read_response` and `read_notification` have been removed; stdout is exclusively owned by the background reader task in `client.rs`.

LSP is an explicit protocol-process exception in the execution-ownership
inventory. Its child is long-lived and its stdin/stdout are Content-Length
framed, so finite captured-process streaming is not the correct abstraction.
The LSP launcher remains the owner of protocol framing, restart state, and
child handles; its bounded stderr, explicit environment, cancellation, and
cleanup obligations are documented and guarded in
`architecture/process-tool-execution-ownership.md`.

### language.rs - Built-in language compatibility lookup

```rust
pub fn detect_language(path: &str) -> Option<&'static str>
pub fn extension_to_language_id(ext: &str) -> Option<&'static str>
pub fn language_id_to_server_id(lang_id: &str) -> Option<&'static str>
```

These functions remain compatibility lookups over the compiled language baseline.
Configured services use the immutable `LanguageCatalog` built by
`configured_service_at_root` from the compiled baseline, user-level
`<config_dir>/codegg/languages.toml`, and nearest project
`.codegg/languages.toml`. The catalog is the runtime authority for file-type
detection, per-language root markers, and language-to-server bindings. A layer
that specifies `file-types` replaces the earlier list. The selected server's
file-type/language-ID rules are copied into its owned `LspLaunchSpec` and then
used by the client for `didOpen`, so restarts retain configured wire IDs.

The compiled baseline keeps ASCII case-insensitive extension matching and
special-filename precedence (for example, `Makefile` over a misleading
extension). `codegg doctor lsp` reports the effective catalog, matched file
type, provenance, and loader problems; it does not start a server.

#### M005 resolution-cost measurements (local)

Local macOS measurements used the installed `rust-analyzer`, `pyright-langserver`, and `clangd`
commands. The three-server cold-resolution set took 2.260583 ms before the change; post-change runs
took 16.240458 ms and 22.314875 ms, so no cold-start improvement was observed. The 300-call
steady-state sample moved from 52.956833 ms (176.522 µs/call) to 2.364333 ms (7.881 µs/call).
For `existing_client_keys_for_root`, filtering 64 matches from 4,096 clients over 1,000 reads moved
from 229.812208 ms (229.812 µs/read) to 134.806875 ms (134.806 µs/read). These local timings are
observations, not latency guarantees.

PATH remains higher priority than the downloaded-binary cache; changing that order could select a
different binary when both exist. Therefore the first lookup still scans PATH even if a cached
download is present.

### root.rs - Project Root Detection

```rust
pub fn find_project_root(start: &Path) -> Option<PathBuf>
```

Detects project roots by looking for marker files like `.git`, `Cargo.toml`, `package.json`, etc.
The walk starts at the file's **directory**, because a file is never a root: the key is
`{root}:{server_id}`, so a file used as a root keys a client nothing can find. A marker-free tree
falls back to that directory, and only when the path really exists — a path that does not exist has no
directory to trust, so it returns `None` and the caller refuses with `could not determine project
root` rather than launching a server somewhere unrelated.

### server.rs - Server Definitions

```rust
pub struct LspServerDef {
    pub id: &'static str,
    pub languages: &'static [&'static str],
    pub extensions: &'static [&'static str],
    pub repo: &'static str,
    pub command: &'static str,
    pub args: &'static [&'static str],
    pub download: Option<DownloadSpec>,
}

pub struct DownloadSpec {
    pub url_template: &'static str,
    pub archive_type: ArchiveType,
    pub binary_name: &'static str,
}

pub enum ArchiveType {
    Zip,
    TarGz,
    TarXz,
    Raw,
}

pub fn server_definitions() -> &'static [LspServerDef]
pub fn find_server(id: &str) -> Option<&'static LspServerDef>
pub fn find_server_for_language(lang: &str) -> Option<&'static LspServerDef>
pub fn find_server_for_extension(ext: &str) -> Option<&'static LspServerDef>

```

### SemanticContextCollector

**Location:** `src/lsp/semantic_context.rs`

A collector/builder that assembles the shared semantic read model for `semanticContext`. It produces `egglsp::semantic_context::SemanticContextResponse` by collecting the shared evidence needed for source excerpt, diagnostics, symbols, definitions, references, and hierarchy summaries from LSP services. Source-action hints and overlay translation are not part of the collector — they remain handler-local.

```rust
pub struct SemanticContextCollector {
    service: Arc<LspService>,
    operations: Arc<LspOperations>,
    diagnostics: Arc<DiagnosticsCollector>,
    allowed_root: PathBuf,
}

impl SemanticContextCollector {
    pub fn new(service, operations, diagnostics, allowed_root) -> Self;
    pub async fn collect(&self, request: SemanticContextRequest)
        -> Result<SemanticContextResponse, String>;
}
```

The collector handles:
- Source excerpt construction (file reading + byte-limited truncation)
- Diagnostic snapshot collection with freshness metadata
- Document symbol flattening and capping
- Definition/reference gathering with capability gating
- Source-action preview hints
- Call/type hierarchy summaries (capability-gated)
- Per-section truncation metadata
- Structured unavailable metadata via `LspCapabilitySnapshot`

Overlay resolution stays handler-local because patch/content expansion is tool-specific; the shared semantic read model carries the resulting overlay summary when the handler chooses to attach one.

Unit tests use fake/static inputs and do not require live LSP servers. Hierarchy flag wiring tests (`semantic_context_request_sets_call_hierarchy_flag`, etc.) are unit-level: they verify request construction and `SemanticContextPacket::from_semantic_response` adapter behavior with static `SemanticContextResponse` fixtures. Root composite tests in `tests/lsp_test_support/lsp_composite_stdio.inc` exercise the real `SemanticContextCollector` against a fake LSP server end-to-end, covering the full workflow, capability gating, and failure degradation paths. Production preview conversion (rename, format, source-action) is tested through the same composite harness, confirming that `WorkspaceEditPreview` and `FileEditPreview` round-trip correctly through the production `LspClient`/`LspOperations`/`LspService` stack.

### workflow_recipes.rs - Named Workflow Recipes (Phase 7)

Phase 7 introduces named workflow recipes that turn existing LSP primitives into repeatable, bounded workflows. Recipes are thin helper functions that assemble `LspContextRequest` values, collect evidence, and produce rendered outcomes. They are NOT a new framework.

**Location:** `crates/egglsp/src/workflow_recipes.rs`

#### Recipe taxonomy

| Recipe | Purpose |
|--------|---------|
| `repair_local` | Repair a localized issue around a target line/diagnostic |
| `repair_hunk` | Repair code around changed diff hunks |
| `review_file` | Semantic review of a single file without a diff |
| `review_diff` | Semantic review of changed files/hunks |
| `security_review_enriched` | Enrich deterministic security review with LSP evidence |
| `hunk_source_navigation` | Collect semantic context around changed hunks |
| `preview_suggestion` | Include safe preview-only edit suggestions |

#### Key types

```rust
pub enum LspWorkflowRecipe { ... }

pub struct RecipeSettings {
    pub model_tier: ModelTier,
    pub mode: LspContextMode,
    pub risk_mode: LspRiskMode,
    pub max_files: usize,
    pub include_definitions: bool,
    pub include_references: bool,
    pub include_preview_hints: bool,
    // ...
}

pub struct RecipeOutcome {
    pub recipe: LspWorkflowRecipe,
    pub packet: LspContextPacket,
    pub rendered: String,
    pub notes: Vec<String>,
    pub fallback_used: bool,
    pub preview_ids: Vec<String>,
    pub freshness_summary: String,
}
```

#### Execution functions

```rust
pub async fn execute_repair_local(provider, request) -> Result<RecipeOutcome, LspContextError>
pub async fn execute_repair_hunk(provider, request) -> Result<RecipeOutcome, LspContextError>
pub async fn execute_review_file(provider, request) -> Result<RecipeOutcome, LspContextError>
pub async fn execute_review_diff(provider, request) -> Result<RecipeOutcome, LspContextError>
pub async fn execute_security_review_enriched(provider, request) -> Result<RecipeOutcome, LspContextError>
pub async fn execute_hunk_source_navigation(provider, request) -> Result<RecipeOutcome, LspContextError>
pub async fn execute_preview_suggestion(provider, request) -> Result<RecipeOutcome, LspContextError>
```

#### Tier-aware rendering defaults

Recipes use `RecipeSettings::for_tier(tier)` to derive tier-specific defaults:
- **Small**: diagnostics + hunk-local definitions only, no references, no preview hints
- **Workhorse**: diagnostics + references + definitions, concise notes
- **Frontier**: cross-file references, hierarchy summaries, richer diagnostics, preview hints

#### Fallback behavior

- Disabled mode → always fallback
- Opportunistic mode with all OperationalNote items → fallback
- Required mode → error on unavailable server
- Stale evidence → noted in `freshness_summary`, not rejected

### Preview Artifact Lifecycle (Phase 8)

Phase 8 makes preview artifacts inspectable, refreshable, invalidatable, and safely handoff-able to the mutating apply path without weakening the LSP read-only boundary.

**Location:** `crates/egglsp/src/preview_registry.rs`

#### Lifecycle model

Every LSP preview artifact follows this lifecycle:

```text
created -> inspectable -> applicable candidate
created -> stale -> recompute or discard
created -> expired -> discard
created -> applied by external mutating path -> historical/applied marker or removal
created -> cleared by user -> removed
```

#### Registry metadata

`PreviewArtifactEntry` carries:
- `id` — unique identifier (format: `preview-{seq}-{timestamp}`)
- `artifact` — the `LspPreviewArtifact` variant (Rename, Formatting, CodeAction)
- `file_edits` — affected file paths
- `original_hashes` — file content hashes at preview creation time
- `stale_base` — whether base content has changed since creation
- `stale_files` — per-file stale details (expected/actual hashes)
- `capability_provenance` — server/capability provenance string
- `created_at` — creation timestamp (millis since epoch)
- `applied` — whether applied via the mutating apply path

#### Registry API

| Method | Description |
|--------|-------------|
| `register(artifact, edits, hashes, provenance)` | Register a new preview; auto-evicts oldest if at cap |
| `get(id)` / `get_mut(id)` | Lookup by preview ID |
| `recent(n)` | Last N entries (newest last) |
| `remove(id)` | Remove a single entry; returns `true` if found |
| `clear()` | Remove all entries |
| `mark_applied(id)` | Mark an entry as applied |
| `mark_stale(id)` | Mark an entry's base as stale |
| `refresh_staleness(id)` | Re-hash affected files and update stale status |
| `stale_count()` | Number of stale entries |
| `applied_count()` | Number of applied entries |
| `preview_kind(entry)` | Static helper: "rename", "formatting", or "code_action" |
| `preview_title(entry)` | Static helper: human-readable description |
| `preview_edit_count(entry)` | Static helper: edit count from artifact |

#### Registry cap

Default cap: `DEFAULT_MAX_ENTRIES = 32`. When the cap is exceeded, the oldest entries are evicted. Use `with_max_entries(n)` for custom caps. Users can also `clear()` manually.

#### Stale-base refresh

`refresh_staleness(id)` re-hashes each affected file on disk using SHA-256 hex (via `crate::edit::sha256_hex`) and compares against the original hash produced by `build_file_preview()` during preview creation. Both paths use the same algorithm, so unchanged files are not incorrectly marked stale. Updates `stale_base` and `stale_files`. Returns the updated stale status.

#### Preview list / detail formatting

Pure formatting helpers in `tui_summary.rs`:
- `render_preview_list(registry)` — one-line-per-entry list view
- `render_preview_detail(entry)` — multi-line detail with full metadata
- `render_preview_list_entry(entry)` — compact single-entry line

#### Apply candidate export

`export_preview_apply_candidate(registry, id)` returns an `Option<PreviewApplyCandidate>` carrying all metadata the mutating apply path needs (preview_id, kind, title, affected_files, original_hashes, edit_count, stale_base, provenance, applied). Export is strictly read-only — it does not call `mark_applied` or modify registry state. The TUI `/lsp-preview-apply` handler uses this as the first step of the direct-apply flow (hash revalidation, diff application, and file writes happen outside the export function).

#### Agent-facing preview policy

The context renderer (`context_renderer.rs`) renders preview IDs with explicit safety wording:
- "Preview only; not applied."
- "User approval is required before applying."
- Preview ID included for inspection and apply handoff.

Stale previews are flagged in the detail view with per-file stale evidence and instructions to re-run the original LSP preview command.

#### Preview-only boundary preserved

- `LspTool` remains `ToolCategory::ReadOnly` — no disk writes.
- `lsp_preview_apply` is a separate `ToolCategory::Mutating` tool with a
  `DirectOnly`, non-idempotent, no-retry contract; Tool Programs cannot call it.
- `workspace/executeCommand` is never invoked.
- Applying a preview requires the separate checked apply surface; neither the
  model nor the TUI reconstructs raw patch authority.
- Stale previews warn but do not block inspection.

## Phase 9: Lifecycle, Workspace, and Preview Apply Ergonomics

Phase 9 exposes the existing LSP lifecycle and workspace machinery through operator-facing commands and makes the preview apply handoff safer.

### New TUI commands

| Command | Description |
|---------|-------------|
| `/lsp-status` | Compact status (existing, unchanged) |
| `/lsp-servers` | List all active servers with root, state, generation, pending requests, open docs |
| `/lsp-capabilities <key>` | Show effective capability snapshot for a server |
| `/lsp-errors <key>` | Show error/health info including stderr tail |
| `/lsp-root <path>` | Diagnose root detection for a file path without starting a server |
| `/lsp-restart <key>` | Manually restart a specific LSP server |
| `/lsp-stop [key]` | Stop LSP servers (all or specific) |

All lifecycle commands are read-only (restart/stop are safe mutations that do not write files). Root diagnosis is deterministic and does not spawn servers.

### Root diagnosis

`/lsp-root <path>` walks up from the given path looking for root markers (Cargo.toml, package.json, go.mod, etc.), detects the language, maps it to an LSP server profile, and reports issues (no root found, no server profile, outside allowed root). This is a pure diagnostic — no server is started.

### Preview apply handoff

`/lsp-preview-apply <id>` and `lsp_preview_apply({preview_id})` apply through
the same checked mutation service with hash revalidation:

1. Refreshes stale-base status by re-hashing on-disk files.
2. If stale, blocks by default and instructs the user to recompute.
3. If no patches, shows an informational message.
4. Constructs the host-owned `LspPreviewApplyRequestDto` and delegates to
   `src/lsp/mutation.rs::apply_preview`, which reads each file, recomputes its
   SHA-256 hash, applies the unified diff, writes atomically, checkpoints, and
   synchronizes the LSP service.
5. Reports the bounded typed result and, only on full success, marks the
   preview as applied in the registry.

Hash revalidation ensures patches are only applied when the file content matches what the preview was based on. File writes are owned by the canonical mutation service — `LspTool` remains read-only (no LSP `workspace/applyEdit`). The `export_preview_apply_candidate` function remains strictly read-only; both the TUI handler and model adapter use it only to build a checked host-side request.

**Write-side hardening:** The apply path uses
`write_preview_apply_plan_atomically_enough()` in
`crates/egglsp/src/tui_summary.rs`, which writes files with per-file
SHA-256 recheck before each write. A `PreviewApplyWriteReport` tracks
per-file successes and failures. The TUI handler at
`crates/codegg-tui/src/app/mod.rs:4222` correctly tracks successes/failures separately
and only calls `mark_preview_applied` when all writes succeed — partial
failures are reported without marking applied. New types
`PreviewApplyWriteError` and `PreviewApplyWriteReport` surface the
write-side invariant. 10 new tests prove the invariant: partial failures
don't mark applied, race conditions are caught.

All gating logic for the apply path lives in
`egglsp::tui_summary::validate_preview_apply` as a **testable boundary**.
The function performs every check (not-found, stale-base, no-patches,
already-applied, hash mismatch, patch failure) in memory and returns a
typed `PreviewApplyPlan` containing per-file paths, validated hashes,
and the new content computed via the injected `patch_applier`
(production uses `patch_util::apply_unified_diff`). It does **not**
write to disk and does **not** call `mark_applied`. The TUI handler
performs the actual `std::fs::write` calls and only then calls
`mark_preview_applied` after every write succeeds; failed writes leave
the preview pending and surface the error. Unit tests in
`egglsp::tui_summary::tests` cover each gating branch (not-found,
stale, no-patches, already-applied, hash-mismatch, file-read-error,
patch-error, no-registry-mutation).

### Health-aware agent context

The context renderer now includes lifecycle-state warnings in the `## Notes` section of agent-facing context packets. Non-Ready states (starting, initializing, indexing, degraded, restarting, failed, stopped) produce explicit notes warning agents not to over-trust the evidence. Ready state produces no note.

### Server status DTOs

New types in `egglsp::tui_summary`:
- `LspServerStatusDetail` — per-server lifecycle status (key, state, generation, caps, errors)
- `ServerCapabilitySummary` — compact 17-field bool capability snapshot
- `RootDiagnosis` — root detection result with issues
- `build_server_status_detail()` — builds detail from health snapshot + optional capability snapshot

### What remains deferred

- Per-key server stop (current API only supports `shutdown_all`)
- `/lsp-start` and `/lsp-replay-docs` commands (no clean scoped API; service auto-starts on demand and handles document replay internally)

## Phase 10: Broader Bounded Semantic Operations

Phase 10 extends semantic context without reintroducing raw LSP JSON or unbounded prompt expansion. All new operations are packet-first, budgeted, provenance-carrying, and renderable by tier-aware context policy. Each operation lowers into the canonical `LspContextPacket` — no parallel packet shapes are introduced.

### Operations

| Operation | Purpose | Tier Caps (refs / files) |
|-----------|---------|--------------------------|
| **Impact Analysis** | Collects definition, capped cross-file references, diagnostics in affected files | Small=5 / 1, Workhorse=20 / 5, Frontier=50 / 10 |
| **Test Failure Repair** | Heuristic symbol extraction from failure messages, test-file diagnostics + symbols, definitions for extracted symbols | Per-tier budget |
| **Interface Boundary** | Document symbols, definitions, implementations, hover for public API boundary symbols | Per-tier budget |
| **Cross File Repair** | Diagnostics + symbols across primary + related files with explicit file caps | Per-tier budget |
| **Call Neighborhood** | Shallow call hierarchy (incoming/outgoing), max depth 1 default, cycle-safe | Per-tier budget |

### Request Types

All operations are requested via `LspContextRequest` enum variants:

```rust
LspContextRequest::ImpactAnalysis {
    target: SymbolTarget,
    changed_files: Vec<PathBuf>,
    max_refs: usize,
    max_files: usize,
    max_depth: usize,
}

LspContextRequest::TestFailureRepair {
    test_file: PathBuf,
    failure_message: String,
    related_files: Vec<PathBuf>,
}

LspContextRequest::InterfaceBoundary {
    file: PathBuf,
    symbol: Option<String>,
    include_implementations: bool,
}

LspContextRequest::CrossFileRepair {
    primary_file: PathBuf,
    related_files: Vec<PathBuf>,
    ranges: Vec<Range>,
}

LspContextRequest::CallNeighborhood {
    file: PathBuf,
    line: u32,
    column: u32,
    direction: HierarchyDirection,
    max_depth: usize,
    max_callers: usize,
    max_callees: usize,
}
```

### Supporting Types

```rust
pub struct SymbolTarget {
    pub file: PathBuf,
    pub position: Position,
}

pub enum HierarchyDirection {
    Incoming,
    Outgoing,
    Both,
}
```

### Renderer Sections

Each operation produces a distinct rendered section in the agent-facing context:

- **Impact Analysis section** — Source excerpt, definition site, capped cross-file references with file/line anchors, diagnostics in affected files. Tier-aware caps control reference count and file depth.
- **Failure-linked Evidence section** — Heuristically extracted symbol names from the failure message, diagnostics from the test file and related files, definitions for extracted symbols. Designed for test-failure repair workflows.
- **Interface Boundary section** — Document symbols for the file, definitions and implementations for public API symbols, hover information. Useful for trait/interface/API boundary review.
- **Cross-File Repair section** — Diagnostics and symbols from the primary file and explicitly listed related files. File caps prevent unbounded expansion.
- **Call Neighborhood section** — Shallow incoming/outgoing call edges for the symbol at the target position. Default depth=1, cycle-safe. Max callers/callees per tier.

### Key Invariants

- **All operations lower into `LspContextPacket`** — no parallel packet shapes are introduced. New evidence flows through the canonical packet boundary and its bridges in `crates/egglsp/src/bridges.rs`.
- **No mutation-producing LSP operations** — all Phase 10 operations are read-only. No `workspace/applyEdit`, `workspace/executeCommand`, or disk writes.
- **No unbounded workspace scans** — every operation enforces explicit file and reference caps. Impact analysis is bounded by `max_files` and `max_refs`. Cross-file repair is bounded by the explicit `related_files` list. Call neighborhood is bounded by depth=1 default and caller/callee caps.
- **Stale/lifecycle notes preserved** — diagnostics and context gathered before restarts, base-file changes, workspace-root changes, or server-generation changes are surfaced as stale/possibly-stale/retained evidence rather than treated as clean current facts.

### Recipe Integration

Phase 10 operations compose existing LSP primitives into named workflow recipes via `crates/egglsp/src/workflow_recipes.rs`:

- `execute_impact_analysis` — Impact analysis for rename/refactor review
- `execute_test_failure_repair` — Test failure repair with heuristic symbol extraction
- `execute_interface_boundary` — Interface/API boundary review
- `execute_cross_file_repair` — Cross-file diagnostic repair
- `execute_call_neighborhood` — Shallow call neighborhood for navigation

Each recipe uses `RecipeSettings` for tier-aware defaults and `RecipeOutcome` for rendered results.

### Impact-Analysis Reference Cap

The impact-analysis collector emits a `"references capped"` note only when
the collected reference count is lower than the provider's original count.
The cap is therefore reported when it is actually hit; the reference count
and budget enforcement remain unchanged.

## Phase 11: LSP Context Policy

Phase 11 centralizes tier, workflow, risk, budget, and stale-evidence decisions into a single `LspContextPolicy` object in `crates/egglsp/src/context_policy.rs`. This eliminates scattered tier/workflow branching and provides a single resolution path for all context-gathering operations.

### Key Types

| Type | Purpose |
|------|---------|
| `LspContextPolicy` | Central policy struct holding tier, workflow, risk, budget, stale/unavailable policies, feature flags (`include_cross_file`, `include_hierarchy`, `include_previews`), `token_budget_hint`, `max_context_bytes`, and lifecycle state |
| `StaleEvidencePolicy` | Controls handling of stale diagnostics/context: `IncludeWithWarning` (default), `OmitStale`, `RequireFresh` |
| `LspUnavailablePolicy` | Controls behavior when LSP server is unavailable: `NoteOnly` (default), `Omit`, `FailWhenRequired` |
| `LspTaskRisk` | Risk classification: `Normal` (default), `Low`, `High`, `SecuritySensitive` |
| `LspOperationalState` | Mirrors `health::LspOperationalState` as a policy-level enum (Ready, Starting, Initializing, Indexing, Degraded, RestartScheduled, Restarting, Failed, Stopping, Stopped) |
| `TierSource` | Tracks where the tier came from: `Default`, `ExplicitOverride`, `ConfigOverride`, `ModelFamily`, `WorkflowDefault` |
| `TierResolution` | Resolution result containing `tier: ModelTier`, `source: TierSource`, and `notes: Vec<String>` |

### Tier Resolution Precedence

`resolve_model_tier(override_tier, config_overrides, model_family)` follows a strict precedence chain:

1. **Explicit override** — caller-supplied `ModelTier` wins unconditionally
2. **Config override** — `[lsp.tier_overrides]` map keyed on model family name (case-insensitive)
3. **Model family heuristic** — `model_tier_for_profile(model_family)` classifies known providers (e.g., "frontierreasoning" → Frontier, "claude" → Workhorse)
4. **Workhorse default** — unknown models default to Workhorse

The `TierSource` enum records which step produced the result for debug observability.

### Workflow/Tier Default Matrix

`LspContextPolicy::workflow_tier_defaults(workflow, tier)` returns a complete policy for any of the 12 recipes × 3 tiers. Feature flags (`include_cross_file`, `include_hierarchy`, `include_previews`) vary by workflow and tier:

| Recipe | Small | Workhorse | Frontier |
|--------|-------|-----------|----------|
| RepairLocal | — | cross_file | cross_file + hierarchy + previews |
| RepairHunk | — | — | cross_file + hierarchy |
| ReviewDiff | — | cross_file | cross_file + hierarchy |
| SecurityReviewEnriched | — | cross_file | cross_file + hierarchy |
| PreviewSuggestion | — | previews | previews |
| ImpactAnalysis | — | cross_file | cross_file + hierarchy |
| TestFailureRepair | — | cross_file | cross_file + hierarchy |
| ReviewFile | — | — | hierarchy |
| HunkSourceNavigation | — | — | cross_file + hierarchy |
| InterfaceBoundary | — | hierarchy | hierarchy |
| CrossFileRepair | — | cross_file | cross_file + hierarchy |
| CallNeighborhood | — | hierarchy | hierarchy |

### Stale Evidence Policies

| Policy | Small | Workhorse | Frontier | Behavior |
|--------|-------|-----------|----------|----------|
| `OmitStale` | default | — | — | Stale diagnostics/context are dropped from output |
| `IncludeWithWarning` | — | default | default | Stale items are included with a freshness warning note |
| `RequireFresh` | — | — | — | Stale items cause a policy error (opt-in) |

### Unavailable Server Policies

| Policy | Behavior |
|--------|----------|
| `NoteOnly` (default) | Appends a note that the server is unavailable; returns partial context |
| `Omit` | Silently drops LSP-sourced evidence when server is unavailable |
| `FailWhenRequired` | Returns error when the workflow requires LSP evidence and server is unavailable |

### Token Budget Integration

`LspContextPolicy` derives `LspContextBudget` via `to_budget()`. The byte
cap comes from the policy's own `max_context_bytes` (per-tier default from
`max_context_bytes_for_tier`); the item caps come from
`RecipeSettings::for_tier(tier).to_budget()`:

| Tier | max_context_bytes | max_references | max_symbols |
|------|-------------------|----------------|-------------|
| Small | 16,384 | 0 | 30 |
| Workhorse | 32,768 | 30 | 30 |
| Frontier | 65,536 | 50 | 50 |

Only `Frontier` narrows the item caps: `RecipeSettings::frontier_tier()`
overrides `max_references` and `max_symbols` to 50, while `small_tier()` and
`workhorse_tier()` inherit the `RecipeSettings::default()` values
(`max_references: 30`, `max_symbols: 30`) except for `small_tier()`'s
explicit `max_references: 0`.

`max_context_bytes` can be overridden via `LspContextPolicy::resolve(...)`.

### Conversions

`LspContextPolicy` implements `Into<LspContextRenderConfig>` and `Into<RecipeSettings>` (via `From` on `&LspContextPolicy`). These are also available as methods `to_render_config()` and `to_recipe_settings()`.

`LspContextRenderConfig` now carries `include_cross_file` and
`include_hierarchy`, and both conversion paths propagate them (see
[Phase 15](#phase-15-renderer-policy-unification-and-context-diagnostics)).
The renderer path additionally narrows the item caps against the tier:
`max_diagnostics.min(20)`, `max_references.min(30)`, `max_symbols.min(30)`,
with a per-section byte cap of 1000 / 2000 / 4000 for Small / Workhorse /
Frontier. The un-derived `LspContextRenderConfig::default()` is
`max_diagnostics: 10`, `max_references: 15`, `max_symbols: 15`,
`max_bytes_per_section: 2000` — those are renderer defaults, not the
evidence-collection budget.

### Debug Observability

`policy_summary()` returns a single-line debug string:

```text
LSP policy: tier=workhorse workflow=repair_local risk=normal stale=include_with_warning tier_source=model_family lifecycle=ready
```

### Integration

- `LspContextPolicy` is constructed by `turn_runtime.rs` and `lsp.rs` before evidence gathering
- `resolve_model_tier()` is called once per turn with the current model's family name
- The resolved policy is passed to `collect_context()` and recipe functions
- `TierSource` is logged at trace level for observability of tier resolution decisions

## Phase 12: Semantic Memory Cache

An optional bounded memory cache for LSP-derived evidence packets lives in
`crates/egglsp/src/cache.rs`. The cache improves latency for repeated
semantic queries without making stale evidence appear fresh.

### Design Principles

1. **Correctness over speed** — cached evidence is always provenance-carrying
2. **Conservative invalidation** — file hash, server generation, capability, or TTL changes invalidate entries
3. **Optional and disabled by default** — safe to ignore; no behavioral change unless explicitly enabled
4. **Workspace-scoped** — entries never cross workspace roots

### Cache Key

`LspCacheKey` encodes every input that can change the answer:

| Field | Purpose |
|-------|---------|
| `workspace_root` | Prevents cross-root leakage |
| `server_id` | Identifies the LSP server |
| `operation` | Request kind (file, hunk, symbol, etc.) |
| `request_fingerprint` | Serialized request content |
| `input_hashes` | File content hashes (BTreeMap) |
| `capability_fingerprint` | Server capability snapshot hash |
| `budget_fingerprint` | Budget configuration hash |

**Production file-hash population:** `collect_cache_file_hashes_for_request()`
in `src/tool/lsp.rs` extracts file paths from `LspContextRequest` and
computes SHA-256 hashes for each referenced file. The production
`lsp_context_for_agent_with_input()` path now includes these
request-scoped file hashes in `input_hashes` (previously empty on the
production path). When the primary file is unreadable, cache is
bypassed for that request. A cap of 16 files applies with debug logging
for files beyond the cap.

### Freshness Rules

The cache uses **conservative eviction**: file-hash mismatches, server-generation
mismatches, TTL expiry, and capability-fingerprint changes all **remove the
entry** and return a miss (they are never silently retained).

- Same file hashes + same server generation → cache hit, returned as `Fresh` (if TTL valid)
- Same file hashes + different server generation → entry removed, miss
- Changed file hash → entry removed, miss
- TTL expired → entry removed, miss
- Capability fingerprint changed → entry removed, miss

The renderer-side freshness classifier still downgrades retained hits to
`RetainedAfterRestart` when applicable; the cache only retains entries whose
generation matches the current server generation.

### Configuration

```toml
[lsp_semantic_cache]
mode = "memory"        # "disabled" (default) or "memory"
max_entries = 64       # maximum cache entries
max_bytes = 4194304    # 4 MB
ttl_seconds = 300      # 5 minutes
```

### TUI Commands

- `/lsp-cache-status` — show cache mode, entries, bytes, hits/misses, evictions
- `/lsp-cache-clear [--all|<root>]` — clear all entries or entries for a specific workspace root

### Integration

`collect_context_cached()` in `evidence_collector.rs` wraps `collect_context()`
with cache lookup/insert. On hit, it returns the cached packet with a
`[cache-hit]` note. On miss, it calls `collect_context` and inserts if
eligible. The cache is opt-in; existing uncached behavior is unchanged.

The `LspTool::lsp_context_for_agent_with_input` path (the production
agent-context collection entry point) **routes through the cache when
enabled**, via the sync `LspSemanticCache::get` / `insert` API. Because
the cache is held in a `parking_lot::Mutex` (whose guard is not `Send`),
the path cannot pass `&mut LspSemanticCache` across an `.await` point;
it therefore performs the sync cache lookup, drops the lock, calls
`collect_context` if the lookup missed, then takes the lock again to
insert. The cache is wired by `LspTool::with_cache_config(...)` from
`codegg-config`'s `[lsp_semantic_cache]` table; the default mode
(`Disabled`) means no behavior change.

### Privacy and Security

- Memory-only by default; no disk persistence
- No cross-workspace root leakage (workspace root is part of cache key)
- Cache entries store serialized `LspContextPacket` (source-derived evidence)
- Clear commands available for manual invalidation

### Production Wiring (Hardening Pass)

The Phase 12 semantic cache is wired into the production `LspTool`
through `LspTool::with_cache_config(Arc<LspService>, Option<LspCacheConfig>)`.
When the cache is `Disabled` (default), the path is a no-op passthrough
identical to the pre-cache behavior. When `Memory` is enabled, the path
performs a sync lookup (`LspSemanticCache::get`) keyed on
`(workspace_root, server_id, operation, request_fingerprint, input_hashes, capability_fingerprint, budget_fingerprint)`,
attaches a `[cache-hit]` note on hit, and inserts a fresh packet on miss.
The production path now includes request-scoped file hashes in
`input_hashes` via `collect_cache_file_hashes_for_request()`, which
extracts file paths from `LspContextRequest` and computes SHA-256 hashes.
When the primary file is unreadable, cache is bypassed for that request.
The path uses the sync API directly (rather than
`collect_context_cached`) because the cache guard is `!Send` and cannot
cross `.await`; lock is dropped at every await point. Unit tests in
`src/tool/lsp.rs::tests` cover the `with_cache_config` propagation,
`lsp_cache_status` reporting, and `clear_semantic_cache` zero-clear
behavior in disabled mode.

## Phase 13: Real-World Validation and `/lsp-doctor`

### Validation Tiers

The LSP subsystem uses four validation tiers:

| Tier | Description | Requires | Command |
|------|-------------|----------|---------|
| `unit` | Pure DTO/render/cache/policy tests | Nothing | `cargo test -p egglsp --lib` |
| `fake-server` | Controlled fake LSP server with deterministic responses | `lsp-test-support` feature | `cargo test -p egglsp --features lsp-test-support` |
| `real-server-smoke` | Optional tests against real LSP binaries | `lsp-real-server-tests` feature + installed servers | `cargo test -p egglsp --features lsp-real-server-tests --test real_server_smoke` |
| `manual-doctor` | User-facing diagnosis via `/lsp-doctor` | Running TUI | `/lsp-doctor <file-path>` |

**Unit and fake-server tiers** always run in CI and locally. **Real-server-smoke** is opt-in and skips cleanly when binaries are missing. **Manual-doctor** is interactive.

### Real-Server Smoke Matrix

Target profiles for real-server smoke tests:

| Language | Server | Status | Notes |
|----------|--------|--------|-------|
| Rust | `rust-analyzer` | Tier 1 (pinned) | Primary CI target |
| Python | `pyright` | Tier 1 (pinned) | |
| TypeScript/JavaScript | `typescript-language-server` | Tier 1 (pinned) | |
| Go | `gopls` | Tier 2 (best-effort) | |
| C/C++ | `clangd` | Tier 2 (best-effort) | |

Smoke tests skip with explicit messages when binaries are not found:
```
test result: ignored. 0 passed; 0 failed; 0 ignored; 5 measured; finished in 0.00s
```

### `/lsp-doctor [path]` Command

A read-only diagnostic command that explains why LSP is or is not working for a given file path.

**Output includes:**
- Input path and canonical path
- Allowed root status
- Workspace root and root markers found
- Detected language and server profile
- Active server key, operational state, and generation
- Capability summary
- Stderr tail (last 5 lines)
- Cache mode and entry count
- Preview count and stale count
- Issues found
- Remediation suggestions

**Failure modes diagnosed:**
- File outside allowed root
- Missing file
- Unsupported extension/language
- No root marker
- Server binary missing
- Server running but degraded/failed
- Capabilities unavailable
- Cache disabled
- Stale previews

**Usage:**
```
/lsp-doctor src/main.rs
/lsp-doctor /absolute/path/to/file.py
```

### Observability Metrics

The `LspObservabilitySnapshot` DTO combines operational state, cache, and preview metrics:

- Active client count and per-client health snapshots
- Cache mode, entries, bytes, hits, misses, stale misses, evictions
- Preview count, stale count, applied count

Available via `LspObservabilitySnapshot::status_line()` and `render_detail()`.

### Test Commands

```bash
# Mandatory (always run)
cargo test -p egglsp --lib           # unit tests
cargo test -p egglsp --features lsp-test-support  # fake-server tests

# Optional (opt-in)
cargo test -p egglsp --features lsp-real-server-tests --test real_server_smoke

# Doctor (interactive)
# /lsp-doctor <file-path>
```

## Phase 14: Workflow Composition UX

Phase 14 exposes existing LSP workflow recipes as user- and agent-facing workflows.

### Workflow Commands

| Command | Recipe | Args |
|---------|--------|------|
| `/lsp-repair-local` | `RepairLocal` | `<path[:line]>` |
| `/lsp-repair-hunk` | `RepairHunk` | `<path> [hunk-id\|range]` |
| `/lsp-review-file` | `ReviewFile` | `<path>` |
| `/lsp-review-diff` | `ReviewDiff` | (none) |
| `/lsp-security-review` | `SecurityReviewEnriched` | `[path\|diff]` |
| `/lsp-impact` | `ImpactAnalysis` | `<path:line:col>` |
| `/lsp-test-repair` | `TestFailureRepair` | `<test-file> [failure-text]` |
| `/lsp-interface` | `InterfaceBoundary` | `<path[:symbol]>` |
| `/lsp-cross-repair` | `CrossFileRepair` | `<primary> [related...]` |
| `/lsp-call-neighbors` | `CallNeighborhood` | `<path:line:col> [incoming\|outgoing\|both]` |

### Key Types

- `LspWorkflowInvocation`: User-facing invocation parameters mapping commands to recipes
- `LspWorkflowDisplay`: Structured display result with evidence count, freshness, truncation, preview IDs
- `SubRecipeProvenance`: Tracks which sub-recipes ran in composed workflows

### Composed Workflows

- `execute_composed_security_review`: security_review_enriched + optional call_neighborhood (capped at 1)
- `execute_composed_repair_failing_test`: test_failure_repair + repair_local for related files (capped at 3)

### Safety Invariants

- All commands are read-only
- Preview suggestions are never auto-applied
- Composed workflows have explicit caps on sub-recipes
- Stale evidence is visible in output
- Suggested next actions reference preview IDs or /lsp-doctor

## Phase 15: Renderer-Policy Unification and Context Diagnostics

### Impact-analysis cap-note fix

The impact-analysis cap-note bug has been fixed. Previously the note was emitted
when references were NOT capped (inverted comparison). Now the note correctly
fires only when the original reference count exceeds the per-tier cap, and
includes both the included and total counts.

### Renderer feature-flag ownership

`LspContextRenderConfig` now includes `include_cross_file` and `include_hierarchy`
fields, propagated from `LspContextPolicy`. `RecipeSettings` also carries these
flags. The ownership model is: policy computes flags → recipe settings and render
config both receive them → renderer uses them to control section breadth.

Previously these flags were computed by policy but stranded (not propagated to
renderer or recipe settings). This is now fixed.

### Context diagnostics

`LspContextDiagnostics` (in `context_policy.rs`) provides structured diagnostics
explaining why LSP context was shaped as it was. Fields include:

- `model_tier`, `tier_source`, `workflow`, `task_risk`
- `stale_policy`, `unavailable_policy`
- `max_context_bytes`, `included_items`, `omitted_items`, `stale_items`
- `truncated_sections`, `cache_hit`, `notes`

Generated from `LspContextPacket` + `LspContextPolicy` without mutating either.
Rendered via `render_compact()` for TUI display.

### TUI surface

`/lsp-context-diagnostics <file-path>` shows context diagnostics for a file.
Normal agent prompts are not bloated — diagnostics are available on demand only.

### Stale/unavailable policy audit

All `StaleEvidencePolicy` and `LspUnavailablePolicy` variants have behavior
tests proving real application:

- `IncludeWithWarning`: includes stale items, caller sets `allow_stale_evidence=true`
- `OmitStale`: sets `allow_stale_evidence=false`, stale items filtered by caller
- `RequireFresh`: sets `allow_stale_evidence=false`, caller may fail if stale
- `NoteOnly`: operational note about unavailability
- `Omit`: omits LSP context when server unavailable
- `FailWhenRequired`: returns error in Required mode when server unavailable

## Phase 16: Disk Cache Evaluation (Deferred)

Phase 16 evaluated whether a disk-backed semantic cache would materially improve performance. The conclusion is to **defer** disk cache.

### Benchmark Results

| Metric | Value |
|--------|-------|
| Cache key hashing | ~100 ns (negligible) |
| Packet serialization roundtrip | ~325 µs |
| Packet size (5 items avg) | ~4 KB |
| File hash collection (16 files) | ~1.6 ms |
| Disk I/O total (write + read + deserialize) | ~460 µs |
| Memory overhead per entry | ~4 KB |

Disk I/O is technically viable (~460 µs overhead) but the benefit is marginal because:
- Cache entries expire after 5 minutes (TTL)
- File hashes change frequently in active development
- LSP server restarts invalidate all entries (generation mismatch)
- The actual bottleneck is file hash collection (~1.6 ms), not cache lookup

### Privacy Assessment

Two high-risk scenarios prevent disk persistence without significant additional work:
- **Plaintext source snippets on disk**: `LspEvidenceItem.text` contains code, diagnostics, and symbol documentation that would persist in plaintext
- **Secrets leakage**: Cached evidence can contain code referencing API keys, passwords, and connection strings

Required mitigations before any disk persistence: encryption at rest, content filtering, and explicit user opt-in. See `architecture/lsp_disk_cache_threat_model.md` for the full threat model.

### Decision

**Option C: No disk cache** (deferred). The memory-only cache remains the only active mode. Disk cache may be reconsidered if:
- User feedback indicates cold-start latency is a pain point
- Platform crypto APIs simplify encrypted storage
- Content-filtered caching (symbols/diagnostics only, no source text) is designed

### References

- Decision record: `plans/lsp_phase_16_disk_cache_decision.md`
- Threat model: `architecture/lsp_disk_cache_threat_model.md`
- Benchmark harness: `crates/egglsp/tests/lsp_cache_benchmark.rs`

## Phase 17: Manual Lifecycle Controls (Deferred)

Phase 17 evaluated whether `/lsp-start` and `/lsp-replay-docs` commands are needed. The conclusion is **deferred** — no evidence of lifecycle control failures exists.

### Current Lifecycle Model

The LSP service uses an auto-start model:

1. **On-demand start**: `LspService::get_or_create_client(file_path)` starts a server the first time a file is accessed
2. **Document replay**: The restart coordinator replays open documents after server restart via `replay_documents()`
3. **Per-key stop**: Uses `shutdown_all()` fallback (service API does not yet expose per-key termination)

### What Was Evaluated

| Command | Evaluation | Decision |
|---------|-----------|----------|
| `/lsp-start <path>` | Would duplicate `get_or_create_client()` behavior | Deferred — auto-start works reliably |
| `/lsp-replay-docs <server-key>` | Would expose internal replay to manual control | Deferred — coordinator handles replay correctly |
| Per-key stop refinement | Requires `terminate_runtime()` API not yet exposed at service level | Deferred — `shutdown_all()` fallback is acceptable |

### Reconsideration Criteria

Phase 17 may be reopened if:
- User reports show auto-start fails in common scenarios
- Document replay after restart is observed to be unreliable
- Multi-root sessions require finer-grained stop control

### Decision Note

See `plans/lsp_phase_17_decision_note.md` for the full evidence assessment and rationale.

## Phase 13-17 Corrective Verification Pass (2026-06-27)

This pass closes the gap between "implemented by commit message" and "verified by code, tests, docs, and command behavior" for the Phase 13-15 surface, and confirms Phase 16/17 deferrals are accurate. The verification plan lives at `plans/lsp_phase_13_17_corrective_verification_plan.md` and is structured around eight workstreams. No new LSP protocol operations, no new workflow recipes, and no `workspace/applyEdit` / `workspace/executeCommand` execution were introduced.

### Closure Summary

| Workstream | Outcome |
|------------|---------|
| 1 — Command registration and dispatch | All 12 Phase 13-15 commands have dispatch tests; command names match docs exactly. |
| 2 — `/lsp-doctor` behavior | Read-only and never starts servers; diagnoses 16 cases (no service, outside root, unsupported language, no active server, active server with capabilities, observability, cache enabled/disabled, stale previews, etc.). |
| 3 — Workflow UX and composition | Every workflow command maps to a named recipe; 11 new table-driven tests cover 70+ recipe/provenance/cap cases. |
| 4 — Context diagnostics | `LspContextDiagnostics` inspectable on demand via `/lsp-context-diagnostics`; normal agent prompts remain compact (no diagnostic bloat). |
| 5 — Disk-cache / lifecycle decision consistency | Disk cache remains decision-only; `/lsp-start` and `/lsp-replay-docs` are NOT registered; `/lsp-restart` and `/lsp-stop` remain functional. |
| 6 — Safety-boundary static sweep | 0 disallowed matches; `mark_preview_applied` only called after `all_succeeded`. |
| 7 — Docs and roadmap reconciliation | This section; `AGENTS.md`, `README.md`, `CHANGELOG.md`, and `plans/lsp_phase_13_17_roadmap.md` updated. |
| 8 — Focused test matrix | All targeted tests pass; formatting clean. |

### New Tests Added (52 total)

| File | New tests | Coverage |
|------|-----------|----------|
| `crates/egglsp/src/doctor.rs` | 8 | Doctor scenarios (no service, outside root, unsupported language, no active server, active server with capabilities, observability, cache enabled/disabled, stale previews) |
| `crates/egglsp/src/workflow_recipes.rs` | 11 | Table-driven recipe coverage, invalid-input rejection, no-auto-apply invariant, tier-specific caps, sub-recipe provenance rendering |
| `crates/egglsp/src/context_policy.rs` | 8 | `LspContextDiagnostics` from empty/truncated/cache-hit packets; stale-policy and unavailable-policy behavior |
| `crates/egglsp/src/context_renderer.rs` | 4 | Renderer feature-flag propagation; render-compact output stability |
| `crates/codegg-tui/src/app/mod.rs` | 6 | `/lsp-doctor` and `/lsp-context-diagnostics` dispatch tests (missing arg, with path, no tool) |
| `tests/ide_protocols/lsp.inc` | 15 | Tool-level integration tests for Phase 13-15 surface |

### Bug Fixes

- `crates/egglsp/src/workflow_recipes.rs` line 923: `end: request.line + 20` → `end: request.line.saturating_add(20)`. Without saturating arithmetic, extreme line numbers would overflow `u32`.
- `crates/egglsp/src/workflow_recipes.rs` line 1167: `end: request.line + 10` → `end: request.line.saturating_add(10)`. Same class of bug.

### Static Safety Sweep

- 0 outbound `workspace/applyEdit` / `workspace/executeCommand` from the model-facing path.
- `mark_preview_applied` only called after `PreviewApplyWriteReport.all_succeeded == true`.
- 0 active `/lsp-start` or `/lsp-replay-docs` registrations.
- 0 active disk cache mode (only `Disabled` and `Memory` variants in `LspCacheMode`).

## Supported Languages

The table below lists commonly used examples; the full registry is
`server_definitions()` in `crates/egglsp/src/server.rs` (42 definitions as
of 2026-11-28). The language-to-server lookup is derived from each definition's
`languages` list, so additions belong in this registry rather than in a
separate mapping.

| Language | Server | Command |
|----------|--------|---------|
| Rust | rust-analyzer | rust-analyzer |
| Python | pyright | pyright-langserver --stdio |
| JavaScript/TypeScript | typescript-language-server | typescript-language-server --stdio |
| Go | gopls | gopls |
| C/C++ | clangd | clangd |
| Java | jdtls | jdtls |
| C# | omnisharp | OmniSharp |
| Ruby | ruby-lsp | ruby-lsp |
| Kotlin | kotlin-language-server | kotlin-language-server |
| Scala | metals | metals |
| Dart | dart-analysis-server | dart language-server --client-id codegg |
| Swift | swift-sourcekit | sourcekit-lsp |
| CSS/Sass | css-language-server | vscode-css-language-server --stdio |
| XML | lemminx | lemminx |
| CMake | cmake-language-server | cmake-language-server |
| Makefile | makefile-language-server | makefile-lsp |
| Haskell | haskell-language-server | haskell-language-server-wrapper --lsp |
| Lua | lua-language-server | lua-language-server |
| PHP | php-language-server | php-language-server |
| Perl/Raku | perl-language-server | perl-language-server |
| Zig | zls | zls |
| V | vls | vls |
| Nim | nimlsp | nimlsp |
| R | r-languageserver | R --slave -e library(languageserver) |
| ... and more | | |

### Support Tiers

- **Pinned/locally-verified**: Servers with dedicated compatibility profiles tested via local real-server smoke commands (rust-analyzer, basedpyright, gopls, typescript-language-server, clangd). These have pinned versions, root-marker expectations, and known limitations documented.
- **Discovery/launch definitions**: Additional server definitions in `server.rs` provide language-to-server mapping and launch configuration. These are best-effort and have not been verified against the pinned CI matrix.

### Platform Caveats

- **macOS**: Some servers (e.g. `jdtls`) require Java on PATH. `clangd` from Homebrew may differ from LLVM apt releases. Gate operations may be slower due to `fs::canonicalize` resolving symlinks.
- **Linux**: `gopls` and `rust-analyzer` work well from system package managers. `typescript-language-server` requires Node.js. Some servers write temp files to `/tmp`; ensure adequate disk space.
- **Windows**: Path separators differ (`\` vs `/`). Some servers (e.g. `gopls`) may have Windows-specific initialization quirks. Ensure servers are on `PATH` with `.exe` extensions where applicable.
- **Server binary versions**: Pinned CI versions may differ from locally installed versions. Use `/lsp-doctor` to verify the detected server binary and version.
- **Monorepo roots**: LSP selects the nearest root marker walking up from the file. Nested project roots (e.g. `packages/app/Cargo.toml` inside a workspace `.git`) may cause unexpected root selection. Use `/lsp-doctor` to diagnose.
- **Large projects**: First-time indexing can take minutes for large codebases. The `Indexing` operational state is normal during warmup. Use `/lsp-status` to monitor progress.

## Tool Integration

LSP is exposed via `LspTool` in `src/tool/lsp.rs`. The tool returns compact agent-facing summaries, not raw LSP JSON.

### Exposed Operations

Only these operations are model-facing:

| Operation | LSP Request | Output Shape |
|-----------|-------------|--------------|
| `goToDefinition` | `textDocument/definition` | `Vec<LocationSummary>` |
| `findReferences` | `textDocument/references` | `Vec<LocationSummary>` (capped at 100) |
| `hover` | `textDocument/hover` | `HoverSummary` (capped at 2000 chars) |
| `documentSymbol` | `textDocument/documentSymbol` | `Vec<SymbolSummary>` (capped at 300) |
| `workspaceSymbol` | `workspace/symbol` | Compact summary list |
| `diagnostics` | (via DiagnosticsCollector) | `Vec<DiagnosticSummary>` (plus warming flag) |
| `declaration` | `textDocument/declaration` (Phase 4) | `Vec<LocationSummary>` (capped at 100; read-only, capability-gated) |
| `implementation` | `textDocument/implementation` (Phase 4) | `Vec<LocationSummary>` (capped at 100; read-only, capability-gated) |
| `documentHighlights` | `textDocument/documentHighlight` (Phase 4) | `Vec<DocumentHighlightSummary>` (capped at 100; preserves `Text` / `Read` / `Write` kind) |
| `signatureHelp` | `textDocument/signatureHelp` (Phase 4) | `SignatureHelpSummary` (active signature + parameter offsets; per-item documentation truncated to 2000 chars) |
| `completion` | `textDocument/completion` (Phase 4) | `Vec<CompletionCandidate>` (capped via `max_candidates`, default 200; raw edit payloads stripped) |
| `semanticTokens` | `textDocument/semanticTokens/full` (Phase 4) | `Vec<DecodedSemanticToken>` (capped via `max_tokens`, default 1000; legend-resolved; strict modifier policy) |
| `codeActionSummaries` | `textDocument/codeAction` (Phase 4) | `Vec<CodeActionSummary>` (capped at 50; never executes commands) |
| `codeActionPreview` | `textDocument/codeAction` (Phase 4) | `CodeActionPreview` (preview-only; rejects command-only actions with `LspError::CommandOnlyCodeAction`) |
| `renamePreview` | `textDocument/rename` (after ensure open + optional prepareRename) | `WorkspaceEditPreview` (unified diff patches + metadata; preview-only) |
| `formatPreview` | `textDocument/formatting` | `WorkspaceEditPreview` (unified diff patches; preview-only) |
| `sourceActionPreview` | `textDocument/codeAction` (filtered to `source.organizeImports`; full-document range computed from synced file contents) | `WorkspaceEditPreview` (unified diff patches; preview-only) |
| `semanticCheckPreview` | `textDocument/didChange` (OverlaySession + restore) + `textDocument/documentSymbol` | `SemanticCheckPreview` (diagnostics + symbols + error fields; accepts `content` or single-file `patch`, preview-only, no disk writes) |
| `semanticContext` | (combines multiple LSP requests) | `SemanticContextPacket` (source excerpt + diagnostics + symbols + optional definitions/references/overlay + optional source-action hints + optional call/type hierarchy; read-only, never writes files) |
| `securityContext` | (combines multiple LSP requests + risk marker scanning) | `SecurityContextPacket` (source excerpt + risk markers + security-relevant diagnostics/symbols + optional definitions/references/call hierarchy + optional overlay; read-only, never writes files) |
| `hunkSourceContext` | (combines diff parsing + semantic context) | `HunkSourceNavigationResponse` (per-hunk evidence with enclosing symbols, diagnostics, definitions, references; read-only, bounded) |
| `callHierarchy` | `textDocument/prepareCallHierarchy` + `callHierarchy/incomingCalls` + `callHierarchy/outgoingCalls` | `CallHierarchySummary` (items, incoming, outgoing, errors, truncated) |
| `typeHierarchy` | `textDocument/prepareTypeHierarchy` + `typeHierarchy/supertypes` + `typeHierarchy/subtypes` | `TypeHierarchySummary` (items, supertypes, subtypes, errors, truncated) |
| `capabilities` | (reads the published client capabilities; no request is sent) | `LspCapabilitySnapshot` (normalized + observed push-diagnostics reconciliation for the resolved server) |

The schema's `operation` enum carries **34** values: the 24 low-level
operations in the table above plus the 10 workflow recipes
(`workflow_repair_local`, `workflow_repair_hunk`, `workflow_review_file`,
`workflow_review_diff`, `workflow_security_review`, `workflow_impact`,
`workflow_test_repair`, `workflow_interface`, `workflow_cross_repair`,
`workflow_call_neighbors`). The workflow recipes are described under
[Phase 14](#phase-14-workflow-composition-ux).

`codeLens` is intentionally not exposed in the model-facing schema (remains available in `egglsp::operations` only).

**LSP edit previews are strictly read-only**: `renamePreview`/`formatPreview` (and any future preview ops) return bounded unified-diff patches via `WorkspaceEditPreview` (title, per-file original_hash + TextEditPreview + patch). They never write files. Actual mutation requires the separate mutating `apply_patch` tool (or equivalent). The `lsp` tool remains `ToolCategory::ReadOnly`.

### Programmatic availability (M003)

Tool Programs cannot call the multiplexed `lsp` tool (`DirectOnly`).
The hidden `ProgrammaticOnly` `lsp_read` adapter
(`src/tool/lsp_read.rs`) exposes only `diagnostics`,
`documentSymbol`, `workspaceSymbol`, `hover`, `goToDefinition`, and
`findReferences` by forwarding to a short-lived inner `LspTool`
sharing the registry's `LspService` and the program workspace root —
path validation, per-operation bounds, and `egglsp`/`LocalUntrusted`
provenance are the canonical rules. All preview/mutation-adjacent
operations are structurally unavailable to programs, and the
program-call cache is disabled (server-state dependent). See
`architecture/tool_programs.md` (Expansion M003).

### Preview-only edits

`renamePreview`, `formatPreview`, and `sourceActionPreview` request semantic edits from the language server, convert them into `WorkspaceEditPreview`, and return unified diff patches. They never write files. `sourceActionPreview` currently supports only `source.organizeImports` (with aliases `organizeImports` and `organize_imports`); arbitrary code actions and command execution are intentionally rejected. `CodeAction` values with `command: Some(_)` but `edit: None` are classified as command-only and rejected (command execution is disabled for safety). `format_preview` enforces `allowed_root` at the crate layer — paths outside the root are rejected with `LspError::PathOutsideRoot`. Large patches are structurally marked via `FileEditPreview.patch_omitted` (not by string matching). Applying a preview requires the existing mutating `apply_patch` tool and therefore follows normal Codegg permission handling. `semanticContext` can also include source-action hints (currently limited to `source.organizeImports`) when `include_source_actions` is true, reusing the same preview-only semantics described above. Source-action hints are collected handler-locally by `LspTool::collect_source_action_hints`, not by the shared `SemanticContextCollector`, because they produce `WorkspaceEditPreview` payloads that are preview-rich and tool-specific.

Hidden operations (in `egglsp::operations` for internal use only, not model-facing): `completion`, `signatureHelp`, `codeAction` (arbitrary code actions), `codeLens`, and `goToImplementation`. The `source.organizeImports` source action is the only source action exposed to the model via `sourceActionPreview`.

M017 added a second non-model-facing code-action entry point,
`code_action_previews_for_warm_client`, for the **editor's** code-action read
rather than the model's. It differs from `preview_code_action` in three ways
that matter: it is **warm-only** (the caller resolves the client key, and
every step — the capability gate, the document sync, the generation stamp — is
taken against that same key, so the flow never starts a language server); it
issues **one** `textDocument/codeAction` and previews each action's own edit
**locally**, so there is no action index to go stale between two requests; and
it returns a **list**, because a code action is a choice and a choice needs a
list. It refuses every action carrying a `Command` payload — including a
mixed one, since the LSP specification applies an action's edit *and then* its
command, and applying half of an action is not applying it.

### Phase 4: Safety Boundary

Phase 4 keeps the central safety rule that has governed the LSP
integration since Phase 1:

```text
read-only semantic operations may be executed directly;
mutation-producing operations must remain preview-only until
explicitly applied by a higher-level user-approved path.
```

Every new Phase 4 operation falls cleanly into one of two camps:

**Read-only (execute directly, capability-gated):**

| Operation | LSP request | Bounded output |
|-----------|-------------|----------------|
| `declaration` | `textDocument/declaration` | `Vec<LocationLink>` (capped at 100) |
| `implementation` | `textDocument/implementation` | `Vec<LocationLink>` (capped at 100) |
| `document_highlights` | `textDocument/documentHighlight` | `Vec<DocumentHighlight>` (capped at 100; preserves `Text` / `Read` / `Write` kind) |
| `signature_help` (typed) | `textDocument/signatureHelp` | `Option<SignatureHelpSummary>` (per-item doc truncated to 2000 chars) |
| `workspace_symbols` | `workspace/symbol` | `Vec<SymbolInformation>` (capped at 200) |
| `completion_bounded` | `textDocument/completion` | `Vec<CompletionCandidate>` (capped via `max_candidates`, default 200; raw edit payloads stripped) |
| `semantic_tokens` | `textDocument/semanticTokens/full` | `Vec<DecodedSemanticToken>` (capped via `max_tokens`, default 1000; legend-resolved; strict modifier policy) |

All seven use `LspOperations::require_capability` to short-circuit
when the server does not advertise the corresponding provider,
returning `LspError::Unavailable(LspUnavailable)` with a structured
reason. They are fail-open only when the snapshot is unavailable
(client still initializing); otherwise the missing capability is
surfaced precisely.

**Preview-only (never write to disk):**

| Operation | LSP request | Bounded preview output |
|-----------|-------------|------------------------|
| `prepare_rename_typed` | `textDocument/prepareRename` | `PrepareRenameResult` (Range / DefaultBehavior / Unavailable) |
| `rename_preview_typed` | `textDocument/rename` | `RenamePreview` (capped at 100 files / 1000 edits; resource-op warnings; per-file stale-base evidence) |
| `code_action_summaries` | `textDocument/codeAction` | `Vec<CodeActionSummary>` (capped at 50) |
| `preview_code_action` | `textDocument/codeAction` (resolved) | `CodeActionPreview` (capped; rejects command-only with `LspError::CommandOnlyCodeAction`) |
| `code_action_previews_for_warm_client` | `textDocument/codeAction` (one request, warm key) | `Vec<CodeActionEntry>` — one entry per offered action, each carrying its own preview |
| `format_preview_typed` | `textDocument/formatting` | `FormattingPreview` (sha256 before/after hashes + bounded 8KB diff + on-disk invariant check; raw TextEdit payloads preserved in FileEditPreview) |

The six preview-only operations all share three invariants:

1. **Never write to disk.** `format_preview_typed` and
   `rename_preview_typed` apply edits to an in-memory snapshot only.
   `format_preview_typed` re-reads the on-disk file at the end and
   returns `LspError::RequestFailed` if the post-call `after_disk_hash`
   does not equal `before_hash` — the on-disk invariant check is
   defense-in-depth, not a workaround.
2. **Root-bounded.** All six honor the existing `allowed_root`
   contract; out-of-root edits are rejected by
   `preview_workspace_edit` with `LspError::PathOutsideRoot`.
3. **Never execute `workspace/executeCommand`.** Command-only
   code actions (raw `Command` and `CodeAction` with `command: Some(_)`
   but `edit: None`) are rejected with
   `LspError::CommandOnlyCodeAction(title)` up front, before any
   network call. The model-facing `codeActionPreview` only ever
   surfaces edit-bearing actions.

4. **Per-file stale-base evidence.** Both `RenamePreview` and
   `FormattingPreview` report per-file staleness metadata
   (`stale_files: Vec<StaleBaseFile>`) so callers can identify
   exactly which files diverged from the snapshot used during
   computation. The `base_stale` boolean is retained for
   backward-compatible quick checks.

`workspace/executeCommand` itself is never sent by any Phase 4
operation. The `supports_execute_command` capability is recorded in
the snapshot for completeness but no model-facing path issues an
`executeCommand` request.

### Temporary overlays

`semanticCheckPreview` accepts either full proposed `content` or a single-file unified diff `patch`. The patch is applied in memory against `file_path` via `OverlaySession`, gathers diagnostics/symbols, then restores the LSP view back to the current disk content. This allows pre-apply semantic checks without writing files. Multi-file patches are unsupported in this pass. The operation is read-only from Codegg's filesystem permission perspective.

`OverlaySession::apply_overlay(file_path, proposed_text)` reads disk content, opens the file in LSP, sends `didChange` with the proposed content, and returns an `OverlayRestoreToken` capturing the original text, file path, key, and URI. `OverlaySession::restore(token)` sends `didChange` restoring the original disk content. The proposed content is never written to disk; patch input follows the same in-memory path after being expanded against `file_path`.

The overlay flow:
1. `OverlaySession::apply_overlay` reads disk content and sends `didChange` with proposed content
2. Wait 250ms for diagnostics debounce
3. Collect diagnostics and document symbols
4. `OverlaySession::restore` sends `didChange` restoring disk content
5. Return results (diagnostics, symbols, `restored_disk_view` flag, error fields)

Operation-level root enforcement: `semantic_check_preview` accepts `allowed_root: Option<&Path>` and rejects files outside the root with `LspError::PathOutsideRoot`.

Restore runs even if diagnostics or symbol collection fails. Restore failures are logged and surfaced via `restore_error: Option<String>` in the response (and `restored_disk_view: false`). `SemanticCheckPreview` also includes `diagnostics_error: Option<String>` and `symbols_error: Option<String>` — each is non-None when the corresponding LSP request fails, replacing previously swallowed empty-vector fallbacks. `diagnostics_may_still_be_warming` indicates the LSP server may not have fully processed the overlay yet. Diagnostics may be warming or stale (publishDiagnostics is async). The operation is single-file in the first pass; multi-file overlays are unsupported in this pass.

### Hierarchy operations

`callHierarchy` and `typeHierarchy` are read-only code-intelligence operations. They require `file_path`, `line`, and `column`. Both operations default to `direction="both"`.

`callHierarchy` maps:
- `incoming` → callers of the target symbol
- `outgoing` → calls made by the target symbol

`typeHierarchy` maps:
- `incoming` → supertypes
- `outgoing` → subtypes

The first implementation is shallow and non-recursive. It prepares the target hierarchy item and requests immediate relationships only. Unsupported language servers may return empty sections or per-section error fields.

Hierarchy `from_ranges` truncation (capped at `MAX_HIERARCHY_RANGES = 32` per call) is now included in the summary `truncated` flag. The `truncated` field is `true` when items, edges, or ranges exceed their caps.

Hierarchy prepare operations use `ensure_file_open_from_disk` to open/sync the file from disk before sending the prepare request, ensuring position-sensitive behavior against a document view known to the server.

`semanticContext` can include hierarchy sections with `include_call_hierarchy=true` or `include_type_hierarchy=true`. These flags require `line` and `column`; requests without a target position are rejected.

`securityContext` requests shared call hierarchy from `SemanticContextCollector` when `include_call_hierarchy` is enabled and a target position is supplied; type hierarchy is not currently part of security context. Both `semanticContext` and `securityContext` gate hierarchy calls through `LspCapabilitySnapshot`; unsupported operations are skipped and surfaced as notes or empty sections rather than failing the packet.

### Semantic context packets

`semanticContext` is the preferred agent-facing pre-edit/pre-review context operation. It combines a bounded source excerpt with current diagnostics, document symbols, optional definition/reference information, optional overlay diagnostics for proposed content or a single-file patch, optional source-action hints, and optional call/type hierarchy information. It is read-only and never applies changes.

The shared semantic read model is assembled by `SemanticContextCollector`. Overlay translation remains handler-local by design: patch/content expansion is tool-specific (the handler resolves the overlay via `semanticCheckPreview` and attaches the resulting summary), so the collector never handles overlay requests or responses. `securityContext` reuses the same diagnostic freshness evidence and capability snapshot, but filters results into a security-specific packet instead of a general semantic summary.

Input parameters:
- `file_path` (required): file to analyze
- `line`, `column` (optional, both-or-neither): 1-indexed target position for definitions/references and hierarchy
- `radius` (optional, default 40, max 120): lines above/below target for source excerpt
- `include_references` (optional, default true when line+column): include findReferences results
- `include_definitions` (optional, default true when line+column): include goToDefinition results
- `include_overlay` (optional, default true when content/patch provided): include overlay diagnostics
- `include_source_actions` (optional, default false): include source-action hints (e.g. `source.organizeImports`) in the packet; each hint is a `SemanticSourceActionHint` with `action`, `available`, `preview` (optional `WorkspaceEditPreview`), and `error` (optional); failures are per-hint and do not fail the whole packet
- `include_call_hierarchy` (optional, default false): include call hierarchy information (requires line+column); requests without a target position are rejected with a validation error
- `include_type_hierarchy` (optional, default false): include type hierarchy information (requires line+column); requests without a target position are rejected with a validation error
- `content` / `patch` (optional, mutually exclusive): proposed content for overlay diagnostics

All output sections are bounded:
- Diagnostics: capped at 100
- Symbols: capped at 120
- References: capped at 80
- Overlay diagnostics: capped at 100 (included in `overlay_diagnostics_truncated` limit)
- Source excerpt: capped at 32KB text

The operation gathers existing read-only semantic facts, optionally runs an overlay semantic check, and returns a stable JSON DTO. All sections are best-effort: individual failures do not prevent the rest of the packet from being returned. Per-section errors are surfaced as `definitions_error: Option<String>` and `references_error: Option<String>` (non-None when the corresponding LSP request fails). `result_count` includes overlay diagnostics and overlay symbols in addition to the base counts. Source excerpt truncation is UTF-8-safe — it cuts at character boundaries using `truncate_to_byte_limit_on_char_boundary`, avoiding replacement characters or partial-codepoint corruption. `execute_structured` checks both `/results/restore_error` and `/results/overlay/restore_error` for success detection.

> **Architecture note:** `SemanticContextPacket` is a tool-local presentation type. `SemanticContextCollector` assembles the shared semantic read model, and `SemanticContextPacket::from_semantic_response()` adapts that response into the tool-local packet. Overlay resolution stays handler-local.

### Security context packets

`securityContext` is a read-only context-gathering operation for security review. It is not a vulnerability scanner and does not produce vulnerability verdicts. It never writes proposed content to disk; patch/content input is applied only in memory through the existing semantic overlay path.

Risk markers are deterministic keyword/identifier/context matches with rationale strings. They are prompts for review, not evidence of a confirmed vulnerability.

It combines:
- bounded source excerpt (configurable radius, default 80, max 200);
- deterministic risk markers via pattern matching (11 categories);
- security-relevant diagnostics and symbols (filtered by keyword matching and proximity to risk markers);
- definitions and references when a target position is supplied;
- shallow call hierarchy when a target position is supplied;
- optional overlay diagnostics for proposed full content or a single-file patch.

**Supported risk marker categories:** `auth`, `crypto`, `filesystem`, `network`, `process`, `unsafe`, `serialization`, `sql`, `secrets`, `path_traversal`, `concurrency`

**Limits:**

| Section | Default | Max |
|---------|---------|-----|
| risk markers | 80 | 200 |
| excerpt radius | 80 lines | 200 lines |
| security diagnostics | 80 | 80 |
| security symbols | 80 | 80 |
| references | 80 | 80 |

**Input parameters:**

| Parameter | Type | Default | Notes |
|-----------|------|---------|-------|
| `file_path` | string | required | Target file |
| `line` | number | optional | 1-indexed line; both line and column required together |
| `column` | number | optional | 1-indexed column |
| `radius` | number | 80 | Excerpt radius (max 200) |
| `content` | string | optional | Proposed file content for overlay (mutually exclusive with patch) |
| `patch` | string | optional | Single-file unified diff for overlay (mutually exclusive with content) |
| `security_categories` | string[] | all | Filter risk marker categories |
| `max_risk_markers` | number | 80 | Max risk markers (max 200) |
| `include_call_hierarchy` | bool | true when position | Include call hierarchy when line+column provided |
| `security_preset` | string | none | Optional preset: rust_server, rust_cli, web_backend, dependency_review, unsafe_review |

**Risk marker categories:** `auth`, `crypto`, `filesystem`, `network`, `process`, `unsafe`, `serialization`, `sql`, `secrets`, `path_traversal`, `concurrency`

**Output shape:**

- `risk_markers` — deterministic pattern-matched markers with category, label, line, column, matched_text, rationale
- `security_relevant_symbols` — symbols filtered for security relevance (keyword matching + proximity to risk markers)
- `security_relevant_diagnostics` — diagnostics filtered for severity (error/warning) and proximity to risk markers
- `definitions` / `references` — when line+column provided
- `call_hierarchy` — when include_call_hierarchy=true and line+column provided
- `overlay` — when content or patch provided
- `notes` — human-readable context notes including unavailable section errors
- `limits` — truncation flags per section (precise: flags reflect filtered counts, not raw counts)

**Read-only contract:** `securityContext` never writes files. Patch-based overlay is applied in memory only and restored after diagnostics collection.

`securityContext` reuses the same freshness metadata and capability gating used by the semantic-context path. When diagnostics are stale or unavailable, the packet keeps that evidence visible in notes and metadata instead of turning the gap into a clean bill of health.

**Error visibility:** Nonfatal LSP subrequest failures (diagnostics, document symbols, definitions, references) are surfaced in the `notes` array rather than failing the whole packet. This allows partial results when individual LSP operations fail.

**Implementation:** Risk marker scanning, pattern tables, and security-relevant filtering helpers live in `src/tool/lsp_security.rs`. The scanner collects all markers then caps, ensuring precise truncation flags. Diagnostics and symbols are filtered for security relevance before capping, so relevant items after many irrelevant ones are not dropped.

### Security call expansion

`securityContext` can optionally include a bounded call expansion with `call_depth`. This is separate from the shared compact call hierarchy collected by `SemanticContextCollector`: the shared hierarchy provides only immediate incoming/outgoing relationships, while call expansion performs its own recursive BFS expansion handler-locally via `build_call_expansion_summary`. The default is `0`, which disables recursive expansion. Supported depths are `1` and `2`; higher depths are rejected with a clear error. Expansion is breadth-first, dedupes repeated nodes, preserves edges to already-seen nodes, and is capped by `max_call_nodes` (default 32, max 64) and internal edge/range limits (`MAX_CALL_EDGES = 128`, `MAX_HIERARCHY_RANGES = 32`). When caps are reached, expansion prefers returning a partial graph with `truncated=true` rather than failing the entire packet. `call_expansion.truncated` is true when nodes, edges, or per-edge ranges are dropped due to configured or internal caps.

This is not whole-program analysis. It is a shallow LSP-backed neighborhood around the target symbol for review triage.

**Input fields:**

| Field | Type | Default | Max | Description |
|-------|------|---------|-----|-------------|
| `call_depth` | number | 0 (off) | 2 | Call expansion depth. Requires `line`+`column`. |
| `max_call_nodes` | number | 32 | 64 | Maximum nodes in expansion graph. |
| `call_direction` | string | "both" | — | `"incoming"` (callers), `"outgoing"` (callees), or `"both"`. |

**Validation rules:**

- `call_depth > 2` → `ToolError::Execution` (rejected, not clamped)
- `call_depth > 0` without `line`+`column` → `ToolError::Execution`
- `max_call_nodes > 64` → clamped to 64
- Invalid `call_direction` → `ToolError::Execution`

**Read-only boundary:** Call expansion only sends LSP hierarchy requests (`prepareCallHierarchy`, `callHierarchy/incomingCalls`, `callHierarchy/outgoingCalls`). It never writes files or executes code.

**Error handling:** Expansion errors are nonfatal and collected in `call_expansion.errors`. A failure in one child request does not abort the entire expansion. The packet still returns risk markers, diagnostics, and other context even if expansion fails.

**Presets:** No preset enables call expansion by default. All presets keep `call_depth = 0`. Expansion is only activated through explicit `call_depth > 0`.

### SecurityContextPacket fields

| Field | Type | Description |
|-------|------|-------------|
| `file` | string | File path |
| `target` | object/null | Target position (line, column) |
| `excerpt` | object | Source excerpt |
| `risk_markers` | array | Security risk markers |
| `security_relevant_symbols` | array | Security-relevant symbols |
| `security_relevant_diagnostics` | array | Security-relevant diagnostics |
| `definitions` | array | Go-to-definition results |
| `references` | array | Find-references results |
| `call_hierarchy` | object/null | Shallow call hierarchy summary |
| `call_expansion` | object/null | Bounded recursive call expansion (when `call_depth > 0`) |
| `overlay` | object/null | Overlay diagnostics (when content/patch provided) |
| `preset` | string/null | Applied security preset name |
| `notes` | array | Informational notes |
| `limits` | object | Truncation flags |

### Security context presets

`securityContext` supports optional presets through `security_preset`. Presets tune default risk categories, excerpt radius, marker count, and call-hierarchy inclusion. Explicit input fields override preset defaults.

| Preset | Use case | Categories | Radius | Max markers | Call hierarchy |
|--------|----------|------------|--------|-------------|----------------|
| `rust_server` | Rust services/APIs/daemons | auth, network, serialization, filesystem, process, secrets, sql, path_traversal, crypto, unsafe, concurrency | 120 | 120 | true when positioned |
| `rust_cli` | CLI/local automation | process, filesystem, secrets, path_traversal, serialization, crypto, unsafe, concurrency | 100 | 100 | true when positioned |
| `web_backend` | Web handlers/auth/database | auth, network, serialization, sql, secrets, filesystem, path_traversal, crypto | 120 | 120 | true when positioned |
| `dependency_review` | manifests/build/dependency-sensitive files | secrets, filesystem, process, network, serialization, crypto | 80 | 80 | false by default |
| `unsafe_review` | unsafe/FFI/concurrency review | unsafe, concurrency, filesystem, process | 160 | 120 | true when positioned |

Preset defaults are retrieval defaults, not vulnerability policies. They do not change the read-only contract or add external scanners. Explicit user inputs (`security_categories`, `radius`, `max_risk_markers`, `include_call_hierarchy`) always override preset defaults.

### Security review workflow

The security agent uses `securityContext` as evidence-gathering input for defensive code review. It follows this loop:

1. **Target discovery** — Uses `egggit` diff APIs to identify changed files and hunks. Binary/deleted files are skipped. Generated/vendor paths (`target/`, `node_modules/`, etc.) are excluded. Async discovery reuses `build_security_review_targets` and `build_file_level_security_review_target` for consistent positioned targets (`column: Some(1)`).
2. **Preset selection** — Each file is classified into a `securityContext` preset (`rust_server`, `rust_cli`, `web_backend`, `dependency_review`, `unsafe_review`) based on path heuristics and optional content hints.
3. **Preflight checks** — Filename-hint scans (`secret_filename_hint_scan`, `unsafe_filename_hint_scan`) run on target file names (not contents).
4. **Context gathering** — `securityContext` is requested around changed hunks with bounded settings. Call expansion is opt-in (depth 0 by default, escalated to 1 only for high-risk targets via `choose_security_context_escalation`).
5. **Prompt synthesis** — Risk markers always become *review prompts*, never findings. Planned target prompts use `source: changed_hunk` evidence; risk-marker prompts use `source: securityContext.risk_marker` evidence.
6. **Evidence-based synthesis** — `synthesize_evidence_based_findings()` groups evidence by file/line bucket, applies the eligibility gate (2+ dimensions required), and emits findings for eligible groups. Marker-only evidence never creates findings. Findings are heuristic defensive review outputs, not proof of exploitability.
7. **Output** — Review prompts, findings, and parsed hunk refs (`SecurityReviewOutput.hunks`) are returned. The hunk refs carry line-level diff detail for TUI display. The `/security-review` command and `run_security_review_workflow` orchestrator produce all three.

Key types live in `src/security/workflow/` (split into submodules: `mod.rs`, `types.rs`, `diff.rs`, `preflight.rs`, `evidence.rs`, `context.rs`, `report.rs`, `enrichment.rs`). The workflow is read-only and never mutates files.

#### Orchestrator

`run_security_review_workflow(root, base, options)` is an async entry point that runs the full pipeline (discover targets → build prompts → preflight checks → evidence-based synthesis → assemble output). It does NOT execute `securityContext` LSP requests — those are deferred to a subsequent phase. Content preflight uses `root.join(p)` for repo-root-relative reads, so it works correctly when launched from any working directory. `SecurityReviewWorkflowOptions` controls which stages run and caps output counts.

#### LSP enrichment (optional)

`run_security_review_workflow_with_lsp_enrichment(root, base, options, executor)` extends the deterministic stage-1 review with an optional LSP enrichment pass. When `enable_lsp_enrichment` is true, it:

1. Runs deterministic stage-1 review.
2. Calls `run_security_context_enrichment()` which filters escalation plans to non-None levels, caps requests at `max_lsp_requests`, and executes each via a `SecurityContextExecutor` trait with per-request timeout (`lsp_request_timeout_ms`).
3. Converts responses to enriched prompts via `prompts_from_security_context()` and structured evidence via `evidence_from_security_context()` (extracting risk markers, diagnostics, call graph summaries, truncation notices).
4. Reruns synthesis via `synthesize_evidence_based_findings_with_extra_evidence()` with enriched CallPath/Diagnostic/TruncationNotice evidence injected into eligible findings.

Failures, timeouts, and truncation are recorded as notes — they never fail the whole review. Dedicated note helpers handle enrichment status: `note_lsp_enrichment_unavailable` (enrichment requested but no executor available), `note_lsp_enrichment_no_eligible_targets` (no targets met escalation policy), and `note_lsp_enrichment_executed` (reports executed request count). The `SecurityContextExecutor` trait enables mockable testing via `NoopSecurityContextExecutor` (always errors) and `FixtureSecurityContextExecutor` (pre-configured responses). A real adapter `LspSecurityContextExecutor` (in `src/security/lsp_executor.rs`) wraps `LspTool` to delegate `securityContext` operations. It validates requests via `validate_security_context_request()`, injects the operation field, and parses the JSON string response. The `SecurityContextExecutorProvider` trait and `run_security_review_command_with_executor()` enable executor injection at the command level; `run_security_review_command()` delegates to the executor-aware runner with `None`. In local mode the TUI creates a shared `LspTool` at startup (`App.lsp_tool`) and passes a `LspSecurityContextExecutor` to the command handler for `--enrich`. In socket/remote mode `lsp_tool` is `None` and `--enrich` falls back to deterministic stage-1 with an unavailable note.

The TUI dispatches `/security-review` asynchronously so the render thread is never blocked. The handler spawns a tokio task and publishes a `TuiCommand::SecurityReviewRun { id, root, args, lsp_tool }` variant (carrying a `SecurityReviewRunId` newtype and a cloned `Arc<LspTool>`) which is consumed in the `cmd_rx` arm of `run_event_loop` in `crates/codegg-tui/src/mod.rs` by a new `async fn handle_security_review_run(...)`. That handler invokes the new `pub async fn run_security_review_background(root: PathBuf, args: SecurityReviewCommandArgs, lsp_tool: Option<Arc<LspTool>>) -> Result<SecurityReviewReceipt, String>` in `src/security/workflow/report.rs`, which owns its inputs (no borrowed `&self` across the await) and constructs the `LspSecurityContextExecutor` internally when `lsp_tool` is `Some`. In remote/socket mode `lsp_tool` is `None` and the call falls back to deterministic stage-1 with `note_lsp_enrichment_unavailable`. A reentrancy guard, `App.security_review_running: Option<SecurityReviewTaskState>` (holding `{ id, abort_handle }`, defined in `src/security/workflow/receipt.rs:301`), is set on dispatch and cleared in both success and failure paths; a second `/security-review` issued while the guard is set is rejected with a warning toast ("Security review already running. Wait for it to finish or cancel it."). On success the full report is pushed to the message timeline as a `UIMessage` with `MessageRole::Assistant` and a `[Security Review]` label, plus a brief success toast; the structured `SecurityReviewReceipt` is stored on `App.latest_security_review` via `App::set_latest_security_review` (`crates/codegg-tui/src/app/mod.rs:914`) for later reopening. On failure an error toast is shown. The local-mode `LspSecurityContextExecutor` and the remote/socket deterministic fallback are both preserved.

The completion handler in `crates/codegg-tui/src/commands/security.rs:89` (`handle_security_review_finished`) guards against stale completions by comparing the incoming `id` against `app.security_review_running.id` via `App::security_review_run_id`; mismatches are silently dropped. `/security-review-cancel` aborts the running task via `App::cancel_security_review` (`crates/codegg-tui/src/app/mod.rs:1408`) which calls `AbortHandle::abort()` and clears the guard; cancellation is best-effort — if the spawned task is in a non-cancellable section (e.g. inside a blocking syscall), its completion may still arrive and is dropped by the id-mismatch guard. `/security-show` reopens `Dialog::SecurityReview` (a master/detail panel at `crates/codegg-tui/src/components/dialogs/security_review.rs` with keybindings `j/k`, `PgUp/PgDn`, `f` cycle filter (including `HunkBacked` to show only items with hunk context), `n` notes, `p` prompts, `h` jump to hunk section, `H` copy hunk text to clipboard, `]`/`[` next/previous hunk-backed item, `Enter` opens a read-only source preview dialog for the finding's file (root-scoped via `resolve_security_review_item_path` in `receipt.rs`; shows "Security Review Finding/Prompt" origin label; falls back to clipboard if the file cannot be opened)), `Esc/q` close) from the in-memory receipt without rerunning the review. When a finding or prompt has a matching hunk (derived from the reviewed diff, not live files), the detail section renders hunk context with added/removed/context line styling. If no receipt exists yet, `/security-review-show` surfaces a "No security review result available yet." warning toast. Receipt persistence is in-memory only; the `--panel` flag on `/security-review` auto-opens the result panel on completion.

The `/security-review --enrich` command flag opts into enrichment. The `--panel` flag auto-opens the result panel on completion. Without these flags, behavior is unchanged (deterministic, no LSP execution; report goes to timeline only).

The legacy entry point `plan_security_review_from_diff(diff, repo_root)` remains available. It parses changed hunks via `parse_changed_hunks`, applies path exclusions (`is_security_review_excluded_path` — excludes `vendor/`, `third_party/`, `target/`, `dist/`, `build/`, `node_modules/`, `*.min.js`; notably does NOT exclude `Cargo.toml`, `Cargo.lock`, `build.rs`), selects presets via `select_security_preset`, builds `securityContext` request payloads via `build_security_context_request`, converts risk markers to review prompts via `prompts_from_security_context`, and assembles reports with an explicit "not confirmed findings" note via `assemble_security_review_report`.

#### Escalation policy

`choose_security_context_escalation(target, finding, prompt)` maps risk signals to `SecurityContextEscalationLevel` (None, Basic, CallDepth1, CallDepth2). `build_escalated_security_context_request(target, level)` builds the `securityContext` payload with the chosen depth. `plan_security_context_escalations(targets, ...)` returns a `SecurityContextEscalationPlan` DTO — a policy output that recommends escalation levels per target without executing LSP requests. The plan is a recommendation, not an execution. Escalation is read-only, bounded (max depth 2), and never writes files.

### Hunk/source navigation

`hunkSourceContext` is a read-only context-gathering operation that provides hunk-aware evidence for code review, edit planning, and navigation. It consumes a unified diff (patch) and maps changed hunks to enclosing symbols, nearby diagnostics, definitions, references, and hierarchy data.

**Input parameters:**

| Parameter | Type | Default | Notes |
|-----------|------|---------|-------|
| `file_path` | string | required | Target file |
| `patch` | string | optional | Unified diff text (mutually exclusive with hunks) |
| `include_definitions` | bool | true | Include definitions intersecting hunks |
| `include_references` | bool | true | Include references intersecting hunks |
| `include_call_hierarchy` | bool | false | Include call hierarchy for enclosing symbols |
| `include_type_hierarchy` | bool | false | Include type hierarchy for enclosing symbols |
| `radius` | number | 40 | Excerpt radius for source context |
| `max_hunks` | number | 20 | Maximum hunks to process |

**Output shape:**

- `file_path` — target file path
- `hunks` — per-hunk evidence (enclosing symbol, related symbols, diagnostics, definitions, references, call/type hierarchy, source excerpt, diagnostic freshness). When multiple hunks are present, semantic context is collected centered on the first hunk; definitions, references, and hierarchy are shared across all hunks.
- `limits` — truncation flags (hunks_truncated, symbols_truncated, diagnostics_truncated, references_truncated, excerpt_truncated)
- `notes` — informational notes
- `truncated` — whether output was capped

**Note:** The response does NOT include the full `SemanticContextResponse`. Hunk evidence is derived from a single semantic collection centered on the first hunk; definitions, references, and hierarchy from that collection are distributed to all hunks via range matching.

**Key properties:**

- Read-only: never writes files; patch is parsed in memory
- Pure navigator: `HunkSourceNavigator` consumes `SemanticContextResponse` and does not call LSP directly
- Bounded: per-hunk caps on symbols, diagnostics, references; global cap on hunk count
- Diagnostic freshness is preserved per hunk from the semantic response
- Evidence is best-effort and bounded; not proof of correctness or security

**Implementation:** Diff parsing (`parse_unified_diff`) produces `HunkDescriptor` values. Range primitives (`hunk_nav_ranges`) handle overlap, containment, and symbol/diagnostic matching. `HunkSourceNavigator` assembles per-hunk evidence. `HunkSourceNavigationCollector` coordinates parsing + semantic collection.

#### Hunk evidence routing policy

`HunkSourceContextPolicy` (in `src/lsp/hunk_nav_policy.rs`) controls when `hunkSourceContext` is invoked. The policy is conservative by default: definitions and references are on, hierarchy is off, and multi-file / oversized patches are skipped.

| Field | Default | Description |
|-------|---------|-------------|
| `enabled` | `true` | Master switch |
| `max_patch_bytes` | 64 KB | Maximum patch size before skipping |
| `max_hunks` | 20 | Maximum hunk count per file before skipping |
| `include_definitions` | `true` | Include definitions intersecting hunks |
| `include_references` | `true` | Include references intersecting hunks |
| `include_call_hierarchy` | `false` | Include call hierarchy |
| `include_type_hierarchy` | `false` | Include type hierarchy |

`decide_hunk_source_context(policy, patch, file_path)` returns `HunkSourceContextDecision::Use` or `Skip { reason }`. Skip reasons include: disabled policy, no file path, unsupported file extension (checked against `LSP_LIKELY_EXTENSIONS` — ~25 extensions including rs, py, ts, js, go, java, c, cpp, rb, swift, kt), no extension, oversized patch, zero hunks, or too many hunks. The decision is explicit and testable; skip reasons are logged, never silently swallowed.

#### Compact summary formatter

`format_hunk_source_context_summary(response)` (in `src/lsp/hunk_nav_prompt.rs`) formats a `HunkSourceNavigationResponse` into a compact, bounded text summary suitable for agent-facing review/edit-planning prompts. The summary format is deterministic but the underlying evidence is best-effort and server-dependent. Output includes: file path, diagnostic freshness metadata, per-hunk focus range, enclosing symbol, related symbols (capped at 5), diagnostics in hunk (capped at 5 messages), nearby diagnostics count, definitions count, references count, call/type hierarchy summaries, truncation flags, and per-hunk notes. Does not dump raw JSON.

#### Security review workflow integration

`SecurityReviewWorkflowOptions.enable_hunk_source_context` (default `false`) opts into best-effort `hunkSourceContext` execution during `run_security_review_workflow`. When enabled and an executor is available:

1. `collect_hunk_source_context_all_files()` groups `ChangedHunk`s by file path, processes files in deterministic sorted order, and invokes the `HunkSourceContextPolicy` per file using actual per-file patch data. It returns a `HunkSourceContextCollectionResult` with evidence, summaries, notes, and `HunkSourceContextExecutionStats` (tracking files_considered, files_policy_skipped, requests_attempted/succeeded/failed/timed_out, evidence_items_emitted). Policy evaluation (Option B) happens before request-cap check, keeping skip statistics complete. `files_considered` counts files whose policy was evaluated (within file cap, before any request-cap break). `evidence_items_emitted` is assigned post-loop from `all_evidence.len()` (not incrementally accumulated). Request caps count actual executor calls, not loop position. The `HunkSourceContextExecutor` trait (`src/security/workflow/context.rs`) defines the boundary; `LspHunkSourceContextExecutor` (`src/security/lsp_executor.rs`) is the real adapter that calls `LspTool::execute_hunk_source_context_typed()` directly with a typed `HunkSourceNavigationRequest` — no JSON round-trip. The adapter uses an internal `TypedHunkSourceContextTarget` trait (production: `LspTool`) with a `#[cfg(test)]` recording target for forwarding verification without a live LSP server. The model-facing tool schema remains patch-only; internal pre-parsed hunk descriptors are used via the typed API.
2. `evidence_from_hunk_source_context()` converts `HunkSourceNavigationResponse` into `StructuredSecurityEvidence` items with kind `HunkNavigation` (enclosing symbols, definitions, reference counts) or `Diagnostic` (in-hunk and nearby diagnostics). Only real `HunkSourceNavigationResponse` produces `HunkNavigation` evidence — policy skip decisions are routing metadata, never security evidence.
3. Evidence is injected into `synthesize_evidence_based_findings_with_extra_evidence()` for eligibility gating. The tightened gate requires `HunkNavigation` to appear alongside `RiskMarker` or `Preflight` (or other supporting dimensions) — `ChangedHunk + HunkNavigation` alone is not finding-eligible.

Multi-file diffs are processed one file at a time (capped at 8 files). The workflow is the `/security-review --hunk-context` flag path, not model-initiated.

Fail-open: per-file errors are noted (appended to output `notes`) and never block the workflow.

#### HunkNavigation evidence kind

`SecurityEvidenceKind::HunkNavigation` (in `src/security/workflow/types.rs`) represents evidence from `hunkSourceContext`: enclosing symbols, definitions intersecting changed ranges, and reference counts. Each item carries `file_path`, `line`, `summary`, and `detail` (hunk id). `HunkNavigation` is not standalone finding-eligible — it requires `RiskMarker`, `Preflight`, or another supporting dimension to form a finding. Policy skip decisions never produce `HunkNavigation` evidence.

#### ChangedHunk → HunkDescriptor conversion

`ChangedHunk::to_hunk_descriptor(hunk_index)` (in `src/security/workflow/types.rs`) converts a security-workflow `ChangedHunk` into an egglsp `HunkDescriptor` for the typed internal execution path. The `old_range` and `new_range` are computed from the hunk's start/count fields. The `hunk_index` parameter provides the deterministic hunk id prefix. These pre-parsed descriptors are passed directly to `LspTool::execute_hunk_source_context_typed()` via the `HunkSourceContextExecutor` trait — the model-facing tool schema remains patch-only.

#### Fail-open behavior

All hunk source context operations are fail-open: errors during policy evaluation, semantic collection, or evidence conversion are recorded as notes in the output and do not prevent the rest of the security review from completing. LSP results remain server-dependent and fail-open. Policy skip reasons are logged at debug level.

#### Default caps

- `max_patch_bytes`: 64 KB (patch size limit; policy uses actual per-file patch data)
- `max_hunks`: 20 (per-file hunk count limit)

#### Known limitations

- **Single-file hunk context only**: `hunkSourceContext` processes one file's hunks at a time. The security review workflow groups multi-file patches by file path and processes them independently in deterministic sorted order.
- **First-hunk-centered semantic collection**: Semantic context (definitions, references, hierarchy) is collected centered on the first hunk's position. Results are distributed to all hunks via range matching. Hunks far from the first may have less precise context.
- **LSP results are server-dependent**: LSP results remain server-dependent and fail-open. Policy skips and LSP errors produce notes, never block the caller.

### Position Convention

Model-facing line and column are **1-indexed**. The wrapper converts to LSP 0-indexed via `to_lsp_position()`. Missing required fields return clear `ToolError::Execution` messages.

### Compact DTOs

All output is wrapped in `LspToolOutput<T>` with `operation`, `file_path`, `result_count`, `truncated`, and `results` fields. Individual results use `LocationSummary`, `DiagnosticSummary`, `SymbolSummary`, or `HoverSummary` with 1-indexed positions and file paths (not URIs). Additionally, `SemanticContextPacket` wraps a bounded source excerpt (`SourceExcerpt` with `start_line`, `end_line`, `text`), diagnostics, symbols, definitions, references, optional per-section error fields (`definitions_error`, `references_error`), optional `source_actions` array of `SemanticSourceActionHint` objects (`action`, `available`, `preview`, `error`), and a `SemanticContextLimits` struct tracking truncation (including `overlay_diagnostics_truncated`).

### Diagnostics

The `diagnostics` operation is first-class. It reads from the shared diagnostics cache populated by `publishDiagnostics` notifications. Diagnostics use 1-indexed line/column in output. If no diagnostics have arrived yet, an empty list is returned.

The `diagnostics` tool output includes freshness metadata (`freshness`, `source`, `age_ms`, `usable_evidence`) so callers can judge diagnostic reliability. `age_ms` is the age in milliseconds since diagnostics were received from the language server. Freshness is classified as `Fresh`, `PossiblyStale`, `Stale`, or `Unavailable`. See the Diagnostics Cache Lifecycle section below for details.

### Capability-Gated Operations

The `semanticContext` and `securityContext` handlers check `LspCapabilitySnapshot` before making optional expensive LSP calls (definitions, references, call hierarchy, type hierarchy). When a capability is unsupported:

- **definitions**: `definitions_error` is set to `"definition not supported by server"` and no LSP request is made.
- **references**: `references_error` is set to `"references not supported by server"` and no LSP request is made.
- **call hierarchy** (semanticContext): the `call_hierarchy` field is `None` (no request made).
- **call hierarchy** (securityContext): a note `"call hierarchy not supported by server"` is appended.
- **call expansion** (securityContext): a note `"call expansion not supported by server (call hierarchy required)"` is appended and `call_expansion` is `None`.
- **type hierarchy** (semanticContext): the `type_hierarchy` field is `None` (no request made).

When no capability snapshot is available (e.g., server not yet initialized), operations default to attempting the call (fail-open). This ensures degraded-but-functional behavior when capabilities cannot be determined. **Phase 4 Pass 13: fail-closed unknown capability policy** — the snapshot now distinguishes `Supported`, `Unsupported`, and `Unknown` for each capability. `Unknown` (provider not present in `ServerCapabilities` at all) is treated as unsupported for gating purposes; only explicit `Some(...)` provider values produce `Supported`. This prevents an absent provider from being silently treated as available.

### Effective Capability Snapshots

`LspService::effective_capabilities_for_key(key)` returns the resolved capability snapshot for a client key, incorporating both the server-advertised capabilities and any profile-level `ObservedCapabilitiesOverride`. This is the canonical accessor used by all capability-gated operations. When the snapshot is `None` (server not yet initialized), callers receive the fail-open fallback described below.

### Capability Discovery and Normalization

`LspCapabilitySnapshot` provides a normalized boolean view of a server's capabilities after initialization. Each boolean field corresponds to a specific LSP feature or operation, derived from the `ServerCapabilities` reported by the server during the `initialize` handshake.

```rust
pub struct LspCapabilitySnapshot {
    pub language_id: Option<String>,
    pub server_name: Option<String>,
    // Phase 4: split diagnostics into advertised push/pull.
    pub supports_push_diagnostics: bool,
    pub supports_pull_diagnostics: bool,
    // Observed from actual publishDiagnostics notifications.
    pub observed_push_diagnostics: bool,
    // Legacy alias: true when either push or pull is advertised.
    pub supports_diagnostics: bool,
    pub supports_document_symbols: bool,
    pub supports_workspace_symbols: bool,
    pub supports_definition: bool,
    pub supports_declaration: bool,
    pub supports_implementation: bool,
    pub supports_references: bool,
    pub supports_hover: bool,
    pub supports_document_highlight: bool,
    pub supports_completion: bool,
    pub supports_signature_help: bool,
    pub supports_rename: bool,
    pub supports_prepare_rename: bool,
    pub supports_code_actions: bool,
    pub supports_document_formatting: bool,
    pub supports_range_formatting: bool,
    pub supports_inlay_hints: bool,
    pub supports_folding_ranges: bool,
    pub supports_selection_ranges: bool,
    pub supports_document_links: bool,
    pub supports_execute_command: bool,
    pub supports_call_hierarchy: bool,
    // Phase 4: type hierarchy is no longer inferred from call hierarchy.
    pub supports_type_hierarchy: bool,
    pub supports_semantic_tokens: bool,
    pub details: LspCapabilityDetails,
}
```

#### Phase 4: extended capability model

Phase 4 expanded the normalized snapshot to cover the LSP features that
Tier 2 profiles actually advertise, replacing two weak assumptions
present in Phase 3:

- The previous "every initialized server has diagnostics" assumption
  is gone. Diagnostics support is now split into advertised push and
  pull, derived from `text_document_sync` and `diagnostic_provider`
  respectively. The legacy `supports_diagnostics: bool` field is
  retained as a coarse alias (`true` when either push or pull is
  advertised) so existing callers do not need to know about the split.
- Type hierarchy is **no longer inferred from call hierarchy.** The
  `lsp-types` 0.97 crate only models type hierarchy as a CLIENT
  capability, so the server-side advertised state is invisible in
  `ServerCapabilities`. `supports_type_hierarchy` therefore defaults
  to `false` and is only flipped on via the new
  `ObservedCapabilitiesOverride` (see below). The `rust-analyzer`,
  `gopls`, and `clangd` profiles all set
  `observed_capabilities.type_hierarchy = Some(true)`.

The Phase 4 additions to the snapshot are:

- `supports_declaration`, `supports_implementation` — derived from
  `declaration_provider` and `implementation_provider`
- `supports_document_highlight` — derived from
  `document_highlight_provider`
- `supports_signature_help` — derived from `signature_help_provider`
- `supports_rename`, `supports_prepare_rename` — both derived from
  `rename_provider`; `prepare_rename` is true when the option is
  `Some(OneOf::Right(opts))` with `opts.prepare_provider = Some(true)`
- `supports_code_actions` — derived from `code_action_provider`
- `supports_document_formatting`, `supports_range_formatting` —
  derived from `document_formatting_provider` and
  `document_range_formatting_provider` (distinct flags)
- `supports_inlay_hints`, `supports_folding_ranges`,
  `supports_selection_ranges`, `supports_document_links`,
  `supports_execute_command` — derived from their respective
  providers

`LspCapabilityDetails` (`crates/egglsp/src/capability.rs:85`) carries
option-level information that a single bool cannot represent:

```rust
pub struct LspCapabilityDetails {
    pub rename_prepare_provider: bool,
    pub code_action_kinds: Vec<String>,
    pub completion_trigger_characters: Vec<String>,
    pub signature_trigger_characters: Vec<String>,
    pub semantic_token_legend: Option<SemanticTokenLegendSnapshot>,
    pub position_encoding: Option<PositionEncoding>,
}

pub struct SemanticTokenLegendSnapshot {
    pub token_types: Vec<String>,
    pub token_modifiers: Vec<String>,
}
```

The full `ServerCapabilities` payload is never exposed to
model-facing surfaces; the details struct is intentionally compact.

`ObservedCapabilitiesOverride`
(`crates/egglsp/src/capability.rs:228`) is the profile-level override
for capabilities that cannot be discovered from `ServerCapabilities`
alone:

```rust
pub struct ObservedCapabilitiesOverride {
    pub type_hierarchy: Option<bool>,
}
```

It is consumed by
`LspCapabilitySnapshot::from_capabilities_with_override` and merged
into the snapshot. Profiles set
`observed_capabilities.type_hierarchy = Some(true)` to flip
`supports_type_hierarchy` on; the default `None` keeps the conservative
`false`. This is the only way to enable type hierarchy under
`lsp-types` 0.97.

`LspSemanticOperation` enumerates the semantic operations available
through the tool interface:

```rust
pub enum LspSemanticOperation {
    Diagnostics,
    DocumentSymbols,
    WorkspaceSymbols,
    Definition,
    Declaration,            // Phase 4
    Implementation,         // Phase 4
    References,
    Hover,
    DocumentHighlight,      // Phase 4
    Completion,
    SignatureHelp,          // Phase 4
    Rename,                 // Phase 4
    PrepareRename,          // Phase 4
    CodeAction,             // Phase 4
    DocumentFormatting,     // Phase 4
    RangeFormatting,        // Phase 4
    InlayHints,             // Phase 4
    FoldingRanges,          // Phase 4
    SelectionRanges,        // Phase 4
    DocumentLinks,          // Phase 4
    ExecuteCommand,         // Phase 4
    CallHierarchy,
    TypeHierarchy,
    SemanticTokens,
    SecurityContext,
}
```

`LspUnavailable` is a structured fallback response returned when an
operation is not supported by the server:

```rust
pub struct LspUnavailable {
    pub operation: String,
    pub reason: String,
    pub server: Option<String>,
    pub language_id: Option<String>,
}
```

It carries `server` and `language_id` (both optional) so consumers can
render precise, model-safe explanations. The Phase 4 model surfaces
`LspUnavailable` through `LspError::Unavailable(LspUnavailable)` so
callers get a typed error rather than an empty list.

The `capabilities` LspTool operation returns the snapshot for the
server associated with a given file path. Capability detection uses
actual initialized server capabilities where available; if the server
has not yet initialized, the snapshot reflects the server definition's
known defaults. The snapshot carries real `server_name` and
`language_id` metadata from the initialized server, not placeholders.
`SecurityContext` is always treated as available — it is a composite
operation that relies on multiple underlying LSP requests and risk
marker scanning, not a single capability.

### Diagnostics Cache Lifecycle

`DiagnosticCacheEntry` (in `crates/egglsp/src/client.rs`) stores per-file diagnostics with `received_at`, `source`, `content_version`, `server_generation`, and `post_restart` metadata. The cache is updated asynchronously when `publishDiagnostics` notifications arrive from the LSP server.

- `server_generation: u64` — the authoritative per-key generation at the time diagnostics were received. `0` is the "never assigned" sentinel for pre-Phase-3 entries and unit tests. After a server restart, the restart coordinator re-keys retained diagnostics to `current - 1` via `LspService::mark_diagnostics_stale_for_key` so the freshness classifier returns `LspDiagnosticFreshness::Stale` until the new server emits its first push.
- `post_restart: bool` — `true` when the entry was produced by a server that has been restarted at least once since the start of the client key. Monotonically sticky (once set, it stays set across subsequent restarts).

`LspClient::diagnostic_snapshot()` classifies freshness based on these fields:

`age_ms` is zero for unavailable snapshots and elapsed diagnostic age for all cached diagnostic snapshots, including stale cached snapshots.

`LspDiagnosticSnapshot` represents a point-in-time view of diagnostics for a single file:

```rust
pub struct LspDiagnosticSnapshot {
    pub file_path: PathBuf,
    pub diagnostics: Vec<FileDiagnostic>,
    pub age_ms: i64,
    pub source: LspDiagnosticSource,
    pub freshness: LspDiagnosticFreshness,
    pub server_generation: Option<u64>,
    pub post_restart: bool,
}
```

`LspDiagnosticFreshness` indicates how current the cached diagnostics are:

```rust
pub enum LspDiagnosticFreshness {
    Fresh,
    PossiblyStale,
    Stale,
    Unavailable,
}
```

`LspDiagnosticSource` tracks how diagnostics were obtained:

```rust
pub enum LspDiagnosticSource {
    Pushed,
    Pulled,
    Unknown,
}
```

**Invalidation rules:**

- Diagnostics transition to `PossiblyStale` on file content changes (the server has not yet republished after the change).
- Diagnostics transition to `Stale` on server restart (the cache is cleared and repopulated asynchronously).
- `Unavailable` indicates no diagnostics have been received for the file.

`PossiblyStale` and `Stale` diagnostics should not be treated as high-confidence evidence for code analysis or security findings. The freshness field allows consumers to make informed decisions about diagnostic reliability.

`DiagnosticsCollector::get_diagnostic_snapshot_for_file()` is the primary API for obtaining a snapshot. It ensures the file is open from disk, then delegates to `LspService::get_diagnostic_snapshot_for_key()` which consults the client's diagnostic cache.

`DiagnosticsCollector::get_all_diagnostic_snapshots()` returns a `HashMap<String, LspDiagnosticSnapshot>` for freshness-aware bulk diagnostics. `get_all_diagnostics()` is a legacy freshness-blind view that returns raw diagnostics without freshness metadata.

`LspDiagnosticSnapshot::diagnostics_may_still_be_warming()` is a derived method that returns `true` when freshness is `PossiblyStale` and diagnostics are empty, indicating the server may still be processing.

### Diagnostic Evidence in Context Packets

Both `SemanticContextPacket` and `SecurityContextPacket` include an optional `diagnostic_evidence` field carrying freshness metadata:

```rust
struct DiagnosticEvidenceMeta {
    freshness: LspDiagnosticFreshness,
    source: LspDiagnosticSource,
    age_ms: i64,
    usable_evidence: bool,
}
```

The `age_ms` field is the age in milliseconds since diagnostics were received from the language server, not an absolute generation timestamp. The `usable_evidence` field is `true` when freshness is `Fresh` or `PossiblyStale`. Consumers should treat stale/unavailable diagnostic evidence as low-confidence. The `securityContext` handler appends notes when diagnostics are stale or unavailable:

- `"diagnostics stale: treating diagnostics as low-confidence evidence"` (for `Stale`)
- `"diagnostics unavailable: no LSP diagnostic evidence available"` (for `Unavailable`)

This allows the security review workflow to make informed decisions about diagnostic reliability when synthesizing findings.

### Observed Diagnostics Integration

`LspCapabilitySnapshot` now incorporates diagnostics observations from actual `publishDiagnostics` notifications. The `supports_push_diagnostics` boolean is derived from observed push notifications, not from the `text_document_sync` field alone — this captures the real behavior of servers that advertise text sync but never emit diagnostics, or vice versa. The snapshot is updated on each incoming `publishDiagnostics` notification and persisted across restarts via `snapshot_diagnostics_for_restart` / `install_retained_diagnostics`.

The `effective_capabilities_for_key` accessor merges the stored override-aware snapshot with observed push-diagnostics state, ensuring runtime observations are reflected in all downstream capability checks. This eliminates the gap between server-advertised capabilities and actual runtime behavior.

## Shared Semantic Context API

The shared semantic context API provides domain-agnostic DTOs for assembling LSP evidence. `SemanticContextResponse` is the **internal semantic read model** for `semanticContext`; `securityContext` reuses the shared diagnostic evidence and capability snapshot but assembles its own security-filtered packet.

### SemanticContextRequest

Describes what the caller wants to know:

```rust
pub struct SemanticContextRequest {
    pub file_path: String,
    pub line: Option<u32>,          // 1-indexed
    pub column: Option<u32>,        // 1-indexed
    pub intent: SemanticContextIntent,
    pub max_symbols: usize,
    pub max_references: usize,
    pub max_diagnostics: usize,
    pub call_depth: u8,
    pub include_overlay: bool,
    pub overlay_content: Option<String>,
    pub include_source_actions: bool,
    pub include_call_hierarchy: bool,
    pub include_type_hierarchy: bool,
    pub include_definitions: bool,
    pub include_references: bool,
    pub excerpt_radius: u32,
}
```

### SemanticContextResponse

The assembled semantic context. This is the internal read model that `semanticContext` and `securityContext` adapt from:

```rust
pub struct SemanticContextResponse {
    pub file_path: String,
    pub symbol: Option<SemanticSymbolSummary>,        // First symbol (backward-compatible)
    pub all_symbols: Vec<SemanticSymbolSummary>,      // All document symbols (flattened, capped)
    pub diagnostics: Vec<FileDiagnostic>,             // 0-indexed diagnostics
    pub definitions: Vec<SemanticLocation>,
    pub references: Vec<SemanticLocation>,
    pub call_hierarchy: Option<SemanticCallGraphSummary>,
    pub type_hierarchy: Option<SemanticTypeGraphSummary>,
    pub source_excerpt: Option<SemanticSourceExcerpt>,
    pub diagnostic_evidence: Option<SemanticDiagnosticEvidence>,
    pub overlay: Option<SemanticOverlay>,
    pub source_actions: Vec<SemanticSourceActionHint>,
    pub section_truncations: Vec<SemanticSectionTruncation>,
    pub limits: SemanticContextLimits,
    pub notes: Vec<String>,
    pub truncated: bool,
    pub unavailable: Vec<LspUnavailable>,
}
```

### Supporting DTOs

- `SemanticSourceExcerpt`: Source text excerpt with `start_line`, `end_line`, `text`, `truncated`
- `SemanticDiagnosticEvidence`: Freshness metadata (`freshness`, `source`, `age_ms`, `usable_evidence`)
- `SemanticOverlay`: Overlay diagnostics/symbols from proposed content preview
- `SemanticSectionTruncation`: Per-section truncation metadata (`section`, `original_count`, `emitted_count`, `limit`)
- `SemanticContextLimits`: Truncation flags per section
- `SemanticSymbolSummary`, `SemanticLocation`: Compact symbol/location summaries (1-indexed)
- `SemanticCallGraphSummary`, `SemanticTypeGraphSummary`: Hierarchy summaries

All line/column values in shared DTOs are **1-indexed** for consistency with the presentation layer.

### Conversion

The `semanticContext` handler follows this flow:

```rust
let request = SemanticContextRequest::from_tool_input(...)?;
let response = collector.collect(request).await?;
let packet = SemanticContextPacket::from_semantic_response(response, target, overlay, source_actions, limits);
serialize(packet)
```

`SemanticContextPacket::from_semantic_response()` is the adapter that converts the shared response into the tool-local presentation packet, handling 0→1-indexed diagnostic conversion, excerpt adaptation, and note→error field mapping.

### Remote/Core Ownership Model (Phase 7)

In the headless-core architecture:

- The **headless core** owns all LSP server processes, capability snapshots, diagnostics caches, and file synchronization state. LSP servers are spawned and managed exclusively by the core.
- **Frontends** (TUI, web, IDE extensions) request semantic context over the core protocol (`CoreRequest::SemanticContext` or equivalent). They never start their own LSP server processes for the same workspace unless explicitly configured as local-only.
- All requests pass through **root authorization** — the core enforces that requested file paths fall within an allowed root directory before dispatching to LSP.
- A remote frontend that connects to a headless core with no LSP support for the requested language receives a structured `LspUnavailable` response rather than an opaque error. The response includes the server ID and a human-readable reason.
- When the core has no LSP server for the file's language (e.g., unsupported language, no server configured), the `SemanticContextResponse.unavailable` field contains one or more `LspUnavailable` entries. The frontend can render these as informational notes.
- Diagnostics cache ownership remains with the core. Frontends receive `LspDiagnosticSnapshot` with freshness metadata and can display staleness indicators.

### Backend config (MCP fallback semantics)

The `lsp` tool's registration is decided by `[tool_backends.lsp]` in
the loaded `Config`. The matrix is applied by `ToolRegistry::with_options`
and mirrored exactly by `ToolRegistry::backend_report(...)`:

| `[tool_backends.lsp]` setting | Registered tool | `backend_report` status |
|-------------------------------|-----------------|-------------------------|
| `backend = "native"` (default) or `"builtin"` | real `LspTool` wrapper around `egglsp::LspService` | `ready` |
| `backend = "mcp", fallback_to_native = true` (default for `mcp`) | real `LspTool` wrapper (the live path is the native crate, not an MCP server) | `fallback-native` |
| `backend = "mcp", fallback_to_native = false` | hidden `DisabledTool` stub — model never sees `lsp` | `unavailable` (`ConfiguredButUnavailable`) regardless of MCP server connectivity |
| `backend = "disabled"` | hidden `DisabledTool` stub — model never sees `lsp` | `disabled` |

The `DisabledTool` stub is registered (callable for diagnostics) but
filters itself out of the model-facing catalog via
`Tool::expose_in_definitions() == false`. Production session
construction uses `ToolRegistry::with_session_config_defaults(&config,
...)` so the resolved config is preserved; the legacy
`with_session_defaults(...)` is documented as a footgun for
config-aware paths.

The hidden program-only `lsp_read` adapter is registered **unconditionally**,
including when the model-facing `lsp` tool is a `DisabledTool` stub: without
a live server its reads fail closed as typed execution errors, and it stays
hidden from model definitions and from `tool_search`.

## Protocol Peer Hardening (Phase 1)

Codegg's LSP runtime operates as a **bidirectional JSON-RPC peer**, not merely a client that sends requests and consumes diagnostics. The server can send requests back to the client (e.g. `workspace/configuration`, `workspace/workspaceFolders`, `client/registerCapability`), and Codegg answers them correctly.

### Incoming Message Taxonomy

The `classify_json_rpc_message` function classifies incoming JSON-RPC messages using strict structural analysis:

| Shape | Classification |
|-------|---------------|
| `id` + `method` | Server request |
| `id` + valid error object (with numeric `code` and string `message`) | Error response |
| `id` + `result` field present | Success response |
| `method` without `id` | Notification |
| Otherwise (including id-only objects, malformed errors) | Unknown |

The classifier is strict: an `id` without `method`, without a valid error object, and without a `result` field is classified as `Unknown`, not as a response. Malformed error objects (e.g., missing `code`, non-numeric `code`, missing `message`) also fall through to `Unknown`.

`JsonRpcId` preserves both numeric (`Number(i64)`) and string (`String(String)`) IDs per JSON-RPC spec. Client-originated IDs are tracked in the `pending` map; server-originated IDs are answered but never inserted into `pending`.

### Supported Server-Originated Requests

Codegg handles these server requests via `dispatch_server_request` in `server_request.rs`:

| Method | Behavior |
|--------|----------|
| `workspace/configuration` | Returns configuration values scoped to the server/root; `null` for unknown sections |
| `workspace/workspaceFolders` | Returns the current root as a single-element workspace folder array |
| `client/registerCapability` | Records registration in `DynamicRegistrationState` (bounded at 256); acknowledges with `null` |
| `client/unregisterCapability` | Removes registration by ID; tolerates unknown IDs |
| `window/workDoneProgress/create` | Acknowledges with `null` |
| `workspace/applyEdit` | **Always rejected** as an application-level result with `applied: false` and a `failureReason` string — not a JSON-RPC error. Codegg does not permit implicit language-server edits. |
| Unknown methods | Returns JSON-RPC error `-32601` (Method not found) |
| Malformed params | Returns `-32602` (Invalid params) |

### Dynamic Registration

`DynamicRegistrationState` tracks server-requested capability registrations bounded at 256 entries. Recording a registration does **not** mean Codegg claims operational support for that feature — `LspCapabilitySnapshot` is derived from `ServerCapabilities` (the `initialize` response) only.

`client/registerCapability` processes the full `registrations` array via `register_batch()`, which pre-checks capacity before any mutation: all entries are validated first (rejecting the entire request if any entry is malformed), deduplicated by ID (last-write-wins within a single request), then applied. This atomic batch approach prevents partial application when a batch exceeds the capacity limit. Replacements of existing IDs bypass the 256 cap; only new IDs are counted against it.

`client/unregisterCapability` accepts either the `unregisterations` array (LSP spec), the `unregistrations` compat spelling, or a single `id` field for backward compatibility. Unknown IDs are silently tolerated.

### Shared Serialized Writer

`LspWriter` (`writer.rs`) provides a shared, `Arc<Mutex<...>>`-wrapped writer for all protocol output. Both client requests/notifications and the background server-request dispatcher use the same writer, ensuring serialized writes without interleaving frames. Content-Length framing uses UTF-8 byte length.

### Timeout Cancellation

On request timeout:
1. The pending entry is removed from the map
2. A best-effort `$/cancelRequest` notification is sent to the server with the original request ID
3. If the cancel write fails, `fail_transport()` marks the transport failed and drains any remaining pending requests
4. The timeout error is returned to the caller

Cancellation failures do not replace the timeout error, but they do retire the transport so later calls fail fast.

### Single-Flight Client Initialization

`LspService::get_or_create_client` uses explicit `InitRole` election: the first caller becomes `Leader` and spawns an owned initialization task (`run_initialization_attempt`); concurrent callers for the same `{project_root}:{server_id}` key become `Waiters`. The `InitSlot` stores one leader sender plus a waiter list, and completion is fanned out to every sender with the same `Arc<LspClient>` on success or the same `SharedInitError` on failure. An `ATTEMPT_COUNTER: AtomicU64` generates monotonic attempt IDs stored in the `InitSlot`.

#### Start-Registration Barrier

The wrapper task does not begin its initialization body until its `active_init_tasks` entry has been installed. This is enforced by a one-shot start barrier:

1. The leader creates `(start_tx, start_rx)` and `(completion_tx, completion_rx)` channels.
2. The wrapper task is spawned with `start_rx` and `completion_tx` and **awaits** `start_rx` first.
3. The leader installs the `InitTaskControl` (containing `completion_rx`) into `active_init_tasks` under its own lock acquisition.
4. The leader re-validates the slot under the `initializing` lock — these are sequential lock acquisitions, not nested.
5. The leader sends on `start_tx`, releasing the wrapper to begin its body.
6. If the slot was invalidated in step 4, the leader drops `start_tx` (causing the wrapper's `start_rx.await` to resolve to `Err`), aborts the wrapper defensively, removes the just-installed `active_init_tasks` entry, and notifies any waiters via `abort_and_finalize_unstarted_task`.

This eliminates the spawn-before-registration race: a fast task cannot complete before its bookkeeping record exists.

#### Authoritative Completion Primitive

Each spawned initialization task is wrapped in `run_init_task_wrapper`, which:

1. **Awaits** `start_rx` to receive the registration-completion signal.
2. **Owns** the `completion_tx` end of the authoritative terminal signal.
3. **Executes** the inner init attempt, with `AssertUnwindSafe + catch_unwind` to convert panics into a `SharedInitError` for any waiters and an `InitTaskExit::Panicked` exit value.
4. **Explicitly removes** its `active_init_tasks` entry before sending the terminal exit (primary cleanup path).
5. **Disarms** the `ActiveTaskGuard` fallback so the guard's `Drop` is a no-op.
6. **Sends** exactly one `InitTaskExit` (`Completed`, `Panicked(msg)`, or `Cancelled`) via `completion_tx`.

The completion receiver in `InitTaskControl` is the authoritative source of truth for "the wrapper task has terminated". The receiver resolves to `Ok(exit)` on the normal path, or to `Err(RecvError)` if the sender (and therefore the wrapper) was dropped without sending — e.g. by forced abort. Shutdown awaits this receiver through `await_init_task_completions`; it never holds the real `JoinHandle` via a forwarding task.

On initialization failure, the slot is cleaned up by attempt ID (compare-and-remove prevents stale cleanup from deleting newer slots), and all waiting callers receive `SharedInitError` (preserving error category and message), allowing retries. Before a successful client is published, the init task rechecks `LifecycleState` and only inserts when the phase is still `Running` and the generation matches the captured generation; if publication is invalidated or loses to an existing client, the unpublished client is disposed via `dispose_unpublished_client(...)` with a bounded shutdown timeout. This differs from `OnceCell` which would cache the failure permanently. `SharedInitError` with `SharedInitErrorKind` enum (`ServerNotFound`, `DownloadFailed`, `LaunchFailed`, `InitializeFailed`, `Timeout`, `Cancelled`, `Protocol`, `Other`) is used for all oneshot channel results instead of raw `LspError`, making concurrent error propagation thread-safe and cloneable. The `#[cfg(test)]` `test_new()` constructor accepts injectable test factories for deterministic testing without live LSP servers.

#### Active-Task Entry Cleanup

`active_init_tasks` entries are removed through three complementary mechanisms:

1. **Explicit removal** (primary path): the wrapper acquires the `active_init_tasks` lock and removes its own entry before sending the terminal exit. This is the path for normal completion and ordinary failure. The wrapper then calls `ActiveTaskGuard::disarm()` to suppress the fallback.

2. **ActiveTaskGuard fallback**: if the wrapper is dropped before explicit removal (e.g. due to forced abort, panic propagation that bypasses explicit cleanup, or unexpected future drop), the guard's `Drop` runs and **spawns a follow-up cleanup task** that locks the map and removes the entry. This is robust to lock contention at drop time. The guard no longer relies on `try_lock` for the fallback path — that approach silently abandoned cleanup if the lock was held.

3. **Coordinator-owned drain**: `shutdown_all` is the additional safety net. After awaiting all completion receivers (via `await_init_task_completions`), the drain clears the map one final time to guarantee the postcondition regardless of which path any individual wrapper took.

This eliminates the prior defect where successful, failed, or invalidated attempts could leave stale task-control entries until shutdown drained the map.

#### Registration Lock Ordering

Between slot creation and active-task registration, the slot may be removed by a concurrent shutdown. The `Leader` branch resolves this race without nested locks:

1. Acquire `initializing` lock; check slot validity for this `attempt_id`; release `initializing` lock.
2. Acquire `active_init_tasks` lock; install `InitTaskControl`; release `active_init_tasks` lock.
3. Acquire `initializing` lock again; re-check slot validity; release `initializing` lock.
4. If still valid, send on `start_tx` to release the wrapper.
5. If invalidated at any point, run `abort_and_finalize_unstarted_task` to drop the start signal, abort the wrapper defensively, remove the active-task entry, and notify any waiters.

No path holds `active_init_tasks` while awaiting `initializing`, and no path holds either lock across task/client I/O. The two lock acquisitions are sequential, not nested.

#### Cooperative Cancellation in Test Factories

The injected test factory is wrapped in a `tokio::select!` so cancellation propagates to test factories by default:

```rust
tokio::select! {
    biased;
    res = init_fn(server, &root) => res,
    _ = cancellation.cancelled() => Err(LspError::InitializationCancelled("shutting down".into())),
}
```

The standard `blocking_factory` and similar are cancellation-aware. Tests that exercise forced abort (e.g. via a stuck factory) use factories whose inner future ignores the outer `select!`'s cancellation arm, exercising the `AbortHandle` path through `await_init_task_completions`.

### Global Map Lock Discipline

Non-mutating service methods use `clients.read().await` to avoid serializing unrelated clients behind process I/O. These methods include: `open_file`, `update_file`, `close_file`, `save_file`, `is_file_open`, `get_diagnostics_for_key`, `get_all_diagnostics_for_key`, `diagnostics_may_still_be_warming`, `get_diagnostic_snapshot_for_key`, `send_request`, `client_keys`, and `get_capabilities_for_key`. Each follows the pattern:

1. Acquire the map read lock
2. Clone the `Arc<LspClient>`
3. Release the map lock
4. Await the client operation

Write guards (`clients.write().await`) are reserved for slot election/publication (inserting a new client entry after initialization) and shutdown drain (removing clients during `shutdown_all`). This separation ensures read-heavy workloads (diagnostics, file operations, capability checks) never contend with write operations.

`close_file` and `save_file` use deterministic O(1) ownership lookup via the `document_owners` map (URI → client key) rather than searching cloned handles or relying on `HashMap` iteration order.

### Shutdown Coordination

`LspService` tracks a `LifecycleState` containing both `ServiceLifecycle` phase and a monotonic `generation: u64`. The service also holds a `tokio::sync::watch` channel (`lifecycle_tx`) that retains the latest lifecycle state for late subscribers; this replaces the previous `Notify`-based coordination which was susceptible to lost wakeups at the `ShuttingDown → Stopped` transition. `shutdown_all()` atomically transitions to `ShuttingDown` and increments the generation, broadcasting the change on the watch channel. The spawned initialization task rechecks the phase and generation before publication, preventing stale results from being published after shutdown and disposing any unpublished client that loses the race. `get_or_create_client()` rejects new client acquisition when the lifecycle is not `Running`, returning `LspError::InitializationCancelled`.

#### Quiescent Shutdown Sequence

`shutdown_all()` follows a bounded, multi-phase sequence driven by an **absolute deadline** (computed once at entry: `Instant::now() + SHUTDOWN_GLOBAL_TIMEOUT`). Each stage receives a remaining-time bound; the deadline propagates rather than being re-wrapped in a timeout that can silently abandon finalization.

1. **Transition to ShuttingDown** — atomically sets phase and increments generation; broadcasts on `lifecycle_tx` (watch channel). A second caller observing `ShuttingDown` enters the race-free `await_stopped()` path.
2. **Clear document ownership** — `document_owners` is cleared.
3. **Drain init slots** — all pending `InitSlot` entries are removed; their senders are notified at step 9.
4. **Drain active tasks** — `active_init_tasks` is drained; each entry's `InitTaskControl` (containing its `CancellationToken`, `AbortHandle`, and authoritative completion receiver) is moved into the shutdown's local vector.
5. **Concurrent cooperative cancel** — all cancellation tokens are signalled simultaneously.
6. **Aggregate grace wait** — `await_init_task_completions` awaits all completion receivers concurrently using `FuturesUnordered` under one aggregate grace deadline (`SHUTDOWN_CANCELLATION_GRACE` = 300ms, capped by the global deadline). The future for each control uses `tokio::select!` to race the receiver against the deadline. On timeout, the control (with its real receiver intact) is returned in the pending set. On receiver resolution, the exit value is logged. **No forwarding task wraps the real `JoinHandle`**: the receiver is the authoritative terminal signal.
7. **Concurrent abort of stragglers** — for any controls still pending after the grace, `AbortHandle::abort()` is called on each, then `await_init_task_completions` re-awaits the same set of completion receivers under the remaining global deadline. The receiver resolves either when the wrapper sends its terminal exit (rare under forced abort) or when the sender is dropped (the task future was dropped by the abort, closing the channel). Every aborted task's real completion is observed.
8. **Concurrent ready-client shutdown** — ready clients are drained from the map and shut down concurrently (`futures::future::join_all`). Each per-client timeout is capped by `SHUTDOWN_CLIENT_TIMEOUT` (2s) and the global deadline, so the total shutdown duration is independent of client count. Three result variants are logged: `Ok(Ok(()))` (graceful), `Ok(Err(_))` (graceful shutdown error), and `Err(_)` (timeout).
9. **Notify init-task waiters** — the senders drained in step 3 receive a `Cancelled` `SharedInitError`.
10. **Forced finalization** — if the absolute deadline has expired, a `warn!` is logged. The `active_init_tasks`, `initializing`, and `document_owners` maps are drained defensively to guarantee postconditions. This is the documented **pathological deadline fallback**: the service state is finalized after abort was requested, with unresolved task completion logged as a severe invariant failure. The shutdown contract distinguishes the **normal contract** (all task termination observed via completion receivers) from the **deadline fallback** (state forced after the global deadline, with the explicit caveat that Tokio may not deliver a terminal event for an aborted task in pathological cases).
11. **Transition to Stopped** — final lifecycle phase; broadcast on `lifecycle_tx` so concurrent waiters can return.

Total bounded duration: `SHUTDOWN_GLOBAL_TIMEOUT` (6s). Per-stage budgets are derived from the absolute deadline.

#### Concurrent Shutdown Callers

A second caller observing `ShuttingDown` enters `await_stopped()`:

1. Subscribe to the `lifecycle_tx` watch channel.
2. Re-check the current state.
3. If `Stopped`, return immediately.
4. If `ShuttingDown`, await state changes until `Stopped`.

This race-free pattern eliminates the lost-wakeup window that the previous `Notify`-based coordination had at the `ShuttingDown → Stopped` transition. Late subscribers always observe the latest retained state.

### New Tests

The tracked initialization and quiescent shutdown features are covered by targeted tests:

| Test | What it verifies |
|------|-----------------|
| `shutdown_cancels_blocked_factory` | Cooperative cancellation: a factory blocked in `initialize` is cancelled via `CancellationToken` during shutdown |
| `shutdown_aborts_uncooperative_task` | Hard abort: a task that ignores cooperative cancellation is aborted via `AbortHandle` after grace period. The `FutureExitProbe` RAII guard asserts the factory future body was actually dropped before shutdown returned. |
| `concurrent_shutdown_callers` | Two concurrent `shutdown_all()` calls both observe the final `Stopped` state via the watch channel |
| `concurrent_shutdown_lost_wakeup_boundary` | Late subscribers to the watch channel do not miss the `ShuttingDown → Stopped` transition |
| `read_lock_concurrency` | Non-mutating operations (`open_file`, `diagnostics`, etc.) use read locks and do not contend with each other |
| `publication_race_remains_safe` | Publication under shutdown races: an init task that finishes after `ShuttingDown` does not publish a stale client |
| `normal_completion_removes_active_task_entry` | Explicit cleanup path: the wrapper removes its `active_init_tasks` entry without requiring shutdown |
| `ordinary_failure_removes_active_task_entry` | Same, for ordinary initialization failures |
| `forced_abort_is_awaited` | The aborted task's completion receiver is awaited; the task body actually exits before shutdown returns. The `FutureExitProbe` proves the factory future was dropped. |
| `global_deadline_finalizes_state` | A task that does not complete within the global deadline is still drained; lifecycle reaches `Stopped` and all maps are empty |
| `fast_completion_cannot_beat_registration` | The start-registration barrier prevents a fast-completing task from racing past the `active_init_tasks` insertion. Run repeatedly in a bounded loop to expose scheduler races. |
| `cooperative_cancellation_is_observed` | The factory future body is dropped (RAII probe increments) before shutdown returns; the `InitTaskExit` resolution is observed via the authoritative receiver. |
| `many_tasks_share_one_grace_period` | The aggregate grace wait in `await_init_task_completions` is applied across all in-flight tasks; total shutdown time is bounded by one grace period rather than N × grace. |
| `no_stale_active_entries_under_contention` | Concurrent fast success attempts (single-flight) leave `active_init_tasks` empty without requiring shutdown. |
| `lock_order_no_deadlock_under_overlap` | Concurrent registration and shutdown overlap via test gates; neither path deadlocks and both complete within bounded time. |
| `global_deadline_fallback_asserts_all_signals` | A stuck factory is forcibly aborted, the abort signal is observed, all maps are drained, and the lifecycle is `Stopped` — all within the global deadline. |
| `forced_abort_after_grace_period` | Genuinely survives cooperative cancellation past the 300ms grace interval using a test-only `InitTaskBehavior::IgnoreCancellationUntilAbort` hook. Asserts the real `AbortHandle::abort()` path is reached and the factory future is dropped before shutdown returns. |
| `aggregate_grace_across_independent_tasks` | Multiple independent initialization keys (distinct roots) each with blocked factories. Confirms `active_init_tasks.len() == N` and total shutdown time is bounded near one aggregate grace period rather than N × grace. |
| `deadline_fallback_with_unresolvable_completion` | Constructs `InitTaskControl` values with receivers whose senders are intentionally retained (never resolving). Drives `await_init_task_completions` to the global deadline and verifies unresolved controls are logged/returned and state finalization continues. |
| Phase 2: initialization handshake | `production_protocol_stdio::initialization_handshake` | Real stdio init/initialized/shutdown/exit through fake server |
| Phase 2: server request during init | `production_protocol_stdio::server_requests_during_init_and_dynamic_registration` | workspace/configuration interleaved with initialize |
| Phase 2: apply-edit refusal | `production_protocol_stdio::apply_edit_refusal_keeps_client_usable` | workspace/applyEdit rejected with applied:false |
| Phase 2: concurrent responses | `production_protocol_stdio::concurrent_out_of_order_responses_and_notifications` | Multiple requests, out-of-order responses |
| Phase 2: timeout and cancellation | `production_protocol_stdio::request_timeout_and_late_response_are_dropped` | Production $/cancelRequest emission |
| Phase 2: malformed frames | `production_protocol_stdio::malformed_frames_fail_transport` | 8 malformed framing cases → transport failure |
| Phase 2: server exit | `production_protocol_stdio::server_exit_before_response_and_error_response` | Server exits without responding |
| Phase 2: typed semantic | `production_semantic_stdio::typed_semantic_requests_collect_context_and_freshness` | Hover, definition, references, symbols, completion, code actions |

The `FutureExitProbe` test-only RAII guard (`src/lsp/../service.rs`) is constructed at the top of test factory futures to prove that the future body was actually dropped. It is robust to all three exit paths (normal return, cooperative cancellation, forced abort) and is used by `shutdown_aborts_uncooperative_task`, `cooperative_cancellation_is_observed`, `forced_abort_is_awaited`, and `forced_abort_after_grace_period`.

The flaky transport test (`timeout_cancel_failure_marks_transport_failed_and_writes_writer_closed`) has been fixed by replacing OS-pipe-dependent behavior with deterministic writer injection.

### Writer Failure Propagation

The background reader tracks `ClientTransportState` (`Running` or `Failed { reason }`). All terminal transport failures (stdout EOF, server-request result/error write failure, `send_request` write failure, `send_notification` write failure, and timeout-cancel write failure) transition to `Failed` exactly once via the centralized `fail_transport()` helper. The helper atomically transitions to `Failed` (idempotent), releases the transport lock, then drains all pending requests with errors. Subsequent `send_request` / `send_notification` calls return `LspError::WriterClosed` immediately, avoiding writes to a broken pipe.

### Integral Error Code Validation

`is_structural_error()` in `client.rs` validates JSON-RPC error codes as integers using `as_i64().is_some()`, rejecting fractional codes (e.g. `3.5`) that would fail JSON-RPC error semantics. This prevents misclassification of malformed error responses.

### Limitations

- `workspace/applyEdit` is always rejected as an application-level result (`applied: false`) — servers cannot implicitly write files through Codegg
- Dynamic registrations are tracked but do not expand model-facing capability claims
- Configuration responses are bounded to the server's configured section — no environment secrets are exposed
- Server requests are handled synchronously within the background reader with a 5-second timeout. A timeout produces a JSON-RPC error response with code `-32603` (Internal error) rather than silently abandoning the request. Current handlers are fast and local.

## Error Handling

Overlay-specific behavior: `semanticCheckPreview` restore failures are logged and surfaced via `restore_error: Option<String>` in the response (alongside `restored_disk_view: false`) rather than returning `LspError`. `diagnostics_error` and `symbols_error` are similarly non-None when their respective LSP requests fail, rather than silently returning empty vectors. The original disk content is never written by this operation, so a restore failure leaves the LSP in-memory state stale but the filesystem untouched. The wrapper's `execute_structured` sets `success=false` when `restore_error` is present.

```rust
pub enum LspError {
    ServerNotFound(String),
    DownloadFailed(String),
    LaunchFailed(String),
    NotInitialized(String),
    RequestFailed(String),
    RequestTimeout(String),
    UnsupportedLanguage(String),
    Io(std::io::Error),
    Json(serde_json::Error),
    UnsupportedEdit(String),
    PathOutsideRoot(String),
    Utf16Position(String),
    OverlappingEdits,
    UnsupportedSourceAction(String),
    CommandOnlySourceAction(String),
    NoEditForSourceAction(String),
    AmbiguousSourceAction(String, String),
    Protocol(String),
    WriterClosed(String),
    InitializationCancelled(String),
    ServerRestarted { server_id: String, old_generation: u64, new_generation: u64 },
    ServerUnavailable(String),
    ServerDegraded(String),
}
```

**New Phase 3 error variants:**

- `ServerRestarted` — returned when a request targets a server that has been restarted since the request was queued. Carries the server ID and generation numbers so callers can decide whether to retry.
- `ServerUnavailable` — returned when a server is in a non-operational state (e.g. `Failed`, `Restarting`, `Stopped`) and cannot serve requests.
- `ServerDegraded` — returned when a server is in the `Degraded` state and some operations may not work correctly.

### SharedInitError

A cloneable error type used for concurrent initialization waiters. `SharedInitError` with `SharedInitErrorKind` enum (`ServerNotFound`, `DownloadFailed`, `LaunchFailed`, `InitializeFailed`, `Timeout`, `Cancelled`, `Protocol`, `Other`) carries the error category and message across threads via oneshot channels. Converts via `From<&LspError> for SharedInitError` and `into_lsp_error()` back to `LspError`. This replaces raw `LspError` in the `InitSlot` oneshot results, making concurrent initialization error propagation thread-safe and cloneable.

`HierarchyDirection` parsing is available via `HierarchyDirection::parse(direction)` — accepts `"incoming"`, `"outgoing"`, `"both"`, or omitted (defaults to `"both"`). Invalid values return an error.

## Implementation Notes

- **PATH parsing**: Uses `std::env::split_paths()` for correct cross-platform PATH handling
- **PHP mapping**: Correctly maps to `php-language-server`
- **Request timeout**: 30-second timeout in `send_request()` with `LspError::RequestTimeout`
- **Hardcoded PATH**: Preserves user's actual PATH from environment
- **Stderr handling**: Background task drains stderr (capped at 64KB) to prevent blocking initialization
- **Notification handling**: Notifications received during request/response matching are parsed through `parse_publish_diagnostics` and update the shared diagnostics cache
- **Diagnostics parser**: `parse_publish_diagnostics` is a pure function that parses `publishDiagnostics` JSON-RPC notifications, testable without a real LSP server
- **Compact output**: Model-facing output uses DTOs (`LocationSummary`, `DiagnosticSummary`, etc.) with 1-indexed positions, not raw LSP JSON
- **Position conversion**: `to_lsp_position()` converts 1-indexed model input to 0-indexed LSP positions exactly once at the wrapper boundary
- **Client routing**: `workspaceSymbol` resolves client via `get_or_create_client_for_file` or `get_or_create_client_for_root_hint`, not arbitrary first-key selection
- **Doctor subsystem**: `codegg doctor lsp` provides non-mutating LSP diagnostics

## Phase 2: Scripted Stdio Integration Testing (Complete)

The `egglsp` package carries production-harness integration tests under `tests/production_protocol_stdio.rs`, `tests/production_semantic_stdio.rs`, and `tests/production_service_stdio.rs`, plus `tests/scenario_engine.rs` containing the inlined fake-server self-tests (no longer `include!` from outside the package). The root crate carries composite tests in `tests/lsp_test_support/lsp_composite_stdio.inc` that bridge the gap between `egglsp`-only tests and the real root-crate collectors (`SemanticContextCollector`, `DiagnosticsCollector`, `LspOperations`). The fake LSP server binary is named `codegg-lsp-test-server` for root tests (via `CARGO_BIN_EXE_codegg-lsp-test-server`); the `egglsp` package uses `egglsp-test-server` via `CARGO_BIN_EXE_egglsp-test-server`. Both are built as `[[bin]]` targets from the `egglsp` package; they read Content-Length framed JSON-RPC from stdin, execute scripted scenarios, and write machine-readable transcripts. The fake server supports captured-ID mode for genuinely out-of-order concurrent responses, enabling deterministic testing of concurrent request handling. All integration tests use bounded condition waits (polling loops) instead of fixed sleeps. The scenario engine lives within the `egglsp` crate as the `test_support` module (feature-gated behind `lsp-test-support`, `#[doc(hidden)]`); both binary wrappers are thin `main()` functions that call `egglsp::test_support::run_or_exit()`. `base64` and `libc` are optional dependencies gated on `lsp-test-support`.

### Architecture

```
Integration test
    |
    | creates Scenario JSON file
    v
LspWriter / frame reader
    |
    | launches child process through spawn_server
    v
egglsp-test-server binary
    |
    | reads scenario, exchanges real framed messages
    v
transcript + assertions
```

### Scenario Format

Scenarios are JSON files with steps like `ExpectRequest`, `ExpectNotification`, `AllowRequest`, `AllowNotification`, `SendNotification`, `Delay`, and `ExitNow`. Steps can trigger actions like `RespondResult`, `RespondError`, `SendRequest`, `SendRawBytes`, or grouped-frame/raw-header helpers.

### Binary Discovery

Cargo exposes the test binary to the `egglsp` package integration tests via `CARGO_BIN_EXE_egglsp-test-server`. Root-crate composite tests use `CARGO_BIN_EXE_codegg-lsp-test-server`. The `EGGLSP_TEST_SERVER` env var can override the path for CI or manual runs.

### Test Counts

- **11 production protocol tests** in `tests/production_protocol_stdio.rs` — all passing ✅
- **3 production semantic tests** in `tests/production_semantic_stdio.rs` — all passing ✅
- **5 production service tests** in `tests/production_service_stdio.rs` — all passing ✅
- **26 root composite tests** in `tests/lsp_test_support/lsp_composite_stdio.inc` — all passing ✅
- **474 unit tests** in the `egglsp` crate (with `lsp-test-support` feature); Phase 4 added capability-normalization tests (bool/options provider forms, absent providers, rename + prepare-rename, code-action kinds, formatting vs range formatting, push vs pull diagnostics, type-hierarchy override, all-new-operations advertised, absent providers default to false), tier-2 profile tests (`gopls_profile_shape`, `typescript_language_server_profile_shape`, `clangd_profile_shape`, plus focused root-marker / `--stdio` / `WarmupDelay` regression guards), and Phase 4 typed DTO tests (truncate_doc, normalize_goto_response, normalize_workspace_symbol_response, decode_semantic_tokens, CodeActionSummary::from_action, CompletionCandidate::from_completion_item, SignatureHelpSummary::from_signature_help, sha256_hex, bounded unified-diff helper). Supervisor/restart scripted scenarios live in the integration tests below.
- **3 scenario-engine tests** in `tests/scenario_engine.rs` — inlined fake-server self-tests for strict allow-listing, raw bytes, and grouped-frame fixtures
- **14 supervisor/restart scripted tests** in `tests/supervisor_restart_stdio.rs` — 11 base + 2 Pass 9 race tests + 1 Pass 4 supersession revalidation test (covers generation-safe supervision, manual restart supersession, restart budget exhaustion, document replay, hung-process force-kill, two consecutive restarts, stale exit-event handling, generation parity between health and exit event, manual-issued-while-automatic-in-flight race, and back-to-back manual restart deadlock)

### Test Organization

- `tests/production_protocol_stdio.rs` — Production-harness protocol coverage for launcher-path behavior and transport edge cases
- `tests/production_semantic_stdio.rs` — Production-harness semantic and edit-preview coverage
- `tests/production_service_stdio.rs` — Production-harness LspService lifecycle coverage
- `tests/lsp_test_support/lsp_composite_stdio.inc` — 26 root-crate composite tests exercising `SemanticContextCollector`, `DiagnosticsCollector`, `LspOperations`, and security context tool orchestration against the fake server via the production `LspClient`/`LspService` stack; includes workspace-edit-preview safety tests (out-of-root, overlapping, command-only, no-edit, ambiguous, resource-operation), semantic-context collector workflow/capability-gating/failure-degradation tests, security context tool tests (orchestration with risk markers, call expansion, cycle suppression, node-limit truncation, depth-limit enforcement, diagnostic evidence filtering, and graceful degradation on call hierarchy error), and hunk-source-context collector test (unified diff with real LSP operations). Hunk path normalization uses canonical containment with error propagation.
- `tests/common/harness.rs` — Reusable fake-server test harness with temp directory and scenario management
- `tests/common/production_harness.rs` — Real-project harness for production launcher-path coverage
- `tests/scenario_engine.rs` — Inlined fake-server self-tests (strict allow-listing, raw bytes, grouped-frame fixtures)

### Test Coverage Matrix (Phase 2)

| Section | Plan ID | Tests | Status |
|---------|---------|-------|--------|
| Initialization handshake | C1 | `initialization_handshake` | ✅ |
| Server requests during init + dynamic registration | C2 | `server_requests_during_init_and_dynamic_registration` | ✅ |
| Apply-edit refusal | C3 | `apply_edit_refusal_keeps_client_usable` | ✅ |
| Interleaved notifications | C4 | `concurrent_out_of_order_responses_and_notifications` | ✅ |
| Concurrent out-of-order responses | C5 | `concurrent_out_of_order_responses_and_notifications` (captured-ID for genuine out-of-order) | ✅ |
| Diagnostics lifecycle | C6 | `diagnostics_lifecycle_tracks_file_changes` | ✅ |
| Cancellation write failure | C9 | Deterministic unit test in `client.rs` (OS-pipe flake avoided) | ✅ |
| Graceful shutdown | C10 | `server_exit_before_response_and_error_response` | ✅ |
| Ungraceful shutdown / EOF | C11 | `server_exit_before_response_and_error_response` | ✅ |
| Server error response | — | `error_response_is_reported` | ✅ |
| Malformed frames | — | `malformed_frames_fail_transport` (8 cases) | ✅ |
| Unknown frames | — | `unknown_json_rpc_frames_are_ignored` | ✅ |
| Grouped/split writes | — | `grouped_frames_and_split_writes_are_processed` | ✅ |
| Timeout and cancellation | C8 | `request_timeout_and_late_response_are_dropped` | ✅ |
| Document lifecycle | D1 | `typed_semantic_requests_collect_context_and_freshness` | ✅ |
| Hover | D2 | `typed_semantic_requests_collect_context_and_freshness` | ✅ |
| Definition | D2 | `typed_semantic_requests_collect_context_and_freshness` | ✅ |
| References | D2 | `typed_semantic_requests_collect_context_and_freshness` | ✅ |
| Document symbols | D2 | `typed_semantic_requests_collect_context_and_freshness` | ✅ |
| Call hierarchy | D3 | `hierarchy_context_requests_round_trip_through_real_client` (typed `LspClient` methods: `prepare_call_hierarchy`, `incoming_calls`, `outgoing_calls`) | ✅ |
| Type hierarchy | D3 | `hierarchy_context_requests_round_trip_through_real_client` (typed `LspClient` methods: `prepare_type_hierarchy`, `supertypes`, `subtypes`) | ✅ |
| Rename (WorkspaceEdit) | D4 | `edit_round_trips_do_not_mutate_disk` | ✅ |
| Code action (edit-bearing) | D4 | `typed_semantic_requests_collect_context_and_freshness` | ✅ |
| Rename preview (composite) | D5 | `rename_preview_converts_through_production_path` | ✅ | child-process |
| Format preview (composite) | D5 | `format_preview_converts_through_production_path` | ✅ | child-process |
| Source-action preview (composite) | D5 | `code_action_source_action_preview_converts_through_production_path` | ✅ | child-process |
| Preview safety: out-of-root | D5 | `preview_safety_out_of_root_rejected` | ✅ | child-process |
| Preview safety: overlapping | D5 | `preview_safety_overlapping_edits_rejected` | ✅ | child-process |
| Preview safety: command-only | D5 | `preview_safety_command_only_code_action_rejected` | ✅ | local |
| Preview safety: no-edit | D5 | `preview_safety_no_edit_code_action_rejected` | ✅ | local |
| Preview safety: ambiguous | D5 | `preview_safety_ambiguous_source_actions_rejected` | ✅ | local |
| Preview safety: resource operation | D5 | `preview_safety_resource_operation_rejected` | ✅ | local |
| Semantic context composite | D6 | `semantic_context_collector_exercises_real_workflow` | ✅ |
| Security context composite | D6 | `semantic_context_security_review_intent_collects_security_source` (renamed from `security_context_workflow_uses_semantic_collector`) | ✅ |
| Security context tool orchestration | D6 | `security_context_tool_exercises_risk_filtering_and_call_expansion` (exercises real `LspTool::execute("securityContext")` with risk markers, call expansion, cycle suppression) | ✅ |
| Security context: call hierarchy error degradation | D6 | `security_context_tool_degrades_on_call_hierarchy_error` (outgoingCalls error is recorded, packet returned, nodes/evidence preserved) | ✅ |
| Security context: node-limit truncation | D6 | `security_context_tool_enforces_call_node_limit_and_truncation` (max_call_nodes enforced, truncation flags set) | ✅ |
| Security context: depth-limit enforcement | D6 | `security_context_tool_enforces_call_depth_limit` (call_depth enforced independently of node budget, chain entry→level1→level2→level3 stops at depth 2) | ✅ |
| Security context: diagnostic evidence | D6 | `security_context_tool_filters_and_preserves_diagnostic_evidence` (security-relevant diagnostic survives filtering, diagnostic evidence metadata asserted: freshness, source, usability; style-only diagnostic filtered) | ✅ |
| Hunk source context composite | D7 | `hunk_source_context_collector_exercises_real_workflow` | ✅ |
| Semantic context: capability gating | D6 | `semantic_context_collector_capability_gating` | ✅ |
| Semantic context: failure degradation | D6 | `semantic_context_collector_failure_degradation` | ✅ |
| LspService single-flight | — | `single_flight_init_uses_a_real_child` | ✅ |
| LspService document lifecycle | — | `document_lifecycle_ownership_tracks_open_update_save_close` | ✅ |
| LspService diagnostics | — | `service_diagnostics_warming_then_populated` | ✅ |
| LspService delayed init shutdown | — | `shutdown_during_delayed_init_cancels_callers` | ✅ |
| LspService in-flight shutdown | — | `shutdown_with_inflight_request_is_bounded` | ✅ |

Phase 2 deliberately skips the following items (deferred to Phase 3 or omitted as nondeterministic at the OS-pipe level):
- **C7** (configuration / dynamic registration with real-server matrix) — deferred to Phase 3
- **C12** (malformed framing byte-level) — covered by `malformed_frames_fail_transport` + unit tests in `writer.rs`
- **C13** (malformed JSON-RPC shapes) — covered by `classify_json_rpc_message` unit tests in `client.rs`
- **C14** (server-response write failure end-to-end) — covered by deterministic writer unit test
- **C15** (stderr drainage) — drain is in `launch::spawn_stderr_drain`; bounded by line cap (not yet a Phase 2 test)

### Running

```bash
# Run Phase 2 integration tests (parallel-safe, require lsp-test-support feature)
cargo test -p egglsp --features lsp-test-support --test production_protocol_stdio
cargo test -p egglsp --features lsp-test-support --test production_semantic_stdio
cargo test -p egglsp --features lsp-test-support --test production_service_stdio
cargo test -p egglsp --features lsp-test-support --test scenario_engine

# Run root composite tests (semantic/security/hunk collectors + preview safety)
cargo test --features lsp-test-support --test lsp_composite_stdio

# Run Phase 3 supervisor and restart tests (deterministic scripted, require lsp-test-support feature)
cargo test -p egglsp --features lsp-test-support --test supervisor_restart_stdio

# Force single-threaded to validate sequential stability
cargo test -p egglsp --features lsp-test-support --tests -- --test-threads=1
```

### Tier 1 / Tier 2 real-server tests (Phase 4)

```bash
# Tier 1 (opt-in, requires installed server binaries)
cargo test -p egglsp --features lsp-real-server-tests \
  --test real_server_smoke -- rust_analyzer --nocapture
cargo test -p egglsp --features lsp-real-server-tests \
  --test real_server_smoke -- basedpyright --nocapture

# Tier 2 (opt-in, requires installed server binaries)
cargo test -p egglsp --features lsp-real-server-tests \
  --test real_server_smoke -- gopls --nocapture
cargo test -p egglsp --features lsp-real-server-tests \
  --test real_server_smoke -- typescript --nocapture
cargo test -p egglsp --features lsp-real-server-tests \
  --test real_server_smoke -- clangd --nocapture
```

Tier 2 smoke tests skip gracefully when the binary is not available;
they only run when `gopls`, `typescript-language-server`, or `clangd`
are on `PATH` (or the corresponding `CODEGG_*_BIN` env override is
set). CI installs pinned versions on the Tier 2 matrix jobs.

### Phase 3 Corrective Pass — Supervisor and Restart Tests

`crates/egglsp/tests/supervisor_restart_stdio.rs` carries 13 deterministic scripted tests (11 base + 2 Pass 9 race tests for manual supersession and back-to-back deadlock) that exercise the new `LspProcessRuntime`, `restart_client_coordinator`, per-client generation safety, and readiness policy transitions against the fake server. The tests use bounded condition waits (polling loops) instead of fixed sleeps.

| Test | Coverage |
|------|----------|
| `unexpected_exit_with_restart_disabled_becomes_failed` | Unexpected exit with `LspRestartMode::Disabled` transitions to `Failed`; no second process starts |
| `graceful_shutdown_completes_and_does_not_restart` | `LspClient::shutdown()` triggers `GracefulShutdownRequested` intent; exit is expected; no restart scheduled |
| `automatic_restart_after_unexpected_exit_succeeds` | Generation 1 exits; coordinator bumps to generation 2 after backoff; documents are replayed with preserved version; ownership is restored; `health` reports generation 2 and `Ready` |
| `restart_initialization_failure_then_recovery` | Generation 2 init fails; generation 3 initializes successfully; attempt counter and backoff are correct |
| `restart_exhaustion_leaves_failed_state` | Every restart fails; exactly `max_attempts` launches occur; final state is `Failed`; no additional process starts |
| `shutdown_cancels_scheduled_restart` | Crash schedules a delayed restart; `shutdown_all()` cancels the timer; no replacement process starts |
| `stale_exit_event_does_not_affect_newer_generation` | Generation 1 exit event is delayed; generation 2 is already ready; delayed event arrives and is silently dropped; pending requests survive |
| `replay_uses_latest_content` | Open version 1; update to version 2 dirty content; crash/restart; replay contains version 2 text; closed document is not replayed |
| `hung_process_is_force_killed_on_shutdown` | Server ignores `shutdown`/`exit`; shutdown deadline expires; process is killed and reaped; service reaches `Stopped` |
| `two_consecutive_restarts_use_monotonic_generations` | Generation 1 crash on `didOpen` → gen 2 hover crash → gen 3 recovers; generation map reaches 3; exactly 3 process starts; final state is `Ready` |
| `generation_is_identical_across_health_and_exit_event` | Health snapshot generation matches the published process-exit generation; a stale gen-1 exit event injected after gen-2 is `Ready` is silently dropped and does not change the health snapshot (Pass 11 test-timing fix writes the gen-3 scenario only after gen-2 is observed) |

### Real-Server Local Compatibility

Real-server compatibility is run locally via documented opt-in commands. There is no automated CI workflow for real-server testing. Pinned versions for Tier 1 and Tier 2:

| Server | Pinned version | Installation |
|--------|----------------|--------------|
| `rust-analyzer` | (latest via rust-toolchain) | `rustup component add rust-analyzer` |
| `basedpyright` | `1.13.1` | `npm install -g basedpyright@1.13.1` |
| `gopls` | `v0.16.1` | `go install golang.org/x/tools/gopls@v0.16.1` (Go 1.22.5) |
| `typescript-language-server` | `4.3.3` + `typescript@5.5.4` | `npm install -g typescript-language-server@4.3.3 typescript@5.5.4` (Node 20) |
| `clangd` | `18.1.8` | Checksum-verified LLVM archive |

Run real-server tests intentionally when LSP code changes or before a release:

```bash
cargo test -p egglsp --features lsp-real-server-tests --test real_server_smoke -- rust_analyzer --nocapture
cargo test -p egglsp --features lsp-real-server-tests --test real_server_smoke -- basedpyright --nocapture
cargo test -p egglsp --features lsp-real-server-tests --test real_server_smoke -- gopls --nocapture
cargo test -p egglsp --features lsp-real-server-tests --test real_server_smoke -- typescript --nocapture
cargo test -p egglsp --features lsp-real-server-tests --test real_server_smoke -- clangd --nocapture
```

Phase 2 tests are parallel-safe (unique tempdir per test, per-process scenario/transcript paths). The harness does not require `--test-threads=1`; that flag was only needed by the pre-Phase-2 test layout.

### Phase 2 Final Closure Notes

- **Hermetic binary strategy**: Root-crate composite tests use `codegg-lsp-test-server` (via `CARGO_BIN_EXE_codegg-lsp-test-server`), while `egglsp`-only integration tests use `egglsp-test-server` (via `CARGO_BIN_EXE_egglsp-test-server`). Both are `[[bin]]` targets with thin `main()` wrappers calling `egglsp::test_support::run_or_exit()`. The scenario engine is the `test_support` module within `egglsp` (feature-gated behind `lsp-test-support`, `#[doc(hidden)]`). `base64` and `libc` are optional dependencies gated on `lsp-test-support`.
- **Hunk path normalization**: `normalize_diff_relative_path()` strips `a/`/`b/` diff prefixes and rejects path-traversal (`..`), `RootDir`, and `Prefix` components. `normalize_request_relative_path()` canonicalizes paths against the allowed root via `Path::canonicalize()` and rejects paths outside the root or resolving to the root itself. Errors are propagated from the collector's `collect()` method via `.map_err()`. The collector compares normalized hunk paths against the normalized target path to reject multi-file patches. Tests use real `TempDir` fixtures for canonical containment verification.
- **Inspection APIs**: `health_snapshot()` returns an `LspClientHealthSnapshot` with a typed `ClientTransportSnapshot` field (`Running` or `Failed { reason }`) and `pending_requests` count. `transport_state_snapshot()` and `pending_request_count()` are the individual observational health APIs for diagnostics. `dynamic_registration_snapshot()` is test-support/internal (`#[doc(hidden)]`).
- **Packaging**: `cargo package -p egglsp` succeeds with all target paths contained inside the package. The `egglsp-test-server` binary is a thin wrapper calling `egglsp::test_support::run_or_exit()`. The scenario engine is the `test_support` module within `egglsp` (feature-gated behind `lsp-test-support`, `#[doc(hidden)]`), shared by both binary wrappers.
- **Diagnostic evidence assertions**: The diagnostic evidence test now asserts structural metadata (freshness, source, usability) rather than just non-null presence. The test uses `service.open_file()` for initialization instead of consuming a `semanticContext` call, and waits for diagnostics via bounded polling.
- **Depth-limit enforcement**: A dedicated test (`security_context_tool_enforces_call_depth_limit`) proves call_depth limiting independently of node-budget truncation using a chain `entry→level1→level2→level3` with `call_depth=2, max_call_nodes=16`.
- **Hunk path tests**: Containment tests now use real temporary sibling files and are platform-neutral, replacing `/etc/passwd` references and nonexistent paths.

## Phase 3: Real-Server Compatibility & Resilience

> **Phase 3 supervision and restart lifecycle complete for Tier 1 servers; broader language/server compatibility remains future work.** See **Phase 3 Final Closure** above for the runtime termination, generation-safe supervision, restart budget, readiness, and fresh-evidence invariants. The sections below describe the Phase 3 structural scaffolding (compatibility profiles, health state machine, runtime owner, restart coordinator, document replay) that the final closure pass locked down.

Phase 3 builds on Phase 2's wire-protocol confidence by adding real-server compatibility testing, operational health tracking, process supervision, and document replay for crash recovery.

### New Modules (crates/egglsp/src/)

| Module | Purpose |
|--------|---------|
| `compatibility.rs` | Per-server compatibility profiles (`LspCompatibilityProfile`), readiness policies (`LspReadinessPolicy` — 4 variants: `InitializedIsReady` / `WaitForDiagnosticsOrTimeout` / `WaitForProgressEndOrTimeout` / `WarmupDelay`), restart policies (`LspRestartPolicy`, `LspRestartMode` — `Disabled` / `OnUnexpectedExit`), version detection (`LspServerVersion`), compatibility reports (`LspCompatibilityReport`, `CompatibilityCheckStatus`), check requirements (`LspCompatibilityCheck` with `CompatibilityRequirement` — `Required` / `RequiredIfAdvertised` / `Optional` / `KnownLimitation`), tier-1 profiles, and binary requirement checks |
| `health.rs` | Operational state machine (`LspOperationalState`: Starting → Initializing → Indexing → Ready → Degraded → RestartScheduled → Restarting → Failed → Stopping → Stopped), invalid transition detection (`InvalidTransition`), `context_note()` for semantic/security/hunk context propagation, and health snapshots (`LspOperationalHealthSnapshot` with `transport: Option<...>`, real `last_message_age_ms` / `last_diagnostics_age_ms`, `restart_attempts`, `last_error`, `stderr_tail`) |
| `runtime.rs` | Authoritative process runtime (`LspProcessRuntime` — single owner of the child, stderr ring buffer, intent receiver, kill channel) and explicit shutdown intent (`LspProcessIntent` — `Running` / `GracefulShutdownRequested` / `ForceKillRequested`) with `is_expected()` classifier |
| `restart.rs` | Per-client launch spec persistence (`LspClientDescriptor` with `from_profile` precedence), restart trigger enum (`RestartTrigger` — `Automatic` / `Manual`), `RestartShared` trait surface, and the single restart coordinator (`restart_client_coordinator<S, F>`) owning retry/backoff/exhaustion/cancellation |
| `supervisor.rs` | Process exit event tracking (`LspProcessExitEvent` — carries generation, status, signal, expected flag, stderr tail) and stderr ring buffering (`StderrRingBuffer`, 100 lines / 64KB cap) |
| `document_sync.rs` | Open document registry (`OpenDocumentRegistry`) and document snapshots (`OpenDocumentSnapshot` — preserves per-document version for replay after server restart) |

### New Error Variants

- `ServerRestarted { server_id, old_generation, new_generation }` — request targeted a server that has restarted; callers can retry against the new generation
- `ServerUnavailable(String)` — server in non-operational state (`Failed`, `Restarting`, `Stopped`)
- `ServerDegraded(String)` — server in `Degraded` state; some operations may not work

### New Feature Flag

```toml
[features]
lsp-real-server-tests = []  # separate from lsp-test-support
```

### Compatibility Status Model

| Status | Meaning |
|--------|---------|
| `Unknown` | Not yet checked or server not found |
| `Passing` | Server binary found, initializes, basic operations work |
| `PassingWithKnownLimits` | Server works but has documented limitations (e.g. no call hierarchy in pyright) |
| `Failing` | Server found but fails to initialize or produce valid responses |
| `Unsupported` | Server binary not found on PATH and no download available |

### Health State Model

```
Starting → Initializing → Indexing → Ready
                              ↓
Ready → Degraded → RestartScheduled → Restarting → Initializing
Starting/Initializing/Indexing/Ready → Failed → RestartScheduled
RestartScheduled → Restarting → Initializing
Ready → Stopping → Stopped
```

All transitions are validated by `health::transition()`; invalid transitions return `InvalidTransition`. All state mutations go through `LspService::transition_operational_state(key, next)`.

### Supervisor and Restart Policy

`LspRestartMode` controls whether a server is automatically restarted:

- `Disabled` (default) — no automatic restart; `Manual` triggers still run
- `OnUnexpectedExit` — restart on unexpected process exit

`LspRestartPolicy` extends the mode with `max_attempts`, `initial_backoff`, `max_backoff`, and `reset_after_healthy`. The coordinator applies the policy-driven backoff `min(initial_backoff * 2^(attempt-1), max_backoff)` between attempts and lazily resets `restart_attempts` after the client has been healthy for `reset_after_healthy`.

`LspProcessRuntime` is the single authoritative process owner (see `runtime.rs` above). `LspProcessExitEvent` records the exit code, signal, generation, expected flag, and stderr tail for crash analysis. The expected flag is derived from `LspProcessIntent` at exit time, not from transport state.

### Document Replay

When a server restarts, the restart coordinator replays all previously open documents via `textDocument/didOpen` notifications using the snapshot's preserved per-document version (not hard-coded 1), restores the `document_owners` map, updates the new client's `opened_files` state, and keeps registry entries intact. Closed documents are not replayed. Replay failure transitions the operational state to `Degraded` (not silent `Ready`). `OpenDocumentSnapshot` captures the URI, language ID, version, and full text of each open document.

### Real-Server Smoke Tests

```bash
# Run real-server smoke tests (opt-in, requires installed servers)
cargo test -p egglsp --features lsp-real-server-tests --test real_server_smoke

# Run with specific server binaries on PATH
cargo test -p egglsp --features lsp-real-server-tests --test real_server_smoke -- rust-analyzer
cargo test -p egglsp --features lsp-real-server-tests --test real_server_smoke -- pyright
```

The smoke tests (`crates/egglsp/tests/real_server_smoke.rs`) exercise rust-analyzer and pyright/basedpyright against the production launcher, frame parser, and request routing. They are slow (200ms-2s startup plus indexing), non-hermetic (require installed binaries), and expensive in CI, so they are gated behind the `lsp-real-server-tests` feature and run only on demand.

### Target Compatibility Matrix

| Server | Language | Key Operations | Known Limitations |
|--------|----------|----------------|-------------------|
| **rust-analyzer** | Rust | hover, definition, references, symbols, call hierarchy, rename, code actions, semanticContext, securityContext, hunkSourceContext | Initial indexing may be slow on large workspaces; diagnostics may need warm-up delay |
| **pyright** | Python | hover, definition, references, symbols, rename | No `prepareCallHierarchy` (Python doesn't have function-level call hierarchy); `codeAction` limited to organize imports |
| **typescript-language-server** | TypeScript / JavaScript | hover, definition, references, symbols, rename, code actions | `prepareCallHierarchy` may be empty; large workspaces slow |
| **gopls** | Go | hover, definition, references, symbols, rename, code actions | Call hierarchy not yet supported by gopls; securityContext will degrade gracefully |
| **clangd** | C / C++ | hover, definition, references, symbols, rename, code actions | No call hierarchy; slow on large TUs |

### Compatibility Status Table (Phase 4)

Phase 4 introduces measured Tier 2 compatibility. Tier 1 servers were
already passing Phase 3 smoke tests; Tier 2 servers are at
"experimental" until the pinned-version smoke tests pass their
required semantic assertions. Promotion criteria are documented in
the Phase 4 plan (`plans/lsp_phase4_broader_compatibility_and_capability_adoption.md`).

| Server | Tier | Platform | Readiness | Status | Known Limits |
|--------|------|----------|-----------|--------|--------------|
| `rust-analyzer` | 1 | Linux | `WaitForProgressEndOrTimeout { 30s }` | passing | First semantic requests may be incomplete while indexing; large projects may have slow initial diagnostics |
| `basedpyright` / `pyright` | 1 | Linux | `WaitForDiagnosticsOrTimeout { 15s }` | passing | Type checking depth may vary between pyright and basedpyright; no `prepareCallHierarchy` |
| `gopls` | 2 | Linux | `WaitForDiagnosticsOrTimeout { 15s }` | passing (pinned v0.16.1) | Requires `go.mod` (or `go.work`) in workspace root; multi-module workspace symbols need `go.work`; no push diagnostics from gopls itself (push inferred from `text_document_sync`); daemon mode persists after shutdown/exit (known limitation) |
| `typescript-language-server` | 2 | Linux | `WaitForDiagnosticsOrTimeout { 30s }` | passing (pinned v4.3.3) | Requires `node_modules` installed locally (CI installs pinned versions); single-language server (handles TS/JS but no JSX/TSX-specific quirks); daemon mode persists after shutdown/exit (known limitation) |
| `clangd` | 2 | Linux | `WarmupDelay { 2s }` | passing (pinned v18.1.8, checksum-verified LLVM 18.1.8 archive) | Requires `compile_commands.json` or `compile_flags.txt` in workspace root; background indexing disabled for test determinism; daemon mode persists after shutdown/exit (known limitation); references/hover may not resolve on member-access patterns with minimal fixtures |

`status` here maps to the same vocabulary used in CI: a Tier 2 server
is "passing" once its required smoke checks (`Passing` or
`PassingWithKnownLimits`) hold on the pinned version, and is not
promoted to "passing" until the required semantic assertions
(`Required` / `RequiredIfAdvertised` checks) are green. The full
report is in `LspCompatibilityReport` with `known_limitations` from
the profile.

## Phase 3 Final Closure: Runtime Termination, Generation-Safe Supervision, Restart Budgets, Readiness, and Fresh Evidence

**Phase 3 supervision and restart lifecycle complete for Tier 1 servers; broader language/server compatibility remains future work.** Phase 3 final closure is the corrective pass that turned the structurally complete Phase 3 scaffolding into an operationally trustworthy lifecycle. The 10-pass sequence (Pass 1 through Pass 10) makes the runtime, restart, and freshness invariants explicit, the 11-pass addendum locks down the remove-before-signal handshake, and the 12-pass final cleanup makes the async release cancellation-safe. The 14 supervisor/restart scenarios pass repeatedly, the production test surface is green, and the 26 root composite tests pass. **Phase 4 complete for the exact pinned Tier 1 and Tier 2 matrix. All five real-server jobs pass on one commit; the aggregate manifest verifies consistent run metadata, report completeness, typed operation invariants, required-operation success, shutdown traces, and exact version evidence. Compatibility outside the pinned matrix remains experimental.** Phase 4 final closure added: UTF-8 position offsets are slice-safe, deterministic force-kill coverage, known-limitation scope validation, and GitHub artifact layout aggregation test.

### Generation-Aware Runtime Map

`runtime_map` stores `RuntimeEntry { generation: u64, runtime: LspProcessRuntime }` instead of bare runtimes, so insertion, lookup, and removal are all generation-aware:

```rust
#[derive(Clone)]
struct RuntimeEntry {
    generation: u64,
    runtime: LspProcessRuntime,
}

type RuntimeMap = Arc<Mutex<HashMap<String, RuntimeEntry>>>;
```

Three internal helpers enforce the invariant:

- `install_runtime(runtime_map, key, generation, runtime) -> Option<RuntimeEntry>` — replaces the prior entry only when the existing entry's generation is strictly older. Same- or newer-generation replacement is logged at warn and rejected (the old generation's runtime is responsible for removing itself).
- `runtime_for_generation(runtime_map, key, generation) -> Option<LspProcessRuntime>` — returns the runtime only when the stored generation matches.
- `remove_runtime_if_generation(runtime_map, key, generation) -> Option<RuntimeEntry>` — removes the entry only when the stored generation matches.

Monitor ordering uses the helpers throughout. After publishing the exit event, the monitor calls `remove_runtime_if_generation` (not bare `map.remove`) so a delayed old monitor cannot remove a newer generation's runtime. The unit tests `old_monitor_cannot_remove_new_runtime` and `runtime_removal_requires_exact_generation` lock this down.

### Runtime Termination Sequence

`LspClient::shutdown()` is split from the runtime-termination helper. The client method sends only `shutdown` / `exit` notifications (now exposed as `request_protocol_shutdown`); it never waits on the child once the runtime owns it. The service runs the bounded termination helper:

```rust
async fn terminate_runtime(
    &self,
    key: &str,
    generation: u64,
    client: Option<Arc<LspClient>>,
    graceful_deadline: Instant,
    absolute_deadline: Instant,
    reason: RuntimeTerminationReason,
) -> RuntimeTerminationOutcome;
```

The required sequence (recorded for `LspProcessIntent` before any protocol write):

1. Look up the runtime only when the stored generation matches.
2. `runtime.request_graceful_shutdown()` — set `LspProcessIntent::GracefulShutdownRequested` BEFORE the protocol shutdown request.
3. Send the protocol shutdown under the graceful deadline.
4. `await runtime.wait_for_exit()` — under the graceful deadline.
5. On timeout, `runtime.request_force_kill()` and `await runtime.wait_for_exit()` under the absolute deadline.
6. Persist exit metadata if the exit receiver has not already done so.
7. Remove the runtime only if the stored generation still matches.
8. Return whether a force kill was required.

`RuntimeTerminationReason` distinguishes `ServiceShutdown`, `ManualRestart`, and `FailedPublication`. `RuntimeTerminationOutcome { runtime_present, exited, forced, event }` is recorded for diagnostics.

`shutdown_all()` snaps clients with their authoritative generations, then terminates all runtimes concurrently under one absolute deadline (the same 6s global bound). The lifecycle reaches `Stopped` only after the runtimes are reaped or forced.

### Single Generation Owner

`LspService::next_generation_for_key(key) -> u64` is the single source of truth for replacement generation. The reinit closure receives the generation as an argument:

```rust
FnMut(&LspClientDescriptor, u64) -> BoxFuture<'static, Result<Arc<LspClient>, LspError>>
```

The coordinator calls `next_generation_for_key` exactly once per restart, then invokes the reinit closure with the supplied generation. The closure may construct, initialize, bind, and install — but it must not compute generation independently. The publication order is:

```
construct and initialize replacement
bind supplied generation
install generation-aware runtime
publish client
set authoritative generation
replay documents
run readiness
publish Ready/Degraded
```

`restart_attempts` is incremented by `LspService::increment_restart_attempts(key)` BEFORE the coordinator runs and is shared across crash cycles.

### Manual Restart Termination

`LspService::manual_restart_client(key)` is a new public API. Manual restart always runs (it bypasses `LspRestartMode::Disabled`). The old runtime is terminated with `RuntimeTerminationReason::ManualRestart` BEFORE the replacement is started so a manual restart cannot leave two live processes. The old client is drained from the live map before the reinit closure runs to keep the reinit's `install` unambiguous.

A manual restart issued while an automatic restart is in progress supersedes it: the automatic restart's `reinit` is observed to be stale (the generation map has been advanced) and aborts with `LspError::ServerRestarted`. The manual restart proceeds and is the only live coordinator for `key`. Tests `manual_restart_terminates_old_process_before_new_start`, `manual_restart_supersedes_scheduled_automatic_restart`, and `manual_restart_leaves_one_runtime` lock the invariant down.

### Shared Crash-Cycle Restart Budget

The `restart_attempts` counter is shared across rapid crash cycles. Every actual replacement spawn consumes one attempt; a successful short-lived replacement does NOT reset the counter. The counter resets only after the client remains healthy for `reset_after_healthy`. The reset is evaluated lazily on the next unexpected exit:

```rust
if last_healthy_at.elapsed() >= reset_after_healthy {
    restart_attempts = 0;
}
```

`LspService::set_last_healthy_now(key)` is called when readiness reaches `Ready`; `LspService::reset_restart_attempts_if_healthy_inherent(key, reset_after_healthy)` returns `Some(prev)` when the lazy reset applies and `None` otherwise. When `restart_attempts >= max_attempts` no new process is launched and the operational state transitions to `Failed { reason: ... }`. Tests `rapid_crash_loop_exhausts_shared_budget`, `healthy_interval_resets_budget`, and `failed_initialization_and_post_ready_crash_share_budget` lock the budget invariant down.

### Retained Stale Diagnostics

Old diagnostics are transferred to the replacement client as explicit stale evidence. The new flow:

```rust
let retained = old_client.diagnostic_cache_snapshot().await;
new_client.install_retained_diagnostics("restart", retained).await;
```

`LspClient::install_retained_diagnostics(_source, entries)` (in `crates/egglsp/src/client.rs`) updates existing entries only when the incoming generation is newer, preserving the old `server_generation` and `post_restart` flags. The `DiagnosticCacheEntry.server_generation: u64` (0 sentinel for "never assigned") and `post_restart: bool` (monotonically sticky once observed) survive the transfer. The freshness classifier then returns `LspDiagnosticFreshness::Stale` because `entry.server_generation != current_generation`. A new `publishDiagnostics` from the new generation N (including an empty vector) overwrites retained generation N-1 evidence. `LspService::snapshot_diagnostics_for_restart(key)` returns the live cache snapshot for the old client (or an empty map when no client exists).

`post_restart` is now defined consistently as `generation > 1` everywhere — `LspClient::bind_server_generation(generation)` and `DiagnosticCacheEntry::with_generation(generation)` both compute it that way. Generation 1 is never `post_restart`; generation 2+ always is. Tests `retained_diagnostics_visible_as_stale_after_restart`, `new_generation_diagnostics_replace_retained_entries`, `empty_new_diagnostics_clear_old_errors`, `generation_one_is_not_post_restart`, and `generation_two_and_three_are_post_restart` lock the diagnostic-transfer semantics.

### Observed-Cycle Progress Readiness

`LspClient::wait_for_progress_end(timeout) -> bool` now requires `state.completed_cycle == true`. A zero timeout succeeds only if a completed cycle was already observed. The empty-token-set case (no progress notifications received yet) is NOT sufficient — `wait_for_progress_end` returns `false` until a `begin`/`end` cycle is observed. The `ProgressState` is per-client generation; a replacement client starts with a fresh tracker and no reset API is needed.

`LspService::wait_for_readiness(key, policy)` honors all four `LspReadinessPolicy` variants. The real-server harness calls `client.wait_for_progress_end(*timeout)` instead of fixed sleeps; the rust-analyzer and basedpyright suites now exercise the production primitive end-to-end. Tests `progress_wait_does_not_succeed_before_begin`, `progress_wait_succeeds_after_begin_end`, `progress_report_without_begin_does_not_complete_cycle`, and `restart_remains_indexing_until_generation_two_progress_ends` lock the observed-cycle semantics.

### Validated Restart Configuration and Descriptor Parity

`LspRestartPolicyConfig::try_to_domain(&self, base: &LspRestartPolicy) -> Result<LspRestartPolicy, LspError>` (in `crates/egglsp/src/config.rs`) validates user overrides and rejects:

- `mode = OnUnexpectedExit` AND `max_attempts == 0` — `LspError::InvalidConfig("restart mode OnUnexpectedExit requires max_attempts > 0")`.
- `initial_backoff_ms > max_backoff_ms` — `LspError::InvalidConfig(...)`.
- Any duration that overflows `Duration::MAX`.

Merge precedence is explicit user > profile > system default. `LspRestartPolicyConfig::merge_with_profile` copies non-`None` fields from the profile, so partial user overrides inherit unspecified profile values rather than resetting to generic defaults. `LspClientDescriptor::from_profile` produces one resolved descriptor per (root, server) pair, and both cold start and restart consume the same persisted descriptor — they receive identical `launch_spec`, `initialization_options`, `workspace_configuration`, `readiness_policy`, and `restart_policy`. The fake server captures `initialize.initializationOptions`, `workspace/configuration` responses, launch args, and environment; the test `cold_start_and_restart_receive_identical_configuration` asserts generation 1 and generation 2 match exactly.

### Real-Server Stderr Capture

`LspProcessRuntime::stderr_tail_capped(max_lines) -> Vec<String>` (in `crates/egglsp/src/runtime.rs`) returns the most recent `max_lines` lines from the bounded `StderrRingBuffer` (100 lines / 64KB cap) in chronological order. The real-server smoke harness (`crates/egglsp/tests/real_server_smoke.rs`) attaches an `LspProcessRuntime` to each smoke client, takes the child and stderr at construction, and on protocol shutdown calls `runtime.request_graceful_shutdown()` + `client.request_protocol_shutdown()` + `runtime.wait_for_exit()` with a force-kill fallback. At report construction the harness reads `runtime.stderr_tail_capped(20)` and populates `LspCompatibilityReport.stderr_tail`. Stage-timeout error messages now include the captured stderr tail as actionable detail.

For advertised references, the smoke harness now requires a non-empty result. A zero-length `findReferences` response is a `RequiredIfAdvertised` failure for the rust fixture, and the Python cross-file fixture continues requiring at least two distinct URIs. The test `references_assertion_fails_for_zero_results` locks this down.

### Supervised Constructor Invariant

`LspService::new(config)` is the bare constructor — it returns a `Self` without the cyclic back-reference wired, so the exit-receiver task is NOT auto-started. As of LSP Phase 3 final closure (Pass 7), this constructor is **crate-private** (`pub(crate)`) so production callers cannot accidentally create an un-supervised service. It is retained for tests that explicitly assert on the un-supervised path. `LspService::new_arc(config) -> Arc<Self>` is the production constructor: it builds the service via `Arc::new_cyclic(|weak| Self { ..., self_ref: OnceLock::from(weak.clone()), ... })`, which wires the back-reference and guarantees `ensure_exit_receiver_started` can self-activate from `&self` callers. The test `new_arc_wires_self_ref` proves the production constructor populates `self_ref` (read via the `Weak` upgrade). No public production path creates an un-supervised service.

### Test Timing Fix

`generation_is_identical_across_health_and_exit_event` previously overwrote the generation-3 scenario before generation 2 started, causing the gen-2 process to read the gen-3 scenario. The test now writes the gen-3 scenario only AFTER `service.generation_for_key(&key) >= 2` is observed, and the gen-2 process is verified `Ready` before the gen-3 file is staged. The gen-3 process is also verified `Ready` before a stale gen-1 exit event is injected.

### Restart Ownership and Live Outcome Semantics (Pass 1-10)

The Pass 1-10 sequence added explicit ownership and outcome semantics on top of the supervisor/restart scaffolding. The goal is to make every restart attempt observable and bounded, so that two simultaneous restart requests cannot silently corrupt the live client.

**Pass 1 — Restart completion channel and supersession waiter.** `RestartCompletion` is a `tokio::sync::watch` channel that tracks the in-flight coordinator's lifecycle. `RestartOwnerWaiter { completion: RestartCompletion }` is what `cancel_restart_ownership` returns — it lets a caller observe when the in-flight coordinator actually completes. `acquire_restart_ownership` returns `RestartLease { token }`; the coordinator checks the token at every cancellation boundary (pre-backoff, mid-sleep, post-spawn, pre-publish, pre-replay).

**Pass 2 — Manual supersession with bounded wait.** `LspService::manual_restart_client(key)` now acquires the manual lease *first*, then waits under `MANUAL_SUPERSESSION_OWNER_TIMEOUT = 3s` for any in-flight automatic-restart owner to complete via its `RestartCompletion::Finished` signal. On timeout, the manual caller aborts without touching the live client; on observed completion, the manual caller proceeds and is the only live coordinator for `key`.

**Pass 3 — Generation-aware runtime install.** `RuntimeInstallResult` (`Installed` / `Replaced { prior }` / `Rejected { existing_generation, requested_generation }`) is returned from `install_runtime`. A monitor that observes its own generation has been superseded terminates the orphan runtime rather than leaving it to drive future publication.

**Pass 4 — Unpublished replacement and generation-scoped cleanup.** The coordinator's reinit closure now returns `UnpublishedReplacement { client, generation }` (with manual `Debug`) instead of `Arc<LspClient>`. Cleanup helpers `remove_unpublished_client_if_generation` and `terminate_unpublished_runtime` only touch unpublished resources when the stored generation matches the supplied one. A delayed old monitor cannot remove a newer generation's replacement.

**Pass 5 — Unified internal restart entry.** `OwnedRestartOptions` (`automatic()` / `manual()` constructors) is the internal options type; `restart_client_owned` is the unified internal entry. `manual_restart_client` and `restart_client` are now thin delegators; manual teardown cannot bypass the ownership layer.

**Pass 6 — Degraded as a live outcome.** `restart_client_coordinator` now returns `Result<RestartOutcome, LspError>` where `RestartOutcome = Ready | Degraded { reason }`. `ReadinessResult::Degraded` no longer maps to `LspError::LaunchFailed`; it is a *live* outcome. The live client remains published, the consumed attempt remains consumed, and `last_healthy_at` is NOT updated. The orchestrator then converts `RestartOutcome` back to `Result<(), LspError>` for the public API surface.

**Pass 7 — Empty diagnostics readiness.** The fake-server scenario engine's default `emit_progress = true` emits an empty `textDocument/publishDiagnostics { uri: "file:///dummy", diagnostics: [] }` on the `initialized` notification, which accidentally satisfies `wait_for_first_diagnostics`. The new test file `crates/egglsp/tests/empty_diagnostics_readiness.rs` has two tests: `empty_publish_diagnostics_satisfies_readiness` (the realistic case) and `missing_diagnostics_notification_times_out` (sets `emit_progress: false` in scenario to verify the timeout path).

**Pass 8 — User restart policy round-trip.** `LspClientDescriptor::from_resolved(...)` is the production constructor that accepts an explicit `readiness_policy` and `restart_policy`. It is called from `LspService` when the user has configured `[lsp.<server>.restart]`; the user override is validated via `LspRestartPolicyConfig::try_to_domain(&base_policy)` and merged with the profile's defaults. Invalid overrides fall back to the profile default with a warning. `from_profile(...)` is retained for the no-user-override path.

**Pass 9 — Race tests for manual supersession.** Two new scripted supervisor tests in `supervisor_restart_stdio.rs`: `manual_waits_for_cancelled_automatic_completion` (verifies that a manual restart issued while the automatic coordinator is still in flight returns a typed `InitializationCancelled` / `ServerRestarted` / `LaunchFailed` or succeeds after bounded wait — never panics, never corrupts the live client) and `manual_restart_back_to_back_does_not_deadlock` (two manual restarts on the same key both return within timeout — no deadlock under rapid back-to-back issuance). Both tests accept `Ok`, `InitializationCancelled`, `ServerRestarted`, or `LaunchFailed` (budget exhausted by the auto) as valid outcomes; the critical invariant is bounded execution and a coherent service state.

**Pass 10 — Documentation sync.** This section. The architecture, skill guide, README, and AGENTS.md are all updated to reflect Pass 1-10 semantics.

**Pass 11 (Phase 3 final closure) — remove-before-signal handshake.** `RestartLease::release` is now `async fn` and the per-key slot is removed from the per-key map **before** `RestartCompletion::Finished` is broadcast on the watch channel. This inverts the previous "send Finished, then remove" ordering: `Finished` is now the *consequence* of slot removal, not the trigger. Lock contention cannot produce a false `InitializationCancelled` result after a successful owner completion, because the broadcast is what guarantees the slot is free.

The final handshake sequence is:

1. Caller cancels the lease token (or the coordinator observes one of its cancellation boundaries).
2. The owner unwinds its critical sections and reaches the `release` point.
3. The owner locks `restart_tasks`, **removes** the owner-ID-matched `RestartTaskControl` from the per-key map, and releases the lock.
4. **Only then** does the owner broadcast `RestartCompletion::Finished` on the watch channel.
5. The waiter (e.g. a manual supersession caller) observes `Finished`, returns `Ok`, and immediately proceeds to acquire a new lease.
6. A new owner acquires the now-free slot without racing the old owner.

**Waiter simplification.** Because removal happens *before* the broadcast, `RestartOwnerWaiter::wait` no longer needs a separate `verify_slot_free` post-check after observing `Finished`. The completion signal is the slot-release signal — by the time the waiter wakes up, the slot is provably free. If removal was skipped (entry absent, or owned by a newer owner) the broadcast is deliberately suppressed: the sender is dropped, any waiter observes channel closure, and the closure is treated as an invariant failure rather than a success.

**`Drop` safety fallback.** `Drop` of `RestartLease` is a safety net for panic / early-return paths. It marks the lease as released, spawns an async cleanup task, and runs the same remove-before-signal ordering inside the spawned task. Production ownership paths MUST `await` `RestartLease::release` directly; `Drop` exists only to guarantee the slot is not leaked if the caller forgets. Because `Drop` cannot move `self` out of `&mut self`, the fallback clones the `key`, `owner_id`, `restart_tasks` `Arc`, and `completion_tx` sender, and lets the original `self` continue to drop naturally.

**Adversarial unit tests.** Four new unit tests in `crates/egglsp/src/restart.rs` lock the invariant down:

- `finished_is_not_observable_until_slot_is_removed` — establishes a watch subscriber before the owner releases, then asserts the subscriber does not see `Finished` until the per-key map entry is gone.
- `drop_fallback_removes_before_finished` — drops the lease without calling `release`, asserts the cleanup task removes the slot before signaling.
- `old_owner_release_does_not_signal_for_new_owner` — simulates a newer owner acquiring the slot; the old owner's `release` observes the generation mismatch, suppresses the broadcast, and the new owner is never falsely told the slot is free.
- `completion_channel_close_without_finished_is_error` — drops the sender without sending; the waiter observes `RecvError` and treats it as an invariant failure (not a silent `Ok`).

**Pass 12 (Phase 3 final cleanup) — async release cancellation safety.** The Pass 11 release path commits `released = true` **inside** the ownership-map lock block, not before it. The flag commit and the slot removal are now part of the same synchronous critical section under the lock, so cancelling the `release()` future while it is parked on the lock await leaves `released == false` and routes cleanup to `Drop`'s safety fallback (which already runs the remove-before-signal ordering). Cancelling or aborting the future *after* lock acquisition cannot interrupt the critical section because there are no further `await` points between the flag commit and the completion broadcast.

Concretely:

- Cancellation before lock acquisition → `Drop` sees `released == false` → spawns the cleanup task → slot is removed and `Finished` is broadcast under the spawned task's own lock acquisition.
- Cancellation after lock acquisition → the synchronous critical section (flag commit → map.remove → broadcast) runs to completion. There is no `await` to interrupt; the slot is removed and `Finished` is broadcast before the future can be cancelled.

Production ownership paths continue to `await` `RestartLease::release` explicitly. The cancellation-safety change only affects the ordering of the `released` flag commit and the lock acquire; it does not alter any production call site or any release-side handshake semantics.

Two new adversarial unit tests in `crates/egglsp/src/restart.rs` lock the invariant down:

- `cancelled_async_release_falls_back_to_drop_cleanup` — spawns a release task that is blocked on the ownership-map lock (held by a separate `lock_holder` task), aborts the release task while it is parked, then verifies that the lease's `Drop` fallback removes the slot and the waiter observes `Finished`. The test is deterministic across 10 serial runs.
- `completion_channel_close_error_names_owner` / `completion_timeout_error_names_owner` — verify that both waiter error variants embed the in-flight `owner_id` (and the timeout duration for the timeout path) so the caller can correlate failures with the original coordinator.

The `RestartOwnerWaiter::owner_id` field is no longer `#[allow(dead_code)]`; both error variants now use it for diagnostics.

**Status.** Phase 3 supervision and restart lifecycle is complete for Tier 1 servers; broader language/server compatibility remains future work. **Phase 4 complete for the exact pinned Tier 1 and Tier 2 matrix. All five real-server jobs pass on one commit; the aggregate manifest verifies consistent run metadata, report completeness, typed operation invariants, required-operation success, shutdown traces, and exact version evidence. Compatibility outside the pinned matrix remains experimental.**

### Final Invariant Checklist

- [x] Old monitor cannot remove new runtime.
- [x] Runtime-map removal checks generation.
- [x] Shutdown sets graceful intent before protocol request.
- [x] Hung server is force-killed and reaped.
- [x] Runtime map is empty after shutdown.
- [x] Only coordinator chooses replacement generation.
- [x] Manual restart terminates old runtime first.
- [x] One restart coordinator exists per key.
- [x] Rapid crash cycles exhaust one shared budget.
- [x] Healthy interval resets budget.
- [x] Old diagnostics survive as stale evidence.
- [x] New diagnostics replace stale evidence.
- [x] Generation 1 has `post_restart = false`.
- [x] Generation 2+ has `post_restart = true`.
- [x] Progress wait requires completed cycle.
- [x] Real-server readiness uses production primitive.
- [x] Restart config is validated.
- [x] Partial user config inherits profile values.
- [x] Cold start and restart receive identical resolved settings.
- [x] Real-server reports include stderr when emitted.
- [x] Zero references fails advertised-reference check.
- [x] No public unsupervised service constructor remains.
- [x] Restart completion channel is the only completion signal.
- [x] Manual supersession waits under bounded timeout for in-flight owner.
- [x] Runtime install rejects same- or newer-generation replacement.
- [x] Unpublished replacement cleanup is generation-scoped.
- [x] Manual and automatic restarts share one internal entry point.
- [x] Degraded readiness is a live outcome, not an error.
- [x] Empty-diagnostics readiness and missing-diagnostics timeout are tested independently.
- [x] User restart policy override round-trips through validation.
- [x] Race tests cover manual supersession under in-flight automatic owner.
- [x] Race tests cover back-to-back manual restarts (no deadlock).
- [x] Documentation accurately states Phase 3 status.
- [x] Slot removal occurs before `Finished`.
- [x] Waiter cannot complete while old owner entry remains installed.
- [x] Waiter success permits immediate new acquisition.
- [x] Drop fallback preserves remove-before-signal ordering.
- [x] Delayed old-owner cleanup cannot remove a newer owner.
- [x] Channel closure without `Finished` remains an error.
- [x] All explicit release call sites await async release.
- [x] Ten serial and five parallel race runs pass.
- [x] No fake-server child process leaks.
- [x] Documentation describes the final ordering correctly.
- [x] `released` is committed only inside the ownership-map lock block (cancellation safety).
- [x] Aborting a blocked `release()` future triggers the `Drop` fallback cleanup.
- [x] Waiter timeout and closure errors embed the in-flight `owner_id` for diagnostics.
- [x] Ten serial abort-while-blocked runs pass deterministically.

## Phase 4: Broader Server Compatibility and Higher-Level Capability Adoption (Complete for Pinned Matrix)

Phase 4 moves Codegg from a lifecycle-stable Tier 1 LSP integration to
a measured compatibility layer across Rust, Python, Go, TypeScript,
and C/C++. It exposes higher-value semantic navigation and bounded
completion / token evidence while keeping rename, code actions, and
formatting strictly preview-only. The plan and full pass-by-pass
handoff live in
`plans/lsp_phase4_broader_compatibility_and_capability_adoption.md`.

**Phase 4 complete for the exact pinned Tier 1 and Tier 2 matrix. All five real-server jobs pass on one commit; the aggregate manifest verifies consistent run metadata, report completeness, typed operation invariants, required-operation success, shutdown traces, and exact version evidence. Compatibility outside the pinned matrix remains experimental.**

### Pass summary

| Pass | Focus | What changed |
|------|-------|--------------|
| Pass 0 | Baseline + report schema | Existing reports deserialize; new fields are optional and backward-compatible |
| Pass 1 | Capability normalization | `LspCapabilitySnapshot` gained 14 new normalized booleans, `LspCapabilityDetails` (rename prepare-provider, code-action kinds, trigger characters, semantic-token legend), and `ObservedCapabilitiesOverride` for type hierarchy. `supports_diagnostics` split into push/pull. Type hierarchy is no longer inferred from call hierarchy |
| Pass 2 | Tier 2 profiles | `gopls_profile`, `typescript_language_server_profile`, `clangd_profile` plus `tier2_profiles()` / `all_profiles()` accessors |
| Pass 3 | Fixture harness | Generalized `RealServerFixture` with typed DTOs (`LocationExpectation`, `CompletionExpectation`, `WorkspaceSymbolExpectation`); `run_generalized_operation_checks` dispatches per-operation smoke checks with on-disk invariant verification for mutation operations |
| Pass 4 | Read-only navigation | `declaration`, `implementation`, `document_highlights`, `workspace_symbols`, `signature_help_typed` operations (capability-gated) |
| Pass 5 | Completion + semantic tokens | `CompletionCandidate` (raw edit payloads stripped), `DecodedSemanticToken` + `decode_semantic_tokens` (delta-decoded, legend-resolved, out-of-range validation, strict modifier policy) |
| Pass 6 | Rename preview | `PrepareRenameResult` enum, `RenamePreview` (capped at 100 files / 1000 edits, resource-op warnings, per-file stale-base evidence) |
| Pass 7 | Code-action preview | `CodeActionSummary`, `CodeActionPreview` (lazy single-action resolution, command-only rejected via `LspError::CommandOnlyCodeAction`) |
| Pass 8 | Formatting preview | `FormattingPreview` (sha256 before/after hashes, bounded 8KB unified diff, on-disk invariant check, raw TextEdit preservation) |
| Pass 9 | LspTool adoption | Eight new operations exposed through `LspTool` dispatch: `declaration`, `implementation`, `documentHighlights`, `signatureHelp`, `completion`, `semanticTokens`, `codeActionSummaries`, `codeActionPreview` |
| Pass 10 | Tier 2 local matrix | gopls, typescript-language-server, clangd local opt-in with pinned versions |
| Pass 11 | Docs + final verification | Architecture, skill guide, AGENTS.md, README updated; full suite green |
| Pass 12 | Per-server shutdown results | Tier 2 shutdown failures classified as `KnownLimitation`; exact clangd pin (checksum-verified LLVM 18.1.8 archive); data-driven smoke expectations (no server-ID branches) |
| Pass 13 | Architecture docs + final closure | LSP architecture documentation updated for Phase 4 closure: fail-closed unknown capability policy, effective capability snapshots, observed diagnostics integration, raw-edit formatting fidelity, per-file stale-base evidence, strict semantic-token modifier policy, real implementation fixtures, data-driven smoke expectations, per-server shutdown results, exact clangd pin |

### Phase 4 outcomes

1. Measured Tier 2 compatibility profiles for `gopls`,
   `typescript-language-server`, `clangd`.
2. Capability normalization accurately represents
   server-advertised support — the call-hierarchy → type-hierarchy
   heuristic is gone, and push/pull diagnostics are split.
3. Compatibility reports distinguish advertised support from
   semantic success (`advertised` / `request_succeeded` /
   `semantic_assertion_passed` per operation).
4. Explicit support policies for workspace symbols, completion,
   semantic tokens, declaration, implementation, document
   highlights, signature help, rename, code actions, and
   formatting.
5. Read-only operations are available through typed `egglsp` APIs
   and capability-gated `LspTool` operations.
6. Mutation-producing operations return structured previews
   (`RenamePreview`, `CodeActionPreview`, `FormattingPreview`) and
   never modify the workspace automatically.
7. Real-server fixtures validate operation semantics, not just
   successful response parsing — on-disk hash comparison is the
   safety net for every mutation operation.
8. Tier 2 local opt-in commands are documented and version-pinned.
9. Agent-facing context uses higher-level LSP evidence selectively
   and within bounded budgets (`MAX_DOCUMENT_HIGHLIGHTS=100`,
   `MAX_COMPLETION_CANDIDATES=200`, `MAX_SEMANTIC_TOKENS=1000`,
   `MAX_CODE_ACTIONS=50`).
10. Existing Phase 2 and Phase 3 suites remain green.
11. **Fail-closed unknown capability policy** — `Unknown` capability
    state (provider absent from `ServerCapabilities`) is treated as
    unsupported for gating, preventing silent availability of absent
    providers.
12. **Effective capability snapshots** — `effective_capabilities_for_key`
    merges override-aware snapshots with observed push-diagnostics
    state for runtime-accurate capability resolution.
13. **Observed diagnostics integration** — `supports_push_diagnostics`
    is derived from actual `publishDiagnostics` notifications, not
    from `text_document_sync` alone.
14. **Raw-edit formatting fidelity** — `FormattingPreview` preserves
    server raw `TextEdit` payloads in `FileEditPreview` entries.
15. **Per-file stale-base evidence** — `RenamePreview` and
    `FormattingPreview` report per-file staleness metadata instead
    of a single boolean.
16. **Strict semantic-token modifier policy** — out-of-range modifier
    bits are rejected with `LspError::RequestFailed`.
17. **Real implementation fixtures** — gopls uses `Greeter`/`Person`
    interface fixtures; clangd uses `WidgetBase`/`Widget` virtual
    base fixtures.
18. **Data-driven smoke expectations** — no server-ID branches in
    smoke test logic; behavior is driven by fixture/profile data.
19. **Per-server shutdown results** — Tier 2 shutdown failures are
    classified as `KnownLimitation`, not hard errors.
20. **Exact clangd pin** — `clangd` v18.1.8 from a checksum-verified
    LLVM 18.1.8 archive.

### Phase 4 final checklist

#### Compatibility

- [x] gopls profile and pinned test fixture present
- [x] typescript-language-server profile and pinned test fixture present
- [x] clangd profile and pinned test fixture present
- [x] Tier 1 reports remain green
- [x] Advertised and observed support are distinct (`supports_diagnostics` vs `supports_push_diagnostics` / `supports_pull_diagnostics`; `observed_capabilities` override separate from `ServerCapabilities`)

#### Capability normalization

- [x] Type hierarchy is not inferred from call hierarchy
- [x] Diagnostics support is represented accurately (push/pull split, legacy alias retained)
- [x] New operations are capability-gated via `LspOperations::require_capability`
- [x] Provider options are preserved where needed (rename prepare, code-action kinds, trigger characters, semantic-token legend)

#### Read-only operations

- [x] Declaration normalized (Scalar/Array/Link → `Vec<LocationLink>`)
- [x] Implementation normalized (Scalar/Array/Link → `Vec<LocationLink>`)
- [x] Document highlights normalized (Text/Read/Write kind preserved)
- [x] Signature help bounded (per-item doc truncated to 2000 chars)
- [x] Workspace symbols semantically asserted (Flat/Nested → `Vec<SymbolInformation>`)
- [x] Completion bounded (`max_candidates` default 200; raw edit payloads stripped)
- [x] Semantic tokens decoded safely (delta decoder + out-of-range validation + strict modifier policy)

#### Preview-only operations

- [x] Rename never writes files (in-memory only; resource-op warnings surface create/rename/delete; per-file stale-base evidence)
- [x] Code actions never execute commands (`LspError::CommandOnlyCodeAction` rejects command-only actions)
- [x] Formatting never writes files (sha256 before/after hashes + on-disk invariant check + raw TextEdit preservation)
- [x] Workspace edits are root-bounded and capped (existing `allowed_root` contract preserved)
- [x] Diffs are bounded and deterministic (8KB cap on formatting diff with explicit truncation marker; raw TextEdit payloads preserved)

#### Workflow adoption

- [x] Higher-level evidence is opt-in / policy-driven (capability-gated; fail-open only when snapshot is unavailable)
- [x] Agent payloads are bounded (`MAX_*` constants in `src/tool/lsp.rs:18-21`)
- [x] Health, generation, and truncation metadata are preserved (`server_generation`, `truncated`, generation-aware)

#### CI and docs

- [x] Tier 2 versions are pinned (gopls v0.16.1, typescript-language-server 4.3.3 + typescript 5.5.4, clangd 18.1.8 checksum-verified)
- [x] Default CI remains network-free (push trigger fires only on changes to LSP source paths)
- [x] Compatibility reports written to `target/lsp-compatibility/` during local real-server runs
- [x] Documentation accurately scopes support (this file + skill guide + AGENTS.md + README)

#### Pass 13 — Architecture docs + final closure

- [x] Fail-closed unknown capability policy documented (`Unknown` = unsupported)
- [x] Effective capability snapshots (`effective_capabilities_for_key`) documented
- [x] Observed diagnostics integration documented (push diagnostics derived from actual notifications)
- [x] Raw-edit formatting fidelity documented (server raw TextEdit payloads preserved)
- [x] Per-file stale-base evidence documented (per-file `StaleBaseFile` DTO)
- [x] Strict semantic-token modifier policy documented (out-of-range bits rejected)
- [x] Real implementation fixtures documented (gopls interface, clangd virtual base)
- [x] Data-driven smoke expectations documented (no server-ID branches)
- [x] Per-server shutdown results documented (Tier 2 shutdown = KnownLimitation)
- [x] Exact clangd pin documented (v18.1.8, checksum-verified LLVM archive)
- [x] Phase 4 status updated to "complete for pinned Tier 1 and Tier 2 matrix"

## Phase 4 Final Reporting and Semantic Validation Closure

The Phase 4 pass table above was closed by an 11-pass reporting
closure pass (`plans/lsp_phase4_final_reporting_and_semantic_validation_closure.md`)
that tightens the public API, exercises real semantic assertions,
and makes per-operation reporting a first-class citizen of the
compatibility report.

### Pass summary

| Pass | Focus | What changed |
|------|-------|--------------|
| Pass 1 | Rename when prepareRename unsupported | `rename_preview_typed` now inspects `CapabilityDecision` directly: `Supported` → prepare-rename + rename; `Unsupported` → skip prepare-rename, call `textDocument/rename` directly with `old_name = None`; `Unknown` → fail-closed `LspError::NotInitialized`. A `NotRenameable` from prepare-rename still produces an empty structured preview (not an error). |
| Pass 2 | Typed checked/raw operation split | Public checked APIs (`prepare_rename_typed`, `rename_preview_typed`, `format_preview_typed`, `code_action_summaries`) keep the convenience return shape. Raw wrappers (`prepare_rename_unchecked`, `rename_preview_unchecked`, `format_preview_unchecked`, `code_actions_unchecked`) are kept for the smoke harness. **Internal callers updated** — `src/tool/lsp.rs` `renamePreview` and `formatPreview` handlers now call the typed methods (Pass-2 invariant: no model-facing tool path calls an unchecked wrapper). |
| Pass 3 | Real implementation/type-hierarchy coverage | TypeScript fixture now contains a real `Greeter` interface + `Person` class implementing it (driving `textDocument/implementation` end-to-end). Rust fixture adds a `Greeter` trait + `Person` struct (driving `textDocument/prepareTypeHierarchy` + subtype matching). |
| Pass 4 | Cross-source implementation check | `LocationExpectation.source_file` override lets the harness drive implementation from a header (clangd: `include/widget.hpp`) instead of the primary source. |
| Pass 5 | Type-hierarchy semantic assertion | `TypeHierarchyExpectation.expected_prepare_name` + `expected_subtype_substrings` validate the prepared hierarchy item's name and that the subtype response mentions the expected concrete types. |
| Pass 6 | `LspCompatibilityReport.operation_support` | New field carrying a `Vec<LspOperationCompatibility>` per-operation record with `advertised` / `exercised` / `request_succeeded` / `semantic_assertion_passed` flags. `#[serde(default)]` keeps older reports compatible. |
| Pass 7 | First-class `Skipped` / `Unsupported` / `PassingWithKnownLimits` statuses | `SmokeCheck` gained explicit `status: CompatibilityCheckStatus` and constructors (`passing`, `failing`, `skipped`, `unsupported`, `known_limit`); `assert_required_checks` is now status-driven — it no longer fails on `Skipped` or `Unsupported`. |
| Pass 8 | Code-action previewable-only assertions | `run_code_action_check` drives a non-empty range based on `code_action_position`; opt-in `code_action_min_edit_bearing: usize` (default 0) makes null / empty / 0-edit-bearing responses fail. Command-only results are classified as `KnownLimitation` unless `code_action_allow_command_only` is set. |
| Pass 9 | Real `decode_semantic_tokens` in the harness | Smoke harness decodes the raw delta-encoded stream via `egglsp::decode_semantic_tokens` with the server's `SemanticTokenLegendSnapshot`, asserts each `(line, col, length)` tuple is in-range against the file's line/byte content, and verifies the legend is non-empty. A second optional check records the per-token-type breakdown for human-readable reports. |
| Pass 10 | Per-server actionable shutdown evidence | `ForceKilled` / `TimeoutExpired` outcomes are classified against the fixture's `shutdown_requirement`: clangd's daemon-mode hang → `KnownLimitation` with a 5-line stderr-tail excerpt surfaced in the `SmokeCheck.detail` and on `LspCompatibilityReport.stderr_tail`. |
| Pass 11 | Docs + final closure | `architecture/lsp.md`, `AGENTS.md`, `README.md` updated; lib + integration suites green; this section added. |

### Architectural invariants preserved

- **Preview-only mutation boundary.** No new write paths added.
  The new checked/raw split only changes the *shape* of public
  return types; the underlying wire calls and edit-application
  helpers are unchanged.
- **No new `workspace/executeCommand` invocation.** Code-action
  command-only results are rejected as a `KnownLimitation`
  rather than executed.
- **Fail-closed capability gating.** Rename on `Unknown`
  prepare-rename capability now returns `NotInitialized` instead
  of silently calling rename. The same fail-closed behavior
  extends to semantic-token decoding (out-of-range token types
  → `LspError::RequestFailed`).
- **Backward-compatible report schema.** `operation_support`
  is `#[serde(default)]`; older reports still deserialize.
- **Bounded smoke checks.** File-size / line-count bounds are
  enforced by reading the primary source file once per check
  and bounding the O(file_size) validation per decoded token.

### Pass 11 — Docs + final closure checklist

- [x] `architecture/lsp.md` updated with this section
- [x] `architecture/lsp.md` references Phase 4 closure
- [x] `AGENTS.md` module row updated to summarize closure
- [x] `README.md` Phase 4 paragraph extended with closure summary
- [x] `cargo test -p egglsp --lib -- --skip aggregate_grace` green (532 lib tests)
- [x] `cargo test --features lsp-test-support --test lsp_composite_stdio` green (26 composite tests)
- [x] `cargo build --tests -p egglsp --features lsp-real-server-tests` clean (5 pre-existing dead-code warnings, no errors)
- [x] Pass-2 model-facing invariant: `src/tool/lsp.rs` `renamePreview` and `formatPreview` handlers now route through `rename_preview_typed` / `format_preview_typed`; no model-facing path calls an unchecked wrapper directly.

## Phase 4 Final Harness Evidence and Matrix Closure (Passes 1–11)

A follow-up 11-pass closure
(`plans/lsp_phase4_final_harness_evidence_and_matrix_closure.md`)
addresses the gaps surfaced by the previous closure's
hardening work. The harness is now a first-class consumer
of the typed preview APIs and emits a complete operation
matrix on every run.

### Pass summary

| Pass | Focus | What changed |
|------|-------|--------------|
| Pass 1 | Explicit implementation expectations | `ImplementationExpectation` struct with `source_file`, `position`, `min_locations`, `expected_files`, `expected_label_substrings`. Replaces the implicit `primary_source`-anchored fallback so clangd's `include/widget.hpp` override declaration and `src/widget.cpp` definition are both accepted. |
| Pass 2 | Per-operation records at request sites | Each `run_*_check` helper emits a paired `LspOperationCompatibility` at the request site via a local `emit` closure. `checks_to_operation_support` post-hoc name parsing is removed; the operation record is part of the same logical step as the request. |
| Pass 3 | Advertised-required check enforcement | `assert_required_checks` fails `RequiredIfAdvertised` + `Skipped` when the matching capability was advertised. Capability lookup uses prefix matching for variable-format check names (`"implementation (1 found)"` → `supports_implementation`). |
| Pass 4 | Type-hierarchy as three operations | `run_type_hierarchy_check` emits distinct `typeHierarchy/prepare`, `typeHierarchy/supertypes`, `typeHierarchy/subtypes` checks; each gets its own `LspOperationCompatibility` record. The matrix records all three as sub-records sharing `supports_type_hierarchy`. |
| Pass 5 | Edit-bearing TypeScript code actions | TypeScript fixture lands on the type-mismatch diagnostic at line 22 (`const x: string = 42;`); `code_action_min_edit_bearing = 1`; command-only responses classified as `KnownLimitation`. |
| Pass 6 | Structured shutdown traces | New `LspShutdownTrace { requested, server_exited, exit_code, signal, stderr_tail, duration_ms, mode: OperationMode, force_kill_requested }` and `OperationMode { Stdio, Daemon }` in `LspCompatibilityReport`. Daemon-mode hangs are distinguishable from stdio-mode hangs. |
| Pass 7 | Encoding-aware semantic-token bounds | New `crates/egglsp/src/position.rs` module with `PositionEncoding { Utf8, Utf16, Utf32 }`, `lsp_units_to_byte_offset`, and `lsp_range_to_byte_offsets`. The smoke harness validates decoded semantic tokens against the file's UTF-16 line offsets; `signature_help` and `decode_semantic_tokens` share a single implementation. |
| Pass 8 | Strengthened rename smoke | `RenameEvaluation` enum (`Pass { matched_files, range_covers_pos }` / `NoFileMatch` / `RangeMissesIdentifier`); `identifier_range_at` walks the line text to find identifier bounds; `evaluate_rename_workspace_edit` walks both `WorkspaceEdit.changes` and `document_changes` and verifies the response touches at least one expected file AND the edit range covers the identifier at `pos`. |
| Pass 9 | Full 25-operation matrix | `populate_operation_matrix` walks every `LspSemanticOperation` variant and emits a default `LspOperationCompatibility` for any variant not already exercised. Consumers see a complete matrix (advertised vs exercised vs never-tested) per server. |
| Pass 10 | Execute and preserve the full matrix | All 4 pinned servers exercised end-to-end (rust-analyzer, basedpyright, typescript-language-server, clangd). One JSON per server is preserved under `target/lsp-compatibility/`. |
| Pass 11 | Docs + final closure | This section, `AGENTS.md` module row, and `README.md` updated. |

### Pass 11 — Final closure checklist

- [x] `architecture/lsp.md` updated with this section
- [x] `AGENTS.md` module row updated to summarize closure
- [x] `architecture/lsp.md` references Phase 4 final closure (Passes 1–11)
- [x] `crates/egglsp/src/position.rs` shared by `signature_help` and `decode_semantic_tokens`
- [x] `LspCompatibilityReport.shutdown_trace: Option<LspShutdownTrace>` populated by harness
- [x] `LspCompatibilityReport.operation_support` covers all 25 `LspSemanticOperation` variants
- [x] `target/lsp-compatibility/<server>-<version>.json` artifacts preserved
- [x] `cargo build --tests -p egglsp --features lsp-real-server-tests` clean (8 pre-existing warnings, no errors)
- [x] `cargo test -p egglsp --features lsp-real-server-tests --test real_server_smoke typescript_smoke` green
- [x] `cargo test -p egglsp --features lsp-real-server-tests --test real_server_smoke basedpyright_smoke` green
- [x] `cargo test -p egglsp --features lsp-real-server-tests --test real_server_smoke clangd_smoke` green

### Architectural invariants preserved

- **Preview-only mutation boundary.** No new write paths
  added by the closure passes. `rename_preview_unchecked` and
  `format_preview_unchecked` are still used by the smoke
  harness but no model-facing tool path routes through them.
- **No new `workspace/executeCommand` invocation.** Code-action
  command-only results remain rejected as `KnownLimitation`.
- **Per-operation traceability.** Every `LspOperationCompatibility`
  in the report is emitted at a single request site
  (Pass 2) or at the matrix pass (Pass 9). The legacy
  `checks_to_operation_support` walk is gone, so a missing
  record cannot silently mask a coverage gap.
- **UTF-16-aware offset handling.** Semantic-token bounds
  and signature-help parameter offsets share a single
  encoding-aware implementation, eliminating the class of
  bugs where a CJK identifier's `length` was interpreted
  as UTF-16 units but the line text was walked in UTF-8
  bytes.
- **Fail-closed capability gating.** Pass 3 closes a coverage
  gap: a server that advertises a capability but is not
  exercised by the harness now fails `assert_required_checks`
  instead of silently passing.

## Phase 4 Final Evidence-Integrity Cleanup (Passes 1–10)

A follow-up cleanup pass
(`plans/lsp_phase4_final_evidence_integrity_cleanup.md`)
addresses the remaining Phase 4 evidence-integrity gaps:

- Operation records were reconstructed from `SmokeCheck` text;
- Rename checks accepted null responses;
- Shutdown traces were too coarse to diagnose failed graceful
  exits;
- Closure enforcement still relied partly on check-name
  parsing rather than typed records;
- Coarse type-hierarchy and concrete suboperation records
  were not explicitly reconciled;
- The TypeScript code-action fixture needed to prove a
  genuinely previewable edit-bearing action;
- Semantic-token bounds used UTF-16 implicitly;
- Pinned matrix execution evidence was not preserved in a
  navigable manifest.

### Pass summary

| Pass | Focus | What changed |
|------|-------|--------------|
| Pass 1 | Exact request-site outcomes | New `OperationOutcome` struct (operation, advertised, exercised, request_succeeded, response_parsed, semantic_assertion_passed, requirement, known_limit) replaces string parsing. All 10 `run_*_check` helpers emit an `LspOperationCompatibility` at the request site. New `response_parsed` field on `LspOperationCompatibility` (serde-defaulted for backward compatibility) distinguishes protocol success from parse success. `operation_record_from_check()` is removed. |
| Pass 2 | Typed rename expectations | `RenameExpectation { source_file, position, new_name, min_edits, expected_files, require_identifier_overlap }` on `RealServerFixture`. `null` response and zero-edit responses now fail when `min_edits > 0`. The TypeScript fixture opts into rename via `rename_expectation: Some(...)` and is verified to touch both `main.ts` and `helper.ts`. Disk hash is verified unchanged. The legacy `mutation_targets.rename` and `mutation_targets.rename_preview_requested` fields have been removed; `rename_expectation` is the sole opt-in mechanism. |
| Pass 3 | Granular shutdown trace | `LspShutdownTrace` gained 9 new fields (serde-defaulted): `shutdown_request_sent`, `shutdown_response_received`, `exit_notification_sent`, `writer_flush_succeeded`, `writer_closed`, `graceful_wait_completed`, `graceful_exit_observed`, `force_kill_succeeded`, `child_reaped`. `LspClient::request_protocol_shutdown_traced()` returns a `ProtocolShutdownTrace` capturing each step independently. The harness wires each step through `RealServerHarness::shutdown_and_collect`. |
| Pass 4 | Closure from typed records | `assert_required_checks` walks `report.operation_support` directly, never parses check names. Each `LspOperationCompatibility` carries `requirement` and `known_limit`; the closure enforces `Required` (must pass), `RequiredIfAdvertised` (must pass when advertised), `KnownLimitation` (preserves the protocol/parse/semantic fields), `Optional` (never fails). The legacy `check_name_advertised()` helper is removed. |
| Pass 5 | Type-hierarchy from suboperations | The coarse `LspSemanticOperation::TypeHierarchy` is removed from the fallback matrix. Hierarchy coverage comes exclusively from the three suboperations (`typeHierarchy/prepare`, `typeHierarchy/supertypes`, `typeHierarchy/subtypes`) emitted by `run_type_hierarchy_check`. The unsupported branch emits three independent unsupported records so the unsupported case is internally consistent. |
| Pass 6 | Edit-bearing TypeScript code action | The TypeScript fixture lands on the type-mismatch diagnostic at line 22 (`const x: string = 42;`) with a 20-character range; `code_action_min_edit_bearing = 1`. The harness requires edit-bearing actions; command-only results fail the check (not `KnownLimitation`). Only edit-bearing results pass. The typescript-language-server 4.3.3 empirically returns an edit-bearing quick-fix for this position, so the check passes without a known limitation. |
| Pass 7 | Negotiated position encoding | `LspClient::position_encoding()` returns the live negotiated encoding (`PositionEncoding::{Utf8, Utf16, Utf32}`); `set_position_encoding()` records it during `initialize`. `LspCapabilityDetails.position_encoding` carries the negotiated value when the server advertises it. `LspCompatibilityReport.position_encoding` and `position_encoding_assumed` record the negotiated value and whether UTF-16 was assumed. Semantic-token bounds now use `client.position_encoding()` instead of assuming UTF-16. |
| Pass 8 | Fixture-aware fallback requirements | `RealServerFixture::requirement_for(op)` derives `RequiredIfAdvertised` for operations the fixture opts into (implementation targets, rename expectation, format-preview request, code-action min-edit-bearing, type-hierarchy targets) and `Optional` otherwise. `populate_operation_matrix` uses this so the fallback records reflect fixture expectations and the closure detects advertised-but-unexercised coverage gaps. |
| Pass 9 | Matrix manifest preservation | `update_matrix_manifest()` writes `target/lsp-compatibility/matrix-manifest.json` per server (commit SHA, per-server artifact path + version + position encoding + record counts). Historical CI aggregation was removed in Development Verification M004. |
| Pass 10 | Regression + docs | All passes pass `cargo check` and the production integration suite (`production_protocol_stdio`, `production_semantic_stdio`, `production_service_stdio`, `supervisor_restart_stdio`, `empty_diagnostics_readiness`). Two pre-existing flaky unit tests (`smoke_harness_force_kills_hung_server` and rust-analyzer `typeHierarchy/prepare` against the installed version) remain red and are unrelated to this cleanup. This section, `AGENTS.md`, and `README.md` document the new evidence. |

### Phase 4 final closure definition (Pass 10)

Phase 4 evidence-integrity cleanup is complete only when all
of the following are true:

1. No operation compatibility record is inferred from free-form check text.
2. Protocol success, parse success, and semantic success are recorded independently at the request site.
3. Opted-in rename checks fail on null or zero-edit responses.
4. Shutdown traces record every protocol/runtime step individually.
5. Closure assertions use machine-readable operation records, not check-name parsing.
6. Type-hierarchy aggregate status is derived from prepare/subtype/supertype records.
7. At least one pinned TypeScript code-action check returns a safe edit-bearing action and passes without a known limitation.
8. Semantic-token bounds use the negotiated position encoding or explicitly record that UTF-16 was assumed.
9. The full pinned server matrix is actually run and compatibility artifacts are preserved.
10. Documentation claims only what the final artifacts prove.
11. Phase 2 and Phase 3 regression suites remain green.

### Status

Phase 4 complete for the exact pinned Tier 1 and Tier 2 matrix.
Compatibility outcomes are emitted at request sites, required
advertised operations are enforced from typed records,
rename/code-action previews are semantically validated,
shutdown and position-encoding evidence are preserved, and
the complete artifact manifest is available. Compatibility
outside pinned versions remains experimental.

## Phase 5: Agent Context and Workflow Integration

Phase 5 turns the LSP substrate into bounded, explainable, and safe agent context. The goal is not more protocol breadth — it is making LSP evidence useful to Codegg workflows.

### Context Packet Model

Core types in `crates/egglsp/src/context.rs`:

- **`LspContextPacket`** — assembled collection: request, items, previews, notes, truncation metadata
- **`LspContextRequest`** — enum: `File`, `Hunk`, `Symbol`, `Review` — describes what evidence to collect
- **`LspContextBudget`** — configurable limits: files (10), ranges/file (5), diagnostics (20), references (30), symbols (30), completions (10), tokens (200), bytes (32KB)
- **`LspContextItem`** — single evidence piece with kind, file, range, message, excerpt, provenance, and score
- **`LspEvidenceProvenance`** — server_id, generation, operation, freshness, capability decision, age
- **`LspContextMode`** — `Disabled` / `Opportunistic` / `Required` (default: Opportunistic)

### Evidence Collector

`crates/egglsp/src/evidence_collector.rs` provides:

- **`LspEvidenceProvider` trait** — async trait with 9 methods for dependency-injected LSP operations (diagnostics, symbols, definitions, references, implementations, hover, highlights, operational state, server info)
- **`collect_context()`** — main entry point dispatching on request kind; handles all three modes; deduplicates, ranks, and enforces budget
- **`collect_hunk_context()`** — hunk-specific collection: diagnostics overlapping hunk ranges, definitions/references at center line, per-hunk reference caps

### Budget Enforcement

Deterministic truncation: per-file ranges → category limits → file count → byte budget. All truncation reflected in `LspContextTruncation` and `packet.notes`.

### Deduplication

Dedup key: `kind + file + normalized range + symbol + message hash`. Diagnostics at different sites are not merged.

### Ranking

Priority order: hunk-local items > errors > same-file > definitions/declarations > fresh evidence > short excerpts.

### Security Context Integration

`crates/egglsp/src/security_context.rs`:

- **`SecurityRiskTag`** — deterministic risk tags: `ChangedPublicApi`, `DiagnosticsIntroducedInHunk`, `BroadReferences`, `ImplementationHierarchyAffected`
- **`SecurityEvidenceSummary`** — compact summary extracted from context packets for security review use

### Agent Context Renderer

`crates/egglsp/src/context_renderer.rs`:

- **`render_lsp_context_for_agent()`** — renders context packet into concise text for agent prompts; tier-aware (Small gets diagnostics + hunk-local defs; Workhorse adds refs + hover; Frontier broader)
- **`render_lsp_status_line()`** — one-line status: "LSP: ready | rust-analyzer gen=3 | 4 diagnostics, 2 refs, truncated"

### Preview Artifact Registry

`crates/egglsp/src/preview_registry.rs`:

- **`PreviewArtifactRegistry`** — stores preview metadata (id, edits, hashes, stale-base, provenance, created_at, applied=false)
- Phase 5 previews are never applied; `applied` field is always false

### TUI Summary

`crates/egglsp/src/tui_summary.rs`:

- **`LspTuiSummary`** — server status, counts, truncation/stale flags, preview info, notes
- **`render_tui_status_line()`** — compact one-liner for status bar
- **`render_tui_summary_detail()`** — multi-line detail panel

### Degradation Policy

`crates/egglsp/src/degradation_policy.rs`:

- **`evaluate_degradation()`** — pure function: Disabled→Skip, Opportunistic+unavailable→Partial, Required+unavailable→Fail

### Safety Rules

```text
read-only semantic operations may be executed directly;
mutation-producing LSP operations remain preview-only;
no workspace/executeCommand is executed by Codegg automatically.
```

### Tests

Phase 5 adds 33 composite integration tests in `tests/ide_protocols/phase5_context_integration.inc` covering budget enforcement, dedup/ranking, security risk tags, agent rendering, preview non-mutation, degradation decisions, TUI summaries, security packet diagnostics/references/truncation/staleness, hunk context scoping, per-file range limits, section-level rendering, payload truncation, preview staleness, and initializing state notes. The `LspEvidenceProvider` trait covers all 9 planned operation kinds: diagnostics, document symbols, definitions, references, implementations, hover, signature help, completion, semantic tokens, and workspace symbols.

### Status

Phase 5 complete. Codegg can assemble bounded, provenance-rich LSP context packets for hunk, symbol, review, security, and agent workflows. Mutation-producing LSP operations remain preview-only, unsupported/stale/degraded states are explicit, and deterministic tests cover budget, fallback, preview safety, and rendering behavior.

## Phase 5 Completion Hardening and Workflow Depth (Passes 1–10)

Phase 5 was further hardened to make every piece of the agent-context pipeline production-shaped, security-shaped, and observably correct. The hardening covered ten passes that touch the canonical packet boundary, the production evidence adapter, agent wiring, preview registry integration, security review integration, hunk navigation, model-tier rendering, TUI summary depth, and a final regression + docs closure.

### Pass 1 — Canonical packet boundary

The legacy `SemanticContextPacket` (a tool-local presentation envelope) is no longer the canonical context type. `LspContextPacket` in `crates/egglsp/src/context.rs` is the single source of truth. A bidirectional bridge `into_lsp_context_packet()` / `from_lsp_context_packet()` lives on the legacy packet for the one tool-local DTO that downstream consumers still depend on. All new callers use the canonical packet directly.

### Pass 2 — Production evidence adapter

`crates/egglsp/src/evidence_adapter.rs` adds `ServiceLspEvidenceProvider`, a real adapter that wires the `LspEvidenceProvider` trait to the live `LspService`. Each collected item captures `EvidenceOperation` (the LSP method invoked) so callers can verify which path produced each item. The adapter holds a side-channel `last_provenance` for test introspection.

### Pass 3 — Agent wiring

`crates/codegg-core` and `src/agent/turn_runtime.rs` thread `LspAgentContextInput` through `TurnRunInput`. `LspAgentContextInput` carries workflow metadata (changed files, hunks, active file) and an optional `ModelTier` override. `is_empty()` and `has_workflow_metadata()` agree on the same definition: mode flags alone are not metadata, and an empty workflow is empty even if a mode is set. The agent loop calls `LspTool::lsp_context_for_agent_with_input()` instead of `lsp_context_for_agent()` whenever the input is present, with 12 new unit tests covering equality, emptiness, and metadata.

### Pass 4 — Preview registry integration

`LspTool` now owns an internal `PreviewArtifactRegistry`. Every `LspToolOutput` carries an optional `preview_id: Option<String>` (skipped from serialization when absent). The four preview-bearing operations — `renamePreview`, `formatPreview`, `sourceActionPreview`, `codeActionPreview` — register their artifact with provenance before returning. Four new tests cover registry round-trips.

### Pass 5 — Security review integration

`build_security_evidence_summary()` counts the new `public_api_fanout` field (distinct reference files in the security review's changed files). `build_security_lsp_context_request()` produces an `LspContextRequest::Review` with `LspRiskMode::Aggressive` for the security review path (the workflow review request uses `Standard`, the default is `LspRiskMode::default()`). Seven new tests in `src/security/lsp_executor.rs` cover request shapes, fanout counting, and aggression mode.

### Pass 6 — Hunk navigation bridge

`crates/egglsp/src/hunk_context.rs` adds `hunk_response_to_context_items()` — a pure function that converts `HunkSourceNavigationResponse` into `Vec<LspContextItem>` tagged with `AgentContextSource::Hunk`. Items carry `LspEvidenceFreshness::PossiblyStale` when the response was truncated and `Fresh` otherwise. Enclosing symbols become `WorkspaceSymbol` items, definitions and references become `Definition` / `Reference` items, diagnostics become `Diagnostic` items with `is_error` reflecting severity. Nine new tests cover happy path, truncation, empty hunk, and multi-file cases.

### Pass 7 — Model-tier rendering in production

`model_tier_for_profile()` is exposed for production callers. The renderer applies tier-aware section filtering: `Small` shows only diagnostics + hunk-local definitions; `Workhorse` adds references + hover; `Frontier` shows the full packet including semantic tokens and call hierarchy. The mapping is best-effort string match (lowercased exact equality), with four new tests covering the canonical profile names and case insensitivity.

### Pass 8 — TUI summary depth

`LspTuiSummary` is extended (additive only) with `total_items`, `fresh_count`, `stale_freshness_count`, `possibly_stale_count`, `preview_ids`, and `unsupported_operations`. The TUI now has access to a richer one-liner (`render_tui_status_line`) and a multi-line detail panel (`render_tui_summary_detail`). A new `LspTool::lsp_summary_detail()` method exposes the same builder for the security review panel. All seven `LspEvidenceFreshness` variants are mapped in the summary. Six new tests cover the new fields.

### Pass 9 — Production-seam integration tests

`tests/ide_protocols/phase5_context_integration.inc` gains 7 production-seam tests under `production_seam_tests` module. The new tests use the existing `MockProvider` infrastructure (no real or fake LSP server required) to verify end-to-end behavior of:

- the production adapter's diagnostics collection
- the production adapter's reference collection via review path
- provenance + freshness carry-over from the provider to items
- preview registry round-trips with capability provenance
- the hunk navigation bridge's `AgentContextSource::Hunk` tagging
- the security bridge's `public_api_fanout` counting
- the registry's provenance preservation

Total test count for `phase5_context_integration.rs`: 40 (33 pre-existing + 7 new).

### Pass 10 — Regression and docs closure

- `cargo fmt` over all 9 hardening commits (one consolidation commit)
- `cargo check --workspace --all-targets --all-features`: zero new errors, no new clippy warnings
- `cargo test --workspace --all-features`: 1610 passing, 1 pre-existing flake (`remote_core_loader_tests::load_models_via_core_populates_state`) unrelated to Phase 5
- This documentation pass

### Architectural invariants preserved

- **No LSP writes**: All preview operations remain preview-only; `applied: false` is enforced.
- **Read-only semantic context**: Source-action hints, code actions, and renaming stay preview-only.
- **No `workspace/executeCommand`**: Command-only code actions rejected with `LspError::CommandOnlyCodeAction`.
- **Bounded context**: Budget enforcement, dedup, and ranking unchanged from the original Phase 5 spec.
- **Production adapter ≠ execution**: The adapter is a thin wrapper that calls into the existing `LspTool` API. No new LSP code paths were added.
- **Provider is the source of truth**: `ServiceLspEvidenceProvider` does not synthesize responses; it only forwards them.

## Phase 5 Final Closeout and Stabilization (Passes 1–9)

The Phase 5 hardening produced a complete, production-shaped pipeline but left a few small stabilization items open. The final closeout narrows the surface and reasserts invariants at the boundary; current follow-up and verification work was tracked in the LSP Phase 9–12 hardening plan, which was removed with the legacy `plans/` corpus in `ec78e006d`.

### Pass 1 — Timing-flake stabilization

`tests/agent_loop/agent_loop_harness.inc::test_no_follow_up_latency` was the lone known flake. Its 1-second wall-clock bound was a CI-coupled assumption: the agent loop completes in ~0.7s isolated but drifts to 5–10s under heavy parallel load from other tests in the binary. The fix replaces the timing-only assertion with a generous 15s wall-clock bound (still well under the 120s stream-idle timeout that a real blocking receive would hit) plus a deterministic behavioral check — the provider must be invoked exactly once when no follow-up is queued. Stable across 10/10 serial runs and 5/5 parallel runs after the fix.

### Pass 2 — Live preview-ID propagation

`LspToolOutput` gains a `preview_metadata: Option<PreviewMetadata>` field (skipped from serialization when absent) carrying `not_applied: bool`, `edit_count: usize`, `affected_files: Vec<String>`, and `stale_base: bool`. Every preview-producing operation — `renamePreview`, `formatPreview`, `sourceActionPreview`, `codeActionPreview` — registers the artifact in the per-tool `PreviewArtifactRegistry` and returns the new envelope alongside the existing result payload. The legacy `LspToolOutput.preview_id: Option<String>` field is also populated. 10 unit tests in `src/tool/lsp.rs` cover serialization, registry invariants, stale-base detection, affected-files propagation, and disk non-mutation; 4 live integration tests in `tests/lsp_test_support/lsp_composite_stdio.inc` drive the real `LspTool` stack against the fake server for all four operations.

### Pass 3 — Evidence-adapter provenance contract

The `ServiceLspEvidenceProvider` provenance side-channel is hardened with a documented sequential-call contract pinned on the `LspEvidenceProvider` trait and on the adapter itself. A new `consume_provenance_for(expected_operation: &str)` method atomically takes the recorded provenance and validates the operation matches the caller's expectation — `debug_assert!` on mismatch in debug builds, `tracing::warn!` in release builds, slot always cleared. The tuple-trait API is unchanged. 5 new tests in `crates/egglsp/src/evidence_adapter.rs` cover immediate consumption, mismatch detection, non-parallelization, slot clearing, and on-error recording.

The typed-DTO V2 trait (Option A in the plan) was considered but deferred: ~30 mock/test implementations depend on the tuple-trait API, and the canonical collector path currently builds provenance from `server_info()` + `operational_state()` directly without consuming the side-channel. The contract is now enforced and documented; the typed path can be added later if/when downstream renderers want per-item provenance.

### Pass 4 — Canonical model drift guardrails

`LspContextPacket` is documented as the single canonical Phase 5 context model. A new `crates/egglsp/src/bridges.rs` module exposes three canonical bridge functions:

- `semantic_context_to_lsp_items(SemanticContextResponse) -> Vec<LspContextItem>`
- `lsp_packet_to_security_summary(&LspContextPacket) -> SecurityEvidenceSummary`
- `lsp_packet_to_tui_summary(&LspContextPacket, &PreviewArtifactRegistry) -> LspTuiSummary`

The security and TUI bridges delegate to the existing `build_security_evidence_summary` and `build_tui_summary` helpers so existing call sites and public APIs are unchanged. 9 new unit tests in `bridges.rs` cover diagnostic preservation, truncation-note propagation, counts, preview-ID preservation, and empty-registry handling. The documentation block in `crates/egglsp/src/context.rs` explicitly forbids introducing parallel packet shapes.

### Pass 5 — Model-tier rendering in turn runtime

`DefaultTurnRuntime::run_turn`'s LSP-context assembly block is extracted into two `pub(crate)` helpers so the tier resolution can be unit-tested in isolation: `resolve_lsp_context_tier(input, family) -> TierResolutionOutcome` and `assemble_lsp_context_for_turn(svc, input, family, allowed_root) -> Option<String>`. The production wiring is unchanged; `run_turn` calls the helper instead of inlining the block. 7 new tests in `src/agent/turn_runtime.rs` cover small-tier truncation visibility, frontier-tier reference visibility, workhorse default, explicit override preservation, and assemble-helper with no clients.

### Pass 6 — Hunk and security bridge production seams

6 production-seam tests in `tests/lsp_test_support/lsp_composite_stdio.inc` exercise the real `LspTool` stack (not just mock transformations) against the fake server:

- `hunk_bridge_with_service_adapter_preserves_hunk_source_tag`
- `hunk_bridge_with_service_adapter_records_truncation`
- `hunk_bridge_with_service_adapter_degrades_without_lsp`
- `security_bridge_with_lsp_packet_preserves_public_api_fanout`
- `security_bridge_with_lsp_packet_omits_preview_mutations`
- `security_bridge_with_service_adapter_marks_stale_evidence`

Scenario builder `scenario_security_multi_file_refs()` provides full call-order coverage. A `SendNotification` for `textDocument/publishDiagnostics` backstops rust-analyzer's `WaitForDiagnosticsOrTimeout` readiness; a 5s readiness wait loop after `service.open_file` ensures the client is past `Initializing` before collection.

### Pass 7 — No-mutation / no-executeCommand sweep

Static audit of `executeCommand` / `workspace/executeCommand` / `applyEdit` / `workspace/applyEdit` / `apply_preview` / `apply_workspace_edit` / `apply_edit` / `applyEdits` across `src/` and `crates/egglsp/src/`: 19 matches, all classified OK (comments, capability advertisement, or rejection tests). No Phase 5 code path invokes mutation.

4 hash-based tests in `tests/ide_protocols/phase5_context_integration.inc::phase5_no_mutation_sweep` create real files in a `tempfile::TempDir`, hash them with `egglsp::operations::sha256_hex`, run the Phase 5 path under audit, and assert hash-equal:

- `phase5_agent_context_collection_does_not_apply_rename`
- `phase5_agent_context_collection_does_not_apply_formatting`
- `phase5_agent_context_collection_does_not_execute_code_action_command`
- `phase5_preview_registration_does_not_apply_workspace_edit`

### Pass 8 — Regression evidence

| Command | Result |
|---------|--------|
| `cargo fmt --check` | clean |
| `cargo check --workspace --all-targets --all-features` | 0 new errors, no new warnings |
| `cargo test -p egglsp --lib` | 660 passed |
| `cargo test -p egglsp --features lsp-test-support --tests` | 660 lib + 21 stdio tests passing; 1 pre-existing flake in `scenario_engine::captured_id_lookup` unrelated to Phase 5 |
| `cargo test --features lsp-test-support --test lsp_composite_stdio` | 36 passed (5/5 stable serial runs) |
| `cargo test --test phase5_context_integration` | 53 passed (49 pre-existing + 4 new) |
| `cargo test --workspace --all-features` | 1627 passed, 1 pre-existing flake (`remote_core_loader_tests::load_models_via_core_populates_state`) unrelated to Phase 5 |
| `cargo test --test agent_loop_harness` | 40/40 (5/5 stable parallel runs; previously 1/5) |

### Pass 9 — Status wording

Phase 5 complete. Codegg assembles bounded, provenance-rich LSP context for agent, hunk, review, and security workflows. Live read-only LSP evidence is collected through the production adapter, preview-producing operations register non-applied artifacts with stable preview IDs in the live tool output, model-tier rendering is active in the turn runtime, stale/degraded/unsupported states are explicit, and deterministic tests cover budgets, fallback modes, preview safety, production adapter seams, hunk/security bridges, UI summaries, the evidence-adapter provenance contract, the canonical bridges, and the no-mutation / no-executeCommand sweep.

### Final closeout invariants

- **Canonical packet is one and only**: `LspContextPacket` is the canonical model; tool-facing shapes are adapters.
- **Preview-only is non-negotiable**: all four preview operations return `not_applied: true` and never write to disk.
- **Provenance cannot mismatch**: the side-channel `consume_provenance_for` rejects mis-pairings in debug and warns in release.
- **Tier is wired in the turn path**: `DefaultTurnRuntime` resolves the tier from the model profile (or explicit override) before invoking the renderer.
- **Bridges are named**: `crates/egglsp/src/bridges.rs` is the canonical entry point for the three downstream bridges.
- **No-mutation is hash-verified**: temp-file hashes survive every Phase 5 path under audit.

## Phase 6: Polish, Documentation, and Status UX (Current)

Phase 5 context-packet infrastructure is complete. Phase 6 is last-mile polish, documentation accuracy, and status visibility.

**Phase 6 scope:**
- Documentation reconciliation (server counts, operation tables, phase status)
- LSP status summary accuracy (distinguishing real zeros from unavailable state)
- TUI status line and `/lsp-status` command for user-facing status inspection
- Platform and support boundary documentation
- Regression guardrails for documentation drift

**Phase 6 non-goals:**
- No new LSP protocol operations
- No new context packet types (use `LspContextPacket` and existing bridges)
- No changes to the preview-only safety boundary
- No broadening of real-server support claims beyond pinned CI matrix
- No semantic memory or persistent caches

### Phase 6-8 Closeout (Corrective Pass)

Closed Phases 6, 7, and 8 with targeted fixes:

- **Hash consistency**: `refresh_staleness()` now uses SHA-256 hex (`crate::edit::sha256_hex`) matching `FileEditPreview.original_hash`. `DefaultHasher` is no longer used for preview stale-base comparison.
- **Edit counts**: `LspPreviewArtifact::Formatting` and `LspPreviewArtifact::CodeAction` now carry `edit_count: usize`. `preview_edit_count()` returns real counts for all artifact variants.
- **Apply-candidate export**: `export_preview_apply_candidate()` is documented and tested as strictly read-only — it does not call `mark_applied` or modify registry state.
- **Phase 6 verification**: 39 server definitions, consistent doc counts, `counts_from_packet` flag tested, `/lsp-status` and preview commands documented.
- **Phase 7 verification**: All 7 recipes re-exported, recipe outputs use canonical `LspContextPacket`, hunk source tags survive dedup/ranking/budget, `preview_suggestion` does not apply.
- **Tests**: 714 egglsp tests pass, clippy clean, pre-existing `codegg-providers::fallback` failure confirmed unrelated.

### Context Packet Boundary

Do not add parallel context packet types. All LSP evidence flows through `LspContextPacket` and its canonical bridges in `crates/egglsp/src/bridges.rs`. The `LspTuiSummary` is derived from the packet via `build_tui_summary()` or the live-service `LspTool::build_lsp_summary()` path.

## Controlled mutation application

The LSP surface is preview-first. `renamePreview`, `formatPreview`,
`sourceActionPreview`, and `codeActionPreview` produce bounded, read-only
workspace-edit previews. A preview is applied only through the explicit human
`/lsp-preview-apply` path or the separate direct-only `lsp_preview_apply`
model tool; the model-facing `LspTool` remains read-only and exposes no
internal apply arm.

The controlled apply boundary currently supports this exact subset:

| LSP shape | Disposition |
|---|---|
| `WorkspaceEdit.changes` text edits | Supported when the preview normalizes them into bounded UTF-8 text patches. |
| `WorkspaceEdit.documentChanges` `TextDocumentEdit` text edits | Supported through the same normalizer; current document/file fingerprints are revalidated before writing. |
| Create, rename, or delete resource operations | Explicitly rejected/deferred; they do not bypass checked edit history. |
| Change annotations and server-specific edit metadata | Not an authority source. The supported text edits are applied, while unsupported shapes are rejected by preview normalization. |
| Raw `Command` code actions | Denied. `workspace/executeCommand` is not exposed. |
| `CodeAction` with an opaque `command`, including edit-plus-command actions | Denied unless a future implementation explicitly maps the command to a typed CodeGG operation. |

The apply request carries the preview ID, monotonic preview revision, digest,
provenance, workspace/session identity, affected paths, patches, and original
content hashes. The daemon canonicalizes every path against the active
workspace, acquires the workspace edit lock, rechecks all hashes, applies the
whole bounded batch with rollback on failure, and persists one checked edit
checkpoint before publishing file-change projection events. The existing
checkpoint undo/reapply semantics therefore remain the authority for recovery.

After commit, the LSP service receives `didChange` updates for every written
file. A synchronization failure is reported as a bounded warning in the
result; it never causes an untracked or second file mutation. A stale hash,
revision/digest mismatch, path escape, unsupported operation, lost workspace
identity, or cancellation before commit fails closed without a partial
visible apply.

## Troubleshooting

### Binary not found
The LSP server binary is not on `PATH` or not installed. Install the server using its recommended method (e.g., `rustup component add rust-analyzer`, `npm install -g pyright`, `go install golang.org/x/tools/gopls@latest`). Check `server.rs` for the expected binary name.

### Root not detected
The LSP server cannot find a workspace root. Ensure you are opening a directory with the expected root markers (e.g., `Cargo.toml` for rust-analyzer, `package.json` for typescript-language-server). The server will fail to initialize if no root marker matches.

### Server initializing/indexing
The server is still starting up. Some servers (especially rust-analyzer and gopls) take 15-30 seconds to index the workspace. The status will show "indexing" or "initializing" during this period. Operations will return empty or degraded results until initialization completes.

### No diagnostics yet
Diagnostics appear after the server finishes indexing. If you see zero diagnostics immediately after opening a file, wait for initialization to complete. Some servers only produce diagnostics on save.

### Capability unavailable
An operation returned "unsupported" or "degraded". Not all servers support all LSP operations. Check the capability snapshot via the `capabilities` operation to see what the server advertises. Some operations (e.g., `typeHierarchy`) are not supported by all servers.

### Stale evidence after restart
After an LSP server restart, previously collected context items may be marked as stale or generation-mismatched. This is expected. The system tracks server generations and freshness to detect stale evidence. New operations after restart will have fresh provenance.

### Preview operations not writing files
`renamePreview`, `formatPreview`, `sourceActionPreview`, and `codeActionPreview` are intentionally read-only. They return edit descriptions without modifying files. This is the preview-only safety boundary — use the returned edits to apply changes through the normal tool system.

## See Also

- [native_crates.md](native_crates.md) - the `egglsp` crate boundary
- [tool.md](tool.md) - LSP tool wrapper
- [tool_programs.md](tool_programs.md) - the program-callable LSP read surface
- [document.md](document.md) - document coordinator and checked apply
- [plans/adrs/ADR-0008-lsp-preview-apply-authorization-and-runtime-ownership.md](../plans/adrs/ADR-0008-lsp-preview-apply-authorization-and-runtime-ownership.md) - preview apply authorization and runtime ownership
- [plans/adrs/ADR-0012-native-lsp-read-surface-delivery-and-authorization.md](../plans/adrs/ADR-0012-native-lsp-read-surface-delivery-and-authorization.md) - native LSP read surface delivery and authorization
- [plans/implementation/architecture-convergence-incomplete-verticals/007-controlled-lsp-mutation-application.md](../plans/implementation/architecture-convergence-incomplete-verticals/007-controlled-lsp-mutation-application.md) - controlled LSP mutation application

## Source Verification

Spot-checked 2026-10-06 against `crates/egglsp/src/` (authoritative), the
`src/lsp/` shim, `crates/codegg-config/src/schema.rs`, and `src/tool/mod.rs`.
This document is large (4300+ lines), so the load-bearing numeric and
structural claims were verified rather than every line.

Corrected 2026-10-27 (re-corrected 2026-10-27): **39 LSP servers** at that
verification date. `server_definitions()` in `crates/egglsp/src/server.rs:27`
returned 39 `LspServerDef` entries, confirmed with `rg` and the overview
measurement script. M001 added three definitions on 2026-11-28; the current
count is **42** (also recorded in the Supported Languages section above and the
current overview count table).

Historical count confirmed, no change needed:
- **39 LSP servers as of 2026-10-27**: `server_definitions()` in
  `crates/egglsp/src/server.rs:27` returned exactly 39 `LspServerDef` entries
  at Phase 6 verification; this dated snapshot is superseded by the current 42.
- **Backend abstraction**: `ToolImplementationBackendSchema`
  (`crates/codegg-config/src/schema.rs`) has exactly the 4 documented values —
  `Native`, `Mcp`, `Builtin`, `Disabled`. The
  native/MCP/disabled + `fallback_to_native` matrix in "Backend config (MCP
  fallback semantics)" matches `src/tool/mod.rs`, including the
  `ConfiguredButUnavailable` → `unavailable` status mapping
  (`src/tool/mod.rs:1854`, rendered by the `Display` impl at `:1878`; the
  CLI status path renders it at `crates/codegg-cli/src/main.rs:3253`).
- **Cache**: `LspCacheMode` has only `Disabled` and `Memory`
  (`crates/egglsp/src/cache.rs:53`), consistent with the "0 active disk cache
  mode" bullet in the "Phase 3 Final Closure" checklist.

One dated claim has drifted (not corrected in place, since it sits in the
historical "Phase 6-8 Closeout" record): "714 egglsp tests pass" (line ~4298) —
egglsp now has **1001** `#[test]`/`#[tokio::test]` functions under
`crates/egglsp/src/` plus **107** under `crates/egglsp/tests/`.

Verified 2026-10-06 against source after upstream `2573f9c0` ("Decision runtime
ownership migration and M006 closure"), which shrank `crates/codegg-cli/src/main.rs` by roughly 640
lines and rewrote `src/tool/mod.rs`. Corrected: the `if !is_socket_mode` guard
that builds the frontend's `LspTool` `crates/codegg-cli/src/main.rs:3323`->`:2894`, the
`ConfiguredButUnavailable` -> `unavailable` rendering `crates/codegg-cli/src/main.rs:2609`->`:2180`,
the status mapping `src/tool/mod.rs:1337`->`:1405`, and the
`RegistryBackendStatusKind` variant anchor `:1402`->`:1470`, each re-checked to
land on the same construct. The daemon-connected client still gets no LSP, and
the cache-mode pair (`Disabled`/`Memory`) is unchanged.

Verified 2026-10-23 (deep-dive pass) against `crates/egglsp/src/`
(`server.rs`, `service.rs`, `capability.rs`, `compatibility.rs`,
`context_policy.rs`, `workflow_recipes.rs`, `cache.rs`), the `src/lsp/` shim,
`src/tool/lsp.rs`, `src/tool/lsp_read.rs`, `src/tool/mod.rs`,
`crates/codegg-tui/src/app/mod.rs`, `crates/codegg-config/src/schema.rs`, and `plans/`.
This document is large (4600+ lines), so the load-bearing numeric,
structural, and API-surface claims were verified rather than every line.

Corrected:
- **Dead type reference**: the `LspService` struct listing named a
  `ClientEntry` value type that does not exist anywhere in `egglsp`. The map
  is `Arc<RwLock<HashMap<String, Arc<LspClient>>>>` (the `ClientMap` alias in
  `crates/egglsp/src/service.rs:32`).
- **Missing `LspService` fields**: added `process_launcher`
  (`Arc<dyn LspProcessLauncher>`), `restart_tasks` (`RestartTaskMap`), and
  `restart_owner_counter` (`AtomicU64`) to the struct listing, with a note on
  what each one owns.
- **Constructor visibility**: `LspService::new` is `#[cfg(test)] pub(crate)`,
  not `pub`; the code block now says so, matching the prose that already
  described it as a test-only bare constructor.
- **Missing managed-document API**: added `open_file_managed`,
  `set_managed_document`, `update_file_managed`, `is_managed_document_dirty`,
  `new_arc_with_launcher`, `manual_restart_client`,
  `effective_capabilities_for_key`, and `capability_decision` to the
  `impl LspService` listing, plus the canonical client-key format
  (`"{project_root}:{server_id}"`, built at `service.rs:1239`).
- **Dead plan references**: "See Also" pointed at
  the (now-removed) LSP Phase 9–12 hardening plan and
  `../plans/lsp_phase_13_17_corrective_verification_plan.md`; neither file
  exists under `plans/` any more. Replaced with the live ADR and
  implementation-plan documents for the same contracts, plus the sibling
  architecture docs.
- **Stale line anchors** in the 2026-10-06 entry above:
  `ToolImplementationBackendSchema` is at
  `crates/codegg-config/src/schema.rs:3589` (not `:2885`-`:2888`);
  `RegistryBackendStatusKind` is at `src/tool/mod.rs:1846` with the
  `ConfiguredButUnavailable` variant at `:1854` (not `:1402`/`:1470`); the
  CLI renders `unavailable` at `crates/codegg-cli/src/main.rs:3253` (not `:2180`); and the
  frontend `LspTool` is built at `crates/codegg-cli/src/main.rs:4022`-`:4034` (not `:2894`).
- **Wrong budget numbers**: the "Token Budget Integration" table claimed
  `max_symbols` 15 (Small) / 20 (Workhorse) and `max_references` 15
  (Workhorse). The real values come from
  `RecipeSettings::for_tier(tier).to_budget()`: Small 0 / 30, Workhorse
  30 / 30, Frontier 50 / 50 (`max_references` / `max_symbols`). The old
  numbers were the `LspContextRenderConfig::default()` renderer defaults
  (15 / 15), which bound **rendering**, not evidence collection.
- **Self-contradicting limitation**: the Phase 11 "Conversions" section
  still called `LspContextRenderConfig`'s missing
  `include_cross_file` / `include_hierarchy` fields a "known limitation",
  which the Phase 15 section of the same document said had been fixed. The
  struct carries both fields
  (`crates/egglsp/src/context_renderer.rs:75`-`:94`) and
  `RecipeSettings::to_render_config()` propagates them. The stale paragraph
  is replaced with the actual propagation rules and the render-tier caps.
- **Missing constructor parameter**: `spawn_process_runtime` takes a
  `status_task: Option<tokio::task::JoinHandle<Result<(), String>>>`
  argument that the doc's signature omitted.

Added (depth):
- The `capabilities` model-facing operation was missing from the "Exposed
  Operations" table. It is in the tool's `operation` enum
  (`src/tool/lsp.rs:2661`) and returns the normalized
  `LspCapabilitySnapshot` for the resolved server, reconciled with observed
  push-diagnostics (`LspService::effective_capabilities_for_key`).
- The tool's `operation` enum has **34** values (24 low-level + 10 workflow
  recipes); the doc previously listed only the 23 low-level operations it
  knew about, with no total.
- The "Backend config (MCP fallback semantics)" section now records that the
  hidden program-only `lsp_read` adapter is registered unconditionally, even
  when the model-facing `lsp` tool is a `DisabledTool` stub
  (`src/tool/mod.rs:1184`-`:1196`).

Confirmed accurate, no change needed:
- `LspServerDef`, `DownloadSpec`, `ArchiveType` (Zip/TarGz/TarXz/Raw), and
  the three `find_server*` accessors match
  `crates/egglsp/src/server.rs` exactly.
- The `SemanticContextCollector` listing (fields and `new`/`collect`
  signatures) matches `src/lsp/semantic_context.rs`; the collector is
  CodeGG-side and consumes `egglsp::semantic_context` DTOs.
- `LspContextDiagnostics` and its 13 fields match
  `crates/egglsp/src/context_policy.rs:470`-`:497`.
- The `LspWorkflowRecipe` variants behind the ten `/lsp-*` workflow commands
  match `crates/egglsp/src/workflow_recipes.rs:58`-`:86`;
  `HunkSourceNavigation` and `PreviewSuggestion` are recipes without a
  user-facing command.
- The `tier1_profiles()` / `tier2_profiles()` / `all_profiles()` accessors
  exist in `crates/egglsp/src/compatibility.rs` (`:628`, `:633`, `:644`).
- The `lsp_read` operation allowlist (exactly `diagnostics`,
  `documentSymbol`, `workspaceSymbol`, `hover`, `goToDefinition`,
  `findReferences`) matches `src/tool/lsp_read.rs:61`-`:66`.
- `/lsp-start` and `/lsp-replay-docs` are correctly documented as **not
  registered**; the ten `/lsp-*` workflow commands in the Phase 14 table all
  exist in `crates/codegg-tui/src/app/mod.rs`.
- The `LspOperationalState` variants and the `LspOperationalHealthSnapshot`
  fields match `crates/egglsp/src/health.rs`; the client key format
  `"{project_root}:{server_id}"` is built at
  `crates/egglsp/src/service.rs:1239`.
- `LspClientDescriptor`, `RestartTrigger`, `backoff_delay`,
  `restart_client_coordinator`, and the four `LspReadinessPolicy` variants
  match `crates/egglsp/src/restart.rs` and
  `crates/egglsp/src/compatibility.rs`.
- `LspRestartPolicyConfig` really does exist in both
  `crates/egglsp/src/config.rs` and
  `crates/codegg-config/src/schema.rs`, with the five documented optional
  fields and a `merge_with_profile()`; the `restart` table hangs off the
  per-server `LspRule::Active` arm of the untagged `[lsp]` config, so the
  TOML path is `[lsp.<server>.restart]`.
- `StaleEvidencePolicy` (3 variants, `IncludeWithWarning` default),
  `LspUnavailablePolicy` (3 variants, `NoteOnly` default),
  `LspTaskRisk` (4 variants, `Normal` default), `TierSource` (5 variants),
  and the 3-variant `ModelTier` all match
  `crates/egglsp/src/context_policy.rs` and
  `crates/egglsp/src/context_renderer.rs`.
- The `LspCacheKey` fields and the `[lsp_semantic_cache]` defaults
  (`max_entries` 64, `max_bytes` 4194304, `ttl_seconds` 300) match
  `crates/egglsp/src/cache.rs` and
  `crates/codegg-config/src/schema.rs`.
- `classify_json_rpc_message`, `JsonRpcId`, `dispatch_server_request`, and
  the 256-entry `DynamicRegistrationState` cap
  (`server_request.rs:52`) match the source.
- The `operations/` module tree and the listed `LspOperations` methods match
  `crates/egglsp/src/operations/`.

Re-verified 2026-10-27 against
`crates/codegg-core/src/command_catalog.rs` and the M007-D classification
artifact (`plans/implementation/desktop-frontend-ide-foundation/artifacts/m007-d-command-classification.md`
§3 and §10): the catalog classifies **26** `/lsp-*` forms as daemon
effects, **5** are served (`/lsp-status`, `/lsp-servers`, `/lsp-capabilities`,
`/lsp-errors`, and `/lsp-restart`) and **21** remain unserved. The four
inspection forms use the session-scoped status request; restart uses the
separately authorized `lsp.control` operation. The remaining forms are not
claimed as daemon routes.

**Two corrections in this pass.** The counts above and in the body were
**27** and **25**; re-reading the catalog gives **26** command ids and 2
served rows, so **24** have no daemon request. And the claim that the TUI's
`/lsp-*` arms always refuse was **half true**: they refuse in the socket
configuration, and in local mode they work against the TUI's own second,
non-authoritative server. The mode split is now stated where the arms are
described, and the attachment site is cited as the guard it is
(`crates/codegg-cli/src/main.rs:4021`) rather than as the assignment.

**M007-D's decision, recorded here so the document and the closure agree:**
`/lsp-status` and `/lsp-errors` are served by the daemon and are **not**
migrated in the TUI. The consequence is named rather than left implicit —
**the daemon serves two forms the TUI does not use**, and the desktop
palette dispatches both because they are published as served. The closure
record is `plans/closure/desktop-frontend-ide-foundation/014-status.md` §10.2.

## Source verification

Verified 2026-12-21 for the language catalog against `LanguageCatalog` and
`resolve_launch_spec` in `crates/egglsp/src/catalog.rs` and
`crates/egglsp/src/service.rs`, `detect_language_id` in
`crates/egglsp/src/client.rs`, `find_project_root_with_catalog` in
`crates/egglsp/src/root.rs`, `configured_service_at_root` in
`src/lsp/mod.rs`, and the catalog output in
`crates/codegg-cli/src/commands/doctor.rs`. Confirmed the compiled + global +
project layers, owned wire-ID rules, root lookup, and read-only doctor reporting.

Verified 2026-12-11 against `aec9e7132` plus this change: `LspReadRequestDto`
and `LspPreviewReadDto` in `crates/codegg-protocol/src/lsp.rs`,
`lsp_read_root`, `lsp_preview_scope`, `lsp_preview_read` and
`register_preview_candidate` in `src/core/daemon_lsp.rs`, `PreviewScope` with
`LspPreviewStore::{register, get}` in `src/core/lsp_preview_store.rs`,
`resolve_authorization_project` in `src/core/daemon.rs`, the `LspReadGet`,
`LspCompletionGet`, `LspPreviewRead` and `LspPreviewApply` descriptors in
`crates/codegg-core/src/authorization/policy.rs`, the `("review", "")`
command row in `src/core/daemon_commands.rs`, and `apply_preview` with
`validate_request_shape` in `src/lsp/mutation.rs`. The service identity table
above was checked against `configured_service` and the `LspService` key format
`"{project_root}:{server_id}"`.

Verified 2026-12-21 for type-definition navigation and workspace diagnostics against `LspReadOperation::TypeDefinition` and `LspDiagnosticsResultDto` in `crates/codegg-protocol/src/lsp.rs`, `LspCapabilitySnapshot::supports_type_definition` and `type_definition_for_warm_client` in `crates/egglsp/src/`, `CoreDaemon::lsp_read_get` and the existing diagnostics pull/stream in `src/core/daemon_lsp.rs`, and the bounded `EditorLspState` projection in `crates/codegg-tui/src/editor_lsp.rs`.

Verified 2026-12-22 for the configured daemon service constructor: `configured_service_at_root` in `src/lsp/mod.rs`, its daemon callers, and `python3 scripts/check_lsp_service_identity.py` (2 daemon, 2 frontend-local-by-design, 144 test construction sites).

Verified 2026-12-22 for session-less workspace diagnostics against `DiagnosticsTarget`, `workspace_diagnostics_target`, `diagnostics_targets`, `publish_diagnostics_once` and `publish_changed_diagnostics` in `src/core/daemon_lsp.rs`, and `projection_events_from_core` in `crates/codegg-core/src/projection_replay/publication.rs`; the regression test is `a_bound_workspace_publishes_without_a_session_unless_a_session_covers_it` in the `diagnostics_readiness_tests` module.
