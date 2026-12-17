# Context Ledger Architecture

Tool output artifact storage with in-memory storage and
token-budget-aware projection.

## Purpose

Reduces context window usage by compressing verbose tool outputs while
preserving diagnostic detail. Provides `context_read` for on-demand
artifact recovery. Separately, the `eggcontext` crate provides
deterministic token counting (see [Related Docs](#related-docs)).

**Production persistence.** Production session tools construct
`FileArtifactStore::new(&execution.workspace_root)`, writing bounded
10 MiB records under `.codegg/context_artifacts` via temp-file + rename
so handles survive daemon restart. `InMemoryArtifactStore` remains for
tests. The stale claim that production artifacts are session-local /
in-memory is corrected: `FileArtifactStore` is the current production
store.

## Media payload sidecars and projection

`ContextArtifactStore::put_media_bytes` and `get_media_bytes` keep media payloads
separate from textual artifact records; `MAX_MEDIA_ARTIFACT_BYTES` bounds each
payload. `MediaPartDto` carries a handle and bounded metadata, not payload bytes,
and `project_media_part` validates a tool-scoped handle and metadata before
copying the DTO. This helper is not yet connected to the protocol projection
adapters or durable session-part conversion: a persisted media part and
handle-only transcript replay are not implemented. Do not infer replay support
from the sidecar or validator alone.

## Where It Lives

### Application context module (`src/context/`)

| File | Purpose |
|------|---------|
| `mod.rs` | Module root, re-exports, integration tests |
| `artifact.rs` | `ContextArtifact`, `ArtifactKind`, store trait & impls |
| `handle.rs` | `ContextHandle` parser, error types, `clamp_to_char_boundary` |
| `projection.rs` | `ToolOutputProjection`, `ProjectionConfig`, `project_tool_output()` |
| `read_tool.rs` | `ContextReadTool` (Tool trait impl) |
| `block.rs` | `ContextBlock`, `CacheClass`, `ContextBlockId`, `Lossiness` |
| `block_builder.rs` | `ContextBlockBuilder` |
| `packer.rs` | `ContextPackBudget`, `ContextPackResult`, `OmissionReason` |
| `plan.rs` | `ContextPlan`, `ContextPlanMode`, `PlannedMessage` |
| `policy.rs` | `decide_policy`, `ContextPolicyDecision`, tool palette reduction |
| `cache_stats.rs` | `ContextCacheStats`, `CacheStatsEntry` |
| `effective_cost.rs` | `EffectiveCostAnalysis`, `EffectiveCostAction` |
| `tool_hash.rs` | `tool_definitions_hash` for stable tool-definition fingerprints |
| `usage_normalize.rs` | `normalize_from_finish`, `NormalizedProviderUsage` |
| `volatile_tail.rs` | Volatile-tail compaction (disabled by default, observe-only) |

### Token counting crate (`crates/eggcontext/`)

Deterministic token estimation. See [Related Docs](#related-docs).

## How It Works

### Artifact Lifecycle

1. **Tool executes** and produces raw output.
2. **`project_tool_output()`** detects kind from tool name, extracts
   metadata (touched files, commands, errors), and compresses output
   to fit a token budget.
3. **Artifact stored** via `ContextArtifactStore::put()` keyed by
   `ctx://` handle.
4. **Model sees** projected text with optional `ctx://` handle.
5. **Model recovers** full content via `context_read` tool.

`context_read` returns one exact UTF-8-safe page (20,000 bytes by default,
64,000 maximum) and an explicit next byte offset. Its result bypasses another
projection pass, preventing a page from being compressed into an inaccessible
preview.

### The artifact cache's retention

`.codegg/context_artifacts` is machine-written and bounded by the policy
`src/context/artifact.rs` declares: `MAX_ARTIFACT_AGE_DAYS` (7 days) and
`MAX_ARTIFACT_TOTAL_BYTES` (100 MB). `gc_context_artifacts_dir` performs the
reclaim, oldest-first, by the record's own `created_at_ms`.

The policy is applied in production by `src/workspace_cache.rs::gc_workspace_caches`,
which the daemon calls at the turn boundary — `src/core/daemon_turns.rs`, where
the turn's authoritative `execution.workspace_root` is bound. The call sits
behind a cheap gate: a turn that finds no aged file and a cache under the cap
pays for a directory listing, not for a parse of every artifact. The sweep
reaches the artifact cache and the test-run log tree and nothing else under
`.codegg/`.

### Handle Format

`ctx://tool/{session_id}/{turn_index}/{tool_call_id}`
`ctx://evidence/{session_id}/{checkpoint_id}/{evidence_id}`

Parsed by `ContextHandle::parse()` (`handle.rs`). Tool handles are built
by `ContextHandle::build_tool()`; checkpoint-scoped evidence handles are
built by `ContextHandle::build_evidence()`. Both reject empty segments
and `/`, control chars, and whitespace in segments. Tool-handle wire
strings are unchanged from all historical runtimes.

Evidence handles resolve through the same durable `FileArtifactStore`
via `context_read` with exact same-session matching. `evidence_id` is a
deterministic host-chosen identity (source ordinal/kind plus digest),
never a model-invented path. `ArtifactKind::ContinuationEvidence`
(`continuation_evidence`) backs new evidence artifacts; old artifact JSON
remains readable.

### Projection Logic (`projection.rs`)

When `project_tool_output()` is called:

1. **Detect kind** from tool name (`bash`/`exec` → ToolResult,
   `read` → ReadResult, `diff` → Diff, `webfetch` → WebFetch,
   `image` → Image).
2. **Extract metadata**: touched files, commands run, test results,
   errors.
3. **Project output**:
   - **Success**: pass through if ≤ `max_success_tokens`, else use the
     generic 20-line preview. Source `read` results instead preserve a
     contiguous prefix up to at least 4,000 estimated tokens and disclose the
     next line offset. A `context_read` result is already an exact bounded
     artifact page, so it is not projected a second time.
   - **Failure**: collect high-priority lines (errors, panics,
     tracebacks — deduplicated, capped 30) and medium-priority
     lines (warnings, test results — deduplicated, capped 20).
4. **Returns** `ToolOutputProjection` with `model_text`, `summary`,
   `status`, and metadata.

### Artifact Store Implementations

- `InMemoryArtifactStore` — `tokio::sync::RwLock<HashMap<String, ContextArtifact>>`
- `FileArtifactStore` — filesystem-backed (`artifact.rs:129`)

## Key Types & APIs

### ContextHandle (`handle.rs`)

```rust
pub struct ContextHandle {
    pub session_id: String,
    pub kind: ContextHandleKind,
}

pub enum ContextHandleKind {
    Tool { turn_index: usize, tool_call_id: String },
    Evidence { checkpoint_id: String, evidence_id: String },
}
```

| Method | Signature | Notes |
|--------|-----------|-------|
| `parse()` | `fn(&str) -> Result<Self, ...>` | Validates both `tool` and `evidence` forms, rejects unsafe chars |
| `build_tool()` | `fn(&str, usize, &str) -> Result<String, ...>` | Checked construction, wire-compatible |
| `build_evidence()` | `fn(&str, &str, &str) -> Result<String, ...>` | Checkpoint-scoped evidence handles (M003) |
| `render()` | `fn(&self) -> String` | Canonical wire string |
| `turn_index()` / `tool_call_id()` | `fn(&self) -> Option<...>` | Tool accessors preserving historical call sites |
| `checkpoint_id()` / `evidence_id()` | `fn(&self) -> Option<&str>` | Evidence accessors |
| `same_session()` | `fn(&self, &str) -> bool` | Exact session match |

### ContextArtifact (`artifact.rs:34`, 11 fields)

```rust
pub struct ContextArtifact {
    pub handle: String,
    pub session_id: String,
    pub turn_index: usize,
    pub tool_call_id: Option<String>,
    pub tool_name: Option<String>,
    pub kind: ArtifactKind,
    pub created_at_ms: i64,
    pub content_hash: String,
    pub redacted_content: String,
    pub raw_bytes_len: usize,
    pub estimated_tokens: usize,
}
```

### ArtifactKind (`artifact.rs:11`)

```rust
pub enum ArtifactKind {
    ToolResult, CommandOutput, ReadResult, Diff,
    TestOutput, WebFetch, Image,
    ContinuationEvidence, // `continuation_evidence` (M003)
}
```

M003 evidence bounds (`src/context/evidence.rs`): max 64 refs per
checkpoint, max 256 KiB total new evidence bytes per checkpoint, max
64 KiB per single evidence artifact, max 280 chars per ref summary.
Selection prioritizes user steering → failures/errors → tests →
decisions/constraints → recent assistant evidence; `ToolCall` argument
JSON is never persisted. Evidence text persists visible `User`/`Assistant`
text only (provider-private reasoning excluded) through secret/URL
redaction; the content digest always covers the redacted stored body.
Deterministic `ctx://evidence/...` handles converge on identical content;
conflicting writes to the same handle fail closed. Missing optional
evidence degrades to the checkpoint summary via `context_read` `NotFound`.

### ContextArtifactStore (`artifact.rs:53`)

```rust
#[async_trait]
pub trait ContextArtifactStore: Send + Sync {
    async fn put(&self, artifact: ContextArtifact) -> anyhow::Result<()>;
    async fn get(&self, handle: &str) -> anyhow::Result<Option<ContextArtifact>>;
    async fn list_recent(&self, session_id: &str, limit: usize)
        -> anyhow::Result<Vec<ContextArtifact>>;
}
```

### ProjectionConfig (`projection.rs:23`)

```rust
pub struct ProjectionConfig {
    pub max_success_tokens: usize,      // default: 800
    pub max_failure_tokens: usize,      // default: 2000
    pub enabled: bool,                  // default: true
    pub artifact_store_enabled: bool,   // default: true
    pub lossless_debug: bool,           // default: false
}
```

### ToolOutputProjection (`projection.rs:11`)

```rust
pub struct ToolOutputProjection {
    pub model_text: String,
    pub summary: String,
    pub status: ProjectionStatus,
    pub detected_kind: ArtifactKind,
    pub touched_files: Vec<String>,
    pub commands_run: Vec<String>,
    pub test_results: Vec<String>,
    pub unresolved_errors: Vec<String>,
}
```

### ContextReadTool (`read_tool.rs`)

Tool trait impl. Accepts `handle` (required; `ctx://tool/...` or
`ctx://evidence/...`), `offset` (default 0), `max_bytes` (default
20000). Uses `ContextHandle::parse()` for exact session matching and
`clamp_to_char_boundary()` for safe UTF-8 slicing. Returns kind/offset
metadata; never enumerates other sessions. Category remains read-only.

Registered when `artifact_store = true` regardless of `project_tool_outputs`.

### ContextLedgerState (`src/agent/context_frame.rs`)

Accumulates metadata across projections:

| Field | Cap | Dedup |
|-------|-----|-------|
| `touched_files` | 20 | Yes |
| `commands_run` | 10 | No (FIFO via VecDeque) |
| `test_results` | 10 | Yes |
| `unresolved_errors` | 10 | Yes |
| `artifact_handles` | unlimited in the ledger; projected bounded (most recent 32, dedup) into continuation state via `bounded_artifact_handles` | Yes |

`to_context_frame()` merges files/commands/tests/errors plus the bounded
artifact-handle projection into the frame for model awareness (M002
§6.6). The full unbounded ledger never goes to the prompt.

## Configuration Surface

In the `context` section of `codegg.json` / `codegg.jsonc` (or any other
layered config file — see `architecture/config.md`):

| Field | Type | Default | Purpose |
|-------|------|---------|---------|
| `artifact_store` | `Option<bool>` | `true` | Enable artifact storage |
| `project_tool_outputs` | `Option<bool>` | `true` | Enable projection |
| `max_success_tokens` | `Option<usize>` | `800` | Token budget for successful outputs |
| `max_failure_tokens` | `Option<usize>` | `2000` | Token budget for failed outputs |
| `lossless_debug` | `Option<bool>` | `false` | Bypass projection, full output stored |

### Semantic Notes

- `artifact_store: false` — no artifacts, no handles, no `context_read`.
- `project_tool_outputs: false` — no compression; artifacts may still
  be stored if `artifact_store` is true.
- `lossless_debug: true` — bypass projection but still store artifact
  if `artifact_store` is true.

## Invariants & Gotchas

- **Handle building is always checked**: the agent loop uses
  `ContextHandle::build_tool()`, not raw formatting.
- **Store failure is non-fatal**: if `put()` fails, no handle is
  emitted but the model still sees projected text.
- **`context_read` registration depends only on `artifact_store`**:
  registered even when projection is disabled.
- **Turn indexing uses `state.turn_count`**: incremented at the start
  of each provider turn; multiple tool results in the same turn share
  a turn index.

## Integration with AgentLoop

Two tool result insertion sites (`src/agent/loop.rs:1935` and
`src/agent/follow_up.rs:677`) use the same semantics: checked handle building,
config gating, store failure logging, no unrecoverable handles. Both read the
turn index from `self.state.turn_count`, so every tool result in one provider
turn shares an index.

## Continuation recovery handles (M004)

Checkpoint evidence reuses `ctx://tool/...` handles when the detail already
lives in the artifact store; otherwise it writes one bounded redacted
`ContinuationEvidence` artifact per ref keyed by
`ctx://evidence/{session}/{checkpoint}/{evidence}` (64 refs / 256 KiB total
/ 64 KiB single / 280-char summaries). Handles are checkpoint-scoped stable
IDs, verified by exact read-back (session + digest) before install; missing
optional artifacts degrade to summary-only and never invalidate the
checkpoint. `context_read` recovers both forms same-session and bounded.

## Testing

Unit tests live next to the code in each `src/context/*.rs` module
(`mod tests` in all 20 files); `src/context/mod.rs:58` holds the module-root
integration tests covering projection, artifact, ledger, and config gating.

```bash
cargo test -p codegg context::
cargo test --test command_git -- context_projection_adversarial
cargo test --test tool_programs -- tool_program_context_artifacts
```

## Related Docs

- [cache-aware-context.md](cache-aware-context.md) — cache-aware packing
  (post-hardening: observe-only diagnostics, stable SHA-256 hashes,
  `source_handle` on `ContextBlock`, cache stats from telemetry)
- [compaction.md](compaction.md) — volatile-tail compaction policy
- [context-ledger.md](context-ledger.md) — this document

## Source Verification

Verified 2026-12-08 against `src/workspace_cache.rs::gc_workspace_caches`,
`src/workspace_cache.rs::artifact_cache_needs_gc`,
`src/context/artifact.rs::gc_context_artifacts_dir`,
`src/context/artifact.rs::MAX_ARTIFACT_AGE_DAYS`,
`src/context/artifact.rs::MAX_ARTIFACT_TOTAL_BYTES`, and the turn-boundary
call in `src/core/daemon_turns.rs`.

Verified 2026-12-04 against `ContextArtifactStore::put_media_bytes`,
`ContextArtifactStore::get_media_bytes` and `MAX_MEDIA_ARTIFACT_BYTES` in
`src/context/artifact.rs`; `MediaPartDto` in
`crates/codegg-protocol/src/core.rs`; `project_media_part` in
`src/context/projection.rs`; and the current `PartData` variants in
`crates/codegg-core/src/session/message.rs`. The sidecar and DTO validator exist,
but their durable/projection replay wiring does not.

Verified 2026-10-06 against source. Corrected: `FileArtifactStore`
`artifact.rs:98` → `:129`, `ContextArtifact` `artifact.rs:22` → `:34`,
`ArtifactKind` `artifact.rs:9` → `:11`, `ContextArtifactStore` `artifact.rs:36`
→ `:53`. Verified accurate: 8 `ArtifactKind` variants,
`ContextArtifact`'s 11 fields, the 3-method `ContextArtifactStore` trait,
`ContextHandle` 2 fields and `ContextHandleKind` 2 variants, all seven
`ContextHandle` methods, `ProjectionConfig` 5 fields with their defaults,
`ToolOutputProjection` 8 fields, the `context_read` defaults (`offset` 0,
`max_bytes` 20000 — `read_tool.rs:52`), the 10 MiB record bound
(`artifact.rs:152`), every `ContextLedgerState` cap and dedup rule
(touched_files 20 dedup, commands_run 10 FIFO `VecDeque`, test_results 10
dedup, unresolved_errors 10 dedup, artifact_handles projected to most-recent 32
via `bounded_artifact_handles` — `src/agent/context_frame.rs:7-83`), all four
M003 evidence bounds (`src/context/evidence.rs:33-40`), and the five
`[context]` config keys with defaults.

Second pass (2026-10-06) against all of `src/context/`,
`src/agent/context_frame.rs`, `src/agent/loop.rs`, `src/agent/follow_up.rs`,
`src/tool/factory.rs`, and `crates/codegg-config/src/schema.rs`:
- **Config file name was wrong**: it said `opencode.json`; the accepted user
  filenames are `codegg.jsonc` / `codegg.json`
  (`crates/codegg-config/src/paths.rs:46-73`).
- **Insertion-site count was wrong**: "all three tool result insertion sites
  (bootstrap, main loop, streaming/retry)" — there are exactly two,
  `src/agent/loop.rs:1764` and `src/agent/follow_up.rs:280`, both keyed on
  `self.state.turn_count`.
- **Testing section was not actionable** ("LLM-specific tests:
  `cargo test -p codegg-core`") — replaced with real targets and the fact
  that all 20 `src/context/*.rs` files carry their own `mod tests`.
- Verified accurate as written: `ContextArtifact` 11 fields
  (`artifact.rs:34`), `ArtifactKind` 8 variants (`artifact.rs:11`),
  `FileArtifactStore` (`artifact.rs:129`) writing under
  `.codegg/context_artifacts` (`artifact.rs:134-141`), the 3-method
  `ContextArtifactStore` trait (`artifact.rs:53`), the 10 MiB bound
  (`artifact.rs:152`), `ContextHandle` 2 fields / 2 variants
  (`handle.rs:13`/`19`) and all seven documented methods, `ProjectionConfig`
  5 fields + defaults (`projection.rs:23-45`), `ToolOutputProjection`
  8 fields (`projection.rs:11`), `read_tool` defaults (`read_tool.rs:70-75`),
  and that `context_read` registration depends only on `artifact_store`
  (`src/tool/factory.rs:113-118`).

Third pass (2026-10-23) against tree `12999178a` (static grep and file reads
only; no build or test run):
- **Corrected**: both insertion-site line numbers had drifted —
  `src/agent/loop.rs:1764` → `:1935` (`ContextHandle::build_tool`) and
  `src/agent/follow_up.rs:280` → `:677` (the same `build_tool` call; the
  matching `project_tool_output` calls are at `src/agent/loop.rs:1989` and
  `src/agent/follow_up.rs:737`).
- **Corrected**: `src/tool/factory.rs:113-118` → `:135-141`
  (`artifact_store_enabled`, `context_read_enabled`, and the
  `Arc<dyn ContextArtifactStore>` binding).
- **Corrected**: the `context_read` default references now name the constants
  rather than a line — the parameter schema declares `offset` default `0` and
  `max_bytes` default `20000` with `maximum: 64000`
  (`src/context/read_tool.rs:48-56`), and the hard page bound is
  `MAX_PAGE_BYTES = 64_000` (`src/context/read_tool.rs:7`).
- **Corrected**: the two `cargo test --test <name>` invocations were rewritten
  to the family form the repository now uses. `context_projection_adversarial`
  is a member of the `command_git` family and `tool_program_context_artifacts`
  is a member of the `tool_programs` family; `cargo test --test <name>` no
  longer selects a single member.
- **Verified accurate**: all 20 `src/context/*.rs` files carry their own
  `mod tests`, and `src/context/mod.rs:58` holds the module-root integration
  tests; `ContextArtifact` 11 fields (`artifact.rs:34`); `ArtifactKind` 8
  variants (`artifact.rs:11`); `FileArtifactStore` (`artifact.rs:129`) writing
  under `.codegg/context_artifacts` (`artifact.rs:134-141`); the 3-method
  `ContextArtifactStore` trait (`artifact.rs:53`); the 10 MiB record bound
  (`artifact.rs:152`); `ContextHandle` 2 fields / 2 variants
  (`handle.rs:13`/`19`) and all seven documented methods; `ProjectionConfig`
  5 fields + defaults (`projection.rs:23`); `ToolOutputProjection` 8 fields
  (`projection.rs:11`); every `ContextLedgerState` cap and dedup rule
  (`src/agent/context_frame.rs` — `MAX_CONTINUATION_ARTIFACT_HANDLES = 32`
  and `bounded_artifact_handles` at `:7-28`, `ContextLedgerState` at `:30`);
  all four M003 evidence bounds (`src/context/evidence.rs:33-40`); the five
  `[context]` config keys with their defaults
  (`crates/codegg-config/src/schema.rs:972`); and the accepted user config
  filenames `codegg.jsonc` / `codegg.json`
  (`crates/codegg-config/src/paths.rs:46-73`).

2026-12-17 — checked `src/workspace_cache.rs::ensure_codegg_gitignore` and
`gc_workspace_caches`: when a `.codegg` tree sits under a Git ancestor, the runtime
writes a self-ignoring `.codegg/.gitignore` that keeps runtime state out of
`git status` while `.codegg/skills/`, `.codegg/agents/` and `.codegg/instructions.md`
stay visible; an existing ignore file is never overwritten. Checked
`src/tool/broker.rs::register_artifacts`: persisted artifact text is redacted
before storage, and its hash, length and token estimate derive from the redacted body.
