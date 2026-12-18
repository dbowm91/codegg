# Util Module

Common utility functions shared across CodeGG.

## Purpose

Provides clipboard access, fuzzy string matching, text truncation,
internal metrics, LLM pricing data, string interning, and deterministic
canonical JSON rendering.

## Where It Lives

- `src/util/mod.rs` — module root, re-exports
- `src/util/clipboard.rs` — clipboard operations
- `src/util/fuzzy.rs` — fuzzy matching/scoring
- `src/util/truncate.rs` — text truncation (lines, bytes, prefix, suffix)
- `src/util/metrics.rs` — counters, gauges, histograms
- `src/util/pricing.rs` — LLM API cost calculation
- `src/util/interner.rs` — thread-safe string interning
- `src/util/canonical_json.rs` — crate-private deterministic JSON walker

## How It Works

### Clipboard (`clipboard.rs`)

Feature-gated behind `arboard` (enabled by default). Uses `arboard` crate
with `default-features = false` — text clipboard API only, no image-data
stack.

When `arboard` is disabled:
- `copy_to_clipboard()` returns `Err(AppError::Clipboard(...))`
- `read_from_clipboard()` returns `None`

### Fuzzy Matching (`fuzzy.rs`)

Two algorithms:

- `fuzzy_match(query, candidates)` — Levenshtein distance via `strsim`.
  Returns candidates sorted by distance (lower = better).
- `fuzzy_score(query, target)` — character-by-character subsequence match
  with bonuses for start-of-string and consecutive matches. Case-insensitive.
  Returns 0 if query chars not all found in order.

### Truncation (`truncate.rs`)

| Function | Behavior |
|----------|----------|
| `truncate_lines(text, max)` | Head/tail truncation, inserts `[N lines truncated]` |
| `truncate_bytes(text, max)` | UTF-8 safe, appends `... [truncated]` |
| `truncate_prefix(text, max)` | Returns `&str` prefix fitting `max` bytes (UTF-8 safe) |
| `truncate_suffix(text, max)` | Returns `&str` suffix fitting `max` bytes (UTF-8 safe) |

`truncate_prefix` and `truncate_suffix` are re-exported from `mod.rs`.

### Metrics (`metrics.rs`)

In-memory observability primitives behind `pub mod inner`:

- `Counter` — atomic `u64` increment/add
- `Gauge` — atomic `u64` set/inc/dec (saturates at 0)
- `Histogram` — bounded `VecDeque<u64>` (max 1000 entries, FIFO eviction)
- `MetricsSnapshot` — point-in-time copy of all counters/gauges/histograms

Global singleton: `inner::metrics()` returns `&'static Metrics` via
`LazyLock`.

### Pricing (`pricing.rs`)

`PricingService` calculates LLM API costs in USD. Pricing lookup is by
`"{provider}/{model}"` key (lowercased), with fuzzy substring fallback.

Providers covered: OpenAI (GPT-4, GPT-3.5, o1, o3), Anthropic (Claude
Opus/Sonnet/Haiku), Google (Gemini), MiniMax.

Formula: `input_cost = non_cached × rate + cached × rate × discount`,
`output_cost = output × rate`.

### String Interning (`interner.rs`)

`StringInterner` wraps a `DashMap<Arc<str>, Arc<str>>` for concurrent
deduplication. `tool_interner()` returns a global `LazyLock<StringInterner>`
used for interning tool names and identifiers in `src/util/interner.rs:41`.

### Canonical JSON (`canonical_json.rs`)

`canonicalize_json(value, key_encoding)` renders JSON with object keys sorted
by borrowed string order, array order preserved, and leaf values rendered
through `serde_json::Value`'s `Display`. `KeyEncoding::Bare` matches the
context-hash canonical form; `KeyEncoding::Quoted` wraps keys in quotes for the
injective permission doom-loop key. The walker is crate-private and keeps both
recorded byte outputs unchanged.

## Key Types & APIs

| Type | File:Line | Purpose |
|------|-----------|---------|
| `copy_to_clipboard()` | `clipboard.rs:4` | Copy text to system clipboard |
| `read_from_clipboard()` | `clipboard.rs:19` (arboard) / `:26` (fallback) | Read text from system clipboard |
| `fuzzy_match()` | `fuzzy.rs:3` | Levenshtein-based candidate ranking |
| `fuzzy_score()` | `fuzzy.rs:12` | Subsequence score with bonuses |
| `truncate_lines()` | `truncate.rs:1` | Head/tail line truncation |
| `truncate_bytes()` | `truncate.rs:19` | UTF-8 safe byte truncation |
| `truncate_prefix()` | `truncate.rs:32` | UTF-8 safe prefix slice |
| `truncate_suffix()` | `truncate.rs:46` | UTF-8 safe suffix slice |
| `Metrics` | `metrics.rs:12` | Global metrics singleton |
| `Counter` | `metrics.rs:84` | Atomic counter |
| `Gauge` | `metrics.rs:96` | Atomic gauge (saturating dec) |
| `Histogram` | `metrics.rs:120` | Bounded histogram (1000 entries) |
| `MetricsSnapshot` | `metrics.rs:133` | Point-in-time metrics copy |
| `ModelPricing` | `pricing.rs:7` | Per-model token pricing |
| `PricingService` | `pricing.rs:20` | Cost calculation service |
| `StringInterner` | `interner.rs:6` | Concurrent string dedup |
| `tool_interner()` | `interner.rs:41` | Global tool-name interner |
| `canonicalize_json()` | `canonical_json.rs` | Crate-private canonical JSON rendering with explicit key encoding |
| `KeyEncoding` | `canonical_json.rs` | Bare or quoted object-key rendering mode |

## Configuration Surface

- **`arboard` feature**: enables clipboard support (default on).
  `default-features = false` on the arboard dep — text API only.
- No config-file options for util module.

## Invariants & Gotchas

- **Histogram cap**: `Histogram` keeps at most 1000 entries via
  `pop_front()` (`metrics.rs:126-128`).
- **Gauge saturates at zero**: `dec()` uses `saturating_sub(1)`
  (`metrics.rs:115`).
- **Fuzzy score returns 0 for incomplete matches**: if not all query
  chars found in order, returns 0 (`fuzzy.rs:37-38`).
- **Pricing fallback**: if exact key not found, falls back to substring
  containment match (`pricing.rs:241-250`). Returns `0.0` if no match.
- **`tool_interner()` is process-global**: never cleared, grows monotonically.

## Related Docs

- [tool.md](tool.md) — tools using utilities
- [tui.md](tui.md) — TUI uses fuzzy scoring for command matching

## Source Verification

Verified 2026-10-06 against `src/util/` (7 modules: `clipboard.rs`, `fuzzy.rs`,
`interner.rs`, `metrics.rs`, `mod.rs`, `pricing.rs`, `truncate.rs`).
- Corrected 4 stale line refs: `truncate_prefix` `34`→`32`,
  `truncate_suffix` `50`→`46`, `Histogram` `116`→`120`,
  `MetricsSnapshot` `128`→`133`. Also refreshed the two Invariants refs:
  the 1000-entry `pop_front()` cap is `metrics.rs:126`-`:128` and
  `Gauge::dec()`'s `saturating_sub(1)` is `metrics.rs:115`.
- Noted that `read_from_clipboard()` has two cfg-gated definitions
  (`clipboard.rs:19` arboard, `:26` fallback) at the documented `:19`.
- Confirmed correct as written: `copy_to_clipboard()` (`clipboard.rs:4`),
  `fuzzy_match()` (`fuzzy.rs:3`), `fuzzy_score()` (`fuzzy.rs:12`) and its
  returns-0-on-incomplete-match rule (`fuzzy.rs:37`-`:38`),
  `truncate_lines()` (`truncate.rs:1`), `truncate_bytes()` (`truncate.rs:19`),
  `Metrics` (`metrics.rs:12`), `Counter` (`:84`), `Gauge` (`:96`),
  `ModelPricing` (`pricing.rs:7`), `PricingService` (`pricing.rs:20`),
  `StringInterner` (`interner.rs:6`), `tool_interner()` (`interner.rs:41`),
  and the substring-containment pricing fallback (`pricing.rs:241`-`:250`).

Re-verified 2026-10-23 against source; every line reference above still lands
on the construct it names (`truncate.rs:32`/`:46`, `metrics.rs:115`/`:120`/
`:126`/`:133`, `pricing.rs:241`-`:250`, `interner.rs:41`, `fuzzy.rs:37`,
`clipboard.rs:19` and `:26`). The module set is unchanged — 7 modules under
`src/util/` — and `arboard` remains a default-on optional dependency declared
with `default-features = false` (text clipboard only, no image-data stack),
with `strsim` supplying the Levenshtein distance behind `fuzzy_match`. No
correction was required.

Verified 2026-12-18 against `src/util/` (8 modules: `canonical_json.rs`,
`clipboard.rs`, `fuzzy.rs`, `interner.rs`, `metrics.rs`, `mod.rs`, `pricing.rs`,
`truncate.rs`): added the crate-private shared canonical JSON walker consumed by
`src/context/mod.rs` and `src/permission/mod.rs`; its bare and quoted encodings
preserve the recorded outputs and the permission key remains injective on
separator keys.
