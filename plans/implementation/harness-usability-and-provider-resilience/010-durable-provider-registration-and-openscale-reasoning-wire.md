# Harness Usability and Provider Resilience Milestone 010 — Durable provider registration and OpenScale reasoning wire

Status: closed

Closure record: `plans/closure/harness-usability-and-provider-resilience/010-status.md`

Repository baseline: `work/workorder2-20261215` at `a9818a64d` (with uncommitted Milestone 005 work)

Source roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md#11-daemon-owned-provider-connections-and-eggpool`
- `plans/000-long-term-specification.md#26-reliability-and-recovery`

Applicable ADRs:

- `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`

Original plans and closures:

- `plans/implementation/harness-usability-and-provider-resilience/003-provider-catalog-and-local-connections.md`,
  closure `plans/closure/harness-usability-and-provider-resilience/003-status.md`
- `plans/implementation/harness-usability-and-provider-resilience/005-slow-provider-resilience.md`
- `plans/implementation/harness-usability-and-provider-resilience/009-live-acceptance-and-agentfindings.md`

Primary class: capability

## 1. Objective

Make durable setup-catalog provider connections (OpenScale and the other catalog-only providers,
including optional-credential local/custom connections) register for turns and process-wide
listings, and make a reviewed OpenScale request carry `reasoning_effort: "max"` end to end for
`deepseek/deepseek-v4.1-flash`, so the live slow-provider proof required by Milestone 005 and
Milestone 009 can run.

## 2. Why this milestone is ready

The durable connection store, setup catalog, canonical `build_durable_provider`, provider turn
retry/idle-bound work, model-profile adapter asset pipeline and isolated live-driver template all
exist. The defects are narrow registration and adapter-policy gaps with stable interfaces and no
storage migration.

## 3. Current implementation evidence

1. **Durable-only connections never reach the registry.** `register_builtins_with_store` builds
   the 17 builtin registration ids plus the two embedded OAuth ids. The setup catalog's remaining
   ids (`openscale`, `orcarouter`, `fireworks`, `neuralwatt`, `ollama`, `lm_studio`,
   `custom`, `azure`, `eggpool`, and legacy `openai_compatible`) have no registration branch;
   `build_durable_provider` is reached only by the connection factory, OAuth registration and the
   Eggpool provisioner. Both turn registration (`register_builtin_with_config_for_turn`) and the
   process-wide pass (`register_builtin_with_config_connections`) delegate to the shared pass, so
   a selected OpenScale connection fails daemon preflight as `provider_not_found` and cannot build
   a turn provider. In the isolated Milestone 003 state, `codegg providers` prints "No providers
   configured" although the `openscale-live` row is active with a bound credential.
2. **The generic OpenAI-compatible contract strips `reasoning_effort` for OpenScale.**
   `OpenAiCompatibleProvider::try_build_body` omits `reasoning_effort` and `openscale` is listed in
   `OPENAI_COMPATIBLE_STRIPPING_PROVIDERS`, so `ProviderCapabilities` warns that the setting is
   dropped and the wire body carries no effort even though OpenScale accepts
   `none/low/high/max`.
3. **No capability record admits OpenScale's effort labels.** Reasoning-capability selection for
   `Effort { level }` is judged against the resolved model adapter's accepted-label set. No shipped
   adapter matches provider `openscale` and model `deepseek/deepseek-v4.1-flash`, so the daemon
   admission policy drops the effort selection with a notice and the TUI offers no effort labels.
4. **Named connection addresses bypass provider-scoped adapters.** `provider_for` in the model
   adapter resolver takes the text before the first `/` verbatim, so a two-connection address such
   as `openscale:name/deepseek/deepseek-v4.1-flash` resolves as provider `openscale:name` and
   matches no adapter.

### Why original verification did not catch these defects

Milestone 003 verified connection creation, catalog probe and durable-builder unit tests; it never
executed a turn against a durable-only provider. Milestone 005 verified timeout/retry behavior with
mock providers and had not yet run the live OpenScale call; the plan recorded the model's
`reasoning_effort` values as provider facts but did not add a model capability record or prove the
wire body. Milestone 004's OAuth registration already had dedicated branches, hiding the missing
generic durable registration path.

## 4. Invariants that must not regress

- One credential authority per turn: a turn authenticates only with its pinned connection credential;
  no config, environment or credential-store fallback for a pinned provider. Optional-credential
  connections synthesize an empty credential only when their setup definition declares credentials
  optional, and send no Authorization header for an empty secret.
- Missing, expired, or required-empty bound credentials still fail typed; disabled providers stay
  disabled.
- The provider implementation is built through the single canonical `build_durable_provider`; no
  second construction path and no provider fallback or identity change.
- Generic OpenAI-compatible omission of reasoning controls remains the contract except for the
  reviewed OpenScale adapter; the capability flag stays truthful to the wire behavior.
- Reasoning labels remain open, provider-scoped and verbatim; no closed enum or offer outside the
  declared accepted-label set; declared unsupported behavior is unchanged.
- The OpenScale key is never logged, committed or printed; live runs use isolated state and only
  `deepseek/deepseek-v4.1-flash`.

## 5. Scope

### In scope

- Optional connection route metadata on `TurnCredentialLocator`, populated from durable connection
  rows and carried in `TurnCredentialPin`.
- Registration of durable connection pins through `build_durable_provider` in the shared
  registration pass, for turn-scoped and process-wide callers, including optional credentials,
  disabled providers and typed failure reporting.
- Reviewed OpenScale `reasoning_effort` passthrough in `OpenAiCompatibleProvider` and the
  capability-list exception.
- A shipped OpenScale adapter asset declaring the DeepSeek V4.1 Flash reasoning capability (effort
  `low/high/max`, disable supported, budget unestablished) and published context/output bounds.
- Provider-segment normalisation for named connection addresses in model adapter resolution.
- Tests, docs, guards, and the live OpenScale max-reasoning proof receipt.

### Explicitly out of scope

- New providers or setup-catalog entries; changing the generically omitted compatible fields;
  widening the reasoning vocabulary; provider fallback; stream resumption; live OAuth sign-in.
- Milestones 006–009 feature work and agentfindings-driven corrective plans (which continue from the
  next available number after this pre-acceptance corrective).

## 6. Required production changes

### Provider registration and credential authority

- Add an optional durable connection route (provider kind/id, display name, stored endpoint) to
  `TurnCredentialLocator`; populate it wherever a locator is built from a `ProviderConnection` row
  (pool/turn/unbound/delegated paths and daemon pinned locators).
- In turn-scoped and process-wide pin construction, accept a missing stored record only for a route
  whose setup definition declares credentials optional, synthesising an empty API-key credential;
  keep required-missing and expired failures unchanged.
- After the builtin and OAuth branches in `register_builtins_with_store`, register each remaining
  pin carrying a connection route under its registration key through `build_durable_provider`,
  respecting `disabled_providers`, refusing required empty secrets, and recording build failures so
  the turn-scoped caller reports `Unresolved`.

### Provider adapter and capability truth

- In `OpenAiCompatibleProvider::try_build_body`, preserve `reasoning_effort` for the reviewed
  OpenScale provider id while continuing to omit the other generic fields and the field for every
  other compatible provider.
- Remove `openscale` from `OPENAI_COMPATIBLE_STRIPPING_PROVIDERS` and document the reviewed
  exception so `ProviderCapabilities::strips_reasoning_effort` and the TUI warning stay truthful.

### Model profile and reasoning admission

- Add a shipped model-adapter asset matching provider `openscale` and DeepSeek V4.1 Flash with
  `reasoning_capability` declaring `effort_status = "supported"`, accepted labels
  `["low", "high", "max"]`, `disable_status = "supported"`, and context/output values from the
  work order, leaving unspecified profile traits at generic defaults.
- Normalise a named-connection provider segment (`KIND:NAME`) and `other:` storage prefix to the
  provider kind when resolving adapters from a model string, without changing unqualified legacy
  heuristics.

## 7. Ordered work packages

### Work package A — Durable connection registration

Intent: a selected or listed durable connection reaches a constructed provider with its pinned
credential and endpoint.

Acceptance evidence: unit tests for OpenScale turn registration and process-wide registration,
optional credentialless custom/ollama registration with its stored endpoint, required-missing
refusal, disabled-provider skip, and build-failure reporting.

### Work package B — OpenScale reasoning_effort passthrough

Intent: the OpenScale chat-completions body keeps `reasoning_effort` verbatim while other generic
compatible providers still strip it.

Acceptance evidence: body tests for OpenScale and generic ids, capability-flag tests, and guard runs.

### Work package C — OpenScale capability adapter and provider normalisation

Intent: admission and the model picker allow `low/high/max` (and explicit off) for OpenScale
DeepSeek V4.1 Flash, including named connection addresses.

Acceptance evidence: adapter-resolution, admission, protocol reasoning-option and TUI capability
tests; adapter build validation and capability-mirror/provenance guards.

### Work package D — Live proof and closure

Intent: complete Milestone 005 WP-C with a real `deepseek/deepseek-v4.1-flash` max-reasoning call
and record the corrective evidence.

Acceptance evidence: isolated live receipt with measured TTFS, no timeout, wire effort, key-leak
audit; plan 010 closure record and Milestone 005 closure.

## 8. Failure, cancellation, restart, contention semantics

A durable provider whose build fails is not silently substituted: the turn-scoped caller returns a
typed unresolved-credential error and the process-wide pass logs and records the failure. Optional
connections with no stored credential construct a no-auth provider; required ones refuse as
missing. Registration remains per-pass state with no shared mutable timeout/provider cache;
concurrent turns build independent registries from the same immutable connection rows. Cancellation
and retry behavior is unchanged from Milestone 005.

## 9. Compatibility and migration

No storage or wire schema migration. Existing locator literals compile after the new optional field
is set; builtin and OAuth registration paths keep their order and behavior. A generic compatible
provider id that is not the reviewed OpenScale adapter keeps stripping `reasoning_effort`. The new
adapter asset narrows no existing adapter.

## 10. Required tests

- Provider-crate unit tests: durable-only turn registration, process-wide registration, optional
  credential synthesis, endpoint propagation, required-missing refusal, required-empty failure,
  disabled provider, and existing pin tests.
- Provider-crate body/capability tests: OpenScale keeps `reasoning_effort: "max"`, generic compatible
  still omits it, and capability flags match both.
- Core model-profile tests: OpenScale adapter matches full and named addresses, declares accepted
  labels and bounds, and keeps generic unknown behavior unchanged.
- Daemon admission/selection tests: max effort for OpenScale is admitted without a drop notice;
  unknown model effort behavior is unchanged; capability DTO offers the declared labels.
- Existing relevant tests and guards listed below.

## 11. Required verification commands

```bash
cargo test -p codegg-providers --lib --locked -- provider_core
cargo test -p codegg-providers --lib --locked -- openai_compatible
cargo test -p codegg-core --lib --locked -- model_profile
cargo test -p codegg --lib --locked -- daemon_turns
python3 scripts/check_model_profile_capability_mirror.py
python3 scripts/check_reasoning_offer_provenance.py
python3 scripts/check_provider_resilience_ownership.py
python3 scripts/check_provider_wire_boundary.py
python3 scripts/check_provider_connection_definition_authority.py
python3 scripts/check_provider_qualification.py
scripts/verify.sh quick
```

## 12. Documentation updates

- `architecture/provider.md` — durable-only connection registration path, optional credential and
  reviewed OpenScale reasoning passthrough; dated Source verification.
- `architecture/model-adapters.md` / capability docs as needed — OpenScale adapter record and named
  connection provider normalisation; dated Source verification.
- `docs/providers.md` if user-facing provider/reasoning behavior changes.

## 13. Acceptance criteria

- An active durable OpenScale connection is registered for a selected turn and for process-wide
  provider/model listing with its stored endpoint and pinned credential.
- Optional-credential durable connections register without a stored secret and send no Authorization
  header; required-missing and disabled behavior stays correct.
- An OpenScale chat-completions body carries `reasoning_effort: "max"` when selected, while generic
  compatible providers still drop it.
- Daemon admission accepts `max` for `openscale/deepseek/deepseek-v4.1-flash` and the TUI capability
  payload offers `low`, `high`, `max` plus off.
- Live OpenScale max-reasoning call completes without timeout and is receipted under the work-order
  provenance directory.

## 14. Stop conditions

- If registering durable connections conflicts with the single-credential-authority contract or
  requires weakening a guard, stop and report the conflict rather than adding a parallel path.
- If the adapter asset fails build validation or a capture/provenance guard in a way that demands
  fabricated provenance, stop and report; only a narrow explicit exception may be proposed.
- If the live OpenScale key/network is unavailable, record external unavailability honestly instead
  of substituting another provider or model.

## 15. Closure evidence required

Test and guard outputs, documentation diffs, live OpenScale receipt (TTFS, model, max reasoning,
no timeout, no key leakage), registry/roadmap updates, and a plan 010 closure record. Milestone 005
closure references this corrective pass.

## 16. Handoff notes

Read the work-order key at runtime only; never print or commit it. The candidate worktree is
`/Users/davidbowman/projects/codegg/.worktrees/s007cand`; the default shell cwd is a different
worktree. Use absolute paths. Do not push CodeGG.

## Source verification

Verified 2026-12-16 against the working tree at `a9818a64d` plus Milestone 005 changes:
`register_builtins_with_store`, `register_builtin_with_config_connections`,
`register_builtin_with_config_for_turn`, `build_durable_provider`,
`OpenAiCompatibleProvider::try_build_body`, `ProviderCapabilities::for_provider`,
`evaluate_reasoning_selection`, `resolve_adapter`, `admit_reasoning_capability`, and the
isolated Milestone 003 catalog row.
