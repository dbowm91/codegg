# Agent media milestone P001 — Model media capability

Status: implemented — closed; closure record `plans/closure/agent-media-and-browser/001-status.md`.
Repository baseline: `809d841f2`

Source roadmap: `plans/subsystems/agent-media-and-browser-roadmap.md` §7 P001
Long-term requirements:

- `plans/000-long-term-specification.md#9-project-repository-workspace-and-worktree-model`
- `plans/000-long-term-specification.md#25-tui-target-behavior`

Applicable ADRs:

- ADR-0082 — media is a capability-gated tool outcome. Decision 1 (four axes, three states), decision 2 (resolve once per turn) and decision 3 (precedence) are this milestone.
- ADR-0050 — per-model reasoning capability is an authoritative record. This milestone copies that shape for media — a typed record, an explicit source order, a safe default — and adds no second mechanism.
- ADR-0049 — the reasoning vocabulary is provider-scoped and open. The media record is deliberately its own type; do not widen the reasoning enums.

Primary class: infrastructure

## 1. Objective

Give CodeGG one typed answer to "what can this model accept", with image, audio, video and document axes, each `Supported`, `Unsupported` or `Unknown`, resolved once per turn from an explicit precedence order, and carried on the request so the encoders in P003 and the history append in P002 cannot each invent their own answer.

The milestone ships no user-visible media. It ships the fact that later milestones gate on, and it makes `Unknown` a first-class state rather than the accidental meaning of `false`.

## 2. Why this milestone is ready

No hard dependency is open:

- `ProviderWirePolicy` is already the immutable per-request projection for model-adapter facts, derives `Default`, and has exactly one production construction site (`src/agent/turn_runtime.rs`). A new field there reaches every request without touching the twenty `ProviderRequestContext` literals under `src/`.
- `ModelInfo` already carries `supports_vision`, and the discovery comment in `crates/codegg-providers/src/google.rs` already states that `false` means "unknown, never in capable". The semantics this milestone needs are already written down; they are only not typed.
- `ModelConfig` already exists under `provider.<id>.models` (`crates/codegg-config/src/schema.rs`), so an override is an additive field on a type the configuration already parses.
- The catalog can be a reviewed table with no migration: capability is a property of a model, not of a connection revision, so it does not belong in `provider_connection_models` and does not need the three INSERT sites in `src/core/eggpool.rs` touched.
## 3. Current implementation evidence

- `ModelInfo` is `{ id, name, provider, context_window, max_output_tokens, supports_tools, supports_vision, variants }` (`crates/codegg-providers/src/provider_core.rs`).
- Discovery sets `supports_vision: false` for Gemini with the comment "Capability booleans are not advertised at all and stay false, meaning unknown, never in capable" (`crates/codegg-providers/src/google.rs`). The OpenAI-compatible path does not set it from any advertised fact either.
- The persisted catalog row carries `supports_vision INTEGER NOT NULL DEFAULT 0` and is copied between revisions by three statements in `src/core/eggpool.rs`. A "false means unknown" value is therefore already durable, and already ambiguous.
- `ProviderWirePolicy` fields: `tool_aliases`, `argument_aliases`, `allow_private_reasoning_round_trip`, `include_reasoning_content`, `enable_thinking`, `tool_choice`, `max_parallel_tools` (`crates/codegg-providers/src/provider_core.rs`).
- `ProviderModelDto` and `SelectedModelDto` expose `supports_vision` to frontends (`crates/codegg-protocol/src/provider.rs`).
- `ModelConfig` is `{ name, variants }` (`crates/codegg-config/src/schema.rs`).
- There is no media capability module, no `MediaKind`, and no place where a request asks whether a model accepts audio or documents: a case-insensitive search for those terms in `crates/codegg-providers/src` returns only the reasoning capability machinery in `capability.rs`.

## 4. Invariants that must not regress

1. **Unknown is withheld.** No code path treats `Unknown` as `Supported`, including a default-constructed record.
2. **One resolver.** Precedence is implemented in exactly one function; neither the agent loop nor an encoder re-orders the sources.
3. **No discovery on the turn path.** The resolver reads durable facts; it does not call a provider's `models()`.
4. **No inference from a model id.** The catalog is data, matched by exact provider and longest model prefix, and it is reviewed rather than derived.
5. **`supports_vision` keeps its meaning.** The legacy boolean remains readable and is now derived from the image axis; no caller is left deciding what `false` means.
6. **The reasoning types are untouched.** `ReasoningControl` and `NeutralThinkingCapability` do not gain media members.
7. **A config file with an unknown capabilities shape still loads or fails loudly.** No untagged enum may silently discard the file (`AGENTS.md` states this hazard for untagged config enums).

## 5. Scope

In:

- `crates/codegg-providers/src/media_capability.rs` — `MediaKind`, `MediaSupport`, `MediaCapabilities`, the reviewed catalog, `resolve`, and their tests;
- `ProviderWirePolicy.media` and its single production assignment;
- `ModelConfig.capabilities` with four optional booleans, and the annotated example;
- the accessor that keeps `supports_vision` consistent with the image axis;
- docs: `architecture/provider.md` and `docs/providers.md`.

Out:

- any attachment, projection or history change (P002);
- any provider encoder change (P003);
- any MCP change (P004);
- any browser code (P005);
- any migration, any new table, any protocol DTO change;
- audio or video *support* claims for a provider that has not been reviewed.
## 6. Required production changes

**Providers (`crates/codegg-providers`).**

- `media_capability.rs`:
  - `pub enum MediaKind { Image, Audio, Video, Document }` with `as_str`.
  - `pub enum MediaSupport { Supported, Unsupported, Unknown }` with `is_supported` and `is_withheld` (`Unsupported` and `Unknown` both withhold).
  - `pub struct MediaCapabilities { pub image, pub audio, pub video, pub document: MediaSupport }`, `Default` = all `Unknown`, with `support(kind)` and `withhold(kind)`.
  - `pub struct CatalogEntry { provider: Option<&'static str>, model_prefix: &'static str, capabilities: MediaCapabilities }` and `const CATALOG`.
  - `pub fn resolve(provider: &str, model: &str, override_caps: Option<MediaCapabilities>, discovered_image: Option<bool>) -> MediaCapabilities` — the one precedence site: override, then longest matching catalog entry, then a discovered `true` for the image axis only, then `Unknown`.
  - `pub const MEDIA_WITHHELD_NOTICE: &str` — the notice label P002 emits.
- `provider_core.rs`: `ProviderWirePolicy.media: MediaCapabilities` (defaulted); `ModelInfo::image_discovery() -> Option<bool>` returning `Some(true)` only when `supports_vision` is true.
- `lib.rs`: export the module.

**Config (`crates/codegg-config`).**

- `pub struct ModelCapabilitiesConfig { pub image: Option<bool>, pub audio: Option<bool>, pub video: Option<bool>, pub document: Option<bool> }` and `ModelConfig.capabilities: Option<ModelCapabilitiesConfig>`. Absent axis = `Unknown`; `false` = `Unsupported`; `true` = `Supported`. No untagged enum, no string forms.

**Agent (`src/agent`).**

- `turn_runtime.rs`: after the adapter resolves the model, resolve `wire_policy.media` from the provider name, the wire model, the configured override for that model, and the selected model's discovery fact when a selection record is present. Assign it on the single `ProviderWirePolicy` literal. Do not call `models()`.

**Docs and example.** As §12.

## 7. Ordered work packages

### A. The type and the precedence

Intent: the record and its ordering, testable with no provider and no config.

Changes: `media_capability.rs` types and `resolve`.

Acceptance: a table test covering override-wins, catalog-longest-prefix, exact-provider-over-any-provider, discovered-true-only, and default-unknown; a test that `MediaCapabilities::default().support(MediaKind::Image) == MediaSupport::Unknown`; a test that `is_withheld` is true for `Unknown`.

### B. The catalog

Intent: a reviewed table with an honest coverage claim.

Changes: `CATALOG` entries for the built-in families — Anthropic (image, document), OpenAI (image), Google (image, audio, video, document), Bedrock (image, document), and an explicit no-media entry for text-only families.

Acceptance: a test that every built-in provider id in the registry has either a matching entry or an explicit `Unsupported` marker; a test that no entry claims `Supported` for a kind the provider family's encoder does not yet handle (P003 flips these deliberately, with the encoder in the same change).

### C. The wire policy field

Intent: every request carries the answer, and no test literal breaks.

Changes: `ProviderWirePolicy.media` and the single assignment in `turn_runtime.rs`.

Acceptance: `cargo test -p codegg-providers`; a test that a `ProviderWirePolicy::default().media` withholds every kind; a test that the turn runtime's assignment for a configured override reaches `request.context.wire_policy`.
### D. The config override

Intent: an operator can correct the catalog without a code change.

Changes: `ModelCapabilitiesConfig`, `ModelConfig.capabilities`, the annotated example.

Acceptance: `cargo test -p codegg-config`; a test that an absent axis resolves to `Unknown` and `false` resolves to `Unsupported`; `codegg validate --config codegg.example.jsonc` exits zero.

### E. The legacy accessor

Intent: `supports_vision` stops being a second, ambiguous source.

Changes: `ModelInfo::image_discovery` and a doc comment on the field naming the media record as authoritative.

Acceptance: a test that `supports_vision = false` yields `None`, not `Some(false)`; a test that the image axis of a resolved record is `Supported` exactly when the override or catalog says so, regardless of the legacy boolean.

### F. Docs

Intent: the precedence and the three states are written where an implementer and an operator look.

Changes: `architecture/provider.md` (the record, the sources, the safe default), `docs/providers.md` (the override key and its three states), `codegg.example.jsonc`.

## 8. Failure, cancellation, restart and contention semantics

- A missing catalog match, a missing override and a missing discovery fact all resolve to `Unknown`. Nothing fails a turn.
- A malformed override fails configuration loading at the same boundary every other malformed config field does; it is never silently ignored.
- The record is derived per turn from durable and static inputs; there is no cached state to go stale across a restart.
- No contention: the type is immutable per request and shared as part of an `Arc` policy.

## 9. Compatibility and migration

- No migration. Capability is keyed by `(provider, model)`, which is not a connection revision, so it is not stored in `provider_connection_models`.
- `ProviderWirePolicy` gains a defaulted field; test literals that use `..Default::default()` compile unchanged.
- `ModelConfig.capabilities` is additive with a serde default; verify that an older build ignores it rather than rejecting the file, and record the answer.
- `ProviderModelDto` and `SelectedModelDto` are unchanged. A frontend that wants the new record is a later, deliberate change.

## 10. Required tests

Focused:

- `crates/codegg-providers/src/media_capability.rs`: the precedence table, the default, the withheld semantics, the catalog coverage.
- `crates/codegg-config`: the override parse, absent versus `false`.
- `src/agent/turn_runtime.rs`: the assignment reaches the request's wire policy.

Non-regression:

- `cargo test -p codegg-providers` unchanged;
- the reasoning capability tests in `crates/codegg-providers/src/capability.rs` unchanged.
## 11. Required verification commands

    cargo test -p codegg-providers --lib media_capability
    cargo test -p codegg-providers
    cargo test -p codegg-config
    cargo test --lib agent::turn_runtime
    cargo run --quiet --bin codegg -- validate --config codegg.example.jsonc
    scripts/verify.sh quick
    scripts/verify.sh scoped

Report each command's actual result. A command not run is reported as not run.

## 12. Documentation updates

- `architecture/provider.md` — the media capability record, its four axes and three states, the precedence order, and the rule that `Unknown` withholds.
- `docs/providers.md` — `[provider.<id>.models.<model>.capabilities]` with the three-state meaning of absent, `true` and `false`.
- `codegg.example.jsonc` — one annotated override.
- `docs/tools.md` — no change (this milestone adds no tool).

## 13. Acceptance criteria

1. A model with no catalog entry, no override and no discovery fact resolves to all-`Unknown`, and every kind withholds.
2. An override of `image = true` yields `Supported` for the image axis and leaves the other axes at their prior source.
3. A catalog entry for the provider's longest matching model prefix beats a shorter one.
4. A discovered `supports_vision = true` yields `Supported` for image only, and `false` yields `Unknown`, never `Unsupported`.
5. The resolved record is present on the request the agent sends, reachable from `wire_policy`.
6. The catalog names every built-in provider family, and the coverage test fails when a family is added without an entry.
7. `codegg validate` accepts the annotated example.

## 14. Stop conditions

- the resolved record cannot reach `turn_runtime`'s single `ProviderWirePolicy` literal without adding a second construction site — stop and name both;
- the selected model's discovery fact is not reachable on the turn path — do not call `models()`; record the gap and the field that would be needed;
- adding `ModelConfig.capabilities` makes an older build reject the whole file — record the answer and stop before shipping the example;
- a catalog entry would have to claim a kind that `wire.rs` cannot encode — leave it `Unsupported` and note it for P003.

## 15. Closure evidence required

- the test names and results for §10, with the exact commands from §11;
- the catalog coverage table as measured, with the provider families it names;
- the answer to the older-build config question (§9);
- a closure record at `plans/closure/agent-media-and-browser/001-status.md` listing every criterion above as met or not met.

## 16. Handoff notes

- `ProviderWirePolicy` is the request's adapter projection. Put the record there and nowhere else; a second field on `ChatRequest` would be a second answer to the same question.
- The Google discovery comment is the specification for the legacy boolean. Read it before writing the accessor.
- Do not add a string form for the three states. `Option<bool>` per axis is the whole grammar: absent, `true`, `false`.
- The catalog is data with an owner, not generated output. Do not wire it into `scripts/generate_builtin_agents.py` or any other generator.
- P002 will read `wire_policy.media` at the history append. Keep the accessor obvious: one function, one return type.
