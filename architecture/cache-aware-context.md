# Cache-Aware Context Packing

## Overview

Context tiers and the packer support diagnostics about stable provider
prefixes. The production `context_packer` integration is observation-only: it
does not reorder or mutate provider requests, and it does not activate
prompt-cache markers. Stable-prefix request layout is a separate
`PromptCompiler`/request-assembly contract described below; it is not performed
by this packer.

This is distinct from **artifact projection** (`projection.rs`), which
compresses individual tool outputs inline. Projection reduces token count per
tool result. Packer tier ordering is diagnostic; `ContextPlan` preserves the
provider message chronology and does not reorder the request to match those
tiers.

## Provider Prompt-Cache Layout

`PromptCompiler::compile` retains canonical prompt text, blocks, hashes, and
fingerprint. `CompiledPrompt::prompt_cache_layout` can expose a
`PromptCacheLayout` by splitting a contiguous `CacheClass::StablePrefix` prefix
from the remaining blocks; it returns no layout if stable blocks are interleaved
after the split. `DefaultTurnRuntime::run_turn` uses the adapter-declared cache
mode and existing model-profile placement policy to either preserve legacy
assembly or place the suffix once in an allowed late-system or user-control
message. This request layout does not activate context packing, compaction, or a
config switch. Production adapter modes remain `None` without wire-qualified
evidence.

## Module Structure

```
src/context/
├── mod.rs            # Module root, re-exports
├── block.rs          # ContextBlock, ContextBlockKind, CacheClass, Lossiness
├── block_builder.rs  # ContextBlockBuilder — constructs blocks from runtime state
├── packer.rs         # pack() algorithm — sort by tier/priority, budget enforcement
├── plan.rs            # ContextPlan — canonical provider-facing request plan
├── cache_stats.rs    # ContextCacheStats — bounded compound-identity tracking
├── tool_hash.rs      # tool_definitions_hash — deterministic toolset identity
├── usage_normalize.rs # NormalizedProviderUsage — provider-agnostic token normalization
├── effective_cost.rs  # EffectiveCostAnalysis — diagnostic-only cost recommendations
├── policy.rs          # ContextPolicyConfig, ContextPolicyMode (Observe/Warn/ToolPaletteReduce), decide_policy, reduce_tool_palette — gated first-active policy for tool palette reduction (effective-cost-tool-palette-prototype)
└── (existing files)  # artifact.rs, handle.rs, projection.rs, read_tool.rs
```

## Context Block Tiers

Every `ContextBlockKind` maps to a `CacheClass` tier that determines its position in the packed output:

| Tier | CacheClass | Kinds | Rationale |
|------|-----------|-------|-----------|
| 1 | `StablePrefix` | SystemPrompt, ModelProfile, ProjectInstructions | Identical across turns; the primary cache anchor |
| 2 | `SlowChanging` | ToolDefinitions, GoalContext, MemoryContext | Changes infrequently (tool palette, goal state, memory); cacheable across short sessions |
| 3 | `Volatile` | SessionFrame, ActiveWorkingSet, UserMessage, AssistantMessage, ToolResult, TodoReminder, ArtifactSummary | Changes every turn; never cacheable but ordered after stable content |
| 4 | `NeverCache` | ControlInstruction | Ephemeral directives; explicitly excluded from caching |

### Why Stable Prefix Preservation Matters

Provider prompt caching works by hashing the prefix of the request. If the first N tokens of a request are identical to a previous request, the provider can skip re-processing those tokens. This means:

- The system prompt, model profile, and project instructions must appear first and in a consistent order.
- Tool definitions (which rarely change mid-session) should follow immediately.
- Volatile content (messages, tool results) goes last, since it changes every turn.

The packer's sort order guarantees this: `StablePrefix` blocks always precede `SlowChanging`, which always precede `Volatile`. Within each tier, blocks are sorted by descending priority (higher priority = included first when budget is tight).

## ContextBlock (`block.rs`)

```rust
pub struct ContextBlock {
    pub id: ContextBlockId,          // Deterministic hash of (kind, source) via stable_hash_hex (full SHA-256, 64 lowercase hex)
    pub kind: ContextBlockKind,     // Determines tier
    pub text: String,               // Block content
    pub content_hash: String,       // Stable full SHA-256 (64 hex) of text via stable_hash_hex
    pub estimated_tokens: usize,    // Token count estimate
    pub priority: u32,              // Higher = included first within tier
    pub required: bool,             // If true, always included regardless of budget
    pub lossiness: Lossiness,       // How much compression is acceptable
    pub source: String,             // Stable identity label (e.g., "system:claude-3" or tool hash)
    pub source_handle: Option<String>, // Recoverable context handle (e.g. "ctx://...") or None for non-artifact blocks
}
```

### Lossiness Levels

| Level | Meaning |
|-------|---------|
| `Lossless` | Full text preserved; used for StablePrefix blocks |
| `ProjectedRecoverable` | Can be compressed but full content available via artifact store |
| `SummaryOnly` | Can be reduced to a summary; no recovery needed |

### Block ID Stability

All block IDs, `content_hash`, and `tool_definitions_hash` now use stable full SHA-256 (64 lowercase hex chars) via the shared `stable_hash_hex` helper (no `DefaultHasher` in any context module). Hashes are stable across process restarts and have known test vectors. Tool-definition hashes are order-insensitive.

Block IDs are computed from `(kind, source)`:
- The same block kind + source always produces the same ID (64 hex), regardless of text content.
- Changing the text changes the `content_hash` but not the `id`.
- This allows the packer to track which blocks have changed between turns.

## ContextBlockBuilder (`block_builder.rs`)

Constructs `ContextBlock` instances from runtime state. The builder takes a `session_id` and `model_id` and produces blocks with appropriate tiers, priorities, and lossiness levels.

### Builder Methods

| Method | Kind | Tier | Priority | Required | Lossiness |
|--------|------|------|----------|----------|-----------|
| `build_system_prompt_block` | SystemPrompt | StablePrefix | 100 | yes | Lossless |
| `build_model_profile_block` | ModelProfile | StablePrefix | 90 | yes | Lossless |
| `build_tool_definitions_block` | ToolDefinitions | SlowChanging | 80 | yes | Lossless |
| `build_goal_context_block` | GoalContext | SlowChanging | 70 | no | ProjectedRecoverable |
| `build_memory_context_block` | MemoryContext | SlowChanging | 65 | no | ProjectedRecoverable |
| `build_session_frame_block` | SessionFrame | Volatile | 60 | no | ProjectedRecoverable |

Prompt-compiler ownership (M002 §6.9): the installed continuation
projection is `PromptBlockKind::ContinuationState` (source
`continuation:installed-checkpoint`, `required`, `SlowChanging` tier
alongside `GoalContext`). It supersedes the pre-first-compaction
`goal:active-checkpoint` block once installed; the compiler must not
emit contradictory duplicate objective/progress projections. M004 owns
turn-start injection.
| `build_todo_reminder_block` | TodoReminder | Volatile | 40 | no | SummaryOnly |
| `build_control_instruction_block` | ControlInstruction | NeverCache | 30 | no | SummaryOnly |
| `build_artifact_summary_block` | ArtifactSummary | Volatile | 20 | no | SummaryOnly |

The `build_all` convenience method constructs all blocks from a single call, skipping `None` optionals.

Startup model-profile policy is part of the compiler-owned stable prefix. Its
tool-use, patch-discipline, and capability-gated todo blocks contribute their
content hashes to the prompt fingerprint. Dynamic controls remain
`ControlInstruction`/volatile blocks and are inserted after compilation, so
recovery or steering changes do not change the stable startup identity.

### Tool Definitions Hash and Summary Text

`tool_definitions_hash()` in `tool_hash.rs` computes a deterministic hash of the tool palette using `stable_hash_hex` (full SHA-256, 64 lowercase hex chars; order-insensitive for the set of definitions). No `DefaultHasher` is used in context modules.

`build_tool_definitions_block` now renders deterministic non-empty summary text (hash + per-tool lines with `name | defer=... | schema_hash=... | description`). This makes stable/slow-changing token accounting realistic (previously undercounted because `text=""`). The summary is compact for logs but sufficient for token estimates; full schemas are not inlined.

## Packer Algorithm (`packer.rs`)

### Input

```rust
pub struct ContextPackBudget {
    pub max_tokens: usize,               // Total context window budget
    pub reserved_output_tokens: usize,   // Tokens reserved for model output
    pub emergency_margin_tokens: usize,  // Safety margin
}
```

Available context = `max_tokens - reserved_output_tokens - emergency_margin_tokens`.

### Algorithm

1. **Sort** all candidate blocks by `SortKey`: `(tier ASC, priority DESC, id ASC)`. This guarantees StablePrefix before SlowChanging before Volatile, and higher-priority blocks first within each tier.

2. **Iterate** through sorted blocks:
   - **Required blocks**: Always included, regardless of budget. Token count added to running total.
   - **NeverCache non-required**: Always omitted (reason: `OverBudget`). These are ephemeral directives that should not consume budget.
   - **Volatile low-priority** (priority < 10): Omitted early if budget is tight (reason: `LowerPriority`). This protects budget for higher-priority volatile content.
   - **All other blocks**: Included if they fit within budget; omitted with `OverBudget` reason otherwise.

3. **Output** `ContextPackResult` with included blocks, omitted blocks (with reasons), total estimated tokens, and per-tier token counts.

### Omission Reasons

| Reason | Meaning |
|--------|---------|
| `OverBudget` | Block exceeds remaining budget |
| `LowerPriority` | Volatile block with priority < 10, dropped to preserve budget |
| `VolatileOverflow` | Reserved for future use |
| `ReplacedByHandle` | Reserved for future use (artifact handle replacement) |

### Output

```rust
pub struct ContextPackResult {
    pub blocks: Vec<ContextBlock>,           // Packed blocks in order
    pub estimated_tokens: usize,            // Total tokens of included blocks
    pub omitted_blocks: Vec<OmittedContextBlock>, // What was dropped and why
    pub stable_prefix_tokens: usize,        // Tokens in StablePrefix tier
    pub volatile_tokens: usize,             // Tokens in Volatile tier
}
```

The `stable_prefix_tokens` and `volatile_tokens` fields allow callers to verify the ratio of cacheable to non-cacheable content.

## ContextCacheStats (`cache_stats.rs`)

Tracks cache hit rates across turns under either a legacy key or the plan's
bounded compound identity:

```rust
pub struct CacheStatsEntry {
    pub last_input_tokens: usize,
    pub last_cached_tokens: usize,
    pub last_output_tokens: usize,
    pub total_input_tokens: usize,
    pub total_cached_tokens: usize,
    pub total_output_tokens: usize,
    pub call_count: usize,
}
```

- `record_usage(model_key, input_tokens, cached_tokens, output_tokens)` — compatibility API.
- `record_usage_with_identity(identity, input_tokens, cached_tokens, output_tokens)` — production API keyed by provider/model/adapter/compiler/tool-surface/mode.
- `cache_hit_rate(model_key)` — returns `total_cached / total_input` (0.0–1.0).
- `models()` — lists all tracked model keys.

Stats are session-local and in-memory. They allow the packer (and diagnostics) to measure whether cache-aware ordering is actually improving hit rates.

**Note on cached-token telemetry**: Cached-token values are only reported by providers that support prompt caching (currently OpenAI and Anthropic). Other providers may report zero or omit cached tokens entirely. Cache stats for non-caching providers will show 0% hit rates, which is expected.

## ContextPlan and Agent Loop Integration (`src/context/plan.rs`, `src/agent/loop.rs`)

Context budget policy and compaction are owned by
`src/context/compaction.rs`. `ContextPlan` is the lossless provider-facing
projection adapter after that owner has returned a bounded result; it does
not trigger compaction or provide a competing token policy. See
`architecture/context-compaction-ownership.md` for the complete production
path inventory.

`ContextPlan` is the provider-facing source of truth for chronology and
projection. It is built after prompt/profile setup, palette policy, canonical
compaction, plugin transforms, and history hardening, and is applied
immediately before every provider call.
Full mode is lossless: `PlannedMessage.sequence` preserves chronological
transcript order, including assistant tool calls and matching tool results.
Tier lists are diagnostic/cache metadata and never reconstruct or reorder the
provider message list. Diagnostics expose counts and hashes only. The prompt
compiler fingerprint is the cache identity input: it includes compiler
version and ordered typed block kind/source/content hashes, plus the resolved
asset snapshot/pin and adapter identity. Required prompt blocks are never
eligible for optional omission; optional evidence remains bounded and can use
the existing recovery-handle path.

The packer is invoked via `observe_context_pack` (which calls the private `compute_context_pack_result` / `build_packer_candidates`) at these phases during a turn: InitialRequest, AfterToolResults, AfterCompaction, BeforeProviderCall, BeforeFinalization.

1. **Build candidates**: `build_packer_candidates` derives diagnostic candidates from the same `ContextPlan` used for the provider request, including ordered volatile transcript blocks.
2. **Compute budget**: `ContextPackBudget` uses configured `max_stable_prefix_tokens` + `max_volatile_tokens` as total, minus reserved output (10K) and emergency margin (4K).
3. **Pack**: `packer::pack(candidates, budget)` sorts and enforces budget (global tier/priority/id sort; no chronological transcript order preservation yet).
4. **Observe diagnostics**: The diagnostic packer may sort candidates for cost comparison, but never mutates or supplies the provider request. The request is supplied by `ContextPlan::apply_to_request`.

### Provider Usage Recording

`AgentLoop::record_context_cache_stats_from_processor()` is called exactly once per successful provider response in the main `run()` loop, after `EventProcessor` has consumed the stream events and before the processor is reset. It:

1. Checks `processor.is_complete()` — skips incomplete responses.
2. Skips zero-usage responses (input=0, output=0, no cached_tokens) to avoid synthetic zero-call stats.
3. Calls `normalize_from_finish()` to clamp cached tokens (e.g., cached ≤ input).
4. Records normalized usage into `ContextCacheStats`.
5. Logs updated cache hit rate at debug level.

This replaces the previous inline recording in `stream_once`, ensuring normalization is applied and the single recording point is easy to audit. Each successful provider response with usage increments `call_count` by one.

## Observation and Full Modes

Full mode is the default provider mode and is lossless. Observation mode remains
available for cost diagnostics. Legacy active context-packer mutation still
warns; optional active behavior is limited to the conservative tool-palette
policy with full-surface recovery.

Observation/diagnostics are the only effective mode. Diagnostics run at multiple phases (InitialRequest, BeforeProviderCall, AfterToolResults, AfterCompaction, BeforeFinalization) via the private `observe_context_pack` helper (which calls `compute_context_pack_result` / `build_packer_candidates` internally). The helper never mutates the request.

Diagnostics include:
- phase,
- model,
- candidate/packed/stable/slow-changing/volatile token estimates,
- omitted count + top omitted (id/kind/reason/tokens),
- tool_definitions_hash,
- cache_hit_rate from `ContextCacheStats` (surfaced from provider `cached_tokens` telemetry via `record_usage`).

Example log (info level when `log_diagnostics` enabled):

```
context-packer[BeforeProviderCall]: model=anthropic/claude-..., candidates=12, packed=9, stable_prefix_tokens=12450, slow_changing_tokens=3870, volatile_tokens=9200, omitted=3, tool_definitions_hash=..., cache_hit_rate=0.6123
```

Enriched diagnostic log showing effective-cost fields:

```
context-packer[BeforeProviderCall]: model=gpt-4, candidates=15000, packed=12000, stable_prefix_tokens=5000, slow_changing_tokens=3000, volatile_tokens=4000, omitted=2, tool_definitions_hash=abc123, cache_hit_rate=0.6500
context-packer[BeforeProviderCall]: recommended_action=preserve_stable_prefix, uncached_input_tokens=3500, effective_cache_hit_rate=0.6500, effective_reason=cache hit rate 0.65 is high and stable prefix is 42% of total; preserving stable prefix maximizes cache reuse
```

Per-block omission details (top omitted) are logged at debug level.

This is an observation/diagnostic layer to inform later effective-cost compaction. It does not change request behavior.

### Effective-Cost Analysis (`effective_cost.rs`)

`EffectiveCostAnalysis` provides diagnostic-only cost recommendations based on cache hit rates and tier composition. It operates on the output of `observe_context_pack` and `ContextCacheStats` to suggest actions that *would* improve cache efficiency, but it does **not** mutate requests, trigger compaction, or alter provider calls.

Key properties:
- **Diagnostic only**: Outputs recommendations (e.g., `preserve_stable_prefix`, `reorder_blocks`) but takes no action.
- **No compaction**: Does not trigger compaction or removal of content.
- **No request mutation**: Does not modify the outgoing provider request in any way.
- **Stable-prefix preservation decisions**: Future work — the analysis can recommend preserving stable prefixes, but this is not yet wired into the packer's behavior.

### Usage Normalization (`usage_normalize.rs`)

`NormalizedProviderUsage` carries input, output, optional cached-input, and
optional cache-write counts. `normalize_from_finish` clamps cached-input values
above input, preserves missing (`None`) versus reported zero (`Some(0)`) for
both cache counters, and excludes cache-write tokens from `total_tokens()`.



### Gated Context Policy for Tool-Palette Reduction (policy.rs)

A new top-level `[context_policy]` config section (distinct from `context_packer`) was added under plan name `effective-cost-tool-palette-prototype`. It implements the first *active* (but strictly gated) policy: conservative tool-palette reduction driven by `EffectiveCostAnalysis` + per-tool call counts. Reductions are always derived from an unreduced `base_request_tools` (full profile-filtered palette captured once per run after the model-profile filter in AgentLoop). Reduction is stateless per provider call / non-cumulative: a noop or backoff can restore the full base palette on a subsequent call. `request.tools=None` (e.g., max-steps/termination) is respected and never re-enabled by the policy.

#### ContextPolicyConfig and ContextPolicyMode

```rust
// In codegg_config::schema (crate codegg-config), schema.rs:1025 — 15 fields
pub struct ContextPolicyConfig {
    pub enabled: Option<bool>,                    // default false (safe)
    pub mode: Option<ContextPolicyMode>,          // default Observe
    pub min_cache_observations: Option<usize>,    // default 3
    pub review_tool_palette_threshold: Option<bool>, // default true
    pub max_tool_definitions: Option<usize>,      // default 24
    pub always_include_tools: Option<Vec<String>>, // defaults include context_read, tool_search, todowrite, ...
    pub never_reduce_tools: Option<Vec<String>>,
    pub log_policy_decisions: Option<bool>,       // default true
    // --- volatile-tail compaction ---
    pub volatile_tail_compaction: Option<bool>,
    pub volatile_tail_mode: Option<VolatileTailPolicyMode>,
    pub min_volatile_tokens_for_compaction: Option<usize>,
    pub preserve_recent_messages: Option<usize>,
    pub max_compacted_tail_tokens: Option<usize>,
    pub require_effective_cost_signal: Option<bool>,
    pub compact_tool_results_only_first: Option<bool>,
}

pub enum ContextPolicyMode {
    Observe,           // default — no change, full diagnostics
    Warn,              // logs would-reduce decisions at warn level
    ToolPaletteReduce, // first active policy: mutates only per-request request.tools
}
```

Every field is `Option<_>`; the resolved accessors (`enabled()`,
`min_cache_observations()`, `max_tool_definitions()`, …) apply the documented
defaults.
```

All defaults are conservative. `enabled=false` and `mode=Observe` ensure zero behavioral change on upgrade. `always_include_tools` and `never_reduce_tools` are explicit allow/deny lists;
`tool_search` is additionally hard-guarded.

#### Policy Decision Flow

Decision is made in `decide_policy` (called from `AgentLoop::apply_tool_palette_policy_if_active`):

1. Review the latest `EffectiveCostAnalysis` (via `ReviewToolPalette` recommended action) for the current model/phase.
2. Check observed `call_count` for the specific tool (from tool-usage sidecar, separate from packer stats) meets or exceeds `min_observations`.
3. Current number of tool definitions in the *per-request* `Vec<ToolDefinition>` exceeds `max_tool_definitions`.
4. Phase is `InitialRequest` or a pre-provider phase in the follow-up drain (before `BeforeProviderCall` observation).

If all gates pass and `mode == ToolPaletteReduce`, emit `ContextPolicyDecision::ReduceToolPalette { recommended, original_count, selected, omitted, reason }`. For `Warn` mode the decision is `WarnOnly`. For `Observe` or any gate failure, decision is `NoAction`.

#### ContextPolicyDecision (hardened)

```rust
pub struct ContextPolicyDecision {
    pub kind: ContextPolicyDecisionKind,
    pub reason: String,
    pub recommended_action: EffectiveCostAction,
    pub original_tool_count: usize,
    pub selected_tool_count: usize,
    pub selected_tools: Vec<String>,
    pub omitted_tools: Vec<String>,
    /// For WarnOnly decisions: the counts that *would* have been selected/omitted if reduction had been applied (dry-run).
    /// None for non-warn or when not computed.
    pub would_selected_tool_count: Option<usize>,
    pub would_omitted_tool_count: Option<usize>,
}
```

#### ContextPolicyRuntimeState (hardened, per-run)

```rust
struct ContextPolicyRuntimeState {
    /// If Some(turn), reduction is disabled for calls where state.turn_count <= this value.
    reduction_disabled_until_turn: Option<usize>,
    consecutive_reductions: usize,
    last_selected_tool_count: usize,
    last_omitted_tools: Vec<String>,
    last_reason: Option<String>,
    last_selected_tools: Vec<String>,
}
```

#### Deterministic Reduction (`reduce_tool_palette`)

Reduction is purely syntactic and order-preserving:

- Collect the *required set* in input order: (a) any tool whose name is in the hardcoded recovery set, (b) `always_include_tools`, (c) `never_reduce_tools`, (d) the tool that originally called the current sub-task (if any).
- If required set size > cap, keep only the required set and set `cap_exceeded_by_required=true` in `ToolPaletteReduction`.
- Fill remaining slots from the original input list (in arrival order), skipping already-included required tools, up to the cap.
- Guardrails: if the selected set would be empty while input was non-empty, fall back to the first N tools (respecting max or 1); `tool_search` is forcibly preserved if present in the input. Empty fallback sets a backoff in the caller.

The function returns a `ToolPaletteReduction` struct containing `selected: Vec<ToolDefinition>`, `omitted: Vec<String>`, `reason`, and `cap_exceeded_by_required` flag. It never reorders within the kept prefix and never performs semantic ranking. For Warn-mode dry-runs, the caller (decide_policy) passes the unreduced base and populates would_* counts from the result without mutating the live request.

#### Integration Point in AgentLoop

`AgentLoop::apply_tool_palette_policy_if_active(&mut self, request: &mut ChatRequest, phase: &str)` is invoked:

- After the model-profile filter has run on `InitialRequest` (and base_request_tools captured).
- Before the `BeforeProviderCall` `observe_context_pack` call (both in the main turn and in the follow-up-drain loop).

It only ever mutates the per-request `request.tools: Vec<ToolDefinition>`. It:
- Never touches the `ToolRegistry`, the transcript, compaction paths, or any packer mutation logic.
- Is a no-op when `config.enabled == false` or `mode == Observe`.
- Is a no-op (with debug log) when the policy decides `NoAction` or `WarnOnly`.
- On backoff (reduction_disabled_until_turn) or noop: restores full `base_request_tools` into the request (never re-enables a prior `tools=None`).

Reductions always derive from the captured `base_request_tools` (not the current possibly-reduced `request.tools`), ensuring stateless/non-cumulative behavior. When reduction occurs, the call site logs at info level (now including `base_tool_count`, `selected_tool_count`, `omitted_tool_count`, `cap_exceeded_by_required`, `policy_backoff_active`, `reduction_disabled_until_turn`) and at debug level the concrete tool names. Warn-mode decisions (when threshold allows) log at warn level with would-reduce message + would_select/would_omit counts (computed via dry-run `reduce_tool_palette` on the base) but do not mutate. AgentLoop also performs starvation detection after tool_calls parse: for any tool_call name present in base but absent from last_selected (and last_selected non-empty), it sets backoff + emits a warn log. Empty-selected fallback also triggers backoff. Starvation detection is implemented via a pure helper `detect_palette_starvation()` in `src/context/policy.rs` (testable without AgentLoop) and wired through `AgentLoop::observe_tool_palette_starvation()` which also sets backoff state and richer diagnostics.

#### Logging and Observability

- Info (when `log_policy_decisions`): `context-policy[ToolPaletteReduce]: policy=... mode=... action=reduce ... base_tool_count=37 selected_tool_count=24 omitted_tool_count=13 cap_exceeded_by_required=false policy_backoff_active=false reduction_disabled_until_turn=None`
- Debug: selected/omitted names + required overflow note.
- Warn (only when mode=Warn and `review_tool_palette_threshold` allows): `context-policy[WARN]: would reduce tool palette (37→24) ... would_select=24 would_omit=13 ... (no mutation because mode=Warn)`
- Backoff triggers (empty selected fallback or starvation signal) log with `policy_backoff_active` and `reduction_disabled_until_turn`.
- Starvation detection (after tool_calls parse in main run loop and drain_follow_up): if a tool_call name is in `base_request_tools` but not in `last_selected_tools` (and last_selected non-empty), set backoff for next turn + warn log. Only base-present tools trigger; hallucinated names do not. Implemented via `detect_palette_starvation()` (pure, in `policy.rs`) and `AgentLoop::observe_tool_palette_starvation()` (wired at both parse sites). Starvation never blocks the tool call itself — it only disables reduction for the next provider call.
- All logs gated behind `log_policy_decisions` (default true) and master `enabled`. `review_tool_palette_threshold=false` now prevents ReviewToolPalette from triggering warn/reduce (wired in decide_policy).

#### Rollout Recommendation

1. Default (`enabled=false`, `mode=Observe`) — zero change, full diagnostics.
2. `enabled=true, mode=Warn` — observe would-reduce decisions in logs without behavioral impact.
3. `enabled=true, mode=ToolPaletteReduce` — first active, conservative reduction.

The policy is deliberately scoped to the tool-definitions list that is about to be sent to the provider on this specific request. It is intentionally *not* a general compaction or context-packer mutation.

#### Non-Goals (Still Hold)

- No transcript rewrite or reordering.
- No compaction triggered.
- No `ToolRegistry` mutation.
- No pricing calculation (uses only call counts + `EffectiveCostAnalysis` recommendation).
- No semantic / usage-based ranking inside the reduction (purely order-of-appearance + explicit allow/deny lists).

## Volatile-Tail Compaction (`volatile_tail.rs`)

A gated, late-context-only compaction policy implemented in `src/context/volatile_tail.rs`. It compacts old volatile tool-result messages that have recovery handles, reducing token consumption in the tail of the context window while preserving the stable prefix and recent messages.

### Configuration

Configured via the `[context_policy]` section in `codegg.json` /
`codegg.jsonc`:

```json
{
  "context_policy": {
    "volatile_tail_compaction": false,
    "volatile_tail_mode": "observe",
    "min_volatile_tokens_for_compaction": 12000,
    "preserve_recent_messages": 12,
    "max_compacted_tail_tokens": 8000,
    "require_effective_cost_signal": true,
    "compact_tool_results_only_first": true
  }
}
```

| Field | Type | Default | Purpose |
|-------|------|---------|---------|
| `volatile_tail_compaction` | `bool` | `false` | Master toggle for volatile-tail compaction |
| `volatile_tail_mode` | `observe\|warn\|compact` | `observe` | Rollout mode: observe (no-op diagnostics), warn (dry-run), compact (active) |
| `min_volatile_tokens_for_compaction` | `usize` | `12000` | Minimum total volatile tokens before compaction is considered |
| `preserve_recent_messages` | `usize` | `12` | Number of recent messages to always preserve from compaction |
| `max_compacted_tail_tokens` | `usize` | `8000` | Target token count for the compacted tail region |
| `require_effective_cost_signal` | `bool` | `true` | Require an `EffectiveCostAnalysis` recommendation before compacting |
| `compact_tool_results_only_first` | `bool` | `true` | Only compact the first (oldest) eligible tool-result messages |

### What Gets Compacted

- Only old volatile tool-result messages that have a recovery handle (`source_handle` containing `ctx://`).
- Messages are eligible for compaction only when they fall outside the `preserve_recent_messages` window.
- The stable prefix, system prompts, user messages, and assistant messages with tool calls are never compacted.
- Already-compacted messages are detected by their tombstone format and skipped (idempotent).

### Tombstone Format

Compacted messages are replaced with:

```
[compacted volatile tool result]
original_estimated_tokens=N
reason=volatile_tail_compaction
recovery_handle=ctx://...
Use context_read with the recovery_handle if full output is needed.
```

### Rollout

Rollout follows the observe → warn → compact pattern:

1. **observe** (default): No compaction. Diagnostic logs show what *would* be compacted.
2. **warn**: Dry-run compaction. Logs would-compact decisions with token savings estimates but does not mutate messages.
3. **compact**: Active compaction. Eligible tool-result messages are replaced with tombstones.

All modes are disabled by default (`volatile_tail_compaction: false`). Enable with `volatile_tail_compaction: true` and set the desired mode.

## Active Mode (Disabled)

Active mode is disabled for this pass. Requesting it (via config `observe_only: false` when `enabled: true`) produces a warning and forces observe-only execution. There is no code path that mutates provider requests or replaces system prompt content. The previous "Current session context:" replacement logic has been removed. Active mutation is not yet safe; this pass hardened the observation layer only.

## Configuration

In `codegg.json` / `codegg.jsonc`:

```json
{
  "context_packer": {
    "enabled": false,
    "observe_only": true,
    "stable_prefix": true,
    "max_stable_prefix_tokens": 32000,
    "max_volatile_tokens": 24000,
    "log_diagnostics": true
  }
}
```

| Field | Type | Default | Purpose |
|-------|------|---------|---------|
| `enabled` | `Option<bool>` | `false` | Master toggle; when false, packer is not invoked. Note: even when enabled, active mutation is disabled for this pass (see Observation Mode). |
| `observe_only` | `Option<bool>` | `true` | Forced true internally for now; requesting false emits a warning and runs observe-only. Active mutation is not yet safe. |
| `stable_prefix` | `Option<bool>` | `true` | Parsed but currently has no effect on sort (sort is always tier-based). Reserved for future ordered-prefix support. |
| `max_stable_prefix_tokens` | `Option<usize>` | `32000` | Budget allocated to StablePrefix + SlowChanging tiers |
| `max_volatile_tokens` | `Option<usize>` | `24000` | Budget allocated to Volatile tier |
| `log_diagnostics` | `Option<bool>` | `true` | Log packer metrics at info/debug level (includes phase, tool hash, cache hit rate, slow-changing, top omitted) |

**Budget calculation**: Total context budget = `max_stable_prefix_tokens + max_volatile_tokens`. Reserved output = 10,000 tokens. Emergency margin = 4,000 tokens. Available for context = total - 14,000.

## Relationship to Artifact Projection

| Concern | Projection (`projection.rs`) | Packing (`packer.rs`) |
|---------|------------------------------|----------------------|
| Scope | Single tool output | Full context window |
| Goal | Reduce token count per tool result | Order all blocks for cache stability |
| When | Per tool result, inline | Per provider turn, before request |
| Mechanism | Truncation, error extraction, summary | Tier-based sort, budget enforcement |
| Provider awareness | None | Optimizes for prompt cache prefix stability |

Both systems are complementary. Projection reduces the size of individual `ToolResult` blocks; packing ensures those (now smaller) blocks are ordered correctly relative to system prompt, tool definitions, and other context.

## What Is Not Implemented Yet

- **Effective-cost compaction (active)**: The diagnostic analysis (`EffectiveCostAnalysis`) is now in place and produces recommendations, but no code path acts on those recommendations. A future enhancement would wire the analysis output into the packer's budget enforcement, allowing cost-aware decisions about which volatile blocks to omit.
- **Stable-prefix preservation decisions**: The analysis can recommend preserving stable prefixes, but the packer does not yet act on this. Future work would allow the packer to adjust block ordering or omission based on cache hit rate feedback.
- **Dynamic tool palettes (packer-level)**: The tool definitions block is always required and always included in full by the packer. A future optimization could allow the packer to omit low-usage tools from the definitions when budget is tight, using the tool hash to detect palette changes.
- **Gated tool-palette reduction (first active policy, hardened Phases 1-8)**: *This* pass (hardening) completed the gated policy for conservative tool-palette reduction under the new top-level `[context_policy]` section (plan: effective-cost-tool-palette-prototype). It is implemented in `src/context/policy.rs` (`decide_policy`, `reduce_tool_palette`, `ContextPolicyConfig`, `ContextPolicyMode`, `ContextPolicyDecision` (now with would_*), `ToolPaletteReduction` (cap_exceeded_by_required)) and integrated only in `AgentLoop::apply_tool_palette_policy_if_active`. Reductions always derive from unreduced `base_request_tools` (full profile-filtered palette captured once per run after model-profile filter) in AgentLoop (42 direct fields; `base_request_tools` and
`context_policy_runtime` are carried by `AgentLoopServices` —
`src/agent/coordinator.rs:92-93`); non-cumulative/stateless per provider call (noop or backoff can restore full base); `request.tools=None` respected and never re-enabled; ContextPolicyRuntimeState (backoff `reduction_disabled_until_turn`, consecutive_reductions, last_* counters/names); starvation detection after tool_calls parse (main loop + drain_follow_up): if name in base but not last_selected (only base-present tools), set backoff + warn; backoff triggers (empty selected fallback, starvation) logged with `policy_backoff_active`/`reduction_disabled_until_turn`; Warn performs dry-run reduce when base passed and populates would_selected/omitted counts (logs include would_select/would_omit); `review_tool_palette_threshold=false` gates ReviewToolPalette trigger in decide_policy; diagnostics (info when log_policy_decisions): base_tool_count/selected/omitted/cap_exceeded_by_required/policy_backoff_active/reduction_disabled_until_turn + debug names/overflow; phase-scoped to pre-provider windows, mutates *only* the per-request `request.tools` Vec, never touches ToolRegistry/transcript/compaction/packer mutation paths, and is behind safe defaults (`enabled=false`, `mode=Observe`). It remains a conservative, order-based reduction (no semantic selection). The broader "dynamic tool palettes" item above refers to deeper packer-level integration that is still future work.
- **Provider-specific pricing**: Cache hit rates vary by provider and model. The packer does not currently adjust its strategy based on provider-specific cache pricing (e.g., Anthropic's 90% discount on cached tokens vs. OpenAI's 50%).
- **Cross-turn block diffing**: The packer currently rebuilds all blocks each turn. A future optimization could diff against the previous turn's blocks and only re-pack changed blocks, further improving cache stability.

**This pass (hardening) added**: multi-phase observation (`observe_context_pack` at InitialRequest/BeforeProviderCall/AfterToolResults/AfterCompaction/BeforeFinalization), `source_handle: Option<String>` on `ContextBlock`, stable full SHA-256 hashes via `stable_hash_hex` (no DefaultHasher in context modules), real non-empty deterministic tool-definition summary text (for realistic token counts), cache-hit-rate wiring from provider `cached_tokens` telemetry into diagnostics, `NormalizedProviderUsage` for provider-agnostic token normalization (`usage_normalize.rs`), `EffectiveCostAnalysis` for diagnostic-only cost recommendations (`effective_cost.rs`), correction of the misleading transcript-order test (packer sorts volatile by priority/id; no live transcript blocks yet; comment added in packer.rs), *and* gated `[context_policy]` top-level config section + `ContextPolicyConfig`/`ContextPolicyMode` (Observe/Warn/ToolPaletteReduce) + `decide_policy`/`reduce_tool_palette` implementation in new `src/context/policy.rs` + `AgentLoop::apply_tool_palette_policy_if_active` integration for phase-scoped per-request `request.tools` reduction (hardened Phases 1-8: base_request_tools source-of-truth (full profile-filtered palette captured once per run after model-profile filter), ContextPolicyRuntimeState, non-cumulative base-derived reductions, `request.tools=None` respected, backoff+starvation detection (only base-present tools), Warn dry-run would_* + review_tool_palette_threshold gate, enhanced base/selected/omitted/backoff/cap diagnostics; only mutates the outgoing tool list, never registry/transcript/compaction/packer; safe defaults; deterministic order-based reduction with explicit guardrails). Active mutation of the packer itself remains disabled; this pass only hardens the narrow per-request tool-palette policy. No persistence of stats, no transcript packing/reordering, no effective-cost decisions wired into packer behavior, no replacement of compaction.
Private reasoning is retained only as opaque provider round-trip state. It is
bounded by bytes on valid UTF-8 boundaries and never enters public cache
diagnostics or serialized projection content. Adapter/reasoning mode remains a
behavior identity input, while reasoning text itself is never an identity
payload.

## Source Verification

Verified 2026-10-06 against source. Corrected: the `ContextPolicyConfig` block
had 4 wrong field names (`min_observations` → `min_cache_observations`,
`always_include` → `always_include_tools`, `never_reduce` →
`never_reduce_tools`, `log_decisions` → `log_policy_decisions`), non-`Option`
types, and omitted 8 of 15 fields — it now lists all 15 in source order and
cites `crates/codegg-config/src/schema.rs:1025`; the `always_include`/
`never_reduce` references in the reduction description were corrected to the
real names; `AgentLoop` "now 26 fields" → 34. Verified accurate:
`ContextBlock` 10 fields, 14 `ContextBlockKind` variants and every cell of the
tier→`CacheClass` table, 4 `CacheClass` and 3 `Lossiness` variants,
`ContextPackBudget` 3 fields, `ContextPackResult` 5 fields, 4 `OmissionReason`
variants, `CacheStatsEntry` 7 fields, `ContextPolicyMode` 3 variants
(`schema.rs:1001`), all nine builder priority values (100/90/80/70/65/60/40/30/20
— `block_builder.rs:415-438`), all seven volatile-tail defaults
(12000/12/8000/true/true — `schema.rs:1045-1057`), `context_packer` defaults
(32000/24000), the budget arithmetic (reserved 10,000 and margin 4,000 —
`src/agent/context_runtime.rs:79-80`), and the five
`ContextPackObservationPhase` variants (`context_runtime.rs:631-637`).

Verified 2026-10-06 against source after upstream `2573f9c0` ("Decision runtime
ownership migration and M006 closure"), which added 30 lines near the top of
`crates/codegg-config/src/schema.rs`. Corrected: `ContextPolicyConfig`
`643`->`678`, `ContextPolicyMode` `620`->`655`, and the volatile-tail default
span `713-732`->`748-767`, each re-checked to land on the same construct. The
15-field `ContextPolicyConfig` listing, the 3 `ContextPolicyMode` variants, and
all seven volatile-tail defaults (12000/12/8000/true/true) are unchanged.
(Those three anchors were re-anchored again on 2026-10-23 — see below.)

Re-verified 2026-10-23 against tree `12999178a` (static grep and file reads
only; no build or test run):
- **Corrected**: the config filename was `opencode.json` in two places (the
  `[context_policy]` section and the `context_packer` section). The accepted
  user filenames are `codegg.jsonc` / `codegg.json`
  (`crates/codegg-config/src/paths.rs:46-73`).
- **Corrected**: three `crates/codegg-config/src/schema.rs` anchors had
  drifted again — `ContextPolicyConfig` `678` → `:1025` (15 fields),
  `ContextPolicyMode` `655` → `:1001` (3 variants), and the seven
  volatile-tail defaults `748-767` → `:1045-1057`. The `context_packer`
  section is still real: `ContextPackerConfig` is at
  `crates/codegg-config/src/schema.rs:988`, reached through
  `Config::context_packer` (`:313`).
- **Corrected**: the "What Is Not Implemented Yet" section still said
  "AgentLoop (34 fields: +base_request_tools + context_policy_runtime)". The
  loop has **42** direct fields now (`src/agent/loop.rs:90`). `base_request_tools`
  and `context_policy_runtime` are *not* direct `AgentLoop` fields — they are
  carried by `AgentLoopServices` (`src/agent/coordinator.rs:92-93`). The section
  now says so.
- **Verified accurate**: `ContextBlock` 10 fields and 14 `ContextBlockKind`
  variants (`src/context/block.rs`); 4 `CacheClass` and 3 `Lossiness` variants;
  `ContextPackBudget` 3 fields, `ContextPackResult` 5 fields, 4
  `OmissionReason` variants (`src/context/packer.rs`); `CacheStatsEntry` 7
  fields (`src/context/cache_stats.rs`); all nine builder priority values
  (100/90/80/70/65/60/40/30/20 — `src/context/block_builder.rs:415-438`); the
  budget arithmetic (reserved 10,000 and margin 4,000 —
  `src/agent/context_runtime.rs:79-80`); the five
  `ContextPackObservationPhase` variants (`context_runtime.rs:631-637`); and
  the `context_packer` defaults (32000/24000).

## Source verification

2026-12-24 — checked the observation-only request boundary against
`observe_context_pack` in `src/agent/context_runtime.rs`; prompt-layout and
profile fallback behavior against `CompiledPrompt::prompt_cache_layout` in
`src/agent/prompt.rs` and `assemble_prompt_cache_request` in
`src/agent/turn_runtime.rs`; and cache-write normalization against
`src/context/usage_normalize.rs::normalize_from_finish`.
