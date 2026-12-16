# Declarative Model Adapters

## Purpose

Model behavior that varies by model family is described by versioned TOML
files embedded at build time. The adapter system provides a pure, data-only
resolution path for model profiles, tool aliases, request transforms,
recovery hints, and serving diagnostics. It replaces ad-hoc model-name
branching with a single, auditable, fingerprinted resolution surface.

## Where It Lives

| File | Role |
|------|------|
| `crates/codegg-core/assets/model-adapters/*.toml` | 10 adapter definitions (build-time source) |
| `crates/codegg-core/src/model_profile/adapter.rs` | `AdapterDefinition`, `ResolvedModelAdapter`, `resolve_adapter()` |
| `crates/codegg-core/src/model_profile/capability.rs` | Reasoning-capability record resolution, merge rule, local admission policy |
| `crates/codegg-core/src/model_profile/resolve.rs` | `ModelProfileResolver`, config override application |
| `crates/codegg-core/src/model_profile/types.rs` | `ResolvedModelProfile`, `TaskStatePolicy` |
| `crates/codegg-core/src/model_profile/policy.rs` | `push_control_instruction()` — provider-aware system message placement |
| `crates/codegg-core/src/model_profile/mod.rs` | Re-exports |
| `crates/codegg-core/build.rs` | Parses TOML files, validates, embeds source text into `$OUT_DIR` |
| `crates/codegg-config/src/schema.rs` | `ReasoningCapabilityRecord`, `ModelProfileConfig.reasoning_capability` |
| `crates/codegg-providers/src/capability.rs` | The kernel's capability machinery, reached without a second `eggpool-wire` declaration |

### Adapter TOML Files

| File | Adapter ID | Priority | Models | Profile | Capability record |
|------|-----------|----------|--------|---------|-------------------|
| `generic.toml` | `generic` | -1000 | Fallback for unknown models | `default` | none |
| `anthropic.toml` | `anthropic-frontier` | 10 | Claude/Sonnet/Opus/Haiku | `frontier_reasoning` | budget-only |
| `openai.toml` | `openai-frontier` | 10 | GPT/o1/o3/o4/Codex | `frontier_reasoning` | effort ladder |
| `google.toml` | `google-long-context` | 10 | Gemini models | `long_context_planner` | none |
| `minimax.toml` | `minimax-fast-executor` | 20 | MiniMax models | `fast_executor` | always-reasons |
| `local.toml` | `local-strict` | 5 | Ollama/Qwen/DeepSeek/Kimi | `local_strict` | none |
| `laguna.toml` | `poolside-laguna-agentic` | 40 | Poolside Laguna M/XS/S | `local_strict` | none |
| `openscale.toml` | `openscale-deepseek` | 10 | OpenScale `deepseek/deepseek-v4.1-flash` | `default` (published context/output bounds) | effort `low, high, max`; disable supported |
| `opencode_go.toml`, `opencode_go_deepseek.toml` | `opencode-go`, `opencode-go-deepseek` | 5 | OpenCode Go per-model records (see below) | inherited | per-model |

The `opencode_go` assets carry per-model records generated from the captured
OpenCode Go catalog; they are described under "The `opencode_go` Per-Model
Records" below.

`generic` carries `priority = -1000` — every other adapter outranks it,
and it is the merge base for all of them. `poolside-laguna-agentic`
carries the highest priority (40).

"none" means the adapter declares **no** capability record, so every
dimension of that family is `Unknown` — not `Unsupported`.

## How It Works

### Build Time

`codegg-core/build.rs` parses each TOML file with `deny_unknown_fields`,
validates bounds, regular expressions, transforms, and reversible aliases.
It sorts the files by path, then embeds the source text as
`BUILTIN_ADAPTER_SOURCES: &[(&str, &str)]` in `$OUT_DIR/model_adapters.rs`.
Runtime operation therefore does not depend on Python or the source checkout.

What the build rejects (a build failure, not a runtime skip):

- `schema_version != 1`; empty or over-long (`> 96`) `adapter.id`;
  duplicate adapter ids; `adapter.version` outside `1..=1000`;
  `description` over 512 chars.
- An adapter with no `[[match]]` clause; a `[[match]]` clause with more
  than 32 total provider/exact-model keys.
- A `model_regex` / `exclude_regex` that does not compile, or is over
  512 chars.
- Duplicate match clauses (ambiguous matches are rejected by a
  `(provider, exact_model, prefix, suffix, regex, priority)` key set).
- `context_window > 10_000_000`; `max_output_tokens > 1_000_000`;
  `tools.max_parallel` outside `1..=64`.
- A transform with an empty or over-long (`> 128`) field, a field
  containing `.`/`[`/`]` (nested paths), a field named
  `authorization` / `headers` / `endpoint` / `url` / `tools` /
  `permissions` (authority and transport are not adapter-adjustable),
  or a duplicate/conflicting transform.
- `SetRequestField` on a field other than `reasoning_content`;
  `SetThinkingParameter` on a field other than `enable_thinking`.
- Tool or argument aliases whose wire names collide (the aliases must
  stay **reversible**).

### Resolution

`resolve_adapter(provider, model)` is pure and returns an immutable
`ResolvedModelAdapter`. Resolution steps:

1. Infer provider from the model string if not explicit. A `provider/model`
   form uses the provider **kind**: the segment before the first `/` is
   normalised through `qualified_model::provider_segment` and
   `kind_of_segment`, so a named connection (`openscale:live/MODEL`) and the
   `other:` storage prefix (`other:openscale/MODEL`) resolve as `openscale`.
   Unqualified model ids are matched by the legacy family substrings
   (`gpt`/`o1`/`o3`/`o4`/`codex` → `openai`;
   `claude`/`sonnet`/`opus`/`haiku` → `anthropic`; `gemini` → `google`;
   `minimax` → `minimax`; `qwen`/`qwq`/`deepseek`/`kimi` → `local`).
   An unmatched model falls back to the model string itself as the
   provider key.
2. Score each adapter `[[match]]` clause against the provider+model:
   - Exact model match: 400 points
   - Provider match: 200 points
   - Prefix/suffix match: 100 points
   - Regex match: 50 points
   A clause with **no** match key scores 0 — the score is a sum of the
   keys the clause *carries*, not a rank of the clause's specificity.
   `exclude_regex` vetoes a clause outright; an invalid regex is treated
   as a non-match (and logged), never as a match.
3. Sort by (score, adapter priority, adapter id), take highest
4. Merge selected adapter over `generic` adapter (inheritance)
5. Compute `effective_profile()` merging adapter profile over conservative defaults
6. Compute SHA-256 fingerprint of serialized adapter

Unknown models always select the conservative `generic` adapter. If the
`generic` adapter itself is somehow missing from the embedded set, the
resolver logs an error and returns `fallback_resolved_adapter(model)` —
a synthetic `generic` profile with fingerprint `fallback:generic` and
source layer `fallback:generic`, so resolution still succeeds.

### The Provider Is The Authority

`resolve_adapter(provider, model)` takes the provider that serves the
model, and a caller that knows it passes it in. The wire model id cannot
say which gateway serves it: `deepseek-v4.1-flash` is a model *name*, and
a name says nothing about the deployment that answers it.

The provider and the model id answer two different questions, and the
resolver must not let one stand in for the other:

- The **provider** says which deployment serves the model. It selects the
  adapter that describes that deployment: its context window, its tool
  contract, its text-repair profile.
- The **model id** says which family the model belongs to.

When the provider is known it decides.
`ModelProfileResolver::resolve_for_provider()` is the entry point every
turn-scoped caller uses: the agent loop's execution policy, the follow-up
drain, the delegated child's profile, the context plan's adapter
fingerprint and the CLI's prompt compiler all resolve through it.

When the provider is *not* known, the resolver infers one from the id's
spelling — the family substring list in step 1 above. That inference is a
**fallback**, not a source of truth, and it is the one that misfires: it
reads `deepseek`, `qwen`, `qwq` and `kimi` as the `local` family, so
a gateway-served DeepSeek used to inherit the local-runtime profile — a
32 000-token window, a 4 000-token output reservation and the local-strict
prompt contract — while the deployment it actually ran on answered
33 000-token prompts without complaint.

A profile that understates the window does not fail loudly. Every turn
compacts, the reduction has nothing left to keep, the conversation is
dropped, and the agent continues against a system prompt alone — blind to
the tool results it already has. The model then answers a request it can
only half see, which is where a malformed tool call comes from.

Two consequences worth stating:

- A provider that names no adapter resolves to `generic`, not to a family
  inferred from the name. A deployment that matches no adapter contract has
  **no established capability**, and that is the honest answer — the same
  one the reasoning-capability surface already gives.
- A local runtime keeps the local-strict profile, because `ollama`,
  `lmstudio`, `vllm`, `sglang` and `local` are the provider ids that
  profile claims.

### Adapter Inheritance

All adapters merge over `generic`. The `merge_adapter()` function
inherits profile fields, tool settings, prompt fragments, recovery policy,
server requirements, and transforms from the base. Overlay fields take
precedence; base fields fill in missing values.

### Config Override Layer

`ModelProfileResolver::resolve_adapter()` applies user config overrides
(`[model_profile.<model>]`) on top of the declarative adapter. This
enables per-model tweaks (context window, disabled tools, text tool
repair, and the conservative `orchestration_tier`) without editing adapter
TOML. The tier defaults to `SoloPreferred`; unknown models and adapters are
never promoted to `ConvergenceCapable` by inference. A project or user
profile may explicitly override the tier.

The lookup is **suffix-tolerant**: `find_config_override` tries the full
model string first, then the segment after the first `/`, then the segment
after the second `/`. So `[model_profile.gpt-4o]` applies to both
`gpt-4o` and `openai/gpt-4o`.

`apply_config_override` copies each `Option` field only when the config
supplies it, so an unset config key never erases an adapter-declared
value. `text_tool_repair` is the one field that also lives on the
*adapter* rather than the profile: `resolve_adapter` copies
`cfg.text_tool_repair` onto the resolved adapter, so a config override can
turn repair on for a model whose adapter does not declare it.

`resolve()` (profile-only) and `resolve_adapter()` (full adapter) are two
entry points. A caller that needs tool/request adaptation must keep the
returned adapter — resolving the profile a second time would drop the
adapter's aliases, transforms, and recovery policy.

## Reasoning Capability Record

An adapter may declare what the model accepts on the reasoning
dimensions: the accepted effort labels, whether reasoning can be turned
off, whether a fixed thinking budget is accepted, and whether the model
always reasons. The record is compiled into the binary and resolved per
turn. An effort label is offered and sent only when this model record
declares it; an undeclared stored label is dropped with a notice, and the
turn proceeds on the model's default.

### The Record

`ReasoningCapabilityRecord` (`crates/codegg-config/src/schema.rs`) carries
four **independent** dimensions. Each has its own status in the kernel's
vocabulary — `Supported | Unsupported | Unknown | Mixed | Conflicting` —
so an **undeclared** dimension is `Unknown`, never `Unsupported`:

| Dimension | Fields | Meaning |
|---|---|---|
| effort | `effort_status`, `accepted_effort_labels` | The accepted reasoning-effort labels — an **open, provider-scoped** string set |
| disable | `disable_status` | May reasoning be turned off at all? |
| budget | `budget_status`, `min_thinking_budget`, `max_thinking_budget` | Is a fixed token budget accepted, and within which bounds? |
| always-reasons | `always_reasons_status`, `always_reasons` | Does the model always reason? |

`Unknown` is a claim about *knowledge*, not about the model: an undeclared
dimension means "nobody has published a contract for this", which is not
the same as "the model refuses this". The record never collapses the two
states into each other. The daemon's shipped dispositions are described
below; for effort, an absent accepted-label declaration never authorizes
a label, and a stored choice is dropped with a notice instead of refusing
the turn.

The accepted-label set is never a fixed enumeration and never fabricated.
A label is offered and carried verbatim only when it appears in the
resolved model record; an absent or unestablished effort axis offers no
label. A stored label no longer declared is dropped with a notice before
wire construction, not rewritten or refused. A depth label is never
converted into a token budget; a bound is never invented for a model whose
maximum nobody has published. The known-label convenience set is not a
source of model offers.

### The Per-Model Record

A **match** is the most specific statement the registry can make: it names
exact model ids. A match may therefore carry its own `reasoning_capability`,
and that record **replaces** the adapter's family record for the models the
match names — the model's own ladder is the narrower claim, and a family
record that survived it would keep offering labels the model refuses.

This is the slot a **published per-model contract** lands in. A provider
that publishes each model's reasoning ladder gets it recorded once, in the
asset, instead of being re-derived from the model name at every call site.
The record is validated at build time with the same rules as a family
record, so a malformed one cannot compile into the binary.

The winning **match** is kept during resolution, not only the winning
adapter: the adapter alone cannot say which of its matches applied, and the
per-model record is exactly the part that depends on that answer.

### The Merge Rule

Adapters merge over `generic`, and the capability record merges by
**narrowing**, not by "overlay wins":

- the merged status of a dimension is the more restrictive of the two
  declared statuses;
- the merged accepted-label set is the **intersection** of the two
  declared sets, so a merge can never widen a dimension's accepted set
  beyond the baseline;
- the merged thinking-budget range is the intersection of the two
  declared ranges;
- the always-reasons property is the narrower of the two claims.

A dimension a side does not declare imposes no constraint, so the generic
baseline — which declares nothing — never erases what a specific adapter
declares.

### Resolution Order

`resolve_reasoning_capability(baseline, operator_override, overlay)`
resolves the effective capability for a model:

1. the **operator override** (`[model_profile.<model>].reasoning_capability`)
   is authoritative for the dimensions it declares, and may only narrow
   the compiled baseline;
2. the **adapter baseline** is the compiled, deterministic record;
3. the **discovery overlay** may only narrow — an overlay that declares a
   label, a bound, or an always-reasons value the effective record does
   not already carry is **rejected in full** and the rejection is
   reported, never silent;
4. **unknown** — the absence of a record.

The resolution is **read-only**: it never mutates the baseline, the
override, the overlay, or any in-flight turn state.

### The Local Admission Policy

`evaluate_reasoning_selection(...)` applies the effective capability to a
resolved selection through the kernel's `reasoning_capability_notices_neutral`
and `ReasoningCapabilityPolicy`, producing exactly one of:

| Outcome | Meaning |
|---|---|
| `Reject` | The selection is refused locally with a typed refusal naming the model and the dimension. **Nothing on the shipped path produces it**; it stays in the vocabulary for a caller holding facts that warrant it |
| `WarnDrop` | The unsupported dimension is dropped and a notice records **what was dropped** |
| `AllowWithWarning` | The selection proceeds with a recorded warning |
| `Allow` | The selection proceeds unchanged |

The policy the daemon ships is `capability::local_admission_policy()`,
and it is **not** the kernel's fail-closed default:

| Dimension | Kernel default | Shipped | Why |
|---|---|---|---|
| `unknown` | `Reject` | `Allow`, except an effort selection without a declared effort axis is `WarnDrop` | No contract is not evidence of unsupported, so an ordinary turn still proceeds. An effort label is sent only when the model record declares it; a stored label without that declaration is dropped and the model default applies. |
| `unsupported` | `Reject` | `WarnDrop` | A declared `Unsupported` dimension is a fact, so the preference is dropped with a notice and the turn still runs |
| `mixed` | `WarnDrop` | `WarnDrop` | The kernel's own disposition, retained |

The kernel default is correct only where capability facts exist. CodeGG
publishes a baseline for three of the seven adapter families, and the
discovery overlay has no live source, so `google`, `local`, `laguna`, and
`generic` resolve to an all-`Unknown` record for every model. Under the
fail-closed default a persisted `Off` — the most common selection there
is — refused every turn on those four families before any provider request
was dispatched, and MiniMax's own `disable unsupported` refused the turn
too. A reasoning preference is a preference, not an admission condition:
it may choose what is sent, never whether a model call happens.

`Reject` stays in the vocabulary so a future caller with facts that
warrant it can still refuse. Nothing on the daemon's shipped path
produces it.

A declared `Unsupported` dimension is applied **per dimension**, before
the kernel call, because the kernel consults the model's overall status
first: a partial record (effort `unsupported`, every other dimension
`unknown`) would otherwise reach the `unknown` disposition and lose the
one fact it declares. That is exactly the shape an operator override
creates, so the override would be silently ineffective without it.

The kernel's neutral capability type is **status-only** — it carries no
accepted-label list and never validates a label — so CodeGG owns the
accepted-label set and the budget bounds, and the kernel supplies the
per-dimension decision.

### The Shipped Baseline

Only families with a published contract carry a record:

| Family | Record | Published contract relied on |
|---|---|---|
| `minimax` | effort `supported` = `low, medium, high, xhigh, max`; disable `unsupported`; budget `unknown`; always-reasons `true` | MiniMax-M3.1 accepts those `reasoning_effort` values, rejects `none` and rejects `thinking.type = "disabled"` with "requires adaptive thinking" |
| `anthropic` | effort `unsupported`; disable `supported`; budget `supported`, min `1024`; always-reasons `false` | Claude's extended thinking is a fixed token budget (documented minimum 1024 tokens); the Messages API has no `reasoning_effort` parameter |
| `openai` | effort `supported` = `minimal, low, medium, high`; disable `supported`; budget `unsupported`; always-reasons `false` | OpenAI's reasoning control is `reasoning_effort`; the ladder varies per model inside the family, so the family contract is the union of the published values |

`google`, `local`, `laguna`, and `generic` carry **no** record. Their
published contracts vary materially across the versions inside one
family, and a family-scoped record that guessed at them would be a
fabrication. An undeclared family is `Unknown`, not `Unsupported`.

### The `opencode_go` Per-Model Records

`opencode_go` publishes a **per-model** capability block on its own
`GET /zen/go/v1/models` catalog (`capabilities.reasoning`), so its records
are **match-level**, not family-level: one asset file carries one record
per model (`assets/model-adapters/opencode_go.toml`), and the DeepSeek
models' records live in `opencode_go_deepseek.toml` because that is the
adapter whose match wins for them.

| Model | effort | disable | budget | Published ladder |
|---|---|---|---|---|
| `deepseek-v4.1-flash` | `supported` | `unknown` | `unsupported` | `low, high, max` |
| `deepseek-v4-pro` | `supported` | `unknown` | `unsupported` | `high, max` |
| `glm-5.3`, `glm-5.3-flash` | `supported` | `unknown` | `unsupported` | `low, high, max` |
| `grok-4.7` | `supported` | `unknown` | `unsupported` | `low, medium, high, xhigh` |
| `muse-spark-1.3-contributor`, `muse-spark-1.2-contributor` | `supported` | `unknown` | `unsupported` | `minimal, low, medium, high, xhigh` |
| `gpt-6-luna`, `gpt-5.6-luna` | `supported` | `supported` | `unsupported` | `none, low, medium, high, xhigh, max` |
| `hy3` | `supported` | `supported` | `unsupported` | `none, low, high` |
| `hy4-preview` | `supported` | `supported` | `unsupported` | `none, high` |
| `kimi-k3` | `supported` | `unknown` | `unsupported` | `max` |
| `qwen3.8-max` | `supported` | `supported` | `supported` (max `262144`) | `low, medium, xhigh` |
| `qwen3.7-plus` | `unknown` | `supported` | `supported` (max `262144`) | — |
| `qwen3.8-flash` | `unsupported` | `supported` | `supported` | — |
| `minimax-m3` | `unknown` | `supported` | `unsupported` | toggle only |
| `mimo-v2.6-flash`, `mimo-v2.6-pro` | `unsupported` | `unknown` | `unsupported` | — |

Three rules decided the mapping, and each one is a rule about the
**wire**, not about the model:

- **The catalog effort list is preserved verbatim and in order.** This includes
  `"none"`, which also establishes `disable_status = "supported"`; the
  generator does not strip it from `accepted_effort_labels`.
- **The dimensions follow the wire surface the model resolves to.**
  `opencode_go` models resolve to Chat Completions and Responses, which
  carry an effort label and no thinking budget; a model whose surface
  cannot express a dimension declares it `unsupported`, so the frontend
  never offers a selection that would go nowhere.
- **`disable` stays `unknown` when the contract publishes neither a
  toggle nor `"none"`.** Nobody published whether the model can be turned
  off, which is not the same claim as "it cannot be".

The checked-in `crates/codegg-core/assets/model-adapters/opencode_go_catalog.json`
contains the dated provider response, the reviewed wire-resolved IDs, and the
selectable IDs defined as the intersection of catalog `type = "chat"` models
and those wire routes. Run `python3 scripts/capture_model_adapters.py` to
regenerate records offline, `--check` to detect drift without writing, and
`--self-test` to exercise the generator's validation. `--refresh` is the
explicit network-fetch path; it updates the capture before generation.

Each asset header names the capture and its ISO date. Every generated table
has `BEGIN/END GENERATED REASONING RECORD` markers and a source comment in
this form:

`# Source: YYYY-MM-DD opencode_go_catalog.json#model:<id>[,<id>...]/capabilities/reasoning`

The model IDs are the exact catalog entries that share the generated record;
the date identifies the checked-in capture, not the current live catalog.

`scripts/capture_model_adapters.py --check` verifies the generated records
against the captured catalog. `scripts/check_reasoning_offer_provenance.py`
separately requires a dated source reference on every `accepted_effort_labels`
record in `opencode_go.toml` and `opencode_go_deepseek.toml`, and uses
`scripts/rust_test_scan.py` to ensure `an_unestablished_effort_axis_offers_no_effort_labels`
remains present and not ignored. It does not recreate the offer rule in
Python.

### The `openscale` Per-Model Record

OpenScale publishes per-model facts in its catalog listing and is a
setup-catalog durable connection rather than a builtin provider. Its adapter
(`assets/model-adapters/openscale.toml`, id `openscale-deepseek`, priority 10)
matches provider `openscale` and exact models `deepseek/deepseek-v4.1-flash`
and `deepseek-v4.1-flash`. It publishes the model's context window
(`1048568`) and max output (`384000`), and a match-level reasoning record:
effort `supported` with labels `low, high, max`, disable `supported`,
budget `unknown`. The labels are the published `reasoning_effort` values
(`none` is the disable dimension); no fixed thinking-budget range is
published, so that dimension stays unestablished. The record is keyed to the
provider kind, so `openscale/deepseek/deepseek-v4.1-flash`,
`openscale:live/deepseek/deepseek-v4.1-flash`, and
`other:openscale/deepseek/deepseek-v4.1-flash` all resolve to it, while
another OpenScale model and unqualified legacy model strings keep their
existing adapter resolution.

## Key Types & APIs

### AdapterDefinition (`adapter.rs:14`)

```rust
pub struct AdapterDefinition {
    pub schema_version: u32,           // Must be 1
    pub adapter: AdapterMetadata,      // id, version, priority, description
    pub r#match: Vec<AdapterMatch>,    // Provider/model matching rules
    pub profile: AdapterProfile,       // Model capability profile
    pub tools: AdapterTools,           // Tool format, aliases, arguments
    pub prompt: AdapterPrompt,         // Prompt fragments, system/control roles
    pub recovery: RecoveryPolicy,      // Malformed tool retry, no-action limits
    pub server_requirements: ServerRequirements, // Parser requirements
    pub transforms: Vec<RequestTransform>,       // Bounded request mutations
}
```

### AdapterMatch (`adapter.rs:42`)

```rust
pub struct AdapterMatch {
    pub provider: Vec<String>,
    pub exact_model: Vec<String>,
    pub model_prefix: Option<String>,
    pub model_suffix: Option<String>,
    pub model_regex: Option<String>,
    pub exclude_regex: Option<String>,
}
```

### ResolvedModelAdapter (`adapter.rs:187`)

Immutable, fully-resolved adapter returned by `resolve_adapter()`.
Contains: `profile`, `adapter_id`, `adapter_version`, `fingerprint`,
`source_layers`, `tool_format`, `tool_choice`, `max_parallel_tools`,
`require_structured_calls`, `text_tool_repair`, `tool_aliases`,
`argument_aliases`, `prompt_fragments`, `prompt_system_role`,
`prompt_control_role`, `recovery`, `server_requirements`, `transforms`.

`source_layers` records which layers produced the resolution — e.g.
`["builtin:generic", "builtin:anthropic-frontier"]` for an inherited
adapter, `["builtin:generic"]` for the generic one itself, and
`["fallback:generic"]` for the synthetic fallback.

### ResolvedModelProfile (`types.rs:9`)

Core model capability profile:
- `model`, `prompt_profile: PromptProfileKind` — selects execution policy defaults
- `family`
- `context_window`, `max_output_tokens`
- Reliability tiers: `tool_call_reliability`, `instruction_adherence`, `patch_reliability`
- `orchestration_tier: OrchestrationTier`
- Behavioral flags: `supports_late_system_messages`, `prefers_user_control_messages`,
  `prefers_small_patches`, `requires_explicit_tool_contract`, `requires_post_tool_continue_nudge`
- `default_reasoning_effort`, `default_thinking_budget`
- `max_parallel_tools`, `preferred_tools`, `disabled_tools`
- `task_state_policy: TaskStatePolicy` — todo injection behavior

### RequestTransform (`adapter.rs:150`)

Closed, typed set of request mutations:

```rust
pub enum RequestTransform {
    SetRequestField { field, value },
    RemoveRequestField { field },
    RenameToolArgument { field, value },
    SetSystemRole { field, value },
    SetToolChoice { field, value },
    SetMaxParallelTools { field, value },
    SetThinkingParameter { field, value },
    RequireLateSystemMessages { field },
    RequireContinueNudge { field },
}
```

Built-in adapter TOML is parsed at build time; unknown operations,
conflicting targets, nested paths, and authority fields are rejected.

### Text Repair Profiles

The adapter's `tools.text_tool_repair` field selects a bounded textual
repair grammar for models that emit tool calls as prose:

| Profile | Description |
|---------|-------------|
| `hermes_xml` | Hermes XML-style tool calls |
| `invoke_json` | JSON envelope invocation |
| `raw_json_envelope` | Raw JSON with envelope wrapping |
| `fenced_code` | A fenced code block whose info string names a tool |

#### The fenced profile (`fenced_code`)

Some models answer a tool request with a markdown fence instead of a
structured call — a ` ```bash ` block holding the command — and then
narrate, because the harness never dispatched a call and the turn ends
with prose. The `fenced_code` profile recovers exactly that shape:

- a fence whose info string is not a tool in the current surface is a
  documentation example and is ignored;
- a fence whose body is a JSON object supplies the arguments;
- a fence whose body is raw text supplies the tool's argument only when
  that tool declares exactly one required string parameter;
- anything ambiguous is left alone rather than guessed.

The profile is therefore no wider than the syntax it recovers, and a
model that fences something naming no tool still gets no call. It is
enabled per adapter — the `opencode-go-deepseek` adapter declares it for
the `opencode_go` provider's DeepSeek models — or per model through the
`model_profile.<model>.text_tool_repair` config override.

The profile names are parsed by
`codegg_providers::text_tool_parser::TextRepairProfile::parse`; an
unrecognized name is `TextRepairError::UnknownProfile`, not a silent
no-op.

Repair is opt-in per adapter. Structured provider calls remain canonical.
The repair function is bounded: max 64KB input
(`MAX_REPAIR_INPUT_BYTES = 64 * 1024`), max 8 repaired calls
(`MAX_REPAIRED_CALLS = 8`). It only runs when the provider's stop reason
is one of `stop` / `tool_calls` / `length` / `max_tokens`; any other stop
reason returns `Ok(None)` and leaves the text alone.

### Serving Diagnostics

`serving_requirement_diagnostics()` compares adapter requirements against
actual serving metadata and returns diagnostic strings for mismatched
tool-call parsers, reasoning parsers, or auto-tool-choice settings.

## Configuration Surface

| Config Key | Effect |
|------------|--------|
| `[model_profile.<model>]` | Override any `ResolvedModelProfile` field |
| `model_profile.<model>.text_tool_repair` | Enable textual tool-call repair |
| `model_profile.<model>.disabled_tools` | Remove specific tools for a model |
| `model_profile.<model>.preferred_tools` | Preferred tool ordering |
| `model_profile.<model>.orchestration_tier` | `solo_preferred`, `delegation_capable`, or `convergence_capable` |
| `model_profile.<model>.reasoning_capability` | Override the reasoning-capability record for a model (narrowing only) |

## Invariants & Gotchas

- **Adapter data is policy only**: It cannot execute code, grant
  permissions, or replace provider authentication/transport. The build
  rejects any transform that names an authority or transport field
  (`authorization`, `headers`, `endpoint`, `url`, `tools`, `permissions`).
- **Generic fallback is required**: Unknown models always select the
  conservative `generic` adapter, and `generic` is the merge base for
  every other adapter.
- **Priority is tie-breaker**: Match score determines primary ranking;
  adapter priority breaks ties. Adapter ID is the final tie-breaker.
- **Fingerprint is deterministic**: SHA-256 over serialized adapter;
  stable across unchanged builds, independent of wall-clock time.
- **Transforms are a closed set**: Only the enum variants above are
  accepted. Unknown operations are rejected at parse time.
- **Tool aliases are bidirectional**: The resolver keeps both directions
  so provider wire calls can be normalized to canonical names before
  permission and broker execution.
- **Provider wire policy is projected once**: The owning CodeGG layer copies
  aliases, argument aliases, and explicitly declared private-reasoning
  permission into `ProviderRequestContext.wire_policy`. Provider modules
  consume this bounded value and do not independently match model names.
  Standard OpenAI Chat, Anthropic Messages, and Gemini GenerateContent
  encoding/stream decoding use `codegg-providers::wire`. OpenAI-compatible
  aliases are restored before tool authorization, and private reasoning
  round-trip/output remains gated by the resolved policy.
- **Text tool repair is model-specific**: Controlled by adapter; never
  a generic text-to-action parser.
- **The config override layer is additive, not replacing**: an unset
  config key leaves the adapter's value in place, and the config lookup
  is suffix-tolerant so a bare `[model_profile.<name>]` also matches
  `provider/<name>`.
- **One resolution, one owner**: a caller that resolves the profile
  separately from the adapter loses the adapter's aliases, transforms,
  and recovery policy — keep the returned `ResolvedModelAdapter`.

- **Unknown is not Unsupported**: An undeclared reasoning dimension means
  "nobody published a contract for this", not "the model refuses it".
  The kernel's fail-closed policy refuses it at admission; the record
  never collapses the two.
- **The capability record only narrows**: A merge, an operator override,
  and a discovery overlay may all remove from a dimension's accepted set
  and none of them may widen it. A discovery overlay that tries is
  rejected in full and the rejection is reported.
- **The build script mirrors the profile shape**: `build.rs` declares its
  own copy of `AdapterProfile` and of `ReasoningCapabilityRecord`. A
  one-sided change between them surfaces as a `deny_unknown_fields` error
  against an adapter asset, which reads like a data problem.
  `scripts/check_model_profile_capability_mirror.py` asserts that the two
  declare the same field set, and the `codegg-core` test suite asserts it
  again from the runtime side.
- **The kernel is reached through one declaration**: `eggpool-wire` is
  declared once, in `crates/codegg-providers/Cargo.toml`. Cargo resolves a
  git dependency's path dependencies from the first declaration it
  encounters, so a second declaration would give the workspace two copies
  of the crate and two `WireSurface` types. `codegg-core` therefore
  reaches the kernel through `codegg_providers::capability`.

## Testing

- Unit tests in `crates/codegg-core/src/model_profile/adapter.rs::tests`
- Capability tests in `crates/codegg-core/src/model_profile/capability.rs::tests`
  and `crates/codegg-core/src/model_profile/resolve.rs::tests`
- Narrowest run:
  ```bash
  cargo test -p codegg-core model_profile::
  ```

## Related Docs

- [agent-tool-surface.md](agent-tool-surface.md) — resolved tool surface
- [agent.md](agent.md) — agent loop, execution policy
- [provider.md](provider.md) — provider trait and registry
- [config.md](config.md) — the `[model_profile.<model>]` config schema

## Source verification

2026-12-16 — added the `openscale` per-model record and provider-segment
normalisation; re-read `provider_for`, `exact_model_candidates`, `match_score`,
and `resolve_adapter` in `crates/codegg-core/src/model_profile/adapter.rs`,
`provider_segment` and `kind_of_segment` in
`crates/codegg-core/src/session/qualified_model.rs`,
`crates/codegg-core/build.rs`, and
`crates/codegg-core/assets/model-adapters/openscale.toml`.

2026-12-04 — re-read `ReasoningCapabilityRecord::validate` in
`crates/codegg-config/src/schema.rs`, `evaluate_reasoning_selection` in
`crates/codegg-core/src/model_profile/capability.rs`, `reasoning_options` in
`crates/codegg-protocol/src/provider.rs`, and the OpenCode Go records in
`crates/codegg-core/assets/model-adapters/opencode_go.toml` and
`opencode_go_deepseek.toml`.

2026-12-04 — read `scripts/capture_model_adapters.py`, the dated
`crates/codegg-core/assets/model-adapters/opencode_go_catalog.json` capture,
and both generated OpenCode Go TOML assets to verify selectable-model coverage,
record provenance, and the published effort-label mapping.

Verified 2026-10-23 against
`crates/codegg-core/src/model_profile/{adapter,resolve,types,policy}.rs`,
`crates/codegg-core/build.rs`,
`crates/codegg-core/assets/model-adapters/*.toml` (all 7),
`crates/codegg-providers/src/text_tool_parser.rs`, and
`crates/codegg-config/src/schema.rs`.

Corrections made in this pass:
- **Added the adapter `priority` column.** The doc's TOML table listed the
  IDs and profiles but not the priorities, which are load-bearing:
  `generic` is `-1000` (merge base, lowest), `local-strict` 5,
  `anthropic-frontier`/`openai-frontier`/`google-long-context` 10,
  `minimax-fast-executor` 20, `poolside-laguna-agentic` 40.
- **Corrected the build-time description.** The doc said the build "sorts
  them by adapter ID"; it sorts the **file paths**, and the embedded
  array is in file order. Added the full list of build-time rejections
  (bounds, duplicate ids, ambiguous match clauses, nested/authority
  transform fields, the `reasoning_content` / `enable_thinking`
  field whitelists, and alias reversibility) — these are build
  *failures*, not runtime skips.
- **Corrected the scoring description.** The score is a **sum of the
  keys the clause carries**, not a rank of specificity: a clause with no
  match key scores 0, and a clause with both `exact_model` and `provider`
  scores 600. Added that `exclude_regex` vetoes a clause and that an
  invalid regex is a non-match, not a match.
- **Added the provider-inference table** (`gpt`/`o1`/`o3`/`o4`/`codex` →
  `openai`, `claude`/`sonnet`/`opus`/`haiku` → `anthropic`, `gemini` →
  `google`, `minimax` → `minimax`, `qwen`/`qwq`/`deepseek`/`kimi` →
  `local`), and that an explicit `provider/model` prefix is used verbatim.
- **Added the synthetic fallback** (`fallback_resolved_adapter`) for the
  case where `generic` itself is missing from the embedded set.
- **Added `source_layers`** to the `ResolvedModelAdapter` field list —
  it was missing from a list that otherwise enumerated every field.
- **Added `model`, `family`, `orchestration_tier`,
  `default_reasoning_effort`, and `default_thinking_budget`** to the
  `ResolvedModelProfile` field list; the doc's list omitted five of the
  struct's fields.
- **Added the config-override lookup semantics**: suffix-tolerant
  matching (full string, then after the first `/`, then after the
  second `/`), the additive copy semantics of
  `apply_config_override`, and that `text_tool_repair` is an *adapter*
  field the resolver copies onto the resolved adapter.
- **Added the `resolve()` vs `resolve_adapter()` distinction** and why a
  caller must keep the adapter.
- **Added the text-repair stop-reason gate** and the named bounds
  (`MAX_REPAIR_INPUT_BYTES = 64 * 1024`, `MAX_REPAIRED_CALLS = 8`), and
  that an unrecognized profile name is an error rather than a silent
  no-op.
- **Added the `[model_profile.<model>]` link to `config.md`** in Related
  Docs.

Confirmed correct as written: the 7 adapter files and their IDs,
models, and profiles; `AdapterDefinition` `adapter.rs:14`,
`AdapterMatch` `adapter.rs:42`, `RequestTransform` `adapter.rs:150`,
`ResolvedModelAdapter` `adapter.rs:187`, `ResolvedModelProfile`
`types.rs:9`; the 4 `RequestTransform` variant families and the closed
set; the `merge_adapter()` inheritance direction (overlay over base);
the three repair profile names; the `serving_requirement_diagnostics()`
contract; the `orchestration_tier` default of `SoloPreferred` and the
`SoloPreferred`/`DelegationCapable`/`ConvergenceCapable` vocabulary; the
`push_control_instruction()` role; and the 64KB / 8-call repair bounds.
